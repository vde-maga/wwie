//! Leitor nativo de Matroska: duração, capítulos, pistas e tamanho dos blocos.

use crate::ebml::{read_vint_value, Ebml, Elem};
use crate::media::{Chapter, Sample, TrackKind};
use anyhow::{anyhow, Result};
use std::path::Path;

const ID_SEGMENT: u64 = 0x1853_8067;
const ID_SEEK_HEAD: u64 = 0x114D_9B74;
const ID_SEEK: u64 = 0x4DBB;
const ID_SEEK_ID: u64 = 0x53AB;
const ID_SEEK_POSITION: u64 = 0x53AC;
const ID_INFO: u64 = 0x1549_A966;
const ID_TRACKS: u64 = 0x1654_AE6B;
const ID_CHAPTERS: u64 = 0x1043_A770;
const ID_CUES: u64 = 0x1C53_BB6B;
const ID_CLUSTER: u64 = 0x1F43_B675;

const ID_TIMESTAMP_SCALE: u64 = 0x2A_D7_B1;
const ID_DURATION: u64 = 0x4489;
const ID_TITLE: u64 = 0x7BA9;

const ID_TRACK_ENTRY: u64 = 0xAE;
const ID_TRACK_NUMBER: u64 = 0xD7;
const ID_TRACK_TYPE: u64 = 0x83;
const ID_CODEC_ID: u64 = 0x86;
const ID_LANGUAGE: u64 = 0x22_B5_9C;
const ID_TRACK_NAME: u64 = 0x536E;
const ID_VIDEO: u64 = 0xE0;
const ID_PIXEL_WIDTH: u64 = 0xB0;
const ID_PIXEL_HEIGHT: u64 = 0xBA;

const ID_EDITION_ENTRY: u64 = 0x45B9;
const ID_EDITION_HIDDEN: u64 = 0x45BD;
const ID_CHAPTER_ATOM: u64 = 0xB6;
const ID_CHAPTER_TIME_START: u64 = 0x91;
const ID_CHAPTER_TIME_END: u64 = 0x92;
const ID_CHAPTER_HIDDEN: u64 = 0x98;
const ID_CHAPTER_DISPLAY: u64 = 0x80;
const ID_CHAP_STRING: u64 = 0x85;

const ID_CLUSTER_TIMESTAMP: u64 = 0xE7;
const ID_SIMPLE_BLOCK: u64 = 0xA3;
const ID_BLOCK_GROUP: u64 = 0xA0;
const ID_BLOCK: u64 = 0xA1;

const ID_CUE_POINT: u64 = 0xBB;
const ID_CUE_TIME: u64 = 0xB3;
const ID_CUE_TRACK_POSITIONS: u64 = 0xB7;
const ID_CUE_CLUSTER_POSITION: u64 = 0xF1;

#[derive(Debug, Default)]
pub struct MkvTrack {
    pub number: u64,
    pub kind: TrackKind,
    pub codec: String,
    pub language: Option<String>,
    pub name: Option<String>,
    pub width: u32,
    pub height: u32,
}

pub struct MkvInfo {
    pub timestamp_scale: u64,
    /// Duração em unidades de timestamp (converter com `scale_secs`).
    pub duration_raw: Option<f64>,
    pub title: Option<String>,
    pub chapters: Vec<Chapter>,
    pub tracks: Vec<MkvTrack>,
    pub segment_data_start: u64,
    /// (tempo em segundos, offset absoluto do Cluster)
    pub cues: Vec<(f64, u64)>,
}

impl MkvInfo {
    pub fn scale_secs(&self) -> f64 {
        self.timestamp_scale as f64 / 1e9
    }

    pub fn duration(&self) -> Option<f64> {
        self.duration_raw.map(|d| d * self.scale_secs())
    }

    pub fn video_track(&self) -> Option<&MkvTrack> {
        self.tracks.iter().find(|t| t.kind == TrackKind::Video)
    }
}

