use std::os::unix::net::UnixListener;
use std::path::PathBuf;
use std::process;

use super::*;
use crate::daemon::Reach;

const SESSION: &str = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
const PANE: &str = "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e";

fn agent() -> Agent {
    Agent {
        session_id: SESSION.to_owned(),
        cwd: "/work/shop".to_owned(),
        title: "Fix the cart".to_owned(),
        idle: None,
        transcript: PathBuf::from("/work/t.jsonl"),
    }
}

fn marker() -> PathBuf {
    PathBuf::from("/state/resume/marker.pid")
}

/// A daemon on a socket in a folder of its own that answers each request
/// it reads with the next group of `replies`, and returns the requests,
/// among them those the client sends before it closes the connection.
fn fake_daemon(
    name: &str,
    replies: Vec<Vec<FromDaemon>>,
) -> (PathBuf, thread::JoinHandle<Vec<ToDaemon>>) {
    let dir = env::temp_dir().join(format!("rawr-link-{name}-{}", process::id()));
    fs::create_dir_all(&dir).expect("a folder for the socket");
    let path = dir.join("d.sock");
    let listener = UnixListener::bind(&path).expect("a socket");
    let handle = thread::spawn(move || {
        let (stream, _) = listener.accept().expect("a client");
        let mut writer = stream.try_clone().expect("a second handle");
        let mut lines = BufReader::new(stream);
        let mut seen = Vec::new();
        for group in replies {
            let mut line = String::new();
            lines.read_line(&mut line).expect("a request");
            seen.push(serde_json::from_str(&line).expect("a request in JSON"));
            for reply in group {
                write_line(&mut writer, &reply);
            }
        }
        lines
            .get_ref()
            .set_read_timeout(Some(READY))
            .expect("a read timeout");
        let mut line = String::new();
        while lines.read_line(&mut line).is_ok_and(|read| read > 0) {
            seen.push(serde_json::from_str(&line).expect("a request in JSON"));
            line.clear();
        }
        seen
    });
    (path, handle)
}

fn write_line(stream: &mut UnixStream, message: &FromDaemon) {
    let mut line = serde_json::to_vec(message).expect("a message in JSON");
    line.push(b'\n');
    stream
        .write_all(&line)
        .expect("the client takes the message");
}

fn welcome() -> FromDaemon {
    FromDaemon::Welcome {
        view: 1,
        carry: None,
        focused: None,
    }
}

/// A build of another release: its own path, size and time.
fn other_build() -> Build {
    Build {
        path: PathBuf::from("/opt/other/bin/rawr"),
        size: 1,
        modified: None,
    }
}

#[test]
fn the_asker_names_no_pane_and_waits_past_the_panes_for_the_answer() {
    let (path, daemon) = fake_daemon(
        "answer",
        vec![
            vec![welcome()],
            vec![
                FromDaemon::Panes { panes: Vec::new() },
                FromDaemon::Link {
                    state: Reach::Live,
                    reason: None,
                },
                FromDaemon::Execed { sent: true },
            ],
        ],
    );
    let build = Build::current().expect("the test binary has a build");
    let sent = exec_in_at(&path, &build, PANE, &agent(), &marker()).expect("an answer");
    let seen = daemon.join().expect("the fake daemon ends");
    fs::remove_dir_all(path.parent().expect("a folder")).expect("remove the folder");
    assert!(sent);
    let [
        ToDaemon::Hello {
            build: _,
            protocol: _,
            view: _,
            here: None,
            role: _,
        },
        ToDaemon::ExecIn {
            block,
            agent: asked,
            marker: left,
        },
    ] = &seen[..]
    else {
        panic!("the daemon read a hello with no pane, then the request: {seen:?}");
    };
    assert_eq!((block.as_str(), asked, left), (PANE, &agent(), &marker()));
}

#[test]
fn a_daemon_that_says_no_window_runs_there_answers_false() {
    let (path, daemon) = fake_daemon(
        "none",
        vec![vec![welcome()], vec![FromDaemon::Execed { sent: false }]],
    );
    let build = Build::current().expect("the test binary has a build");
    let sent = exec_in_at(&path, &build, PANE, &agent(), &marker()).expect("an answer");
    daemon.join().expect("the fake daemon ends");
    fs::remove_dir_all(path.parent().expect("a folder")).expect("remove the folder");
    assert!(!sent);
}

#[test]
fn no_daemon_means_no_window_and_none_is_started() {
    let path = env::temp_dir().join(format!("rawr-link-gone-{}.sock", process::id()));
    let build = Build::current().expect("the test binary has a build");
    let sent = exec_in_at(&path, &build, PANE, &agent(), &marker()).expect("an answer");
    assert!(!sent);
    assert!(!path.exists(), "nothing started a daemon");
}

