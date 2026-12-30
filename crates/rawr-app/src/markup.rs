//! Text as Claude Code draws it: markdown for prompts and messages, and
//! code in Claude Code's code theme.
//!
//! Drawn lines are kept by text and width, so a frame that draws the same
//! entries again costs a lookup.

mod markdown;

use std::{
    cell::RefCell,
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    mem,
};

pub(crate) use markdown::markdown;
use nishiki::{
    Color as NishikiColor, Detector, FontStyle, Grammar, Highlighter, Language, State,
    Style as NishikiStyle, Syntax, grammars, themes,
};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use textwrap::core::display_width;

/// Drops every cached markdown and code rendering on the current thread and
/// releases the cache's backing storage.
pub(crate) fn clear_cache() {
    DRAWN.with_borrow_mut(|drawn| {
        drawn.clear();
        drawn.shrink_to_fit();
    });
    NATIVE_HIGHLIGHTERS.with_borrow_mut(|cache| {
        cache.clear();
        cache.shrink_to_fit();
    });
    GRAMMAR_HIGHLIGHTERS.with_borrow_mut(|cache| {
        cache.clear();
        cache.shrink_to_fit();
    });
}

/// How many drawings the cache keeps before it starts again.
const CACHE: usize = 4096;

thread_local! {
    static DRAWN: RefCell<HashMap<u64, Vec<Line<'static>>>> = RefCell::new(HashMap::new());
    static NATIVE_HIGHLIGHTERS: RefCell<HashMap<Language, Highlighter<Language>>> =
        RefCell::new(HashMap::new());
    static GRAMMAR_HIGHLIGHTERS: RefCell<HashMap<&'static str, Highlighter<Grammar>>> =
        RefCell::new(HashMap::new());
}

/// The lines `draw` gives for `key`, drawn once.
fn cached(key: impl Hash, draw: impl FnOnce() -> Vec<Line<'static>>) -> Vec<Line<'static>> {
    let mut hasher = DefaultHasher::new();
    key.hash(&mut hasher);
    let key = hasher.finish();
    if let Some(lines) = DRAWN.with_borrow(|drawn| drawn.get(&key).cloned()) {
        return lines;
    }
    let lines = draw();
    DRAWN.with_borrow_mut(|drawn| {
        if drawn.len() >= CACHE {
            drawn.clear();
        }
        drawn.insert(key, lines.clone());
    });
    lines
}

/// `text` in `language`'s colours, a line each, unwrapped; plain when no
/// syntax knows the language.
pub(crate) fn code(text: &str, language: &str) -> Vec<Line<'static>> {
    cached(("code", text, language), || {
        highlight_code(text, language).unwrap_or_else(|| {
            text.lines()
                .map(|line| Line::raw(line.to_owned()))
                .collect()
        })
    })
}

fn detect_canonical(token: &str) -> Option<&'static str> {
    let detector = Detector::new();
    detector
        .canonical_id(token)
        .or_else(|| detector.detect_filename(token).map(|hit| hit.language()))
        .or_else(|| {
            let synthetic = format!("file.{token}");
            detector
                .detect_filename(&synthetic)
                .map(|hit| hit.language())
        })
}

fn highlight_grammar(canonical: &'static str, text: &str) -> Option<Vec<Line<'static>>> {
    GRAMMAR_HIGHLIGHTERS.with_borrow_mut(|cache| {
        if !cache.contains_key(canonical) {
            let (grammar, set) = grammars::load(canonical)?;
            let highlighter = Highlighter::for_grammar(grammar, &set).ok()?;
            cache.insert(canonical, highlighter);
        }
        let highlighter = cache.get_mut(canonical)?;
        Some(highlight_with(highlighter, text))
    })
}

/// Highlights `text` using nishiki's native lexers first, then its bundled
/// long-tail `TextMate` grammars via [`Detector`].
fn highlight_code(text: &str, token: &str) -> Option<Vec<Line<'static>>> {
    if token.is_empty() {
        return None;
    }
    Language::from_name(token)
        .map(|language| highlight_native(language, text))
        .or_else(|| {
            let canonical = detect_canonical(token)?;
            Language::from_name(canonical)
                .map(|language| highlight_native(language, text))
                .or_else(|| highlight_grammar(canonical, text))
        })
}

fn highlight_native(language: Language, text: &str) -> Vec<Line<'static>> {
    NATIVE_HIGHLIGHTERS.with_borrow_mut(|cache| {
        let highlighter = cache
            .entry(language)
            .or_insert_with(|| Highlighter::new(language));
        highlight_with(highlighter, text)
    })
}

