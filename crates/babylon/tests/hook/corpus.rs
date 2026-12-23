//! The corpus of command policy (ADR 0012): commands as agents write them,
//! each with the folder it runs in, what the repository there declares, and
//! a verdict written by hand. A new case is one more line.

use std::fs;

use serde_json::json;

use super::agent::*;
use super::policy::{assert_verdicts, corrections, furnish};

/// The folder of a command, and the evidence of its repository.
type Where = (&'static str, &'static str);

const PNPM: Where = ("Projects/web", "pnpm-lock.yaml");
const UV: Where = ("Projects/api", "uv.lock");
const NPM: Where = ("Projects/shop", "package-lock.json");
const PIP: Where = ("Projects/flask", "requirements.txt");
const POETRY: Where = ("Projects/poet", "poetry.lock");
const JUST: Where = ("Projects/tasks", "justfile");
/// Outside the projects root.
const OUTSIDE: Where = ("Elsewhere/lib", "pnpm-lock.yaml");
/// A new folder under the projects root, where the defaults stand in.
const NEW: Where = ("Projects/scratch", "");

/// The projects root itself.
const ROOT: Where = ("Projects", "");

/// A verdict: what is named instead of each refused command.
type Instead = &'static [&'static str];
const PASSES: Instead = &[];
const INSTALL: Instead = &["pnpm install"];
const AXIOS: Instead = &["pnpm add axios"];
const PANDAS: Instead = &["uv add pandas"];

