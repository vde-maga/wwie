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
use chrono::Local;
use clap::Parser;
use cli::{Cli, CreditsArg};
use output::{Mode, Row};

fn main() {
    let cli = Cli::parse();
    if let Err(e) = run(cli) {
        eprintln!("wwie: {e:#}");
        std::process::exit(1);
    }
}

fn run(cli: Cli) -> Result<()> {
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
    };
    let mode = match cli.credits {
        CreditsArg::Both => Mode::Both,
        CreditsArg::Ignore => Mode::Ignore,
        CreditsArg::Only => Mode::Only,
    };

    let mut cursor = base;
    let mut rows = Vec::new();
    for (i, path) in cli.files.iter().enumerate() {
        let media = media::probe(path)?;
        let mut p = if i == 0 { pos.unwrap_or(0.0) } else { 0.0 };
        if p > media.duration {
            eprintln!(
                "wwie: --pos ({}) é maior que a duração do ficheiro; a ignorar",
                timefmt::fmt_duration(p, false)
            );
            p = 0.0;
        }

        let credits = credits::resolve(&media, &opts)?;
        let end = timefmt::add_seconds(cursor, media.duration - p);
        let remaining = (media.duration - p).max(0.0);
        let (credits_start, credits_len, end_useful, already) = match credits {
            Some(c) if c.start > p + 0.5 => {
                let at = timefmt::add_seconds(cursor, c.start - p);
                (Some(at), Some(media.duration - c.start), Some(at), false)
            }
            Some(_) => (None, None, None, true),
            None => (None, None, None, false),
        };

        rows.push(Row {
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
            credits_source: credits.map(|c| c.source),
            end_useful,
            already_in_credits: already,
            remaining,
            mode,
        });
        cursor = end;
    }

    if cli.json {
        println!("{}", serde_json::to_string_pretty(&output::to_json(&rows))?);
    } else {
        output::render(&rows, cli.exact);
    }
    Ok(())
}
