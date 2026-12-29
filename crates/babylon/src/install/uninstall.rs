//! `babylon uninstall`: the managed hook entries and the statusline out
//! first, then the upkeep job, then everything installed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::layout::{Layout, Standing};
use super::{RELEASE_RECORD, STABLE_SYMLINKS, check_settings_location, skill, upkeep_job};
use crate::checkout;
use crate::files::{self, Lock};
use crate::projects::{self, Projects, Roots, SnapshotUse};
use crate::provider::{Provider, Unregistered};
use crate::resolver::Store;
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
        || fs::symlink_metadata(job::file(home)).is_ok()
        || skill::is_linked(home, layout);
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
    // be left naming a program that is gone, and a provider blocks a tool
    // call when an enforcement hook's program is missing (ADR 0005). A
    // handler whose command is exactly the managed one is Babylon's
    // wherever it stands (ADR 0008), so uninstall takes it out of those
    // files too. First it checks that every file can be edited, each
    // provider's user-level ones and then the projects': one that cannot
    // stops uninstall here, before anything is changed.
    let search = Search::run(home, &layout);
    // Also for a provider that is not installed: its saved statusline may
    // be left from when it was.
    for provider in Provider::ALL {
        provider.check_unregistrable(home, &layout.saved_statusline(provider))?;
    }
    let mut elsewhere = Vec::new();
    for provider in Provider::ALL {
        let files = provider
            .removable_elsewhere(home, &search.folders)
            .map_err(|problem| {
                format!(
                    "{problem}; nothing was uninstalled. That file may hold a managed hook \
                     entry, and {} blocks tool calls on a hook entry whose program is gone: put \
                     the file right or delete it, then run `babylon uninstall` again",
                    provider.title()
                )
            })?;
        elsewhere.extend(files.into_iter().map(|file| (provider, file)));
    }
    for warning in &search.unsearched {
        eprintln!("babylon: warning: {warning}");
    }

    files::create_folder(&layout.state, 0o700)?;
    let _lock = Lock::take(&layout.state)?;
    // The hook entries go first, the projects' before the user-level ones.
    // If any cannot be removed, the binaries they run stay.
    let mut report = String::new();
    for (provider, file) in &elsewhere {
        let backup = layout.project_settings_backup(*provider, &file.path);
        let rewritten = provider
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
    // Then each provider's user-level files, while the programs they run
    // are still there. The statusline goes in the same rewrite as the hook
    // entries, so it too is out before the program it runs. Every provider
    // is asked, one that is not installed too: unregistering settles a
    // statusline saved when it was. A configuration that cannot be read or
    // parsed may be left with a warning, and uninstall goes on. An error
    // stops uninstall with the executables still in place.
    let mut unregistered_from = Vec::new();
    for provider in Provider::ALL {
        let unregistered = provider
            .unregister(
                home,
                &layout.configuration_backup(provider),
                &layout.saved_statusline(provider),
            )
            .map_err(|problem| {
                stopped_after(after_others(problem, provider, &unregistered_from), &report)
            })?;
        report_unregistered(provider, home, &unregistered, &mut report);
        unregistered_from.push(provider);
    }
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
    // Before the folder they lead to, which goes with the share folder.
    skill::unlink(home, &layout);
    // The snapshot goes first: alone, it would make the next uninstall look
    // for a checkout that neither the record nor a release still names.
    remove_with_leftovers(&projects::snapshot_path(home))?;
    removed(&layout.share, fs::remove_dir_all(&layout.share))?;
    // What an install killed during its self-test left.
    self_test::clear(&layout.self_test)?;
    remove_with_leftovers(&record)?;
    // Every agent's state, once the record is gone and no hook writes any.
    // A hook still running may be writing its last: what is left then holds
    // nothing an installation would trust, so it stops nothing.
    let _ = fs::remove_dir_all(Store::new(home).folder());
    warn_about_other_forms(home, &search.folders);
    Ok(report + "uninstalled babylon\n")
}

/// Warns about each handler that runs Babylon under another spelling, in
/// the providers' user-level files and those in `folders`. It is not a
/// managed hook entry, so it stays, naming a program that is gone.
fn warn_about_other_forms(home: &Path, folders: &[PathBuf]) {
    for provider in Provider::ALL {
        for handler in provider.other_forms(home, folders) {
            let consequence = if handler.blocks_tool_calls {
                format!(
                    ", and its `onFailure` is `block`, so every tool call {} runs it for is \
                     blocked until you delete it by hand",
                    provider.title()
                )
            } else {
                ", so delete it by hand".to_string()
            };
            eprintln!(
                "babylon: warning: {} has a {} handler that runs Babylon as `{}`, which is \
                 not Babylon's managed hook entry and was left in place; it will fail now that \
                 Babylon is gone{consequence}",
                handler.path.display(),
                handler.event,
                handler.command
            );
        }
    }
}

/// The error of an uninstall that could not take Babylon out of
/// `provider`'s user-level files, although the check before its first
/// change found that it could: a file changed in between. `earlier` are
/// the providers Babylon was taken out of before it, which stay as they
/// are now. With none, `problem` says everything. The error may be about
/// any file the provider keeps, so what is added holds for each.
fn after_others(problem: String, provider: Provider, earlier: &[Provider]) -> String {
    if earlier.is_empty() {
        return problem;
    }
    let out_of: Vec<String> = earlier
        .iter()
        .map(|earlier| earlier.configuration_title())
        .collect();
    format!(
        "{problem}; Babylon's hook entries are out of {}, and everything else is still \
         installed, so whatever of Babylon's is left in {} still runs. Put that file right and \
         run `babylon uninstall` again",
        out_of.join(" and "),
        provider.configuration_title()
    )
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

#[cfg(test)]
mod tests {
    use super::*;

    /// The first provider's failure is the provider's own words: nothing
    /// was taken out of another provider before it.
    #[test]
    fn the_first_providers_failure_is_reported_as_the_provider_worded_it() {
        assert_eq!(
            after_others("cannot change it".to_string(), Provider::Claude, &[]),
            "cannot change it"
        );
        assert_eq!(
            after_others("cannot change it".to_string(), Provider::Codex, &[]),
            "cannot change it"
        );
    }

    /// A later provider's failure says which providers Babylon is already
    /// out of, and that what is left in this one still runs. Each expected
    /// message is written by hand.
    #[test]
    fn a_later_providers_failure_says_which_providers_babylon_is_already_out_of() {
        assert_eq!(
            after_others(
                "cannot change it".to_string(),
                Provider::Codex,
                &[Provider::Claude]
            ),
            "cannot change it; Babylon's hook entries are out of Claude Code's settings, and \
             everything else is still installed, so whatever of Babylon's is left in Codex's \
             files still runs. Put that file right and run `babylon uninstall` again"
        );
        // Neither provider is special: the same holds the other way round,
        // and after more than one.
        assert_eq!(
            after_others(
                "cannot change it".to_string(),
                Provider::Claude,
                &[Provider::Codex]
            ),
            "cannot change it; Babylon's hook entries are out of Codex's files, and everything \
             else is still installed, so whatever of Babylon's is left in Claude Code's settings \
             still runs. Put that file right and run `babylon uninstall` again"
        );
        assert_eq!(
            after_others(
                "cannot change it".to_string(),
                Provider::Codex,
                &[Provider::Claude, Provider::Codex]
            ),
            "cannot change it; Babylon's hook entries are out of Claude Code's settings and \
             Codex's files, and everything else is still installed, so whatever of Babylon's is \
             left in Codex's files still runs. Put that file right and run `babylon uninstall` \
             again"
        );
    }
}
