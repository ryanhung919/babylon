//! `babylon install` and `babylon uninstall` (ADR 0008).
//!
//! Install puts a build of Babylon where Claude Code's hooks can rely on
//! it, outside any checkout, and registers the hooks:
//!
//! ```text
//! ~/.local/share/babylon/releases/<release>/babylon      the binaries of one build
//! ~/.local/share/babylon/releases/<release>/statusline
//! ~/.local/bin/babylon      -> the release's babylon      the stable symlinks
//! ~/.local/bin/statusline   -> the release's statusline
//! ~/.local/state/babylon/install.toml                     the install record
//! ~/.local/state/babylon/registry-snapshot.toml           the last-known-good registry
//! ~/.local/state/babylon/claude-settings.backup.json      the settings before the last change
//! ~/.claude/settings.json                                 gains the managed hook entries
//! ```
//!
//! These places are fixed under the home directory; no environment variable
//! moves them. When `CLAUDE_CONFIG_DIR` says Claude Code keeps its settings
//! somewhere else, both commands refuse instead of following it. A
//! release's name is the version plus a fingerprint of its binaries, so
//! installing the same build twice finds everything in place and writes
//! nothing, while a new build gets a new folder and never overwrites the
//! one in use.
//!
//! The order matters. Install registers the hooks last, when the binary and
//! the install record they need are in place. Uninstall removes the hook
//! entries first, and stops if it cannot: a hook entry naming a binary that
//! is gone would block every tool call (ADR 0005). For the same reason it
//! removes nothing while a project's own settings still register the hook.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::checkout;
use crate::claude::settings;
use crate::files::{self, Lock};
use crate::projects::{self, FirstSnapshot, Projects, SnapshotUse};

/// The binaries of a release, which are also the stable symlinks' names.
const BINARIES: [&str; 2] = ["babylon", "statusline"];

/// The environment variable that makes Claude Code keep its settings in a
/// folder other than `~/.claude`.
const CLAUDE_CONFIG_DIR: &str = "CLAUDE_CONFIG_DIR";

/// Refuses to run while Claude Code is told to read its settings from
/// another folder. Babylon manages `~/.claude/settings.json` only (ADR
/// 0008). It does not follow the variable, and editing the usual file
/// would register hooks Claude Code never sees. The variable is read for
/// this refusal and nothing else.
fn check_settings_location(home: &Path) -> Result<(), String> {
    if std::env::var_os(CLAUDE_CONFIG_DIR).is_none() {
        return Ok(());
    }
    Err(format!(
        "{CLAUDE_CONFIG_DIR} is set, so Claude Code reads its settings from that folder and not \
         from {}, which is the only settings file Babylon manages; nothing was changed. Run \
         this command without {CLAUDE_CONFIG_DIR}",
        settings::user_settings(home).display()
    ))
}

/// Where everything installed lives, under one home directory.
struct Layout {
    /// `~/.local/bin`, the stable symlinks' folder.
    bin: PathBuf,
    /// `~/.local/share/babylon`.
    share: PathBuf,
    /// `~/.local/share/babylon/releases`.
    releases: PathBuf,
    /// `~/.local/state/babylon`, which is also the folder locked.
    state: PathBuf,
    /// The copy of Claude's settings kept before each change to them.
    settings_backup: PathBuf,
}

impl Layout {
    fn new(home: &Path) -> Layout {
        let share = home.join(".local/share/babylon");
        let state = home.join(".local/state/babylon");
        Layout {
            bin: home.join(".local/bin"),
            releases: share.join("releases"),
            share,
            settings_backup: state.join("claude-settings.backup.json"),
            state,
        }
    }

    /// What stands at a stable symlink's path.
    fn stable_symlink(&self, name: &str) -> Result<Standing, String> {
        let link = self.bin.join(name);
        match fs::symlink_metadata(&link) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Standing::Nothing),
            Err(error) => Err(format!("cannot read {}: {error}", link.display())),
            Ok(metadata) => {
                // Babylon's own is a symlink into the releases folder.
                let ours = metadata.is_symlink()
                    && fs::read_link(&link).is_ok_and(|target| target.starts_with(&self.releases));
                Ok(if ours {
                    Standing::Ours
                } else {
                    Standing::Foreign
                })
            }
        }
    }
}

