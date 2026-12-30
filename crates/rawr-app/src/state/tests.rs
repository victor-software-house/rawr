mod keys;
mod layout;
mod panes;
mod scroll;
mod seek;

use ratatui::{
    crossterm::event::{KeyCode, KeyEvent, KeyModifiers, MouseButton, MouseEvent, MouseEventKind},
    layout::Rect,
};
use rawr_core::{catalog::Hit, protocol::Pane, status::Status};

use super::{
    Action, App, Focus, Target, Under,
    fixtures::{agent, pane},
};
use crate::scrollbar::{Geometry, Track};

const OWN: &str = "block-own";

const LEFT: MouseButton = MouseButton::Left;

fn key(code: KeyCode) -> KeyEvent {
    KeyEvent::new(code, KeyModifiers::NONE)
}

fn three_panes(own_titles: &[&str]) -> Vec<Pane> {
    vec![
        pane("block-a", "alpha/one", Status::Working, &["Fix login"]),
        pane(OWN, "work/shell", Status::Stopped, own_titles),
        pane("block-b", "beta/two", Status::Idle, &["Tune search"]),
    ]
}

fn stand_in(own_titles: &[&str]) -> App {
    let mut app = App::stand_in(OWN.to_owned());
    app.set_panes(three_panes(own_titles));
    app
}

/// A search for which the sessions `ids` are the results, as the daemon
/// answers it.
fn search_finds(app: &mut App, ids: &[&str]) {
    app.on_key(KeyEvent::new(KeyCode::Char('f'), KeyModifiers::CONTROL));
    app.set_results(
        ids.iter()
            .map(|id| Hit {
                agent: agent(id, "Found session"),
                snippet: None,
                prompts: 1,
            })
            .collect(),
    );
}

/// A press of the left button on `target`.
fn press_on(app: &mut App, target: Target) -> Action {
    app.on_mouse(
        MouseEvent {
            kind: MouseEventKind::Down(LEFT),
            column: 3,
            row: 3,
            modifiers: KeyModifiers::NONE,
        },
        Under {
            target: Some(target),
            ..Under::default()
        },
    )
}

/// An app with the three panes, the last of which lists two sessions.
fn listed_app() -> App {
    let mut app = App::new(None);
    app.set_panes(vec![
        pane("block-a", "alpha/one", Status::Working, &["Fix login"]),
        pane(OWN, "work/shell", Status::Stopped, &["Fix checkout"]),
        pane(
            "block-b",
            "beta/two",
            Status::Idle,
            &["Tune search", "Add coupons"],
        ),
    ]);
    app
}

fn selected_block(app: &App) -> &str {
    app.selected().map_or("", |pane| pane.block_id.as_str())
}

/// The scrollbar of `list`, `rows` tall at column 30 from row 4, drawn for
/// a view at `offset` of `total` lines.
fn track(list: Focus, rows: u16, (offset, total): (usize, usize)) -> Track {
    Track {
        list,
        area: Rect::new(30, 4, 1, rows),
        geometry: Geometry::new(offset, rows, total),
    }
}

fn pointer(kind: MouseEventKind, row: u16) -> MouseEvent {
    MouseEvent {
        kind,
        column: 30,
        row,
        modifiers: KeyModifiers::NONE,
    }
}

fn on_bar(list: Focus) -> Under {
    Under {
        target: Some(Target::Bar(list)),
        size: (100, 40),
        ..Under::default()
    }
}