pub fn parse(path: &Path) -> Result<MkvInfo> {
    let mut e = Ebml::open(path)?;
    let mut info = MkvInfo {
        timestamp_scale: 1_000_000,
        duration_raw: None,
        title: None,
        chapters: Vec::new(),
        tracks: Vec::new(),
        segment_data_start: 0,
        cues: Vec::new(),
    };

    let mut found_segment = false;
    loop {
        let Some(el) = e.elem()? else { break };
        match el.id {
            ID_SEGMENT => {
                found_segment = true;
                info.segment_data_start = el.payload;
                info.duration_raw = None;
                let end = el.size.map(|s| el.payload + s);
                let mut editions: Vec<(bool, Vec<Chapter>)> = Vec::new();
                segment(&mut e, &mut info, &mut editions, end)?;
                let chosen = editions
                    .iter()
                    .position(|(hidden, _)| !hidden)
                    .or(if editions.is_empty() { None } else { Some(0) });
                if let Some(i) = chosen {
                    info.chapters = std::mem::take(&mut editions[i].1);
                }
                // Um ficheiro tem um só segmento; não continuar a ler o resto.
                break;
            }
            _ => e.skip(&el)?,
        }
    }
    if !found_segment {
        return Err(anyhow!("não encontrei o segmento Matroska"));
    }
    Ok(info)
}

fn segment(
    e: &mut Ebml,
    info: &mut MkvInfo,
    editions: &mut Vec<(bool, Vec<Chapter>)>,
    end: Option<u64>,
) -> Result<()> {
    let mut seeks: Vec<(u64, u64)> = Vec::new();
    let mut parsed_info = false;
    let mut parsed_tracks = false;
    let mut parsed_chapters = false;
    let mut parsed_cues = false;
    let mut first_cluster = None;

    // Os metadados vivem no início; para no primeiro Cluster.
    loop {
        if let Some(end) = end {
            if e.pos() >= end {
                break;
            }
        }
        let Some(el) = e.elem()? else { break };
        match el.id {
            ID_SEEK_HEAD => parse_seek_head(e, &el, &mut seeks)?,
            ID_INFO => {
                parse_info(e, info, &el)?;
                parsed_info = true;
            }
            ID_TRACKS => {
                parse_tracks(e, info, &el)?;
                parsed_tracks = true;
            }
            ID_CHAPTERS => {
                parse_chapters(e, editions, &el)?;
                parsed_chapters = true;
            }
            ID_CUES => {
                parse_cues(e, info, &el)?;
                parsed_cues = true;
            }
            ID_CLUSTER => {
                first_cluster = Some(el.start);
                break;
            }
            _ => e.skip(&el)?,
        }
    }

    // Com SeekHead, saltamos diretamente para o que falta (tipicamente as Cues,
    // no fim do ficheiro).
    if !seeks.is_empty() {
        for (id, off) in seeks {
            let abs = info.segment_data_start + off;
            if abs >= e.file_len() {
                continue;
            }
            match id {
                ID_INFO if !parsed_info => {
                    e.seek(abs)?;
                    if let Some(t) = e.elem()? {
                        if t.id == ID_INFO {
                            parse_info(e, info, &t)?;
                            parsed_info = true;
                        }
                    }
                }
                ID_TRACKS if !parsed_tracks => {
                    e.seek(abs)?;
                    if let Some(t) = e.elem()? {
                        if t.id == ID_TRACKS {
                            parse_tracks(e, info, &t)?;
                            parsed_tracks = true;
                        }
                    }
                }
                ID_CHAPTERS if !parsed_chapters => {
                    e.seek(abs)?;
                    if let Some(t) = e.elem()? {
                        if t.id == ID_CHAPTERS {
                            parse_chapters(e, editions, &t)?;
                            parsed_chapters = true;
                        }
                    }
                }
                ID_CUES if !parsed_cues => {
                    e.seek(abs)?;
                    if let Some(t) = e.elem()? {
                        if t.id == ID_CUES {
                            parse_cues(e, info, &t)?;
                            parsed_cues = true;
                        }
                    }
                }
                _ => {}
            }
        }
        return Ok(());
    }

    // Sem SeekHead: varrer o resto à procura do que falta (raro).
    if let Some(start) = first_cluster {
        e.seek(start)?;
        loop {
            if let Some(end) = end {
                if e.pos() >= end {
                    break;
                }
            }
            let Some(el) = e.elem()? else { break };
            match el.id {
                ID_CHAPTERS if !parsed_chapters => {
                    parse_chapters(e, editions, &el)?;
                    parsed_chapters = true;
                }
                ID_CUES if !parsed_cues => {
                    parse_cues(e, info, &el)?;
                    parsed_cues = true;
                }
                _ => e.skip(&el)?,
            }
        }
    }
    Ok(())
}

