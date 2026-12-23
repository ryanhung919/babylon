//! The `project-bootstrap` skill's part in install and uninstall (ADR
//! 0015): the workflow an agent follows to create a project.
//!
//! The skill's text is in the binary, so what is installed never depends on
//! a checkout (ADR 0008). Install writes it to
//! `~/.local/share/babylon/skills/project-bootstrap/`, then links that
//! folder into each skill folder an agent reads. A link is Babylon's only
//! if it points at that folder ([`Layout::skill_link`]); anything else at
//! the skill's name is the owner's and is kept.
//!
//! The text goes in before the links and comes out after them, so a run
//! killed at any moment leaves no link that leads nowhere. Nothing here can
//! fail either command: the hooks are what matters, so every problem is a
//! warning and the command goes on, as with the upkeep job.

use std::fs;
use std::io;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::layout::{Layout, SKILL, Standing};
use crate::files;
use crate::provider::Provider;

/// The skill's one file, and its text.
const FILE: &str = "SKILL.md";
const TEXT: &str = include_str!("../../../../core/skills/project-bootstrap/SKILL.md");

/// The skill folder agents share, below the home directory. A provider
/// that also has one of its own names it: [`Provider::skill_folder`].
const SHARED: &str = ".agents/skills";

/// What install did about the skill.
pub(super) struct Installed {
    /// Whether this run wrote the text or made a link.
    pub(super) changed: bool,
    /// A line for each place that holds something of the owner's under the
    /// skill's name.
    pub(super) report: String,
}

/// Writes the skill and links it into the shared skill folder and into the
/// one of each provider that is installed. The caller holds Babylon's lock.
pub(super) fn write(home: &Path, layout: &Layout) -> Installed {
    let mut installed = Installed {
        changed: false,
        report: String::new(),
    };
    match write_text(&layout.skill) {
        Ok(written) => installed.changed = written,
        Err(problem) => {
            warn(&format!("installed: {problem}"));
            return installed;
        }
    }
    for link in links(home, |provider| provider.is_installed(home)) {
        match make_link(layout, &link) {
            Ok(Made::New) => installed.changed = true,
            Ok(Made::Before) => {}
            Ok(Made::Kept) => installed.report.push_str(&format!(
                "left {} as it is, because it is not Babylon's; the {SKILL} skill was not \
                 linked there\n",
                link.display()
            )),
            Err(problem) => warn(&format!("linked at {}: {problem}", link.display())),
        }
    }
    installed
}

/// Warns that the skill was not `what`: installed, or linked somewhere.
fn warn(what: &str) {
    eprintln!(
        "babylon: warning: the {SKILL} skill was not {what}. The hooks are registered and work \
         without it; put that right and install again"
    );
}

/// Makes `folder` hold the skill's text. Returns whether it was written.
fn write_text(folder: &Path) -> Result<bool, String> {
    files::create_folder(folder, 0o755)?;
    // Never through a symlink: the text would land in what it leads to,
    // such as a checkout.
    if !fs::symlink_metadata(folder).is_ok_and(|found| found.is_dir()) {
        return Err(format!("{} is not a folder of Babylon's", folder.display()));
    }
    files::put(&folder.join(FILE), TEXT.as_bytes(), 0o644)
}

/// Where the skill's links go: the shared skill folder, then the one of
/// each provider `of` picks that has one of its own.
fn links(home: &Path, of: impl Fn(Provider) -> bool) -> Vec<PathBuf> {
    let own = Provider::ALL
        .into_iter()
        .filter(|provider| of(*provider))
        .filter_map(|provider| provider.skill_folder(home));
    std::iter::once(home.join(SHARED))
        .chain(own)
        .map(|folder| folder.join(SKILL))
        .collect()
}

/// What [`make_link`] found or did.
enum Made {
    /// It made the link.
    New,
    /// Babylon's link was there already.
    Before,
    /// Something of the owner's is there, and was kept.
    Kept,
}

/// Makes `link` lead to the skill, unless something is there. The link is
/// made in its place, not beside it and renamed: the operating system makes
/// a symlink in one step, and refuses when anything is at its name, also
/// something put there a moment ago, which a rename would replace.
fn make_link(layout: &Layout, link: &Path) -> Result<Made, String> {
    if let Some(folder) = link.parent() {
        files::create_folder(folder, 0o755)?;
    }
    match layout.skill_link(link)? {
        Standing::Ours => return Ok(Made::Before),
        Standing::Foreign => return Ok(Made::Kept),
        Standing::Nothing => {}
    }
    match symlink(&layout.skill, link) {
        Ok(()) => Ok(Made::New),
        Err(error) if error.kind() == io::ErrorKind::AlreadyExists => Ok(Made::Kept),
        Err(error) => Err(error.to_string()),
    }
}

/// Whether a link of Babylon's to the skill is anywhere install may have
/// put one: left alone by a killed uninstall, it is still to be removed.
pub(super) fn is_linked(home: &Path, layout: &Layout) -> bool {
    links(home, |_| true)
        .iter()
        .any(|link| matches!(layout.skill_link(link), Ok(Standing::Ours)))
}

/// Removes every link of Babylon's to the skill, also one of a provider
/// that is no longer installed. The skill's folder is the caller's to
/// remove, after this, with everything else in Babylon's share folder.
pub(super) fn unlink(home: &Path, layout: &Layout) {
    for link in links(home, |_| true) {
        // What cannot be read is not known to be Babylon's, and is left.
        if !matches!(layout.skill_link(&link), Ok(Standing::Ours)) {
            continue;
        }
        match fs::remove_file(&link) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => eprintln!(
                "babylon: warning: the link {} was not removed: {error}; delete it by hand or \
                 run `babylon uninstall` again",
                link.display()
            ),
            _ => {}
        }
    }
}
