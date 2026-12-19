//! The last-known-good registry snapshot (ADR 0009).
//!
//! The registry is read live from the canonical checkout, so an interrupted
//! edit can leave it malformed. Without a fallback every enforcement hook
//! would then fail closed, including for the edit that repairs it. So the
//! last registry that passed validation is kept as a snapshot at
//! `~/.local/state/babylon/registry-snapshot.toml`:
//!
//! ```text
//! # Babylon's last-known-good copy of the registry. Babylon writes this file; do not edit it.
//! # schema: 1
//! # installation: <the installation identity: the release, a dot and a nonce>
//! # length: <the registry's length in bytes>
//! # fnv1a64: <a checksum of the registry, sixteen hexadecimal digits>
//! <the registry, exactly as it was validated>
//! ```
//!
//! The header lines are TOML comments, so the whole file is still a
//! registry a person can read. The rules:
//!
//! - A snapshot is used only when the live registry cannot be, and only when
//!   it is compatible: written for this schema and for the installation the
//!   install record names, whole (its length and checksum match) and still a
//!   valid registry. Anything else is never read as valid. Every install or
//!   rollback that changes the active release writes a new installation
//!   identity, so a snapshot written before one is incompatible after it,
//!   even when the same release is made active again. So is any file that
//!   is not a snapshot at all.
//! - A program trusts the recorded identity only when it belongs to the
//!   release that identity names (`checkout::Located`). A hook of a release
//!   an interrupted install left active under the old record neither reads
//!   nor writes the snapshot.
//! - Using it is degraded: it cannot know entries that were never
//!   validated. Projects found by location are unaffected, because finding
//!   them reads the filesystem, not the snapshot (ADR 0018).
//! - It is replaced only when a fully validated live registry differs from
//!   it. Checking that costs one small file read; an unchanged registry
//!   writes nothing.
//! - Replacing it is compare-and-replace under Babylon's lock on the state
//!   folder, which `babylon install` also takes. A hook never waits for the
//!   lock: if someone holds it, the hook leaves the write to a later one.
//!   With the lock held, the live registry and the install record are read
//!   again, and the snapshot is written only if they still say what the
//!   hook validated. Each write therefore holds what was live at the moment
//!   of writing, and writes happen one at a time, so a newer snapshot is
//!   never replaced by an older observation. The file is replaced by an
//!   atomic rename, so a reader sees a whole snapshot or none.
//! - `babylon install` and `babylon rollback` write the first snapshot of
//!   an activation the same way: with the lock held they read the registry
//!   again and write what is live then, not what was checked before waiting
//!   for the lock. If the registry has become invalid meanwhile, a
//!   compatible snapshot in place is kept.
//! - `babylon rollback` run while the registry is already invalid carries
//!   the snapshot over instead (`First::carry_over`): the snapshot in place
//!   belongs to the release that was left, so it is incompatible, but the
//!   registry it holds becomes the first snapshot of the rollback's
//!   activation if the release rolled back to validates it. A snapshot that
//!   is not whole, or holds a registry that release rejects, is not carried
//!   over, and nothing is written.

use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use super::registry::{self, Registry};
use crate::checkout;
use crate::files::{self, Lock};

/// The snapshot's path inside the home directory, beside the install
/// record. Fixed: no environment variable moves it.
const PATH: &str = ".local/state/babylon/registry-snapshot.toml";

/// The configuration schema this build reads. A snapshot written for
/// another one is incompatible. It goes up when the registry's format
/// changes in a way an older or newer build would read differently.
const SCHEMA: u32 = 1;

/// The largest snapshot read or written. A registry is a few kilobytes; a
/// file far larger is not one, and reading it whole would be slow.
const LIMIT: u64 = 1024 * 1024;

/// The first line of every snapshot.
const TITLE: &str =
    "# Babylon's last-known-good copy of the registry. Babylon writes this file; do not edit it.\n";

/// The snapshot's path.
pub fn path(home: &Path) -> PathBuf {
    home.join(PATH)
}