fn parse_seek_head(e: &mut Ebml, el: &Elem, seeks: &mut Vec<(u64, u64)>) -> Result<()> {
    let end = e.payload_end(el)?;
    while e.pos() < end {
        let Some(c) = e.elem()? else { break };
        if c.id != ID_SEEK {
            e.skip(&c)?;
            continue;
        }
        let send = e.payload_end(&c)?;
        let mut id = None;
        let mut offset = None;
        while e.pos() < send {
            let Some(x) = e.elem()? else { break };
            match x.id {
                ID_SEEK_ID => {
                    let n = x.size.unwrap_or(0) as usize;
                    if n > 0 && n <= 4 {
                        let mut buf = vec![0u8; n];
                        e.r.read_exact(&mut buf)?;
                        let mut v = 0u64;
                        for b in buf {
                            v = (v << 8) | b as u64;
                        }
                        id = Some(v);
                    } else {
                        e.skip(&x)?;
                    }
                }
                ID_SEEK_POSITION => offset = Some(e.uint(x.size.unwrap_or(0))?),
                _ => e.skip(&x)?,
            }
        }
        e.seek(send)?;
        if let (Some(id), Some(off)) = (id, offset) {
            seeks.push((id, off));
        }
    }
    e.seek(end)?;
    Ok(())
}

fn parse_info(e: &mut Ebml, info: &mut MkvInfo, el: &Elem) -> Result<()> {
    let end = e.payload_end(el)?;
    while e.pos() < end {
        let Some(c) = e.elem()? else { break };
        match c.id {
            ID_TIMESTAMP_SCALE => info.timestamp_scale = e.uint(c.size.unwrap_or(0))?,
            ID_DURATION => info.duration_raw = Some(e.float(c.size.unwrap_or(0))?),
            ID_TITLE => info.title = Some(e.string(c.size.unwrap_or(0))?),
            _ => e.skip(&c)?,
        }
    }
    e.seek(end)?;
    Ok(())
}

fn parse_tracks(e: &mut Ebml, info: &mut MkvInfo, el: &Elem) -> Result<()> {
    let end = e.payload_end(el)?;
    while e.pos() < end {
        let Some(c) = e.elem()? else { break };
        if c.id == ID_TRACK_ENTRY {
            if let Some(t) = parse_track_entry(e, &c)? {
                info.tracks.push(t);
            }
        } else {
            e.skip(&c)?;
        }
    }
    e.seek(end)?;
    Ok(())
}

fn parse_track_entry(e: &mut Ebml, el: &Elem) -> Result<Option<MkvTrack>> {
    let end = e.payload_end(el)?;
    let mut t = MkvTrack {
        number: 0,
        kind: TrackKind::Other,
        codec: String::new(),
        language: None,
        name: None,
        width: 0,
        height: 0,
    };
    let mut kind_num = 0u64;
    while e.pos() < end {
        let Some(c) = e.elem()? else { break };
        match c.id {
            ID_TRACK_NUMBER => t.number = e.uint(c.size.unwrap_or(0))?,
            ID_TRACK_TYPE => kind_num = e.uint(c.size.unwrap_or(0))?,
            ID_CODEC_ID => t.codec = e.string(c.size.unwrap_or(0))?,
            ID_LANGUAGE => t.language = Some(e.string(c.size.unwrap_or(0))?),
            ID_TRACK_NAME => t.name = Some(e.string(c.size.unwrap_or(0))?),
            ID_VIDEO => {
                let vend = e.payload_end(&c)?;
                while e.pos() < vend {
                    let Some(v) = e.elem()? else { break };
                    match v.id {
                        ID_PIXEL_WIDTH => t.width = e.uint(v.size.unwrap_or(0))? as u32,
                        ID_PIXEL_HEIGHT => t.height = e.uint(v.size.unwrap_or(0))? as u32,
                        _ => e.skip(&v)?,
                    }
                }
                e.seek(vend)?;
            }
            _ => e.skip(&c)?,
        }
    }
    e.seek(end)?;
    t.kind = match kind_num {
        1 => TrackKind::Video,
        2 => TrackKind::Audio,
        17 => TrackKind::Subtitle,
        _ => TrackKind::Other,
    };
    if t.number == 0 {
        return Ok(None);
    }
    Ok(Some(t))
}

