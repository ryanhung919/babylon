//! Where an installation's files live: the stable symlinks and the release
//! folders, and pruning the releases no stable symlink names.

use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use super::{
    BABYLON, BINARIES, Options, PREVIOUS, RECOVER_BY_ROLLBACK, RECOVER_BY_UNINSTALL,
    STABLE_SYMLINKS, STATUSLINE,
};
use crate::files;
use crate::statusline_slot::{SavedOriginal, StatuslineSlot};

/// The statusline's stable symlink under `home`, `~/.local/bin/statusline`
/// with the home directory's own path: what a provider that starts a
/// program without a shell, as Codex does, is given to run.
pub fn statusline_symlink(home: &Path) -> PathBuf {
    Layout::new(home).bin.join(STATUSLINE)
}

/// Where everything installed lives, under one home directory.
pub(super) struct Layout {
    /// `~/.local/bin`, the stable symlinks' folder.
    pub(super) bin: PathBuf,
    /// `~/.local/share/babylon`.
    pub(super) share: PathBuf,
    /// `~/.local/share/babylon/releases`.
    pub(super) releases: PathBuf,
    /// `~/.local/state/babylon`, which is also the folder locked.
    pub(super) state: PathBuf,
    /// The copy of Claude's settings kept before each change to them.
    pub(super) settings_backup: PathBuf,
    /// Where the statusline Babylon replaced in Claude Code's settings is
    /// kept, for uninstall to put back.
    pub(super) claude_statusline: SavedOriginal,
    /// The copy of Codex's configuration kept before each change to it.
    pub(super) codex_backup: PathBuf,
    /// Where the statusline selection Babylon replaced in Codex's
    /// configuration is kept, for uninstall to put back.
    pub(super) codex_statusline: SavedOriginal,
    /// The scratch folder of the self-test. It exists only while an install
    /// runs, or after one was killed.
    pub(super) self_test: PathBuf,
}

impl Layout {
    pub(super) fn new(home: &Path) -> Layout {
        let share = home.join(".local/share/babylon");
        let state = home.join(".local/state/babylon");
        Layout {
            bin: home.join(".local/bin"),
            releases: share.join("releases"),
            share,
            settings_backup: state.join("claude-settings.backup.json"),
            claude_statusline: SavedOriginal::at(state.join("claude-statusline.original.json")),
            codex_backup: state.join("codex-config.backup.toml"),
            codex_statusline: SavedOriginal::at(state.join("codex-statusline.original.toml")),
            self_test: state.join("self-test"),
            state,
        }
    }

