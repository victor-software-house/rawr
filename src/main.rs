//! Bring Claude Code agents back into their Rex panes after a Rex server
//! restart.
//!
//! Rex keeps a pane's block ID across a server restart, so the block ID is the
//! pane's identity. `record` remembers which Claude sessions ran in a pane, and
//! `rawr --startup` offers them again in that pane after a restart.

mod app;
mod catalog;
mod config;
mod daemon;
mod go;
mod index;
mod memory;
mod resume;
mod rex;
mod search;
mod session;
mod setup;
mod show;
mod status;

use std::collections::HashSet;
use std::env;
use std::io::{self, IsTerminal};
use std::path::Path;

use anyhow::{Context, Result};
use ctl_core::completion::CompletionCommand;
use ctl_core::format;
use ctl_core::prelude::*;
use ctl_core::shell::{self, Script};
use serde::Serialize;

use crate::config::Config;
use crate::index::{BlockId, HookInput, PaneIndex};
use crate::rex::{Client, Endpoint};
use crate::session::Agent;
use crate::setup::{Change, Mode};

/// Rex Agents: Wake and Resume.
#[derive(Debug, Parser)]
#[command(name = "rawr", version)]
#[command(about = "Bring Claude Code agents back into their Rex panes after a restart")]
#[command(args_conflicts_with_subcommands = true)]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
    /// The view a hand-off started this window for, by the daemon's ID.
    #[arg(long, hide = true, value_name = "ID")]
    view: Option<u64>,
    /// Open the app on this pane's sessions only when one can be resumed;
    /// otherwise print nothing and exit 0. A new shell runs it.
    #[arg(long, conflicts_with = "view")]
    startup: bool,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Add the Claude Code session described on stdin to this pane's index.
    ///
    /// A Claude Code `SessionStart` hook runs it. Outside a Rex pane it does
    /// nothing.
    Record,
    /// Hold the Rex feed, transcript facts and search for every rawr window.
    ///
    /// A rawr window starts it when none runs; `brew services` keeps one from
    /// login.
    Daemon,
    /// List each Rex pane that has a Claude session, and what its Claude is
    /// doing.
    ///
    /// The word comes from the status Claude Code reports to Rex: Working,
    /// Needs input, Idle, Failed, or Stopped when the pane has no Claude
    /// running. The title and folder are the pane's newest session's.
    ///
    /// With `--sessions`, it lists every session the panes recorded, running
    /// or stopped, newest first in each pane. Each row names the session, the
    /// pane that recorded it by block ID, and its transcript. It reads only
    /// rawr's state folder and calls no Rex server, so it works while Rex is
    /// down. A tool that prunes Claude Code's session files calls it to keep
    /// these sessions.
    Status(StatusArgs),
    /// Resume a Claude session by its ID, with no terminal: in the pane that
    /// recorded it, else in a new tab.
    ///
    /// The pane takes the resume when its own shell is in the foreground,
    /// where rawr types the command, or when a rawr window runs in it, such
    /// as a stand-in, which replaces itself with `claude --resume`. A pane
    /// that runs another program is never typed into. A new tab opens in that
    /// pane's Rex session, or, when no pane has the session, in the caller's,
    /// from `REX_SESSION`, and takes no focus unless `--show` asks for it. A
    /// session that a running Claude has open is refused. Without a session, in
    /// a terminal, it opens this pane's stand-in, as `rawr --startup` does.
    /// With `--all`, it resumes the newest session of every pane that has one,
    /// each in its own pane, and opens no tab.
    Resume(ResumeArgs),
    /// Show the pane that recorded a Claude session, in the Rex app.
    ///
    /// It does what `g` does in the rawr app: it brings the pane's window into
    /// view, undoing a zoom over the pane and drawing its floating layer, and
    /// asks the Rex app to show it, which needs Remote Control turned on in the
    /// app. It needs no rawr window, and it resumes nothing. A session that no
    /// pane recorded fails. The output names the session, its Rex session and
    /// its block.
    Go(GoArgs),
    /// Search every Claude session, as the app's search box does.
    ///
    /// A session matches when its prompts, title, folder or ID have every
    /// word, in any case. With `--pane`, that pane's own sessions come first.
    /// Every other match follows, newest first, then the sessions whose
    /// transcript has every word though no prompt or title does. Each row
    /// shows the title, the folder, the line that matched and the session ID
    /// that `rawr resume`, `rawr go` and `rawr show` take. It reads only
    /// Claude Code's files and rawr's state folder, and calls no Rex server.
    Search(SearchArgs),
    /// Show what the app's session panel shows for a session.
    ///
    /// It prints the title, folder, model, branch, pull requests, start and
    /// last activity, prompts and replies, tokens out, sub-agents, tasks, last
    /// prompt, the files the session changed and the files it read with how
    /// often, and the transcript's path, all read from the transcript as the
    /// app reads it. `--format json` gives each as a field; `open <path>`
    /// opens a file from the lists. It reads only Claude Code's files and
    /// rawr's state folder, and calls no Rex server.
    Show(ShowArgs),
    /// Add rawr's hook to another tool's settings.
    Setup {
        #[command(subcommand)]
        target: Target,
    },
    #[command(flatten)]
    Completion(CompletionCommand),
}