/// What is at a stable symlink's path.
#[derive(PartialEq)]
enum Standing {
    Nothing,
    /// A symlink into Babylon's releases folder.
    Ours,
    /// Something Babylon did not put there. It is never replaced or
    /// removed.
    Foreign,
}

/// The build `babylon install` was run from.
struct Build {
    /// Each binary's name and bytes, in the order of [`BINARIES`].
    binaries: Vec<(&'static str, Vec<u8>)>,
    /// The canonical checkout: the main checkout of the repository the
    /// build is in, even when it was built in a linked worktree.
    checkout: PathBuf,
}

impl Build {
    /// Install installs the very program that is running, and the
    /// `statusline` built beside it. The running code and the installed
    /// code are then one build, and its version is the one recorded.
    fn locate() -> Result<Build, String> {
        let program = std::env::current_exe()
            .and_then(fs::canonicalize)
            .map_err(|error| format!("cannot find the running babylon program: {error}"))?;
        let folder = program.parent().unwrap_or(Path::new("/"));
        let not_a_build = || {
            format!(
                "`babylon install` installs the build it is run from, and {} is not a build \
                 inside a Babylon checkout; build Babylon in its checkout and run the built \
                 `babylon install` there",
                program.display()
            )
        };
        if program.file_name().is_none_or(|name| name != BINARIES[0]) {
            return Err(not_a_build());
        }
        let checkout = projects::main_checkout_of(folder).ok_or_else(not_a_build)?;
        let mut binaries = Vec::new();
        for name in BINARIES {
            let path = folder.join(name);
            let bytes = files::read(&path)?.ok_or_else(|| {
                format!(
                    "the build is incomplete: there is no {}; build both binaries first",
                    path.display()
                )
            })?;
            binaries.push((name, bytes));
        }
        Ok(Build { binaries, checkout })
    }

