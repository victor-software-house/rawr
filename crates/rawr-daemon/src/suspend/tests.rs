use std::collections::HashSet;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant, SystemTime};
use std::{env, fs, io, process, thread};

use rawr_core::protocol::Pane;
use rawr_core::session::Agent;
use rawr_core::status::Status;
use rawr_rex::{Process, Processes};
use rustix::process::{Pid, setsid, test_kill_process};

use super::Target;
use super::teardown::{
    is_claude_foreground, startup_command_line, stop_process_group, underlying_shell,
};
use crate::server::suspend::eligible_panes;

fn process_entry(pid: u32, name: &str) -> Process {
    Process {
        pid,
        name: name.to_owned(),
        script: None,
        path: Some(format!("/usr/bin/{name}")),
    }
}

#[test]
fn target_parses_session_uuid_and_block_id() {
    assert!(matches!(
        "11111111-2222-4333-8444-555555555555"
            .parse::<Target>()
            .unwrap(),
        Target::Session(_)
    ));
    assert!(matches!(
        "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08"
            .parse::<Target>()
            .unwrap(),
        Target::Block(_)
    ));
    assert!("not-a-target".parse::<Target>().is_err());
}

#[test]
fn underlying_shell_detects_parent_shell_and_rejects_shell_less_panes() {
    // Claude running under zsh: shell is detected.
    let under_shell = Processes {
        foreground: Some(process_entry(200, "claude")),
        child: Some(process_entry(100, "zsh")),
        ancestors: Some(vec![process_entry(100, "zsh")]),
    };
    assert_eq!(underlying_shell(&under_shell), Some(100));

    // Claude running under login -> zsh -> fnox -> claude: shell is detected.
    let via_wrapper = Processes {
        foreground: Some(process_entry(400, "claude")),
        child: Some(process_entry(100, "login")),
        ancestors: Some(vec![
            process_entry(300, "fnox"),
            process_entry(200, "zsh"),
            process_entry(100, "login"),
        ]),
    };
    assert_eq!(underlying_shell(&via_wrapper), Some(200));

    // Pane launched directly as claude with no shell: refused (None).
    let no_shell = Processes {
        foreground: Some(process_entry(200, "claude")),
        child: Some(process_entry(200, "claude")),
        ancestors: None,
    };
    assert_eq!(underlying_shell(&no_shell), None);

    // Nested shell (`zsh -> bash -> claude`) is refused so stopping Claude
    // does not leave the pane inside `bash` where `own_shell` would wait
    // forever.
    let nested_shell = Processes {
        foreground: Some(process_entry(300, "claude")),
        child: Some(process_entry(100, "zsh")),
        ancestors: Some(vec![process_entry(200, "bash"), process_entry(100, "zsh")]),
    };
    assert_eq!(underlying_shell(&nested_shell), None);

    // Login-shell child prefixed with `-` (`-zsh -> claude`) is detected.
    let login_shell = Processes {
        foreground: Some(process_entry(200, "claude")),
        child: Some(process_entry(100, "-zsh")),
        ancestors: Some(vec![process_entry(100, "-zsh")]),
    };
    assert_eq!(underlying_shell(&login_shell), Some(100));

    // Pane already at its own shell prompt: nothing to suspend (None).
    let at_shell = Processes {
        foreground: Some(process_entry(100, "zsh")),
        child: Some(process_entry(100, "zsh")),
        ancestors: None,
    };
    assert_eq!(underlying_shell(&at_shell), None);
}

#[test]
fn is_claude_foreground_recognizes_binary_and_node_script_only() {
    let native = Processes {
        foreground: Some(process_entry(200, "claude")),
        child: Some(process_entry(100, "zsh")),
        ancestors: Some(vec![process_entry(100, "zsh")]),
    };
    assert!(is_claude_foreground(&native));

    let node_cli = Processes {
        foreground: Some(Process {
            pid: 201,
            name: "node".to_owned(),
            script: Some("/opt/claude/cli.js".to_owned()),
            path: Some("/opt/node/bin/node".to_owned()),
        }),
        child: Some(process_entry(100, "zsh")),
        ancestors: Some(vec![process_entry(100, "zsh")]),
    };
    assert!(is_claude_foreground(&node_cli));

    let editor = Processes {
        foreground: Some(process_entry(202, "vim")),
        child: Some(process_entry(100, "zsh")),
        ancestors: Some(vec![process_entry(100, "zsh")]),
    };
    assert!(!is_claude_foreground(&editor));

    let unrelated_node = Processes {
        foreground: Some(Process {
            pid: 203,
            name: "node".to_owned(),
            script: Some("/work/claude-notes/server.js".to_owned()),
            path: Some("/opt/node/bin/node".to_owned()),
        }),
        child: Some(process_entry(100, "zsh")),
        ancestors: Some(vec![process_entry(100, "zsh")]),
    };
    assert!(!is_claude_foreground(&unrelated_node));

    let unrelated_python = Processes {
        foreground: Some(Process {
            pid: 204,
            name: "python".to_owned(),
            script: Some("/work/claude/tool.py".to_owned()),
            path: Some("/usr/bin/python".to_owned()),
        }),
        child: Some(process_entry(100, "zsh")),
        ancestors: Some(vec![process_entry(100, "zsh")]),
    };
    assert!(!is_claude_foreground(&unrelated_python));
}