/// How a command may use the snapshot.
#[derive(Clone, Copy)]
pub enum Use<'a> {
    /// Not at all: only the live registry is read. For the development
    /// override, which no installation stands behind, and for `babylon
    /// install` checking a build's checkout.
    LiveOnly,
    /// It stands in for a live registry that cannot be used, and is never
    /// written. For `ls` and `why`, which change no files.
    Read { installation: &'a str },
    /// As [`Use::Read`], and a valid live registry that differs from it
    /// replaces it. For hooks, which run all the time.
    Keep { installation: &'a str },
}

impl<'a> Use<'a> {
    /// The use a command an agent runs makes of the snapshot, given the
    /// installation identity from the install record, if any.
    pub fn read(installation: Option<&'a str>) -> Use<'a> {
        installation.map_or(Use::LiveOnly, |installation| Use::Read { installation })
    }

    /// The use a hook makes of it.
    pub fn keep(installation: Option<&'a str>) -> Use<'a> {
        installation.map_or(Use::LiveOnly, |installation| Use::Keep { installation })
    }
}

/// Which registry a command is working from. `babylon doctor` reports it.
pub enum Source {
    /// The live registry in the canonical checkout.
    Live,
    /// The snapshot, standing in for a live registry that cannot be used:
    /// degraded mode.
    Snapshot {
        /// Why the live registry cannot be used: one line.
        live_problem: String,
        /// The snapshot used.
        snapshot: PathBuf,
    },
}

impl Source {
    /// The warning for a command an agent runs, when the snapshot stands in.
    pub fn warning(&self) -> Option<String> {
        match self {
            Source::Live => None,
            Source::Snapshot {
                live_problem,
                snapshot,
            } => Some(format!(
                "{live_problem}; using the last-known-good snapshot {} until the registry is \
                 repaired",
                snapshot.display()
            )),
        }
    }
}

/// Loads the registry of `checkout`: the live one when it is valid,
/// otherwise a compatible snapshot, as `snapshot` allows.
///
/// The error is one line: the live registry's problem, then why the
/// snapshot cannot stand in for it.
pub fn load(checkout: &Path, home: &Path, snapshot: Use) -> Result<(Registry, Source), String> {
    let live = read_live(checkout, home);
    let installation = match snapshot {
        Use::LiveOnly => return live.map(|(registry, _)| (registry, Source::Live)),
        Use::Read { installation } | Use::Keep { installation } => installation,
    };
    match live {
        Ok((registry, text)) => {
            if let Use::Keep { .. } = snapshot {
                // Best effort: a snapshot that cannot be written now is
                // written by a later hook, and the live registry serves
                // meanwhile.
                refresh(home, installation, checkout, &text);
            }
            Ok((registry, Source::Live))
        }
        Err(live_problem) => {
            let snapshot = path(home);
            match read(&snapshot, installation, home) {
                Ok(registry) => Ok((
                    registry,
                    Source::Snapshot {
                        live_problem,
                        snapshot,
                    },
                )),
                Err(problem) => Err(format!(
                    "{live_problem}; and the last-known-good snapshot cannot stand in for it: \
                     {problem}"
                )),
            }
        }
    }
}

/// How many times [`First::write`] reads the live registry again after
/// finding it changed between reading it and writing its snapshot.
const ATTEMPTS: usize = 5;

/// The snapshot `babylon install` writes first, for a build it is about to
/// install.
///
/// It is checked twice. [`First::prepare`] runs before install takes the
/// lock, so that an unusable registry refuses the install with nothing
/// changed. [`First::write`] runs with the lock held, which can be seconds
/// later: by then `babylon add` may have changed the registry and a hook
/// may have snapshotted the newer one, so it reads the registry again and
/// writes what is live then, never what was checked before.
pub struct First {
    path: PathBuf,
    checkout: PathBuf,
    home: PathBuf,
    /// The registry [`First::prepare`] checked, as text.
    checked: String,
}

impl First {
    /// Validates the live registry of `checkout` and checks that a snapshot
    /// of it can be written for `installation`. Fails when the live
    /// registry cannot be used.
    ///
    /// The identity given here need not be the one written in the end: an
    /// install that changes nothing keeps the identity already recorded.
    /// Identities of one release are all the same length, so a registry
    /// that fits here fits then.
    pub fn prepare(checkout: &Path, home: &Path, installation: &str) -> Result<First, String> {
        let (_, text) = read_live(checkout, home)?;
        render(installation, &text)?;
        Ok(First {
            path: path(home),
            checkout: checkout.to_path_buf(),
            home: home.to_path_buf(),
            checked: text,
        })
    }

    /// For `babylon rollback` when the live registry of `checkout` cannot
    /// be used: the registry the snapshot in place holds, whichever
    /// installation it was written for, if it is whole, written for this
    /// schema and valid by this program's rules. [`First::write`] then
    /// writes it for `installation`, unless the live registry has become
    /// valid by then. The caller holds Babylon's lock, so no hook replaces
    /// the snapshot meanwhile. The error says why it cannot be carried
    /// over.
    pub fn carry_over(checkout: &Path, home: &Path, installation: &str) -> Result<First, String> {
        let path = path(home);
        let text = read_text(&path)?;
        let header = whole(&path, &text)?;
        let body = header.body;
        validate(&path, body, home)?;
        render(installation, body)?;
        Ok(First {
            checkout: checkout.to_path_buf(),
            home: home.to_path_buf(),
            checked: body.to_string(),
            path,
        })
    }

    /// The registry [`First::prepare`] validated, as text.
    pub fn registry_text(&self) -> &str {
        &self.checked
    }

    /// Writes the snapshot of the live registry for `installation`,
    /// atomically, unless it is already in place. Returns whether anything
    /// was written. The caller holds Babylon's lock, so no hook writes
    /// meanwhile.
    ///
    /// The registry is read, validated and rendered again here, and the
    /// snapshot is written only if the registry still reads the same just
    /// before the write: the compare-and-replace hooks use. If the registry
    /// is no longer valid, a compatible snapshot already in place is kept,
    /// since it may be newer than what [`First::prepare`] checked; with
    /// none, that checked registry is the last known good one for this
    /// installation, and is written.
    pub fn write(&self, installation: &str) -> Result<bool, String> {
        for _ in 0..ATTEMPTS {
            let Ok((_, text)) = read_live(&self.checkout, &self.home) else {
                if read(&self.path, installation, &self.home).is_ok() {
                    return Ok(false);
                }
                let checked = render(installation, &self.checked)?;
                return files::put(&self.path, checked.as_bytes(), 0o644);
            };
            let wanted = render(installation, &text)?;
            if still_live(&self.checkout, &text) {
                return files::put(&self.path, wanted.as_bytes(), 0o644);
            }
        }
        // The registry changed on every attempt. Writing nothing is safe:
        // the first hook to see it valid writes its snapshot.
        Ok(false)
    }
}

/// Whether the live registry of `checkout` still reads `text`. A registry
/// that cannot be read no longer does.
fn still_live(checkout: &Path, text: &str) -> bool {
    registry::read_text(&checkout.join(registry::PATH)).is_ok_and(|live| live == text)
}

/// The live registry of `checkout`, validated, and its text.
fn read_live(checkout: &Path, home: &Path) -> Result<(Registry, String), String> {
    let path = checkout.join(registry::PATH);
    let text = registry::read_text(&path)?;
    let registry = registry::check(&path, &text, home)?;
    Ok((registry, text))
}

/// The snapshot of registry `text` for `installation`.
fn render(installation: &str, text: &str) -> Result<String, String> {
    if installation.is_empty() || installation.chars().any(char::is_control) {
        return Err(format!(
            "the installation identity `{installation}` cannot tag a registry snapshot"
        ));
    }
    let contents = format!(
        "{TITLE}# schema: {SCHEMA}\n# installation: {installation}\n# length: {}\n\
         # fnv1a64: {:016x}\n{text}",
        text.len(),
        fnv1a64(text.as_bytes())
    );
    if contents.len() as u64 > LIMIT {
        return Err(format!(
            "the registry is too large to keep a snapshot of: a snapshot holds at most {LIMIT} \
             bytes"
        ));
    }
    Ok(contents)
}

/// Brings the snapshot up to date with `text`, a live registry that has just
/// passed validation. Writes nothing when the snapshot already holds it.
fn refresh(home: &Path, installation: &str, checkout: &Path, text: &str) {
    let Ok(wanted) = render(installation, text) else {
        return;
    };
    let path = path(home);
    if read_bytes(&path).is_ok_and(|bytes| bytes == wanted.as_bytes()) {
        return;
    }
    let _ = replace(&path, home, installation, checkout, text, &wanted);
}

/// Writes `wanted` over the snapshot at `path`, if the lock is free and the
/// install record and live registry still say what was validated.
fn replace(
    path: &Path,
    home: &Path,
    installation: &str,
    checkout: &Path,
    text: &str,
    wanted: &str,
) -> Result<(), String> {
    let folder = path.parent().unwrap_or(Path::new("/"));
    // Held until this function returns.
    let Some(_lock) = Lock::try_take(folder)? else {
        return Ok(());
    };
    // `installation` was trusted when this hook started, and the program
    // running has not changed since. What can have changed is the record:
    // an install or rollback that finished meanwhile wrote another identity.
    let current = checkout::locate_installation(home)?;
    if current.checkout != checkout || current.recorded_id.as_deref() != Some(installation) {
        return Ok(());
    }
    if !still_live(checkout, text) {
        return Ok(());
    }
    files::put(path, wanted.as_bytes(), 0o644).map(|_| ())
}

/// Why a snapshot file could not be read.
enum Unreadable {
    Missing,
    /// What is wrong, to follow the snapshot's path.
    Problem(String),
}

/// Reads the snapshot's bytes, refusing anything that is not a regular file
/// (a named pipe would wait for a writer for ever, and a device such as
/// `/dev/zero` never ends) or is larger than [`LIMIT`].
fn read_bytes(path: &Path) -> Result<Vec<u8>, Unreadable> {
    // `fs::metadata` follows symlinks: this checks what the path leads to.
    let metadata = match fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(Unreadable::Missing),
        Err(error) => return Err(Unreadable::Problem(format!("cannot be read: {error}"))),
    };
    let too_large = || Unreadable::Problem(format!("is larger than {LIMIT} bytes"));
    if !metadata.is_file() {
        return Err(Unreadable::Problem("is not a regular file".to_string()));
    }
    if metadata.len() > LIMIT {
        return Err(too_large());
    }
    let mut bytes = Vec::new();
    // `take` stops after the limit, in case the file grew since it was
    // measured; one byte more tells a file that is too long from one that
    // fits exactly.
    fs::File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_end(&mut bytes))
        .map_err(|error| Unreadable::Problem(format!("cannot be read: {error}")))?;
    if bytes.len() as u64 > LIMIT {
        return Err(too_large());
    }
    Ok(bytes)
}

/// Reads the snapshot at `path` and returns its registry, if it is
/// compatible with `installation` and whole. The error says why not.
fn read(path: &Path, installation: &str, home: &Path) -> Result<Registry, String> {
    let text = read_text(path)?;
    let header = whole(path, &text)?;
    if header.installation != installation {
        return Err(format!(
            "{} belongs to installation `{}`, not to the installed `{installation}`",
            path.display(),
            header.installation
        ));
    }
    validate(path, header.body, home)
}

/// The snapshot file at `path`, as text. The error says why it cannot be
/// read.
fn read_text(path: &Path) -> Result<String, String> {
    let shown = path.display();
    let bytes = read_bytes(path).map_err(|unreadable| match unreadable {
        Unreadable::Missing => format!("there is no snapshot at {shown}"),
        Unreadable::Problem(problem) => format!("{shown} {problem}"),
    })?;
    String::from_utf8(bytes).map_err(|_| format!("{shown} is not a Babylon registry snapshot"))
}

/// The header of snapshot `text`, read from `path`, if it is a snapshot
/// written for this schema and whole: its length and checksum match the
/// registry after the header. Which installation it belongs to is the
/// caller's to check.
fn whole<'a>(path: &Path, text: &'a str) -> Result<Header<'a>, String> {
    let shown = path.display();
    let not_a_snapshot = || format!("{shown} is not a Babylon registry snapshot");
    let header = Header::parse(text).ok_or_else(not_a_snapshot)?;
    let schema: u32 = header.schema.parse().map_err(|_| not_a_snapshot())?;
    if schema != SCHEMA {
        return Err(format!(
            "{shown} was written for registry schema {schema}, and this Babylon reads schema \
             {SCHEMA}"
        ));
    }
    let length: usize = header.length.parse().map_err(|_| not_a_snapshot())?;
    if length != header.body.len() {
        return Err(format!(
            "{shown} is incomplete or damaged: it should hold {length} bytes of registry and \
             holds {}",
            header.body.len()
        ));
    }
    if header.checksum != format!("{:016x}", fnv1a64(header.body.as_bytes())) {
        return Err(format!(
            "{shown} is damaged: its checksum does not match its registry"
        ));
    }
    Ok(header)
}

