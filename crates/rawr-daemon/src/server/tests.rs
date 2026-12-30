use std::{
    env,
    io::{BufRead, BufReader},
    os::unix::net::UnixStream,
    path::PathBuf,
    process,
    sync::mpsc::Sender,
    time::{Instant, UNIX_EPOCH},
};

use ctl_fixture::suite;
use rawr_core::{
    facts::{EntryId, Facts, List, Reading, Way},
    protocol::{
        Arrangement, Carry, Focus as AppFocus, Here, PROTOCOL, Pane, Role, Tab, ToDaemon,
        Visibility,
    },
    session::Agent,
    status::Status,
};
use rstest::rstest;

use super::*;
use crate::resume::{Asked, Focus, Place, Resumed};

fn pane(block_id: &str, name: &str, status: Status, titles: &[&str]) -> Pane {
    Pane {
        session_id: REX_SESSION.to_owned(),
        block_id: block_id.to_owned(),
        name: name.to_owned(),
        status,
        tab: "tab 1".to_owned(),
        progress: None,
        msg: None,
        sessions: titles
            .iter()
            .enumerate()
            .map(|(i, title)| {
                (
                    Agent {
                        session_id: format!("session-{i}"),
                        cwd: "/work/shop".to_owned(),
                        title: (*title).to_owned(),
                        idle: None,
                        transcript: PathBuf::from("/work/shop/session.jsonl"),
                    },
                    false,
                )
            })
            .collect(),
        closed: false,
        opened: false,
    }
}

fn empty_carry() -> Carry {
    Carry {
        select: None,
        focus: AppFocus::Panes,
        arrangement: Arrangement::Rails,
        tab: Tab::Overview,
        session: 0,
        query: String::new(),
        filters: [String::new(), String::new(), String::new()],
        show_scratch: false,
        panes_top: 0,
        wants: [28, 28, 60],
        drawn_out: None,
    }
}

const SESSION: &str = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
const REX_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000a";
const NEAR_SESSION: &str = "session:0190a000-0000-7000-8000-00000000000b";
const PANE: &str = "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e";
const OTHER_PANE: &str = "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f08";

struct Harness {
    hub: Arc<Hub>,
    admit: Sender<UnixStream>,
}

impl Harness {
    fn new() -> Self {
        let (hub, wake_rx) = start_hub().expect("start test hub");
        let (admit, admit_rx) = mpsc::channel();
        let socket = env::temp_dir().join(format!("rawr-serve-{}.sock", process::id()));
        let mux_hub = Arc::clone(&hub);
        thread::spawn(move || {
            let mut mux = Mux::new(mux_hub, socket, None, wake_rx, admit_rx);
            mux.run();
        });
        Self { hub, admit }
    }

    fn open(&self, hello: &ToDaemon) -> (UnixStream, BufReader<UnixStream>) {
        let (ours, theirs) = UnixStream::pair().expect("a socket pair");
        self.admit.send(theirs).expect("mux accepts test stream");
        self.hub.wake();
        ours.set_read_timeout(Some(Duration::from_secs(5)))
            .expect("a read timeout");
        let lines = BufReader::new(ours.try_clone().expect("a second handle"));
        let mut writer = ours.try_clone().expect("a third handle");
        send_request(&mut writer, hello);
        (writer, lines)
    }

    fn connect(&self, here: Option<&str>, role: Role) -> (UnixStream, BufReader<UnixStream>) {
        let (writer, mut lines) = self.open(&hello(PROTOCOL, here, role));
        next_message(&mut lines, |message| {
            matches!(
                message,
                FromDaemon::Welcome {
                    view: _,
                    carry: _,
                    focused: _,
                }
            )
        });
        (writer, lines)
    }
}

fn agent() -> Agent {
    Agent {
        session_id: SESSION.to_owned(),
        cwd: "/work/shop".to_owned(),
        title: "Fix the cart".to_owned(),
        idle: None,
        transcript: PathBuf::from("/work/t.jsonl"),
    }
}

fn hello(protocol: u32, here: Option<&str>, role: Role) -> ToDaemon {
    ToDaemon::Hello {
        protocol,
        view: None,
        here: here.map(|block| Here {
            session: REX_SESSION.to_owned(),
            block: block.to_owned(),
        }),
        role,
    }
}

#[test]
fn multiple_clients_of_the_daemons_protocol_are_admitted() {
    let harness = Harness::new();
    let mut windows = Vec::new();
    for _ in 0..2 {
        let (client, mut lines) = harness.open(&hello(PROTOCOL, None, Role::Full));
        let first = next_message(&mut lines, |_| true);
        assert!(
            matches!(
                first,
                FromDaemon::Welcome {
                    view: _,
                    carry: _,
                    focused: _,
                }
            ),
            "{first:?}"
        );
        windows.push(client);
    }
    assert_eq!(
        harness.hub.state.lock().expect("the state").clients.len(),
        windows.len()
    );
}

