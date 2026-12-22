//! The rule table of command policy: the rivals of each declared manager,
//! and what to run instead of each of their commands.
//!
//! A command that is not in the table passes. Commands and flags are as the
//! managers' own help gives them.

use std::iter;

use crate::projects::PackageManager;

/// A manager's command-line program, and how a project that declares
/// another manager does what it does.
pub struct Rival {
    /// The manager of the projects that refuse it.
    pub declared: PackageManager,
    /// Its command word.
    pub program: &'static str,
    /// The flags with which a command does not install into the project:
    /// into the machine or another folder, or not at all. It passes.
    exempt: &'static [&'static str],
    /// The flags whose value is something to install.
    adding: &'static [&'static str],
    /// Other flags that take a value.
    with_value: &'static [&'static str],
    /// Flags that take none and that no equivalent knows. After a flag in
    /// none of these lists the next word may be its value.
    switches: &'static [&'static str],
    /// The flag of a bare equivalent that names one extra of the project,
    /// where this manager installs those by its folder (`.[dev]`).
    pub extra: Option<&'static str>,
    commands: &'static [Command],
}

/// A subcommand and what to run instead of it.
pub struct Command {
    /// Its name and aliases.
    names: &'static [&'static str],
    /// With nothing named to install.
    pub bare: Equivalent,
    /// With something named to install, if the subcommand takes that.
    pub adding: Option<Equivalent>,
}

pub struct Equivalent {
    pub command: &'static str,
    /// Each flag of the rival that is known here, with the equivalent's own;
    /// empty where the equivalent needs none.
    pub flags: &'static [(&'static str, &'static str)],
}

/// What a word that starts with `-` says to a rival's command.
pub struct Flag<'a> {
    /// Whether its value is something to install.
    pub adds: bool,
    pub value: Value<'a>,
}

/// Where the value of a flag is.
pub enum Value<'a> {
    /// In the same word: `--editable=.` or `-e.`.
    Joined(&'a str),
    /// In the next word.
    Next,
    /// It takes none.
    None,
    /// The table does not know the flag, so perhaps in the next word.
    Unsure,
}

impl Rival {
    pub fn command(&self, name: &str) -> Option<&'static Command> {
        self.commands
            .iter()
            .find(|command| command.names.contains(&name))
    }

    /// Reads `word`, a flag as the command gets it. `None` when it exempts
    /// the command or could: a variable in its name can make it any flag.
    pub fn flag<'a>(&self, word: &'a str) -> Option<Flag<'a>> {
        if word.starts_with("--") {
            let (name, joined) = match word.split_once('=') {
                Some((name, value)) => (name, Some(value)),
                None => (word, None),
            };
            return self.named(&name[1..], joined);
        }
        // Several short flags can stand in one word (`-Dg`). The first that
        // takes a value ends them: what follows in the word is the value.
        let mut last = Flag {
            adds: false,
            value: Value::None,
        };
        for (at, letter) in word.char_indices().skip(1) {
            if letter == '=' {
                break;
            }
            let end = at + letter.len_utf8();
            let joined = Some(&word[end..]).filter(|rest| !rest.is_empty());
            last = self.named(&word[at..end], None)?;
            if let (Value::Next, Some(joined)) = (&last.value, joined) {
                last.value = Value::Joined(joined);
                break;
            }
        }
        Some(last)
    }

    /// The flag `name`, given without its first `-`, and the value `joined`
    /// to it with a `=`. `None` as in [`Rival::flag`].
    fn named<'a>(&self, name: &str, joined: Option<&'a str>) -> Option<Flag<'a>> {
        let is_in = |flags: &[&str]| flags.iter().any(|flag| flag[1..] == *name);
        if name.contains(['$', '`']) || is_in(self.exempt) {
            return None;
        }
        let adds = is_in(self.adding);
        let mut equivalents = self
            .commands
            .iter()
            .flat_map(|command| iter::once(&command.bare).chain(&command.adding));
        let value = if let Some(joined) = joined {
            Value::Joined(joined)
        } else if adds || is_in(self.with_value) {
            Value::Next
        } else if name == "-"
            || is_in(self.switches)
            || equivalents.any(|one| one.flags.iter().any(|(flag, _)| flag[1..] == *name))
        {
            // `--` alone ends the flags.
            Value::None
        } else {
            Value::Unsure
        };
        Some(Flag { adds, value })
    }
}