#[rustfmt::skip]
const CORPUS: &[(Where, &str, Instead)] = &[
    // Text that mentions a package manager.
    (PNPM, "git commit -m \"docs: say pnpm, not npm install\"", PASSES),
    (PNPM, "git commit -m \"$(cat <<'EOF'\nfix: don't run\nnpm install axios\nEOF\n)\"", PASSES),
    (PNPM, "gh pr create --title 'Drop npm' --body 'Was: cd web && npm install axios'", PASSES),
    (PNPM, "cat > README.md <<'EOF'\n## Setup\nnpm install\nEOF", PASSES),
    (PNPM, "grep -rn 'npm install' docs | head; rg \"npm ci|npm i\" .github", PASSES),
    (PNPM, "echo done # npm install axios", PASSES),
    (PNPM, "sh -c 'npm install axios'; echo $(npm install axios)", PASSES),
    (PNPM, "which npm; command -v npm install; type npm", PASSES),
    // Compound lines, pipes and subshells.
    (PNPM, "npm install 2>&1 | tail -20", INSTALL),
    (PNPM, "rm -rf node_modules && npm install && pnpm build", INSTALL),
    (PNPM, "(npm install axios) && echo ok", AXIOS),
    (PNPM, "if [ ! -d node_modules ]; then npm install; fi", INSTALL),
    (PNPM, "npm install axios; npm ci", &["pnpm add axios", "pnpm install --frozen-lockfile"]),
    // Wrappers.
    (PNPM, "NODE_ENV=production CI=1 npm install", INSTALL),
    (PNPM, "env NODE_ENV=test npm install axios", AXIOS),
    (PNPM, "env -i PATH=\"$PATH\" -- npm install", PASSES),
    (PNPM, "env -i -u CI PATH=\"$PATH\" npm install", INSTALL),
    (PNPM, "env -S 'CI=1 npm install'", PASSES),
    (PNPM, "env $VARS npm install", PASSES),
    (PNPM, "command npm install axios", AXIOS),
    (PNPM, "time npm install axios", AXIOS),
    (PNPM, "time -p env CI=1 command npm install", INSTALL),
    (PNPM, "time { npm install; }", INSTALL),
    (PNPM, "time [[ -d a || npm install ]]", PASSES),
    (UV, "PYTHONPATH=. pip install pandas", PANDAS),
    // Settings that can send it elsewhere.
    (PNPM, "npm_config_global=true npm install axios", PASSES),
    (PNPM, "env NPM_CONFIG_PREFIX=~/.local npm install axios", PASSES),
    (PNPM, "export npm_config_global=true && npm install axios", PASSES),
    (PNPM, "export $(cat .env | xargs) && npm install axios", PASSES),
    (PNPM, "PIP_USER=1 npm install axios", AXIOS),
    (PNPM, "export CI=1; npm install axios", AXIOS),
    (UV, "PIP_TARGET=vendor pip install pandas", PASSES),
    (UV, "export PIP_USER=1; cd . && pip install pandas", PASSES),
    (PNPM, "declare -x npm_config_global=true; npm install axios", PASSES),
    (PNPM, "typeset -gx npm_config_global=true && npm install axios", PASSES),
    (PNPM, "npm_config_global=true; npm install axios", PASSES),
    (PNPM, "set -a; npm_config_global=true\nset +a; npm install axios", PASSES),
    (PNPM, "env npm_config_global=true; npm install axios", AXIOS),
    (UV, "readonly PIP_USER=1; pip install pandas", PASSES),
    (PNPM, "readonly CI=1; npm install axios", AXIOS),
    (PNPM, "declare -x CI=1; NODE_ENV=test; npm install axios", AXIOS),
    // `PATH` picks the environment that Python installs into.
    (UV, "PATH=.venv/bin:$PATH pip install pandas", PASSES),
    (UV, "env PATH=\"$HOME/py/bin:$PATH\" pip install pandas", PASSES),
    (UV, "export PATH=~/py/bin:$PATH && pip install pandas", PASSES),
    (UV, "PATH=~/py/bin:$PATH; pip install pandas", PASSES),
    (UV, "MANPATH=man PATHS=1 pip install pandas", PANDAS),
    (PNPM, "export PATH=~/bin:$PATH; PATH=bin:$PATH npm install", INSTALL),
    // `cd`: where the command ends up decides.
    (OUTSIDE, "cd ~/Projects/web && npm install", INSTALL),
    (OUTSIDE, "cd ~/Projects/web/src; npm install", INSTALL),
    (OUTSIDE, "cd ../../Projects/web && npm install | tail", INSTALL),
    (OUTSIDE, "npm install", PASSES),
    (PNPM, "cd ../../Elsewhere/lib && npm install", PASSES),
    (PNPM, "cd ../shop && npm install", PASSES),
    (PNPM, "cd ../api && npm install && pip install pandas", PANDAS),
    (PNPM, "cd src && npm install", INSTALL),
    (PNPM, "cd 'src' 2>/dev/null || exit 1; npm install", INSTALL),
    (PNPM, "cd ../shop || npm install", INSTALL),
    (PNPM, "(cd ../shop && npm install); npm install axios", AXIOS),
    (PNPM, "(cd ../shop); (cd ../api && pip install pandas) | tail", PANDAS),
    (PNPM, "cd src && npm install & wait", INSTALL),
    (PNPM, "env -C ../shop npm install; env -C src npm install axios", AXIOS),
    (NPM, "npm install axios && cd ../web && npm install", INSTALL),
    (NPM, "cd; cd Projects/web && npm install", INSTALL),
    (NPM, "cd ../web && for i in 1 2 3; do sleep 1; done; npm install", INSTALL),
    (PNPM, "for i in 1 2 3; do sleep 1; done & npm install", INSTALL),
    // Where it ends up is not known.
    (PNPM, "cd && npm install", PASSES),
    (PNPM, "cd - && npm install", PASSES),
    (PNPM, "cd \"$DIR\" && npm install", PASSES),
    (PNPM, "cd sr* && npm install", PASSES),
    (PNPM, "cd ~other && npm install", PASSES),
    (PNPM, "cd src lib && npm install", PASSES),
    (PNPM, "cd missing && npm install", PASSES),
    (PNPM, "cd missing; npm install", PASSES),
    (NEW, "git clone https://example.com/foo && cd foo && npm install", PASSES),
    (PNPM, "[ -d src ] && cd src; npm install", PASSES),
    (PNPM, "cd src | cat; npm install", PASSES),
    (PNPM, "cd src & npm install", PASSES),
    (PNPM, "cd src && true & npm install", PASSES),
    (NPM, "cd ../web && for i in 1 2 3; do sleep 1; done & npm install", PASSES),
    (NPM, "cd ../web && for i in 1 2 3\ndo sleep 1\ndone & npm install", PASSES),
    (NPM, "cd ../web && for i in 1 2 3; { sleep 1; } & npm install", PASSES),
    (NPM, "cd ../web && for i do\n{ sleep 1; }\ndone & npm install", PASSES),
    (NPM, "cd ../web && select i in 1 2; do break; done & npm install", PASSES),
    (PNPM, "{ cd src; }; npm install", PASSES),
    (PNPM, "{ cd src; } & npm install", PASSES),
    (PNPM, "if true; then cd src; fi; npm install", PASSES),
    (PNPM, "for d in a b; do cd src; npm install; done", PASSES),
    (PNPM, "while cd src; do npm install; done", PASSES),
    (PNPM, "eval 'cd src'; npm install", PASSES),
    (PNPM, "export CDPATH=~/Projects; cd src && npm install", PASSES),
    (PNPM, "HOME=/tmp; cd ~/Projects/web && npm install", PASSES),
    // A clone may bring the evidence that decides.
    (NEW, "git clone https://example.com/foo . && npm install", PASSES),
    (NEW, "git -C . clone --depth 1 https://example.com/foo . ; npm ci", PASSES),
    (NEW, "gh repo clone example/foo . && npm install", PASSES),
    (NEW, "time env CI=1 git clone https://example.com/foo . && pip install pandas", PASSES),
    (PNPM, "npm install axios; git clone https://example.com/foo; npm ci", AXIOS),
    (PNPM, "git pull && gh repo view && npm install", INSTALL),
    // So is one made in the line, unless it is the project itself.
    (PNPM, "cd src && git init -q && npm install", PASSES),
    (PNPM, "git init src && cd src && npm install", PASSES),
    (PNPM, "git init && npm install", INSTALL),
    (PNPM, "git commit -m init && npm install", INSTALL),
    // The repository's own manager, a machine-wide install, a new folder.
    (NPM, "npm install axios && npm ci", PASSES),
    (PNPM, "pnpm install && cd src && pnpm add axios", PASSES),
    (PNPM, "CI=1 npm install -g axios", PASSES),
    (NEW, "npm install axios; pip install pandas", &["pnpm add axios", "~/.local/bin/babylon init scratch --python` and then `uv add pandas"]),
    // A project started by hand (ADR 0015).
    (NEW, "uv init", &["~/.local/bin/babylon init scratch --python"]),
    (NEW, "uv init --bare && uv add pandas", &["~/.local/bin/babylon init scratch --python"]),
    (NEW, "time env CI=1 uv -q init --python 3.13 .", &["~/.local/bin/babylon init scratch --python"]),
    (NEW, "pnpm init", &["~/.local/bin/babylon init scratch --typescript"]),
    (NEW, "pnpm create vite . --template react-ts", &["~/.local/bin/babylon init scratch --typescript"]),
    (NEW, "pnpm create next-app@latest . --ts --app --import-alias '@/*'", &["~/.local/bin/babylon init scratch --typescript --nextjs"]),
    (NEW, "npm init -y && npm pkg set type=module", &["~/.local/bin/babylon init scratch --typescript"]),
    (NEW, "npm create vite@latest . -- --template vue", &["~/.local/bin/babylon init scratch --typescript"]),
    (NEW, "cargo init --lib 2>&1 | tail -5", &["~/.local/bin/babylon init scratch --rust"]),
    (NEW, "cargo new . --name scratch", &["~/.local/bin/babylon init scratch --rust"]),
    (NEW, "git init && cargo init", &["~/.local/bin/babylon init scratch --rust"]),
    (ROOT, "cargo new idea", &["~/.local/bin/babylon init idea --rust"]),
    (ROOT, "uv init", &["~/.local/bin/babylon init <name> --python"]),
    (OUTSIDE, "cd ~/Projects && pnpm create vite idea", &["~/.local/bin/babylon init idea --typescript"]),
    (NEW, "git init", PASSES),
    (NEW, "npx create-next-app@latest .", PASSES),
    (NEW, "npx create-vite . && pnpm install", PASSES),
    (NEW, "uv init /tmp/x", PASSES),
    (NEW, "uv init --script job.py", PASSES),
    // Only if nothing before it could write.
    (NEW, "ls -la && uv --version && uv init", &["~/.local/bin/babylon init scratch --python"]),
    (NEW, "npx create-next-app@latest . --ts && uv init", PASSES),
    (NEW, "npx create-next-app@latest . --ts && mkdir api && cd api && uv init", PASSES),
    (NEW, "echo 3.13 > .python-version && uv init", PASSES),
    // In a folder the line itself makes.
    (NEW, "mkdir api && cd api && uv init", &["~/.local/bin/babylon init scratch --python"]),
    (ROOT, "mkdir -p idea && cd idea && git init && uv init --python 3.13", &["~/.local/bin/babylon init idea --python"]),
    (OUTSIDE, "mkdir -p ~/Projects/idea\ncd ~/Projects/idea\npnpm create vite . --template react-ts", &["~/.local/bin/babylon init idea --typescript"]),
    (ROOT, "mkdir idea && tar xzf idea.tgz -C idea && cd idea && uv init", PASSES),
    (ROOT, "npx create-next-app@latest store --ts && mkdir -p store/api && cd store/api && uv init", PASSES),
    (ROOT, "npx create-vite store && cargo new store/native", PASSES),
    (OUTSIDE, "mkdir api && cd api && uv init", PASSES),
    (NEW, "mkdir api && cd api && npm install axios", PASSES),
    (NEW, "git clone https://example.com/foo . && cargo init", PASSES),
    (ROOT, "cargo new web/crates/core", PASSES),
    (PNPM, "cargo new core && uv init api && pnpm init", PASSES),
    (OUTSIDE, "cargo new core && uv init api && npm init -y", PASSES),
    // Every manager, behind a wrapper, after a `cd` and with flags in front.
    (NPM, "env CI=1 pnpm --silent test", &["npm test --silent"]),
    (NPM, "NODE_ENV=production yarn build", &["npm run build` or `npx --no -- build"]),
    (PNPM, "cd ../shop && pnpm --filter web add axios", &["npm install"]),
    (PNPM, "cd ../shop && CI=1 pnpm -r build", &["npm run` or `npx --no --"]),
    (PNPM, "cd ../shop && npm --silent run build", PASSES),
    (NPM, "cd ../web && time npm --silent run build", &["pnpm run --silent build"]),
    (NPM, "cd ../web && CI=1 npx tsc -p .", PASSES),
    (NPM, "cd ../web && npm --prefix ../shop install axios", PASSES),
    (PNPM, "npm exec tsc@5; cd ../shop && npm exec tsc@5; pnpm dlx tsc", &["pnpm dlx tsc@5", "npx tsc"]),
    (PNPM, "cd ../api && poetry -q install && npm ci", &["uv sync -q"]),
    (PNPM, "env -C ../api python3.12 -m venv .venv", &["uv venv --python 3.12 .venv"]),
    (PIP, "UNRELATED=1 uv --offline sync", &["pip install -r requirements.txt"]),
    (PNPM, "cd ../flask && uv -q add pandas", &["pip install -q pandas"]),
    (POETRY, "command uv pip install pandas", &["poetry add pandas"]),
    (JUST, "time make -j4 test", &["just test"]),
    (PNPM, "cd ../tasks && make test", &["just test"]),
    (PNPM, "(cd ../tasks && CC=clang make); make", &["just"]),
    (JUST, "cd ../web && make test", PASSES),
    (PNPM, "make -C ../tasks test", PASSES),
    // The settings of each program, under each of its names.
    (NPM, "pnx cowsay", &["npx cowsay"]),
    (NPM, "npm_config_yes=1 pnx cowsay", PASSES),
    (NPM, "pnpm_config_dir=../web pnpm --silent add axios", PASSES),
    (PNPM, "npm_config_production=1 yarn install", PASSES),
    (PNPM, "YARN_PRODUCTION=1 yarn --silent install", PASSES),
    (PNPM, "npm_config_yes=1 npm exec tsc", PASSES),
    (UV, "PIP_USER=1 pip3.12 install pandas", PASSES),
    (UV, "PATH=~/py/bin:$PATH python3.12 -m pip install pandas", PASSES),
    (UV, "export VIRTUALENV_PYTHON=3.11; virtualenv .venv", PASSES),
    (UV, "VIRTUALENV_PYTHON=3.11 python3 -m virtualenv .venv", PASSES),
    (UV, "POETRY_VIRTUALENVS_PATH=/tmp/v poetry -q install", PASSES),
    (PIP, "UV_PROJECT=../x uv add pandas", PASSES),
    (POETRY, "VIRTUAL_ENV=/tmp/v uv pip install pandas", PASSES),
    (POETRY, "CONDA_PREFIX=/tmp/v uv pip install pandas", PASSES),
    (JUST, "MAKEFLAGS=-n make test", PASSES),
    (JUST, "export MAKEFILES=a.mk; make test", PASSES),
];

