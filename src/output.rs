//! Apresentação dos resultados.

use crate::credits::Source;
use crate::timefmt;
use chrono::NaiveDateTime;
use serde_json::{json, Value};
use std::io::IsTerminal;

#[derive(Copy, Clone, PartialEq, Eq)]
pub enum Mode {
    Both,
    Ignore,
    Only,
}

pub struct Row {
    pub name: String,
    pub container: String,
    pub codec: Option<String>,
    pub width: u32,
    pub height: u32,
    pub audio_tracks: usize,
    pub title: Option<String>,
    pub duration: f64,
    pub start: NaiveDateTime,
    pub end: NaiveDateTime,
    pub credits_start: Option<NaiveDateTime>,
    pub credits_len: Option<f64>,
    pub credits_source: Option<Source>,
    pub end_useful: Option<NaiveDateTime>,
    pub already_in_credits: bool,
    /// Tempo que falta até ao fim (usado no aviso "já nos créditos").
    pub remaining: f64,
    pub mode: Mode,
}

struct Style {
    on: bool,
}

impl Style {
    fn detect() -> Self {
        let on = std::io::stdout().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        Self { on }
    }

    fn dim(&self, s: &str) -> String {
        if self.on {
            format!("\x1b[2m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }

    fn bold(&self, s: &str) -> String {
        if self.on {
            format!("\x1b[1m{s}\x1b[0m")
        } else {
            s.to_string()
        }
    }
}

fn label(style: &Style, text: &str) -> String {
    style.dim(&format!("{text:<9}"))
}

/// Hora de relógio; trunca ao minuto a menos que `--exact`.
fn clock(dt: NaiveDateTime, exact: bool) -> String {
    if exact {
        timefmt::fmt_clock(dt, true)
    } else {
        timefmt::fmt_clock(timefmt::floor_minute(dt), false)
    }
}

pub fn render(rows: &[Row], exact: bool) {
    let style = Style::detect();
    for (i, row) in rows.iter().enumerate() {
        if i > 0 {
            println!();
        }
        println!("{}", style.bold(&row.name));
        println!(
            "  {} {}",
            label(&style, "duração"),
            timefmt::fmt_duration(row.duration, true)
        );
        println!("  {} {}", label(&style, "início"), clock(row.start, exact));

        match row.mode {
            Mode::Only => {
                if let Some(c) = row.credits_start {
                    println!(
                        "  {} {}",
                        label(&style, "créditos"),
                        style.bold(&clock(c, exact))
                    );
                }
            }
            Mode::Ignore => {
                let end = row.end_useful.unwrap_or(row.end);
                println!(
                    "  {} {}",
                    label(&style, "fim"),
                    style.bold(&end_time(row, end, exact))
                );
            }
            Mode::Both => {
                println!(
                    "  {} {}",
                    label(&style, "fim"),
                    style.bold(&end_time(row, row.end, exact))
                );
                if let (Some(c), Some(len)) = (row.credits_start, row.credits_len) {
                    let src = row.credits_source.map(Source::label).unwrap_or("estimado");
                    let note = format!("({src}, {})", timefmt::fmt_duration(len, true));
                    println!(
                        "  {} {}  {}",
                        label(&style, "créditos"),
                        clock(c, exact),
                        style.dim(&note)
                    );
                }
                if let Some(u) = row.end_useful {
                    println!(
                        "  {} {}",
                        label(&style, "fim útil"),
                        style.bold(&clock(u, exact))
                    );
                }
            }
        }

        if row.already_in_credits {
            println!(
                "  {}",
                style.dim(&format!(
                    "(já estás nos créditos — faltam {})",
                    timefmt::fmt_duration(row.remaining, true)
                ))
            );
        }
    }
}

fn end_time(row: &Row, end: NaiveDateTime, exact: bool) -> String {
    let shown = if exact {
        end
    } else {
        timefmt::floor_minute(end)
    };
    let mut s = timefmt::fmt_clock(shown, exact);
    if shown.date() != row.start.date() {
        s.push_str(" (+1 dia)");
    }
    s
}

fn iso(dt: NaiveDateTime) -> String {
    dt.format("%Y-%m-%dT%H:%M:%S").to_string()
}

pub fn to_json(rows: &[Row]) -> Value {
    let files: Vec<Value> = rows
        .iter()
        .map(|r| {
            json!({
                "file": r.name,
                "container": r.container,
                "codec": r.codec,
                "width": r.width,
                "height": r.height,
                "audio_tracks": r.audio_tracks,
                "title": r.title,
                "duration_seconds": r.duration,
                "start": iso(r.start),
                "end": iso(r.end),
                "end_without_credits": r.end_useful.map(iso),
                "credits_start": r.credits_start.map(iso),
                "credits_seconds": r.credits_len,
                "credits_source": r.credits_source.map(|s| s.label()),
                "already_in_credits": r.already_in_credits,
            })
        })
        .collect();
    json!({ "files": files })
}
