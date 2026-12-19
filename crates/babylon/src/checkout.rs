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
    /// The name of the release installed. `#[serde(default)]` lets a record
    /// without it still name the checkout; it then tags no snapshot.
    #[serde(default)]
    installation_id: Option<String>,
}

/// The canonical checkout, and the installation identity when it came from
/// the install record.
pub struct Located {
    pub checkout: PathBuf,
    /// `None` for the development override, which no installation stands
    /// behind: such a checkout's registry has no snapshot (ADR 0009).
    pub installation_id: Option<String>,
}

/// The install record's path.
pub fn record_path(home: &Path) -> PathBuf {
    home.join(INSTALL_RECORD)
}

/// The install record's text: the canonical checkout, the installation
/// identity (the name of the release installed) and the version. The text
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
            Ok(Located {
                checkout: record.checkout,
                installation_id: record.installation_id,
            })
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => match dev_override {
            Some(checkout) => std::path::absolute(checkout)
                .map(|checkout| Located {
                    checkout,
                    installation_id: None,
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