#[test]
fn startup_command_line_rejects_shell_metacharacters() {
    assert_eq!(
        startup_command_line(Path::new("/opt/homebrew/bin/rawr")).as_deref(),
        Some("/opt/homebrew/bin/rawr --startup")
    );
    assert_eq!(startup_command_line(Path::new("/tmp/my rawr/rawr")), None);
}

fn spawn_isolated_group(script: &str) -> Child {
    let mut cmd = Command::new("/bin/sh");
    cmd.arg("-c")
        .arg(script)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    // SAFETY: `setsid` is async-signal-safe and puts the test child into its
    // own process group so signalling it never touches the test runner.
    #[expect(
        unsafe_code,
        reason = "isolate child process group in test with async-signal-safe setsid"
    )]
    unsafe {
        cmd.pre_exec(|| {
            setsid().map_err(io::Error::from)?;
            Ok(())
        });
    }
    cmd.spawn().expect("spawn test child in its own pgid")
}

#[test]
fn stop_process_group_terminates_children_and_escalates_on_ignored_sigterm() {
    let dir = env::temp_dir().join(format!("rawr-suspend-pg-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();
    let child_pid_file = dir.join("helper.pid");

    // 1. Clean SIGTERM kills both the leader and its background child helper.
    let script = format!("sleep 30 & echo $! > {}; wait", child_pid_file.display());
    let mut leader = spawn_isolated_group(&script);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !child_pid_file.exists() && Instant::now() < deadline {
        thread::sleep(Duration::from_millis(20));
    }
    let helper_pid: i32 = fs::read_to_string(&child_pid_file)
        .unwrap()
        .trim()
        .parse()
        .unwrap();
    let leader_pid = leader.id();
    let parent_pid = process::id();

    stop_process_group(leader_pid, parent_pid, Duration::from_secs(2), || {
        Ok(leader.try_wait()?.is_some())
    })
    .unwrap();
    let _ = leader.wait();
    // Give the kernel a brief moment to reap the sibling child process.
    thread::sleep(Duration::from_millis(50));
    assert!(
        test_kill_process(Pid::from_raw(helper_pid).unwrap()).is_err(),
        "background helper pid {helper_pid} should have exited with its process group"
    );

    // 2. Process ignoring SIGTERM is killed by SIGKILL after grace.
    let mut stubborn = spawn_isolated_group("trap '' TERM; sleep 30");
    thread::sleep(Duration::from_millis(80));
    let stubborn_pid = stubborn.id();
    stop_process_group(stubborn_pid, parent_pid, Duration::from_millis(150), || {
        Ok(stubborn.try_wait()?.is_some())
    })
    .unwrap();
    let _ = stubborn.wait();

    // 3. Refuses when foreground shares PGID with parent shell.
    let error = stop_process_group(parent_pid, parent_pid, Duration::from_millis(50), || {
        Ok(true)
    })
    .unwrap_err();
    assert!(
        error.to_string().contains("shares process group"),
        "{error}"
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn daemon_eligible_panes_skips_focused_busy_and_recent_panes() {
    let dir = env::temp_dir().join(format!("rawr-autosuspend-{}", process::id()));
    fs::create_dir_all(&dir).unwrap();

    let old_path = dir.join("old.jsonl");
    fs::write(
        &old_path,
        format!(
            "{}\n",
            [
                r#"{"type":"assistant","timestamp":"2026-12-01T10:00:00Z","message":{"content":"done"}}"#,
                r#"{"type":"system","timestamp":"2026-12-02T11:55:00Z"}"#,
            ]
            .join("\n")
        ),
    )
    .unwrap();

    let fresh_path = dir.join("fresh.jsonl");
    fs::write(
        &fresh_path,
        r#"{"type":"user","timestamp":"2026-12-02T11:30:00Z","message":{"content":"hi"}}"#,
    )
    .unwrap();

    let make_pane = |block: &str, status: Status, path: &Path| Pane {
        session_id: "session:0190a000-0000-7000-8000-00000000000a".to_owned(),
        block_id: block.to_owned(),
        name: "work".to_owned(),
        status,
        tab: "tab 1".to_owned(),
        progress: None,
        msg: None,
        sessions: vec![(
            Agent {
                session_id: "11111111-2222-4333-8444-555555555555".to_owned(),
                cwd: "/work/shop".to_owned(),
                title: "Task".to_owned(),
                idle: None,
                transcript: path.to_path_buf(),
            },
            true,
        )],
        closed: false,
        opened: false,
    };

    let open = vec![
        make_pane("block-eligible", Status::Idle, &old_path),
        make_pane("block-focused", Status::Idle, &old_path),
        make_pane("block-working", Status::Working, &old_path),
        make_pane("block-blocked", Status::NeedsPermission, &old_path),
        make_pane("block-fresh", Status::Done, &fresh_path),
    ];
    let focused = HashSet::from(["block-focused".to_owned()]);
    let now = SystemTime::UNIX_EPOCH + Duration::from_secs(1_796_212_800); // 2026-12-02T12:00:00Z
    let eligible = eligible_panes(&open, &focused, Duration::from_secs(12 * 3600), now);
    assert_eq!(eligible.len(), 1);
    assert_eq!(eligible[0].0.block_id, "block-eligible");

    let _ = fs::remove_dir_all(&dir);
}
