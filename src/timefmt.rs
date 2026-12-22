//! Parsing e formatação de tempos.

use anyhow::{anyhow, bail, Result};
use chrono::{Duration, NaiveDateTime, NaiveTime};

/// "20:15", "20:15:30", "20h15".
pub fn parse_clock(s: &str) -> Result<NaiveTime> {
    let s = s.trim();
    if s.is_empty() {
        bail!("hora vazia");
    }
    let nums: Vec<u32> = s
        .split([':', 'h', 'H'])
        .map(|p| p.trim().parse::<u32>())
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| anyhow!("hora inválida: {s}"))?;
    let t = match nums.as_slice() {
        [h, m] => NaiveTime::from_hms_opt(*h, *m, 0),
        [h, m, sec] => NaiveTime::from_hms_opt(*h, *m, *sec),
        _ => None,
    };
    t.ok_or_else(|| anyhow!("hora inválida: {s}"))
}

/// "12:30" (mm:ss), "1:02:30" (h:mm:ss), "1h20m", "45m", "90s", "45".
pub fn parse_elapsed(s: &str) -> Result<f64> {
    let t = s.trim().to_ascii_lowercase();
    if t.is_empty() {
        bail!("tempo vazio");
    }
    if t.contains(':') {
        let parts: Vec<&str> = t.split(':').collect();
        let nums: Vec<f64> = parts
            .iter()
            .map(|p| p.trim().parse::<f64>())
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| anyhow!("tempo inválido: {s}"))?;
        return match nums.as_slice() {
            [m, sec] => Ok(m * 60.0 + sec),
            [h, m, sec] => Ok(h * 3600.0 + m * 60.0 + sec),
            _ => Err(anyhow!("tempo inválido: {s}")),
        };
    }
    let mut total = 0.0;
    let mut num = String::new();
    for c in t.chars() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
            continue;
        }
        let v: f64 = num.parse().map_err(|_| anyhow!("tempo inválido: {s}"))?;
        num.clear();
        match c {
            'h' => total += v * 3600.0,
            'm' => total += v * 60.0,
            's' => total += v,
            _ => bail!("tempo inválido: {s}"),
        }
    }
    if !num.is_empty() {
        total += num
            .parse::<f64>()
            .map_err(|_| anyhow!("tempo inválido: {s}"))?;
    }
    Ok(total)
}

pub fn fmt_clock(dt: NaiveDateTime, exact: bool) -> String {
    if exact {
        dt.format("%H:%M:%S").to_string()
    } else {
        dt.format("%H:%M").to_string()
    }
}

pub fn fmt_duration(secs: f64, exact: bool) -> String {
    let total = secs.max(0.0).round() as i64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if !exact {
        return if h > 0 {
            format!("{h}h {m:02}m")
        } else if m > 0 {
            format!("{m}m")
        } else {
            format!("{s}s")
        };
    }
    if h > 0 {
        format!("{h}h {m:02}m {s:02}s")
    } else if m > 0 {
        format!("{m}m {s:02}s")
    } else {
        format!("{s}s")
    }
}

/// Arredonda para cima ao minuto: nunca promete um fim antes do tempo.
pub fn ceil_minute(dt: NaiveDateTime) -> NaiveDateTime {
    let secs = dt.and_utc().timestamp();
    let rem = secs.rem_euclid(60);
    let ceiled = if rem == 0 { secs } else { secs + (60 - rem) };
    chrono::DateTime::from_timestamp(ceiled, 0)
        .map(|d| d.naive_utc())
        .unwrap_or(dt)
}

pub fn add_seconds(dt: NaiveDateTime, secs: f64) -> NaiveDateTime {
    dt + Duration::milliseconds((secs * 1000.0).round() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tempos() {
        assert_eq!(parse_elapsed("12:30").unwrap(), 750.0);
        assert_eq!(parse_elapsed("1:02:30").unwrap(), 3750.0);
        assert_eq!(parse_elapsed("1h20m").unwrap(), 4800.0);
        assert_eq!(parse_elapsed("45m").unwrap(), 2700.0);
        assert_eq!(parse_elapsed("90s").unwrap(), 90.0);
        assert_eq!(parse_elapsed("45").unwrap(), 45.0);
        assert!(parse_elapsed("abc").is_err());
    }

    #[test]
    fn horas() {
        let t = parse_clock("20:15").unwrap();
        assert_eq!(t.format("%H:%M:%S").to_string(), "20:15:00");
        let t = parse_clock("20h15").unwrap();
        assert_eq!(t.format("%H:%M").to_string(), "20:15");
        assert!(parse_clock("25:00").is_err());
    }

    #[test]
    fn duracoes() {
        assert_eq!(fmt_duration(6597.0, true), "1h 49m 57s");
        assert_eq!(fmt_duration(6597.0, false), "1h 49m");
        assert_eq!(fmt_duration(99.0, true), "1m 39s");
        assert_eq!(fmt_duration(45.0, true), "45s");
    }

    #[test]
    fn arredondar_minuto_para_cima() {
        let dt = NaiveDateTime::parse_from_str("2026-12-22 23:24:50", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(ceil_minute(dt).format("%H:%M").to_string(), "23:25");
        let dt = NaiveDateTime::parse_from_str("2026-12-22 23:24:09", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(ceil_minute(dt).format("%H:%M").to_string(), "23:25");
        let dt = NaiveDateTime::parse_from_str("2026-12-22 23:24:00", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(ceil_minute(dt).format("%H:%M").to_string(), "23:24");
    }
}