    /// How an install given `options` treats Claude Code's statusline
    /// slot, and Codex's: the owner's one answer to "may it be replaced",
    /// and where each provider's original is kept.
    pub(super) fn claude_slot(&self, options: Options) -> StatuslineSlot<'_> {
        StatuslineSlot {
            replace: options.replace_statusline,
            saved: &self.claude_statusline,
        }
    }

    pub(super) fn codex_slot(&self, options: Options) -> StatuslineSlot<'_> {
        StatuslineSlot {
            replace: options.replace_statusline,
            saved: &self.codex_statusline,
        }
    }

    /// Where the copy of a project's settings file is kept before
    /// uninstall takes a managed hook entry out of it: one name for each
    /// file, made from a checksum of its path.
    pub(super) fn project_settings_backup(&self, settings: &Path) -> PathBuf {
        let checksum = files::fnv1a64(settings.as_os_str().as_encoded_bytes());
        self.state
            .join(format!("claude-settings.backup.{checksum:016x}.json"))
    }

    /// What one read of the stable symlink `name` found.
    fn link(&self, name: &str) -> Result<Link, String> {
        let link = self.bin.join(name);
        Link::of(fs::read_link(&link), &self.releases)
            .map_err(|error| format!("cannot read {}: {error}", link.display()))
    }

    /// What stands at a stable symlink's path.
    pub(super) fn stable_symlink(&self, name: &str) -> Result<Standing, String> {
        Ok(match self.link(name)? {
            Link::Nothing => Standing::Nothing,
            Link::Ours { .. } => Standing::Ours,
            Link::Foreign => Standing::Foreign,
        })
    }

    /// Refuses when something that is not Babylon's stands where the stable
    /// symlink `name` goes. `outcome` ends the sentence: what was not done.
    pub(super) fn check_not_foreign(&self, name: &str, outcome: &str) -> Result<(), String> {
        if self.stable_symlink(name)? == Standing::Foreign {
            return Err(format!(
                "{} exists and is not Babylon's symlink, so {outcome}",
                self.bin.join(name).display()
            ));
        }
        Ok(())
    }

    /// The path, below the releases folder, that the stable symlink `name`
    /// leads to: `<release>/<binary>` for one install made. `None` when
    /// nothing of Babylon's is at the symlink's path.
    pub(super) fn leads_to(&self, name: &str) -> Result<Option<PathBuf>, String> {
        Ok(match self.link(name)? {
            Link::Ours { below } => Some(below),
            Link::Nothing | Link::Foreign => None,
        })
    }

    /// The release whose `babylon` the stable symlink `name` leads to, for
    /// `babylon` and `babylon-previous`. `None` when the symlink is not
    /// there, is not Babylon's, or does not name a release's `babylon`.
    pub(super) fn release_at(&self, name: &str) -> Result<Option<String>, String> {
        let Some(below) = self.leads_to(name)? else {
            return Ok(None);
        };
        let mut parts = below.iter();
        // Exactly two parts: the release's folder, then the binary.
        let (Some(release), Some(binary), None) = (parts.next(), parts.next(), parts.next()) else {
            return Ok(None);
        };
        Ok((binary == BABYLON)
            .then(|| release.to_str().map(str::to_string))
            .flatten())
    }

    /// The first file missing from the release's folder, if any. A release
    /// is complete when both binaries are there as regular files.
    pub(super) fn missing_from(&self, release: &str) -> Option<PathBuf> {
        BINARIES
            .iter()
            .map(|name| self.releases.join(release).join(name))
            .find(|path| !fs::symlink_metadata(path).is_ok_and(|file| file.is_file()))
    }

    /// The folders, below the releases folder, of the releases the stable
    /// symlinks name at this moment. The caller holds Babylon's lock, so no
    /// symlink moves meanwhile.
    pub(super) fn named_releases(&self) -> Result<Vec<OsString>, String> {
        let mut named = Vec::new();
        for name in STABLE_SYMLINKS {
            // Whatever the symlink names below a release's folder, that
            // folder counts.
            if let Some(below) = self.leads_to(name)? {
                named.extend(below.iter().next().map(|part| part.to_os_string()));
            }
        }
        Ok(named)
    }

    /// Removes every release that no stable symlink names now and none
    /// named when this run began (`named_before`): with one install after
    /// another, everything older than the current and the previous release,
    /// and any folder an install killed part-way left. Returns whether
    /// anything was removed, and a warning for each thing that went wrong;
    /// none of them undoes the install. The caller holds Babylon's lock, so
    /// no symlink moves meanwhile.
    ///
    /// A release this run moved a stable symlink off is left for a later
    /// run. A program that runs `~/.local/bin/babylon` reaches the file in
    /// two steps: it reads the name the symlink holds, then looks that name
    /// up. One that read the old name an instant before the symlink moved
    /// is still on its way to the old release, and install cannot see it.
    /// Were the folder removed now, that program would find nothing, and a
    /// hook that cannot be run blocks the tool call (ADR 0005).
    ///
    /// So a later run removes the folder, at the earliest. That does not
    /// close the gap for good, and nothing can while releases are removed
    /// at all: a program that the operating system holds up between its two
    /// steps until a whole later `babylon install` has run still finds
    /// nothing. It only makes the wait that long.
    fn prune(&self, named_before: &[OsString]) -> Pruned {
        let nothing = |warning: String| Pruned {
            removed: false,
            warnings: vec![warning],
        };
        let mut kept = match self.named_releases() {
            Ok(named) => named,
            // What the symlinks name cannot be told, so no release is safe
            // to remove.
            Err(problem) => return nothing(format!("no older release was removed: {problem}")),
        };
        kept.extend_from_slice(named_before);
        let mut pruned = Pruned {
            removed: false,
            warnings: Vec::new(),
        };
        let entries = match fs::read_dir(&self.releases) {
            Ok(entries) => entries,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return pruned,
            Err(error) => {
                return nothing(format!(
                    "no older release was removed: cannot read {}: {error}",
                    self.releases.display()
                ));
            }
        };
        for entry in entries.flatten() {
            // `file_type` describes a symlink itself, so one is never
            // followed out of the releases folder.
            let is_folder = entry.file_type().is_ok_and(|kind| kind.is_dir());
            if !is_folder || kept.contains(&entry.file_name()) {
                continue;
            }
            match fs::remove_dir_all(entry.path()) {
                Ok(()) => pruned.removed = true,
                Err(error) => pruned.warnings.push(format!(
                    "cannot remove the older release {}: {error}",
                    entry.path().display()
                )),
            }
        }
        pruned
    }

    /// [`Layout::prune`], with its warnings printed. Returns whether
    /// anything was removed.
    pub(super) fn prune_and_warn(&self, named_before: &[OsString]) -> bool {
        let pruned = self.prune(named_before);
        for warning in pruned.warnings {
            eprintln!("babylon: warning: {warning}");
        }
        pruned.removed
    }

    /// The lines install prints after its result: the one command that
    /// recovers from a broken current binary. `release` is the release
    /// that is active.
    pub(super) fn recovery(&self, release: &str) -> String {
        let previous = self.release_at(PREVIOUS).ok().flatten();
        match previous {
            Some(previous) if previous != release && self.missing_from(&previous).is_none() => {
                format!(
                    "if this release breaks your agent's tools, go back to the previous one \
                     with:\n  {RECOVER_BY_ROLLBACK}\n"
                )
            }
            _ => format!(
                "there is no previous release to go back to; if this release breaks your \
                 agent's tools, remove Babylon's managed hook entries with:\n  {RECOVER_BY_UNINSTALL}\nthat \
                 works only while ~/.local/bin/babylon can start; if it cannot, see \"Recovering \
                 from a broken Babylon\" in the README\n"
            ),
        }
    }
}

