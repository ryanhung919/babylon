//! Finding the canonical Babylon checkout, whose `config/` holds the registry
//! (ADR 0009).
//!
//! The install record, written by `babylon install`, names it. Before Babylon
//! is installed, a development override can name one instead. The caller
//! decides whether the override is allowed: commands an agent runs pass it
//! in, hooks never do.

use std::fmt;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use babylon_shared::{Longer, Worktree, read_small_file};
use serde::Deserialize;

use crate::toml_problem;

/// The install record's path inside the home directory. Fixed: no
/// environment variable moves it.
const INSTALL_RECORD: &str = ".local/state/babylon/install.toml";

/// The environment variable that names a development checkout.
pub const DEV_OVERRIDE: &str = "BABYLON_ROOT";

/// The part of the install record this module reads. The version belongs to
/// `install` and is ignored here.
#[derive(Deserialize)]
struct InstallRecord {
    checkout: PathBuf,
    /// The installation identity. `#[serde(default)]` lets a record without
    /// it still name the checkout; it then tags no snapshot.
    #[serde(default)]
    installation_id: Option<InstallationId>,
    /// The commit the active release was built from. A record written
    /// before Babylon recorded it has none.
    #[serde(default)]
    commit: Option<String>,
    /// The release a rollback moved away from, until an install succeeds.
    #[serde(default)]
    rolled_back_from: Option<String>,
}

/// Where the active release came from, as the install record keeps it
/// beside the checkout, the identity and the version.
#[derive(Default)]
pub struct Provenance {
    /// The commit `HEAD` named in the worktree the release was built in,
    /// when it could be read. A build of a worktree with uncommitted
    /// changes is recorded under that same commit: telling a changed
    /// worktree from a clean one needs git itself, and install starts no
    /// git program.
    pub commit: Option<String>,
    /// Set by a rollback: the release it moved away from. An install
    /// leaves it out, which clears it.
    pub rolled_back_from: Option<String>,
}

/// The canonical checkout, and the installation identity when it came from
/// the install record.
pub struct Located {
    pub checkout: PathBuf,
    /// The installation identity this program may trust state under: the
    /// install record's, when the running program belongs to the release
    /// that identity names (see [`trusted`]). `None` otherwise, and for the
    /// development override, which no installation stands behind. With
    /// `None`, state tagged with an identity, such as the registry
    /// snapshot, is neither read nor written (ADR 0009).
    pub installation_id: Option<InstallationId>,
    /// The installation identity exactly as the install record gives it,
    /// trusted or not.
    pub recorded_installation_id: Option<InstallationId>,
    /// The commit and rollback the install record keeps; empty for the
    /// development override.
    pub provenance: Provenance,
}

/// The installation identity of one activation: the release made active,
/// a dot, and a nonce (a number used once) as sixteen hexadecimal digits.
///
/// `babylon install` and `babylon rollback` write a new one each time they
/// change which release is active. State kept between runs is tagged with
/// it, so state written before an activation never fits the identity
/// written by that activation, even when the same release becomes active
/// again later.
///
/// One read from an install record is kept exactly as written there, which
/// need not have that shape: a record written before activations had a
/// nonce holds a release's bare name. [`InstallationId::release`] tells.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(transparent)]
pub struct InstallationId(String);

impl InstallationId {
    /// The identity of an activation of `release`.
    pub fn new(release: &str, nonce: u64) -> InstallationId {
        InstallationId(format!("{release}.{nonce:016x}"))
    }

    /// A release's bare name standing where an identity goes, as a
    /// release's own copy of the install record and the self-test's
    /// made-up record hold it. It names no activation: it is not of the
    /// shape [`InstallationId::new`] makes, so no state is trusted under it.
    pub fn bare(release: &str) -> InstallationId {
        InstallationId(release.to_string())
    }

    /// The release this identity names, or `None` when it is not of the
    /// shape [`InstallationId::new`] makes.
    pub fn release(&self) -> Option<&str> {
        let (release, nonce) = self.0.rsplit_once('.')?;
        let sixteen_hex_digits = nonce.len() == 16
            && nonce
                .bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
        (sixteen_hex_digits && !release.is_empty()).then_some(release)
    }