pub static RIVALS: [Rival; 2] = [
    Rival {
        declared: PackageManager::Pnpm,
        program: "npm",
        exempt: &[
            "-g",
            "--global",
            "--location",
            "-C",
            "--prefix",
            "--dry-run",
            "-h",
            "--help",
        ],
        adding: &[],
        with_value: &[
            "--omit",
            "--include",
            "--only",
            "--also",
            "-w",
            "--workspace",
            "--install-strategy",
            "--cpu",
            "--os",
            "--libc",
            "--before",
            "--enjoy-by",
            "--min-release-age",
            "--min-release-age-exclude",
            "--allow-directory",
            "--allow-file",
            "--allow-git",
            "--allow-remote",
            "--allow-scripts",
            "-L",
            "--registry",
            "--replace-registry-host",
            "--cache",
            "--userconfig",
            "--globalconfig",
            "--loglevel",
            "--logs-dir",
            "--logs-max",
            "--tag",
            "--save-prefix",
            "--scope",
            "--lockfile-version",
            "--audit-level",
            "--depth",
            "--script-shell",
            "--node-options",
            "--user-agent",
            "--umask",
            "--git",
            "--maxsockets",
            "--fetch-retries",
            "--fetch-retry-factor",
            "--fetch-retry-maxtimeout",
            "--fetch-retry-mintimeout",
            "--fetch-timeout",
            "--proxy",
            "--https-proxy",
            "--noproxy",
            "--local-address",
            "--ca",
            "--cafile",
            "--cert",
            "--key",
            "--otp",
            "--auth-type",
            "--color",
        ],
        switches: &[
            "--no-save",
            "--no-package-lock",
            "--no-optional",
            "--no-bin-links",
            "--no-progress",
            "--no-color",
            "--audit",
            "--fund",
            "--package-lock",
            "--package-lock-only",
            "--bin-links",
            "--progress",
            "-f",
            "--force",
            "--legacy-peer-deps",
            "--strict-peer-deps",
            "--prefer-dedupe",
            "--prefer-offline",
            "--prefer-online",
            "--offline",
            "--foreground-scripts",
            "--install-links",
            "--workspaces",
            "--engine-strict",
            "--strict-ssl",
            "--strict-allow-scripts",
            "--dangerously-allow-all-scripts",
            "--production",
            "--dev",
            "-B",
            "--save-bundle",
            "--legacy-bundling",
            "--global-style",
            "--json",
            "--long",
            "-l",
            "--parseable",
            "-p",
            "--timing",
            "--yes",
            "-y",
            "--all",
            "-a",
            "-d",
            "--verbose",
            "-s",
            "--silent",
            "-q",
            "--quiet",
        ],
        extra: None,
        commands: &[
            Command {
                names: &[
                    "install", "add", "i", "in", "ins", "inst", "insta", "instal", "isnt", "isnta",
                    "isntal", "isntall",
                ],
                bare: Equivalent {
                    command: "pnpm install",
                    flags: NPM_INSTALL_FLAGS,
                },
                adding: Some(Equivalent {
                    command: "pnpm add",
                    flags: &[
                        ("-D", "-D"),
                        ("--save-dev", "--save-dev"),
                        ("-E", "-E"),
                        ("--save-exact", "--save-exact"),
                        ("-O", "-O"),
                        ("--save-optional", "--save-optional"),
                        ("-P", "-P"),
                        ("--save-prod", "--save-prod"),
                        ("--save-peer", "--save-peer"),
                        ("-S", ""),
                        ("--save", ""),
                        ("--ignore-scripts", "--ignore-scripts"),
                        ("--no-audit", ""),
                        ("--no-fund", ""),
                    ],
                }),
            },
            Command {
                names: &[
                    "ci",
                    "clean-install",
                    "ic",
                    "install-clean",
                    "isntall-clean",
                ],
                bare: Equivalent {
                    command: "pnpm install --frozen-lockfile",
                    flags: NPM_INSTALL_FLAGS,
                },
                adding: None,
            },
        ],
    },
    Rival {
        declared: PackageManager::Uv,
        program: "pip",
        exempt: &[
            "--user",
            "--break-system-packages",
            "-t",
            "--target",
            "--prefix",
            "--root",
            "--python",
            "--dry-run",
            "-h",
            "--help",
        ],
        adding: &[
            "-r",
            "--requirement",
            "--requirements-from-script",
            "-e",
            "--editable",
        ],
        with_value: &[
            "-c",
            "--constraint",
            "--build-constraint",
            "--group",
            "--platform",
            "--python-version",
            "--implementation",
            "--abi",
            "--src",
            "--upgrade-strategy",
            "-C",
            "--config-settings",
            "--progress-bar",
            "--root-user-action",
            "--report",
            "--all-releases",
            "--only-final",
            "--no-binary",
            "--only-binary",
            "-i",
            "--index-url",
            "--extra-index-url",
            "-f",
            "--find-links",
            "--refresh-package",
            "--uploaded-prior-to",
            "--log",
            "--keyring-provider",
            "--proxy",
            "--retries",
            "--timeout",
            "--exists-action",
            "--trusted-host",
            "--cert",
            "--client-cert",
            "--cache-dir",
            "--use-feature",
            "--use-deprecated",
            "--resume-retries",
        ],
        switches: &[
            "--no-deps",
            "--only-deps",
            "-U",
            "--upgrade",
            "--force-reinstall",
            "-I",
            "--ignore-installed",
            "--ignore-requires-python",
            "--no-build-isolation",
            "--check-build-dependencies",
            "--compile",
            "--no-compile",
            "--no-warn-script-location",
            "--no-warn-conflicts",
            "--require-hashes",
            "--no-require-hashes",
            "--no-clean",
            "--pre",
            "--prefer-binary",
            "--no-index",
            "--debug",
            "--isolated",
            "--require-virtualenv",
            "-v",
            "--verbose",
            "--no-input",
            "--no-proxy-env",
            "--no-cache-dir",
            "--disable-pip-version-check",
            "--no-color",
        ],
        extra: Some("--extra"),
        commands: &[Command {
            names: &["install"],
            bare: Equivalent {
                command: "uv sync",
                flags: &[("-q", "-q"), ("--quiet", "--quiet"), ("--group", "--group")],
            },
            adding: Some(Equivalent {
                command: "uv add",
                flags: &[
                    ("-r", "-r"),
                    ("--requirement", "-r"),
                    ("-q", "-q"),
                    ("--quiet", "--quiet"),
                ],
            }),
        }],
    },
];

/// The flags of an npm install that names no package. pnpm audits nothing
/// and asks for no funds as it installs.
const NPM_INSTALL_FLAGS: &[(&str, &str)] = &[
    ("--ignore-scripts", "--ignore-scripts"),
    ("--no-audit", ""),
    ("--no-fund", ""),
];
