use std::fmt::Write as _;

use indoc::indoc;
use insta::assert_snapshot;
use ratatui::{
    buffer::Buffer,
    style::{Color, Modifier, Style},
    text::Line,
};
use rstest::rstest;

use super::{DRAWN, GRAMMAR_HIGHLIGHTERS, NATIVE_HIGHLIGHTERS, clear_cache, code, markdown};

/// Formats one Ratatui [`Style`] transition into readable SGR escape sequences
/// using `<ESC>` so `insta` snapshots stay legible and diffable without raw
/// control bytes.
fn push_sgr(style: Style, out: &mut String) {
    let mut codes: Vec<String> = Vec::new();
    if style.add_modifier.contains(Modifier::BOLD) {
        codes.push("1".to_owned());
    }
    if style.add_modifier.contains(Modifier::DIM) {
        codes.push("2".to_owned());
    }
    if style.add_modifier.contains(Modifier::ITALIC) {
        codes.push("3".to_owned());
    }
    if style.add_modifier.contains(Modifier::UNDERLINED) {
        codes.push("4".to_owned());
    }
    if style.add_modifier.contains(Modifier::CROSSED_OUT) {
        codes.push("9".to_owned());
    }
    if let Some(fg) = style.fg {
        push_color_code(fg, Layer::Foreground, &mut codes);
    }
    if let Some(bg) = style.bg {
        push_color_code(bg, Layer::Background, &mut codes);
    }
    if !codes.is_empty() {
        let _ = write!(out, "<ESC>[{}m", codes.join(";"));
    }
}

#[derive(Clone, Copy)]
enum Layer {
    Foreground,
    Background,
}

fn push_color_code(color: Color, layer: Layer, codes: &mut Vec<String>) {
    let (base, bright, ext) = match layer {
        Layer::Background => (40_u8, 100_u8, 48_u8),
        Layer::Foreground => (30_u8, 90_u8, 38_u8),
    };
    match color {
        Color::Reset => {}
        Color::Black => codes.push(base.to_string()),
        Color::Red => codes.push((base + 1).to_string()),
        Color::Green => codes.push((base + 2).to_string()),
        Color::Yellow => codes.push((base + 3).to_string()),
        Color::Blue => codes.push((base + 4).to_string()),
        Color::Magenta => codes.push((base + 5).to_string()),
        Color::Cyan => codes.push((base + 6).to_string()),
        Color::Gray => codes.push((base + 7).to_string()),
        Color::DarkGray => codes.push(bright.to_string()),
        Color::LightRed => codes.push((bright + 1).to_string()),
        Color::LightGreen => codes.push((bright + 2).to_string()),
        Color::LightYellow => codes.push((bright + 3).to_string()),
        Color::LightBlue => codes.push((bright + 4).to_string()),
        Color::LightMagenta => codes.push((bright + 5).to_string()),
        Color::LightCyan => codes.push((bright + 6).to_string()),
        Color::White => codes.push((bright + 7).to_string()),
        Color::Indexed(idx) => codes.push(format!("{ext};5;{idx}")),
        Color::Rgb(r, g, b) => codes.push(format!("{ext};2;{r};{g};{b}")),
    }
}