/// Validates `body`, the registry a snapshot at `path` holds, by every rule
/// a live registry must meet.
fn validate(path: &Path, body: &str, home: &Path) -> Result<Registry, String> {
    registry::validate(body, home).map_err(|problem| {
        format!(
            "{} holds a registry that is not valid: {problem}",
            path.display()
        )
    })
}

/// A snapshot split into its header's values and the registry after them.
struct Header<'a> {
    schema: &'a str,
    installation: &'a str,
    length: &'a str,
    checksum: &'a str,
    body: &'a str,
}

impl<'a> Header<'a> {
    /// `None` when `text` does not start with a snapshot's header.
    fn parse(text: &'a str) -> Option<Header<'a>> {
        let rest = text.strip_prefix(TITLE)?;
        let (schema, rest) = field(rest, "# schema: ")?;
        let (installation, rest) = field(rest, "# installation: ")?;
        let (length, rest) = field(rest, "# length: ")?;
        let (checksum, body) = field(rest, "# fnv1a64: ")?;
        Some(Header {
            schema,
            installation,
            length,
            checksum,
            body,
        })
    }
}

/// The value of the header line `name` at the start of `text`, and the text
/// after that line.
fn field<'a>(text: &'a str, name: &str) -> Option<(&'a str, &'a str)> {
    text.strip_prefix(name)?.split_once('\n')
}

