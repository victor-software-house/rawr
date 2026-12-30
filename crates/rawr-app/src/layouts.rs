//! The entries of the prompts and the activity, laid out once.
//!
//! An entry is wrapped, and its text drawn as markdown or code, for a width
//! and a fold state. The result is kept, so a frame costs a lookup for each
//! entry, and only the entries in view are built into rows. What changes
//! between frames, the age, the fold marker and the bar under the pointer,
//! is not kept: the view draws it over the kept rows.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
};

use ratatui::text::Line;
use rawr_core::facts::EntryId;

/// One entry laid out for a width and a fold state.
#[derive(Debug)]
pub(crate) struct Laid {
    /// The entry's rows, without the columns the view draws over: the age and
    /// the fold marker before the first row, the bar or blanks before the rest.
    pub(crate) lines: Vec<Line<'static>>,
    /// How many columns those take on every row but the first.
    pub(crate) indent: usize,
    /// Whether a click on the entry opens or folds it.
    pub(crate) folds: bool,
    /// The row that ends with what a folded entry leaves out, which draws
    /// plain under the pointer.
    pub(crate) tail: Option<usize>,
}

/// Whether an entry is laid out folded or expanded.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub(crate) enum Folding {
    Folded,
    Open,
}

/// The laid out entries of the transcript shown, at one width.
#[derive(Debug, Default)]
pub(crate) struct Layouts {
    transcript: Option<PathBuf>,
    width: usize,
    entries: HashMap<(EntryId, Folding), Laid>,
    /// How many entries were laid out, for the tests.
    #[cfg(test)]
    laid: usize,
}

impl Layouts {
    /// Keeps what is laid out for `transcript` at `width`, and forgets it all
    /// when either changes, so what is held stays within one transcript's
    /// entries.
    pub(crate) fn show(&mut self, transcript: &Path, width: usize) {
        if self.width != width || self.transcript.as_deref() != Some(transcript) {
            self.entries.clear();
            self.width = width;
            transcript.clone_into(self.transcript.get_or_insert_default());
        }
    }

    /// The entry `id`, open or folded, laid out by `lay` unless it is held.
    pub(crate) fn get(
        &mut self,
        id: EntryId,
        folding: Folding,
        lay: impl FnOnce() -> Laid,
    ) -> &Laid {
        self.entries.entry((id, folding)).or_insert_with(|| {
            #[cfg(test)]
            {
                self.laid += 1;
            }
            lay()
        })
    }

    /// The entries `ids` of `transcript` changed or went: forgets them, so each
    /// that is shown again is laid out as it is now.
    pub(crate) fn forget(&mut self, transcript: &Path, ids: &[EntryId]) {
        if ids.is_empty() || self.transcript.as_deref() != Some(transcript) {
            return;
        }
        let gone: HashSet<EntryId> = ids.iter().copied().collect();
        self.entries.retain(|(id, _), _| !gone.contains(id));
    }

    /// Drops every cached layout and releases the map's backing storage.
    pub(crate) fn clear(&mut self) {
        self.entries.clear();
        self.entries.shrink_to_fit();
        self.transcript = None;
        self.width = 0;
    }

    /// How many entries were laid out so far.
    #[cfg(test)]
    pub(crate) fn laid(&self) -> usize {
        self.laid
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use rawr_core::facts::EntryId;

    use super::{Folding, Laid, Layouts};

    #[test]
    fn clear_drops_entries_and_resets_transcript_state() {
        let mut layouts = Layouts::default();
        layouts.show(Path::new("/work/session.jsonl"), 80);
        let _ = layouts.get(EntryId { line: 1, index: 0 }, Folding::Folded, || Laid {
            lines: Vec::new(),
            indent: 0,
            folds: false,
            tail: None,
        });
        assert_eq!(layouts.entries.len(), 1);
        layouts.clear();
        assert!(layouts.entries.is_empty());
        assert_eq!(layouts.entries.capacity(), 0);
        assert!(layouts.transcript.is_none());
        assert_eq!(layouts.width, 0);
    }
}
