//! The TypeScript profile.

use std::cell::OnceCell;
use std::path::Path;
use std::process::Command;

use super::initializer::Initializer;
use super::overlay::{File, Layer};
use super::pipeline::{Problem, Step, read, run};
use super::{Project, name};
use crate::files;

const MANIFEST: &str = "package.json";

pub const LOCKFILE: &str = "pnpm-lock.yaml";

const TOOLS: [&str; 4] = ["oxlint", "oxfmt", "typescript", "vitest"];

/// The type declarations of Node, which are at Node's own major version.
const NODE_TYPES: &str = "@types/node";

/// The scripts of `package.json`, to which the `justfile` delegates.
const SCRIPTS: [(&str, &str); 7] = [
    ("dev", "node src/main.ts"),
    ("build", "tsc --project tsconfig.build.json"),
    ("format", "oxfmt"),
    ("format-check", "oxfmt --check"),
    ("lint", "oxlint"),
    ("typecheck", "tsc"),
    ("test", "vitest run"),
];

/// What a run asks for once and its later steps use again.
#[derive(Default)]
pub struct Latest {
    /// The version of the newest `pnpm`.
    pnpm: OnceCell<String>,
    /// The newest LTS release of Node.
    node: OnceCell<String>,
}

/// The newest `pnpm` that its own release-age rule accepts, which the
/// installed one fetches and runs.
fn newest_pnpm(project: &Project) -> Result<&str, String> {
    ask_once(&project.typescript.pnpm, || {
        let mut pnpm = Command::new("pnpm");
        pnpm.args(["with", "latest", "--version"]);
        at_root(project, &mut pnpm)
    })
}

/// The major version alone, so a project takes its security releases.
fn newest_node(project: &Project) -> Result<&str, String> {
    let version = ask_once(&project.typescript.node, || {
        let mut fnm = Command::new("fnm");
        fnm.args(["ls-remote", "--lts", "--latest"]);
        // `v26.15.1 (Lithium)`
        at_root(project, &mut fnm)
    })?;
    Ok(version.split('.').next().unwrap_or(version))
}

/// The version `ask` is answered with, asked for only the first time.
fn ask_once(
    known: &OnceCell<String>,
    ask: impl Fn() -> Result<String, String>,
) -> Result<&str, String> {
    if known.get().is_none() {
        let said = ask()?;
        let version = said.split_whitespace().next().unwrap_or_default();
        let version = version.strip_prefix('v').unwrap_or(version);
        if !version.starts_with(|c: char| c.is_ascii_digit()) {
            return Err(format!("this is no version: {said}"));
        }
        known.get_or_init(|| version.to_string());
    }
    known.get().map(String::as_str).ok_or_else(String::new)
}

/// Runs `command` in the projects root: `pnpm` follows the manifest of the
/// folder it runs in, and the one `babylon` was called from is another
/// project's.
fn at_root(project: &Project, command: &mut Command) -> Result<String, String> {
    let root = project.folder.parent().unwrap_or(Path::new("/"));
    if !root.is_dir() {
        return Err(format!("{} is not a folder", root.display()));
    }
    read(command.current_dir(root), "")
}

/// Refuses the one name with which `pnpm` cannot work, and asks for the
/// newest versions while nothing is created yet. A project that has its
/// manifest passed.
pub const VERSIONS: Step = Step {
    name: "versions",
    line: |_| "find the latest `pnpm` and the latest LTS release of Node".to_string(),
    done: |project| {
        Ok(project.folder.join(MANIFEST).is_file() || project.typescript.node.get().is_some())
    },
    act: |project| {
        if project.name == "node_modules" {
            let reason = "pnpm keeps that name for the packages it installs";
            return Err(Problem::Refused(name::refusal(&project.name, reason)));
        }
        newest_pnpm(project)?;
        newest_node(project)?;
        Ok(())
    },
};

/// `pnpm`'s own initializer, which declares the `pnpm` that runs it. Without
/// `--bare` it adds a license, an entry point and a failing test script.
pub const INITIALIZER: Initializer = Initializer {
    line: "run `pnpm init` in it, which declares that `pnpm`",
    manifest: MANIFEST,
    command: |project| {
        let mut command = Command::new("pnpm");
        command.args(["with", newest_pnpm(project)?]).args([
            "--ignore-workspace",
            "init",
            "--bare",
        ]);
        Ok(command)
    },
};

