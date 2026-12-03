//! The calls that move the user around Rex: a session's windows and layers,
//! focusing a block, asking the Rex app to show a session, moving or
//! floating a block, and reading and typing into a terminal.

mod terminal;

use std::thread;
use std::time::Duration;

use anyhow::{Context, Result};
use serde::Deserialize;
use serde::de::IgnoredAny;
use serde_json::json;
pub use terminal::{Input, Key, Process, Processes, Size};

use super::client::Client;

/// A session's windows, from `session.view`.
#[derive(Debug, Clone, Deserialize)]
pub struct View {
    /// Active window ID in this Rex session, if any.
    #[serde(default)]
    pub active_window_id: Option<String>,
    /// All windows belonging to this session.
    #[serde(default)]
    pub windows: Vec<Window>,
}

/// One window in a Rex session.
#[derive(Debug, Clone, Deserialize)]
pub struct Window {
    /// Window identifier.
    #[serde(rename = "window_id")]
    pub id: String,
    /// Optional user-assigned tab label.
    #[serde(default)]
    pub label: Option<String>,
    /// Tiled and floating layers inside this window.
    #[serde(default)]
    pub layers: Vec<Layer>,
    /// The block drawn over the whole window, when one is zoomed.
    #[serde(default)]
    pub zoomed_block_id: Option<String>,
    /// The window's focused block, which receives typing while active.
    #[serde(default)]
    pub focused_block_id: Option<String>,
}

/// One tiled or floating layer inside a Rex window.
#[derive(Debug, Clone, Deserialize)]
pub struct Layer {
    /// `tiled` for the layer that fills the window; anything else floats.
    #[serde(rename = "kind")]
    pub layout: String,
    /// `[x, y, w, h]`, fractions of the window.
    pub bounds: [f64; 4],
    /// `minimized` for a floating layer that is not drawn.
    #[serde(default)]
    pub state: Option<String>,
    /// Layer identifier.
    #[serde(rename = "layer_id")]
    pub id: String,
    /// Blocks laid out inside this layer.
    #[serde(default)]
    pub blocks: Vec<LayerBlock>,
}

/// Reference to a block placed in a [`Layer`].
#[derive(Debug, Clone, Deserialize)]
pub struct LayerBlock {
    /// Rex block identifier.
    pub block_id: String,
}

impl Layer {
    /// Whether this layer floats above the tiled layout.
    #[must_use]
    pub fn floats(&self) -> bool {
        self.layout != "tiled"
    }

    /// Whether this floating layer is currently minimized.
    #[must_use]
    pub fn minimized(&self) -> bool {
        self.state.as_deref() == Some("minimized")
    }

    fn holds(&self, block_id: &str) -> bool {
        self.blocks.iter().any(|block| block.block_id == block_id)
    }
}

impl View {
    /// The window and layer that hold `block_id`, and the window's place in
    /// the tab order, from 1.
    #[must_use]
    pub fn find(&self, block_id: &str) -> Option<(usize, &Window, &Layer)> {
        self.windows.iter().enumerate().find_map(|(index, window)| {
            window
                .layers
                .iter()
                .find(|layer| layer.holds(block_id))
                .map(|layer| (index + 1, window, layer))
        })
    }

    /// The focused block of this session's active window, when known.
    #[must_use]
    pub fn focused_block(&self) -> Option<&str> {
        let active = self.active_window_id.as_deref()?;
        self.windows
            .iter()
            .find(|window| window.id == active)
            .and_then(|window| window.focused_block_id.as_deref())
    }
}

/// A client connected to the server, from `client.list`.
#[derive(Debug, Deserialize)]
struct Connected {
    client_id: String,
    #[serde(rename = "info", default)]
    client: Option<ClientIdentity>,
    #[serde(default)]
    session_ids: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct ClientIdentity {
    #[serde(rename = "kind")]
    role: String,
}

#[derive(Debug, Deserialize)]
struct ClientList {
    #[serde(default)]
    clients: Vec<Connected>,
}

#[derive(Debug, Deserialize)]
struct Created {
    #[serde(default)]
    block_ids: Vec<String>,
}

/// Whether a newly opened Rex tab steals focus in its session.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TabFocus {
    /// Keep focus on the user's current tab.
    Background,
}

#[derive(Debug, Deserialize)]
struct NewWindow {
    window_id: String,
    /// The schema allows `null` for the list and for each ID.
    #[serde(default)]
    block_ids: Option<Vec<Option<String>>>,
}

/// A tab [`Client::open_tab`] opened: its window and its one block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTab {
    /// Newly created Rex window identifier.
    pub window_id: String,
    /// The tab's block; `None` when the server sent no ID for it, which
    /// the schema allows.
    pub block_id: Option<String>,
}

impl Client {
    /// Returns the window and layer layout of `session_id`.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses the call.
    pub fn view(&mut self, session_id: &str) -> Result<View> {
        self.call("session.view", &json!({ "session_id": session_id }))
    }