/// FNV-1a, 64 bits: a short, well-known checksum. It only has to catch a
/// damaged file, not resist tampering.
fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

#[cfg(test)]
mod tests {
    //! The compare-and-replace guards, called directly. Process tests
    //! cannot reach them reliably: the race they close needs another writer
    //! to act between a hook's read and its write. Expected snapshots are
    //! written out by hand; their lengths and checksums were worked out
    //! outside this code.

    use super::*;

    /// The installation the install record names, unless a test says
    /// otherwise.
    const INSTALLATION: &str = "0.1.0-00000000000000i1";

    /// Another installation of Babylon.
    const OTHER: &str = "0.1.0-00000000000000i2";

    /// The older registry.
    const T1: &str = "projects_root = \"~/Projects\"\n";

    /// The newer registry.
    const T2: &str = "projects_root = \"~/Projects\"\nignore = [\"old\"]\n";

    /// The snapshot of [`T1`] for [`INSTALLATION`].
    const SNAPSHOT_I1_T1: &str = "# Babylon's last-known-good copy of the registry. Babylon \
        writes this file; do not edit it.\n# schema: 1\n# installation: 0.1.0-00000000000000i1\n\
        # length: 29\n# fnv1a64: 3f156e0e00a7f7dc\nprojects_root = \"~/Projects\"\n";

