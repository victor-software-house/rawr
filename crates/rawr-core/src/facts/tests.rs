use std::{
    fmt::Write as _,
    fs::{self, File, OpenOptions},
    io::{self, BufRead, BufReader, ErrorKind, Write as _},
    os::unix::net::UnixStream,
    path::Path,
    thread,
    time::{Duration, Instant},
};

use ctl_fixture::suite;
use rstest::rstest;
use serde_json::{Value, json, value::RawValue};

use super::{
    AHEAD, EntryId, Facts, KEEP, LINE_MOST, List, RESULT_CHARS, Reading, Said, Stretch, TEXT_CHARS,
    Way, around, clean, page, read_forward, results, tasks,
};
use crate::protocol::{FromDaemon, ToDaemon};

/// A transcript of `turns` turns: a prompt, then a reply that creates
/// a task, edits a file and, every fifth turn, carries a long text, so
/// some lines are longer than one part.
fn transcript(turns: usize) -> String {
    let mut text = String::new();
    for turn in 0..turns {
        let at = format!("2026-01-01T00:{:02}:{:02}Z", turn / 60 % 60, turn % 60);
        // The last turn's edit gets its result at the start of this one.
        if turn > 0 {
            let _ = write!(
                text,
                r#"{{"type":"user","timestamp":"{at}","message":{{"content":[{{"type":"tool_result","tool_use_id":"e{}","content":"edited {}"}}]}}}}"#,
                turn - 1,
                turn - 1
            );
            text.push('\n');
        }
        let _ = write!(
            text,
            r#"{{"type":"user","timestamp":"{at}","gitBranch":"b{}","message":{{"content":"prompt {turn}"}}}}"#,
            turn / 100
        );
        text.push('\n');
        let long = if turn % 5 == 0 { "x".repeat(300_000) } else { String::new() };
        let _ = write!(
            text,
            r#"{{"type":"assistant","timestamp":"{at}","message":{{"model":"m{}","usage":{{"output_tokens":{turn}}},"content":[{{"type":"text","text":"{long}"}},{{"type":"tool_use","name":"TaskCreate","input":{{"subject":"task {turn}"}}}},{{"type":"tool_use","name":"TaskUpdate","input":{{"taskId":"{}","status":"completed"}}}},{{"type":"tool_use","id":"e{turn}","name":"Edit","input":{{"file_path":"f{}"}}}}]}}}}"#,
            turn / 50,
            turn / 2 + 1,
            turn % 7
        );
        text.push('\n');
    }
    text
}

#[test]
fn text_that_fits_once_cleaned_gets_no_ellipsis() {
    let text = format!("{}{}", "a".repeat(TEXT_CHARS), "\u{1}".repeat(10));
    assert_eq!(clean(&text), "a".repeat(TEXT_CHARS));
}

#[test]
fn a_long_tool_result_ends_with_an_ellipsis() {
    let content = json!([{
        "type": "tool_result",
        "tool_use_id": "call-1",
        "content": "x".repeat(RESULT_CHARS + 5),
    }]);
    let content = RawValue::from_string(content.to_string()).expect("a raw value");
    let mut stretch = Stretch::default();
    results(&mut stretch, &content);
    let (call, outcome) = stretch.results.pop().expect("a result");
    assert_eq!(call, "call-1");
    assert_eq!(outcome.text.chars().count(), RESULT_CHARS + 1);
    assert!(outcome.text.ends_with('…'));
}

/// The facts of the whole file, read from its first line on.
fn forward(path: &Path) -> Facts {
    let mut opened = File::open(path).expect("open the transcript");
    let (stretch, _) = read_forward(&mut opened, 0).expect("read the transcript");
    let mut facts = stretch.facts;
    facts.tasks = tasks(&stretch.ops);
    facts.whole = true;
    facts
}

#[test]
fn reading_back_gives_what_reading_forward_does() {
    let suite = suite!();
    let root = suite.scenario("back");
    let path = root.file("transcript.jsonl", transcript(400));
    let mut reading = Reading::default();
    assert_eq!(reading.catch_up(&path), Some(true));
    let mut steps = 0;
    while !reading.whole() {
        reading.step_back(&path).expect("step back");
        steps += 1;
    }
    assert!(steps > 1, "the transcript took {steps} parts");
    assert_eq!(reading.facts(), forward(&path));
    // Each edit but the last has its result, though parts split them.
    let results = reading
        .facts()
        .activity
        .iter()
        .filter(|said| said.result.is_some())
        .count();
    assert_eq!(results, KEEP - 1);
}