    /// Whether this identity names `release`.
    pub fn is_of(&self, release: &str) -> bool {
        self.release() == Some(release)
    }

    /// The identity as text, as the install record and the registry
    /// snapshot write it.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for InstallationId {
    fn fmt(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// An identity as an install record could hold it, for tests.
#[cfg(test)]
impl From<&str> for InstallationId {
    fn from(text: &str) -> InstallationId {
        InstallationId(text.to_string())
    }
}

/// How many symlinks [`running_release`] follows from the program's path.
/// Babylon's stable symlink leads straight to the release's file: one.
const PROGRAM_SYMLINK_LIMIT: usize = 8;

/// The release the running program belongs to: the name of the folder its
/// file is in, once the symlinks at the program's own path are followed.
/// For a hook run through the stable symlink `~/.local/bin/babylon` that
/// is the release folder the symlink leads into. `None` when the program's
/// path cannot be found or the symlinks do not end.
///
/// This runs in every hook, so it does the least that answers the
/// question: it reads the symlink at the path (one lookup when there is
/// one, one more to see there is no other) and starts no other program.
/// Symlinks in the folders above the file are not resolved; they do not
/// change the name of the folder the file is in.
///
/// An accepted race: the stable symlink is read when this runs, not when
/// the program was started. A hook started under release A that gets here
/// after an install of B has moved the symlink and rewritten the record
/// finds B, and trusts B's identity. Two kinds of state are tagged with an
/// identity, and it is harmless for both, for different reasons. The
/// registry snapshot is registry text this program validates again before
/// using it. An agent's state (ADR 0006) cannot be checked that way: A may
/// read B's, or write its own under B's identity, which B then trusts until
/// the agent's epoch ends. What keeps that harmless is the state's schema
/// number, which each release writes and requires as its own, and which
/// goes up whenever two releases would not mean the same by a state.
pub fn running_release() -> Option<String> {
    let mut program = std::env::current_exe().ok()?;
    for _ in 0..PROGRAM_SYMLINK_LIMIT {
        // `read_link` fails on anything that is not a symlink: the file.
        let Ok(target) = fs::read_link(&program) else {
            return program.parent()?.file_name()?.to_str().map(str::to_string);
        };
        // A relative target is relative to the symlink's folder; `join`
        // keeps an absolute one as it is.
        program = program.parent()?.join(target);
    }
    None
}

/// The recorded installation identity, if the program that is running may
/// trust state tagged with it: only when `running`, the release the program
/// belongs to, is the release the identity names.
///
/// The install record alone does not say which program reads it. An install
/// or rollback killed between moving the stable symlinks and rewriting the
/// record leaves the new release running under the old record; without this
/// check it would take the old release's state for its own.
fn trusted(recorded: Option<&InstallationId>, running: Option<&str>) -> Option<InstallationId> {
    recorded
        .filter(|recorded| running.is_some_and(|running| recorded.is_of(running)))
        .cloned()
}

/// The install record's path.
pub fn record_path(home: &Path) -> PathBuf {
    home.join(INSTALL_RECORD)
}

/// The install record's text: the canonical checkout, the installation
/// identity, the version and the [`Provenance`]. The text
/// is read back before it is returned, so a record that would not name
/// `checkout` again is never written.
pub fn record_text(
    checkout: &Path,
    installation_id: &InstallationId,
    version: &str,
    provenance: &Provenance,
) -> Result<String, String> {
    let unusable = || {
        format!(
            "the checkout path {} cannot be written into the install record",
            checkout.display()
        )
    };
    let path = checkout.to_str().ok_or_else(unusable)?;
    // A TOML string in double quotes needs `\` and `"` escaped, and
    // cannot hold a line break or another control character as it is.
    if !checkout.is_absolute() || path.chars().any(char::is_control) {
        return Err(unusable());
    }
    let escaped = path.replace('\\', "\\\\").replace('"', "\\\"");
    let mut text = format!(
        "checkout = \"{escaped}\"\ninstallation_id = \"{installation_id}\"\nversion = \"{version}\"\n"
    );
    // Both are written only when they hold nothing TOML would need escaped:
    // a commit is hexadecimal, a release's name is the version, a hyphen
    // and hexadecimal.
    let plain = |value: &str| {
        !value.is_empty()
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || b".-+_".contains(&byte))
    };
    if let Some(commit) = provenance.commit.as_deref().filter(|value| plain(value)) {
        text.push_str(&format!("commit = \"{commit}\"\n"));
    }
    if let Some(release) = provenance
        .rolled_back_from
        .as_deref()
        .filter(|value| plain(value))
    {
        text.push_str(&format!("rolled_back_from = \"{release}\"\n"));
    }
    match toml::from_str::<InstallRecord>(&text) {
        Ok(record) if record.checkout == checkout => Ok(text),
        _ => Err(unusable()),
    }
}

/// The canonical checkout named by the install record at `path`, or by a
/// copy of one, when it can be read: `None` when nothing is there, it is
/// not a regular file, or it is not a valid record.
pub fn recorded_in(path: &Path) -> Option<PathBuf> {
    let bytes = crate::files::read(path).ok().flatten()?;
    let record: InstallRecord = toml::from_str(std::str::from_utf8(&bytes).ok()?).ok()?;
    record.checkout.is_absolute().then_some(record.checkout)
}

/// The installation identity in the install record at `path`, exactly as
/// written there, when the record can be read and names one.
pub fn recorded_installation_id_in(path: &Path) -> Option<InstallationId> {
    read_record(path)?.installation_id
}

/// The [`Provenance`] in the install record at `path`, or in a release's
/// copy of one; empty when it cannot be read.
pub fn recorded_provenance_in(path: &Path) -> Provenance {
    read_record(path).map_or_else(Provenance::default, |record| Provenance {
        commit: record.commit,
        rolled_back_from: record.rolled_back_from,
    })
}

fn read_record(path: &Path) -> Option<InstallRecord> {
    let bytes = crate::files::read(path).ok().flatten()?;
    toml::from_str(std::str::from_utf8(&bytes).ok()?).ok()
}

/// Returns the canonical checkout.
///
/// `dev_override` is the development override's value, or `None` when the
/// caller does not honour it. It is used only when there is no install record.
pub fn locate(home: &Path, dev_override: Option<&Path>) -> Result<Located, String> {
    find(home, dev_override, true)
}

/// Returns the canonical checkout and installation identity named by the
/// install record, for a hook. Hooks never honour the development override,
/// so the error does not suggest setting it.
pub fn locate_installation(home: &Path) -> Result<Located, String> {
    find(home, None, false)
}

/// Why [`Located::installation_id`] is `None` although an install record
/// was read: a sentence part to follow "because the install record <path>".
pub fn why_untrusted(located: &Located) -> String {
    let Some(recorded) = &located.recorded_installation_id else {
        return "names no installation".to_string();
    };
    match running_release() {
        Some(running) => format!(
            "names installation `{recorded}`, which is not of the release this hook runs from, \
             `{running}`"
        ),
        None => format!(
            "names installation `{recorded}`, and the release this hook runs from cannot be told"
        ),
    }
}

/// `honoured` says whether the caller honours the development override,
/// which decides whether a missing install record suggests it.
fn find(home: &Path, dev_override: Option<&Path>, honoured: bool) -> Result<Located, String> {
    let record_path = home.join(INSTALL_RECORD);
    match fs::read_to_string(&record_path) {
        Ok(text) => {
            let record: InstallRecord = toml::from_str(&text).map_err(|error| {
                format!(
                    "the install record {} is invalid: {}",
                    record_path.display(),
                    toml_problem::describe(&text, &error)
                )
            })?;
            if !record.checkout.is_absolute() {
                return Err(format!(
                    "the install record {} is invalid: checkout `{}` is not an absolute path",
                    record_path.display(),
                    record.checkout.display()
                ));
            }
            // Only a record that names an identity costs the lookup of
            // the running program's release.
            let running = record
                .installation_id
                .as_ref()
                .and_then(|_| running_release());
            Ok(Located {
                checkout: record.checkout,
                installation_id: trusted(record.installation_id.as_ref(), running.as_deref()),
                recorded_installation_id: record.installation_id,
                provenance: Provenance {
                    commit: record.commit,
                    rolled_back_from: record.rolled_back_from,
                },
            })
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => match dev_override {
            Some(checkout) => std::path::absolute(checkout)
                .map(|checkout| Located {
                    checkout,
                    installation_id: None,
                    recorded_installation_id: None,
                    provenance: Provenance::default(),
                })
                .map_err(|error| {
                    format!(
                        "cannot resolve {DEV_OVERRIDE}={}: {error}",
                        checkout.display()
                    )
                }),
            None if honoured => Err(format!(
                "Babylon is not installed: there is no install record at {}. \
                 For development, set {DEV_OVERRIDE} to a Babylon checkout.",
                record_path.display()
            )),
            None => Err(format!(
                "Babylon is not installed: there is no install record at {}.",
                record_path.display()
            )),
        },
        Err(error) => Err(format!(
            "cannot read the install record {}: {error}",
            record_path.display()
        )),
    }
}

/// Whether there is no install record at all: Babylon is not installed,
/// as opposed to installed with a record that cannot be read.
pub fn record_missing(home: &Path) -> bool {
    fs::symlink_metadata(record_path(home))
        .is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

/// How many `ref:` lines [`head_in`] follows before it gives up.
const REF_HOPS: usize = 5;

/// The commit `HEAD` names in the git worktree whose top folder is
/// `worktree`, read from files only: `HEAD` in its git directory, then the
/// loose ref or `packed-refs` line it names in the repository's shared
/// directory. No git program runs, so this is cheap enough for a hook.
/// `None` when it cannot be told: no repository, a branch with no commit
/// yet, or refs kept in a form other than files (git's `reftable`).
pub fn head_commit(worktree: &Path) -> Option<String> {
    // `babylon-shared` reads the `.git` folder or file, and for a linked
    // worktree the `commondir` that names the shared directory.
    match babylon_shared::worktree_at(worktree) {
        Some(found) => head_in(&found.git_dir, &found.common_dir),
        None => {
            // A `commondir` that cannot be read or names nothing: the
            // worktree's own git directory still holds its `HEAD`, and
            // often the ref it names.
            let git_dir = git_dir_named_at(worktree)?;
            head_in(&git_dir, &git_dir)
        }
    }
}

/// The git directory the `.git` file at the top of `worktree` names,
/// whether or not it is usable.
fn git_dir_named_at(worktree: &Path) -> Option<PathBuf> {
    let dot_git = worktree.join(".git");
    // Only a regular file: reading a named pipe would wait for ever.
    if !fs::metadata(&dot_git).ok()?.is_file() {
        return None;
    }
    let text = fs::read_to_string(&dot_git).ok()?;
    Some(worktree.join(text.strip_prefix("gitdir:")?.trim()))
}

/// The commit `HEAD` names, read from a worktree's own git directory and
/// its repository's common one.
fn head_in(git_dir: &Path, common_dir: &Path) -> Option<String> {
    let mut value = fs::read_to_string(git_dir.join("HEAD")).ok()?;
    for _ in 0..REF_HOPS {
        let text = value.trim();
        let Some(name) = text.strip_prefix("ref:").map(str::trim) else {
            return is_commit(text).then(|| text.to_string());
        };
        // Only names under `refs/`, so a damaged file cannot send this
        // outside the repository.
        if !name.starts_with("refs/") || name.split('/').any(|part| part == "..") {
            return None;
        }
        value = match fs::read_to_string(common_dir.join(name))
            .or_else(|_| fs::read_to_string(git_dir.join(name)))
        {
            Ok(text) => text,
            Err(_) => packed_ref(common_dir, name)?,
        };
    }
    None
}

/// The commit `packed-refs` gives for the ref `name`.
fn packed_ref(common_dir: &Path, name: &str) -> Option<String> {
    let text = fs::read_to_string(common_dir.join("packed-refs")).ok()?;
    refs_in(&text).find_map(|line| {
        let (commit, refname) = line.split_once(' ')?;
        (refname.trim() == name).then(|| commit.to_string())
    })
}

/// The lines of a `packed-refs` file that each give a ref.
fn refs_in(text: &str) -> impl Iterator<Item = &str> {
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.starts_with('^'))
}

/// How much [`has_no_commit`] reads of a file. The first ref in
/// `packed-refs` comes long before.
const START_OF_FILE: u64 = 4096;

/// Whether the repository of `worktree` surely has no commit yet: `HEAD`
/// names a branch, and there is no branch, tag or other ref at all. Read from
/// files only, as [`head_commit`] does. `false` when that cannot be told:
/// something is damaged, or the refs are kept in git's `reftable`, which
/// leaves a file where the folder of branches would be.
pub fn has_no_commit(worktree: &Worktree) -> bool {
    let start_of = |path: &Path| {
        let bytes = read_small_file(path, START_OF_FILE, Longer::WholeLines)?;
        String::from_utf8(bytes).ok()
    };
    let head = start_of(&worktree.git_dir.join("HEAD"));
    if !head.is_some_and(|head| head.starts_with("ref: refs/")) {
        return false;
    }
    let packed = worktree.common_dir.join("packed-refs");
    let is_missing = |error: io::Error| error.kind() == io::ErrorKind::NotFound;
    let holds_none = || start_of(&packed).is_some_and(|text| refs_in(&text).next().is_none());
    if !fs::symlink_metadata(&packed).is_err_and(is_missing) && !holds_none() {
        return false;
    }
    let mut folders = vec![worktree.common_dir.join("refs")];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(folder) else {
            return false;
        };
        for entry in entries {
            // The kind of the entry itself: a symlink is not followed.
            match entry.and_then(|entry| Ok((entry.file_type()?, entry.path()))) {
                Ok((kind, path)) if kind.is_dir() => folders.push(path),
                _ => return false,
            }
        }
    }
    true
}

/// Whether the worktree has an index, which git writes with the first file
/// that is staged, or may have one: only a lookup that finds nothing says no.
pub fn has_index(worktree: &Worktree) -> bool {
    let index = fs::symlink_metadata(worktree.git_dir.join("index"));
    !index.is_err_and(|error| error.kind() == io::ErrorKind::NotFound)
}

/// Whether `text` is a full commit name: 40 hexadecimal digits, or 64 in a
/// repository that uses SHA-256.
fn is_commit(text: &str) -> bool {
    matches!(text.len(), 40 | 64) && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// The commit `HEAD` names in the worktree holding `path`: the nearest
/// usable one at or above it. A `.git` that cannot be used is passed over,
/// as install passes it over to find the checkout a build came from.
pub fn head_commit_above(path: &Path) -> Option<String> {
    let found = babylon_shared::worktrees_above(&babylon_shared::real_path(path)).next()?;
    head_in(&found.git_dir, &found.common_dir)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identity_is_the_release_a_dot_and_sixteen_hexadecimal_digits() {
        assert_eq!(
            InstallationId::new("0.1.0-00000000000000aa", 0x1f).to_string(),
            "0.1.0-00000000000000aa.000000000000001f"
        );
        assert_eq!(
            InstallationId::new("0.1.0-00000000000000aa", u64::MAX).to_string(),
            "0.1.0-00000000000000aa.ffffffffffffffff"
        );
    }

    #[test]
    fn the_release_is_read_back_only_from_a_well_formed_identity() {
        assert_eq!(
            InstallationId::from("0.1.0-00000000000000aa.000000000000001f").release(),
            Some("0.1.0-00000000000000aa")
        );
        let not_identities = [
            // A release's bare name, which records written before
            // activations had a nonce hold.
            "0.1.0-00000000000000aa",
            "test-installation",
            "",
            ".000000000000001f",
            "0.1.0-00000000000000aa.",
            "0.1.0-00000000000000aa.1f",
            "0.1.0-00000000000000aa.000000000000001F",
            "0.1.0-00000000000000aa.000000000000001g",
            "0.1.0-00000000000000aa.0000000000000001f",
        ];
        for text in not_identities {
            assert_eq!(InstallationId::from(text).release(), None, "{text:?}");
        }
    }

    #[test]
    fn an_identity_is_trusted_only_by_the_release_it_names() {
        let recorded = &InstallationId::from("0.1.0-00000000000000aa.000000000000001f");
        assert_eq!(
            trusted(Some(recorded), Some("0.1.0-00000000000000aa")),
            Some(recorded.clone())
        );
        // Another release runs: the one a killed install made active.
        assert_eq!(
            trusted(Some(recorded), Some("0.1.0-00000000000000bb")),
            None
        );
        // The running program's release cannot be told.
        assert_eq!(trusted(Some(recorded), None), None);
        // The record names none, or something that is not an identity.
        assert_eq!(trusted(None, Some("0.1.0-00000000000000aa")), None);
        assert_eq!(
            trusted(
                Some(&InstallationId::from("0.1.0-00000000000000aa")),
                Some("0.1.0-00000000000000aa")
            ),
            None
        );
    }

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn head_is_read_from_a_loose_ref_packed_refs_or_a_detached_head() {
        let temp = crate::testing::Temp::new();
        temp.write("repo/.git/HEAD", "ref: refs/heads/main\n");
        assert_eq!(head_commit(&temp.join("repo")), None, "no commit yet");

        temp.write(
            "repo/.git/packed-refs",
            &format!("# pack-refs with: peeled\n{B} refs/heads/other\n{A} refs/heads/main\n^{B}\n"),
        );
        assert_eq!(head_commit(&temp.join("repo")).as_deref(), Some(A));

        // A loose ref wins over the packed one.
        temp.write("repo/.git/refs/heads/main", &format!("{B}\n"));
        assert_eq!(head_commit(&temp.join("repo")).as_deref(), Some(B));

        temp.write("repo/.git/HEAD", &format!("{A}\n"));
        assert_eq!(head_commit(&temp.join("repo")).as_deref(), Some(A));

        temp.write("repo/.git/HEAD", "ref: ../../outside\n");
        assert_eq!(head_commit(&temp.join("repo")), None);
    }

    #[test]
    fn a_linked_worktree_reads_its_own_head_and_the_shared_refs() {
        let temp = crate::testing::Temp::new();
        temp.write("repo/.git/refs/heads/topic", &format!("{B}\n"));
        temp.write("repo/.git/worktrees/wt/HEAD", "ref: refs/heads/topic\n");
        temp.write("repo/.git/worktrees/wt/commondir", "../..\n");
        temp.write("wt/.git", "gitdir: ../repo/.git/worktrees/wt\n");
        temp.write("wt/target/release/babylon", "");

        assert_eq!(
            head_commit_above(&temp.join("wt/target/release")).as_deref(),
            Some(B)
        );
    }

    #[test]
    fn a_linked_worktree_whose_commondir_cannot_be_used_reads_its_own_git_directory() {
        let temp = crate::testing::Temp::new();
        temp.write("wt/.git", "gitdir: ../repo/.git/worktrees/wt\n");
        temp.write("repo/.git/worktrees/wt/HEAD", "ref: refs/heads/topic\n");
        temp.write("repo/.git/worktrees/wt/refs/heads/topic", &format!("{B}\n"));

        // A `commondir` naming a folder that is not there.
        temp.write("repo/.git/worktrees/wt/commondir", "../../gone\n");
        assert_eq!(head_commit(&temp.join("wt")).as_deref(), Some(B));

        // A `commondir` that cannot be read as text.
        fs::remove_file(temp.join("repo/.git/worktrees/wt/commondir")).unwrap();
        fs::create_dir(temp.join("repo/.git/worktrees/wt/commondir")).unwrap();
        assert_eq!(head_commit(&temp.join("wt")).as_deref(), Some(B));
    }

    #[test]
    fn a_broken_git_file_inside_a_checkout_is_passed_over_as_install_passes_it_over() {
        // A build folder inside a nested folder whose `.git` names nothing,
        // in a checkout whose `HEAD` names a commit.
        let temp = crate::testing::Temp::new();
        temp.write("repo/.git/HEAD", &format!("{A}\n"));
        temp.write("repo/vendored/.git", "gitdir: ../nowhere\n");
        temp.write("repo/vendored/target/release/babylon", "");
        let build = temp.join("repo/vendored/target/release");

        assert_eq!(
            babylon_shared::main_checkout_of(&build),
            Some(babylon_shared::real_path(&temp.join("repo")))
        );
        assert_eq!(head_commit_above(&build).as_deref(), Some(A));
    }
}