/// Serializes Ratatui [`Line`] values into full ANSI SGR text with `<ESC>`
/// markers for snapshot verification.
pub(crate) fn lines_to_ansi(lines: &[Line<'_>]) -> String {
    let mut out = String::new();
    for (idx, line) in lines.iter().enumerate() {
        if idx > 0 {
            out.push('\n');
        }
        let mut active = Style::default();
        for span in &line.spans {
            if span.content.is_empty() {
                continue;
            }
            if span.style != active {
                if active != Style::default() {
                    out.push_str("<ESC>[0m");
                }
                push_sgr(span.style, &mut out);
                active = span.style;
            }
            out.push_str(&span.content);
        }
        if active != Style::default() {
            out.push_str("<ESC>[0m");
        }
    }
    out
}

fn normalize_style(style: Style) -> Style {
    let mut out = Style::default();
    if let Some(fg) = style.fg
        && fg != Color::Reset
    {
        out = out.fg(fg);
    }
    if let Some(bg) = style.bg
        && bg != Color::Reset
    {
        out = out.bg(bg);
    }
    if !style.add_modifier.is_empty() {
        out = out.add_modifier(style.add_modifier);
    }
    out
}

/// Serializes a Ratatui [`Buffer`] row-by-row into full ANSI SGR text, trimming
/// unstyled trailing spaces so snapshots remain compact and readable.
pub(crate) fn buffer_to_ansi(buffer: &Buffer) -> String {
    let mut out = String::new();
    for y in 0..buffer.area.height {
        if y > 0 {
            out.push('\n');
        }
        let mut last = 0_u16;
        for x in 0..buffer.area.width {
            let cell = &buffer[(x, y)];
            if cell.symbol() != " " || normalize_style(cell.style()) != Style::default() {
                last = x + 1;
            }
        }
        let mut active = Style::default();
        for x in 0..last {
            let cell = &buffer[(x, y)];
            let style = normalize_style(cell.style());
            if style != active {
                if active != Style::default() {
                    out.push_str("<ESC>[0m");
                }
                push_sgr(style, &mut out);
                active = style;
            }
            out.push_str(cell.symbol());
        }
        if active != Style::default() {
            out.push_str("<ESC>[0m");
        }
    }
    out
}

#[test]
fn clear_cache_drops_entries_and_releases_capacity() {
    let lines = markdown("hello **world**", 40);
    assert_eq!(lines.len(), 1);
    let _ = code("let count = 42;", "rust");
    let _ = code(r#"(println "hi")"#, "clojure");
    assert!(DRAWN.with_borrow(|drawn| !drawn.is_empty()));
    assert!(NATIVE_HIGHLIGHTERS.with_borrow(|cache| !cache.is_empty()));
    assert!(GRAMMAR_HIGHLIGHTERS.with_borrow(|cache| !cache.is_empty()));
    clear_cache();
    DRAWN.with_borrow(|drawn| {
        assert!(drawn.is_empty());
        assert_eq!(drawn.capacity(), 0);
    });
    NATIVE_HIGHLIGHTERS.with_borrow(|cache| {
        assert!(cache.is_empty());
        assert_eq!(cache.capacity(), 0);
    });
    GRAMMAR_HIGHLIGHTERS.with_borrow(|cache| {
        assert!(cache.is_empty());
        assert_eq!(cache.capacity(), 0);
    });
}

#[rstest]
#[case::rust("rust", "let count = 42;")]
#[case::rs_alias("rs", "fn main() {}")]
#[case::bash("bash", r#"echo "hello" | wc -l"#)]
#[case::typescript("ts", "const value: number = 7;")]
#[case::clojure("clojure", "(defn add [a b] (+ a b))")]
fn code_highlights_native_and_long_tail_languages_with_monokai_colours(
    #[case] lang: &str,
    #[case] snippet: &str,
) {
    let lines = code(snippet, lang);
    assert_eq!(lines.len(), 1, "{lang}");
    let colored = lines[0]
        .spans
        .iter()
        .any(|span| matches!(span.style.fg, Some(Color::Rgb(..))));
    assert!(
        colored,
        "{lang} should emit RGB foreground spans: {:?}",
        lines[0]
    );
}

#[test]
fn code_does_not_leak_line_comment_scope_and_handles_utf8() {
    let rust_sample = indoc! {"
        // comment with café
        let count = 42;
    "};
    let lines = code(rust_sample, "rust");
    assert_eq!(lines.len(), 2);
    let comment_fg = lines[0].spans[0].style.fg;
    let keyword_fg = lines[1].spans[0].style.fg;
    assert_ne!(
        comment_fg, keyword_fg,
        "line 2 keyword must not inherit line 1 comment colour"
    );

    let clojure_sample = indoc! {"
        ; comment with café
        (defn add [a b] (+ a b))
    "};
    let clojure_lines = code(clojure_sample, "clojure");
    assert_eq!(clojure_lines.len(), 2);
    assert_ne!(
        clojure_lines[0].spans[0].style.fg,
        clojure_lines[1]
            .spans
            .iter()
            .find(|span| span.content == "defn")
            .and_then(|span| span.style.fg),
        "long-tail TextMate grammar must close line comment before next line"
    );
}

#[rstest]
#[case::empty("")]
#[case::unknown("not-a-real-language-xyz")]
fn code_leaves_unknown_or_empty_language_plain(#[case] lang: &str) {
    let sample = indoc! {"
        first line
        second line
    "};
    let lines = code(sample, lang);
    assert_eq!(lines.len(), 2, "{lang}");
    assert_eq!(lines[0].to_string(), "first line");
    assert_eq!(lines[1].to_string(), "second line");
    assert!(
        lines
            .iter()
            .flat_map(|line| &line.spans)
            .all(|span| span.style.fg.is_none()),
        "plain fallback must not set foreground colours"
    );
}

#[test]
#[expect(
    clippy::literal_string_with_formatting_args,
    reason = "bash fixture intentionally contains ${1:-ready}"
)]
fn code_polyglot_ansi_snapshots() {
    let rust_src = indoc! {r##"
        /// Sum positive items.
        pub fn sum_pos<'a>(items: &'a [i64]) -> i64 {
            let tag = r#"ok"#;
            let _ = format!("{tag}: {}", items.len());
            items.iter().copied().filter(|&n| n > 0).sum()
        }
    "##};
    let tsx_src = indoc! {r"
        export function Badge({ count }: { count: number }) {
          return <span data-count={count}>{`total: ${count}`}</span>;
        }
    "};
    let sql_src = indoc! {"
        -- Active accounts
        SELECT id, lower(email) AS mail
        FROM accounts
        WHERE active = TRUE
        ORDER BY id DESC LIMIT 10;
    "};
    let shell_src = indoc! {r#"
        #!/usr/bin/env bash
        set -euo pipefail
        printf '%s\n' "${1:-ready}" | wc -c
    "#};
    let diff_src = indoc! {"
        --- a/src/markup.rs
        +++ b/src/markup.rs
        @@ -1,3 +1,3 @@
        -let mut hl = Highlighter::new(lang);
        +let hl = cache.entry(lang).or_insert_with(|| Highlighter::new(lang));
         highlight_with(hl, text)
    "};
    let clojure_src = indoc! {r"
        ; Long-tail TextMate grammar via Detector + nishiki-grammars
        (defn positive-squares [xs]
          (->> xs (filter pos?) (map #(* % %)) (into [])))
    "};
    let nix_src = indoc! {r"
        { pkgs ? import <nixpkgs> {} }:
        pkgs.mkShell {
          packages = [ pkgs.rustup pkgs.bun ];
        }
    "};

    let mut combined = String::new();
    for (lang, src) in [
        ("rust", rust_src),
        ("tsx", tsx_src),
        ("sql", sql_src),
        ("bash", shell_src),
        ("diff", diff_src),
        ("clojure", clojure_src),
        ("nix", nix_src),
    ] {
        let _ = writeln!(combined, "=== {lang} ===");
        combined.push_str(&lines_to_ansi(&code(src, lang)));
        combined.push('\n');
    }
    assert_snapshot!("markup_polyglot_ansi", combined);
}

#[test]
fn markdown_fenced_polyglot_ansi_snapshot() {
    let reply = indoc! {r"
        # Highlighting Upgrade

        Switched `rawr-app` to **nishiki** with *cached* native lexers and ~~syntect~~ removed.

        > Exact TextMate scopes with zero C Oniguruma dependency.

        ```rust
        pub const FAST: bool = true;
        fn score(n: usize) -> usize { n * 2 }
        ```

        ```sql
        SELECT pane_id, status FROM panes WHERE active = TRUE;
        ```

        ```clojure
        (defn greet [who] (str :hello/world who))
        ```
    "};
    let lines = markdown(reply, 76);
    assert_snapshot!("markup_markdown_fenced_ansi", lines_to_ansi(&lines));
}
