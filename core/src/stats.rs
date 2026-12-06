//! Formatting helpers for progress display (shared by the CLI and tests).

/// Format a big number compactly: `1234` -> `"1,234"`, `6.04e23` -> `"6.0e23"`.
pub fn format_big(v: f64) -> String {
    if v < 1.0e6 {
        format!("{v}")
    } else {
        let exp = v.log10().floor() as i32;
        let mantissa = v / 10f64.powi(exp);
        format!("{mantissa:.1}e{exp}")
    }
}

/// Format a rate, e.g. `"12.3k/s"`.
pub fn format_rate(r: f64) -> String {
    if r < 1000.0 {
        format!("{r:.0}/s")
    } else if r < 1.0e6 {
        format!("{:.1}k/s", r / 1.0e3)
    } else if r < 1.0e9 {
        format!("{:.1}M/s", r / 1.0e6)
    } else {
        format!("{:.1}G/s", r / 1.0e9)
    }
}

/// Format a duration given in milliseconds: `"3d 4h"`, `"12m 05s"`, `"0.4s"`.
pub fn format_duration(ms: u64) -> String {
    let s = ms / 1000;
    let d = s / 86_400;
    let h = (s % 86_400) / 3600;
    let m = (s % 3600) / 60;
    let sec = s % 60;
    if d > 0 {
        format!("{d}d {h}h")
    } else if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m}m {sec:02}s")
    } else if ms >= 1000 {
        format!("{sec}s")
    } else {
        format!("{:.1}s", ms as f64 / 1000.0)
    }
}

/// Format an optional ETA; `"—"` when unknown.
pub fn format_eta(ms: Option<u64>) -> String {
    match ms {
        None => "—".to_string(),
        Some(ms) => {
            let s = format_duration(ms);
            if ms > 365 * 24 * 3600 * 1000 {
                let years = ms as f64 / (365.0 * 24.0 * 3600.0 * 1000.0);
                format!("{s} (~{years:.1}y)")
            } else {
                s
            }
        }
    }
}

/// Format a progress fraction as a percentage string.
pub fn format_progress(progress: f64) -> String {
    if progress <= 0.0 {
        "0%".into()
    } else if progress < 0.0001 {
        format!("{:.6}%", progress * 100.0)
    } else if progress < 0.01 {
        format!("{:.4}%", progress * 100.0)
    } else {
        format!("{:.2}%", progress * 100.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn big_numbers() {
        assert_eq!(format_big(6.04e23), "6.0e23");
        assert_eq!(format_big(95.0), "95");
        assert_eq!(format_big(1.5e7), "1.5e7");
    }

    #[test]
    fn rates() {
        assert_eq!(format_rate(45.0), "45/s");
        assert_eq!(format_rate(12_300.0), "12.3k/s");
        assert_eq!(format_rate(2.4e6), "2.4M/s");
    }

    #[test]
    fn durations() {
        assert_eq!(format_duration(400), "0.4s");
        assert_eq!(format_duration(65_000), "1m 05s");
        assert_eq!(format_duration(3_600_000), "1h 00m");
        assert_eq!(format_duration((3 * 86_400 + 4 * 3600) * 1000), "3d 4h");
    }

    #[test]
    fn eta_years() {
        assert_eq!(format_eta(None), "—");
        let y = format_eta(Some(400 * 365 * 24 * 3600 * 1000));
        assert!(y.contains('y'), "{y}");
    }

    #[test]
    fn progress_percent() {
        assert_eq!(format_progress(0.0), "0%");
        assert_eq!(format_progress(1.0e-7), "0.000010%");
        assert_eq!(format_progress(0.5), "50.00%");
    }
}