/// Every entry of the log and the activity, by id.
fn ids(facts: &Facts) -> Vec<EntryId> {
    facts
        .log
        .iter()
        .chain(&facts.activity)
        .map(|said| said.id)
        .collect()
}

#[test]
fn a_line_read_twice_gives_the_same_ids() {
    let suite = suite!();
    let root = suite.scenario("ids");
    let path = root.file("transcript.jsonl", transcript(40));
    let first = forward(&path);
    // Read again, from the newest line back in parts, and once more
    // from the first line.
    let mut reading = Reading::default();
    reading.catch_up(&path).expect("catch up");
    while !reading.whole() {
        reading.step_back(&path).expect("step back");
    }
    let again = reading.facts();
    assert_eq!(ids(&first), ids(&again));
    assert_eq!(ids(&first), ids(&forward(&path)));
    let all = ids(&first);
    assert!(all.len() > 1);
    // No two entries share an id, and an assistant line that gives several
    // entries numbers them in order.
    let mut sorted = all.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(sorted.len(), all.len());
    assert!(
        sorted.iter().any(|id| id.index > 0),
        "a line gave more than one entry"
    );
}

#[test]
fn the_newest_lines_come_first() {
    let suite = suite!();
    let root = suite.scenario("first");
    let path = root.file("transcript.jsonl", transcript(400));
    let mut reading = Reading::default();
    reading.catch_up(&path).expect("catch up");
    reading.step_back(&path).expect("step back");
    let facts = reading.facts();
    assert!(!facts.whole);
    assert_eq!(facts.last_prompt.as_deref(), Some("prompt 399"));
    assert_eq!(facts.model.as_deref(), Some("m7"));
}

#[test]
fn every_entry_is_counted_past_the_ones_kept() {
    let suite = suite!();
    let root = suite.scenario("totals");
    let path = root.file("large.jsonl", transcript(400));
    let mut reading = Reading::default();
    reading.catch_up(&path).expect("catch up");
    reading.step_back(&path).expect("step back");
    // Part of the transcript is read: the count is of the lines so far,
    // and older entries may exist.
    let partial = reading.facts();
    assert!(!partial.whole);
    assert!(partial.activity_total < 400, "{}", partial.activity_total);
    assert!(partial.older(List::Activity));
    while !reading.whole() {
        reading.step_back(&path).expect("step back");
    }
    let facts = reading.facts();
    // Each turn has one prompt and one edit, and every fifth turn a reply.
    assert_eq!((facts.log_total, facts.activity_total), (480, 400));
    assert_eq!((facts.log.len(), facts.activity.len()), (KEEP, KEEP));
    assert!(facts.older(List::Log) && facts.older(List::Activity));
    assert_eq!(facts, forward(&path));

    // A transcript that fits in the facts has nothing older.
    let path = root.file("small.jsonl", transcript(40));
    let mut reading = Reading::default();
    reading.catch_up(&path).expect("catch up");
    while !reading.whole() {
        reading.step_back(&path).expect("step back");
    }
    let facts = reading.facts();
    assert_eq!(facts.activity_total, 40);
    assert!(!facts.older(List::Log) && !facts.older(List::Activity));
}

/// One line of a transcript.
fn line(value: &Value) -> String {
    format!("{value}\n")
}

fn prompt(text: &str) -> String {
    line(&json!({
        "type": "user",
        "timestamp": "2026-01-01T00:00:00Z",
        "message": {"content": text},
    }))
}

/// A reply with `parts`, such as text and tool calls.
fn reply(parts: &[Value]) -> String {
    line(&json!({
        "type": "assistant",
        "timestamp": "2026-01-01T00:00:01Z",
        "message": {"model": "m", "content": parts},
    }))
}

fn text(text: &str) -> Value {
    json!({"type": "text", "text": text})
}

