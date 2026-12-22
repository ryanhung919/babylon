//! Reading Codex's configuration into the parameters of its dialect
//! ([`super::dialect`]), as Codex resolves them. Each rule names its
//! source: a section of `docs/codex-resolver-facts.md`, read in Codex's
//! source at `rust-v0.179.0`.
//!
//! Facts A3, layer order, lowest first: the system `/etc/codex/config.toml`,
//! the user's `config.toml` in Codex's home folder (`CODEX_HOME`, else
//! `~/.codex`), the selected profile, then each project
//! `.codex/config.toml` from the root down to the working directory. A
//! later layer's value wins. The selected profile is the table
//! `[profiles.<name>]` for the `profile = "<name>"` the system or user
//! configuration sets; a project layer may set neither.
//!
//! Not read, so invisible to Babylon: a value given at launch with `-c`,
//! a profile chosen at launch with `--profile`, the macOS managed
//! preferences and the enterprise bundle. A hook cannot see how Codex was
//! launched.

use std::fs;
use std::path::{Path, PathBuf};

use babylon_shared::{main_checkout_of, real_path};
use toml::{Table, Value};

use crate::resolver::{Place, Root, walk};

/// The system configuration folder.
const SYSTEM_FOLDER: &str = "/etc/codex";

/// In a debug build, the folder the tests put the system configuration in
/// instead of [`SYSTEM_FOLDER`], which they must never write to or depend
/// on. A release build, which `just install` makes, does not read it.
#[cfg(debug_assertions)]
const SYSTEM_FOLDER_IN_TESTS: &str = "BABYLON_TEST_CODEX_SYSTEM_FOLDER";

/// Facts A4: `project_doc_max_bytes` when no layer sets it.
pub const DEFAULT_MAX_BYTES: usize = 32 * 1024;

/// Facts A2: `project_root_markers` when no layer sets it.
pub const DEFAULT_MARKERS: [&str; 1] = [".git"];

/// The values Codex's dialect takes from its configuration.
#[derive(Debug, PartialEq, Eq)]
pub struct DiscoveryConfig {
    /// `project_doc_fallback_filenames`, as given: the dialect drops the
    /// names Codex ignores.
    pub fallbacks: Vec<String>,
    /// `project_root_markers`.
    pub markers: Vec<String>,
    /// `project_doc_max_bytes`.
    pub max_bytes: usize,
    /// Whether the project is marked `trust_level = "untrusted"`.
    pub untrusted: bool,
}

impl Default for DiscoveryConfig {
    fn default() -> DiscoveryConfig {
        DiscoveryConfig {
            fallbacks: Vec::new(),
            markers: DEFAULT_MARKERS.iter().map(|m| (*m).to_string()).collect(),
            max_bytes: DEFAULT_MAX_BYTES,
            untrusted: false,
        }
    }
}

/// The configuration Codex would resolve for an agent started at
/// `place`'s target, with `home` the home directory. A file that is
/// missing or not TOML sets nothing, and neither does a value of the wrong
/// type.
pub fn read(home: &Path, place: &Place) -> DiscoveryConfig {
    let layers: Vec<Table> = [system_folder(), codex_home(home)]
        .iter()
        .filter_map(|folder| table(&folder.join("config.toml")))
        .collect();
    resolve(&layers, place)
}

/// The configuration Codex resolves from the system and user `layers`,
/// lowest first, and the project layers they let it read at `place`.
fn resolve(layers: &[Table], place: &Place) -> DiscoveryConfig {
    let mut config = DiscoveryConfig::default();
    for layer in layers {
        apply_shared(layer, &mut config);
        apply_markers(layer, &mut config);
    }
    if let Some(name) = selected_profile(layers) {
        for profile in layers.iter().filter_map(|layer| profile(layer, &name)) {
            apply_shared(profile, &mut config);
            apply_markers(profile, &mut config);
        }
    }
    let trust = trust(layers, place);
    config.untrusted = trust == Some(Trust::Untrusted);
    // Facts A8: a project's own layers count only when it is trusted.
    if trust == Some(Trust::Trusted) {
        let root = Root::NearestMarker(config.markers.clone());
        for folder in walk(&root, place) {
            if let Some(layer) = table(&folder.join(".codex/config.toml")) {
                apply_shared(&layer, &mut config);
            }
        }
    }
    config
}

/// Facts A2: markers come from every layer but a project's, so a
/// repository cannot move its own root.
fn apply_markers(layer: &Table, config: &mut DiscoveryConfig) {
    if let Some(markers) = layer.get("project_root_markers") {
        config.markers = strings(markers).unwrap_or_else(|| DiscoveryConfig::default().markers);
    }
}

/// Facts A3: the profile `profile` names in the system or user
/// configuration, the later layer's name winning.
fn selected_profile(layers: &[Table]) -> Option<String> {
    layers
        .iter()
        .rev()
        .find_map(|layer| Some(layer.get("profile")?.as_str()?.to_string()))
}

/// The table `[profiles.<name>]` in `layer`, if it has one.
fn profile<'a>(layer: &'a Table, name: &str) -> Option<&'a Table> {
    layer.get("profiles")?.get(name)?.as_table()
}

