//! Deteção do início dos créditos.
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

#[derive(Debug, Clone, Copy)]
pub struct Credits {
    pub start: f64,
    pub source: Source,
}

#[derive(Default)]
pub struct Options {
    pub manual: Option<f64>,
    pub no_scan: bool,
    pub rescan: bool,
    pub explain: bool,
}

pub fn resolve(media: &Media, opts: &Options) -> Result<Option<Credits>> {
    if let Some(start) = opts.manual {
        return Ok(Some(Credits {
            start,
            source: Source::Manual,
        }));
    }
    if let Some(start) = cache::read_sidecar(&media.path)? {
        return Ok(Some(Credits {
            start,
            source: Source::Manual,
        }));
    }
    if let Some(ch) = named_chapter(media) {
        return Ok(Some(Credits {
            start: ch.start,
            source: Source::Chapter,
        }));
    }
    if !opts.rescan {
        if let Some(entry) = cache::get(&media.path) {
            return Ok(Some(Credits {
                start: entry.start,
                source: Source::from_key(&entry.source),
            }));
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
    if let Some(ch) = nearest_chapter(media, start, 20.0) {
        start = ch.start;
        source = Source::ChapterBitrate;
    }
    if start <= media.duration * 0.5 || start >= media.duration {
        return Ok(None);
    }

    cache::put(
        &media.path,
        cache::Entry {
            start,
            source: source.key().to_string(),
        },
    )?;
    Ok(Some(Credits { start, source }))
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
    "fim",
    "the end",
    "outro",
];

fn is_credits_title(title: &str) -> bool {
    let tokens = normalize(title);
    if tokens.is_empty() {
        return false;
    }
    PHRASES.iter().any(|p| {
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
        if after_is_low(&bps, &counts, i, sustained) {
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

/// Confirma que, a partir de `i`, o nível se mantém baixo até ao fim
/// (tolerando até 2 buckets "claros", ex.: o logotipo do canal).
fn after_is_low(bps: &[f64], counts: &[u32], i: usize, thr: f64) -> bool {
    let mut over = 0;
    for j in i..bps.len() {
        if counts[j] == 0 {
            continue;
        }
        if bps[j] >= thr {
            over += 1;
            if over > 2 {
                return false;
            }
        } else {
            over = 0;
        }
    }
    true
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
            "The End",
            "Fim",
        ] {
            assert!(is_credits_title(t), "devia reconhecer: {t}");
        }
        for t in [
            "Intro",
            "Main Title / Perfect Day",
            "Chapter 08",
            "Scene 02",
            "Finale",
        ] {
            assert!(!is_credits_title(t), "não devia reconhecer: {t}");
        }
    }

    fn filme(credits: Option<f64>) -> Vec<Sample> {
        let duration = 6000.0;
        let mut out = Vec::new();
        let mut t = 0.0;
        while t < duration {
            let base = if (t as i64 / 10) % 3 == 0 {
                40_000u32
            } else {
                120_000
            };
            let size = match credits {
                Some(c) if t >= c => 3_000,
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
}