#[test]
fn every_command_of_the_corpus_gets_its_verdict() {
    each(|home, agent| {
        furnish(home);
        for (folder, evidence) in [NPM, PIP, POETRY, JUST, OUTSIDE] {
            home.project(folder, &["package.json", evidence]);
        }
        home.folder("Projects/web/src");
        for ((folder, _), command, instead) in CORPUS {
            let found = corrections(&super::policy::run(agent, "a", folder, command), command);
            let found: Vec<_> = found.iter().map(|(instead, _)| instead.as_str()).collect();
            assert_eq!(found, **instead, "{command:?} in {folder}");
        }
    });
}

/// A refusal shows the command itself, whatever stood in front of it.
#[test]
fn the_refused_command_is_shown_without_what_wraps_it() {
    each(|home, agent| {
        furnish(home);
        let long = format!("CI=1 npm --silent install {}", "a ".repeat(400));
        for (folder, command, expected) in [
            (
                PNPM.0,
                "env -u A CI=1 npm --silent install 'a b'",
                "npm --silent install 'a b'",
            ),
            (PNPM.0, "A=1 B='c d' npm test", "npm test"),
            (
                UV.0,
                "time -p env CI=1 command python3.12 -m pip -q install a",
                "python3.12 -m pip -q install a",
            ),
            (PNPM.0, "cd ../api && env -C . poetry lock", "poetry lock"),
            (PNPM.0, &long, "npm install"),
        ] {
            let found = corrections(&super::policy::run(agent, "a", folder, command), command);
            let found: Vec<_> = found.iter().map(|(_, written)| written.as_str()).collect();
            assert_eq!(found, [expected], "{command}");
        }
    });
}

