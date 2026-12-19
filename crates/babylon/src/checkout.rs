//! Finding the canonical Babylon checkout, whose `config/` holds the registry
//! (ADR 0009).
//!
//! The install record, written by `babylon install`, names it. Before Babylon
//! is installed, a development override can name one instead. The caller
//! decides whether the override is allowed: commands an agent runs pass it
//! in, hooks never do.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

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
    installation_id: Option<String>,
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
    pub installation_id: Option<String>,
    /// The installation identity exactly as the install record gives it,
    /// trusted or not.
    pub recorded_id: Option<String>,
}

/// The installation identity of one activation: the release made active,
/// a dot, and a nonce (a number used once) as sixteen hexadecimal digits.
///
/// `babylon install` and `babylon rollback` write a new one each time they
/// change which release is active. State kept between runs is tagged with
/// it, so state written before an activation never fits the identity
/// written by that activation, even when the same release becomes active
/// again later.
pub fn identity(release: &str, nonce: u64) -> String {
    format!("{release}.{nonce:016x}")
}

/// The release an installation identity names, or `None` for text that is
/// not an identity [`identity`] could have made.
pub fn release_of(identity: &str) -> Option<&str> {
    let (release, nonce) = identity.rsplit_once('.')?;
    let sixteen_hex_digits = nonce.len() == 16
        && nonce
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'));
    (sixteen_hex_digits && !release.is_empty()).then_some(release)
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
/// finds B, and trusts B's identity. That is harmless: the only state
/// tagged with an identity is the registry snapshot, which is registry text
/// this program validates again before using it.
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
fn trusted(recorded: Option<&str>, running: Option<&str>) -> Option<String> {
    let recorded = recorded?;
    (release_of(recorded)? == running?).then(|| recorded.to_string())
}

/// The install record's path.
pub fn record_path(home: &Path) -> PathBuf {
    home.join(INSTALL_RECORD)
}

/// The install record's text: the canonical checkout, the installation
/// identity (see [`identity`]) and the version. The text
/// is read back before it is returned, so a record that would not name
/// `checkout` again is never written.
pub fn record_text(
    checkout: &Path,
    installation_id: &str,
    version: &str,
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
    let text = format!(
        "checkout = \"{escaped}\"\ninstallation_id = \"{installation_id}\"\nversion = \"{version}\"\n"
    );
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
pub fn recorded_identity_in(path: &Path) -> Option<String> {
    let bytes = crate::files::read(path).ok().flatten()?;
    let record: InstallRecord = toml::from_str(std::str::from_utf8(&bytes).ok()?).ok()?;
    record.installation_id
}

/// Returns the canonical checkout.
///
/// `dev_override` is the development override's value, or `None` when the
/// caller does not honour it. It is used only when there is no install record.
pub fn locate(home: &Path, dev_override: Option<&Path>) -> Result<Located, String> {
    find(home, dev_override, true)
}

/// Returns the canonical checkout named by the install record.
pub fn locate_installed(home: &Path) -> Result<PathBuf, String> {
    locate_installation(home).map(|located| located.checkout)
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
    let Some(recorded) = &located.recorded_id else {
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
                installation_id: trusted(record.installation_id.as_deref(), running.as_deref()),
                recorded_id: record.installation_id,
            })
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => match dev_override {
            Some(checkout) => std::path::absolute(checkout)
                .map(|checkout| Located {
                    checkout,
                    installation_id: None,
                    recorded_id: None,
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_identity_is_the_release_a_dot_and_sixteen_hexadecimal_digits() {
        assert_eq!(
            identity("0.1.0-00000000000000aa", 0x1f),
            "0.1.0-00000000000000aa.000000000000001f"
        );
        assert_eq!(
            identity("0.1.0-00000000000000aa", u64::MAX),
            "0.1.0-00000000000000aa.ffffffffffffffff"
        );
    }

    #[test]
    fn the_release_is_read_back_only_from_a_well_formed_identity() {
        assert_eq!(
            release_of("0.1.0-00000000000000aa.000000000000001f"),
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
            assert_eq!(release_of(text), None, "{text:?}");
        }
    }

    #[test]
    fn an_identity_is_trusted_only_by_the_release_it_names() {
        let recorded = "0.1.0-00000000000000aa.000000000000001f";
        assert_eq!(
            trusted(Some(recorded), Some("0.1.0-00000000000000aa")),
            Some(recorded.to_string())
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
                Some("0.1.0-00000000000000aa"),
                Some("0.1.0-00000000000000aa")
            ),
            None
        );
    }
}
