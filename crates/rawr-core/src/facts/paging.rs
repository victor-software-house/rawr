//! On-demand transcript paging (`page` and `around`) for scrolling older or
//! newer entries without keeping the full transcript in memory.

use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::{fs, mem};

use super::records::{Record, results};
use super::stretch::{Stretch, add, last_line_end, read_lines};
use super::{Around, EntryId, KEEP, List, Page, Reading, Said, Way};

/// How far past a page's last line the daemon reads for the results of the
/// page's calls.
pub(super) const AHEAD: u64 = 256 << 10;

/// How many bytes a page reads before it stops, once it holds an entry: a list
/// whose entries lie far apart gives a short page and `more`, and the next page
/// goes on from it. A page with no entry reads on until it finds one.
const PAGE_BYTES: u64 = 4 << 20;

/// The longest line read for the results of a page's calls.
pub(super) const LINE_MOST: u64 = 4 << 20;

/// Up to `count` (at most [`KEEP`]) entries of `list` just before or after the
/// entry `at`, read from the transcript at `path` and kept nowhere. The ids are
/// those the whole transcript's reading gives the same lines. A tool call's
/// result written after the page shows, when it is within `AHEAD` of it.
///
/// # Errors
///
/// Returns an I/O error when the transcript cannot be opened or read.
pub fn page(path: &Path, way: Way, list: List, at: EntryId, count: usize) -> io::Result<Page> {
    let count = count.clamp(1, KEEP);
    let mut file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    match way {
        Way::Older => older(&mut file, path, len, list, at, count),
        Way::Newer => newer(&mut file, len, list, at, count),
    }
    .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "a line could not be read"))
}

/// Up to `count` (at most [`KEEP`]) entries of `list` nearest the byte `at` of
/// the transcript at `path`, half of them before it and half after, or all of
/// them on one side when the other ends in the transcript's first or last
/// line. The entries are read as a page reads them,
/// so the ids, the results across the boundary and the cap on the bytes read
/// are the same.
///
/// # Errors
///
/// Returns an I/O error when the transcript cannot be opened or read.
pub fn around(path: &Path, list: List, at: u64, count: usize) -> io::Result<Around> {
    let count = count.clamp(1, KEEP);
    let mut file = fs::File::open(path)?;
    let len = file.metadata()?.len();
    let invalid = || io::Error::new(io::ErrorKind::InvalidData, "a line could not be read");
    let start = complete_line_start(&mut file, at.min(len), len).ok_or_else(invalid)?;
    // No line is whole yet.
    if start == 0 && line_at(&mut file, start).is_none() {
        return Ok(Around {
            entries: Vec::new(),
            older: false,
            newer: false,
            place: None,
        });
    }
    let before = EntryId {
        line: start,
        index: 0,
    };
    let mut older_page =
        older(&mut file, path, len, list, before, count / 2).ok_or_else(invalid)?;
    let (newer_page, newer_end) = newer_from(
        &mut file,
        len,
        list,
        start,
        |_| true,
        count - older_page.entries.len(),
    )
    .ok_or_else(invalid)?;
    // The newer side read every whole line first, and the older read stopped
    // on its count and not on the cap on the bytes it reads: the older side
    // takes the rest.
    let whole = last_line_end(&mut file, len).ok_or_else(invalid)?;
    if older_page.more
        && older_page.entries.len() == count / 2
        && newer_end >= whole
        && older_page.entries.len() + newer_page.entries.len() < count
    {
        older_page = older(
            &mut file,
            path,
            len,
            list,
            before,
            count - newer_page.entries.len(),
        )
        .ok_or_else(invalid)?;
    }
    let place = newer_page
        .entries
        .first()
        .or_else(|| older_page.entries.last())
        .map(|said| said.id);
    let (older, newer) = (older_page.more, newer_page.more);
    let mut entries = older_page.entries;
    entries.extend(newer_page.entries);
    Ok(Around {
        entries,
        older,
        newer,
        place,
    })
}

/// The entries of `list` in `stretch`.
fn list_of(stretch: &mut Stretch, list: List) -> &mut Vec<Said> {
    match list {
        List::Log => &mut stretch.facts.log,
        List::Activity => &mut stretch.facts.activity,
    }
}

fn older(
    file: &mut fs::File,
    path: &Path,
    len: u64,
    list: List,
    before: EntryId,
    count: usize,
) -> Option<Page> {
    // The line `before` is in gives the entries before it on that line too. At
    // the end of the transcript, where no line starts whole, it gives none.
    let mut here = read_lines(&line_at(file, before.line).unwrap_or_default(), before.line);
    here.facts.log.retain(|said| said.id < before);
    here.facts.activity.retain(|said| said.id < before);
    here.facts.log_total = here.facts.log.len();
    here.facts.activity_total = here.facts.activity.len();
    let mut reading = Reading::from_stretch(len, before.line, here);
    loop {
        let found = list_of(reading.stretch_mut(), list).len();
        let read = before.line - reading.back();
        if reading.back() == 0 || found >= count || (found > 0 && read >= PAGE_BYTES) {
            break;
        }
        reading.step_back(path)?;
    }
    let total = reading.stretch_mut().facts.total(list);
    let mut entries = mem::take(list_of(reading.stretch_mut(), list));
    entries.drain(..entries.len().saturating_sub(count));
    if list == List::Activity {
        reading.stretch_mut().facts.activity = entries;
        results_after(file, before.line, len, reading.stretch_mut())?;
        entries = mem::take(&mut reading.stretch_mut().facts.activity);
    }
    Some(Page {
        entries,
        more: reading.back() > 0 || total > count,
    })
}