#[derive(Debug, Args)]
struct StatusArgs {
    /// List the sessions the panes recorded, not the panes: the session ID,
    /// block ID and transcript path of each, from rawr's state folder alone.
    #[arg(long)]
    sessions: bool,
    #[command(flatten)]
    output: FormatArgs,
}

#[derive(Debug, Args)]
struct ResumeArgs {
    /// The session to resume, by its ID.
    session: Option<resume::SessionId>,
    #[command(flatten)]
    placement: Placement,
    /// Resume the newest session of every pane that has one, each in its own
    /// pane and never in a tab. A pane is skipped when a running Claude has
    /// its session open, its folder is gone, or it runs a program that is
    /// neither its own shell nor a rawr window; the command fails when a resume
    /// fails.
    #[arg(long, conflicts_with_all = ["session", "pane", "tab", "exec"])]
    all: bool,
    /// Change into the session's folder and become `claude --resume`: the
    /// line rawr types into a pane.
    #[arg(long, hide = true, requires = "session", conflicts_with_all = ["pane", "tab", "show"])]
    exec: bool,
    #[command(flatten)]
    output: FormatArgs,
}

#[derive(Debug, Args)]
struct GoArgs {
    /// The session whose pane to show, by its ID.
    session: resume::SessionId,
    #[command(flatten)]
    output: FormatArgs,
}

#[derive(Debug, Args)]
struct SearchArgs {
    /// The words every found session has, in any case.
    #[arg(required = true, value_name = "WORD")]
    words: Vec<String>,
    /// List this pane's sessions first, by Rex block ID, as the app does for
    /// the selected pane.
    #[arg(long, value_name = "BLOCK", value_parser = BlockId::try_new)]
    pane: Option<BlockId>,
    #[command(flatten)]
    output: FormatArgs,
}

#[derive(Debug, Args)]
struct ShowArgs {
    /// The session to show, by its ID.
    session: resume::SessionId,
    #[command(flatten)]
    output: FormatArgs,
}

// Where `rawr resume <session>` runs the resume. A plain comment, since a doc
// comment on a flattened struct could replace the command's own help.
#[derive(Debug, Args)]
struct Placement {
    /// Resume in this pane, by Rex block ID, instead of the one that recorded
    /// the session.
    #[arg(long, value_name = "BLOCK", value_parser = BlockId::try_new, requires = "session")]
    pane: Option<BlockId>,
    /// Open a new tab, whatever pane recorded the session.
    #[arg(long, conflicts_with = "pane", requires = "session")]
    tab: bool,
    /// Bring a new tab into view.
    #[arg(long, requires = "session", conflicts_with = "all")]
    show: bool,
}

