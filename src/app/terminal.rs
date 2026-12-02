//! The terminal while the app owns it: raw mode, the alternate screen,
//! mouse reporting and a hidden cursor, all on stderr, since stdout carries
//! only the chosen command. One guard takes the terminal and gives it back.

use std::io::{self, Stderr, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use std::{fmt, mem, panic};

use anyhow::{Context, Result};
use ratatui::Terminal;
use ratatui::backend::CrosstermBackend;
use ratatui::crossterm::cursor::{Hide, SetCursorStyle, Show};
use ratatui::crossterm::event::{
    self, DisableBracketedPaste, DisableFocusChange, DisableMouseCapture, EnableBracketedPaste,
    EnableFocusChange, EnableMouseCapture,
};
use ratatui::crossterm::terminal::{
    BeginSynchronizedUpdate, Clear, ClearType, EndSynchronizedUpdate, EnterAlternateScreen,
    LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui::crossterm::{execute, queue};

use super::report::{TITLE_BYTES, one_line};

/// How long input is read and dropped after mouse reporting stops, so reports
/// already on their way are not typed into the shell.
const DRAIN: Duration = Duration::from_millis(50);

/// Largest frame buffer capacity kept between consecutive active draws; a
/// larger burst buffer is released right after flushing so memory returns to
/// the allocator.
const KEPT_FRAME_BYTES: usize = 32 * 1024;

/// Buffers one synchronized frame in memory and flushes it in a single write
/// without keeping a large fixed `BufWriter` allocation across idle periods.
struct FrameWriter<W = Stderr> {
    out: W,
    buffer: Vec<u8>,
}

impl FrameWriter<Stderr> {
    fn stderr() -> Self {
        Self::new(io::stderr())
    }
}

impl<W> FrameWriter<W> {
    const fn new(out: W) -> Self {
        Self {
            out,
            buffer: Vec::new(),
        }
    }
}

impl<W: Write> Write for FrameWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.buffer.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if !self.buffer.is_empty() {
            let result = self.out.write_all(&self.buffer);
            if self.buffer.capacity() > KEPT_FRAME_BYTES {
                drop(mem::take(&mut self.buffer));
            } else {
                self.buffer.clear();
            }
            result?;
        }
        self.out.flush()
    }
}

/// The terminal's writer: stderr, buffered per frame so each frame writes
/// whole.
type Out = CrosstermBackend<FrameWriter<Stderr>>;

/// Whether the app holds the terminal now. It is one per process, as the
/// terminal is, and lets the panic hook and the guard give it back once.
static HELD: AtomicBool = AtomicBool::new(false);

/// Whether the app set the pane's terminal title, which the guard then
/// empties as it gives the terminal back. The panic hook reads it too.
static TITLED: AtomicBool = AtomicBool::new(false);

/// Clears the Program Status Protocol (OSC 7501) record the app reports
/// under `id=rawr`, so the pane shows no status once the app is gone.
const STATUS_CLEAR: &[u8] = b"\x1b]7501;state=clear:id=rawr\x1b\\";

/// Empties the terminal title (OSC 2), as a new shell leaves it: Rex keeps no
/// title stack to pop.
const TITLE_CLEAR: &[u8] = b"\x1b]2;\x07";

/// The OSC 2 sequence that sets the terminal title to `title`, with control
/// characters turned into spaces so the title cannot end the sequence.
fn title_sequence(title: &str) -> Vec<u8> {
    format!("\x1b]2;{}\x07", one_line(title, TITLE_BYTES)).into_bytes()
}

/// The pointer shapes the app asks for with OSC 22.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pointer {
    /// The hand, over a row that takes a click.
    Hand,
    /// The terminal's own pointer.
    Default,
}

impl Pointer {
    /// The OSC 22 sequence that sets this shape; terminals that do not know
    /// OSC 22 ignore it.
    fn sequence(self) -> &'static [u8] {
        match self {
            Self::Hand => b"\x1b]22;pointer\x1b\\",
            Self::Default => b"\x1b]22;default\x1b\\",
        }
    }
}

/// The terminal, taken over for the app; dropping it gives it back.
pub(crate) struct Screen {
    terminal: Option<Terminal<Out>>,
    pointer: Pointer,
}

