//! The rule table of command policy: the rivals of each declared manager,
//! and what to run instead of each of their commands.
//!
//! A command that is not in the table passes. Commands and flags are as the
//! managers' own help gives them.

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
    /// Other flags that take the next word as their value. Those that no
    /// equivalent knows matter only where the value would be taken for
    /// something to install.
    with_value: &'static [&'static str],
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

impl Rival {
    pub fn command(&self, name: &str) -> Option<&'static Command> {
        self.commands
            .iter()
            .find(|command| command.names.contains(&name))
    }

    /// Whether `flag` names something to install, in the next word or in the
    /// same one: `-r a.txt`, `-ra.txt` or `--requirement=a.txt`.
    pub fn adds(&self, flag: &str) -> bool {
        self.adding.iter().any(|adding| {
            let rest = flag.strip_prefix(adding);
            rest.is_some_and(|rest| rest.is_empty() || adding.len() == 2 || rest.starts_with('='))
        })
    }

    /// Whether the word after `flag` is its value.
    pub fn takes_value(&self, flag: &str) -> bool {
        self.adding.contains(&flag) || self.with_value.contains(&flag)
    }

    /// Whether `flag`, as the command gets it, exempts the command or could:
    /// a variable in its name can make it any flag, and several short flags
    /// can stand in one word (`-Dg`).
    pub fn exempts(&self, flag: &str) -> bool {
        let name = flag.split('=').next().unwrap_or(flag);
        let is_short = !name.starts_with("--");
        name.contains(['$', '`'])
            || self.exempt.iter().any(|exempt| {
                *exempt == name || is_short && exempt.len() == 2 && name[1..].contains(&exempt[1..])
            })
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
            "-w",
            "--workspace",
            "--registry",
            "--loglevel",
        ],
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
            "-t",
            "--target",
            "--prefix",
            "--root",
            "--python",
            "--dry-run",
            "-h",
            "--help",
        ],
        adding: &["-r", "--requirement", "-e", "--editable"],
        with_value: &[],
        commands: &[Command {
            names: &["install"],
            bare: Equivalent {
                command: "uv sync",
                flags: &[("-q", "-q"), ("--quiet", "--quiet")],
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
