//! Claude Code prompt-box draft detection from Rex VT terminal captures.
//!
//! In Claude Code's prompt box, dim text (`ESC[2m`) is the runtime's
//! suggestion placeholder. Unstyled or non-dim text inside the prompt box is
//! real input the user typed and has not sent.

use std::str;

/// Maximum trailing non-blank screen lines scanned for Claude Code's prompt
/// box.
const SCAN_LINES: usize = 40;

/// Returns `true` when `vt_capture` shows an unsent user draft in Claude
/// Code's prompt box, or when no recognizable prompt box is found (fail closed
/// so an unexpected modal or dialog is not terminated without `--force`).
#[must_use]
pub fn has_prompt_draft(vt_capture: &str) -> bool {
    let lines = parse_vt_lines(vt_capture);
    let non_blank: Vec<&[(char, bool)]> = lines
        .iter()
        .map(Vec::as_slice)
        .filter(|line| line.iter().any(|(ch, _)| !ch.is_whitespace()))
        .collect();
    let tail_start = non_blank.len().saturating_sub(SCAN_LINES);
    let window = &non_blank[tail_start..];
    let Some(prompt_row) = window.iter().rposition(|line| starts_prompt(line)) else {
        return true;
    };
    let Some(after_marker) = after_prompt_marker(window[prompt_row]) else {
        return true;
    };
    if has_non_dim_text(after_marker) {
        return true;
    }
    for continuation in &window[prompt_row + 1..] {
        if is_horizontal_rule(continuation) {
            break;
        }
        if has_non_dim_text(continuation) {
            return true;
        }
    }
    false
}

/// Parses VT text into lines of `(char, is_dim)` while tracking SGR dim state
/// across lines and stripping CSI/OSC escape sequences.
fn parse_vt_lines(input: &str) -> Vec<Vec<(char, bool)>> {
    let mut lines: Vec<Vec<(char, bool)>> = vec![Vec::new()];
    let mut dim = false;
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == 0x1b {
            if let Some(next) = bytes.get(i + 1).copied() {
                if next == b'[' {
                    // CSI sequence: ESC [ <params> <final byte 0x40..=0x7E>
                    let start = i + 2;
                    let mut end = start;
                    while end < bytes.len() && !(0x40..=0x7e).contains(&bytes[end]) {
                        end += 1;
                    }
                    if end < bytes.len() {
                        if bytes[end] == b'm'
                            && let Ok(params) = str::from_utf8(&bytes[start..end])
                        {
                            apply_sgr(params, &mut dim);
                        }
                        i = end + 1;
                        continue;
                    }
                    break;
                }
                if next == b']' {
                    // OSC sequence: terminated by BEL (0x07) or ST (ESC \)
                    let mut end = i + 2;
                    while end < bytes.len() {
                        if bytes[end] == 0x07 {
                            end += 1;
                            break;
                        }
                        if bytes[end] == 0x1b && bytes.get(end + 1) == Some(&b'\\') {
                            end += 2;
                            break;
                        }
                        end += 1;
                    }
                    i = end;
                    continue;
                }
            }
            i += 1;
            continue;
        }
        let Some(ch) = input[i..].chars().next() else {
            break;
        };
        i += ch.len_utf8();
        match ch {
            '\n' => lines.push(Vec::new()),
            '\r' => {}
            ch if ch.is_control() => {}
            ch => {
                if let Some(current) = lines.last_mut() {
                    current.push((ch, dim));
                }
            }
        }
    }
    lines
}

fn apply_sgr(params: &str, dim: &mut bool) {
    if params.is_empty() {
        *dim = false;
        return;
    }
    for token in params.split(';') {
        match token {
            "" | "0" | "22" => *dim = false,
            "2" => *dim = true,
            _ => {}
        }
    }
}

fn starts_prompt(line: &[(char, bool)]) -> bool {
    line.iter()
        .find(|(ch, _)| !ch.is_whitespace())
        .is_some_and(|(ch, _)| *ch == '❯')
}

fn after_prompt_marker(line: &[(char, bool)]) -> Option<&[(char, bool)]> {
    let pos = line.iter().position(|(ch, _)| *ch == '❯')?;
    Some(&line[pos + 1..])
}

fn is_horizontal_rule(line: &[(char, bool)]) -> bool {
    let mut rules = 0usize;
    for (ch, _) in line {
        if *ch == '─' {
            rules += 1;
        } else if !ch.is_whitespace() {
            return false;
        }
    }
    rules >= 4
}

fn has_non_dim_text(cells: &[(char, bool)]) -> bool {
    cells
        .iter()
        .any(|(ch, is_dim)| !ch.is_whitespace() && !*is_dim)
}

#[cfg(test)]
mod tests;
