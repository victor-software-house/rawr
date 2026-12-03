//! Command-line argument definitions for `rawr`.

use std::time::Duration;

use clap::ArgGroup;
use ctl_core::completion::CompletionCommand;
use ctl_core::prelude::*;
use ctl_core::shell_init::InitCommand;
use rawr_core::config;
use rawr_core::index::BlockId;
use rawr_daemon::{resume, suspend};

/// Rex Agents: Wake and Resume.
#[derive(Debug, Parser)]
#[command(name = "rawr", version)]
#[command(about = "Bring Claude Code agents back into their Rex panes after a restart")]
#[command(args_conflicts_with_subcommands = true)]
pub(crate) struct Cli {
    #[command(subcommand)]
    pub(crate) command: Option<Command>,
    /// The view a hand-off started this window for, by the daemon's ID.
    #[arg(long, hide = true, value_name = "ID")]
    pub(crate) view: Option<u64>,
    /// Open the app on this pane's sessions only when one can be resumed;
    /// otherwise print nothing and exit 0. A new shell runs it.
    #[arg(long, conflicts_with = "view")]
    pub(crate) startup: bool,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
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
    /// Suspend an idle Claude Code pane into a `rawr --startup` stand-in.
    ///
    /// Stops the pane's foreground Claude Code process group once it reads
    /// `Idle` or `Done` with no working child record and no unsent prompt
    /// draft, then starts `rawr --startup` in place once the underlying shell
    /// returns to the foreground.
    Suspend(SuspendArgs),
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
    Init(InitCommand),
    #[command(flatten)]
    Completion(CompletionCommand),
}

#[derive(Debug, Args)]
pub(crate) struct StatusArgs {
    /// List the sessions the panes recorded, not the panes: the session ID,
    /// block ID and transcript path of each, from rawr's state folder alone.
    #[arg(long)]
    pub(crate) sessions: bool,
    #[command(flatten)]
    pub(crate) output: FormatArgs,
}

#[derive(Debug, Args)]
pub(crate) struct ResumeArgs {
    /// The session to resume, by its ID.
    pub(crate) session: Option<resume::SessionId>,
    #[command(flatten)]
    pub(crate) placement: Placement,
    /// Resume the newest session of every pane that has one, each in its own
    /// pane and never in a tab. A pane is skipped when a running Claude has
    /// its session open, its folder is gone, or it runs a program that is
    /// neither its own shell nor a rawr window; the command fails when a resume
    /// fails.
    #[arg(long, conflicts_with_all = ["session", "pane", "tab", "exec"])]
    pub(crate) all: bool,
    /// Change into the session's folder and become `claude --resume`: the
    /// line rawr types into a pane.
    #[arg(long, hide = true, requires = "session", conflicts_with_all = ["pane", "tab", "show"])]
    pub(crate) exec: bool,
    #[command(flatten)]
    pub(crate) output: FormatArgs,
}

#[derive(Debug, Args)]
#[command(group(ArgGroup::new("selection").required(true).args(["target", "idle"])))]
pub(crate) struct SuspendArgs {
    /// Target Claude session UUID or Rex block ID to suspend.
    pub(crate) target: Option<suspend::Target>,
    /// Suspend every idle pane whose newest user or assistant transcript
    /// message is at least this old (for example `24h` or `30m`).
    #[arg(
        long,
        value_name = "DURATION",
        value_parser = config::parse_positive_duration,
        conflicts_with = "target"
    )]
    pub(crate) idle: Option<Duration>,
    /// Wait for a busy or blocked pane to settle before suspending it.
    #[arg(long, conflicts_with = "idle")]
    pub(crate) wait: bool,
    /// Preview matching panes without stopping any process.
    #[arg(long)]
    pub(crate) dry_run: bool,
    /// Suspend even when an unsent prompt draft is detected or the screen
    /// capture cannot be read.
    #[arg(long)]
    pub(crate) force: bool,
    #[command(flatten)]
    pub(crate) output: FormatArgs,
}

#[derive(Debug, Args)]
pub(crate) struct GoArgs {
    /// The session whose pane to show, by its ID.
    pub(crate) session: resume::SessionId,
    #[command(flatten)]
    pub(crate) output: FormatArgs,
}

#[derive(Debug, Args)]
pub(crate) struct SearchArgs {
    /// The words every found session has, in any case.
    #[arg(required = true, value_name = "WORD")]
    pub(crate) words: Vec<String>,
    /// List this pane's sessions first, by Rex block ID, as the app does for
    /// the selected pane.
    #[arg(long, value_name = "BLOCK", value_parser = BlockId::try_new)]
    pub(crate) pane: Option<BlockId>,
    #[command(flatten)]
    pub(crate) output: FormatArgs,
}

#[derive(Debug, Args)]
pub(crate) struct ShowArgs {
    /// The session to show, by its ID.
    pub(crate) session: resume::SessionId,
    #[command(flatten)]
    pub(crate) output: FormatArgs,
}

// Where `rawr resume <session>` runs the resume. A plain comment, since a doc
// comment on a flattened struct could replace the command's own help.
#[derive(Debug, Args)]
pub(crate) struct Placement {
    /// Resume in this pane, by Rex block ID, instead of the one that recorded
    /// the session.
    #[arg(long, value_name = "BLOCK", value_parser = BlockId::try_new, requires = "session")]
    pub(crate) pane: Option<BlockId>,
    /// Open a new tab, whatever pane recorded the session.
    #[arg(long, conflicts_with = "pane", requires = "session")]
    pub(crate) tab: bool,
    /// Bring a new tab into view.
    #[arg(long, requires = "session", conflicts_with = "all")]
    pub(crate) show: bool,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Target {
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
