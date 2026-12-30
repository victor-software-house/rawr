//! Claude Code prompt-box draft detection from Rex VT terminal captures.
//!
//! In Claude Code's prompt box, dim text (`ESC[2m`) is the runtime's
//! suggestion placeholder. Unstyled or non-dim text inside the prompt box is
//! real input the user typed and has not sent.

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
    let window = non_blank.get(tail_start..).unwrap_or_default();
    let Some((&prompt_line, rest)) = window
        .iter()
        .rposition(|line| starts_prompt(line))
        .and_then(|row| window.get(row..)?.split_first())
    else {
        return true;
    };
    after_prompt_marker(prompt_line).is_none_or(has_non_dim_text)
        || rest
            .iter()
            .copied()
            .take_while(|line| !is_horizontal_rule(line))
            .any(has_non_dim_text)
}

/// Parses VT text into lines of `(char, is_dim)` while tracking SGR dim state
/// across lines and stripping CSI/OSC escape sequences.
fn parse_vt_lines(input: &str) -> Vec<Vec<(char, bool)>> {
    let mut lines: Vec<Vec<(char, bool)>> = vec![Vec::new()];
    let mut dim = false;
    let mut chars = input.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\x1b' => {
                let Some(rest) = consume_escape(chars.as_str(), &mut dim) else {
                    break;
                };
                chars = rest.chars();
            }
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

fn consume_escape<'a>(after_esc: &'a str, dim: &mut bool) -> Option<&'a str> {
    let mut chars = after_esc.chars();
    match chars.next() {
        Some('[') => consume_csi(chars.as_str(), dim),
        Some(']') => Some(skip_osc(chars.as_str())),
        Some(_) | None => Some(after_esc),
    }
}

fn consume_csi<'a>(csi: &'a str, dim: &mut bool) -> Option<&'a str> {
    // CSI sequence: ESC [ <params> <final byte 0x40..=0x7E>
    let end = csi.bytes().position(|byte| (0x40..=0x7e).contains(&byte))?;
    let (params, tail) = csi.split_at_checked(end)?;
    let mut tail_chars = tail.chars();
    if tail_chars.next() == Some('m') {
        apply_sgr(params, dim);
    }
    Some(tail_chars.as_str())
}

fn skip_osc(osc: &str) -> &str {
    // OSC sequence: terminated by BEL (0x07) or ST (ESC \)
    let mut chars = osc.chars();
    while let Some(ch) = chars.next() {
        match ch {
            '\x07' => return chars.as_str(),
            '\x1b' if chars.as_str().starts_with('\\') => {
                chars.next();
                return chars.as_str();
            }
            _ => {}
        }
    }
    ""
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
    line.get(pos + 1..)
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