#[test]
fn a_resume_reaches_the_window_in_a_pane() {
    let harness = Harness::new();
    let (_window, mut window_lines) = harness.connect(
        Some(PANE),
        Role::StandIn {
            block: PANE.to_owned(),
        },
    );
    let (mut asker, mut answers) = harness.connect(None, Role::Full);

    send_request(&mut asker, &exec_in(PANE));
    let answer = next_message(&mut answers, |message| {
        matches!(message, FromDaemon::Execed { sent: _ })
    });
    assert!(
        matches!(answer, FromDaemon::Execed { sent: true }),
        "{answer:?}"
    );
    let told = next_message(&mut window_lines, |message| {
        matches!(
            message,
            FromDaemon::Exec {
                agent: _,
                marker: _,
            }
        )
    });
    assert!(
        matches!(
            &told,
            FromDaemon::Exec {
                agent: said,
                marker: _,
            } if *said == agent()
        ),
        "{told:?}"
    );
}

#[rstest]
#[case::newer(PROTOCOL + 1)]
#[case::older(0)]
fn a_client_of_another_protocol_is_refused_with_the_daemons(#[case] protocol: u32) {
    let harness = Harness::new();
    let (_client, mut lines) = harness.open(&hello(protocol, None, Role::Full));
    let first = next_message(&mut lines, |_| true);
    assert!(
        matches!(first, FromDaemon::Refused { protocol: PROTOCOL }),
        "{first:?}"
    );
    assert!(
        harness
            .hub
            .state
            .lock()
            .expect("the state")
            .clients
            .is_empty()
    );
}

#[test]
fn idle_stand_in_receives_no_pane_broadcasts_until_active() {
    let harness = Harness::new();
    let (mut stand_in, mut lines) = harness.connect(
        Some(PANE),
        Role::StandIn {
            block: PANE.to_owned(),
        },
    );
    // Drain the initial Link message.
    let _ = next_message(&mut lines, |message| {
        matches!(
            message,
            FromDaemon::Link {
                state: _,
                reason: _,
            }
        )
    });

    send_request(
        &mut stand_in,
        &ToDaemon::Visibility {
            visibility: Visibility::Idle,
        },
    );
    // Wait briefly for the mux to apply Visibility::Idle, then push updates
    // for both an unrelated pane and the stand-in's own pane.
    thread::sleep(Duration::from_millis(50));
    {
        let mut state = hold(&harness.hub.state);
        state.link = (Reach::Live, None);
        state.panes = vec![
            pane(OTHER_PANE, "other/one", Status::Working, &["Other task"]),
            pane(PANE, "alpha/one", Status::Stopped, &["Fix checkout"]),
        ];
        state.broadcast_panes();
    }
    harness.hub.wake();

    lines
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(120)))
        .expect("set short read timeout");
    let mut buf = String::new();
    assert!(
        lines.read_line(&mut buf).is_err(),
        "idle stand-in should receive no broadcasts, got {buf:?}"
    );

    // Waking the stand-in delivers only its own single pane.
    lines
        .get_ref()
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("restore read timeout");
    send_request(
        &mut stand_in,
        &ToDaemon::Visibility {
            visibility: Visibility::Active,
        },
    );
    let FromDaemon::Panes { panes } = next_message(&mut lines, |message| {
        matches!(message, FromDaemon::Panes { panes: _ })
    }) else {
        panic!("expected panes on wake");
    };
    assert_eq!(panes.len(), 1);
    assert_eq!(panes[0].block_id, PANE);
}

#[test]
fn offer_facts_coalesces_in_progress_updates_without_overflowing_client() {
    let mut state = State::new();
    let (id, _) = state.admit(None);
    state.clients.insert(id, Client::new(Role::Full, None));
    let path = PathBuf::from("/work/large.jsonl");
    for prompts in 1..=(QUEUE * 2) {
        let facts = Facts {
            prompts,
            ..Facts::default()
        };
        let (alive, _) = state.offer_facts(
            id,
            &path,
            FromDaemon::Facts {
                path: path.clone(),
                facts,
            },
        );
        assert!(alive);
    }
    let client = state.clients.get(&id).expect("client still admitted");
    assert!(!client.overflowed);
    assert_eq!(client.outbound.len(), 1);
    let Some(FromDaemon::Facts { path: _, facts }) = client.outbound.front() else {
        panic!("expected coalesced Facts");
    };
    assert_eq!(facts.prompts, QUEUE * 2);
}

