//! The Rust profile (ADR 0014).

use std::cell::OnceCell;
use std::process::Command;

use super::initializer::Initializer;
use super::overlay::{File, Layer};
use super::pipeline::{Problem, Step, ask_once, read, run};
use super::{Project, name};
use crate::files;

const MANIFEST: &str = "Cargo.toml";

pub const LOCKFILE: &str = "Cargo.lock";

const TOOLCHAIN_FILE: &str = "rust-toolchain.toml";

/// Rust's own list of what its latest stable release is made of.
const CHANNEL: &str = "https://static.rust-lang.org/dist/channel-rust-stable.toml";

/// What a run asks for once and its later steps use again.
#[derive(Default)]
pub struct Latest {
    /// The Rust the project is built with: `1.100.1`, or the channel the
    /// owner's toolchain file names, such as `stable`.
    rust: OnceCell<String>,
}

/// The Rust the owner's toolchain file names, where there is one already,
/// else the latest stable release.
fn rust(project: &Project) -> Result<&str, String> {
    let path = project.folder.join(TOOLCHAIN_FILE);
    if let Some(text) = files::read(&path)? {
        let channel = value(&text, &["toolchain", "channel"]).ok_or_else(|| {
            format!(
                "{} names no Rust: it has no `channel` under `[toolchain]`",
                path.display()
            )
        })?;
        return Ok(project.rust.rust.get_or_init(|| channel));
    }
    ask_once(&project.rust.rust, || {
        let mut curl = Command::new("curl");
        curl.args(["--proto", "=https", "--tlsv1.2", "-sSfL", CHANNEL]);
        // `1.100.1 (20ddd0171 2026-11-25)`
        value(
            read(curl.current_dir(project.root()?), "")?.as_bytes(),
            &["pkg", "rust", "version"],
        )
        .ok_or_else(|| format!("{CHANNEL} names no version of Rust"))
    })
}

/// The text at `keys` in the TOML `text`, if it has one there.
fn value(text: &[u8], keys: &[&str]) -> Option<String> {
    let table: toml::Table = std::str::from_utf8(text).ok()?.parse().ok()?;
    let (last, tables) = keys.split_last()?;
    let table = tables
        .iter()
        .try_fold(&table, |table, key| table.get(*key)?.as_table())?;
    Some(table.get(*last)?.as_str()?.to_string())
}

/// Installs the Rust the project is built with, leaving `rustup` itself as
/// it is, and refuses a name that its `cargo` refuses. A project that has
/// its manifest passed.
pub const TOOLCHAIN: Step = Step {
    name: "toolchain",
    line: |project| {
        format!(
            "check that `cargo` takes the name `{}`, that of the latest stable Rust, which \
             `rustup` installs where it is missing",
            project.name
        )
    },
    done: |project| Ok(project.folder.join(MANIFEST).is_file() || project.rust.rust.get().is_some()),
    act: |project| {
        let rust = rust(project)?;
        run(Command::new("rustup")
            .args(["toolchain", "install", rust, "--no-self-update"])
            .args(["--profile", "minimal"])
            .args(["--component", "clippy", "--component", "rustfmt"]))?;
        if let Some(reason) = refused(project, rust)? {
            return Err(Problem::Refused(name::refusal(&project.name, &reason)));
        }
        Ok(())
    },
};

/// A folder that cannot be created, as `/dev/null` is no folder.
const NOWHERE: &str = "/dev/null/x";

/// Why `cargo` refuses the project's name, if it does. It checks the name
/// before it creates the folder, so [`NOWHERE`] leaves nothing behind, and
/// `cargo` failing to create that one is how it takes the name. Any other
/// failure is an error.
fn refused(project: &Project, rust: &str) -> Result<Option<String>, String> {
    let mut cargo = cargo_init(project, rust);
    cargo.arg(NOWHERE).current_dir(project.root()?);
    let Err(failure) = read(&mut cargo, "") else {
        return Ok(None);
    };
    // The first line is the command, which names the folder too.
    let (_, said) = failure.split_once('\n').unwrap_or_default();
    // ... `/dev/null/x` ... Not a directory (os error 20)
    if said.contains(NOWHERE) && said.ends_with("(os error 20)") {
        return Ok(None);
    }
    // error: invalid package name `fn`: it is a Rust keyword
    let problem = format!("invalid package name `{}`: ", project.name);
    match said.split_once(&problem) {
        Some((_, reason)) => Ok(reason.lines().next().map(str::to_string)),
        None => Err(failure),
    }
}

/// `cargo`'s own initializer, run by the project's Rust, which starts a
/// project on its latest edition. It creates no repository, which the step
/// before did.
fn cargo_init(project: &Project, rust: &str) -> Command {
    let mut command = Command::new("cargo");
    command
        .arg(format!("+{rust}"))
        .args(["init", "--bin", "--vcs", "none"])
        .args(["--name", &project.name]);
    command
}

pub const INITIALIZER: Initializer = Initializer {
    line: "run `cargo init` in it, for a program on the latest edition of that Rust",
    manifest: MANIFEST,
    commands: |project| Ok(vec![cargo_init(project, rust(project)?)]),
};

pub const LAYER: Layer = Layer {
    files: &[
        File {
            path: TOOLCHAIN_FILE,
            text: include_str!("overlays/rust/project-toolchain.toml"),
        },
        File {
            path: ".cargo/config.toml",
            text: include_str!("overlays/rust/.cargo/config.toml"),
        },
        File {
            path: "tests/main.rs",
            text: include_str!("overlays/rust/tests/main.rs"),
        },
    ],
    ignored: include_str!("overlays/rust/gitignore"),
    settings: include_str!("overlays/rust/settings.just"),
    recipes: include_str!("overlays/rust/recipes.just"),
    install: include_str!("overlays/rust/install.sh"),
    fill: |project, text| {
        let text = text
            .replace("PROJECT_TOOLS", "rustup cargo-nextest")
            .replace("PROJECT_FORMATTED", "*.rs")
            .replace(
                "PROJECT_CODE",
                "{*.rs,*Cargo.toml,Cargo.lock,rust-toolchain.toml}",
            );
        if !text.contains("PROJECT_RUST") {
            return Ok(text);
        }
        Ok(text.replace("PROJECT_RUST", rust(project)?))
    },
};

/// Writes the lockfile, which `cargo init` leaves to the first build.
pub const DEPENDENCIES: Step = Step {
    name: "dependencies",
    line: |_| "run `cargo generate-lockfile` in it".to_string(),
    done: |project| Ok(project.folder.join(LOCKFILE).is_file()),
    act: |project| {
        run(Command::new("cargo")
            .arg("generate-lockfile")
            .current_dir(&project.folder))?;
        Ok(())
    },
};