#[test]
fn a_daemon_of_a_newer_protocol_has_no_window_of_this_one() {
    let (path, daemon) = fake_daemon(
        "newer-exec",
        vec![vec![FromDaemon::Refused {
            build: other_build(),
            protocol: PROTOCOL + 1,
        }]],
    );
    let build = Build::current().expect("the test binary has a build");
    let sent = exec_in_at(&path, &build, PANE, &agent(), &marker()).expect("an answer");
    let seen = daemon.join().expect("the fake daemon ends");
    fs::remove_dir_all(path.parent().expect("a folder")).expect("remove the folder");
    assert!(!sent);
    assert!(
        matches!(
            &seen[..],
            [ToDaemon::Hello {
                build: _,
                protocol: _,
                view: _,
                here: _,
                role: _,
            }]
        ),
        "the asker only said hello: {seen:?}"
    );
}

#[test]
fn a_client_of_a_newer_protocol_asks_an_older_daemon_to_stop() {
    let (path, daemon) = fake_daemon(
        "older",
        vec![vec![FromDaemon::Refused {
            build: other_build(),
            protocol: PROTOCOL - 1,
        }]],
    );
    let build = Build::current().expect("the test binary has a build");
    let stream = UnixStream::connect(&path).expect("the daemon listens");
    let Hello::Refused(stream, theirs) =
        hello(stream, &build, None, None, &Role::Full).expect("an answer")
    else {
        panic!("the daemon refuses a client of another protocol");
    };
    let refusal = answer_refusal(stream, &path, theirs).expect("the daemon stops");
    let seen = daemon.join().expect("the fake daemon ends");
    fs::remove_dir_all(path.parent().expect("a folder")).expect("remove the folder");
    assert_eq!(refusal, Refusal::Stopped);
    assert!(
        matches!(
            &seen[..],
            [
                ToDaemon::Hello {
                    build: _,
                    protocol: PROTOCOL,
                    view: _,
                    here: _,
                    role: _,
                },
                ToDaemon::Shutdown
            ]
        ),
        "{seen:?}"
    );
}

/// Both attempts of `connect`, the one before `start.lock` and the one a
/// window makes after it waited, are this function.
#[test]
fn a_window_that_finds_a_newer_daemon_there_is_outdated_and_starts_none() {
    let (path, daemon) = fake_daemon(
        "race",
        vec![vec![FromDaemon::Refused {
            build: other_build(),
            protocol: PROTOCOL + 1,
        }]],
    );
    let build = Build::current().expect("the test binary has a build");
    let joined = join(&path, &build, None, None, &Role::Full).expect("an answer");
    let seen = daemon.join().expect("the fake daemon ends");
    fs::remove_dir_all(path.parent().expect("a folder")).expect("remove the folder");
    assert!(matches!(joined, Some(Connection::Outdated)));
    assert!(
        matches!(
            &seen[..],
            [ToDaemon::Hello {
                build: _,
                protocol: _,
                view: _,
                here: _,
                role: _,
            }]
        ),
        "the window never asked the newer daemon to stop: {seen:?}"
    );
}

#[test]
fn a_client_of_an_older_protocol_leaves_a_newer_daemon_running_and_its_window_gets_a_notice() {
    let (path, daemon) = fake_daemon(
        "newer",
        vec![vec![FromDaemon::Refused {
            build: other_build(),
            protocol: PROTOCOL + 1,
        }]],
    );
    let build = Build::current().expect("the test binary has a build");
    let (requests, outbox) = mpsc::channel::<Outbound>();
    let delivered = Mutex::new(Vec::new());
    // The first loss ends the link, so the test reads one round of it.
    keep(
        &path,
        &build,
        None,
        &Role::Full,
        &requests,
        &Mutex::new(outbox),
        &|incoming| {
            let more = !matches!(incoming, Incoming::Lost(_));
            delivered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(incoming);
            more
        },
    );
    let seen = daemon.join().expect("the fake daemon ends");
    fs::remove_dir_all(path.parent().expect("a folder")).expect("remove the folder");
    let delivered = delivered
        .into_inner()
        .unwrap_or_else(PoisonError::into_inner);
    assert!(
        matches!(
            &delivered[..],
            [Incoming::Notice(text), Incoming::Lost(_)] if text == OUTDATED
        ),
        "{delivered:?}"
    );
    assert!(
        matches!(
            &seen[..],
            [ToDaemon::Hello {
                build: _,
                protocol: _,
                view: _,
                here: _,
                role: _,
            }]
        ),
        "the window never asked the newer daemon to stop: {seen:?}"
    );
}

#[test]
fn pump_exits_promptly_when_the_peer_closes_without_polling() {
    let (client, peer) = UnixStream::pair().expect("a connected socket pair");
    let (sender, outbox) = mpsc::channel::<Outbound>();
    drop(peer);
    let started = Instant::now();
    let why = pump(client, &sender, &Mutex::new(outbox), &|_| true);
    assert!(why.is_some());
    assert!(
        started.elapsed() < Duration::from_millis(100),
        "pump waited {:?} instead of waking the writer immediately",
        started.elapsed()
    );
}
