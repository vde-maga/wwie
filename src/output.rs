//! Apresentação dos resultados.

use crate::credits::{Confidence, Source};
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
    pub credits_confidence: Option<Confidence>,
    pub post_start: Option<NaiveDateTime>,
    pub post_len: Option<f64>,
    /// A cena pós-créditos veio de um capítulo (e não da heurística).
    pub post_exact: bool,
    /// Último instante que vale a pena ver (fim da cena ou início dos créditos).
    pub end_useful: Option<NaiveDateTime>,
    pub already_in_credits: bool,
    /// Tempo que falta até ao fim útil (usado no aviso "já nos créditos").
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
    style.dim(&format!("{text:<12}"))
}

/// Hora de relógio arredondada para cima, a menos que `--exact`.
fn clock(dt: NaiveDateTime, exact: bool) -> String {
    if exact {
        timefmt::fmt_clock(dt, true)
    } else {
        timefmt::fmt_clock(timefmt::ceil_minute(dt), false)
    }
}

/// Hora de relógio com marca de mudança de dia.
fn moment(row: &Row, dt: NaiveDateTime, exact: bool) -> String {
    let shown = if exact { dt } else { timefmt::ceil_minute(dt) };
    let mut s = timefmt::fmt_clock(shown, exact);
    if shown.date() != row.start.date() {
        s.push_str(" (+1 dia)");
    }
    s
}

fn credits_note(row: &Row) -> String {
    let src = row.credits_source.map(Source::label).unwrap_or("estimado");
    let len = row
        .credits_len
        .map(|l| timefmt::fmt_duration(l, true))
        .unwrap_or_default();
    let mut note = format!("({src}, {len}");
    if let Some(m) = row.credits_confidence.and_then(Confidence::margin) {
        // A margem é curta: mostrar os segundos evita que ±90 s apareça como ±1m.
        note.push_str(&format!(", ±{}", timefmt::fmt_duration(m, true)));
    }
    note.push(')');
    note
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
                        style.bold(&moment(row, c, exact))
                    );
                }
            }
            Mode::Ignore => {
                let end = row.end_useful.unwrap_or(row.end);
                println!(
                    "  {} {}",
                    label(&style, "fim"),
                    style.bold(&moment(row, end, exact))
                );
            }
            Mode::Both => {
                println!(
                    "  {} {}",
                    label(&style, "fim"),
                    style.bold(&moment(row, row.end, exact))
                );
                if let Some(c) = row.credits_start {
                    println!(
                        "  {} {}  {}",
                        label(&style, "créditos"),
                        moment(row, c, exact),
                        style.dim(&credits_note(row))
                    );
                }
                if let (Some(s), Some(len)) = (row.post_start, row.post_len) {
                    let src = if row.post_exact {
                        "capítulo"
                    } else {
                        "estimado"
                    };
                    let note = format!("({src}, {})", timefmt::fmt_duration(len, true));
                    println!(
                        "  {} {}  {} {}",
                        label(&style, "pós-créditos"),
                        moment(row, s, exact),
                        style.dim(&note),
                        style.dim("— salta os créditos até aqui")
                    );
                }
                if let Some(u) = row.end_useful {
                    // Se a cena vai até ao fim do ficheiro, a linha `fim` já diz
                    // tudo: repetir seria ruído.
                    if moment(row, u, exact) != moment(row, row.end, exact) {
                        println!(
                            "  {} {}",
                            label(&style, "fim útil"),
                            style.bold(&moment(row, u, exact))
                        );
                    }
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
                "credits_confidence": r.credits_confidence.map(|c| c.label()),
                "post_credits_start": r.post_start.map(iso),
                "post_credits_seconds": r.post_len,
                "post_credits_source": if r.post_start.is_some() {
                    Some(if r.post_exact { "capítulo" } else { "estimado" })
                } else {
                    None
                },
                "already_in_credits": r.already_in_credits,
            })
        })
        .collect();
    json!({ "files": files })
}
