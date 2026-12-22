//! Leitor nativo de MP4/ISO-BMFF: duração, capítulos e tamanho das amostras.
//!
//! Tudo o que interessa está no `moov`, por isso não se lê o `mdat`.

use crate::media::{Chapter, Sample, TrackKind};
use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

struct R {
    f: File,
    pos: u64,
    len: u64,
}

impl R {
    fn open(path: &Path) -> Result<Self> {
        let f =
            File::open(path).with_context(|| format!("não consigo abrir {}", path.display()))?;
        let len = f.metadata()?.len();
        Ok(Self { f, pos: 0, len })
    }

    fn seek(&mut self, p: u64) -> Result<()> {
        if p != self.pos {
            self.f.seek(SeekFrom::Start(p))?;
            self.pos = p;
        }
        Ok(())
    }

    fn read_exact(&mut self, out: &mut [u8]) -> Result<()> {
        self.f.read_exact(out)?;
        self.pos += out.len() as u64;
        Ok(())
    }

    fn u8(&mut self) -> Result<u8> {
        let mut b = [0u8; 1];
        self.read_exact(&mut b)?;
        Ok(b[0])
    }

    fn u24(&mut self) -> Result<u32> {
        let mut b = [0u8; 3];
        self.read_exact(&mut b)?;
        Ok(u32::from_be_bytes([0, b[0], b[1], b[2]]))
    }

    fn u32(&mut self) -> Result<u32> {
        let mut b = [0u8; 4];
        self.read_exact(&mut b)?;
        Ok(u32::from_be_bytes(b))
    }

    fn u64(&mut self) -> Result<u64> {
        let mut b = [0u8; 8];
        self.read_exact(&mut b)?;
        Ok(u64::from_be_bytes(b))
    }
}

#[derive(Debug, Clone)]
struct Bx {
    payload: u64,
    end: u64,
    typ: [u8; 4],
}

fn read_box(r: &mut R, end: u64) -> Result<Option<Bx>> {
    if r.pos + 8 > end {
        return Ok(None);
    }
    let start = r.pos;
    let size32 = r.u32()?;
    let mut typ = [0u8; 4];
    r.read_exact(&mut typ)?;
    let (size, header) = match size32 {
        0 => (end.saturating_sub(start), 8),
        1 => (r.u64()?, 16),
        n => (n as u64, 8),
    };
    if size < header {
        bail!("box '{}' inválida", String::from_utf8_lossy(&typ));
    }
    Ok(Some(Bx {
        payload: start + header,
        end: (start + size).min(end),
        typ,
    }))
}

fn next_box(r: &mut R, pos: u64, end: u64) -> Result<Option<Bx>> {
    if pos + 8 > end {
        return Ok(None);
    }
    r.seek(pos)?;
    read_box(r, end)
}

#[derive(Default)]
pub struct Mp4Track {
    pub id: u32,
    pub kind: TrackKind,
    pub codec: String,
    pub width: u32,
    pub height: u32,
    pub timescale: u32,
    pub samples: Vec<Sample>,
    pub sample_count: usize,
}

#[derive(Default)]
pub struct Mp4Info {
    pub duration: Option<f64>,
    pub movie_timescale: u32,
    pub fragment_duration: Option<(u64, u32)>,
    pub chapters: Vec<Chapter>,
    pub tracks: Vec<Mp4Track>,
    pub has_moov: bool,
}

impl Mp4Info {
    pub fn video_track(&self) -> Option<&Mp4Track> {
        self.tracks.iter().find(|t| t.kind == TrackKind::Video)
    }
}

pub fn parse(path: &Path) -> Result<Mp4Info> {
    let mut r = R::open(path)?;
    let len = r.len;
    let mut info = Mp4Info::default();
    let mut pos = 0u64;
    while pos + 8 <= len {
        r.seek(pos)?;
        let Some(b) = next_box(&mut r, pos, len)? else {
            break;
        };
        if &b.typ == b"moov" {
            info.has_moov = true;
            parse_moov(&mut r, &b, &mut info)?;
        }
        pos = b.end;
    }

    if !info.has_moov {
        return Err(anyhow::anyhow!("não encontrei a caixa 'moov'"));
    }

    if info.duration.is_none() {
        if let Some((dur, ts)) = info.fragment_duration {
            let ts = if ts > 0 { ts } else { info.movie_timescale };
            if ts > 0 && dur > 0 {
                info.duration = Some(dur as f64 / ts as f64);
            }
        }
    }
    if info.duration.is_none() {
        // Última alternativa: somar os `stts` de cada pista.
        let mut best: f64 = 0.0;
        for t in &info.tracks {
            if t.timescale > 0 {
                if let Some(last) = t.samples.last() {
                    best = best.max(last.t);
                }
            }
        }
        if best > 0.0 {
            info.duration = Some(best);
        }
    }
    Ok(info)
}