/// Applies the values any layer may set.
fn apply_shared(layer: &Table, config: &mut DiscoveryConfig) {
    // Facts A1.
    if let Some(names) = layer
        .get("project_doc_fallback_filenames")
        .and_then(strings)
    {
        config.fallbacks = names;
    }
    // Facts A4.
    if let Some(bytes) = layer
        .get("project_doc_max_bytes")
        .and_then(Value::as_integer)
        .and_then(|bytes| usize::try_from(bytes).ok())
    {
        config.max_bytes = bytes;
    }
}

/// A project's trust, as `trust_level` records it.
#[derive(Debug, PartialEq, Eq)]
enum Trust {
    Trusted,
    Untrusted,
}

/// Facts A8: the `projects` entry for the working directory, else for the
/// repository's root, which for a linked worktree is its main checkout's.
/// Intermediate directories are not consulted. A key names its folder
/// through symlinks too. A later layer's entry wins.
fn trust(layers: &[Table], place: &Place) -> Option<Trust> {
    let working = if place.target.is_dir() {
        place.target.to_path_buf()
    } else {
        place.target.parent()?.to_path_buf()
    };
    let repository = main_checkout_of(place.worktree);
    [Some(working), repository]
        .into_iter()
        .flatten()
        .find_map(|folder| {
            layers.iter().rev().find_map(|layer| {
                let projects = layer.get("projects")?.as_table()?;
                projects.iter().find_map(|(key, entry)| {
                    if real_path(Path::new(key)) != folder {
                        return None;
                    }
                    match entry.get("trust_level")?.as_str()? {
                        "trusted" => Some(Trust::Trusted),
                        "untrusted" => Some(Trust::Untrusted),
                        _ => None,
                    }
                })
            })
        })
}

/// A list of strings; `None` when `value` is anything else.
fn strings(value: &Value) -> Option<Vec<String>> {
    value
        .as_array()?
        .iter()
        .map(|item| item.as_str().map(str::to_string))
        .collect()
}

fn table(path: &Path) -> Option<Table> {
    fs::read_to_string(path).ok()?.parse::<Table>().ok()
}

fn system_folder() -> PathBuf {
    #[cfg(debug_assertions)]
    if let Some(folder) = std::env::var_os(SYSTEM_FOLDER_IN_TESTS) {
        return PathBuf::from(folder);
    }
    PathBuf::from(SYSTEM_FOLDER)
}

/// Codex's home folder: the one `CODEX_HOME` names when it is set and not
/// empty, else `~/.codex`. Babylon only reads it.
fn codex_home(home: &Path) -> PathBuf {
    std::env::var_os("CODEX_HOME")
        .filter(|value| !value.is_empty())
        .map_or_else(|| super::folder(home), PathBuf::from)
}

#[cfg(test)]
mod tests {
    use toml::Table;

    use super::{DEFAULT_MARKERS, DiscoveryConfig, resolve};
    use crate::resolver::Place;
    use crate::testing::Temp;

    /// A project at `project` in `temp` with a `.git` folder, whose own
    /// layer sets the fallback names, the budget and the root markers.
    fn project_with_its_own_layer() -> Temp {
        let temp = Temp::new();
        temp.write("project/.git/HEAD", "ref: refs/heads/main\n");
        temp.write(
            "project/.codex/config.toml",
            "project_doc_fallback_filenames = [\"TEAM.md\"]\n\
             project_doc_max_bytes = 5\n\
             project_root_markers = [\".codex-root\"]\n",
        );
        temp
    }

    /// What Codex resolves at the project's top with `user` as the user's
    /// configuration.
    fn resolved(temp: &Temp, user: &str) -> DiscoveryConfig {
        let project = temp.join("project");
        let user: Table = user.parse().expect("TOML");
        resolve(
            &[user],
            &Place {
                worktree: &project,
                target: &project,
                home: temp.path(),
            },
        )
    }

    fn trust_level(temp: &Temp, level: &str) -> String {
        format!(
            "[projects.\"{}\"]\ntrust_level = \"{level}\"\n",
            temp.join("project").display()
        )
    }

    #[test]
    fn a_trusted_projects_layer_sets_the_names_and_budget_but_never_the_markers() {
        let temp = project_with_its_own_layer();
        let config = resolved(&temp, &trust_level(&temp, "trusted"));
        assert_eq!(
            config,
            DiscoveryConfig {
                fallbacks: vec!["TEAM.md".to_string()],
                markers: vec![DEFAULT_MARKERS[0].to_string()],
                max_bytes: 5,
                untrusted: false,
            }
        );
    }

    #[test]
    fn an_untrusted_projects_layer_sets_nothing() {
        let temp = project_with_its_own_layer();
        let config = resolved(&temp, &trust_level(&temp, "untrusted"));
        assert_eq!(
            config,
            DiscoveryConfig {
                untrusted: true,
                ..DiscoveryConfig::default()
            }
        );
    }

    #[test]
    fn a_projects_layer_with_no_trust_record_sets_nothing() {
        let temp = project_with_its_own_layer();
        assert_eq!(resolved(&temp, ""), DiscoveryConfig::default());
    }
}