fn bash(id: &str, command: &str) -> Value {
    json!({"type": "tool_use", "id": id, "name": "Bash", "input": {"command": command}})
}

/// What the call `id` gave back.
fn output(id: &str, out: &str) -> String {
    line(&json!({
        "type": "user",
        "timestamp": "2026-01-01T00:00:02Z",
        "message": {"content": [{"type": "tool_result", "tool_use_id": id, "content": out}]},
    }))
}

/// `count` turns, each of three lines: a prompt, a reply with a call, and
/// the call's result.
fn turns(count: usize) -> Vec<String> {
    (0..count)
        .map(|turn| {
            [
                prompt(&format!("prompt {turn}")),
                reply(&[
                    text(&format!("reply {turn}")),
                    bash(&format!("c{turn}"), &format!("echo {turn}")),
                ]),
                output(&format!("c{turn}"), &format!("out {turn}")),
            ]
            .concat()
        })
        .collect()
}

/// What `list` has of a transcript's facts.
fn of(facts: &Facts, list: List) -> Vec<Said> {
    facts.entries(list).to_vec()
}

#[rstest]
#[case::activity(List::Activity, 700)]
#[case::log(List::Log, 850)]
fn a_page_holds_the_entries_before_the_one_asked(#[case] list: List, #[case] ended: usize) {
    let suite = suite!();
    let root = suite.scenario("older");
    let all = turns(1000);
    let path = root.file("transcript.jsonl", all.concat());
    // The same lines, ending where the page ends, read as the daemon reads
    // them for the facts.
    let prefix = root.file("prefix.jsonl", all[..ended].concat());
    let window = forward(&path);
    let first = of(&window, list)[0].id;
    let got = page(&path, Way::Older, list, first, 100).expect("a page");
    assert_eq!(got.entries, of(&forward(&prefix), list)[200..], "{list:?}");
    assert!(got.more, "{list:?}");
    if list == List::Activity {
        // Counted from the newest of 1,000 calls, the newest 300 are held, and
        // the page is calls 301 to 400.
        let texts: Vec<_> = got.entries.iter().map(|said| said.text.as_str()).collect();
        assert_eq!(texts.first(), Some(&"echo 600"));
        assert_eq!(texts.last(), Some(&"echo 699"));
        assert!(got.entries.iter().all(|said| said.result.is_some()));
    }
}

#[test]
fn the_first_entries_of_a_session() {
    let suite = suite!();
    let root = suite.scenario("first-entries");
    let path = root.file("transcript.jsonl", turns(3).concat());
    let all = of(&forward(&path), List::Activity);
    let got = page(&path, Way::Older, List::Activity, all[1].id, 100).expect("a page");
    assert_eq!(got.entries, all[..1]);
    assert!(!got.more);
    let got = page(&path, Way::Older, List::Activity, all[0].id, 100).expect("a page");
    assert_eq!((got.entries.len(), got.more), (0, false));
}

/// A reply with the calls `one` and `two`, then the result of `one`, that
/// is `one_out`, after `between`, then the result of `two`.
fn two_calls(between: &str, one_out: &str) -> String {
    [
        prompt("run both"),
        reply(&[
            text("both"),
            bash("one", "echo one"),
            bash("two", "echo two"),
        ]),
        between.to_owned(),
        output("one", one_out),
        output("two", "two out"),
    ]
    .concat()
}

#[test]
fn a_result_just_past_the_page() {
    let suite = suite!();
    let root = suite.scenario("past");
    let path = root.file("transcript.jsonl", two_calls("", "one out"));
    let both = of(&forward(&path), List::Activity);
    // The page ends inside the reply that makes both calls, so the result
    // of the first is on a line after the page's last.
    let got = page(&path, Way::Older, List::Activity, both[1].id, 100).expect("a page");
    assert_eq!(got.entries.len(), 1);
    assert_eq!(got.entries[0].id, both[0].id);
    assert_eq!(
        got.entries[0]
            .result
            .as_ref()
            .map(|outcome| outcome.text.as_str()),
        Some("one out")
    );
    assert!(!got.more);
}

