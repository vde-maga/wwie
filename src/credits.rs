//! Deteção do início dos créditos e de cenas pós-créditos.
//!
//! Ordem: override manual → sidecar → capítulo nomeado → cache → heurística de
//! bitrate (com eventual "snap" à fronteira de um capítulo).

use crate::cache;
use crate::media::{Chapter, Media, Sample};
use anyhow::Result;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Source {
    Manual,
    Chapter,
    ChapterBitrate,
    Bitrate,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Source::Manual => "manual",
            Source::Chapter => "capítulo",
            Source::ChapterBitrate => "capítulo + bitrate",
            Source::Bitrate => "estimado",
        }
    }

    fn key(self) -> &'static str {
        match self {
            Source::Manual => "manual",
            Source::Chapter => "chapter",
            Source::ChapterBitrate => "chapter+bitrate",
            Source::Bitrate => "bitrate",
        }
    }

    fn from_key(k: &str) -> Self {
        match k {
            "chapter" => Source::Chapter,
            "chapter+bitrate" => Source::ChapterBitrate,
            "manual" => Source::Manual,
            _ => Source::Bitrate,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Confidence {
    /// Capítulo nomeado ou override manual.
    Exact,
    /// Estimativa com queda nítida e patamar estável.
    High,
    /// Estimativa frágil: mostrar margem.
    Low,
}

impl Confidence {
    pub fn label(self) -> &'static str {
        match self {
            Confidence::Exact => "exato",
            Confidence::High => "alta",
            Confidence::Low => "baixa",
        }
    }

    /// Margem a mostrar, em segundos.
    pub fn margin(self) -> Option<f64> {
        match self {
            Confidence::Exact => None,
            Confidence::High => Some(30.0),
            Confidence::Low => Some(90.0),
        }
    }

    fn key(self) -> &'static str {
        match self {
            Confidence::Exact => "exact",
            Confidence::High => "high",
            Confidence::Low => "low",
        }
    }

    fn from_key(k: &str) -> Self {
        match k {
            "exact" => Confidence::Exact,
            "high" => Confidence::High,
            _ => Confidence::Low,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PostCredits {
    pub start: f64,
    pub end: f64,
    /// Veio de um capítulo nomeado (`Post-Credits`, `Mid-Credits`, …).
    pub exact: bool,
}

impl PostCredits {
    pub fn len(self) -> f64 {
        (self.end - self.start).max(0.0)
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Credits {
    pub start: f64,
    pub source: Source,
    pub confidence: Confidence,
    pub post: Option<PostCredits>,
}

pub struct Options {
    pub manual: Option<f64>,
    pub no_scan: bool,
    pub rescan: bool,
    pub explain: bool,
    /// Procurar cenas pós-créditos.
    pub post: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            manual: None,
            no_scan: false,
            rescan: false,
            explain: false,
            post: true,
        }
    }
}

pub fn resolve(media: &Media, opts: &Options) -> Result<Option<Credits>> {
    if let Some(start) = opts.manual {
        return Ok(Some(finish(
            media,
            start,
            Source::Manual,
            Confidence::Exact,
            opts,
        )));
    }
    if let Some(start) = cache::read_sidecar(&media.path)? {
        return Ok(Some(finish(
            media,
            start,
            Source::Manual,
            Confidence::Exact,
            opts,
        )));
    }
    if let Some(ch) = named_chapter(media) {
        let credits = finish(media, ch.start, Source::Chapter, Confidence::Exact, opts);
        maybe_cache(media, &credits, opts)?;
        return Ok(Some(credits));
    }
    if !opts.rescan {
        if let Some(entry) = cache::get(&media.path) {
            let mut credits = Credits {
                start: entry.start,
                source: Source::from_key(&entry.source),
                confidence: Confidence::from_key(&entry.confidence),
                post: match (entry.post_start, entry.post_end) {
                    (Some(start), Some(end)) => Some(PostCredits {
                        start,
                        end,
                        exact: entry.post_exact,
                    }),
                    _ => None,
                },
            };
            if !opts.post {
                credits.post = None;
            }
            return Ok(Some(credits));
        }
    }
    if opts.no_scan {
        return Ok(None);
    }

    let (w0, _) = window(media.duration);
    let samples = media.samples_between(w0, media.duration + 1.0)?;
    if samples.is_empty() {
        return Ok(None);
    }
    let analysis = analyze(&samples, media.duration);
    if opts.explain {
        print_analysis(&analysis);
    }
    let Some((run_start, _)) = analysis.run else {
        return Ok(None);
    };

    let mut start = refine(&samples, run_start, analysis.threshold);
    let mut source = Source::Bitrate;
    let mut snapped = false;
    if let Some(ch) = nearest_chapter(media, start, 20.0) {
        start = ch.start;
        source = Source::ChapterBitrate;
        snapped = true;
    }
    if start <= media.duration * 0.5 || start >= media.duration {
        return Ok(None);
    }

    let confidence = confidence_for(&analysis, start, media.duration, snapped);
    let post = if opts.post {
        chapter_post(media, start).or_else(|| {
            post_credits(&samples, media.duration, start, Some(analysis.baseline)).or_else(|| {
                if media.duration - start >= 300.0 {
                    subtitle_post(media, start, &samples)
                } else {
                    None
                }
            })
        })
    } else {
        None
    };
    let credits = Credits {
        start,
        source,
        confidence,
        post,
    };
    maybe_cache(media, &credits, opts)?;
    Ok(Some(credits))
}

fn finish(
    media: &Media,
    start: f64,
    source: Source,
    confidence: Confidence,
    opts: &Options,
) -> Credits {
    let post = if opts.post {
        chapter_post(media, start).or_else(|| {
            if opts.no_scan {
                None
            } else {
                detect_post(media, start, opts.explain)
            }
        })
    } else {
        None
    };
    Credits {
        start,
        source,
        confidence,
        post,
    }
}

fn maybe_cache(media: &Media, credits: &Credits, opts: &Options) -> Result<()> {
    // Só se guarda quando a cena pós-créditos foi realmente procurada; caso
    // contrário uma execução posterior herdaria um "não há cena" que nunca foi
    // verificado.
    if !opts.post || opts.no_scan {
        return Ok(());
    }
    cache::put(
        &media.path,
        cache::Entry {
            size: 0,
            mtime_ns: 0,
            start: credits.start,
            source: credits.source.key().to_string(),
            confidence: credits.confidence.key().to_string(),
            post_start: credits.post.map(|p| p.start),
            post_end: credits.post.map(|p| p.end),
            post_exact: credits.post.map(|p| p.exact).unwrap_or(false),
            algo: 0,
        },
    )
}

fn detect_post(media: &Media, credits_start: f64, explain: bool) -> Option<PostCredits> {
    let from = (credits_start - 180.0).max(0.0);
    match media.samples_between(from, media.duration + 1.0) {
        Ok(samples) if !samples.is_empty() => {
            post_credits(&samples, media.duration, credits_start, None)
        }
        Ok(_) => None,
        Err(e) => {
            if explain {
                eprintln!("[wwie] pós-créditos: {e:#}");
            }
            None
        }
    }
}

fn window(duration: f64) -> (f64, f64) {
    let win = (duration * 0.20).clamp(480.0, 1200.0).min(duration);
    ((duration - win).max(0.0), win)
}

/// Capítulo que se chama "credits"/"créditos"/"générique"/… na segunda metade.
fn named_chapter(media: &Media) -> Option<&Chapter> {
    let limit = media.duration * 0.45;
    media
        .chapters
        .iter()
        .filter(|c| !c.hidden && c.start >= limit)
        .filter(|c| is_credits_title(&c.title))
        .max_by(|a, b| a.start.partial_cmp(&b.start).unwrap())
}

fn nearest_chapter(media: &Media, start: f64, tol: f64) -> Option<&Chapter> {
    let limit = media.duration * 0.45;
    media
        .chapters
        .iter()
        .filter(|c| !c.hidden && c.start >= limit)
        .filter(|c| (c.start - start).abs() <= tol)
        .min_by(|a, b| {
            (a.start - start)
                .abs()
                .partial_cmp(&(b.start - start).abs())
                .unwrap()
        })
}

/// Capítulo que anuncia uma cena depois dos créditos, se existir.
fn chapter_post(media: &Media, credits_start: f64) -> Option<PostCredits> {
    let chapter = media
        .chapters
        .iter()
        .filter(|c| !c.hidden && c.start >= credits_start + 20.0)
        .find(|c| is_post_title(&c.title))?;
    let next = media
        .chapters
        .iter()
        .filter(|c| c.start > chapter.start + 1.0)
        .map(|c| c.start)
        .fold(media.duration, f64::min);
    Some(PostCredits {
        start: chapter.start,
        end: next.min(media.duration),
        exact: true,
    })
}

const PHRASES: &[&str] = &[
    "credits",
    "end credits",
    "closing credits",
    "ending credits",
    "final credits",
    "end titles",
    "creditos",
    "creditos finais",
    "creditos finales",
    "generique",
    "generique de fin",
    "abspann",
    "nachspann",
    "titoli di coda",
    "crediti",
];

const POST_PHRASES: &[&str] = &[
    "post credits",
    "post credit",
    "mid credits",
    "mid credit",
    "after credits",
    "after the credits",
    "credits scene",
    "credit scene",
    "cena pos creditos",
    "cenas pos creditos",
    "extra scene",
];

fn is_credits_title(title: &str) -> bool {
    let tokens = normalize(title);
    if tokens.is_empty() || is_post_title(title) {
        return false;
    }
    contains_phrase(&tokens, PHRASES)
}

fn is_post_title(title: &str) -> bool {
    let tokens = normalize(title);
    !tokens.is_empty() && contains_phrase(&tokens, POST_PHRASES)
}

fn contains_phrase(tokens: &[String], phrases: &[&str]) -> bool {
    phrases.iter().any(|p| {
        let phrase = normalize(p);
        !phrase.is_empty() && tokens.windows(phrase.len()).any(|w| w == phrase)
    })
}

fn normalize(s: &str) -> Vec<String> {
    let folded: String = s.chars().map(fold_char).collect();
    folded
        .split(|c: char| !c.is_alphanumeric())
        .filter(|t| !t.is_empty())
        .map(|t| t.to_string())
        .collect()
}

fn fold_char(c: char) -> char {
    match c.to_ascii_lowercase() {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ñ' => 'n',
        'ç' => 'c',
        'ý' | 'ÿ' => 'y',
        'æ' => 'a',
        'œ' => 'o',
        'ß' => 's',
        other => other,
    }
}

pub struct Analysis {
    pub w0: f64,
    pub bucket: f64,
    pub bps: Vec<f64>,
    pub counts: Vec<u32>,
    pub baseline: f64,
    pub threshold: f64,
    /// (início, fim) do plateau de créditos.
    pub run: Option<(f64, f64)>,
}

pub fn analyze(samples: &[Sample], duration: f64) -> Analysis {
    let (w0, _) = window(duration);
    let bucket = 10.0;
    let n = (((duration - w0) / bucket).ceil() as usize).max(1);
    let mut bytes = vec![0u64; n];
    let mut counts = vec![0u32; n];
    for s in samples {
        if s.t < w0 || s.t > duration {
            continue;
        }
        let i = ((s.t - w0) / bucket) as usize;
        if i < n {
            bytes[i] += s.size as u64;
            counts[i] += 1;
        }
    }
    let mut bps = vec![0.0f64; n];
    for i in 0..n {
        let t = w0 + i as f64 * bucket;
        let span = (duration - t).clamp(0.01, bucket);
        bps[i] = bytes[i] as f64 / span;
    }

    let mut vals: Vec<f64> = (0..n).filter(|&i| counts[i] > 0).map(|i| bps[i]).collect();
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let baseline = if vals.is_empty() {
        0.0
    } else {
        vals[(vals.len() * 3 / 4).min(vals.len() - 1)]
    };
    // O limiar "duro" só serve para encontrar o degrau de entrada (as primeiras
    // imagens dos créditos são quase sempre pretas). O plateau em si pode ser
    // mais luminoso — os créditos do Burning têm gráficos a ~0.5 da base.
    let onset = baseline * 0.33;
    let sustained = baseline * 0.75;
    let min_start = duration * 0.60;

    let mut valid: Vec<usize> = Vec::new();
    for i in 0..n {
        let t = w0 + i as f64 * bucket;
        if t < min_start || counts[i] == 0 || bps[i] >= onset {
            continue;
        }
        if after_is_low(&bps, &counts, i, sustained, baseline) {
            valid.push(i);
        }
    }

    // Agrupa onsets próximos (o plateau pode ter buckets claros no meio, ex.:
    // logotipo do canal) e fica com o último grupo suficientemente longo.
    let mut groups: Vec<(usize, usize)> = Vec::new();
    for i in valid {
        match groups.last_mut() {
            Some((_, b)) if i <= *b + 3 => *b = i,
            _ => groups.push((i, i)),
        }
    }

    let run = groups
        .iter()
        .rev()
        .map(|(a, _)| (w0 + *a as f64 * bucket, duration))
        .find(|(start, end)| *end - *start >= 60.0);

    Analysis {
        w0,
        bucket,
        bps,
        counts,
        baseline,
        threshold: onset,
        run,
    }
}

/// Confirma que, a partir de `i`, o nível se mantém baixo até ao fim.
///
/// Toleram-se picos isolados (logotipos, cartões) e uma cauda final de conteúdo
/// — a cena pós-créditos — desde que seja curta e venha depois de um bom trecho
/// de créditos. Sem isto, um filme com cena pós-créditos nunca teria os créditos
/// detetados.
fn after_is_low(bps: &[f64], counts: &[u32], i: usize, thr: f64, baseline: f64) -> bool {
    let last = (0..bps.len()).rev().find(|&j| counts[j] > 0);
    let Some(last) = last else { return false };
    if i > last {
        return false;
    }

    let mut run_start: Option<usize> = None;
    let mut run_len = 0usize;
    let mut run_low_before = 0usize;
    let mut low_seen = 0usize;
    let mut high_runs: Vec<(usize, usize, usize)> = Vec::new(); // (início, len, baixos antes)
    for j in i..=last {
        if counts[j] == 0 {
            continue;
        }
        if bps[j] >= thr {
            if run_start.is_none() {
                run_start = Some(j);
                run_len = 0;
                run_low_before = low_seen;
            }
            run_len += 1;
        } else {
            low_seen += 1;
            if let Some(a) = run_start.take() {
                high_runs.push((a, run_len, run_low_before));
            }
        }
    }
    if let Some(a) = run_start {
        high_runs.push((a, run_len, run_low_before));
    }

    let mut low_total = (last - i + 1).saturating_sub(high_runs.iter().map(|r| r.1).sum());
    // Créditos animados (texto denso, cartões coloridos) podem voltar ao nível
    // do filme durante minutos. Toleramos esses trechos desde que fiquem dentro
    // do nível habitual do próprio filme — acima disso é conteúdo.
    let text_level = baseline * 1.15;
    for (start, len, before) in high_runs {
        // Uma cauda de conteúdo (cena pós-créditos) pode terminar até ~60 s antes
        // do fim do ficheiro — por exemplo com um fade para preto.
        let after = last.saturating_sub(start + len - 1);
        let trailing = after <= 6;
        if trailing {
            // Cauda de conteúdo: no máximo 6 min e depois de ≥45 s de créditos.
            let allowed = len as f64 * 10.0 <= 360.0 && before as f64 * 10.0 >= 45.0;
            if !allowed {
                return false;
            }
        } else if len > 2 {
            let vals: Vec<f64> = (start..start + len)
                .filter(|&j| counts[j] > 0)
                .map(|j| bps[j])
                .collect();
            let mean = vals.iter().sum::<f64>() / vals.len().max(1) as f64;
            if mean > text_level {
                return false;
            }
        } else {
            low_total += len; // pico isolado conta como ruído tolerado
        }
    }
    low_total as f64 * 10.0 >= 30.0
}

/// Nível de confiança da estimativa: queda nítida + patamar estável + duração.
fn confidence_for(a: &Analysis, start: f64, duration: f64, snapped: bool) -> Confidence {
    if snapped {
        return Confidence::High;
    }
    if a.bps.is_empty() || start < a.w0 {
        return Confidence::Low;
    }
    let idx = (((start - a.w0) / a.bucket) as usize).min(a.bps.len() - 1);
    let prev = (idx.saturating_sub(3)..idx)
        .filter(|&i| a.counts[i] > 0)
        .map(|i| a.bps[i])
        .fold(0.0f64, f64::max);
    let first = (idx..(idx + 2).min(a.bps.len()))
        .filter(|&i| a.counts[i] > 0)
        .map(|i| a.bps[i])
        .fold(f64::INFINITY, f64::min);
    let drop = if first.is_finite() && first > 0.0 {
        prev / first
    } else {
        0.0
    };

    let end = (start + 300.0).min(duration);
    let vals: Vec<f64> = (0..a.bps.len())
        .filter(|&i| {
            let t = a.w0 + i as f64 * a.bucket;
            t >= start + 60.0 && t <= end && a.counts[i] > 0
        })
        .map(|i| a.bps[i])
        .filter(|v| *v < a.threshold * 6.0)
        .collect();
    let cv = coefficient_of_variation(&vals);

    // O degrau tem de entrar em imagem quase preta. Se o primeiro minuto dos
    // "créditos" já está a 40 % da base, é provável que sejam os cartões
    // gráficos iniciais (ou uma cena calma) e não o início da lista.
    let low_idx =
        (idx..(idx + 4).min(a.bps.len())).find(|&i| a.counts[i] > 0 && a.bps[i] < a.threshold);
    let head_low = low_idx.is_some_and(|l| {
        (l..(l + 3).min(a.bps.len()))
            .filter(|&i| a.counts[i] > 0)
            .all(|i| a.bps[i] <= a.baseline * 0.4)
    });

    if drop >= 2.5 && cv <= 0.6 && head_low && duration - start >= 90.0 {
        Confidence::High
    } else {
        Confidence::Low
    }
}

/// Cena com brilho de conteúdo depois dos créditos, perto do fim do ficheiro.
pub fn post_credits(
    samples: &[Sample],
    duration: f64,
    credits_start: f64,
    baseline: Option<f64>,
) -> Option<PostCredits> {
    if credits_start <= 0.0 || duration - credits_start < 30.0 {
        return None;
    }
    let bucket = 5.0;
    let n = (((duration - credits_start) / bucket).ceil() as usize).max(1);
    let mut bytes = vec![0u64; n];
    let mut counts = vec![0u32; n];
    for s in samples {
        if s.t < credits_start || s.t > duration {
            continue;
        }
        let i = ((s.t - credits_start) / bucket) as usize;
        if i < n {
            bytes[i] += s.size as u64;
            counts[i] += 1;
        }
    }
    if counts.iter().all(|c| *c == 0) {
        return None;
    }
    let bps: Vec<f64> = (0..n)
        .map(|i| {
            let t = credits_start + i as f64 * bucket;
            let span = (duration - t).clamp(0.01, bucket);
            bytes[i] as f64 / span
        })
        .collect();

    let base = match baseline.filter(|b| *b > 0.0) {
        Some(b) => b,
        None => pre_baseline(samples, credits_start)?,
    };
    // Amostra o patamar no início dos créditos: medir a região toda deixaria a
    // própria cena contaminar a mediana. Uma cena pós-créditos está no fim, não
    // nos primeiros minutos.
    let region = duration - credits_start;
    let win_start = credits_start + 30.0;
    let win_end = (win_start + (region * 0.4).max(60.0)).min(duration);
    if win_end <= win_start {
        return None;
    }
    let mut plateau_vals: Vec<f64> = (0..n)
        .filter(|&i| {
            let t = credits_start + i as f64 * bucket;
            t >= win_start && t < win_end && counts[i] > 0
        })
        .map(|i| bps[i])
        .collect();
    if plateau_vals.is_empty() {
        return None;
    }
    let plateau = percentile(&mut plateau_vals, 0.5);
    // Uma cena tem de ser claramente mais "cheia" que os créditos e próxima do
    // conteúdo normal do filme.
    let threshold = (plateau * 1.25).max(base * 0.6);

    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut open: Option<(usize, usize)> = None;
    let mut gap = 0usize;
    for i in 0..n {
        if counts[i] == 0 {
            continue;
        }
        if bps[i] >= threshold {
            match &mut open {
                Some((_, b)) => {
                    *b = i;
                    gap = 0;
                }
                None => open = Some((i, i)),
            }
        } else if open.is_some() {
            gap += 1;
            if gap > 1 {
                let (a, b) = open.take().unwrap();
                runs.push((a, b));
            }
        }
    }
    if let Some(r) = open {
        runs.push(r);
    }

    let content = runs.into_iter().rev().find_map(|(a, b)| {
        let start = credits_start + a as f64 * bucket;
        let end = (credits_start + (b + 1) as f64 * bucket).min(duration);
        let len = end - start;
        // ≥25 s de imagem de conteúdo, a acabar praticamente no fim do ficheiro
        // (tolera um fade para preto) e depois de um bom trecho de créditos.
        if len >= 25.0 && start >= credits_start + 60.0 && end >= duration - 30.0 {
            Some(PostCredits {
                start,
                end,
                exact: false,
            })
        } else {
            None
        }
    });
    if content.is_some() {
        return content;
    }

    // Cena mais escura que os créditos (cena nocturna, interior): o contrário
    // do caso habitual, mas o *Iron Man* tem exactamente esta forma.
    low_post(&bps, &counts, duration, credits_start, plateau, base)
}

/// Cena pós-créditos *mais escura* que o patamar dos créditos.
///
/// Só aceita uma cauda que tenha imagem (não preto), entre por corte e ocupe
/// menos de metade da região — senão seria apenas o fade final dos créditos.
fn low_post(
    bps: &[f64],
    counts: &[u32],
    duration: f64,
    credits_start: f64,
    plateau: f64,
    base: f64,
) -> Option<PostCredits> {
    let lim = plateau * 0.55;
    let floor = base * 0.15;
    let mut last: Option<usize> = None;
    let mut first = 0usize;
    let mut gap = 0usize;
    for i in (0..bps.len()).rev() {
        if counts[i] == 0 {
            continue;
        }
        if bps[i] <= lim {
            last.get_or_insert(i);
            first = i;
            gap = 0;
        } else if last.is_some() {
            gap += 1;
            if gap > 2 {
                break;
            }
        }
    }
    let last = last?;
    let start = credits_start + first as f64 * 5.0;
    let end = (credits_start + (last + 1) as f64 * 5.0).min(duration);
    let len = end - start;
    let region = duration - credits_start;
    if len < 20.0 || start < credits_start + 60.0 || end < duration - 30.0 {
        return None;
    }
    if len > region * 0.5 {
        return None;
    }
    if counts[first] == 0 || bps[first] < floor {
        return None; // preto não é uma cena
    }
    let vals: Vec<f64> = (first..=last)
        .filter(|&i| counts[i] > 0)
        .map(|i| bps[i])
        .collect();
    let mean = vals.iter().sum::<f64>() / vals.len().max(1) as f64;
    if mean < floor {
        return None;
    }
    // Tem de entrar por corte: um fade suave para preto não é uma cena.
    let prev = (0..first).rev().find(|&i| counts[i] > 0)?;
    if bps[prev] < bps[first] * 1.5 {
        return None;
    }
    Some(PostCredits {
        start,
        end,
        exact: false,
    })
}

/// Pista de legendas: durante os créditos não há diálogo; quando os eventos
/// voltam, recomeçou uma cena. É o sinal mais fiável quando a cena tem o mesmo
/// bitrate dos créditos (acontece no *Deadpool*).
fn subtitle_post(media: &Media, credits_start: f64, samples: &[Sample]) -> Option<PostCredits> {
    let from = (credits_start - 60.0).max(0.0);
    let subs = media.subtitle_times(from, media.duration + 1.0).ok()?;
    post_from_subtitles(&subs, samples, media.duration, credits_start)
}

fn post_from_subtitles(
    subs: &[f64],
    samples: &[Sample],
    duration: f64,
    credits_start: f64,
) -> Option<PostCredits> {
    let mut prev = credits_start - 30.0;
    let mut gap_end = None;
    for &t in subs {
        if t < prev {
            continue;
        }
        let gap = t - prev;
        // Uma lacuna de legendas que acaba perto do fim: os créditos.
        if gap >= 150.0 && t >= duration - 300.0 && t <= duration - 5.0 {
            gap_end = Some(t);
        }
        prev = t;
    }
    let end_event = gap_end?;
    let start = scene_start_before(samples, credits_start, end_event)
        .unwrap_or_else(|| (end_event - 15.0).max(credits_start + 60.0));
    if start < credits_start + 60.0 || duration - start < 20.0 {
        return None;
    }
    Some(PostCredits {
        start,
        end: duration,
        exact: false,
    })
}

/// Recua do primeiro evento de legenda até ao corte para a cena (o ponto mais
/// escuro dos 45 s anteriores, se for claramente mais escuro que os créditos).
fn scene_start_before(samples: &[Sample], credits_start: f64, end_event: f64) -> Option<f64> {
    let from = (end_event - 45.0).max(credits_start);
    if end_event - from < 20.0 {
        return None;
    }
    let bucket = 5.0;
    let n = (((end_event - from) / bucket).ceil() as usize).max(1);
    let mut bytes = vec![0u64; n];
    let mut counts = vec![0u32; n];
    for s in samples {
        if s.t < from || s.t > end_event {
            continue;
        }
        let i = ((s.t - from) / bucket) as usize;
        if i < n {
            bytes[i] += s.size as u64;
            counts[i] += 1;
        }
    }
    let mut best: Option<(f64, f64)> = None;
    for i in 0..n {
        if counts[i] == 0 {
            continue;
        }
        let t = from + i as f64 * bucket;
        let span = (end_event - t).clamp(0.01, bucket);
        let v = bytes[i] as f64 / span;
        if best.is_none_or(|(_, b)| v < b) {
            best = Some((t, v));
        }
    }
    let (t, v) = best?;

    // Referência: os 45 s de créditos imediatamente antes da janela.
    let ref_from = (from - 45.0).max(credits_start);
    if ref_from >= from {
        return None;
    }
    let m = (((from - ref_from) / bucket).ceil() as usize).max(1);
    let mut rbytes = vec![0u64; m];
    let mut rcounts = vec![0u32; m];
    for s in samples {
        if s.t < ref_from || s.t >= from {
            continue;
        }
        let i = ((s.t - ref_from) / bucket) as usize;
        if i < m {
            rbytes[i] += s.size as u64;
            rcounts[i] += 1;
        }
    }
    let mut refs: Vec<f64> = (0..m)
        .filter(|&i| rcounts[i] > 0)
        .map(|i| rbytes[i] as f64 / bucket)
        .collect();
    let reference = percentile(&mut refs, 0.5);
    if reference > 0.0 && v <= reference * 0.6 {
        Some(t)
    } else {
        None
    }
}

/// Percentil 75 do bitrate dos 3 minutos antes dos créditos.
fn pre_baseline(samples: &[Sample], credits_start: f64) -> Option<f64> {
    let from = (credits_start - 180.0).max(0.0);
    if credits_start - from < 20.0 {
        return None;
    }
    let bucket = 5.0;
    let n = (((credits_start - from) / bucket).ceil() as usize).max(1);
    let mut bytes = vec![0u64; n];
    let mut counts = vec![0u32; n];
    for s in samples {
        if s.t < from || s.t >= credits_start {
            continue;
        }
        let i = ((s.t - from) / bucket) as usize;
        if i < n {
            bytes[i] += s.size as u64;
            counts[i] += 1;
        }
    }
    let mut vals: Vec<f64> = (0..n)
        .filter(|&i| counts[i] > 0)
        .map(|i| bytes[i] as f64 / bucket)
        .collect();
    if vals.len() < 4 {
        return None;
    }
    Some(percentile(&mut vals, 0.75))
}

fn percentile(vals: &mut [f64], p: f64) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((vals.len() as f64 - 1.0) * p).round() as usize;
    vals[idx.min(vals.len() - 1)]
}

fn coefficient_of_variation(vals: &[f64]) -> f64 {
    if vals.len() < 4 {
        return 0.0;
    }
    let mean = vals.iter().sum::<f64>() / vals.len() as f64;
    if mean <= 0.0 {
        return 0.0;
    }
    let var = vals.iter().map(|v| (v - mean).powi(2)).sum::<f64>() / vals.len() as f64;
    var.sqrt() / mean
}

/// Refina o início com buckets de 2 s à volta da estimativa.
fn refine(samples: &[Sample], approx: f64, threshold: f64) -> f64 {
    let lo = (approx - 20.0).max(0.0);
    let bucket = 2.0;
    let n = (((approx + 20.0 - lo) / bucket) as usize).max(1);
    let mut bytes = vec![0u64; n];
    let mut counts = vec![0u32; n];
    for s in samples {
        if s.t < lo || s.t > approx + 20.0 {
            continue;
        }
        let i = ((s.t - lo) / bucket) as usize;
        if i < n {
            bytes[i] += s.size as u64;
            counts[i] += 1;
        }
    }
    let bps: Vec<f64> = (0..n).map(|i| bytes[i] as f64 / bucket).collect();
    for i in 0..n.saturating_sub(3) {
        if (i..i + 4).all(|j| counts[j] > 0 && bps[j] < threshold) {
            return lo + i as f64 * bucket;
        }
    }
    approx
}

fn print_analysis(a: &Analysis) {
    eprintln!(
        "[wwie] perfil: base {:.1} kbit/s, limiar {:.1} kbit/s, início {:.0}s",
        a.baseline * 8.0 / 1000.0,
        a.threshold * 8.0 / 1000.0,
        a.w0
    );
    for (i, v) in a.bps.iter().enumerate() {
        if a.counts[i] == 0 {
            continue;
        }
        let t = a.w0 + i as f64 * a.bucket;
        let mark = if *v < a.threshold { "*" } else { " " };
        eprintln!("  {mark} {:>7.1}s  {:>8.1} kbit/s", t, v * 8.0 / 1000.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn titulos_de_creditos() {
        for t in [
            "Credits",
            "End Credits",
            "End Credits (1)",
            "Créditos",
            "Créditos finais",
            "Générique de fin",
            "Abspann",
            "Titoli di coda",
        ] {
            assert!(is_credits_title(t), "devia reconhecer: {t}");
        }
        for t in [
            "Intro",
            "Main Title / Perfect Day",
            "Chapter 08",
            "Scene 02",
            "Finale",
            // Cartões finais e cenas pós-créditos não são o início dos créditos.
            "The End",
            "Fim",
            "Outro",
            "Post-Credits Scene",
            "Mid-Credits",
            "Cena pós-créditos",
        ] {
            assert!(!is_credits_title(t), "não devia reconhecer: {t}");
        }
        for t in ["Post-Credits Scene", "Cena pós-créditos", "Mid-Credits"] {
            assert!(is_post_title(t), "devia reconhecer como cena: {t}");
        }
    }

    fn filme(credits: Option<f64>) -> Vec<Sample> {
        filme_com_cena(credits, None)
    }

    fn filme_com_cena(credits: Option<f64>, cena: Option<(f64, f64)>) -> Vec<Sample> {
        let duration = 6000.0;
        let mut out = Vec::new();
        let mut t = 0.0;
        while t < duration {
            let base = if (t as i64 / 10) % 3 == 0 {
                40_000u32
            } else {
                120_000
            };
            let size = match (credits, cena) {
                (_, Some((a, b))) if t >= a && t < b => 110_000,
                (Some(c), _) if t >= c => 3_000,
                _ => base,
            };
            out.push(Sample { t, size });
            t += 1.0 / 24.0;
        }
        out
    }

    #[test]
    fn deteta_creditos() {
        let a = analyze(&filme(Some(5850.0)), 6000.0);
        let (start, _) = a.run.expect("devia detetar créditos");
        assert!((start - 5850.0).abs() <= 15.0, "início {start}");
    }

    #[test]
    fn sem_creditos_nao_inventa() {
        let a = analyze(&filme(None), 6000.0);
        assert!(a.run.is_none());
    }

    #[test]
    fn cena_escura_no_meio_nao_conta() {
        // Um trecho escuro a meio do filme não pode ser confundido com créditos.
        let mut samples = filme(None);
        for s in samples.iter_mut() {
            if (4200.0..4500.0).contains(&s.t) {
                s.size = 2_000;
            }
        }
        let a = analyze(&samples, 6000.0);
        assert!(a.run.is_none());
    }

    #[test]
    fn deteta_cena_pos_creditos() {
        let samples = filme_com_cena(Some(5850.0), Some((5940.0, 6000.0)));
        let post = post_credits(&samples, 6000.0, 5850.0, None).expect("devia detetar a cena");
        assert!(
            (post.start - 5940.0).abs() <= 10.0,
            "início {start}",
            start = post.start
        );
        assert!((post.end - 6000.0).abs() <= 10.0);
    }

    #[test]
    fn creditos_seguidos_de_cena_continuam_a_ser_creditos() {
        let samples = filme_com_cena(Some(5850.0), Some((5940.0, 6000.0)));
        let a = analyze(&samples, 6000.0);
        let (start, _) = a.run.expect("devia detetar créditos");
        assert!((start - 5850.0).abs() <= 15.0, "início {start}");
    }

    #[test]
    fn creditos_animados_com_cena() {
        // Créditos com gráficos (~20 MB/s) e uma cena claramente mais cheia.
        let duration = 6000.0;
        let mut samples = Vec::new();
        let mut t = 0.0;
        while t < duration {
            let size = if t >= 5940.0 {
                110_000
            } else if t >= 5850.0 {
                20_000
            } else {
                120_000
            };
            samples.push(Sample { t, size });
            t += 1.0 / 24.0;
        }
        let post = post_credits(&samples, duration, 5850.0, None).expect("devia detetar a cena");
        assert!((post.start - 5940.0).abs() <= 10.0, "início {}", post.start);
    }

    #[test]
    fn cartao_claro_no_fim_dos_creditos_nao_e_cena() {
        // Um cartão de 30 s seguido de 50 s de créditos não é uma cena.
        let samples = filme_com_cena(Some(5850.0), Some((5900.0, 5950.0)));
        assert!(post_credits(&samples, 6000.0, 5850.0, None).is_none());
    }

    #[test]
    fn cena_com_fade_para_preto_no_fim() {
        let duration = 6000.0;
        let mut samples = Vec::new();
        let mut t = 0.0;
        while t < duration {
            let size = if (5940.0..5985.0).contains(&t) {
                110_000
            } else if t >= 5850.0 {
                3_000
            } else {
                120_000
            };
            samples.push(Sample { t, size });
            t += 1.0 / 24.0;
        }
        let a = analyze(&samples, duration);
        let (start, _) = a.run.expect("devia detetar créditos");
        assert!((start - 5850.0).abs() <= 15.0, "início {start}");
        let post = post_credits(&samples, duration, 5850.0, None).expect("devia detetar a cena");
        assert!((post.start - 5940.0).abs() <= 10.0, "início {}", post.start);
    }

    #[test]
    fn logotipo_curto_nao_e_cena() {
        let samples = filme_com_cena(Some(5850.0), Some((5985.0, 5995.0)));
        assert!(post_credits(&samples, 6000.0, 5850.0, None).is_none());
    }

    #[test]
    fn creditos_com_texto_denso_continuam_a_ser_creditos() {
        // Como o Deadpool: cartões escuros e depois texto denso ao nível do
        // filme. O trecho de texto não pode invalidar a deteção.
        let duration = 6000.0;
        let mut samples = Vec::new();
        let mut t = 0.0;
        while t < duration {
            let size = if t >= 5995.0 {
                1_000
            } else if t >= 5950.0 {
                120_000
            } else if t >= 5850.0 {
                4_000
            } else {
                120_000
            };
            samples.push(Sample { t, size });
            t += 1.0 / 24.0;
        }
        let a = analyze(&samples, duration);
        let (start, _) = a.run.expect("devia detetar créditos");
        assert!((start - 5850.0).abs() <= 15.0, "início {start}");
    }

    #[test]
    fn creditos_com_texto_claro_e_cena_escura() {
        // Como o Iron Man: cartões gráficos claros, texto a ~2/3 da base e uma
        // cena nocturna no fim (mais escura que os créditos).
        let duration = 6000.0;
        let mut samples = Vec::new();
        let mut t = 0.0;
        while t < duration {
            let size = if t >= 5995.0 {
                5_000
            } else if t >= 5950.0 {
                25_000
            } else if t >= 5860.0 {
                80_000
            } else if t >= 5850.0 {
                1_000
            } else if t >= 5760.0 {
                200_000
            } else {
                120_000
            };
            samples.push(Sample { t, size });
            t += 1.0 / 24.0;
        }
        let a = analyze(&samples, duration);
        let (start, _) = a.run.expect("devia detetar créditos");
        assert!((start - 5850.0).abs() <= 20.0, "início {start}");
        let post = post_credits(&samples, duration, 5850.0, Some(a.baseline))
            .expect("devia detetar a cena escura");
        assert!((post.start - 5950.0).abs() <= 15.0, "início {}", post.start);
    }

    #[test]
    fn cena_encontrada_pelas_legendas() {
        // Créditos sem diálogo; as legendas voltam já dentro da cena, depois
        // de um corte para preto. É o caso do Deadpool.
        let duration = 300.0;
        let mut samples = Vec::new();
        let mut t = 0.0;
        while t < duration {
            let size = if t >= 284.0 {
                110_000
            } else if (279.0..284.0).contains(&t) {
                1_000
            } else if t >= 120.0 {
                80_000
            } else {
                120_000
            };
            samples.push(Sample { t, size });
            t += 1.0 / 24.0;
        }
        let subs = [119.0, 289.0, 295.0];
        let post = post_from_subtitles(&subs, &samples, duration, 120.0)
            .expect("devia encontrar a cena pelas legendas");
        assert!((post.start - 279.0).abs() <= 5.0, "início {}", post.start);
        assert!((post.end - duration).abs() <= 1.0);
    }

    #[test]
    fn lacuna_de_legendas_longe_do_fim_e_ignorada() {
        let duration = 600.0;
        let samples = filme(None);
        // Lacuna de 200 s que acaba a 6 minutos do fim: pode ser uma cena sem
        // diálogo, não os créditos.
        let subs = [10.0, 30.0, 230.0, 240.0];
        assert!(post_from_subtitles(&subs, &samples, duration, 100.0).is_none());
    }

    #[test]
    fn sem_creditos_nao_ha_cena() {
        let samples = filme(None);
        assert!(post_credits(&samples, 6000.0, 5850.0, None).is_none());
    }

    #[test]
    fn confianca_depende_da_queda() {
        // Queda de ~40x: confiança alta.
        let a = analyze(&filme(Some(5850.0)), 6000.0);
        assert_eq!(confidence_for(&a, 5850.0, 6000.0, false), Confidence::High);

        // Queda suave (de 120k para 60k): baixa.
        let mut samples = filme(None);
        for s in samples.iter_mut() {
            if s.t >= 5850.0 {
                s.size = 60_000;
            }
        }
        let a = analyze(&samples, 6000.0);
        assert_eq!(confidence_for(&a, 5850.0, 6000.0, false), Confidence::Low);
    }
}