fn newer(file: &mut fs::File, len: u64, list: List, after: EntryId, count: usize) -> Option<Page> {
    newer_from(file, len, list, after.line, |id| id > after, count).map(|(page, _)| page)
}

/// The first `count` entries of `list` that `keep` takes, read from the line
/// that starts at byte `start`, with the offset after the last line read.
fn newer_from(
    file: &mut fs::File,
    len: u64,
    list: List,
    start: u64,
    keep: impl Fn(EntryId) -> bool,
    count: usize,
) -> Option<(Page, u64)> {
    file.seek(SeekFrom::Start(start)).ok()?;
    let mut lines = BufReader::with_capacity(1 << 18, &mut *file);
    let mut line = Vec::new();
    let mut stretch = Stretch::default();
    let mut at = start;
    // Where the lines read so far end, and how many entries of the list are
    // kept.
    let mut end = at;
    let mut found = 0;
    while found < count && (found == 0 || end - start < PAGE_BYTES) {
        line.clear();
        let read = lines.read_until(b'\n', &mut line).ok()?;
        if read == 0 || line.last() != Some(&b'\n') {
            break;
        }
        if let Ok(record) = serde_json::from_slice::<Record<'_>>(&line) {
            add(&mut stretch, record, at);
        }
        at += u64::try_from(read).ok()?;
        end = at;
        list_of(&mut stretch, list).retain(|said| keep(said.id));
        found = list_of(&mut stretch, list).len();
    }
    drop(lines);
    let entries = list_of(&mut stretch, list);
    let more = found > count || end < len;
    entries.truncate(count);
    if list == List::Activity {
        results_after(file, end, len, &mut stretch)?;
    }
    let page = Page {
        entries: mem::take(list_of(&mut stretch, list)),
        more,
    };
    Some((page, end))
}

/// The start of the line that holds byte `byte` of the `len` the transcript
/// has, or of the one before it when that line has no line break yet, since a
/// line is read only once it is whole. Byte 0 when no line is whole.
fn complete_line_start(file: &mut fs::File, byte: u64, len: u64) -> Option<u64> {
    let byte = byte.min(len.saturating_sub(1));
    let start = match line_start(file, byte).ok()? {
        Some(start) => start,
        // The line is longer than the most read back, so its start is not
        // found: the line after it is the one nearest.
        None => next_line_start(file, byte).ok()?,
    };
    if line_at(file, start).is_some() {
        return Some(start);
    }
    // The line is the last and not yet whole: the one before it, if any. When
    // that is longer than the most read back too, the entries before it are
    // the nearest, so the place is where the last whole line ends.
    match start.checked_sub(1) {
        Some(before) => line_start(file, before)
            .ok()?
            .or_else(|| last_line_end(file, len)),
        None => Some(0),
    }
}

/// The start of the line that holds byte `byte`: after the last line break
/// before it, read back no further than [`LINE_MOST`]. `None` when there is
/// none within that.
fn line_start(file: &mut fs::File, byte: u64) -> io::Result<Option<u64>> {
    let from = byte.saturating_sub(LINE_MOST);
    file.seek(SeekFrom::Start(from))?;
    let mut head = Vec::new();
    file.by_ref().take(byte - from).read_to_end(&mut head)?;
    Ok(match head.iter().rposition(|byte| *byte == b'\n') {
        Some(at) => u64::try_from(at).ok().map(|at| from + at + 1),
        None if from == 0 => Some(0),
        None => None,
    })
}

/// The start of the line after the one that holds byte `byte`: after the first
/// line break from it on, or the transcript's end when there is none. It reads
/// on without keeping what it reads.
fn next_line_start(file: &mut fs::File, byte: u64) -> io::Result<u64> {
    file.seek(SeekFrom::Start(byte))?;
    let mut lines = BufReader::with_capacity(1 << 18, file);
    let mut at = byte;
    loop {
        let chunk = lines.fill_buf()?;
        let read = chunk.len();
        if let Some(found) = chunk.iter().position(|byte| *byte == b'\n') {
            return Ok(at + u64::try_from(found).unwrap_or(0) + 1);
        }
        if read == 0 {
            return Ok(at);
        }
        lines.consume(read);
        at += u64::try_from(read).unwrap_or(0);
    }
}

/// The bytes of the line that starts at `at`, with its line break.
fn line_at(file: &mut fs::File, at: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(at)).ok()?;
    let mut line = Vec::new();
    BufReader::new(file).read_until(b'\n', &mut line).ok()?;
    (line.last() == Some(&b'\n')).then_some(line)
}

/// Gives the calls of `stretch`'s activity the results written from byte `from`
/// on, up to `AHEAD` of it and up to `len`, until every call has one.
fn results_after(file: &mut fs::File, from: u64, len: u64, stretch: &mut Stretch) -> Option<()> {
    let stop = len.min(from.saturating_add(AHEAD));
    file.seek(SeekFrom::Start(from)).ok()?;
    let mut lines = BufReader::with_capacity(1 << 18, file);
    let mut line = Vec::new();
    let mut at = from;
    while at < stop
        && stretch
            .facts
            .activity
            .iter()
            .any(|said| said.result.is_none())
    {
        line.clear();
        // A line longer than the most is not read whole.
        let read = lines
            .by_ref()
            .take(LINE_MOST)
            .read_until(b'\n', &mut line)
            .ok()?;
        if read == 0 || line.last() != Some(&b'\n') {
            break;
        }
        at += u64::try_from(read).ok()?;
        if let Ok(record) = serde_json::from_slice::<Record<'_>>(&line)
            && record.tag == "user"
            && !record.is_meta
            && !record.summary
            && !record.sidechain
            && let Some(content) = record.message.and_then(|message| message.content)
        {
            results(stretch, content);
        }
    }
    Some(())
}
