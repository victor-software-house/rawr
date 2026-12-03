use indoc::indoc;
use ratatui::style::Color;

use super::{DRAWN, GRAMMAR_HIGHLIGHTERS, clear_cache, code, markdown};

#[test]
fn clear_cache_drops_entries_and_releases_capacity() {
    let lines = markdown("hello **world**", 40);
    assert_eq!(lines.len(), 1);
    let _ = code(r#"(println "hi")"#, "clojure");
    assert!(DRAWN.with_borrow(|drawn| !drawn.is_empty()));
    assert!(GRAMMAR_HIGHLIGHTERS.with_borrow(|cache| !cache.is_empty()));
    clear_cache();
    DRAWN.with_borrow(|drawn| {
        assert!(drawn.is_empty());
        assert_eq!(drawn.capacity(), 0);
    });
    GRAMMAR_HIGHLIGHTERS.with_borrow(|cache| {
        assert!(cache.is_empty());
        assert_eq!(cache.capacity(), 0);
    });
}

#[test]
fn code_highlights_native_and_long_tail_languages_with_monokai_colours() {
    for (lang, snippet) in [
        ("rust", "let count = 42;"),
        ("rs", "fn main() {}"),
        ("bash", r#"echo "hello" | wc -l"#),
        ("ts", "const value: number = 7;"),
        ("clojure", "(defn add [a b] (+ a b))"),
    ] {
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
}

#[test]
fn code_does_not_leak_line_comment_scope_and_handles_utf8() {
    let rust_sample = indoc! {r#"
        // comment with café
        let count = 42;
    "#};
    let lines = code(rust_sample, "rust");
    assert_eq!(lines.len(), 2);
    let comment_fg = lines[0].spans[0].style.fg;
    let keyword_fg = lines[1].spans[0].style.fg;
    assert_ne!(
        comment_fg, keyword_fg,
        "line 2 keyword must not inherit line 1 comment colour"
    );

    let clojure_sample = indoc! {r#"
        ; comment with café
        (defn add [a b] (+ a b))
    "#};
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

#[test]
fn code_leaves_unknown_or_empty_language_plain() {
    let sample = indoc! {"
        first line
        second line
    "};
    for lang in ["", "not-a-real-language-xyz"] {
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
}
