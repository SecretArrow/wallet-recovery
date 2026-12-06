//! Console UI helpers: timestamped colored logs + progress line rendering.

use std::io::{IsTerminal, Write};
use wr_core::engine::EngineStatus;
use wr_core::generator::SearchSpace;
use wr_core::stats;

const DIM: &str = "\x1b[2m";
const BOLD: &str = "\x1b[1m";
const GREEN: &str = "\x1b[32m";
const YELLOW: &str = "\x1b[33m";
const RED: &str = "\x1b[31m";
const CYAN: &str = "\x1b[36m";
const RESET: &str = "\x1b[0m";

pub fn stdout_is_tty() -> bool {
    std::io::stdout().is_terminal()
}

fn use_color() -> bool {
    stdout_is_tty()
}

fn stamp() -> String {
    wr_core::state::timestamp_now()
}

pub fn info(msg: &str) {
    let line = if use_color() {
        format!("{DIM}[{} INFO ]{RESET} {msg}", stamp())
    } else {
        format!("[{} INFO ] {msg}", stamp())
    };
    println!("{line}");
}

pub fn warn(msg: &str) {
    let line = if use_color() {
        format!("{DIM}[{} WARN ]{RESET} {YELLOW}{msg}{RESET}", stamp())
    } else {
        format!("[{} WARN ] {msg}", stamp())
    };
    println!("{line}");
}

pub fn error(msg: &str) {
    let line = if use_color() {
        format!("{DIM}[{} ERROR]{RESET} {RED}{msg}{RESET}", stamp())
    } else {
        format!("[{} ERROR] {msg}", stamp())
    };
    println!("{line}");
}

pub fn success(msg: &str) {
    let line = if use_color() {
        format!("{DIM}[{} OKAY  ]{RESET} {BOLD}{GREEN}{msg}{RESET}", stamp())
    } else {
        format!("[{} OKAY  ] {msg}", stamp())
    };
    println!("{line}");
}

/// One-line live progress (carriage-return style) for TTYs.
pub fn progress_line(status: &EngineStatus, space: &SearchSpace) -> String {
    let state = status.state.name();
    let eta = stats::format_eta(status.eta_ms);
    let line = format!(
        "{DIM}[{stamp}]{RESET} state={CYAN}{state}{RESET} tried={tried} rate={rate} progress={prog} eta={eta} next={next} of {total} trying={YELLOW}{trying}{RESET}",
        stamp = stamp(),
        tried = status.tried,
        rate = stats::format_rate(status.rate_per_sec),
        prog = stats::format_progress(status.progress),
        next = status.next_index,
        total = space.describe_total(),
        trying = trying_segment(&status.current_candidates, 3, 20),
    );
    if use_color() {
        line
    } else {
        strip_ansi(&line)
    }
}

/// Compact rendering of the candidates currently being tested, e.g.
/// `"ab3" "cd4!" (+6)` — at most `max` entries, each truncated to `each_cap`
/// characters, with a `(+N)` marker when more workers are running. Entries
/// are quoted and escaped because passwords may contain spaces, quotes or
/// backslashes. `-` when nothing has been published yet.
fn trying_segment(candidates: &[String], max: usize, each_cap: usize) -> String {
    let shown: Vec<String> = candidates
        .iter()
        .filter(|c| !c.is_empty())
        .take(max)
        .map(|c| {
            let visible: String = c.chars().take(each_cap).collect();
            if c.chars().count() > each_cap {
                format!("{visible}…")
            } else {
                visible
            }
        })
        .map(|c| format!("{c:?}"))
        .collect();
    if shown.is_empty() {
        return "-".to_string();
    }
    let mut out = shown.join(" ");
    let hidden = candidates.iter().filter(|c| !c.is_empty()).count() - shown.len();
    if hidden > 0 {
        out.push_str(&format!(" (+{hidden})"));
    }
    out
}

/// Print a `\r` progress line, clearing leftovers (TTY only).
pub fn render_progress(status: &EngineStatus, space: &SearchSpace) {
    let line = progress_line(status, space);
    let mut out = std::io::stdout().lock();
    // pad to overwrite the previous, possibly longer line
    let padded = format!("{line:<200}");
    let _ = writeln!(out, "\r{padded}\r");
    let _ = out.flush();
}

pub fn clear_progress() {
    if stdout_is_tty() {
        let mut out = std::io::stdout().lock();
        let _ = write!(out, "\r{}\r", " ".repeat(200));
        let _ = out.flush();
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            // skip until the letter that terminates the escape sequence
            for c2 in chars.by_ref() {
                if c2.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Describe a charset spec for logs.
pub fn describe_charset(name: &str, chars: Option<&str>) -> String {
    match chars {
        Some(c) => format!("custom ({c:?})"),
        None => name.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::trying_segment;

    fn cands(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn trying_segment_empty_is_dash() {
        assert_eq!(trying_segment(&[], 3, 20), "-");
        // all-empty slots (workers not yet published) also render as "-"
        assert_eq!(trying_segment(&cands(&["", ""]), 3, 20), "-");
    }

    #[test]
    fn trying_segment_quotes_and_joins() {
        assert_eq!(
            trying_segment(&cands(&["ab3", "cd4!"]), 3, 20),
            "\"ab3\" \"cd4!\""
        );
    }

    #[test]
    fn trying_segment_escapes_special_characters() {
        // passwords may contain quotes, backslashes and spaces
        assert_eq!(
            trying_segment(&cands(&["a\"b", "c\\d", "e f"]), 3, 20),
            "\"a\\\"b\" \"c\\\\d\" \"e f\""
        );
    }

    #[test]
    fn trying_segment_truncates_long_candidates() {
        let long = "x".repeat(30);
        assert_eq!(
            trying_segment(&cands(&[&long]), 3, 20),
            "\"xxxxxxxxxxxxxxxxxxxx…\""
        );
    }

    #[test]
    fn trying_segment_marks_hidden_workers() {
        let list = cands(&["a", "b", "c", "d", ""]);
        assert_eq!(trying_segment(&list, 3, 20), "\"a\" \"b\" \"c\" (+1)");
        // max larger than the list: no marker
        assert_eq!(trying_segment(&list, 10, 20), "\"a\" \"b\" \"c\" \"d\"");
    }
}