fn highlight_with<S: Syntax>(highlighter: &mut Highlighter<S>, text: &str) -> Vec<Line<'static>> {
    let theme = &themes::MONOKAI;
    let default_fg = theme.defaults().foreground;
    let mut state = State::default();
    let mut tokens = Vec::new();
    let mut out = Vec::new();
    // `Highlighter::line` explicitly expects each line without its trailing
    // line ending (`\n` / `\r\n`), which `str::lines()` strips.
    for line in text.lines() {
        tokens.clear();
        let _ = highlighter.line(line, &mut state, &mut tokens);
        let mut spans = Vec::with_capacity(tokens.len());
        let mut start = 0;
        for token in &tokens {
            let end = token.end().min(line.len());
            let Some(run) = line.get(start..end) else {
                continue;
            };
            if run.is_empty() {
                continue;
            }
            start = end;
            let style = highlighter.style(theme, token.stack());
            spans.push(Span::styled(
                run.to_owned(),
                to_ratatui_style(style, default_fg),
            ));
        }
        if let Some(rest) = line.get(start..)
            && !rest.is_empty()
        {
            spans.push(Span::raw(rest.to_owned()));
        }
        out.push(Line::from(spans));
    }
    out
}

fn to_ratatui_style(style: NishikiStyle, default_fg: NishikiColor) -> Style {
    // Text in the theme's own foreground keeps the terminal's, as the rest of
    // the app does.
    let fg = style.foreground;
    let white = fg.r.min(fg.g).min(fg.b) >= 0xf0;
    let mut shown = if fg.a == 0 || white || fg == default_fg {
        Style::new()
    } else {
        Style::new().fg(Color::Rgb(fg.r, fg.g, fg.b))
    };
    if style.font.contains(FontStyle::BOLD) {
        shown = shown.add_modifier(Modifier::BOLD);
    }
    if style.font.contains(FontStyle::ITALIC) {
        shown = shown.add_modifier(Modifier::ITALIC);
    }
    if style.font.contains(FontStyle::UNDERLINE) {
        shown = shown.add_modifier(Modifier::UNDERLINED);
    }
    if style.font.contains(FontStyle::STRIKETHROUGH) {
        shown = shown.add_modifier(Modifier::CROSSED_OUT);
    }
    shown
}

fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

/// `runs` broken into lines of at most `width` columns at spaces, a word
/// longer than a line cut where the line ends.
pub(crate) fn wrap(runs: &[Span<'static>], width: usize) -> Vec<Line<'static>> {
    let width = width.max(4);
    let mut lines = Vec::new();
    let mut line: Vec<Span<'static>> = Vec::new();
    let mut used = 0;
    for run in runs {
        let mut rest: &str = &run.content;
        while !rest.is_empty() {
            // The next word with the spaces before it.
            let start = rest.len() - rest.trim_start().len();
            let end = rest
                .get(start..)
                .and_then(|tail| tail.find(' '))
                .map_or(rest.len(), |at| start + at);
            let Some((piece, after)) = rest.split_at_checked(end) else {
                break;
            };
            rest = after;
            let mut piece: &str = if used == 0 { piece.trim_start() } else { piece };
            while !piece.is_empty() {
                let room = width - used;
                let size = display_width(piece);
                if size <= room {
                    line.push(Span::styled(piece.to_owned(), run.style));
                    used += size;
                    break;
                }
                if used > 0 && display_width(piece.trim_start()) <= width {
                    lines.push(Line::from(mem::take(&mut line)));
                    used = 0;
                    piece = piece.trim_start();
                    continue;
                }
                // A word longer than the line: cut it where the line ends.
                let mut cut = 0;
                let mut taken = 0;
                for (at, ch) in piece.char_indices() {
                    let size = display_width(&ch.to_string());
                    if taken + size > room {
                        break;
                    }
                    taken += size;
                    cut = at + ch.len_utf8();
                }
                if cut == 0 {
                    lines.push(Line::from(mem::take(&mut line)));
                    used = 0;
                    continue;
                }
                let Some((head, tail)) = piece.split_at_checked(cut) else {
                    break;
                };
                line.push(Span::styled(head.to_owned(), run.style));
                lines.push(Line::from(mem::take(&mut line)));
                used = 0;
                piece = tail;
            }
        }
    }
    if !line.is_empty() {
        lines.push(Line::from(line));
    }
    lines
}

/// `line` cut to `width` columns, ending in `…` when it was longer.
pub(crate) fn fit(line: &Line<'static>, width: usize) -> Line<'static> {
    if line.width() <= width {
        return line.clone();
    }
    let mut spans = Vec::new();
    let mut used = 0;
    let room = width.saturating_sub(1);
    'runs: for span in &line.spans {
        let mut kept = String::new();
        for ch in span.content.chars() {
            let size = display_width(&ch.to_string());
            if used + size > room {
                spans.push(Span::styled(kept, span.style));
                break 'runs;
            }
            used += size;
            kept.push(ch);
        }
        spans.push(Span::styled(kept, span.style));
    }
    spans.push(Span::styled("…", dim()));
    Line::from(spans)
}

#[cfg(test)]
pub(crate) mod tests;
