//! `babylon uninstall`: the managed hook entries and the statusline out
//! first, then the upkeep job, then everything installed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::layout::{Layout, Standing};
use super::{RELEASE_RECORD, STABLE_SYMLINKS, check_settings_location, upkeep_job};
use crate::checkout;
use crate::files::{self, Lock};
use crate::projects::{self, Projects, Roots, SnapshotUse};
use crate::provider::{Provider, Unregistered};
use crate::self_test;
use crate::statusline_slot;
use crate::upkeep::job;

/// Whether anything is left under `home` that uninstall removes.
fn anything_installed(home: &Path, layout: &Layout) -> Result<bool, String> {
    // A provider's statusline alone counts: left behind, the provider would
    // go on running a `statusline` that is gone.
    let mut installed = Provider::ALL
        .into_iter()
        .any(|provider| provider.is_registered(home))
        || fs::symlink_metadata(&layout.share).is_ok()
        || fs::symlink_metadata(checkout::record_path(home)).is_ok()
        || fs::symlink_metadata(projects::snapshot_path(home)).is_ok()
        // The upkeep job file alone counts: an uninstall that could not
        // remove it can be run again once the cause is put right.
        || fs::symlink_metadata(job::file(home)).is_ok();
    for name in STABLE_SYMLINKS {
        installed |= layout.stable_symlink(name)? == Standing::Ours;
    }
    Ok(installed)
}

/// Runs `babylon uninstall` and returns what to print: a line for each
/// project settings file it took a managed hook entry out of, a line for
/// each part of the upkeep job it removed, then the result. With `launchd`,
/// which is the `--launchd` flag, it also makes launchd drop the upkeep
/// job; only then is `launchctl` started (ADR 0019).
pub fn uninstall(home: &Path, launchd: bool) -> Result<String, String> {
    check_settings_location(home)?;
    let layout = Layout::new(home);
    let record = checkout::record_path(home);

    if !anything_installed(home, &layout)? {
        // launchd may still hold a job whose file is gone, until the next
        // login. Asked to, uninstall unloads it even with nothing else left.
        let unloaded = if launchd {
            upkeep_job::unload(home)
        } else {
            String::new()
        };
        let rest = if unloaded.is_empty() {
            "nothing to remove"
        } else {
            "nothing else to remove"
        };
        return Ok(format!("{unloaded}babylon is not installed: {rest}\n"));
    }
    // A project's own settings file that holds a managed hook entry would
    // be left naming a program that is gone, and Claude Code blocks a tool
    // call when an enforcement hook's program is missing (ADR 0005). A
    // handler whose command is exactly the managed one is Babylon's
    // wherever it stands (ADR 0008), so uninstall takes it out of those
    // files too. First it checks that every file can be edited: one that
    // cannot stops uninstall here, before anything is changed. So does
    // Codex's configuration, where it holds Babylon's entries.
    let search = Search::run(home, &layout);
    Provider::Claude.check_unregistrable(home, &layout.claude_statusline)?;
    Provider::Codex.check_unregistrable(home, &layout.codex_statusline)?;
    let elsewhere = Provider::Claude
        .removable_elsewhere(home, &search.folders)
        .map_err(|problem| {
            format!(
                "{problem}; nothing was uninstalled. That file may hold a managed hook entry, and \
             Claude Code blocks tool calls on a hook entry whose program is gone: put the file \
             right or delete it, then run `babylon uninstall` again"
            )
        })?;
    for warning in &search.unsearched {
        eprintln!("babylon: warning: {warning}");
    }

    files::create_folder(&layout.state, 0o700)?;
    let _lock = Lock::take(&layout.state)?;
    // The hook entries go first, the projects' before the user-level ones.
    // If any cannot be removed, the binaries they run stay.
    let mut report = String::new();
    for file in &elsewhere {
        let backup = layout.project_settings_backup(&file.path);
        let rewritten = Provider::Claude
            .unregister_at(&file.path, &backup)
            .map_err(|problem| stopped_after(problem, &report))?;
        // Another program may have taken the entry out since the check.
        if rewritten {
            report.push_str(&format!(
                "removed the managed hook entry from {} ({}); the file as it was is kept at {}\n",
                file.path.display(),
                file.events.join(", "),
                backup.display()
            ));
        }
    }
    // The statusline goes in the same rewrite as the user-level hook
    // entries, so it too is out before the program it runs.
    let unregistered = Provider::Claude
        .unregister(home, &layout.settings_backup, &layout.claude_statusline)
        .map_err(|problem| stopped_after(problem, &report))?;
    report_unregistered(Provider::Claude, home, &unregistered, &mut report);
    unregister_codex(home, &layout, &mut report)?;
    // The hook entries are out, so nothing below can leave a tool call
    // blocked. The upkeep job goes before the stable symlinks: it watches
    // their folder and would start a `babylon` that is on its way out.
    report.push_str(&upkeep_job::remove(home, launchd));
    for name in STABLE_SYMLINKS {
        let link = layout.bin.join(name);
        match layout.stable_symlink(name)? {
            Standing::Ours => removed(&link, fs::remove_file(&link))?,
            Standing::Foreign => eprintln!(
                "babylon: warning: {} is not Babylon's symlink and was left in place",
                link.display()
            ),
            Standing::Nothing => {}
        }
    }
    // The snapshot goes first: alone, it would make the next uninstall look
    // for a checkout that neither the record nor a release still names.
    remove_with_leftovers(&projects::snapshot_path(home))?;
    removed(&layout.share, fs::remove_dir_all(&layout.share))?;
    // What an install killed during its self-test left.
    self_test::clear(&layout.self_test)?;
    remove_with_leftovers(&record)?;
    // A handler that runs Babylon under another spelling is not a managed
    // hook entry, so it stays, naming a program that is gone.
    for provider in Provider::ALL {
        for handler in provider.other_forms(home, &search.folders) {
            eprintln!(
                "babylon: warning: {} has a {} handler that runs Babylon as `{}`, which is \
                 not Babylon's managed hook entry and was left in place; it will fail now that \
                 Babylon is gone, so delete it by hand",
                handler.path.display(),
                handler.event,
                handler.command
            );
        }
    }
    Ok(report + "uninstalled babylon\n")
}

