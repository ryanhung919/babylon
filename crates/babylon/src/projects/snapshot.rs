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
//! # installation: <the release installed>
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
//!   valid registry. Anything else is never read as valid. A snapshot left
//!   by another release, after an upgrade or a rollback, is therefore
//!   incompatible, and so is any file that is not a snapshot at all.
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

/// The snapshot `babylon install` writes first, for a build it is about to
/// install.
pub struct First {
    path: PathBuf,
    contents: String,
}

impl First {
    /// Validates the live registry of `checkout` and prepares its snapshot
    /// for `installation`. Fails when the live registry cannot be used.
    pub fn prepare(checkout: &Path, home: &Path, installation: &str) -> Result<First, String> {
        let (_, text) = read_live(checkout, home)?;
        Ok(First {
            path: path(home),
            contents: render(installation, &text)?,
        })
    }

    /// Writes it, atomically, unless it is already in place. Returns
    /// whether anything was written. The caller holds Babylon's lock.
    pub fn write(&self) -> Result<bool, String> {
        files::put(&self.path, self.contents.as_bytes(), 0o644)
    }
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
    let current = checkout::locate_installation(home)?;
    if current.checkout != checkout || current.installation_id.as_deref() != Some(installation) {
        return Ok(());
    }
    if registry::read_text(&checkout.join(registry::PATH))? != text {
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
    let shown = path.display();
    let bytes = read_bytes(path).map_err(|unreadable| match unreadable {
        Unreadable::Missing => format!("there is no snapshot at {shown}"),
        Unreadable::Problem(problem) => format!("{shown} {problem}"),
    })?;
    let not_a_snapshot = || format!("{shown} is not a Babylon registry snapshot");
    let text = std::str::from_utf8(&bytes).map_err(|_| not_a_snapshot())?;
    let header = Header::parse(text).ok_or_else(not_a_snapshot)?;

    let schema: u32 = header.schema.parse().map_err(|_| not_a_snapshot())?;
    if schema != SCHEMA {
        return Err(format!(
            "{shown} was written for registry schema {schema}, and this Babylon reads schema \
             {SCHEMA}"
        ));
    }
    if header.installation != installation {
        return Err(format!(
            "{shown} belongs to installation `{}`, not to the installed `{installation}`",
            header.installation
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
    registry::validate(header.body, home)
        .map_err(|problem| format!("{shown} holds a registry that is not valid: {problem}"))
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