fn parse_moov(r: &mut R, b: &Bx, info: &mut Mp4Info) -> Result<()> {
    let mut pos = b.payload;
    while let Some(c) = next_box(r, pos, b.end)? {
        match &c.typ {
            b"mvhd" => parse_mvhd(r, &c, info)?,
            b"trak" => {
                if let Some(t) = parse_trak(r, &c)? {
                    info.tracks.push(t);
                }
            }
            b"udta" => parse_udta(r, &c, info)?,
            b"mvex" => parse_mvex(r, &c, info)?,
            _ => {}
        }
        pos = c.end;
    }
    Ok(())
}

fn parse_mvhd(r: &mut R, b: &Bx, info: &mut Mp4Info) -> Result<()> {
    r.seek(b.payload)?;
    let version = r.u8()?;
    r.u24()?;
    let (ts, dur) = if version == 1 {
        r.u64()?;
        r.u64()?;
        let ts = r.u32()?;
        let dur = r.u64()?;
        (ts, dur)
    } else {
        r.u32()?;
        r.u32()?;
        let ts = r.u32()?;
        let dur = r.u32()? as u64;
        (ts, dur)
    };
    info.movie_timescale = ts;
    let unknown = if version == 1 {
        u64::MAX
    } else {
        u32::MAX as u64
    };
    if ts > 0 && dur > 0 && dur != unknown {
        info.duration = Some(dur as f64 / ts as f64);
    }
    Ok(())
}

fn parse_mvex(r: &mut R, b: &Bx, info: &mut Mp4Info) -> Result<()> {
    let mut pos = b.payload;
    while let Some(c) = next_box(r, pos, b.end)? {
        if &c.typ == b"mehd" {
            r.seek(c.payload)?;
            let version = r.u8()?;
            r.u24()?;
            let dur = if version == 1 {
                r.u64()?
            } else {
                r.u32()? as u64
            };
            info.fragment_duration = Some((dur, 0));
        }
        pos = c.end;
    }
    Ok(())
}

fn parse_udta(r: &mut R, b: &Bx, info: &mut Mp4Info) -> Result<()> {
    let mut pos = b.payload;
    while let Some(c) = next_box(r, pos, b.end)? {
        if &c.typ == b"chpl" {
            parse_chpl(r, &c, info)?;
        }
        pos = c.end;
    }
    Ok(())
}

/// Capítulos estilo Nero: versão 1 (o mais comum) e a variante com contagem u32.
fn parse_chpl(r: &mut R, b: &Bx, info: &mut Mp4Info) -> Result<()> {
    r.seek(b.payload)?;
    let _version = r.u8()?;
    let _flags = r.u24()?;
    if b.end <= r.pos {
        return Ok(());
    }
    let mut data = vec![0u8; (b.end - r.pos) as usize];
    r.read_exact(&mut data)?;

    // Layout clássico: 4 bytes reservados, 1 byte de contagem.
    if data.len() >= 5 {
        let count = data[4] as usize;
        if let Some(chaps) = decode_chpl(&data[5..], count) {
            if !chaps.is_empty() {
                info.chapters = with_ends(chaps);
                return Ok(());
            }
        }
    }
    // Variante: contagem em u32.
    if data.len() >= 4 {
        let count = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
        if count > 0 && count < 4096 {
            if let Some(chaps) = decode_chpl(&data[4..], count) {
                if !chaps.is_empty() {
                    info.chapters = with_ends(chaps);
                }
            }
        }
    }
    Ok(())
}

fn decode_chpl(mut data: &[u8], count: usize) -> Option<Vec<Chapter>> {
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        if data.len() < 9 {
            return None;
        }
        let start = u64::from_be_bytes(data[0..8].try_into().ok()?) as f64 / 1e7;
        let len = data[8] as usize;
        if data.len() < 9 + len {
            return None;
        }
        let title = String::from_utf8_lossy(&data[9..9 + len]).into_owned();
        out.push(Chapter {
            start,
            end: None,
            title,
            hidden: false,
        });
        data = &data[9 + len..];
    }
    Some(out)
}

fn with_ends(mut chaps: Vec<Chapter>) -> Vec<Chapter> {
    chaps.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap());
    for i in 0..chaps.len().saturating_sub(1) {
        chaps[i].end = Some(chaps[i + 1].start);
    }
    chaps
}

