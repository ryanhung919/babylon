//! Next.js, on the TypeScript profile.

use std::process::Command;

use super::initializer::Initializer;
use super::overlay::{File, Layer};
use super::typescript::{self, newest_node_release, newest_pnpm, pnpm_init_with};

/// The development tools it is given: `create-next-app` declares TypeScript
/// itself. Those after `vitest` are what a test of a page needs.
pub const TOOLS: [&str; 7] = [
    "oxlint",
    "oxfmt",
    "vitest",
    "@vitejs/plugin-react",
    "jsdom",
    "@testing-library/react",
    "@testing-library/dom",
];

/// The scripts that `create-next-app` leaves out without its linter. The
/// layout it writes uses types that `next typegen` generates.
pub const SCRIPTS: [(&str, &str); 5] = [
    ("format", "oxfmt"),
    ("format-check", "oxfmt --check"),
    ("lint", "oxlint"),
    ("typecheck", "next typegen && tsc"),
    ("test", "vitest run"),
];

/// Next.js's own, on the Node the project is to have: the machine may have
/// none yet. It names the project after the scratch folder it runs in, since
/// it refuses names that `pnpm` takes, such as `http`, and it declares the
/// types of a Node of its own choice, which are left to a later step.
///
/// Every option that is not given gets its default. With `--yes`, or where it
/// takes itself to be in CI, it would get what the owner chose in another
/// project. A dozen variables make it think so, such as `BUILD_ID` and those
/// of each CI service, and `CI=false` tells it otherwise whatever they say.
pub const INITIALIZER: Initializer = Initializer {
    line: "run the latest `create-next-app` in it, without its linter and its Git setup, on that \
           Node, which `fnm` installs where it is missing",
    manifest: typescript::MANIFEST,
    commands: |project| {
        let node = newest_node_release(project)?;
        let mut install = Command::new("fnm");
        install.args(["install", node]);
        let mut create = Command::new("fnm");
        create
            .env("CI", "false")
            .args(["exec", &format!("--using={node}"), "--", "pnpm"])
            .args(["with", newest_pnpm(project)?, "--ignore-workspace"])
            .args(["dlx", "create-next-app@latest", ".", "--typescript"])
            .args(["--no-linter", "--no-agents-md", "--no-agent-feedback"])
            .args(["--use-pnpm", "--skip-install", "--disable-git"]);
        let mut name = pnpm_init_with(project)?;
        name.args(["pkg", "set", &format!("name={}", project.name)]);
        let mut types = pnpm_init_with(project)?;
        let declared = format!("devDependencies[\"{}\"]", typescript::NODE_TYPES);
        types.args(["pkg", "delete", &declared]);
        Ok(vec![install, create, name, types])
    },
};

/// `README.md` is the one of `create-next-app`, so what Babylon would say
/// there is in `CONTRIBUTING.md`.
pub const LAYER: Layer = Layer {
    files: &[
        File {
            path: "CONTRIBUTING.md",
            text: concat!(
                "# Contributing\n\n",
                include_str!("overlays/base/project-guide.md")
            ),
        },
        File {
            path: ".oxlintrc.json",
            text: include_str!("overlays/nextjs/.oxlintrc.json"),
        },
        File {
            path: ".oxfmtrc.json",
            text: include_str!("overlays/nextjs/.oxfmtrc.json"),
        },
        File {
            path: "vitest.config.mts",
            text: include_str!("overlays/nextjs/vitest.config.mts"),
        },
        File {
            path: "vitest.setup.ts",
            text: include_str!("overlays/nextjs/vitest.setup.ts"),
        },
        File {
            path: "tests/page.test.tsx",
            text: include_str!("overlays/nextjs/tests/page.test.tsx"),
        },
    ],
    fill: |_, text| {
        Ok(text.replace("PROJECT_GUIDE", "CONTRIBUTING.md").replace(
            "PROJECT_NOTES\n",
            "- Read the guide that bears on a change in `node_modules/next/dist/docs/` before you \
             write code: it describes the project's own version of Next.js.\n",
        ))
    },
    ..Layer::EMPTY
};
