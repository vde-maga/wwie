mod bufread;
mod cache;
mod cli;
mod credits;
mod ebml;
mod media;
mod mkv;
mod mp4;
mod output;
mod timefmt;

use anyhow::Result;
use chrono::{Local, NaiveDateTime};
use clap::Parser;
use cli::{Cli, CreditsArg};
use credits::Confidence;
use output::{Mode, Row};
use std::path::Path;

fn main() {
    let cli = Cli::parse();
    match run(cli) {
        Ok(code) => std::process::exit(code),
        Err(e) => {
            eprintln!("wwie: {e:#}");
            std::process::exit(1);
        }
    }
}

fn run(cli: Cli) -> Result<i32> {
    if cli.clear_cache {
        cache::clear()?;
        println!("wwie: cache apagada");
        if cli.files.is_empty() {
            return Ok(0);
        }
    }
    if cli.files.len() > 1 && cli.credits_start.is_some() {
        eprintln!("wwie: --credits-start aplica-se a todos os ficheiros");
    }

    let pos = cli.pos.as_deref().map(timefmt::parse_elapsed).transpose()?;
    let base = match cli.start.as_deref() {
        Some(s) => Local::now().date_naive().and_time(timefmt::parse_clock(s)?),
        None => Local::now().naive_local(),
    };
    let manual = cli
        .credits_start
        .as_deref()
        .map(timefmt::parse_elapsed)
        .transpose()?;
    let opts = credits::Options {
        manual,
        no_scan: cli.no_scan,
        rescan: cli.rescan,
        explain: cli.explain,
        post: !cli.no_post_credits,
    };
    let mode = match cli.credits {
        CreditsArg::Both => Mode::Both,
        CreditsArg::Ignore => Mode::Ignore,
        CreditsArg::Only => Mode::Only,
    };

    let mut cursor = base;
    let mut rows = Vec::new();
    let mut failed = false;
    for (i, path) in cli.files.iter().enumerate() {
        let p = if i == 0 { pos.unwrap_or(0.0) } else { 0.0 };
        match build_row(&opts, mode, cursor, path, p) {
            Ok(row) => {
                cursor = row.end;
                rows.push(row);
            }
            Err(e) => {
                // Um ficheiro mau não deve esconder o resultado dos restantes.
                eprintln!("wwie: {}: {e:#}", path.display());
                failed = true;
            }
        }
    }

    if cli.json {
        println!("{}", serde_json::to_string_pretty(&output::to_json(&rows))?);
    } else {
        output::render(&rows, cli.exact);
    }

    let mut code = if failed { 1 } else { 0 };
    if code == 0 && cli.strict {
        let weak: Vec<&str> = rows
            .iter()
            .filter(|r| {
                !matches!(
                    r.credits_confidence,
                    Some(Confidence::Exact) | Some(Confidence::High)
                )
            })
            .map(|r| r.name.as_str())
            .collect();
        if !weak.is_empty() {
            eprintln!("wwie: baixa confiança em: {}", weak.join(", "));
            code = 2;
        }
    }
    Ok(code)
}

fn build_row(
    opts: &credits::Options,
    mode: Mode,
    cursor: NaiveDateTime,
    path: &Path,
    mut p: f64,
) -> Result<Row> {
    let media = media::probe(path)?;
    if p > media.duration {
        eprintln!(
            "wwie: --pos ({}) é maior que a duração do ficheiro; a ignorar",
            timefmt::fmt_duration(p, false)
        );
        p = 0.0;
    }

    let credits = credits::resolve(&media, opts)?;
    let end = timefmt::add_seconds(cursor, media.duration - p);

    let mut credits_start = None;
    let mut credits_len = None;
    let mut post_start = None;
    let mut post_len = None;
    let mut end_useful = None;
    let mut already = false;
    let mut remaining = (media.duration - p).max(0.0);
    let (credits_source, credits_confidence, post_exact) = match &credits {
        Some(c) => {
            credits_len = Some((media.duration - c.start).max(0.0));
            if c.start > p + 0.5 {
                credits_start = Some(timefmt::add_seconds(cursor, c.start - p));
                end_useful = credits_start;
            } else {
                already = true;
            }
            if let Some(post) = c.post {
                if post.end > p + 0.5 {
                    end_useful = Some(timefmt::add_seconds(cursor, post.end - p));
                    remaining = (post.end - p).max(0.0);
                    if post.start > p + 0.5 {
                        post_start = Some(timefmt::add_seconds(cursor, post.start - p));
                        post_len = Some(post.len());
                    }
                }
            }
            (
                Some(c.source),
                Some(c.confidence),
                c.post.map(|x| x.exact).unwrap_or(false),
            )
        }
        None => (None, None, false),
    };

    Ok(Row {
        name: path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string()),
        container: media.container.to_string(),
        codec: media.video.as_ref().map(|v| media::pretty_codec(&v.codec)),
        width: media.video.as_ref().map(|v| v.width).unwrap_or(0),
        height: media.video.as_ref().map(|v| v.height).unwrap_or(0),
        audio_tracks: media.audio_tracks,
        title: media.title.clone(),
        duration: media.duration,
        start: cursor,
        end,
        credits_start,
        credits_len,
        credits_source,
        credits_confidence,
        post_start,
        post_len,
        post_exact,
        end_useful,
        already_in_credits: already,
        remaining,
        mode,
    })
}