/// Takes Babylon's entries out of Codex's hooks file and configuration and
/// adds what the owner needs to know to `report`. A configuration that
/// cannot be read or parsed is left with a warning, and uninstall goes on.
/// An error, which stops uninstall with the executables still in place, is
/// for a hooks file the entries could not be taken out of, or a
/// configuration that holds Babylon's entries and could not be rewritten,
/// although the check before uninstall's first change found that each
/// could.
fn unregister_codex(home: &Path, layout: &Layout, report: &mut String) -> Result<(), String> {
    // Codex's files next, while the programs they run are still there. The
    // check before the first change found that they can be rewritten, so
    // an error here is rare: a file changed in between. Claude Code's hook
    // entries are out by then, and stay out. The error may be the hooks
    // file's or the configuration's, so what is said of it holds for both.
    let codex = Provider::Codex
        .unregister(home, &layout.codex_backup, &layout.codex_statusline)
        .map_err(|problem| {
            let problem = format!(
                "{problem}; Babylon's hook entries are out of Claude Code's settings, and \
                 everything else is still installed, so whatever of Babylon's is left in \
                 Codex's files still runs. Put that file right and run `babylon uninstall` \
                 again"
            );
            stopped_after(problem, report)
        })?;
    report_unregistered(Provider::Codex, home, &codex, report);
    Ok(())
}

/// Adds to `report` what taking Babylon out of `provider`'s configuration
/// did about the statusline, and prints the warnings it left the owner.
fn report_unregistered(
    provider: Provider,
    home: &Path,
    unregistered: &Unregistered,
    report: &mut String,
) {
    let configuration = provider.configuration_file(home);
    report.push_str(&statusline_slot::uninstall_report(
        &unregistered.statusline,
        &configuration,
    ));
    if let Some(warning) = &unregistered.unsearched {
        eprintln!("babylon: warning: {warning}");
    }
    warn_about_saved_original(&unregistered.original, &configuration);
    if let Some(warning) = &unregistered.foreign_entry {
        eprintln!("babylon: warning: {warning}");
    }
}

/// Prints what the owner needs to know about a saved original that
/// uninstall could not put back or could not remove. `configuration` is
/// the provider's file.
fn warn_about_saved_original(settled: &statusline_slot::Settled, configuration: &Path) {
    for warning in statusline_slot::uninstall_warnings(settled, configuration) {
        eprintln!("babylon: warning: {warning}");
    }
}