#[test]
fn transitioning_all_clients_idle_evicts_facts_and_catalog() {
    let harness = Harness::new();
    let (mut client, _lines) = harness.connect(
        Some(PANE),
        Role::StandIn {
            block: PANE.to_owned(),
        },
    );
    hold(&harness.hub.facts).put(PathBuf::from("/work/t.jsonl"), Reading::default());
    assert_eq!(hold(&harness.hub.facts).len(), 1);
    send_request(
        &mut client,
        &ToDaemon::Visibility {
            visibility: Visibility::Idle,
        },
    );
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && hold(&harness.hub.facts).len() > 0 {
        thread::sleep(Duration::from_millis(10));
    }
    assert_eq!(hold(&harness.hub.facts).len(), 0);
}

fn send_request(stream: &mut UnixStream, request: &ToDaemon) {
    let mut line = serde_json::to_vec(request).expect("a request in JSON");
    line.push(b'\n');
    stream
        .write_all(&line)
        .expect("the daemon takes the request");
}

fn next_message(
    lines: &mut BufReader<UnixStream>,
    wanted: impl Fn(&FromDaemon) -> bool,
) -> FromDaemon {
    let mut line = String::new();
    loop {
        line.clear();
        assert_ne!(
            lines.read_line(&mut line).expect("the daemon answers"),
            0,
            "the daemon closed the connection"
        );
        let message: FromDaemon = serde_json::from_str(&line).expect("a message in JSON");
        if wanted(&message) {
            return message;
        }
    }
}

fn exec_in(block: &str) -> ToDaemon {
    ToDaemon::ExecIn {
        block: block.to_owned(),
        agent: agent(),
        marker: PathBuf::from("/state/resume/marker.pid"),
    }
}

#[test]
fn the_newest_window_in_a_pane_is_told_to_exec_and_the_asker_hears_whether_one_was() {
    let harness = Harness::new();
    let (_older, mut older_lines) = harness.connect(Some(PANE), Role::Full);
    let (_newer, mut newer_lines) = harness.connect(Some(PANE), Role::Full);
    let (_elsewhere, _elsewhere_lines) = harness.connect(Some(OTHER_PANE), Role::Full);
    let (mut asker, mut answers) = harness.connect(None, Role::Full);

    send_request(&mut asker, &exec_in(PANE));
    let answer = next_message(&mut answers, |message| {
        matches!(message, FromDaemon::Execed { sent: _ })
    });
    assert!(
        matches!(answer, FromDaemon::Execed { sent: true }),
        "{answer:?}"
    );
    let FromDaemon::Exec {
        agent: told,
        marker,
    } = next_message(&mut newer_lines, |message| {
        matches!(
            message,
            FromDaemon::Exec {
                agent: _,
                marker: _,
            }
        )
    })
    else {
        panic!("the newer window is told to exec");
    };
    assert_eq!(told, agent());
    assert_eq!(marker, Some(PathBuf::from("/state/resume/marker.pid")));
    older_lines
        .get_ref()
        .set_read_timeout(Some(Duration::from_millis(200)))
        .expect("a read timeout");
    let mut line = String::new();
    while older_lines.read_line(&mut line).is_ok_and(|read| read > 0) {
        let message: FromDaemon = serde_json::from_str(&line).expect("a message in JSON");
        assert!(
            !matches!(
                message,
                FromDaemon::Exec {
                    agent: _,
                    marker: _,
                }
            ),
            "{message:?}"
        );
        line.clear();
    }

    send_request(
        &mut asker,
        &exec_in("block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f09"),
    );
    let answer = next_message(&mut answers, |message| {
        matches!(message, FromDaemon::Execed { sent: _ })
    });
    assert!(
        matches!(answer, FromDaemon::Execed { sent: false }),
        "{answer:?}"
    );
}

#[test]
fn a_floating_window_resumes_in_its_recorded_pane_and_a_tiled_one_becomes_the_agent() {
    let window = Here {
        session: NEAR_SESSION.to_owned(),
        block: OTHER_PANE.to_owned(),
    };
    let mut calls = Vec::new();
    let answer = resume_answer(Some(&window), agent(), |session, asked, focus, near| {
        calls.push((
            session.to_string(),
            asked.clone(),
            focus,
            near.map(str::to_owned),
        ));
        Ok(Resumed {
            session: session.to_string(),
            rex_session: REX_SESSION.to_owned(),
            block: PANE.to_owned(),
            into: Place::Pane,
        })
    });
    assert!(answer.is_none(), "{answer:?}");
    assert_eq!(
        calls,
        [(
            SESSION.to_owned(),
            Asked::Recorded,
            Focus::Show,
            Some(NEAR_SESSION.to_owned())
        )],
        "the daemon runs resume::run for the recorded pane, and a fallback tab \
         opens and shows in the window's own Rex session"
    );

    let answer = resume_answer(Some(&window), agent(), |_, _, _, _| {
        bail!("no Rex session can take a tab")
    });
    let Some(FromDaemon::Notice { text }) = answer else {
        panic!("a failure reaches the window as a notice: {answer:?}");
    };
    assert_eq!(text, "no Rex session can take a tab");

    let mut run = false;
    let answer = resume_answer(None, agent(), |_, _, _, _| {
        run = true;
        bail!("a tiled window resumes in place")
    });
    assert!(!run);
    assert!(
        matches!(
            answer,
            Some(FromDaemon::Exec {
                agent: _,
                marker: None,
            })
        ),
        "{answer:?}"
    );
}

