//! The commands that start a project by hand (ADR 0015), and how each reads
//! its arguments up to the folder it starts one in.
//!
//! `npx` is not one, whatever it runs (ADR 0012).

use super::*;
use crate::init::{Framework, Profile, Stack};

/// A command that starts a project.
struct Initializer {
    program: &'static Program,
    names: &'static [&'static str],
    starter: Starter,
    profile: Profile,
}

/// Whether the first word after the command names a starter kit.
#[derive(Clone, Copy, PartialEq)]
enum Starter {
    Never,
    Optional,
    /// Without one the command fails and makes nothing: it passes.
    Required,
}

/// A command that starts a project, as it is written.
pub struct Scaffold<'w, 'a> {
    /// The subcommand: `init`.
    pub command: &'a str,
    pub stack: Stack,
    pub folder: Folder<'w, 'a>,
}

/// Where a project is started.
pub enum Folder<'w, 'a> {
    /// In the folder the command runs in.
    Here,
    Named(&'w Word<'a>),
    /// In the folder the command runs in or in any of these: a flag that is
    /// not known came before them, which one may be the value of.
    AnyOf(Vec<&'w Word<'a>>),
}

static UV: Program = Program {
    names: &[&["uv"]],
    exempt: &[
        "--script",
        "--directory",
        "--project",
        "-h",
        "--help",
        "-V",
        "--version",
    ],
    with_value: &[
        "--name",
        "--description",
        "--vcs",
        "--build-backend",
        "--author-from",
        "-p",
        "--python",
        "--cache-dir",
        "--color",
        "--allow-insecure-host",
        "--config-file",
    ],
    switches: &[
        "--bare",
        "--package",
        "--no-package",
        "--app",
        "--lib",
        "--no-description",
        "--no-readme",
        "--no-pin-python",
        "--no-workspace",
        "--managed-python",
        "--no-managed-python",
        "--no-python-downloads",
        "-n",
        "--no-cache",
        "-q",
        "--quiet",
        "-v",
        "--verbose",
        "--system-certs",
        "--offline",
        "--no-progress",
        "--no-config",
    ],
    ..PROGRAM
};

static CARGO: Program = Program {
    names: &[&["cargo"]],
    exempt: &["-C", "-h", "--help", "-V", "--version", "--list"],
    with_value: &[
        "--vcs",
        "--edition",
        "--name",
        "--registry",
        "--color",
        "--config",
        "-Z",
    ],
    switches: &[
        "--bin",
        "--lib",
        "-v",
        "--verbose",
        "-q",
        "--quiet",
        "--locked",
        "--offline",
        "--frozen",
    ],
    ..PROGRAM
};

const fn javascript(
    program: &'static Program,
    names: &'static [&'static str],
    starter: Starter,
) -> Initializer {
    Initializer {
        program,
        names,
        starter,
        profile: Profile::TypeScript,
    }
}

/// `yarn create` is here because `pnpm create`, which is named instead of it,
/// would be refused.
static INITIALIZERS: &[Initializer] = &[
    Initializer {
        program: &UV,
        names: &["init"],
        starter: Starter::Never,
        profile: Profile::Python,
    },
    Initializer {
        program: &CARGO,
        names: &["new", "init"],
        starter: Starter::Never,
        profile: Profile::Rust,
    },
    javascript(&javascript::PNPM, &["init"], Starter::Never),
    javascript(&javascript::PNPM, &["create"], Starter::Required),
    javascript(&javascript::NPM, javascript::NPM_CREATE, Starter::Optional),
    javascript(&javascript::YARN, &["create"], Starter::Required),
];

/// What `program` with `arguments` starts. `None` when it starts no project,
/// or it is not sure.
pub fn project_started_by<'w, 'a>(
    program: &str,
    arguments: &'w [Word<'a>],
) -> Option<Scaffold<'w, 'a>> {
    let mut each = INITIALIZERS.iter();
    each.find_map(|one| one.read(one.program.arguments(program, arguments)?))
}

impl Initializer {
    fn read<'w, 'a>(&self, arguments: &'w [Word<'a>]) -> Option<Scaffold<'w, 'a>> {
        let mut words = arguments.iter();
        // `cargo +nightly new`.
        let is_toolchain =
            |word: &&Word| self.profile == Profile::Rust && word.raw.starts_with('+');
        if arguments.first().as_ref().is_some_and(is_toolchain) {
            words.next();
        }
        let mut framework = None;
        let mut command = None;
        let mut starter = self.starter;
        let mut is_sure = true;
        let mut named = None;
        let mut others = Vec::new();
        while let Some(word) = words.next() {
            let text = word.text();
            if text.starts_with('-') {
                match self.program.flag(&text, &|_| false)?.value {
                    Value::Next => drop(words.next()),
                    Value::Unsure if command.is_none() => return None,
                    Value::Unsure => is_sure = false,
                    Value::Joined(_) | Value::None => {}
                }
            } else if command.is_none() {
                if !self.names.contains(&&*text) {
                    return None;
                }
                command = Some(word.raw);
            } else if starter != Starter::Never && is_sure {
                if word.expands {
                    return None;
                }
                let name = text.split('@').next().unwrap_or_default();
                if matches!(name, "next-app" | "create-next-app") {
                    framework = Some(Framework::NextJs);
                }
                starter = Starter::Never;
            } else if is_sure && named.is_none() {
                named = Some(word);
            } else {
                others.push(word);
            }
        }
        if starter == Starter::Required && others.is_empty() {
            return None;
        }
        let folder = match named {
            Some(word) => Folder::Named(word),
            None if is_sure => Folder::Here,
            None => Folder::AnyOf(others),
        };
        Some(Scaffold {
            command: command?,
            stack: (self.profile, framework),
            folder,
        })
    }
}