/// The error of an uninstall that could not take the hook entries out of
/// a settings file after `report` says it had edited others. The check
/// before the first edit makes this rare: the file changed in between.
fn stopped_after(problem: String, report: &str) -> String {
    if report.is_empty() {
        return problem;
    }
    format!(
        "{problem}\nuninstall stopped there, with Babylon still installed. Before that it:\n\
         {report}run `babylon uninstall` again once that file is put right"
    )
}

/// Where `babylon uninstall` looks for project settings files that hold a
/// managed hook entry.
struct Search {
    /// The folders to look in: Babylon's checkout and every project.
    folders: Vec<PathBuf>,
    /// What could not be searched, one warning each. Uninstall goes on
    /// without it: it is the command that recovers a broken machine, so a
    /// damaged install record or registry must not stop it.
    unsearched: Vec<String>,
}

impl Search {
    /// Finds the folders with what is still readable. The install record
    /// names the checkout; when it cannot be read, each release's own copy
    /// of it does. The checkout's registry says where the projects are;
    /// when it cannot be used, the last-known-good snapshot does (ADR
    /// 0009).
    fn run(home: &Path, layout: &Layout) -> Search {
        // What each provider has to say about its project-level files,
        // each after a `; `. One with nothing to say adds nothing.
        let by_hand: String = Provider::ALL
            .into_iter()
            .filter_map(Provider::by_hand_in_projects)
            .map(|advice| format!("; {advice}"))
            .collect();
        let record = checkout::record_path(home);
        let mut checkouts: Vec<PathBuf> = checkout::recorded_in(&record).into_iter().collect();
        if checkouts.is_empty() {
            let mut releases: Vec<PathBuf> = fs::read_dir(&layout.releases)
                .map(|entries| entries.flatten().map(|entry| entry.path()).collect())
                .unwrap_or_default();
            releases.sort();
            for release in releases {
                if let Some(checkout) = checkout::recorded_in(&release.join(RELEASE_RECORD))
                    && !checkouts.contains(&checkout)
                {
                    checkouts.push(checkout);
                }
            }
        }
        let mut search = Search {
            folders: Vec::new(),
            unsearched: Vec::new(),
        };
        // With no record anywhere, a machine where nothing runs Babylon
        // any more is one a killed uninstall left: it took the projects'
        // entries out before the programs, and has no more to search.
        let runs_babylon = Provider::ALL
            .into_iter()
            .any(|provider| provider.is_registered(home))
            || STABLE_SYMLINKS
                .into_iter()
                .any(|name| !matches!(layout.stable_symlink(name), Ok(Standing::Nothing)))
            || fs::symlink_metadata(projects::snapshot_path(home)).is_ok();
        if checkouts.is_empty() && runs_babylon {
            search.unsearched.push(format!(
                "Babylon's checkout could not be found (there is no usable install record at \
                 {}, and no release holds a copy of one), so no project's settings file was \
                 searched for a managed hook entry{by_hand}",
                record.display()
            ));
        }
        // The identity as written is enough here: a snapshot only adds
        // folders to look in, it decides nothing.
        let installation_id = checkout::recorded_installation_id_in(&record);
        for checkout in checkouts {
            search.folders.push(checkout.clone());
            let roots = Roots {
                checkout: &checkout,
                home,
            };
            match Projects::load(roots, SnapshotUse::for_command(installation_id.as_ref())) {
                Ok(projects) => search
                    .folders
                    .extend(projects.projects.into_iter().map(|project| project.path)),
                Err(problem) => search.unsearched.push(format!(
                    "the projects could not be found ({problem}), so only {} was searched for \
                     settings files that hold a managed hook entry{by_hand}",
                    checkout.display()
                )),
            }
        }
        search
    }
}

/// Removes the file at `path`, which install writes in Babylon's state
/// folder, and what a killed run left beside it: a half-written file, or
/// the file an install's check of the folder made. Nothing writes `path`
/// again after an uninstall, which is what would clear those otherwise.
fn remove_with_leftovers(path: &Path) -> Result<(), String> {
    files::clear_leftovers(path)?;
    removed(path, fs::remove_file(path))
}

/// Turns the result of removing `path` into this module's error. Already
/// gone is fine.
fn removed(path: &Path, result: io::Result<()>) -> Result<(), String> {
    match result {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(format!("cannot remove {}: {error}", path.display())),
    }
}