    /// Focuses `block_id` and makes its window the session's active window.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses the call.
    pub fn focus_block(&mut self, session_id: &str, block_id: &str) -> Result<()> {
        self.call::<_, IgnoredAny>(
            "session.focus_block",
            &json!({ "session_id": session_id, "block_id": block_id }),
        )?;
        Ok(())
    }

    /// Asks the Rex app attached to `near` (or the first app connected) to
    /// show `session_id`'s `window_id`, as its Go to Session action does.
    /// The app performs it only while its Remote Control setting is on.
    ///
    /// # Errors
    ///
    /// Fails when no app is connected or the app refuses.
    pub fn show(&mut self, near: &str, session_id: &str, window_id: &str) -> Result<()> {
        let list: ClientList = self.call("client.list", &json!({}))?;
        let apps: Vec<&Connected> = list
            .clients
            .iter()
            .filter(|connected| {
                connected
                    .client
                    .as_ref()
                    .is_some_and(|identity| identity.role == "app")
            })
            .collect();
        let app = apps
            .iter()
            .find(|client| client.session_ids.iter().any(|id| id == near))
            .or_else(|| apps.first())
            .context("no Rex app is connected to show the pane")?;
        self.call::<_, IgnoredAny>(
            "client.perform",
            &json!({
                "client_id": app.client_id,
                "action": "session.select",
                "args": { "session_id": session_id, "window_id": window_id },
                "origin": "api",
            }),
        )?;
        Ok(())
    }

    /// Opens a floating layer at `bounds` in `window_id` that runs `command`,
    /// without focusing it, so the window and the app's view stay as they
    /// are. Returns the new block's ID.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses the call or creates no block.
    pub fn float_command(
        &mut self,
        session_id: &str,
        window_id: &str,
        bounds: [f64; 4],
        command: &[String],
        size: &Size,
    ) -> Result<String> {
        let created: Created = self.call(
            "session.new_layer",
            &json!({
                "session_id": session_id,
                "window_id": window_id,
                "bounds": bounds,
                "focus": false,
                "layout": { "block": {
                    "flavor": "com.superlogical.terminal.shell",
                    "label": "rawr",
                    "options": { "command": command, "size": size },
                } },
            }),
        )?;
        created
            .block_ids
            .into_iter()
            .next()
            .context("Rex opened the layer with no block")
    }

    /// Closes the one block `block_id`, by its ID, and nothing else: other
    /// blocks in its layer stay, and a label, which any program may set,
    /// never picks the block.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses the call.
    /// It never closes the last block of a window, which would close the
    /// window too.
    pub fn close_block(&mut self, session_id: &str, block_id: &str) -> Result<()> {
        self.call::<_, IgnoredAny>(
            "block.close",
            &json!({ "session_id": session_id, "block_id": block_id, "keep_last": true }),
        )?;
        Ok(())
    }

    /// Undoes the zoom in the window that holds `block_id`, so every block
    /// in it shows.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses the call.
    pub fn unzoom(&mut self, session_id: &str, block_id: &str) -> Result<()> {
        self.call::<_, IgnoredAny>(
            "session.zoom_block",
            &json!({ "session_id": session_id, "block_id": block_id, "zoom": false }),
        )?;
        Ok(())
    }

    /// Draws a minimized floating layer again, raised and focused.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses the call.
    pub fn restore_layer(&mut self, session_id: &str, layer_id: &str) -> Result<()> {
        self.call::<_, IgnoredAny>(
            "session.set_layer_state",
            &json!({
                "session_id": session_id,
                "layer_id": layer_id,
                "state": "normal",
                "focus": true,
            }),
        )?;
        Ok(())
    }

    /// Opens a tab in `session_id`, labelled `label`, that runs `command` in
    /// `cwd` through the user's login shell, so it finds what their own
    /// terminals find.
    ///
    /// # Errors
    ///
    /// Fails when the server refuses the call.
    pub fn open_tab(
        &mut self,
        session_id: &str,
        label: &str,
        cwd: &str,
        command: &[String],
        focus: TabFocus,
    ) -> Result<NewTab> {
        let created: NewWindow = self.call(
            "session.new_window",
            &json!({
                "session_id": session_id,
                "window_label": label,
                "focus": match focus {
                    TabFocus::Background => false,
                },
                "layout": { "block": {
                    "flavor": "com.superlogical.terminal.shell",
                    "label": "claude",
                    "options": { "command": command, "cwd": cwd },
                } },
            }),
        )?;
        let block_id = created.block_ids.into_iter().flatten().flatten().next();
        Ok(NewTab {
            window_id: created.window_id,
            block_id,
        })
    }

    /// Asks the Rex app near `near` to show the tab `window_id` that
    /// [`Self::open_tab`] just opened in `session_id`.
    ///
    /// # Errors
    ///
    /// Fails when no app is connected or the app refuses.
    pub fn show_new_tab(&mut self, near: &str, session_id: &str, window_id: &str) -> Result<()> {
        // The app learns of the new tab a moment after the server makes it,
        // and a request to show a tab it has not heard of yet does nothing;
        // asking once more after that moment lands either way.
        self.show(near, session_id, window_id)?;
        thread::sleep(Duration::from_millis(200));
        self.show(near, session_id, window_id)
    }
}