#[test]
fn a_result_far_past_the_page_is_left_out() {
    let suite = suite!();
    let root = suite.scenario("far");
    let filler = line(&json!({
        "type": "user",
        "timestamp": "2026-01-01T00:00:01Z",
        "message": {"content": [{"type": "text", "text": "x".repeat(usize::try_from(AHEAD).expect("a size"))}]},
    }));
    let path = root.file("transcript.jsonl", two_calls(&filler, "one out"));
    let both = of(&forward(&path), List::Activity);
    let got = page(&path, Way::Older, List::Activity, both[1].id, 100).expect("a page");
    assert_eq!(got.entries.len(), 1);
    assert_eq!(got.entries[0].result, None);
}

#[test]
fn a_result_in_a_line_longer_than_the_cap_is_left_out() {
    let suite = suite!();
    let root = suite.scenario("long");
    let long = "x".repeat(usize::try_from(LINE_MOST).expect("a size") + (1 << 20));
    let path = root.file("transcript.jsonl", two_calls("", &long));
    let both = of(&forward(&path), List::Activity);
    let got = page(&path, Way::Older, List::Activity, both[1].id, 100).expect("a page");
    assert_eq!(got.entries.len(), 1);
    assert_eq!(got.entries[0].result, None);
}

#[test]
fn a_page_of_a_sparse_list_stops_at_the_cap_and_the_next_goes_on() {
    let suite = suite!();
    let root = suite.scenario("sparse");
    // Ten prompts, each followed by a call that gives no entry of the
    // conversation and a result of 1.5 MiB.
    let turns: Vec<String> = (0..10)
        .map(|turn| {
            [
                prompt(&format!("prompt {turn}")),
                reply(&[bash(&format!("c{turn}"), "echo")]),
                output(&format!("c{turn}"), &"x".repeat(3 << 19)),
            ]
            .concat()
        })
        .collect();
    let path = root.file("transcript.jsonl", turns.concat());
    let last = of(&forward(&path), List::Log)[9].id;
    let mut at = last;
    let mut found = Vec::new();
    let mut pages = 0;
    loop {
        let got = page(&path, Way::Older, List::Log, at, 100).expect("a page");
        pages += 1;
        // A page reads about 4 MiB past its first entry, and holds the
        // entries it found, so a long list takes several.
        assert!(got.entries.len() < 5, "{} entries", got.entries.len());
        found.splice(0..0, got.entries.iter().map(|said| said.text.clone()));
        let Some(first) = got.entries.first() else {
            break;
        };
        at = first.id;
        if !got.more {
            break;
        }
        assert!(pages < 20);
    }
    assert!(pages > 2);
    let expected: Vec<String> = (0..9).map(|turn| format!("prompt {turn}")).collect();
    assert_eq!(found, expected);
}

#[test]
fn pages_chain_back_to_the_first_line() {
    let suite = suite!();
    let root = suite.scenario("chain");
    let path = root.file("transcript.jsonl", turns(1000).concat());
    let window = of(&forward(&path), List::Activity);
    let mut at = window[0].id;
    let mut texts = Vec::new();
    let mut pages = 0;
    loop {
        let got = page(&path, Way::Older, List::Activity, at, 100).expect("a page");
        pages += 1;
        texts.splice(0..0, got.entries.iter().map(|said| said.text.clone()));
        let Some(first) = got.entries.first() else {
            break;
        };
        at = first.id;
        if !got.more {
            break;
        }
    }
    assert_eq!(pages, 7);
    let expected: Vec<String> = (0..700).map(|turn| format!("echo {turn}")).collect();
    assert_eq!(texts, expected);
}

#[test]
fn a_newer_page_reloads_what_follows_an_entry() {
    let suite = suite!();
    let root = suite.scenario("newer");
    let path = root.file("transcript.jsonl", turns(1000).concat());
    let window = of(&forward(&path), List::Activity);
    let got = page(&path, Way::Newer, List::Activity, window[10].id, 50).expect("a page");
    assert_eq!(got.entries, window[11..61]);
    assert!(got.more);
    let end = page(&path, Way::Newer, List::Activity, window[290].id, 50).expect("a page");
    assert_eq!(end.entries, window[291..]);
    assert!(!end.more);
    let log = of(&forward(&path), List::Log);
    let got = page(&path, Way::Newer, List::Log, log[10].id, 50).expect("a page");
    assert_eq!(got.entries, log[11..61]);
}