/// With `CDPATH` set, a `cd` to a plain name can lead elsewhere.
#[test]
fn a_cd_that_cdpath_can_redirect_is_not_followed() {
    each(|home, agent| {
        furnish(home);
        home.folder("Projects/web/src");
        for (command, code) in [("cd src && npm ci", 0), ("cd ./src && npm ci", 2)] {
            let payload = json!({
                "hook_event_name": "PreToolUse", "session_id": "s", "agent_id": "a",
                "cwd": home.join("Projects/web"),
                "tool_name": "Bash", "tool_input": {"command": command},
            });
            let hook = home.installed_babylon(["hook", agent.adapter.name]);
            let out = hook.env("CDPATH", "/tmp").stdin(payload.to_string()).run();
            assert_eq!(out.code, Some(code), "{command}: {}", out.stderr);
        }
    });
}

/// A folder that is gone, that cannot be entered or that is a file is not
/// known, and a symlink's `..` is where shell and disk agree or nowhere.
#[test]
fn a_folder_that_cannot_be_entered_leaves_the_command_alone() {
    each(|home, agent| {
        furnish(home);
        home.write("Projects/web/file", "");
        let shut = home.folder("Projects/web/shut");
        home.folder("Elsewhere/deep/in");
        std::os::unix::fs::symlink(
            home.join("Elsewhere/deep/in"),
            home.join("Projects/web/link"),
        )
        .expect("a symlink");
        let mode = super::support::mode::Mode::set(&shut, 0o000, 0o755);
        for command in ["cd shut; npm ci", "cd file; npm ci", "cd link/.. && npm ci"] {
            assert_verdicts(agent, "Projects/web", &[(command, None)]);
        }
        drop(mode);
        fs::remove_dir(&shut).expect("remove it");
        assert_verdicts(agent, "Projects/web", &[("cd shut && npm ci", None)]);
    });
}