fn parse_trak(r: &mut R, b: &Bx) -> Result<Option<Mp4Track>> {
    let mut t = Mp4Track {
        kind: TrackKind::Other,
        ..Default::default()
    };
    let mut stts: Vec<(u32, u32)> = Vec::new();
    let mut sizes: Vec<u32> = Vec::new();
    let mut uniform: Option<u32> = None;
    let mut handler = [0u8; 4];

    let mut pos = b.payload;
    while let Some(c) = next_box(r, pos, b.end)? {
        match &c.typ {
            b"tkhd" => {
                r.seek(c.payload)?;
                let version = r.u8()?;
                r.u24()?;
                if version == 1 {
                    r.u64()?;
                    r.u64()?;
                    t.id = r.u32()?;
                } else {
                    r.u32()?;
                    r.u32()?;
                    t.id = r.u32()?;
                }
            }
            b"mdia" => {
                let mut p = c.payload;
                while let Some(m) = next_box(r, p, c.end)? {
                    match &m.typ {
                        b"mdhd" => {
                            r.seek(m.payload)?;
                            let version = r.u8()?;
                            r.u24()?;
                            if version == 1 {
                                r.u64()?;
                                r.u64()?;
                                t.timescale = r.u32()?;
                            } else {
                                r.u32()?;
                                r.u32()?;
                                t.timescale = r.u32()?;
                            }
                        }
                        b"hdlr" => {
                            r.seek(m.payload)?;
                            r.u8()?;
                            r.u24()?;
                            r.u32()?;
                            r.read_exact(&mut handler)?;
                        }
                        b"minf" => {
                            let mut q = m.payload;
                            while let Some(n) = next_box(r, q, m.end)? {
                                if &n.typ == b"stbl" {
                                    let mut s = n.payload;
                                    while let Some(x) = next_box(r, s, n.end)? {
                                        match &x.typ {
                                            b"stsd" => {
                                                // version/flags + entry_count (8) + size do
                                                // SampleEntry (4) = offset do fourcc.
                                                r.seek(x.payload + 12)?;
                                                let mut fmt = [0u8; 4];
                                                r.read_exact(&mut fmt)?;
                                                t.codec =
                                                    String::from_utf8_lossy(&fmt).into_owned();
                                                if handler == *b"vide" {
                                                    // VisualSampleEntry: width/height 40 bytes
                                                    // depois do início do payload do stsd.
                                                    r.seek(x.payload + 40)?;
                                                    t.width = r.u16_be()? as u32;
                                                    t.height = r.u16_be()? as u32;
                                                }
                                            }
                                            b"stts" => stts = read_stts(r, &x)?,
                                            b"stsz" => {
                                                let (u, v) = read_stsz(r, &x)?;
                                                uniform = u;
                                                sizes = v;
                                            }
                                            _ => {}
                                        }
                                        s = x.end;
                                    }
                                }
                                q = n.end;
                            }
                        }
                        _ => {}
                    }
                    p = m.end;
                }
            }
            _ => {}
        }
        pos = c.end;
    }

    t.kind = match &handler {
        b"vide" => TrackKind::Video,
        b"soun" => TrackKind::Audio,
        b"subt" | b"sbtl" => TrackKind::Subtitle,
        _ => TrackKind::Other,
    };

    if t.kind == TrackKind::Video && t.timescale > 0 && !stts.is_empty() {
        t.samples = build_samples(&stts, uniform, &sizes, t.timescale);
        t.sample_count = t.samples.len();
    }
    if t.id == 0 {
        return Ok(None);
    }
    Ok(Some(t))
}

impl R {
    fn u16_be(&mut self) -> Result<u16> {
        let mut b = [0u8; 2];
        self.read_exact(&mut b)?;
        Ok(u16::from_be_bytes(b))
    }
}

fn read_stts(r: &mut R, b: &Bx) -> Result<Vec<(u32, u32)>> {
    r.seek(b.payload)?;
    r.u8()?;
    r.u24()?;
    let count = r.u32()? as usize;
    if count > 1_000_000 {
        bail!("stts com {count} entradas");
    }
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let n = r.u32()?;
        let d = r.u32()?;
        out.push((n, d));
    }
    Ok(out)
}

fn read_stsz(r: &mut R, b: &Bx) -> Result<(Option<u32>, Vec<u32>)> {
    r.seek(b.payload)?;
    r.u8()?;
    r.u24()?;
    let sample_size = r.u32()?;
    let count = r.u32()? as usize;
    if sample_size != 0 {
        return Ok((Some(sample_size), Vec::new()));
    }
    if count > 10_000_000 {
        bail!("stsz com {count} amostras");
    }
    let mut sizes = Vec::with_capacity(count);
    for _ in 0..count {
        sizes.push(r.u32()?);
    }
    Ok((None, sizes))
}

fn build_samples(
    stts: &[(u32, u32)],
    uniform: Option<u32>,
    sizes: &[u32],
    timescale: u32,
) -> Vec<Sample> {
    let count: usize = stts.iter().map(|(n, _)| *n as usize).sum();
    let mut out = Vec::with_capacity(count);
    let mut t = 0.0f64;
    let mut i = 0usize;
    for (n, delta) in stts {
        let dt = *delta as f64 / timescale as f64;
        for _ in 0..*n {
            let size = match uniform {
                Some(s) => s,
                None => *sizes.get(i).unwrap_or(&0),
            };
            out.push(Sample { t, size });
            t += dt;
            i += 1;
        }
    }
    out
}
