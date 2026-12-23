//! FastAPI, on the Python profile.

use super::initializer::Initializer;
use super::overlay::{File, Layer};
use super::pipeline::{Step, run};
use super::python::{self, module, requirements, script, uv_in, uv_init};

/// With its command-line program and the client its tests use.
pub const PACKAGE: &str = "fastapi[standard]";

/// `uv`'s own, without the program it writes for a plain project: the
/// application is what a FastAPI project runs.
pub const INITIALIZER: Initializer = Initializer {
    line: "run `uv init --bare` in it, for a package on that Python without code",
    manifest: python::MANIFEST,
    commands: |project| {
        let mut command = uv_init(project)?;
        command.args(["--bare", "--pin-python"]);
        Ok(vec![command])
    },
};

pub const LAYER: Layer = Layer {
    files: &[
        File {
            path: "src/PROJECT_MODULE/__init__.py",
            text: "",
        },
        File {
            path: "src/PROJECT_MODULE/main.py",
            text: include_str!("overlays/fastapi/src/main.py"),
        },
        File {
            path: "tests/test_main.py",
            text: include_str!("overlays/fastapi/tests/test_main.py"),
        },
    ],
    fill: |project, text| {
        // Named, as the program looks for an application in no `src/`.
        let dev = format!(
            "uv run fastapi dev --entrypoint {}.main:app",
            module(&script(&project.name))
        );
        Ok(text.replace("PROJECT_DEV", &dev))
    },
    ..Layer::EMPTY
};

pub const DEPENDENCY: Step = Step {
    name: "framework",
    line: |_| "run `uv add` in it, for the latest FastAPI".to_string(),
    done: |project| {
        let named = requirements(project, &["project", "dependencies"])?;
        Ok(named.iter().any(|name| name == "fastapi"))
    },
    act: |project| {
        run(uv_in(project, &project.folder)?.args(["add", "--no-sync", PACKAGE]))?;
        Ok(())
    },
};