fn parse_chapters(e: &mut Ebml, editions: &mut Vec<(bool, Vec<Chapter>)>, el: &Elem) -> Result<()> {
    let end = e.payload_end(el)?;
    while e.pos() < end {
        let Some(c) = e.elem()? else { break };
        if c.id == ID_EDITION_ENTRY {
            let eend = e.payload_end(&c)?;
            let mut atoms = Vec::new();
            let mut hidden = false;
            while e.pos() < eend {
                let Some(x) = e.elem()? else { break };
                match x.id {
                    ID_EDITION_HIDDEN => hidden = e.uint(x.size.unwrap_or(0))? != 0,
                    ID_CHAPTER_ATOM => atoms.push(parse_chapter_atom(e, &x)?),
                    _ => e.skip(&x)?,
                }
            }
            e.seek(eend)?;
            if !atoms.is_empty() {
                editions.push((hidden, atoms));
            }
        } else {
            e.skip(&c)?;
        }
    }
    e.seek(end)?;
    Ok(())
}

fn parse_chapter_atom(e: &mut Ebml, el: &Elem) -> Result<Chapter> {
    let end = e.payload_end(el)?;
    let mut ch = Chapter {
        start: 0.0,
        end: None,
        title: String::new(),
        hidden: false,
    };
    let mut start_ns = 0u64;
    let mut end_ns = None;
    while e.pos() < end {
        let Some(c) = e.elem()? else { break };
        match c.id {
            ID_CHAPTER_TIME_START => start_ns = e.uint(c.size.unwrap_or(0))?,
            ID_CHAPTER_TIME_END => end_ns = Some(e.uint(c.size.unwrap_or(0))?),
            ID_CHAPTER_HIDDEN => ch.hidden = e.uint(c.size.unwrap_or(0))? != 0,
            ID_CHAPTER_DISPLAY => {
                let dend = e.payload_end(&c)?;
                while e.pos() < dend {
                    let Some(d) = e.elem()? else { break };
                    match d.id {
                        ID_CHAP_STRING => ch.title = e.string(d.size.unwrap_or(0))?,
                        _ => e.skip(&d)?,
                    }
                }
                e.seek(dend)?;
            }
            _ => e.skip(&c)?,
        }
    }
    e.seek(end)?;
    ch.start = start_ns as f64 / 1e9;
    ch.end = end_ns.map(|v| v as f64 / 1e9);
    Ok(ch)
}

fn parse_cues(e: &mut Ebml, info: &mut MkvInfo, el: &Elem) -> Result<()> {
    let end = e.payload_end(el)?;
    let scale = info.timestamp_scale as f64 / 1e9;
    while e.pos() < end {
        let Some(c) = e.elem()? else { break };
        if c.id != ID_CUE_POINT {
            e.skip(&c)?;
            continue;
        }
        let cend = e.payload_end(&c)?;
        let mut time = None;
        let mut cluster = None;
        while e.pos() < cend {
            let Some(x) = e.elem()? else { break };
            match x.id {
                ID_CUE_TIME => time = Some(e.uint(x.size.unwrap_or(0))?),
                ID_CUE_TRACK_POSITIONS => {
                    let pend = e.payload_end(&x)?;
                    while e.pos() < pend {
                        let Some(p) = e.elem()? else { break };
                        if p.id == ID_CUE_CLUSTER_POSITION {
                            if cluster.is_none() {
                                cluster = Some(e.uint(p.size.unwrap_or(0))?);
                            } else {
                                e.skip(&p)?;
                            }
                        } else {
                            e.skip(&p)?;
                        }
                    }
                    e.seek(pend)?;
                }
                _ => e.skip(&x)?,
            }
        }
        e.seek(cend)?;
        if let (Some(t), Some(pos)) = (time, cluster) {
            info.cues
                .push((t as f64 * scale, info.segment_data_start + pos));
        }
    }
    e.seek(end)?;
    info.cues.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
    Ok(())
}

