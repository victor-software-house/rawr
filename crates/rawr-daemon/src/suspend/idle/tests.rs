use std::{
    io::Error,
    os::unix::process::CommandExt,
    path::Path,
    process::{self, Child, Command, Stdio},
    time::{Duration, SystemTime},
};

use ctl_fixture::{Root, fixture, fixtures, suite};
use rawr_core::session::UNTITLED;
use rawr_rex::{
    Client,
    fake::{FakeServer, HANDSHAKE},
};
use rustix::process::setsid;
use serde_json::{Value, json};

use super::{Fate, Mode, Options, Row, run, suspend_candidate};
use crate::suspend::{BusyPolicy, DraftPolicy};

const REX_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000a";
const BLOCK_1: &str = "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01";
const SESSIONS: [&str; 6] = [
    "11111111-1111-4111-8111-111111111111",
    "22222222-2222-4222-8222-222222222222",
    "33333333-3333-4333-8333-333333333333",
    "44444444-4444-4444-8444-444444444444",
    "55555555-5555-4555-8555-555555555555",
    "66666666-6666-4666-8666-666666666666",
];

fn now() -> SystemTime {
    // 2026-12-02T12:00:00Z, 26h (93_600s) after old.jsonl and 30m after
    // fresh.jsonl.
    SystemTime::UNIX_EPOCH + Duration::from_hours(498_948)
}

fn block_id(number: usize) -> String {
    format!("block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f0{number}")
}

fn write_index(root: &Root<'_>, number: usize, session_id: &str, transcript: &Path) {
    let index = json!({
        "entries": [{
            "session_id": session_id,
            "cwd": "/work/shop",
            "transcript": transcript,
        }]
    });
    root.file(
        format!("0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f0{number}.json"),
        index.to_string(),
    );
}

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn_isolated_sleep() -> ChildGuard {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg("sleep 30")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[expect(
        unsafe_code,
        reason = "isolate test child process group with async-signal-safe setsid"
    )]
    // SAFETY: `setsid` is async-signal-safe and isolates the test child in its
    // own process group so signalling it cannot touch the test runner.
    unsafe {
        cmd.pre_exec(|| {
            setsid().map_err(Error::from)?;
            Ok(())
        });
    }
    ChildGuard(cmd.spawn().expect("spawn isolated test sleep"))
}

struct Script {
    next_id: u64,
    lines: Vec<String>,
}

impl Script {
    const fn new() -> Self {
        Self {
            next_id: 2,
            lines: Vec::new(),
        }
    }

    fn push_ok(&mut self, method: &str, payload: &Value, response: &Value) {
        let id = self.next_id.to_string();
        self.next_id += 1;
        self.lines.push(
            json!({
                "expect": {
                    "type": "request",
                    "id": id,
                    "method": method,
                    "payload": payload,
                }
            })
            .to_string(),
        );
        self.lines.push(
            json!({
                "send": {
                    "type": "response",
                    "id": id,
                    "seq": 0,
                    "payload": response,
                }
            })
            .to_string(),
        );
    }

    fn push_err(&mut self, method: &str, payload: &Value, code: &str, message: &str) {
        let id = self.next_id.to_string();
        self.next_id += 1;
        self.lines.push(
            json!({
                "expect": {
                    "type": "request",
                    "id": id,
                    "method": method,
                    "payload": payload,
                }
            })
            .to_string(),
        );
        self.lines.push(
            json!({
                "send": {
                    "type": "response",
                    "id": id,
                    "seq": 0,
                    "error": {
                        "code": code,
                        "message": message,
                        "status": 500,
                    }
                }
            })
            .to_string(),
        );
    }

    fn finish(&self) -> String {
        self.lines.join("\n")
    }
}

fn process_args(block: &str) -> Value {
    json!({
        "session_id": REX_SESSION,
        "block_id": block,
        "args": {},
    })
}

fn shell_processes(shell_pid: u32) -> Value {
    json!({
        "foreground": { "pid": shell_pid, "name": "zsh", "path": "/bin/zsh" },
        "child": { "pid": shell_pid, "name": "zsh", "path": "/bin/zsh" },
        "ancestors": null,
    })
}

fn push_key_event(script: &mut Script, block: &str, key: &str, mods: &str, codepoint: u32) {
    script.push_ok(
        "block.event",
        &json!({
            "session_id": REX_SESSION,
            "block_id": block,
            "event": {
                "type": "key",
                "payload": {
                    "key": key,
                    "mods": mods,
                    "consumed_mods": "",
                    "text": "",
                    "unshifted_codepoint": codepoint,
                    "composing": false,
                    "action": "press",
                }
            }
        }),
        &json!({}),
    );
}