impl fmt::Debug for Screen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Screen")
            .field("hibernating", &self.terminal.is_none())
            .field("pointer", &self.pointer)
            .finish_non_exhaustive()
    }
}

/// Whether a frame begins on an existing diff buffer or on a freshly recreated
/// terminal after [`Screen::hibernate`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FrameStart {
    Diff,
    FullRepaint,
}

/// Queues the synchronized-update opening sequence (and a full clear on a wake
/// repaint so empty diff cells erase any pre-hibernation glyphs).
fn begin_frame(out: &mut impl Write, start: FrameStart) -> Result<()> {
    queue!(out, BeginSynchronizedUpdate).context("start the frame")?;
    if start == FrameStart::FullRepaint {
        queue!(out, Clear(ClearType::All)).context("clear the screen")?;
    }
    Ok(())
}

impl Screen {
    /// Takes the terminal: raw mode, the alternate screen, mouse reporting
    /// with motion for hover, and a hidden cursor; with `title`, it also sets
    /// the pane's terminal title, which giving the terminal back empties. A
    /// panic gives it back first, since the release build aborts and runs no
    /// destructor.
    ///
    /// # Errors
    ///
    /// Fails when the terminal refuses raw mode or a write to stderr fails;
    /// whatever was already set is undone.
    pub(crate) fn enter(title: Option<&str>) -> Result<Self> {
        let previous = panic::take_hook();
        panic::set_hook(Box::new(move |info| {
            leave();
            previous(info);
        }));
        enable_raw_mode().context("enter raw mode")?;
        HELD.store(true, Ordering::Release);
        TITLED.store(title.is_some(), Ordering::Release);
        let mut err = io::stderr();
        let taken = execute!(
            err,
            EnterAlternateScreen,
            EnableMouseCapture,
            EnableFocusChange,
            EnableBracketedPaste,
            Hide
        )
        .context("take the screen")
        .and_then(|()| {
            if let Some(title) = title {
                io::stderr()
                    .write_all(&title_sequence(title))
                    .context("set the pane's title")?;
            }
            Terminal::new(CrosstermBackend::new(FrameWriter::stderr())).context("start drawing")
        });
        match taken {
            Ok(terminal) => Ok(Self {
                terminal: Some(terminal),
                pointer: Pointer::Default,
            }),
            Err(error) => {
                leave();
                Err(error)
            }
        }
    }

    /// Drops the double cell buffers and frame buffer while keeping the
    /// alternate screen and last drawn pixels intact in the terminal emulator.
    pub(crate) fn hibernate(&mut self) {
        self.terminal = None;
        // `ratatui::Terminal::drop` calls `show_cursor()`; re-hide it so
        // hibernating panes do not show a stray cursor.
        let _ = execute!(io::stderr(), Hide);
    }