#[test]
fn a_page_around_the_start_or_the_end_gives_the_hundred_nearest_that_edge() {
    let suite = suite!();
    let root = suite.scenario("around-ends");
    let text = turns(250).concat();
    let path = root.file("transcript.jsonl", &text);
    let calls = of(&forward(&path), List::Activity);
    assert_eq!(calls.len(), 250);
    let start = around(&path, List::Activity, 0, 100).expect("a page");
    assert_eq!(start.entries, calls[..100]);
    assert_eq!(start.place, Some(calls[0].id));
    assert!(!start.older && start.newer);
    let last = u64::try_from(text.len()).expect("a size");
    let end = around(&path, List::Activity, last, 100).expect("a page");
    assert_eq!(end.entries, calls[150..]);
    assert_eq!(end.place, Some(calls[249].id));
    assert!(end.older && !end.newer);
    // A place past the end is the end.
    let past = around(&path, List::Activity, u64::MAX, 100).expect("a page");
    assert_eq!(past, end);
}

#[rstest]
#[case::quarter(250_000)]
#[case::half(500_000)]
#[case::three_quarters(731_000)]
fn a_page_around_the_middle_has_the_entries_either_side_of_the_place(#[case] share: usize) {
    let suite = suite!();
    let root = suite.scenario("around-middle");
    let text = turns(250).concat();
    let path = root.file("transcript.jsonl", &text);
    let calls = of(&forward(&path), List::Activity);
    let byte = text.len() * share / 1_000_000;
    let at = u64::try_from(byte).expect("a size");
    let got = around(&path, List::Activity, at, 100).expect("a page");
    assert_eq!(got.entries.len(), 100, "{share}");
    assert!(got.older && got.newer, "{share}");
    // The entries follow one another in the transcript.
    let first = calls
        .iter()
        .position(|said| said.id == got.entries[0].id)
        .expect("an entry of the transcript");
    assert_eq!(got.entries, calls[first..first + 100], "{share}");
    // The place is the first entry at or after the line the byte is
    // in, and half the page is before it.
    let line = text[..byte].rfind('\n').map_or(0, |at| at + 1);
    let place = got.place.expect("a place");
    assert!(
        place.line >= u64::try_from(line).expect("a small number"),
        "{share}"
    );
    let at = got.entries.iter().position(|said| said.id == place);
    assert_eq!(at, Some(50), "{share}");
    assert!(got.entries[49].id.line < u64::try_from(line).expect("a small number"));
}