/// Devolve os tamanhos dos frames de vídeo entre `t0` e `t1` (segundos).
pub fn samples_in_range(path: &Path, info: &MkvInfo, t0: f64, t1: f64) -> Result<Vec<Sample>> {
    Ok(scan_range(path, info, t0, t1, true, false)?.video)
}

/// Instantes dos eventos das pistas de legendas (todas, para não depender de
/// qual é a "principal").
pub fn subtitle_times(path: &Path, info: &MkvInfo, t0: f64, t1: f64) -> Result<Vec<f64>> {
    if !info.tracks.iter().any(|t| t.kind == TrackKind::Subtitle) {
        return Ok(Vec::new());
    }
    Ok(scan_range(path, info, t0, t1, false, true)?.subs)
}

struct Scan {
    video: Vec<Sample>,
    subs: Vec<f64>,
}

fn scan_range(
    path: &Path,
    info: &MkvInfo,
    t0: f64,
    t1: f64,
    want_video: bool,
    want_subs: bool,
) -> Result<Scan> {
    let track = info
        .video_track()
        .ok_or_else(|| anyhow!("o ficheiro não tem pista de vídeo"))?;
    let track_number = track.number;
    let scale = info.scale_secs();
    let mut out = Scan {
        video: Vec::new(),
        subs: Vec::new(),
    };
    if scale <= 0.0 {
        return Ok(out);
    }
    let sub_tracks: Vec<u64> = if want_subs {
        info.tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Subtitle)
            .map(|t| t.number)
            .collect()
    } else {
        Vec::new()
    };

    let mut e = Ebml::open(path)?;

    // As Cues só apontam para clusters que começam com keyframes (tipicamente 1
    // em cada 4). Servem para saltar para perto de `t0`; a partir daí é preciso
    // ler os clusters sequencialmente, senão perdem-se 3/4 dos frames.
    let mut pos = if info.cues.is_empty() {
        scan_cluster_offsets(&mut e, info, t0, t1)?
            .first()
            .map(|(off, _)| *off)
            .unwrap_or(info.segment_data_start)
    } else {
        info.cues
            .iter()
            .rfind(|(t, _)| *t <= t0 + 0.5)
            .or_else(|| info.cues.first())
            .map(|(_, off)| *off)
            .unwrap_or(info.segment_data_start)
    };

    loop {
        e.seek(pos)?;
        let Some(cluster) = e.elem()? else { break };
        let Some(size) = cluster.size else { break };
        if cluster.id != ID_CLUSTER {
            // Cues, Tags, etc. no meio do segmento: saltar.
            pos = cluster.payload + size;
            continue;
        }
        let known_end = cluster.payload + size;
        let mut ts = 0u64;
        let mut beyond = false;
        loop {
            if e.pos() >= known_end {
                break;
            }
            let Some(c) = e.elem()? else { break };
            match c.id {
                ID_CLUSTER_TIMESTAMP => {
                    ts = e.uint(c.size.unwrap_or(0))?;
                    if ts as f64 * scale > t1 + 15.0 {
                        beyond = true;
                        break;
                    }
                }
                ID_SIMPLE_BLOCK => block_sample(
                    &mut e,
                    &c,
                    ts,
                    track_number,
                    &sub_tracks,
                    want_video,
                    scale,
                    &mut out.video,
                    &mut out.subs,
                )?,
                ID_BLOCK_GROUP => block_group(
                    &mut e,
                    &c,
                    ts,
                    track_number,
                    &sub_tracks,
                    want_video,
                    scale,
                    &mut out.video,
                    &mut out.subs,
                )?,
                _ => {
                    // Filhos desconhecidos (CRC-32, Void, …) saltam-se; parar
                    // aqui perderia todos os blocos deste cluster.
                    e.skip(&c)?;
                }
            }
        }
        pos = known_end;
        if beyond {
            break;
        }
    }
    out.video.retain(|s| s.t >= t0 - 1.0 && s.t <= t1 + 1.0);
    out.video.sort_by(|a, b| a.t.partial_cmp(&b.t).unwrap());
    out.subs.retain(|t| *t >= t0 && *t <= t1);
    out.subs.sort_by(|a, b| a.partial_cmp(b).unwrap());
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn block_group(
    e: &mut Ebml,
    el: &Elem,
    ts: u64,
    track: u64,
    sub_tracks: &[u64],
    want_video: bool,
    scale: f64,
    out: &mut Vec<Sample>,
    subs: &mut Vec<f64>,
) -> Result<()> {
    let end = e.payload_end(el)?;
    while e.pos() < end {
        let Some(c) = e.elem()? else { break };
        if c.id == ID_BLOCK {
            block_sample(e, &c, ts, track, sub_tracks, want_video, scale, out, subs)?;
        } else {
            e.skip(&c)?;
        }
    }
    e.seek(end)?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn block_sample(
    e: &mut Ebml,
    el: &Elem,
    cluster_ts: u64,
    track: u64,
    sub_tracks: &[u64],
    want_video: bool,
    scale: f64,
    out: &mut Vec<Sample>,
    subs: &mut Vec<f64>,
) -> Result<()> {
    let Some(size) = el.size else {
        return Err(anyhow!("bloco sem tamanho"));
    };
    if size < 4 {
        e.seek(el.payload + size)?;
        return Ok(());
    }
    let payload = el.payload;
    let (tn, len) = read_vint_value(&mut e.r)?;
    let header = len as u64 + 3;
    if size < header {
        e.seek(payload + size)?;
        return Ok(());
    }
    let mut tb = [0u8; 2];
    e.r.read_exact(&mut tb)?;
    let _flags = e.r.byte()?.ok_or_else(|| anyhow!("bloco truncado"))?;
    let timecode = i16::from_be_bytes(tb) as f64;
    if size > header {
        let t = cluster_ts as f64 * scale + timecode * scale;
        if tn == track {
            if want_video {
                out.push(Sample {
                    t,
                    size: (size - header) as u32,
                });
            }
        } else if sub_tracks.contains(&tn) {
            subs.push(t);
        }
    }
    e.seek(payload + size)?;
    Ok(())
}

/// Sem Cues: percorre os cabeçalhos de todos os clusters (saltando payloads).
fn scan_cluster_offsets(e: &mut Ebml, info: &MkvInfo, t0: f64, t1: f64) -> Result<Vec<(u64, f64)>> {
    let scale = info.scale_secs();
    let mut out = Vec::new();
    let mut pos = info.segment_data_start;
    let file_len = e.file_len();
    while pos + 8 < file_len {
        e.seek(pos)?;
        let Some(el) = e.elem()? else { break };
        match el.size {
            Some(size) => {
                if el.id == ID_CLUSTER && size > 0 {
                    let end = el.payload + size;
                    let mut ts = None;
                    let mut p = el.payload;
                    // O Timestamp é normalmente o primeiro filho do cluster.
                    for _ in 0..4 {
                        if p >= end {
                            break;
                        }
                        e.seek(p)?;
                        let Some(c) = e.elem()? else { break };
                        if c.id == ID_CLUSTER_TIMESTAMP {
                            ts = Some(e.uint(c.size.unwrap_or(0))?);
                            break;
                        }
                        match c.size {
                            Some(s) => p = c.payload + s,
                            None => break,
                        }
                    }
                    if let Some(ts) = ts {
                        let t = ts as f64 * scale;
                        if t > t1 + 15.0 {
                            break;
                        }
                        if t + 15.0 >= t0 {
                            out.push((el.start, t));
                        }
                    }
                }
                pos = el.payload + size;
            }
            None => break,
        }
    }
    Ok(out)
}