    /// Draws one frame and writes it whole, inside a synchronized update,
    /// so the terminal never shows half of one. Recreates the terminal buffers
    /// on demand after [`Self::hibernate`].
    ///
    /// # Errors
    ///
    /// Fails when a write to stderr fails.
    pub(crate) fn draw(&mut self, render: impl FnOnce(&mut ratatui::Frame<'_>)) -> Result<()> {
        let start = if self.terminal.is_none() {
            FrameStart::FullRepaint
        } else {
            FrameStart::Diff
        };
        let terminal = match &mut self.terminal {
            Some(terminal) => terminal,
            None => self.terminal.insert(
                Terminal::new(CrosstermBackend::new(FrameWriter::stderr()))
                    .context("start drawing")?,
            ),
        };
        begin_frame(terminal.backend_mut(), start)?;
        terminal.draw(render).context("draw the frame")?;
        let out = terminal.backend_mut();
        queue!(out, EndSynchronizedUpdate).context("end the frame")?;
        out.flush().context("write the frame")?;
        Ok(())
    }

    /// Sets the pointer shape, writing only when it changes.
    ///
    /// # Errors
    ///
    /// Fails when the write to stderr fails.
    pub(crate) fn set_pointer(&mut self, pointer: Pointer) -> Result<()> {
        if pointer == self.pointer {
            return Ok(());
        }
        let mut err = io::stderr();
        err.write_all(pointer.sequence())
            .and_then(|()| err.flush())
            .context("set the pointer shape")?;
        self.pointer = pointer;
        Ok(())
    }
}

impl Drop for Screen {
    fn drop(&mut self) {
        leave();
    }
}

/// Gives the terminal back as it was found: the default pointer, no mouse
/// reporting, the cursor, the main screen and cooked mode. It runs once
/// however many paths call it, and never fails: each step is best effort, so
/// one refusal does not stop the rest.
fn leave() {
    if !HELD.swap(false, Ordering::AcqRel) {
        return;
    }
    let mut err = io::stderr();
    let _ = err.write_all(Pointer::Default.sequence());
    let _ = err.write_all(STATUS_CLEAR);
    if TITLED.swap(false, Ordering::AcqRel) {
        let _ = err.write_all(TITLE_CLEAR);
    }
    let _ = execute!(
        err,
        DisableBracketedPaste,
        DisableFocusChange,
        DisableMouseCapture,
        SetCursorStyle::DefaultUserShape,
        Show,
        LeaveAlternateScreen
    );
    let deadline = Instant::now() + DRAIN;
    while let Some(left) = deadline.checked_duration_since(Instant::now()) {
        match event::poll(left) {
            Ok(true) => {
                let _ = event::read();
            }
            Ok(false) | Err(_) => break,
        }
    }
    let _ = disable_raw_mode();
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::{FrameWriter, KEPT_FRAME_BYTES, STATUS_CLEAR, TITLE_CLEAR, title_sequence};

    #[test]
    fn the_clear_record_matches_the_protocol() {
        assert_eq!(STATUS_CLEAR, b"\x1b]7501;state=clear:id=rawr\x1b\\");
    }

    #[test]
    fn the_title_sequences_match_osc_2() {
        assert_eq!(title_sequence("Fix checkout"), b"\x1b]2;Fix checkout\x07");
        assert_eq!(TITLE_CLEAR, b"\x1b]2;\x07");
    }

    #[test]
    fn a_title_cannot_end_its_own_sequence() {
        assert_eq!(title_sequence("a\u{7}\u{1b}]0;b"), b"\x1b]2;a  ]0;b\x07");
    }

    #[test]
    fn frame_writer_flushes_whole_frame_and_releases_oversized_buffers() {
        let mut writer = FrameWriter::new(Vec::new());
        writer.write_all(b"small frame").expect("buffer write");
        assert!(writer.out.is_empty(), "buffered until flush");
        writer.flush().expect("flush small frame");
        assert_eq!(writer.out, b"small frame");

        let large = vec![b'x'; KEPT_FRAME_BYTES + 1024];
        writer.write_all(&large).expect("buffer large frame");
        writer.flush().expect("flush large frame");
        assert_eq!(writer.buffer.capacity(), 0);
        assert_eq!(writer.out.len(), b"small frame".len() + large.len());
    }

    #[test]
    fn wake_repaint_queues_clear_all_inside_synchronized_update() {
        let mut diff_out = FrameWriter::new(Vec::new());
        super::begin_frame(&mut diff_out, super::FrameStart::Diff).expect("diff frame header");
        diff_out.flush().expect("flush diff header");
        let diff_bytes = String::from_utf8(diff_out.out).expect("utf8 sequences");
        assert!(diff_bytes.contains("\x1b[?2026h"), "{diff_bytes:?}");
        assert!(!diff_bytes.contains("\x1b[2J"), "{diff_bytes:?}");

        let mut wake_out = FrameWriter::new(Vec::new());
        super::begin_frame(&mut wake_out, super::FrameStart::FullRepaint)
            .expect("wake frame header");
        wake_out.flush().expect("flush wake header");
        let wake_bytes = String::from_utf8(wake_out.out).expect("utf8 sequences");
        let sync_at = wake_bytes
            .find("\x1b[?2026h")
            .expect("BeginSynchronizedUpdate emitted");
        let clear_at = wake_bytes.find("\x1b[2J").expect("Clear(All) emitted");
        assert!(sync_at < clear_at, "{wake_bytes:?}");
    }
}
