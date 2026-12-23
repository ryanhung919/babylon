//! The TypeScript profile.

use std::cell::OnceCell;
use std::process::Command;

use super::initializer::Initializer;
use super::overlay::{File, Layer};
use super::pipeline::{Problem, Step, ask_once, read, run};
use super::{Framework, Project, name, nextjs};
use crate::files;

pub const MANIFEST: &str = "package.json";

pub const LOCKFILE: &str = "pnpm-lock.yaml";

const TOOLS: [&str; 4] = ["oxlint", "oxfmt", "typescript", "vitest"];

fn tools(project: &Project) -> &'static [&'static str] {
    match project.framework {
        Some(Framework::NextJs) => &nextjs::TOOLS,
        _ => &TOOLS,
    }
}

/// The type declarations of Node, which are at Node's own major version.
pub const NODE_TYPES: &str = "@types/node";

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

fn scripts(project: &Project) -> &'static [(&'static str, &'static str)] {
    match project.framework {
        Some(Framework::NextJs) => &nextjs::SCRIPTS,
        _ => &SCRIPTS,
    }
}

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
pub fn newest_pnpm(project: &Project) -> Result<&str, String> {
    ask_once(&project.typescript.pnpm, || {
        let mut pnpm = Command::new("pnpm");
        pnpm.args(["with", "latest", "--version"]);
        read(pnpm.current_dir(project.root()?), "")
    })
}

/// `26.15.1`
pub fn newest_node_release(project: &Project) -> Result<&str, String> {
    ask_once(&project.typescript.node, || {
        let mut fnm = Command::new("fnm");
        fnm.args(["ls-remote", "--lts", "--latest"]);
        // `v26.15.1 (Lithium)`
        read(fnm.current_dir(project.root()?), "")
    })
}

/// The major version alone, so a project takes its security releases.
fn newest_node(project: &Project) -> Result<&str, String> {
    let version = newest_node_release(project)?;
    Ok(version.split('.').next().unwrap_or(version))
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
    commands: |project| {
        let mut command = pnpm_init_with(project)?;
        command.args(["init", "--bare"]);
        Ok(vec![command])
    },
};

/// The newest `pnpm`, for an initializer: a `pnpm-workspace.yaml` in a
/// folder above has no say.
pub fn pnpm_init_with(project: &Project) -> Result<Command, String> {
    let mut command = Command::new("pnpm");
    command.args(["with", newest_pnpm(project)?, "--ignore-workspace"]);
    Ok(command)
}

pub const LAYER: Layer = Layer {
    files: &[File {
        path: ".node-version",
        text: "PROJECT_NODE\n",
    }],
    ignored: include_str!("overlays/typescript/gitignore"),
    settings: include_str!("overlays/typescript/settings.just"),
    recipes: include_str!("overlays/typescript/recipes.just"),
    install: include_str!("overlays/typescript/install.sh"),
    fill: |project, text| {
        let text = text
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

/// The code of a project without a framework, and the settings that fit it.
pub const PLAIN: Layer = Layer {
    files: &[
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
    ..Layer::EMPTY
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
    let scripts = scripts(project)
        .iter()
        .filter(|(key, _)| manifest["scripts"].get(key).is_none())
        .map(|(key, value)| format!("scripts.{key}=\"{value}\""));
    Ok(own.chain(scripts).collect())
}

/// Adds the development tools through `pnpm`, which writes the lockfile too.
/// It installs nothing: that is `just setup`'s work.
pub const DEPENDENCIES: Step = Step {
    name: "dependencies",
    line: |project| {
        let (last, first) = tools(project).split_last().unwrap_or((&"", &[]));
        format!(
            "run `pnpm add -D` in it, for the latest {} and {last}, and the types of its Node",
            first.join(", ")
        )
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
    let mut missing: Vec<String> = tools(project)
        .iter()
        .filter(|tool| lacks(tool))
        .map(|tool| tool.to_string())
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