#[test]
fn a_page_around_a_byte_in_a_line_not_yet_whole_stops_before_it() {
    let suite = suite!();
    let root = suite.scenario("around-partial");
    let mut text = turns(250).concat();
    let whole = root.file("whole.jsonl", &text);
    let calls = of(&forward(&whole), List::Activity);
    text.push_str(r#"{"type":"assistant","message":{"content":[{"type":"tool_"#);
    let path = root.file("partial.jsonl", &text);
    let got = around(&path, List::Activity, u64::MAX, 100).expect("a page");
    assert_eq!(got.entries, calls[150..]);
    // A transcript of one line with no break has nothing to give.
    let only = root.file("one.jsonl", r#"{"type":"user""#);
    let got = around(&only, List::Log, 500_000, 100).expect("a page");
    assert_eq!(got.entries, []);
    assert_eq!(got.place, None);
}

#[test]
fn a_page_around_a_place_in_a_line_longer_than_the_cap_gives_entries_not_an_error() {
    let suite = suite!();
    let root = suite.scenario("around-long");
    let before = turns(100).concat();
    // A prompt 1 MiB over the most a line is read back, then more turns.
    let long = prompt(&"x".repeat(usize::try_from(LINE_MOST).expect("a size") + (1 << 20)));
    let text = [before.as_str(), long.as_str(), turns(100).concat().as_str()].concat();
    let path = root.file("transcript.jsonl", &text);
    let calls = of(&forward(&path), List::Activity);
    assert_eq!(calls.len(), 200);
    // A byte in the line's tail, more than the cap past where it starts.
    let at = u64::try_from(before.len()).expect("a size") + LINE_MOST + (512 << 10);
    let got = around(&path, List::Activity, at, 100).expect("a page, not an error");
    // The line after the long one is the nearest to start at.
    assert_eq!(got.place, Some(calls[100].id));
    assert_eq!(got.entries, calls[50..150]);
    assert!(got.older && got.newer);
}

#[test]
fn a_page_around_a_place_in_a_last_line_longer_than_the_cap_gives_the_entries_before_it() {
    let suite = suite!();
    let root = suite.scenario("around-last-long");
    let long = prompt(&"x".repeat(usize::try_from(LINE_MOST).expect("a size") + (1 << 20)));
    let text = [turns(100).concat().as_str(), long.as_str()].concat();
    let path = root.file("transcript.jsonl", &text);
    let calls = of(&forward(&path), List::Activity);
    assert_eq!(calls.len(), 100);
    // A byte in the tail of the last line, more than the cap past its
    // start.
    let at = u64::try_from(text.len() - (512 << 10)).expect("a size");
    let got = around(&path, List::Activity, at, 100).expect("a page, not an error");
    assert_eq!(got.entries, calls);
    assert_eq!(got.place, Some(calls[99].id));
}

#[test]
fn a_page_around_a_place_in_a_last_line_over_the_cap_not_yet_whole_stops_before_it() {
    let suite = suite!();
    let root = suite.scenario("around-last-partial");
    let whole = turns(100).concat();
    let long = prompt(&"x".repeat(usize::try_from(LINE_MOST).expect("a size") + (1 << 20)));
    // The line has no line break yet.
    let text = [whole.as_str(), long.trim_end()].concat();
    let path = root.file("transcript.jsonl", &text);
    // A prompt and a reply for each turn.
    let said = of(&forward(&path), List::Log);
    assert_eq!(said.len(), 200);
    let at = u64::try_from(text.len() - (512 << 10)).expect("a size");
    let got = around(&path, List::Log, at, 100).expect("a page, not an error");
    assert_eq!(got.entries, said[100..]);
    assert_eq!(got.place, Some(said[199].id));
}

#[test]
fn a_page_around_a_transcript_that_is_gone_is_an_error() {
    let suite = suite!();
    let root = suite.scenario("around-gone");
    let path = root.join("gone.jsonl");
    let error = around(&path, List::Log, 0, 100).expect_err("no page");
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[test]
fn a_page_of_a_transcript_that_is_gone_is_an_error() {
    let suite = suite!();
    let root = suite.scenario("gone");
    let path = root.join("gone.jsonl");
    let id = EntryId { line: 0, index: 0 };
    let error = page(&path, Way::Older, List::Log, id, 100).expect_err("no page");
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

/// The size of the result of tool call `turn` of the timing transcript: a
/// few calls give long results, as a build or a file read does.
const fn result_size(turn: usize) -> usize {
    match turn % 50 {
        0 => 120_000,
        1..=5 => 12_000,
        _ => 1_500,
    }
}

/// The time at the 95th percentile of `times`.
fn p95(times: &mut [Duration]) -> Duration {
    times.sort();
    times[times.len() * 95 / 100]
}

/// Round trips of a page of 100 entries of each list, over a socket pair as
/// the daemon and a window talk, on an invented transcript of 50 MB, in a
/// release build:
/// `cargo test --release -- --ignored page_round_trip --nocapture`.
#[test]
#[ignore = "a timing run, in a release build"]
#[expect(
    clippy::too_many_lines,
    reason = "one run that writes the transcript, serves the pages and times them"
)]
fn page_round_trip_on_a_transcript_of_fifty_megabytes() {
    let suite = suite!();
    let root = suite.scenario("timing");
    // Turns of a prompt, a reply with a call, and its result, until the
    // transcript is 50 MB; the offsets of the lines the pages start at.
    let mut body = String::new();
    let mut starts = Vec::new();
    while body.len() < 50 << 20 {
        let turn = starts.len();
        let prompt_at = body.len();
        body.push_str(&prompt(&format!("prompt {turn}: change the tax code")));
        let reply_at = body.len();
        body.push_str(&reply(&[
            text(&format!("reply {turn}: reading the file first")),
            bash(&format!("c{turn}"), &format!("grep -rn tax src/part{turn}")),
        ]));
        let out = "a line of the output of the command\n".repeat(result_size(turn) / 36);
        body.push_str(&output(&format!("c{turn}"), &out));
        starts.push((prompt_at, reply_at));
    }
    let path = root.file("transcript.jsonl", &body);
    let turns = starts.len();
    drop(body);
    let (client, server) = UnixStream::pair().expect("a socket pair");
    let daemon = {
        let path = path.clone();
        thread::spawn(move || {
            let mut requests = BufReader::new(server.try_clone().expect("a clone"));
            let mut server = server;
            let mut line = String::new();
            while requests.read_line(&mut line).is_ok_and(|read| read > 0) {
                let ToDaemon::Older {
                    path: _,
                    list,
                    before,
                    count,
                } = serde_json::from_str(&line).expect("a request")
                else {
                    panic!("the request is an older");
                };
                let got = page(&path, Way::Older, list, before, count).expect("a page");
                let mut answer = serde_json::to_vec(&FromDaemon::Page {
                    path: path.clone(),
                    list,
                    way: Way::Older,
                    at: before,
                    entries: got.entries,
                    more: got.more,
                    failed: None,
                })
                .expect("an answer");
                answer.push(b'\n');
                server.write_all(&answer).expect("write the answer");
                line.clear();
            }
        })
    };
    let mut answers = BufReader::new(client.try_clone().expect("a clone"));
    let mut client = client;
    let mut times = Vec::new();
    let mut line = String::new();
    // A fixed run of pseudo-random places in the transcript, past the first
    // pages, for both lists.
    let mut seed: u64 = 7;
    for round in 0..400 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let turn = 150 + usize::try_from(seed >> 33).expect("a number") % (turns - 150);
        let (list, line_at, index) = if round % 2 == 0 {
            (List::Activity, starts[turn].1, 1)
        } else {
            (List::Log, starts[turn].0, 0)
        };
        let before = EntryId {
            line: u64::try_from(line_at).expect("an offset"),
            index,
        };
        let began = Instant::now();
        let mut request = serde_json::to_vec(&ToDaemon::Older {
            path: path.clone(),
            list,
            before,
            count: 100,
        })
        .expect("a request");
        request.push(b'\n');
        client.write_all(&request).expect("send the request");
        line.clear();
        answers.read_line(&mut line).expect("read the answer");
        let FromDaemon::Page {
            path: _,
            list: _,
            way: _,
            at: _,
            entries,
            more: _,
            failed: _,
        } = serde_json::from_str(&line).expect("an answer")
        else {
            panic!("the answer is a page");
        };
        times.push(began.elapsed());
        assert_eq!(entries.len(), 100);
    }
    drop(client);
    drop(answers);
    daemon.join().expect("the daemon thread ends");
    let size = fs::metadata(&path).expect("the file").len();
    times.sort();
    let (median, slowest) = (times[times.len() / 2], times[times.len() - 1]);
    let p95 = p95(&mut times);
    let _ = writeln!(
        io::stderr(),
        "{turns} turns, {} MiB; 400 pages of 100 entries: median {median:?}, p95 {p95:?}, max {slowest:?}",
        size >> 20,
    );
    assert!(p95 < Duration::from_millis(20), "p95 {p95:?}");
}

#[test]
fn lines_written_later_add_to_a_partial_read() {
    let suite = suite!();
    let root = suite.scenario("grow");
    let all = transcript(400);
    let cut = all.len() / 2 + 3;
    // The cut falls inside a line, which waits until it is whole.
    let path = root.file("transcript.jsonl", &all[..cut]);
    let mut reading = Reading::default();
    reading.catch_up(&path).expect("catch up");
    reading.step_back(&path).expect("step back");
    let mut more = OpenOptions::new()
        .append(true)
        .open(&path)
        .expect("open to append");
    more.write_all(&all.as_bytes()[cut..]).expect("append");
    assert_eq!(reading.catch_up(&path), Some(true));
    while !reading.whole() {
        reading.step_back(&path).expect("step back");
    }
    assert_eq!(reading.facts(), forward(&path));
    assert_eq!(reading.catch_up(&path), Some(false));
}