#[test]
fn a_full_queue_drops_the_client_and_closes_its_socket() {
    let harness = Harness::new();
    let (_client, mut lines) = harness.connect(None, Role::Full);
    let id = *hold(&harness.hub.state)
        .clients
        .keys()
        .next()
        .expect("connected client id");
    let overflowed = {
        let mut state = hold(&harness.hub.state);
        for index in 0..=QUEUE {
            state.enqueue(
                id,
                FromDaemon::Notice {
                    text: format!("msg-{index}"),
                },
            );
        }
        let overflowed = state.clients.get(&id).expect("client entry").overflowed;
        drop(state);
        overflowed
    };
    assert!(overflowed, "exceeding QUEUE marks the client overflowed");
    harness.hub.wake();
    let mut buf = String::new();
    while lines.read_line(&mut buf).is_ok_and(|read| read > 0) {
        buf.clear();
    }
    let deadline = Instant::now() + Duration::from_secs(2);
    while Instant::now() < deadline && !hold(&harness.hub.state).clients.is_empty() {
        thread::sleep(Duration::from_millis(10));
    }
    assert!(
        hold(&harness.hub.state).clients.is_empty(),
        "overflowed client is removed and its socket closed"
    );
}

#[test]
fn ids_start_from_the_clock_and_a_kept_view_leaves_them_alone() {
    let mut state = State::new();
    assert!(state.next > 1_700_000_000_000_000, "{}", state.next);
    let start = state.next;
    let (id, view) = state.admit(Some(u64::MAX));
    assert_eq!((id, view), (start, u64::MAX));
    let (other, own) = state.admit(None);
    assert_eq!((other, own), (start + 1, start + 1));
    let (third, _) = state.admit(None);
    assert_eq!(third, start + 2);
}

#[test]
fn a_catalog_serves_only_while_the_history_keeps_its_modified_time() {
    let earlier = UNIX_EPOCH + Duration::from_secs(10);
    let later = UNIX_EPOCH + Duration::from_secs(20);
    assert!(fresh(Some(earlier), Some(earlier)));
    assert!(!fresh(Some(earlier), Some(later)));
    assert!(!fresh(None, Some(earlier)));
    assert!(!fresh(Some(earlier), None));
    assert!(fresh(None, None));
}

fn handoff(ticket: u64) -> Handoff {
    Handoff {
        carry: empty_carry(),
        old: Here {
            session: "session".to_owned(),
            block: "old".to_owned(),
        },
        target: "new".to_owned(),
        from: 3,
        ticket,
    }
}

#[test]
fn a_deadline_clears_only_the_hand_off_it_was_made_for() {
    let mut state = State::new();
    state.handoffs.insert(5, handoff(10));
    state.going.insert(3);
    assert!(!expire(&mut state, 5, 9, 3));
    assert!(!expire(&mut state, 6, 10, 3));
    assert!(state.handoffs.contains_key(&5));
    assert!(state.going.contains(&3));
    assert!(expire(&mut state, 5, 10, 3));
    assert!(state.handoffs.is_empty());
    assert!(state.going.is_empty());
    assert!(!expire(&mut state, 5, 10, 3));
}

#[test]
fn a_transcript_that_cannot_be_read_is_answered_with_a_failure() {
    let suite = suite!();
    let root = suite.scenario("missing");
    let path = root.join("missing.jsonl");
    let io_error = File::open(&path).unwrap_err();
    let FromDaemon::Page {
        path: returned_path,
        list,
        way,
        at,
        entries,
        more,
        failed,
    } = answer_page(Job::page(
        path.clone(),
        Way::Older,
        List::Activity,
        EntryId { line: 0, index: 0 },
        100,
    ))
    else {
        panic!("the answer is a page");
    };
    assert_eq!(
        (returned_path, list, way, at, entries.len(), more),
        (
            path.clone(),
            List::Activity,
            Way::Older,
            EntryId { line: 0, index: 0 },
            0,
            true,
        )
    );
    assert_eq!(
        failed.as_deref(),
        Some(
            format!(
                "could not read the transcript {}: {io_error}",
                path.display()
            )
            .as_str()
        )
    );
}