    /// The snapshot of [`T2`] for [`INSTALLATION`].
    const SNAPSHOT_I1_T2: &str = "# Babylon's last-known-good copy of the registry. Babylon \
        writes this file; do not edit it.\n# schema: 1\n# installation: 0.1.0-00000000000000i1\n\
        # length: 46\n# fnv1a64: be2924b0d241d8a4\nprojects_root = \"~/Projects\"\n\
        ignore = [\"old\"]\n";

    /// The snapshot of [`T1`] for [`OTHER`].
    const SNAPSHOT_I2_T1: &str = "# Babylon's last-known-good copy of the registry. Babylon \
        writes this file; do not edit it.\n# schema: 1\n# installation: 0.1.0-00000000000000i2\n\
        # length: 29\n# fnv1a64: 3f156e0e00a7f7dc\nprojects_root = \"~/Projects\"\n";

    /// Not TOML: a registry an interrupted edit left behind.
    const BROKEN: &str = "projects_root = [not toml\n";

    /// A home where `installation` is installed from the checkout at
    /// `~/Dev/babylon`, whose registry is `registry`, with no snapshot yet.
    /// Deleted when the test ends.
    struct Home {
        home: PathBuf,
        checkout: PathBuf,
    }

    impl Home {
        fn new(name: &str, installation: &str, registry: &str) -> Home {
            let home = std::env::temp_dir()
                .join(format!("babylon-snapshot-{name}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&home);
            fs::create_dir_all(home.join("Projects")).expect("projects root");
            let home = fs::canonicalize(&home).expect("canonical home");
            let checkout = home.join("Dev/babylon");
            let made = Home { home, checkout };
            made.registry(registry);
            made.write(
                ".local/state/babylon/install.toml",
                &format!(
                    "checkout = \"{}\"\ninstallation_id = \"{installation}\"\n\
                     version = \"0.1.0\"\n",
                    made.checkout.display()
                ),
            );
            made
        }

        fn write(&self, relative: &str, contents: &str) {
            let path = self.home.join(relative);
            fs::create_dir_all(path.parent().expect("has a parent")).expect("create folder");
            fs::write(path, contents).expect("write file");
        }

        /// Replaces the live registry, as `babylon add` or an edit would.
        fn registry(&self, text: &str) {
            let path = self.checkout.join(registry::PATH);
            fs::create_dir_all(path.parent().expect("has a parent")).expect("create folder");
            fs::write(path, text).expect("write the registry");
        }

        fn snapshot(&self) -> PathBuf {
            path(&self.home)
        }

        /// Puts `contents` at the snapshot, as an earlier writer would.
        fn put_snapshot(&self, contents: &str) {
            self.write(PATH, contents);
        }

        fn read_snapshot(&self) -> String {
            fs::read_to_string(self.snapshot()).expect("read the snapshot")
        }
    }

    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.home);
        }
    }

    // `replace`, which hooks use.

    #[test]
    fn replace_writes_what_is_still_live() {
        let home = Home::new("replace-live", INSTALLATION, T2);
        home.put_snapshot(SNAPSHOT_I1_T1);

        replace(
            &home.snapshot(),
            &home.home,
            INSTALLATION,
            &home.checkout,
            T2,
            SNAPSHOT_I1_T2,
        )
        .expect("replace");

        assert_eq!(home.read_snapshot(), SNAPSHOT_I1_T2);
    }

    /// A hook validated T1, then the registry became T2 and a later hook
    /// snapshotted T2. The first hook's write must not bring T1 back.
    #[test]
    fn replace_carrying_an_older_registry_leaves_the_newer_snapshot() {
        let home = Home::new("replace-older", INSTALLATION, T2);
        home.put_snapshot(SNAPSHOT_I1_T2);

        replace(
            &home.snapshot(),
            &home.home,
            INSTALLATION,
            &home.checkout,
            T1,
            SNAPSHOT_I1_T1,
        )
        .expect("replace");

        assert_eq!(home.read_snapshot(), SNAPSHOT_I1_T2);
    }

    /// A hook of the release that was installed before raced an install
    /// of another release, which now holds the install record.
    #[test]
    fn replace_for_an_installation_the_record_no_longer_names_writes_nothing() {
        let home = Home::new("replace-installation", OTHER, T1);
        home.put_snapshot(SNAPSHOT_I2_T1);

        replace(
            &home.snapshot(),
            &home.home,
            INSTALLATION,
            &home.checkout,
            T1,
            SNAPSHOT_I1_T1,
        )
        .expect("replace");

        assert_eq!(home.read_snapshot(), SNAPSHOT_I2_T1);
    }

    // `First`, which `babylon install` uses.

    /// Install validated T1 before waiting for the lock. While it waited,
    /// `babylon add` made T2 and a hook snapshotted T2. With the lock, the
    /// install writes what is live, so T2 stays.
    #[test]
    fn install_writes_the_registry_live_once_it_holds_the_lock_not_the_one_it_checked() {
        let home = Home::new("first-newer", INSTALLATION, T1);
        let first = First::prepare(&home.checkout, &home.home, INSTALLATION).expect("prepare");
        home.registry(T2);
        home.put_snapshot(SNAPSHOT_I1_T2);

        assert!(
            !first.write(INSTALLATION).expect("write"),
            "nothing should change"
        );

        assert_eq!(home.read_snapshot(), SNAPSHOT_I1_T2);
    }

    #[test]
    fn install_writes_a_newer_live_registry_when_no_snapshot_holds_it() {
        let home = Home::new("first-fresh", INSTALLATION, T1);
        let first = First::prepare(&home.checkout, &home.home, INSTALLATION).expect("prepare");
        home.registry(T2);

        assert!(first.write(INSTALLATION).expect("write"));

        assert_eq!(home.read_snapshot(), SNAPSHOT_I1_T2);
    }

    /// A re-install of the same release, whose hooks had already
    /// snapshotted T2, finds the registry broken once it holds the lock.
    /// The compatible snapshot is newer than what install checked, so it
    /// stays.
    #[test]
    fn install_keeps_a_compatible_snapshot_when_the_registry_breaks_while_it_waits() {
        let home = Home::new("first-broken-kept", INSTALLATION, T1);
        let first = First::prepare(&home.checkout, &home.home, INSTALLATION).expect("prepare");
        home.registry(BROKEN);
        home.put_snapshot(SNAPSHOT_I1_T2);

        assert!(
            !first.write(INSTALLATION).expect("write"),
            "nothing should change"
        );

        assert_eq!(home.read_snapshot(), SNAPSHOT_I1_T2);
    }

    /// With the registry broken and only another installation's snapshot,
    /// the registry install checked is the last known good one for this
    /// installation.
    #[test]
    fn install_writes_what_it_checked_when_the_registry_breaks_and_no_snapshot_is_compatible() {
        let home = Home::new("first-broken-other", INSTALLATION, T1);
        let first = First::prepare(&home.checkout, &home.home, INSTALLATION).expect("prepare");
        home.registry(BROKEN);
        home.put_snapshot(SNAPSHOT_I2_T1);

        assert!(first.write(INSTALLATION).expect("write"));

        assert_eq!(home.read_snapshot(), SNAPSHOT_I1_T1);
    }

    // `First::carry_over`, which `babylon rollback` uses.

    /// A rollback to INSTALLATION with the registry broken carries over the
    /// registry another installation's snapshot holds.
    #[test]
    fn rollback_carries_over_the_registry_of_another_installations_snapshot() {
        let home = Home::new("carry", OTHER, BROKEN);
        home.put_snapshot(SNAPSHOT_I2_T1);

        let first =
            First::carry_over(&home.checkout, &home.home, INSTALLATION).expect("carry over");
        assert!(first.write(INSTALLATION).expect("write"));

        assert_eq!(home.read_snapshot(), SNAPSHOT_I1_T1);
    }

    /// A snapshot whose registry does not match its checksum is not
    /// carried over, however valid that registry looks.
    #[test]
    fn rollback_carries_over_no_damaged_snapshot() {
        let home = Home::new("carry-damaged", OTHER, BROKEN);
        let damaged = SNAPSHOT_I2_T1.replace("~/Projects", "~/Projectz");
        home.put_snapshot(&damaged);

        let problem = First::carry_over(&home.checkout, &home.home, INSTALLATION)
            .err()
            .expect("refused");

        assert_eq!(
            problem,
            format!(
                "{} is damaged: its checksum does not match its registry",
                home.snapshot().display()
            )
        );
        assert_eq!(home.read_snapshot(), damaged);
    }

    /// The registry was repaired between carrying the snapshot over and
    /// writing it: what is live then is written.
    #[test]
    fn rollback_writes_a_registry_repaired_meanwhile_over_the_one_carried() {
        let home = Home::new("carry-repaired", OTHER, BROKEN);
        home.put_snapshot(SNAPSHOT_I2_T1);
        let first =
            First::carry_over(&home.checkout, &home.home, INSTALLATION).expect("carry over");
        home.registry(T2);

        assert!(first.write(INSTALLATION).expect("write"));

        assert_eq!(home.read_snapshot(), SNAPSHOT_I1_T2);
    }
}
