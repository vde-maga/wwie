//! Modelo comum aos dois containers.

use crate::mkv::MkvInfo;
use crate::mp4::Mp4Info;
use anyhow::{bail, Context, Result};
use std::fs::File;
use std::io::Read;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TrackKind {
    Video,
    Audio,
    Subtitle,
    #[default]
    Other,
}

#[derive(Debug, Clone)]
pub struct Chapter {
    pub start: f64,
    pub end: Option<f64>,
    pub title: String,
    pub hidden: bool,
}

#[derive(Debug, Clone, Copy)]
pub struct Sample {
    /// Instante (segundos desde o início).
    pub t: f64,
    /// Tamanho do frame em bytes.
    pub size: u32,
}

#[derive(Debug)]
pub struct VideoInfo {
    pub codec: String,
    pub width: u32,
    pub height: u32,
    /// Só preenchido para MP4 (o MKV é lido on-demand).
    pub samples: Vec<Sample>,
}

pub enum Source {
    Mkv(MkvInfo),
    Mp4(Mp4Info),
}

pub struct Media {
    pub path: PathBuf,
    pub container: &'static str,
    pub duration: f64,
    pub title: Option<String>,
    pub chapters: Vec<Chapter>,
    pub video: Option<VideoInfo>,
    pub audio_tracks: usize,
    pub source: Source,
}

impl Media {
    /// Amostras de vídeo entre dois instantes.
    pub fn samples_between(&self, t0: f64, t1: f64) -> Result<Vec<Sample>> {
        match &self.source {
            Source::Mp4(info) => {
                let Some(v) = self.video.as_ref() else {
                    return Ok(Vec::new());
                };
                let _ = info;
                Ok(v.samples
                    .iter()
                    .copied()
                    .filter(|s| s.t >= t0 && s.t <= t1)
                    .collect())
            }
            Source::Mkv(info) => crate::mkv::samples_in_range(&self.path, info, t0, t1),
        }
    }

    /// Instantes dos eventos de legendas (só MKV, por agora).
    pub fn subtitle_times(&self, t0: f64, t1: f64) -> Result<Vec<f64>> {
        match &self.source {
            Source::Mkv(info) => crate::mkv::subtitle_times(&self.path, info, t0, t1),
            Source::Mp4(_) => Ok(Vec::new()),
        }
    }
}

pub fn pretty_codec(codec: &str) -> String {
    let c = codec.trim_start_matches("V_").to_ascii_lowercase();
    match c.as_str() {
        "mpeg4/iso/avc" | "avc1" | "avc3" => "h264".into(),
        "mpegh/iso/hevc" | "hvc1" | "hev1" => "hevc".into(),
        "av01" | "av1" => "av1".into(),
        "vp09" | "vp9" => "vp9".into(),
        "mpeg4/iso/asp" | "mp4v" => "mpeg4".into(),
        other => other.to_string(),
    }
}

pub fn probe(path: &Path) -> Result<Media> {
    if !path.exists() {
        bail!("ficheiro não encontrado");
    }
    let mut head = [0u8; 12];
    let n = {
        let mut f = File::open(path).with_context(|| "não consigo abrir o ficheiro")?;
        f.read(&mut head).unwrap_or(0)
    };
    let is_mkv = n >= 4 && head[..4] == [0x1A, 0x45, 0xDF, 0xA3];
    let is_mp4 = n >= 8 && &head[4..8] == b"ftyp";
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();

    let looks_mp4 = is_mp4 || (!is_mkv && (ext == "mp4" || ext == "m4v" || ext == "mov"));
    let looks_mkv = is_mkv || (!is_mp4 && (ext == "mkv" || ext == "webm"));

    if looks_mkv {
        let info = crate::mkv::parse(path)?;
        let duration = info
            .duration()
            .filter(|d| *d > 0.0)
            .ok_or_else(|| anyhow::anyhow!("não encontrei a duração no MKV"))?;
        let video = info.video_track().map(|t| VideoInfo {
            codec: t.codec.clone(),
            width: t.width,
            height: t.height,
            samples: Vec::new(),
        });
        let audio_tracks = info
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .count();
        let title = info.title.clone();
        return Ok(Media {
            path: path.to_path_buf(),
            container: "mkv",
            duration,
            title,
            chapters: info.chapters.clone(),
            video,
            audio_tracks,
            source: Source::Mkv(info),
        });
    }

    if looks_mp4 {
        let info = crate::mp4::parse(path)?;
        let duration = info
            .duration
            .filter(|d| *d > 0.0)
            .ok_or_else(|| anyhow::anyhow!("não encontrei a duração no MP4"))?;
        let video = info.video_track().map(|t| VideoInfo {
            codec: t.codec.clone(),
            width: t.width,
            height: t.height,
            samples: t.samples.clone(),
        });
        let audio_tracks = info
            .tracks
            .iter()
            .filter(|t| t.kind == TrackKind::Audio)
            .count();
        return Ok(Media {
            path: path.to_path_buf(),
            container: "mp4",
            duration,
            title: None,
            chapters: info.chapters.clone(),
            video,
            audio_tracks,
            source: Source::Mp4(info),
        });
    }

    bail!("formato não reconhecido (esperava MKV ou MP4)")
}
