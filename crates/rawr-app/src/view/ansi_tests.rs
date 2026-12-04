use indoc::indoc;
use insta::assert_snapshot;
use ratatui::Terminal;
use ratatui::backend::TestBackend;
use ratatui::crossterm::event::{KeyModifiers, MouseButton, MouseEvent, MouseEventKind};
use rawr_core::facts::{EntryId, EntryRole, Facts, Said};
use rawr_core::status::Status;

use super::{Target, Under, draw};
use crate::history::History;
use crate::markup::tests::buffer_to_ansi;
use crate::state::fixtures::pane;
use crate::state::{App, Tab};

#[test]
fn session_transcript_panel_renders_full_ansi_highlighted_code() {
    let reply_markdown = indoc! {r"
        Updated the highlighter cache and verified full ANSI rendering:

        ```rust
        pub fn highlight_cached(src: &str) -> usize {
            let count = src.lines().count();
            count.saturating_mul(2)
        }
        ```

        ```sql
        SELECT pane_id, status FROM sessions WHERE active = TRUE;
        ```

        ```clojure
        (defn greet [name] (str :ready name))
        ```
    "};
    let entry_id = EntryId {
        line: 100,
        index: 0,
    };
    let facts = Facts {
        log: vec![Said {
            id: entry_id,
            at: None,
            text: "Updated the highlighter cache and verified full ANSI rendering:".to_owned(),
            role: EntryRole::Reply,
            more: Some(reply_markdown.to_owned()),
            call: None,
            result: None,
        }],
        log_total: 1,
        replies: 1,
        whole: true,
        ..Facts::default()
    };

    let mut app = App::new(None);
    app.set_panes(vec![pane(
        "block-a",
        "alpha/one",
        Status::Idle,
        &["Verify nishiki ANSI highlighting"],
    )]);
    app.tab = Tab::Prompts;
    app.cols = 100;
    let mut history = History::default();
    history.merge(facts);

    let mut terminal = Terminal::new(TestBackend::new(100, 34)).expect("test terminal");
    let mut render = |app: &mut App| {
        let agent = app.current().cloned();
        let shown = agent.as_ref().map(|a| (a, Some(&history)));
        let mut hits = None;
        terminal
            .draw(|frame| hits = Some(draw(frame, app, shown)))
            .expect("app draws");
        let hits = hits.expect("hits recorded");
        app.settle(&hits.tops, hits.anchor, &hits.bars);
        app.cols = hits.width;
    };

    render(&mut app);
    // Open the reply entry so its Markdown and fenced code blocks render in
    // full.
    app.on_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(MouseButton::Left),
            column: 20,
            row: 12,
            modifiers: KeyModifiers::NONE,
        },
        Under {
            target: Some(Target::Entry(entry_id)),
            ..Under::default()
        },
    );
    render(&mut app);

    let ansi = buffer_to_ansi(terminal.backend().buffer());
    assert!(
        ansi.contains("highlight_cached") && ansi.contains("<ESC>[38;2;249;38;114m"),
        "expanded transcript code blocks must render highlighted Rust keywords: {ansi}"
    );
    assert_snapshot!("session_transcript_code_ansi", ansi);
}
