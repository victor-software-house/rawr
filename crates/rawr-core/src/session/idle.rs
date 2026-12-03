//! Transcript conversation idle-age calculation from tail JSONL records.
//!
//! File modification times can advance when background `system` or `progress`
//! entries append to a session JSONL while the user has not interacted for
//! days. This module scans backwards from the end of a transcript for the
//! newest `user` or `assistant` record timestamp.

use std::borrow::Cow;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

/// Initial backward chunk read from the end of a transcript.
const INITIAL_CHUNK: u64 = 64 << 10;

/// Minimal fields read from a transcript JSONL line to find conversation turns.
#[derive(Debug, Deserialize)]
struct TurnRecord<'line> {
    #[serde(rename = "type", borrow, default)]
    tag: Cow<'line, str>,
    #[serde(borrow, default)]
    timestamp: Option<Cow<'line, str>>,
    #[serde(rename = "isMeta", default)]
    is_meta: bool,
    #[serde(rename = "isSidechain", default)]
    sidechain: bool,
    #[serde(rename = "isCompactSummary", default)]
    summary: bool,
}

/// Returns the timestamp of the newest `user` or `assistant` message in
/// `path`, ignoring `system`, `progress`, metadata, sidechain, and other
/// non-conversation records.
#[must_use]
pub fn last_conversation_time(path: &Path) -> Option<SystemTime> {
    let mut file = File::open(path).ok()?;
    let mut end = file.metadata().ok()?.len();
    if end == 0 {
        return None;
    }
    let mut chunk_size = INITIAL_CHUNK;
    while end > 0 {
        let from = end.saturating_sub(chunk_size);
        let bytes = read_range(&mut file, from, end)?;
        let start = if from == 0 {
            0
        } else if let Some(cut) = bytes
            .get(..bytes.len().saturating_sub(1))
            .and_then(|head| memchr::memchr(b'\n', head))
        {
            cut + 1
        } else {
            // One line spans the whole chunk (such as a multi-megabyte tool
            // result); double the window and retry without losing bytes.
            chunk_size = chunk_size.saturating_mul(2);
            continue;
        };
        let slice = bytes.get(start..)?;
        if let Some(at) = newest_turn_in(slice) {
            return Some(at);
        }
        end = from + u64::try_from(start).ok()?;
        chunk_size = INITIAL_CHUNK;
    }
    None
}

/// Returns how long ago the newest `user` or `assistant` message in `path`
/// occurred relative to `now`.
#[must_use]
pub fn conversation_idle(path: &Path, now: SystemTime) -> Option<Duration> {
    let at = last_conversation_time(path)?;
    Some(now.duration_since(at).unwrap_or(Duration::ZERO))
}

fn read_range(file: &mut File, from: u64, to: u64) -> Option<Vec<u8>> {
    file.seek(SeekFrom::Start(from)).ok()?;
    let len = usize::try_from(to.checked_sub(from)?).ok()?;
    let mut bytes = vec![0; len];
    file.read_exact(&mut bytes).ok()?;
    Some(bytes)
}

fn newest_turn_in(bytes: &[u8]) -> Option<SystemTime> {
    bytes.rsplit(|&byte| byte == b'\n').find_map(|line| {
        if line.is_empty() {
            return None;
        }
        let record = serde_json::from_slice::<TurnRecord<'_>>(line).ok()?;
        let conversation = matches!(record.tag.as_ref(), "user" | "assistant")
            && !record.is_meta
            && !record.sidechain
            && !record.summary;
        conversation
            .then(|| record.timestamp.as_deref().and_then(parse_rfc3339))
            .flatten()
    })
}

/// Parses an RFC 3339 timestamp (`YYYY-MM-DDTHH:MM:SS[.frac](Z|±HH:MM)`) into
/// a [`SystemTime`].
#[must_use]
pub(crate) fn parse_rfc3339(stamp: &str) -> Option<SystemTime> {
    let bytes = stamp.as_bytes();
    if bytes.len() < 20
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    if !matches!(bytes[10], b'T' | b't' | b' ') {
        return None;
    }
    let year: i64 = stamp.get(0..4)?.parse().ok()?;
    let month: i64 = stamp.get(5..7)?.parse().ok()?;
    let day: i64 = stamp.get(8..10)?.parse().ok()?;
    let hour: i64 = stamp.get(11..13)?.parse().ok()?;
    let minute: i64 = stamp.get(14..16)?.parse().ok()?;
    let second: i64 = stamp.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=60).contains(&second)
    {
        return None;
    }
    let mut rest = stamp.get(19..)?;
    if let Some(after_dot) = rest.strip_prefix('.') {
        let digits = after_dot.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            return None;
        }
        rest = after_dot.get(digits..)?;
    }
    let offset_secs: i64 = if rest == "Z" || rest == "z" {
        0
    } else if rest.len() == 6 && rest.as_bytes()[3] == b':' {
        let sign = match rest.as_bytes()[0] {
            b'+' => 1_i64,
            b'-' => -1_i64,
            _ => return None,
        };
        let off_h: i64 = rest.get(1..3)?.parse().ok()?;
        let off_m: i64 = rest.get(4..6)?.parse().ok()?;
        if !(0..=23).contains(&off_h) || !(0..=59).contains(&off_m) {
            return None;
        }
        sign * (off_h * 3600 + off_m * 60)
    } else {
        return None;
    };
    let (y, m) = if month <= 2 {
        (year - 1, month + 9)
    } else {
        (year, month - 3)
    };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let utc_secs = days
        .checked_mul(86_400)?
        .checked_add(hour * 3600 + minute * 60 + second)?
        .checked_sub(offset_secs)?;
    let secs = u64::try_from(utc_secs).ok()?;
    UNIX_EPOCH.checked_add(Duration::from_secs(secs))
}