    /// The release's name: the version, then a fingerprint of the binaries.
    /// The same binaries always give the same name.
    fn release(&self) -> String {
        // FNV-1a, a short and well-known hash. It only needs to tell
        // builds apart, not resist tampering.
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut feed = |bytes: &[u8]| {
            for byte in bytes {
                hash ^= u64::from(*byte);
                hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            }
        };
        for (name, bytes) in &self.binaries {
            feed(name.as_bytes());
            feed(&(bytes.len() as u64).to_le_bytes());
            feed(bytes);
        }
        format!("{}-{hash:016x}", env!("CARGO_PKG_VERSION"))
    }
}

/// Runs `babylon install` and returns the line to print.
pub fn install(home: &Path) -> Result<String, String> {
    let layout = Layout::new(home);
    let version = env!("CARGO_PKG_VERSION");

    // First, everything that can refuse, with nothing changed yet.
    check_settings_location(home)?;
    let build = Build::locate()?;
    let release = build.release();
    // The hooks read the registry from this checkout. If it cannot be read
    // now, enforcement hooks could fail closed the moment they are
    // registered: a snapshot belongs to the release that wrote it, so after
    // an upgrade or a rollback the one in place cannot stand in (ADR 0009).
    // Only a re-install of the same release could fall back on it, and
    // install refuses an unusable registry either way. The registry is read
    // again once the lock is held, and what is live then becomes the
    // release's first snapshot (`FirstSnapshot::write`).
    let snapshot = FirstSnapshot::prepare(&build.checkout, home, &release).map_err(|problem| {
        format!(
            "{} cannot serve as Babylon's checkout: {problem}",
            build.checkout.display()
        )
    })?;
    for name in BINARIES {
        if layout.stable_symlink(name)? == Standing::Foreign {
            return Err(format!(
                "{} exists and is not Babylon's symlink, so nothing was installed; move it \
                 away and run the command again",
                layout.bin.join(name).display()
            ));
        }
    }
    settings::check_registrable(home)?;
    let record = checkout::record_text(&build.checkout, &release, version)?;

    // Then the changes, one Babylon command at a time.
    files::create_folder(&layout.state, 0o700)?;
    let _lock = Lock::take(&layout.state)?;
    let folder = layout.releases.join(&release);
    files::create_folder(&folder, 0o755)?;
    files::create_folder(&layout.bin, 0o755)?;
    let mut changed = false;
    for (name, bytes) in &build.binaries {
        changed |= files::put(&folder.join(name), bytes, 0o755)?;
    }
    // Activation: each stable symlink moves to the new release in one
    // atomic step, so it always names a complete binary.
    for name in BINARIES {
        if layout.stable_symlink(name)? == Standing::Foreign {
            return Err(format!(
                "{} is not Babylon's symlink, so it was not replaced",
                layout.bin.join(name).display()
            ));
        }
        changed |= files::point_symlink(&layout.bin.join(name), &folder.join(name))?;
    }
    changed |= snapshot.write()?;
    changed |= files::put(&checkout::record_path(home), record.as_bytes(), 0o644)?;
    // Last, the hook entries: what they run is now in place.
    let registered = settings::register(home, &layout.settings_backup)?;
    changed |= registered.rewritten;

    let user = settings::user_settings(home);
    if registered.duplicates > 0 {
        eprintln!(
            "babylon: warning: {} registered Babylon's hook more than once; \
             {} surplus registration(s) removed",
            user.display(),
            registered.duplicates
        );
    }
    for elsewhere in settings::registered_elsewhere(home, &project_folders(&build.checkout, home)) {
        eprintln!(
            "babylon: warning: duplicate registration: {} also registers Babylon's hook \
             ({}), which {} already does; remove it from {}",
            elsewhere.path.display(),
            elsewhere.events.join(", "),
            user.display(),
            elsewhere.path.display()
        );
    }
    Ok(if changed {
        format!("installed babylon {version} as release {release}\n")
    } else {
        format!("babylon {version} is already installed as release {release}: nothing changed\n")
    })
}

/// Runs `babylon uninstall` and returns the line to print.
pub fn uninstall(home: &Path) -> Result<String, String> {
    check_settings_location(home)?;
    let layout = Layout::new(home);
    let user = settings::user_settings(home);
    let record = checkout::record_path(home);

    let mut installed = !settings::registered_events(&user).is_empty()
        || fs::symlink_metadata(&layout.share).is_ok()
        || fs::symlink_metadata(&record).is_ok()
        || fs::symlink_metadata(projects::snapshot_path(home)).is_ok();
    for name in BINARIES {
        installed |= layout.stable_symlink(name)? == Standing::Ours;
    }
    if !installed {
        return Ok("babylon is not installed: nothing to remove\n".to_string());
    }
    // Another settings file that registers the hook would be left naming a
    // program that is gone, and Claude Code blocks a tool call when an
    // enforcement hook's program is missing (ADR 0005). Babylon edits only
    // the user-level file, so it stops here, before anything is changed.
    // The install record names the checkout that says where the projects
    // are; when it is unreadable there is nowhere to look.
    let folders = checkout::locate_installed(home)
        .map(|checkout| project_folders(&checkout, home))
        .unwrap_or_default();
    let elsewhere = settings::registered_elsewhere(home, &folders);
    if !elsewhere.is_empty() {
        let mut problem = "nothing was uninstalled, because these settings files still register \
                           Babylon's hook, and Claude Code blocks tool calls on a hook entry \
                           whose program is gone:\n"
            .to_string();
        for file in &elsewhere {
            problem.push_str(&format!(
                "  {} ({})\n",
                file.path.display(),
                file.events.join(", ")
            ));
        }
        problem.push_str("remove the entry from each, then run `babylon uninstall` again");
        return Err(problem);
    }

    files::create_folder(&layout.state, 0o700)?;
    let _lock = Lock::take(&layout.state)?;
    // The hook entries go first. If they cannot be removed, the binaries
    // they run stay.
    settings::unregister(home, &layout.settings_backup)?;
    for name in BINARIES {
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
    removed(&record, fs::remove_file(&record))?;
    let snapshot = projects::snapshot_path(home);
    removed(&snapshot, fs::remove_file(&snapshot))?;
    Ok("uninstalled babylon\n".to_string())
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

/// The folders whose own Claude settings could register Babylon's hook a
/// second time: the checkout and every project. Best effort: with an
/// unreadable registry only the checkout is looked at.
fn project_folders(checkout: &Path, home: &Path) -> Vec<PathBuf> {
    let mut folders = vec![checkout.to_path_buf()];
    if let Ok(projects) = Projects::load(checkout, home, SnapshotUse::LiveOnly) {
        folders.extend(projects.projects.into_iter().map(|project| project.path));
    }
    folders
}
