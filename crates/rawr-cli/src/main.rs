//! Bring Claude Code agents back into their Rex panes after a Rex server
//! restart.
//!
//! Rex keeps a pane's block ID across a server restart, so the block ID is the
//! pane's identity. `record` remembers which Claude sessions ran in a pane, and
//! `rawr --startup` offers them again in that pane after a restart.

mod assets;
mod cli;
mod outcome;
mod present;
mod rex_module;
mod search;
mod show;
mod startup;

use std::env;

use anyhow::{Context, Result};
use cli::{Cli, Command, GoArgs, ResumeArgs, SearchArgs, ShowArgs, SuspendArgs, Target};
use ctl_core::prelude::*;
use ctl_core::{format, shell};
use outcome::Outcome;
use rawr_app as app;
use rawr_core::config::Config;
#[cfg(test)]
use rawr_core::session::Agent;
use rawr_core::setup::{self, Mode};
use rawr_core::{index, session, status as core_status};
use rawr_daemon::{self as daemon, resume, suspend};
use rawr_rex::{Client, Endpoint, go, status};
#[cfg(test)]
use startup::{StartupEnv, in_rex_pane, stand_in_title};
use startup::{init_script, open_app, record, resume_stand_in, startup};

fn main() -> ExitCode {
    App::<Cli>::new("rawr")
        .completion()
        // The script is the whole result, so it prints plain whatever the
        // terminal, as `eval "$(rawr init zsh)"` and
        // `source <(rawr completion zsh)` need.
        .view(|cli| match cli.command {
            Some(Command::Init(_) | Command::Completion(_)) => shell::view(None),
            Some(Command::Status(ref args)) => args.output.view(ColorMode::Auto),
            Some(Command::Resume(ref args)) => args.output.view(ColorMode::Auto),
            Some(Command::Suspend(ref args)) => args.output.view(ColorMode::Auto),
            Some(Command::Go(ref args)) => args.output.view(ColorMode::Auto),
            Some(Command::Search(ref args)) => args.output.view(ColorMode::Auto),
            Some(Command::Show(ref args)) => args.output.view(ColorMode::Auto),
            None | Some(Command::Record | Command::Daemon | Command::Setup { target: _ }) => {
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
            Some(Command::Suspend(args)) => suspend_panes(&args),
            Some(Command::Go(args)) => go_to_pane(&args),
            Some(Command::Search(args)) => search_sessions(&args),
            Some(Command::Show(args)) => show_session(&args),
            Some(Command::Setup {
                target: Target::Claude { dry_run },
            }) => setup_claude(if dry_run { Mode::DryRun } else { Mode::Write }),
            Some(Command::Setup {
                target: Target::Rex { dry_run },
            }) => setup_rex(if dry_run { Mode::DryRun } else { Mode::Write }),
            Some(Command::Init(command)) => init_script(&command),
            Some(Command::Completion(command)) => Ok(Outcome::Completion(command.script("rawr")?)),
        })
}

/// Resumes the session `args` names, or opens this pane's stand-in when it
/// names none.
fn resume_session(args: ResumeArgs) -> Result<Outcome> {
    if args.all {
        return resume_all();
    }
    let Some(session) = args.session else {
        return resume_stand_in();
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

/// Suspends one target pane or every pane idle past `--idle`.
fn suspend_panes(args: &SuspendArgs) -> Result<Outcome> {
    let grace = Config::load()?.suspend.grace;
    let options = suspend::Options {
        busy: if args.wait {
            suspend::BusyPolicy::Wait
        } else {
            suspend::BusyPolicy::Refuse
        },
        draft: if args.force {
            suspend::DraftPolicy::Force
        } else {
            suspend::DraftPolicy::Skip
        },
        mode: if args.dry_run {
            suspend::Mode::DryRun
        } else {
            suspend::Mode::Apply
        },
        grace,
    };
    if let Some(threshold) = args.idle {
        let panes = suspend::idle(threshold, options)?;
        return Ok(Outcome::SuspendedIdle { panes });
    }
    let target = args
        .target
        .as_ref()
        .context("either a target or --idle is required")?;
    let row = suspend::one(target, options)?;
    Ok(Outcome::Suspended(row))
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
    let sessions = core_status::sessions::recorded(&index::state_dir()?)?;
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
    let lua = rex_module::render(&Cli::command(), exe);
    let init = setup::rex_init()?;
    let change = setup::rex(&init, &lua, mode)?;
    Ok(Outcome::RexSetup {
        change,
        module: setup::rex_module(&init).display().to_string(),
        init: init.display().to_string(),
    })
}

#[cfg(test)]
mod tests;