#[test]
fn idle_run_evaluates_dry_run_skips_and_filters_ineligible_panes() {
    let suite = suite!();
    let state = suite.scenario("state");
    let suspend_fixtures = fixtures!("suspend");
    let old_titled = suspend_fixtures.file("old-titled.jsonl");
    let old = suspend_fixtures.file("old.jsonl");
    let fresh = suspend_fixtures.file("fresh.jsonl");

    write_index(&state, 1, SESSIONS[0], old_titled.path());
    write_index(&state, 2, SESSIONS[1], old.path());
    write_index(&state, 3, SESSIONS[2], old.path());
    write_index(&state, 4, SESSIONS[3], old.path());
    write_index(&state, 5, SESSIONS[4], old.path());
    write_index(&state, 6, SESSIONS[5], fresh.path());

    let script = fixture!("rex/suspend-idle-dry-run.jsonl").text();
    let server = FakeServer::start("suspend-idle-dry-run", &[HANDSHAKE, &script]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let options = Options {
        busy: BusyPolicy::Refuse,
        draft: DraftPolicy::Skip,
        mode: Mode::DryRun,
        grace: Duration::from_secs(2),
    };
    let rows = run(
        &mut client,
        state.path(),
        Duration::from_hours(12),
        options,
        Path::new("/opt/rawr/bin/rawr"),
        now(),
    )
    .unwrap();
    drop(client);
    server.finish();

    assert_eq!(
        rows,
        [
            Row {
                block: block_id(1),
                session: SESSIONS[0].to_owned(),
                title: "Fix checkout".to_owned(),
                idle_secs: Some(93_600),
                outcome: Fate::WouldSuspend,
                reason: None,
            },
            Row {
                block: block_id(2),
                session: SESSIONS[1].to_owned(),
                title: UNTITLED.to_owned(),
                idle_secs: Some(93_600),
                outcome: Fate::Skipped,
                reason: Some("foreground process is not Claude Code".to_owned()),
            },
            Row {
                block: block_id(3),
                session: SESSIONS[2].to_owned(),
                title: UNTITLED.to_owned(),
                idle_secs: Some(93_600),
                outcome: Fate::Skipped,
                reason: Some("no underlying pane shell".to_owned()),
            },
            Row {
                block: block_id(4),
                session: SESSIONS[3].to_owned(),
                title: UNTITLED.to_owned(),
                idle_secs: Some(93_600),
                outcome: Fate::Skipped,
                reason: Some(format!(
                    "pane {} has an unsent prompt draft; pass --force to suspend anyway",
                    block_id(4)
                )),
            },
        ]
    );
}

#[test]
fn suspend_candidate_apply_stops_process_group_and_launches_stand_in() {
    let leader = spawn_isolated_sleep();
    let leader_pid = leader.0.id();
    let shell_pid = process::id();

    let mut script = Script::new();
    // Initial process snapshot showing Claude running under zsh.
    let proc_args = process_args(BLOCK_1);
    let shell_proc = shell_processes(shell_pid);
    script.push_ok(
        "com.superlogical.terminal.process",
        &proc_args,
        &json!({
            "foreground": { "pid": leader_pid, "name": "claude", "path": "/usr/local/bin/claude" },
            "child": { "pid": shell_pid, "name": "zsh", "path": "/bin/zsh" },
            "ancestors": [{ "pid": shell_pid, "name": "zsh", "path": "/bin/zsh" }],
        }),
    );
    // Poll inside stop_process_group reports zsh back at its prompt.
    script.push_ok("com.superlogical.terminal.process", &proc_args, &shell_proc);
    // launch_stand_in -> type_into: initial shell check, then check + event for
    // each of 4 inputs.
    script.push_ok("com.superlogical.terminal.process", &proc_args, &shell_proc);
    script.push_ok("com.superlogical.terminal.process", &proc_args, &shell_proc);
    push_key_event(&mut script, BLOCK_1, "key_e", "ctrl", 101);
    script.push_ok("com.superlogical.terminal.process", &proc_args, &shell_proc);
    push_key_event(&mut script, BLOCK_1, "key_u", "ctrl", 117);
    script.push_ok("com.superlogical.terminal.process", &proc_args, &shell_proc);
    script.push_ok(
        "block.event",
        &json!({
            "session_id": REX_SESSION,
            "block_id": BLOCK_1,
            "event": {
                "type": "paste",
                "payload": { "text": "/opt/rawr/bin/rawr --startup" }
            }
        }),
        &json!({}),
    );
    script.push_ok("com.superlogical.terminal.process", &proc_args, &shell_proc);
    push_key_event(&mut script, BLOCK_1, "enter", "", 13);

    let body = script.finish();
    let server = FakeServer::start("suspend-idle-apply", &[HANDSHAKE, &body]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let options = Options {
        busy: BusyPolicy::Refuse,
        draft: DraftPolicy::Force,
        mode: Mode::Apply,
        grace: Duration::from_secs(2),
    };
    let fate = suspend_candidate(
        &mut client,
        REX_SESSION,
        BLOCK_1,
        options,
        Path::new("/opt/rawr/bin/rawr"),
    )
    .unwrap();
    drop(client);
    server.finish();
    drop(leader);

    assert_eq!(fate, Fate::Suspended);
}

#[test]
fn suspend_candidate_propagates_processes_error() {
    let mut script = Script::new();
    script.push_err(
        "com.superlogical.terminal.process",
        &process_args(BLOCK_1),
        "internal",
        "process lookup failed",
    );
    let body = script.finish();
    let server = FakeServer::start("suspend-idle-proc-err", &[HANDSHAKE, &body]);
    let mut client = Client::connect(&server.endpoint).unwrap();
    let options = Options {
        busy: BusyPolicy::Refuse,
        draft: DraftPolicy::Force,
        mode: Mode::DryRun,
        grace: Duration::from_secs(1),
    };
    let error = suspend_candidate(
        &mut client,
        REX_SESSION,
        BLOCK_1,
        options,
        Path::new("/opt/rawr/bin/rawr"),
    )
    .unwrap_err();
    drop(client);
    server.finish();

    assert!(
        error.to_string().contains("process lookup failed"),
        "{error:#}"
    );
}