/// What [`Layout::prune`] did.
struct Pruned {
    removed: bool,
    warnings: Vec<String>,
}

/// What one read of a stable symlink's path found, and for Babylon's own
/// symlink, where it leads. [`Standing`] is this without the path.
///
/// Many callers ask before Babylon's lock is taken, while a `babylon
/// uninstall` that holds it may be removing the symlink. So the path is
/// read once, with the one call that both tells a symlink from anything
/// else and gives its target, and the answer is made from that alone.
/// Looking first and reading after would take a symlink removed in
/// between for something that is not Babylon's, and refuse an install.
#[derive(Debug, PartialEq)]
enum Link {
    Nothing,
    /// A symlink into Babylon's releases folder, to the path `below` it.
    Ours {
        below: PathBuf,
    },
    Foreign,
}

impl Link {
    /// What `read`, the operating system's answer to reading the symlink
    /// at a path, says is there. `releases` is Babylon's releases folder.
    fn of(read: io::Result<PathBuf>, releases: &Path) -> io::Result<Link> {
        match read {
            Ok(target) => Ok(match target.strip_prefix(releases) {
                Ok(below) => Link::Ours {
                    below: below.to_path_buf(),
                },
                Err(_) => Link::Foreign,
            }),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Link::Nothing),
            // The answer for a path that holds a file or a folder: there
            // is something, and it is not a symlink.
            Err(error) if error.kind() == io::ErrorKind::InvalidInput => Ok(Link::Foreign),
            Err(error) => Err(error),
        }
    }
}

/// What is at a stable symlink's path.
#[derive(PartialEq)]
pub(super) enum Standing {
    Nothing,
    /// A symlink into Babylon's releases folder.
    Ours,
    /// Something Babylon did not put there. It is never replaced or
    /// removed.
    Foreign,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Temp;

    /// A stable symlink that an uninstall removes while it is being read
    /// is gone, and nothing stands in an install's way. It is not taken
    /// for something Babylon did not put there, which install refuses to
    /// replace.
    #[test]
    fn a_stable_symlink_removed_while_it_is_read_is_nothing_not_something_foreign() {
        let releases = Path::new("/home/.local/share/babylon/releases");
        let gone = io::Error::from(io::ErrorKind::NotFound);

        assert_eq!(Link::of(Err(gone), releases).expect("read"), Link::Nothing);
    }

    /// Each thing that can stand at a stable symlink's path, as the file
    /// system itself reports it.
    #[test]
    fn what_stands_at_a_stable_symlinks_path_is_told_from_one_read_of_it() {
        let temp = Temp::new();
        let layout = Layout::new(temp.path());
        let release = layout.releases.join("0.1.0-abc");
        fs::create_dir_all(&layout.bin).expect("create the folder");
        let link = |name: &str, target: &Path| {
            std::os::unix::fs::symlink(target, layout.bin.join(name)).expect("make the symlink");
        };
        // The target need not exist: the symlink is Babylon's by where it
        // leads.
        link("ours", &release.join("babylon"));
        link("elsewhere", Path::new("/usr/bin/true"));
        link("nowhere", &temp.join("missing"));
        fs::write(layout.bin.join("file"), "").expect("write");
        fs::create_dir(layout.bin.join("folder")).expect("create the folder");

        let found = |name: &str| layout.link(name).expect("read");
        assert_eq!(
            found("ours"),
            Link::Ours {
                below: PathBuf::from("0.1.0-abc/babylon")
            }
        );
        assert_eq!(found("elsewhere"), Link::Foreign);
        assert_eq!(found("nowhere"), Link::Foreign);
        assert_eq!(found("file"), Link::Foreign);
        assert_eq!(found("folder"), Link::Foreign);
        assert_eq!(found("absent"), Link::Nothing);
        // Something that cannot be read at all is an error, never a guess.
        assert_eq!(
            layout
                .link("file/below")
                .expect_err("a file is not a folder"),
            format!(
                "cannot read {}: Not a directory (os error 20)",
                layout.bin.join("file/below").display()
            )
        );
    }
}