pub const LAYER: Layer = Layer {
    files: &[
        File {
            path: ".node-version",
            text: "PROJECT_NODE\n",
        },
        File {
            path: ".oxlintrc.json",
            text: include_str!("overlays/typescript/.oxlintrc.json"),
        },
        File {
            path: ".oxfmtrc.json",
            text: include_str!("overlays/typescript/.oxfmtrc.json"),
        },
        File {
            path: "tsconfig.json",
            text: include_str!("overlays/typescript/tsconfig.json"),
        },
        File {
            path: "tsconfig.build.json",
            text: include_str!("overlays/typescript/tsconfig.build.json"),
        },
        File {
            path: "vitest.config.ts",
            text: include_str!("overlays/typescript/vitest.config.ts"),
        },
        File {
            path: "src/main.ts",
            text: include_str!("overlays/typescript/src/main.ts"),
        },
        File {
            path: "src/greeting.ts",
            text: include_str!("overlays/typescript/src/greeting.ts"),
        },
        File {
            path: "tests/greeting.test.ts",
            text: include_str!("overlays/typescript/tests/greeting.test.ts"),
        },
    ],
    ignored: include_str!("overlays/typescript/gitignore"),
    fill: |project, text| {
        let text = text
            .replace(
                "PROJECT_SETTINGS\n",
                include_str!("overlays/typescript/settings.just"),
            )
            .replace(
                "PROJECT_RECIPES\n",
                include_str!("overlays/typescript/recipes.just"),
            )
            .replace(
                "PROJECT_INSTALL\n",
                include_str!("overlays/typescript/install.sh"),
            )
            .replace("PROJECT_TOOLS", "fnm pnpm")
            // `oxfmt` leaves out the files it has no format for.
            .replace("PROJECT_FORMATTED", "*")
            .replace("PROJECT_CODE", "*.{ts,tsx,mts,cts,js,jsx,mjs,cjs}");
        if !text.contains("PROJECT_NODE") {
            return Ok(text);
        }
        Ok(text.replace("PROJECT_NODE", newest_node(project)?))
    },
};

/// Sets what `pnpm init` leaves out and the manifest lacks.
pub const MANIFEST_FIELDS: Step = Step {
    name: "manifest",
    line: |_| "run `pnpm pkg set` in it, for its name and the scripts it lacks".to_string(),
    done: |project| Ok(missing_fields(project)?.is_empty()),
    act: |project| {
        run(pnpm(project)
            .args(["pkg", "set", "--json"])
            .args(missing_fields(project)?))?;
        Ok(())
    },
};

/// The fields the manifest lacks, as `pnpm pkg set --json` takes them.
fn missing_fields(project: &Project) -> Result<Vec<String>, String> {
    let manifest = manifest(project)?;
    let own = [
        ("name", format!("\"{}\"", project.name)),
        ("version", "\"0.1.0\"".to_string()),
        ("private", "true".to_string()),
    ];
    let own = own
        .into_iter()
        .filter(|(key, _)| manifest.get(key).is_none())
        .map(|(key, value)| format!("{key}={value}"));
    let scripts = SCRIPTS
        .into_iter()
        .filter(|(key, _)| manifest["scripts"].get(key).is_none())
        .map(|(key, value)| format!("scripts.{key}=\"{value}\""));
    Ok(own.chain(scripts).collect())
}

/// Adds the development tools through `pnpm`, which writes the lockfile too.
/// It installs nothing: that is `just setup`'s work.
pub const DEPENDENCIES: Step = Step {
    name: "dependencies",
    line: |_| {
        "run `pnpm add -D` in it, for the latest oxlint, oxfmt, typescript and vitest, and the \
         types of its Node"
            .to_string()
    },
    done: |project| {
        let lockfile = project.folder.join(LOCKFILE);
        Ok(missing_tools(project)?.is_empty() && lockfile.is_file())
    },
    act: |project| {
        let missing = missing_tools(project)?;
        let mut command = pnpm(project);
        if missing.is_empty() {
            command.arg("install");
        } else {
            command.args(["add", "-D"]).args(missing);
        }
        run(command.arg("--lockfile-only"))?;
        Ok(())
    },
};

/// The development tools the manifest does not name yet, as `pnpm add` takes
/// them. One it names stays as it is, whatever the version.
fn missing_tools(project: &Project) -> Result<Vec<String>, String> {
    let manifest = manifest(project)?;
    let lacks = |tool: &str| {
        ["dependencies", "devDependencies"]
            .iter()
            .all(|group| manifest[group].get(tool).is_none())
    };
    let mut missing: Vec<String> = TOOLS
        .into_iter()
        .filter(|tool| lacks(tool))
        .map(str::to_string)
        .collect();
    if lacks(NODE_TYPES) {
        let node = files::read(&project.folder.join(".node-version"))?.unwrap_or_default();
        let node = String::from_utf8_lossy(&node);
        let major = node.trim().trim_start_matches('v').split('.').next();
        missing.push(match major {
            Some(major) if major.parse::<u32>().is_ok() => format!("{NODE_TYPES}@{major}"),
            _ => NODE_TYPES.to_string(),
        });
    }
    Ok(missing)
}

/// The project's manifest; an empty one where there is none, as in a dry run.
fn manifest(project: &Project) -> Result<serde_json::Value, String> {
    let path = project.folder.join(MANIFEST);
    let Some(text) = files::read(&path)? else {
        return Ok(serde_json::Value::Null);
    };
    serde_json::from_slice(&text)
        .map_err(|error| format!("cannot read {}: {error}", path.display()))
}

/// The `pnpm` the project declares: the installed one fetches and runs it.
fn pnpm(project: &Project) -> Command {
    let mut command = Command::new("pnpm");
    command.current_dir(&project.folder);
    command
}
