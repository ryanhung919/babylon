//! `babylon uninstall`: the managed hook entries out first, then everything
//! installed.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::layout::{Layout, Standing};
use super::{RELEASE_RECORD, STABLE_SYMLINKS, check_settings_location};
use crate::checkout;
use crate::claude::settings;
use crate::files::{self, Lock};
use crate::projects::{self, Projects, Roots, SnapshotUse};
use crate::self_test;

/// Runs `babylon uninstall` and returns what to print: a line for each
/// project settings file it took a managed hook entry out of, then the
/// result.
pub fn uninstall(home: &Path) -> Result<String, String> {
    check_settings_location(home)?;
    let layout = Layout::new(home);
    let user = settings::user_settings(home);
    let record = checkout::record_path(home);

    let mut installed = !settings::registered_events(&user).is_empty()
        || fs::symlink_metadata(&layout.share).is_ok()
        || fs::symlink_metadata(&record).is_ok()
        || fs::symlink_metadata(projects::snapshot_path(home)).is_ok();
    for name in STABLE_SYMLINKS {
        installed |= layout.stable_symlink(name)? == Standing::Ours;
    }
    if !installed {
        return Ok("babylon is not installed: nothing to remove\n".to_string());
    }
    // A project's own settings file that holds a managed hook entry would
    // be left naming a program that is gone, and Claude Code blocks a tool
    // call when an enforcement hook's program is missing (ADR 0005). A
    // handler whose command is exactly the managed one is Babylon's
    // wherever it stands (ADR 0008), so uninstall takes it out of those
    // files too. First it checks that every file can be edited: one that
    // cannot stops uninstall here, before anything is changed.
    let search = Search::run(home, &layout);
    settings::check_unregistrable(home)?;
    let elsewhere = settings::removable_elsewhere(home, &search.folders).map_err(|problem| {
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
        let outcome = settings::unregister_at(&file.path, &backup)
            .map_err(|problem| stopped_after(problem, &report))?;
        // Another program may have taken the entry out since the check.
        if outcome.rewritten {
            report.push_str(&format!(
                "removed the managed hook entry from {} ({}); the file as it was is kept at {}\n",
                file.path.display(),
                file.events.join(", "),
                backup.display()
            ));
        }
    }
    settings::unregister(home, &layout.settings_backup)
        .map_err(|problem| stopped_after(problem, &report))?;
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
    removed(&layout.share, fs::remove_dir_all(&layout.share))?;
    // What an install killed during its self-test left.
    self_test::clear(&layout.self_test)?;
    removed(&record, fs::remove_file(&record))?;
    let snapshot = projects::snapshot_path(home);
    removed(&snapshot, fs::remove_file(&snapshot))?;
    // A handler that runs Babylon under another spelling is not a managed
    // hook entry, so it stays, naming a program that is gone.
    for handler in settings::other_forms(home, &search.folders) {
        eprintln!(
            "babylon: warning: {} has a {} handler that runs Babylon as `{}`, which is not \
             Babylon's managed hook entry and was left in place; it will fail now that Babylon \
             is gone, so delete it by hand",
            handler.path.display(),
            handler.event,
            handler.command
        );
    }
    Ok(report + "uninstalled babylon\n")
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
        let by_hand = format!(
            "if a project's .claude/settings.json or .claude/settings.local.json runs `{}`, \
             remove that entry by hand",
            settings::MANAGED_COMMAND
        );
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
        if checkouts.is_empty() {
            search.unsearched.push(format!(
                "Babylon's checkout could not be found (there is no usable install record at \
                 {}, and no release holds a copy of one), so no project's settings file was \
                 searched for a managed hook entry; {by_hand}",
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
                     settings files that hold a managed hook entry; {by_hand}",
                    checkout.display()
                )),
            }
        }
        search
    }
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