#[derive(Debug, Subcommand)]
enum Target {
    /// Add a `SessionStart` hook that runs `rawr record` to Claude Code's user
    /// settings, unless one is there.
    ///
    /// Reads `$CLAUDE_CONFIG_DIR/settings.json`, or `~/.claude/settings.json`,
    /// and keeps every other setting as it was.
    Claude {
        /// Report what would change, and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Write `rawr.lua`, one Rex action per command rawr lists, beside Rex's
    /// `init.lua`, and add `require("rawr")` to `init.lua` unless a line
    /// requires it.
    ///
    /// Reads `REX_CONFIG`, else `$XDG_CONFIG_HOME/rex/init.lua`, else
    /// `~/.config/rex/init.lua`. `rex do rawr_resume session=<id>` then
    /// runs `rawr resume`, and `rex do rawr_status` runs `rawr status`;
    /// `rawr go`, `rawr search` and `rawr show` have actions too.
    /// Run it again after rawr moves or gains a flag.
    Rex {
        /// Report what would change, and change nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

/// What a command reports.
#[derive(Debug, Serialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
enum Outcome {
    /// `record` stored the session, or had no pane to store it for.
    Recorded,
    /// The app needs a terminal and has none.
    Nothing,
    /// The app closed, or `--startup` had nothing to offer.
    Closed,
    /// `status` listed the panes that have a session.
    Status { panes: Vec<status::Row> },
    /// `status --sessions` listed the sessions the panes recorded.
    Sessions {
        sessions: Vec<status::sessions::Recorded>,
    },
    /// `resume` resumed a session in a pane or a new tab.
    Resumed(resume::Resumed),
    /// `resume --all` went through every pane that has a session.
    ResumedAll { panes: Vec<resume::all::Row> },
    /// `go` showed a session's pane in the Rex app.
    Go(go::Went),
    /// `search` listed the sessions that match.
    Search { matches: Vec<search::Match> },
    /// `show` read what the session panel shows.
    Show(Box<show::Panel>),
    /// `setup` checked or changed a settings file.
    Setup { change: Change, path: String },
    /// `setup rex` checked or wrote `rawr.lua` and its `require`.
    RexSetup {
        change: Change,
        module: String,
        init: String,
    },
    /// `completion` printed a shell's registration script.
    Completion(Script),
}

impl Present for Outcome {
    fn present(&self) -> Document {
        match self {
            Self::Recorded | Self::Nothing | Self::Closed => Document::new(),
            Self::Status { panes } if panes.is_empty() => Document::new(),
            Self::Status { panes } => Document::new().table(status::table(panes)),
            Self::Sessions { sessions } if sessions.is_empty() => Document::new(),
            Self::Sessions { sessions } => Document::new().table(status::sessions::table(sessions)),
            Self::Resumed(resumed) => Document::new().verbatim(resumed.line()),
            Self::ResumedAll { panes } if panes.is_empty() => Document::new(),
            Self::ResumedAll { panes } => Document::new().table(resume::all::table(panes)),
            Self::Go(went) => Document::new().verbatim(went.line()),
            Self::Search { matches } if matches.is_empty() => Document::new(),
            Self::Search { matches } => Document::new().table(search::table(matches)),
            Self::Show(panel) => panel.document(),
            Self::Setup { change, path } => Document::new().verbatim(match change {
                Change::Added => format!("Added the `{}` hook to {path}", setup::RECORD),
                Change::WouldAdd => format!("Would add the `{}` hook to {path}", setup::RECORD),
                Change::Unchanged => format!("{path} already runs `{}`", setup::RECORD),
            }),
            Self::RexSetup {
                change,
                module,
                init,
            } => Document::new().verbatim(match change {
                Change::Added => {
                    format!("Wrote the rawr actions to {module}, which {init} requires")
                }
                Change::WouldAdd => {
                    format!("Would write the rawr actions to {module} and require them from {init}")
                }
                Change::Unchanged => format!("{module} is current, and {init} requires it"),
            }),
            Self::Completion(script) => script.present(),
        }
    }

    fn exit_code(&self) -> u8 {
        match self {
            Self::ResumedAll { panes } => u8::from(panes.iter().any(resume::all::Row::failed)),
            Self::Recorded
            | Self::Closed
            | Self::Status { .. }
            | Self::Sessions { .. }
            | Self::Resumed(_)
            | Self::Go(_)
            | Self::Search { .. }
            | Self::Show(_)
            | Self::Setup { .. }
            | Self::RexSetup { .. }
            | Self::Completion(_) => 0,
            Self::Nothing => 1,
        }
    }
}

fn main() -> ExitCode {
    App::<Cli>::new("rawr")
        .completion()
        // The script is the whole result, so it prints plain whatever the
        // terminal, as `source <(rawr completion zsh)` needs.
        .view(|cli| match cli.command {
            Some(Command::Completion(_)) => shell::view(None),
            Some(Command::Status(ref args)) => args.output.view(ColorMode::Auto),
            Some(Command::Resume(ref args)) => args.output.view(ColorMode::Auto),
            Some(Command::Go(ref args)) => args.output.view(ColorMode::Auto),
            Some(Command::Search(ref args)) => args.output.view(ColorMode::Auto),
            Some(Command::Show(ref args)) => args.output.view(ColorMode::Auto),
            None | Some(Command::Record | Command::Daemon | Command::Setup { .. }) => {
                View::new(&format::PRETTY, ColorMode::Auto)
            }
        })
        .run(|cli| match cli.command {
            None if cli.startup => startup(),
            None => open_app(cli.view, &app::Mode::Full),
            Some(Command::Record) => record().map(|()| Outcome::Recorded),
            Some(Command::Daemon) => daemon::serve().map(|()| Outcome::Recorded),
            Some(Command::Status(args)) if args.sessions => list_sessions(),
            Some(Command::Status(_)) => list_panes(),
            Some(Command::Resume(args)) => resume_session(args),
            Some(Command::Go(args)) => go_to_pane(&args),
            Some(Command::Search(args)) => search_sessions(&args),
            Some(Command::Show(args)) => show_session(&args),
            Some(Command::Setup {
                target: Target::Claude { dry_run },
            }) => setup_claude(if dry_run { Mode::DryRun } else { Mode::Write }),
            Some(Command::Setup {
                target: Target::Rex { dry_run },
            }) => setup_rex(if dry_run { Mode::DryRun } else { Mode::Write }),
            Some(Command::Completion(command)) => Ok(Outcome::Completion(command.script("rawr")?)),
        })
}

/// The pane this process runs in, from Rex's `REX_BLOCK`.
fn current_block() -> Result<Option<BlockId>> {
    match env::var("REX_BLOCK") {
        Ok(raw) => BlockId::try_new(&raw).map(Some),
        Err(_) => Ok(None),
    }
}

/// Adds the hook's session to this pane's index, drops the entries whose
/// transcript is gone, then drops the entries of panes the Rex server no
/// longer has. Outside Rex it does nothing, and reads no config.
fn record() -> Result<()> {
    let Some(block) = current_block()? else {
        return Ok(());
    };
    let config = Config::load()?;
    let input: HookInput =
        serde_json::from_reader(io::stdin().lock()).context("read the hook input on stdin")?;
    let dir = index::state_dir()?;
    let now = index::unix_now();
    let mut pane = PaneIndex::load(&dir, &block)?;
    pane.prune_missing(now);
    pane.add(input.into_entry(now), config.history.per_pane);
    pane.save(&dir, &block)?;
    index::prune(&dir)
}

/// This pane's resumable sessions, newest first; none outside Rex.
fn pane_agents(live: &HashSet<String>) -> Result<Vec<Agent>> {
    let Some(block) = current_block()? else {
        return Ok(Vec::new());
    };
    let mut pane = PaneIndex::load(&index::state_dir()?, &block)?;
    pane.prune_missing(index::unix_now());
    Ok(session::resumable(
        pane.entries(),
        live,
        &mut session::Titles::default(),
    ))
}

/// Opens a stand-in on this pane's sessions when one of them can be resumed;
/// otherwise prints nothing and returns [`Outcome::Closed`], since a new
/// shell runs it in every pane.
fn startup() -> Result<Outcome> {
    if !io::stderr().is_terminal()
        || in_other_terminal(
            env::var("TERM_PROGRAM").ok().as_deref(),
            env::var("TERMINAL_EMULATOR").ok().as_deref(),
        )
    {
        return Ok(Outcome::Closed);
    }
    let agents = pane_agents(&session::live_sessions()?)?;
    // The pane, as Rex names its blocks, so the stand-in finds it in its list.
    let (Some(newest), Ok(block)) = (agents.first(), env::var("REX_BLOCK")) else {
        return Ok(Outcome::Closed);
    };
    let title = stand_in_title(newest);
    open_app(None, &app::Mode::StandIn { block, title })
}

/// Whether the terminal environment names a non-Rex emulator, such as an IDE
/// integrated terminal that inherited `REX_BLOCK` from a GUI app launched out
/// of a Rex shell.
fn in_other_terminal(term_program: Option<&str>, terminal_emulator: Option<&str>) -> bool {
    terminal_emulator.is_some_and(|value| !value.is_empty())
        || term_program
            .is_some_and(|program| !program.is_empty() && !program.eq_ignore_ascii_case("rex"))
}

/// What a stand-in calls its pane: the title of the newest resumable
/// session, or its folder's name when the session is untitled.
fn stand_in_title(agent: &Agent) -> String {
    if !agent.title.is_empty() && agent.title != session::UNTITLED {
        return agent.title.clone();
    }
    Path::new(&agent.cwd).file_name().map_or_else(
        || agent.cwd.clone(),
        |name| name.to_string_lossy().into_owned(),
    )
}

/// Opens the app in `mode`, and resumes the session the user chooses.
fn open_app(view: Option<u64>, mode: &app::Mode) -> Result<Outcome> {
    if !io::stderr().is_terminal() {
        eprintln!("rawr needs a terminal; rawr status --format json lists the panes");
        return Ok(Outcome::Nothing);
    }
    match app::run(view, mode)? {
        Some(agent) => match agent.resume()? {},
        None => Ok(Outcome::Closed),
    }
}

/// Resumes the session `args` names, or opens this pane's stand-in when it
/// names none.
fn resume_session(args: ResumeArgs) -> Result<Outcome> {
    if args.all {
        return resume_all();
    }
    let Some(session) = args.session else {
        return startup();
    };
    if args.exec {
        match resume::exec(&session)? {}
    }
    let asked = match (args.placement.pane, args.placement.tab) {
        (_, true) => resume::Asked::Tab,
        (Some(block), false) => resume::Asked::Pane(block),
        (None, false) => resume::Asked::Recorded,
    };
    let focus = if args.placement.show {
        resume::Focus::Show
    } else {
        resume::Focus::Keep
    };
    let near = env::var("REX_SESSION").ok();
    resume::run(&session, &asked, focus, near.as_deref()).map(Outcome::Resumed)
}

/// Resumes the newest session of every pane that has one, each in its own
/// pane.
fn resume_all() -> Result<Outcome> {
    let mut client = Client::connect(&Endpoint::from_environment()?)?;
    let near = env::var("REX_SESSION").ok();
    let panes = resume::all::run(
        &mut client,
        &index::state_dir()?,
        &session::live_sessions()?,
        |session, block| {
            resume::run(
                session,
                &resume::Asked::PaneOnly(block.clone()),
                resume::Focus::Keep,
                near.as_deref(),
            )
        },
    )?;
    Ok(Outcome::ResumedAll { panes })
}

/// Shows the pane that recorded the session `args` names, in the Rex app.
fn go_to_pane(args: &GoArgs) -> Result<Outcome> {
    let mut client = Client::connect(&Endpoint::from_environment()?)?;
    go::run(
        &mut client,
        &index::state_dir()?,
        &session::claude_dir()?,
        &args.session,
    )
    .map(Outcome::Go)
}

/// Lists the sessions the words `args` names find, as the app's search box
/// does.
fn search_sessions(args: &SearchArgs) -> Result<Outcome> {
    let matches = search::run(
        &session::claude_dir()?,
        &index::state_dir()?,
        &args.words,
        args.pane.as_ref(),
    )?;
    Ok(Outcome::Search { matches })
}

/// Reads what the session panel shows for the session `args` names.
fn show_session(args: &ShowArgs) -> Result<Outcome> {
    let panel = show::run(&index::state_dir()?, &session::claude_dir()?, &args.session)?;
    Ok(Outcome::Show(Box::new(panel)))
}

/// Lists every session the panes recorded, from the state folder alone.
fn list_sessions() -> Result<Outcome> {
    let sessions = status::sessions::recorded(&index::state_dir()?)?;
    Ok(Outcome::Sessions { sessions })
}

/// Lists the Rex panes that have a session, each with what its Claude is
/// doing.
fn list_panes() -> Result<Outcome> {
    let mut client = Client::connect(&Endpoint::from_environment()?)?;
    let panes = status::rows(&mut client, &index::state_dir()?)?;
    Ok(Outcome::Status { panes })
}

/// Adds the `rawr record` hook to Claude Code's user settings, or reports
/// that it is there.
fn setup_claude(mode: Mode) -> Result<Outcome> {
    let path = setup::settings_path(&session::claude_dir()?);
    let change = setup::claude(&path, mode)?;
    Ok(Outcome::Setup {
        change,
        path: path.display().to_string(),
    })
}

/// Writes `rawr.lua` for this binary beside Rex's `init.lua` and requires
/// it there, or reports that both are current.
fn setup_rex(mode: Mode) -> Result<Outcome> {
    use clap::CommandFactory;
    let exe = env::current_exe().context("find the rawr binary")?;
    let exe = exe
        .to_str()
        .with_context(|| format!("{} is not UTF-8", exe.display()))?;
    let lua = rex::module::render(&Cli::command(), exe);
    let init = setup::rex_init()?;
    let change = setup::rex(&init, &lua, mode)?;
    Ok(Outcome::RexSetup {
        change,
        module: setup::rex_module(&init).display().to_string(),
        init: init.display().to_string(),
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use ctl_core::format;
    use ctl_core::prelude::*;

    use super::{Agent, Cli, Outcome};

    fn shown(outcome: &Outcome) -> (String, Destination) {
        let captured = View::new(&format::PRETTY, ColorMode::Never)
            .capture(outcome)
            .expect("an outcome serializes");
        (captured.text().to_owned(), captured.stream())
    }

    #[test]
    fn the_command_line_is_well_formed() {
        use clap::CommandFactory;
        Cli::command().debug_assert();
    }

    #[test]
    fn nothing_to_offer_prints_nothing_and_fails() {
        assert_eq!(shown(&Outcome::Nothing).0, "");
        assert_eq!(Outcome::Nothing.exit_code(), 1);
        assert_eq!(shown(&Outcome::Recorded).0, "");
    }

    #[test]
    fn a_closed_app_prints_nothing_and_succeeds() {
        assert_eq!(shown(&Outcome::Closed).0, "");
        assert_eq!(Outcome::Closed.exit_code(), 0);
    }

    #[test]
    fn startup_parses_bare_and_not_beside_a_verb() {
        use clap::Parser;
        let cli = Cli::try_parse_from(["rawr", "--startup"]).expect("--startup parses");
        assert!(cli.startup && cli.command.is_none());
        assert!(Cli::try_parse_from(["rawr", "--startup", "status"]).is_err());
    }

    #[test]
    fn in_other_terminal_skips_ide_and_non_rex_emulators() {
        assert!(!super::in_other_terminal(Some("rex"), None));
        assert!(!super::in_other_terminal(Some("Rex"), None));
        assert!(!super::in_other_terminal(None, None));
        assert!(super::in_other_terminal(
            Some("vscode"),
            Some("JetBrains-JediTerm")
        ));
        assert!(super::in_other_terminal(
            Some("rex"),
            Some("JetBrains-JediTerm")
        ));
        assert!(super::in_other_terminal(Some("vscode"), None));
    }

    #[test]
    fn a_stand_in_is_named_after_its_session_or_its_folder() {
        let mut agent = Agent {
            session_id: "0190f3a2".to_owned(),
            cwd: "/work/shop".to_owned(),
            title: "Fix checkout".to_owned(),
            idle: None,
            transcript: PathBuf::from("/work/shop/session.jsonl"),
        };
        assert_eq!(super::stand_in_title(&agent), "Fix checkout");
        agent.title.clear();
        assert_eq!(super::stand_in_title(&agent), "shop");
        agent.title = super::session::UNTITLED.to_owned();
        assert_eq!(super::stand_in_title(&agent), "shop");
    }

    #[test]
    fn pick_and_find_are_gone() {
        use clap::Parser;
        use clap::error::ErrorKind;
        for verb in ["pick", "find"] {
            let error = Cli::try_parse_from(["rawr", verb]).expect_err("the verb is gone");
            assert_eq!(error.kind(), ErrorKind::InvalidSubcommand, "{verb}");
            assert_eq!(error.exit_code(), 2, "{verb}");
        }
    }

    #[test]
    fn status_lists_panes_as_a_table_and_as_json() {
        use clap::Parser;
        let cli = Cli::try_parse_from(["rawr", "status", "--format", "json"])
            .expect("status --format json parses");
        let Some(super::Command::Status(args)) = cli.command else {
            panic!("status is the status verb");
        };
        assert_eq!(args.output.format, Some(FormatName::JSON));

        let panes = vec![super::status::Row {
            pane: "work/shell".to_owned(),
            title: "Fix checkout".to_owned(),
            folder: "/work/shop".to_owned(),
            status: super::status::Status::NeedsInput,
            session: "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10".to_owned(),
            block: "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e".to_owned(),
        }];
        let outcome = Outcome::Status { panes };
        let (text, _) = shown(&outcome);
        for cell in [
            "Pane",
            "work/shell",
            "Fix checkout",
            "/work/shop",
            "Needs input",
        ] {
            assert!(text.contains(cell), "{cell} is missing from {text}");
        }
        let json = View::new(&format::JSON, ColorMode::Never)
            .capture(&outcome)
            .expect("an outcome serializes");
        let json: serde_json::Value =
            serde_json::from_str(json.text()).expect("the output is JSON");
        assert_eq!(json["outcome"], "status");
        assert_eq!(json["panes"][0]["pane"], "work/shell");
        assert_eq!(json["panes"][0]["status"], "needs_input");
        assert_eq!(
            json["panes"][0]["session"],
            "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10"
        );
        assert_eq!(
            json["panes"][0]["block"],
            "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e"
        );
        assert_eq!(outcome.exit_code(), 0);
    }

    #[test]
    fn resume_takes_a_uuid_and_a_block_and_refuses_anything_else() {
        use clap::Parser;
        use clap::error::ErrorKind;
        let session = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
        let block = "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e";
        let cli = Cli::try_parse_from(["rawr", "resume", session, "--pane", block])
            .expect("a UUID and a block parse");
        let Some(super::Command::Resume(args)) = cli.command else {
            panic!("resume is the resume verb");
        };
        assert_eq!(args.session.expect("a session").as_str(), session);
        assert_eq!(args.placement.pane.expect("a pane").rex_id(), block);
        for argv in [
            &["rawr", "resume", "not-a-uuid"][..],
            &["rawr", "resume", session, "--pane", "nonsense"],
        ] {
            let error = Cli::try_parse_from(argv).expect_err("refused");
            assert_eq!(error.kind(), ErrorKind::ValueValidation, "{argv:?}");
        }
        for argv in [
            &["rawr", "resume", session, "--pane", block, "--tab"][..],
            &["rawr", "resume", session, "--exec", "--tab"],
        ] {
            let error = Cli::try_parse_from(argv).expect_err("refused");
            assert_eq!(error.kind(), ErrorKind::ArgumentConflict, "{argv:?}");
        }
        let error = Cli::try_parse_from(["rawr", "resume", "--tab"]).expect_err("refused");
        assert_eq!(error.kind(), ErrorKind::MissingRequiredArgument);
    }

    #[test]
    fn resume_all_takes_no_session_pane_tab_exec_or_show() {
        use clap::Parser;
        use clap::error::ErrorKind;
        let session = "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10";
        let block = "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e";
        let cli = Cli::try_parse_from(["rawr", "resume", "--all"]).expect("--all parses alone");
        let Some(super::Command::Resume(args)) = cli.command else {
            panic!("resume is the resume verb");
        };
        assert!(args.all && args.session.is_none());
        for argv in [
            &["rawr", "resume", session, "--all"][..],
            &["rawr", "resume", "--all", "--pane", block],
            &["rawr", "resume", "--all", "--tab"],
            &["rawr", "resume", "--all", "--exec"],
            &["rawr", "resume", "--all", "--show"],
        ] {
            let error = Cli::try_parse_from(argv).expect_err("refused");
            assert_eq!(error.kind(), ErrorKind::ArgumentConflict, "{argv:?}");
        }
    }

    #[test]
    fn status_sessions_parses_with_the_output_flags_and_no_arguments() {
        use clap::Parser;
        let cli = Cli::try_parse_from(["rawr", "status", "--sessions", "--format", "json"])
            .expect("status --sessions --format json parses");
        let Some(super::Command::Status(args)) = cli.command else {
            panic!("status is the status verb");
        };
        assert!(args.sessions);
        assert_eq!(args.output.format, Some(FormatName::JSON));
        assert!(Cli::try_parse_from(["rawr", "status", "--sessions", "extra"]).is_err());
        let cli = Cli::try_parse_from(["rawr", "status"]).expect("status parses alone");
        let Some(super::Command::Status(args)) = cli.command else {
            panic!("status is the status verb");
        };
        assert!(!args.sessions);
    }

    #[test]
    fn held_is_an_unknown_subcommand() {
        use clap::Parser;
        use clap::error::ErrorKind;
        let error = Cli::try_parse_from(["rawr", "held"]).expect_err("refused");
        assert_eq!(error.kind(), ErrorKind::InvalidSubcommand);
    }

    #[test]
    fn status_sessions_prints_each_recorded_session_as_json() {
        let state = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("testdata/state");
        let outcome = Outcome::Sessions {
            sessions: super::status::sessions::recorded(&state).expect("the fixture lists"),
        };
        let json = View::new(&format::JSON, ColorMode::Never)
            .capture(&outcome)
            .expect("an outcome serializes");
        let json: serde_json::Value =
            serde_json::from_str(json.text()).expect("the output is JSON");
        assert_eq!(
            json,
            serde_json::json!({
                "outcome": "sessions",
                "sessions": [
                    {
                        "session": "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10",
                        "block": "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01",
                        "transcript": "/work/claude/projects/-work-shop/0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10.jsonl",
                    },
                    {
                        "session": "1a4d7b20-5c9e-4f31-8b62-3e7a9d0c5f11",
                        "block": "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f01",
                        "transcript": "/work/claude/projects/-work-shop/1a4d7b20-5c9e-4f31-8b62-3e7a9d0c5f11.jsonl",
                    },
                    {
                        "session": "2b5e8c31-6daf-4042-9c73-4f8bae1d6022",
                        "block": "block:0190f3a2-7c41-7e10-8b2d-5d9e6a4c1f02",
                        "transcript": "/work/claude/projects/-work-notes/2b5e8c31-6daf-4042-9c73-4f8bae1d6022.jsonl",
                    },
                ],
            })
        );
    }

    #[test]
    fn resume_all_fails_when_any_pane_failed_and_lists_each_pane_as_json() {
        use super::resume::all::{Fate, Row};
        let row = |outcome, reason: Option<&str>| Row {
            session: Some("0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10".to_owned()),
            block: "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e".to_owned(),
            outcome,
            reason: reason.map(str::to_owned),
        };
        let outcome = Outcome::ResumedAll {
            panes: vec![
                row(Fate::Resumed, None),
                row(
                    Fate::Skipped,
                    Some("the pane's own shell is not at its prompt"),
                ),
            ],
        };
        assert_eq!(outcome.exit_code(), 0);
        let failed = Outcome::ResumedAll {
            panes: vec![row(Fate::Failed, Some("claude could not start"))],
        };
        assert_eq!(failed.exit_code(), 1);
        let json = View::new(&format::JSON, ColorMode::Never)
            .capture(&outcome)
            .expect("an outcome serializes");
        let json: serde_json::Value =
            serde_json::from_str(json.text()).expect("the output is JSON");
        assert_eq!(json["outcome"], "resumed_all");
        assert_eq!(json["panes"][0]["outcome"], "resumed");
        assert!(json["panes"][0].get("reason").is_none());
        assert_eq!(json["panes"][1]["outcome"], "skipped");
        assert_eq!(
            json["panes"][1]["reason"],
            "the pane's own shell is not at its prompt"
        );
    }

    #[test]
    fn a_resume_reports_where_it_went_in_one_line_and_as_json() {
        let resumed = super::resume::Resumed {
            session: "0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10".to_owned(),
            rex_session: "session:0190a000-0000-7000-8000-00000000000a".to_owned(),
            block: "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e".to_owned(),
            into: super::resume::Place::Pane,
        };
        let outcome = Outcome::Resumed(resumed);
        assert_eq!(
            shown(&outcome).0.trim_end(),
            "Resumed 0f3c2a9e-1d4b-4c8e-9a71-5b6d2e8f4c10 in pane block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e"
        );
        let json = View::new(&format::JSON, ColorMode::Never)
            .capture(&outcome)
            .expect("an outcome serializes");
        let json: serde_json::Value =
            serde_json::from_str(json.text()).expect("the output is JSON");
        assert_eq!(json["outcome"], "resumed");
        assert_eq!(json["into"], "pane");
        assert_eq!(json["block"], "block:01a1d2ce-9e06-715b-a2fb-e1fcb3c7f67e");
        assert_eq!(outcome.exit_code(), 0);
    }

    #[test]
    fn completion_prints_a_registration_script_for_rawr() {
        use clap::Parser;
        let cli =
            Cli::try_parse_from(["rawr", "completion", "zsh"]).expect("completion zsh parses");
        let Some(super::Command::Completion(command)) = cli.command else {
            panic!("completion zsh is the completion verb");
        };
        let outcome = Outcome::Completion(command.script("rawr").expect("the script renders"));
        let (text, _) = shown(&outcome);
        assert!(text.contains("rawr"), "{text}");
        assert_eq!(outcome.exit_code(), 0);
    }
}
