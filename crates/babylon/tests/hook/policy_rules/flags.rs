//! Flags before the subcommand (`pnpm --filter web add axios`): a rival is
//! refused behind those that are known, and passes behind any other, whose
//! value could be the next word. Which flags may stand there, and which take
//! a value, is from each manager's own help.

use crate::agent::*;
use crate::policy::{assert_verdicts, run};

#[test]
fn a_javascript_rival_is_refused_behind_flags_that_are_known() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "pnpm-lock.yaml"]);
        home.project("Projects/b", &["package.json", "package-lock.json"]);
        home.project("Projects/c", &["package.json", "yarn.lock"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("npm --silent run build", Some("pnpm run --silent build")),
                ("npm -s test -- --watch", Some("pnpm test")),
                ("npm --loglevel error install axios", Some("pnpm add")),
                ("npm -w web install axios", Some("pnpm add")),
                ("npm --workspace=web run build", Some("pnpm run")),
                (
                    "npm --omit=dev ci",
                    Some("pnpm install --frozen-lockfile --prod"),
                ),
                ("npm --color always install axios", Some("pnpm add")),
                // Not the value of the flag: the command stands between.
                ("npm --color install always", Some("pnpm add")),
                ("npm -D install vite", Some("pnpm add -D vite")),
                ("npm -y create vite app", Some("pnpm create vite app")),
                (
                    "npm --package=typescript exec tsc",
                    Some("pnpm dlx --package typescript tsc"),
                ),
                (
                    "yarn --silent build a",
                    Some("pnpm run --silent build a` or `pnpm exec"),
                ),
                ("yarn --registry x add axios", Some("pnpm add")),
                ("yarn --network-timeout 1000", Some("pnpm install")),
                ("npm --silent view axios", None),
                ("npm --silent", None),
                ("npm --silent --version", None),
                ("npm --loglevel", None),
                ("npm --prefix ../x install axios", None),
                ("npm --prefix=../x install axios", None),
                ("npm -C ../x install", None),
                ("npm -g install x", None),
                ("npm --unheard-of install axios", None),
                ("npm --unheard-of=1 install axios", None),
                ("npm -sx install axios", None),
                ("npm -xs install axios", None),
                ("npm -- install axios", None),
                ("npm - install axios", None),
                ("npm --silent $COMMAND axios", None),
                ("npm --$FLAG install axios", None),
                ("yarn --cwd ../x build", None),
                ("yarn --silent why x", None),
                ("yarn --unheard-of build", None),
            ],
        );
        assert_verdicts(
            agent,
            "Projects/b",
            &[
                ("pnpm --filter web add axios", Some("npm install")),
                ("pnpm --filter=web add axios", Some("npm install")),
                ("pnpm -F web remove axios", Some("npm uninstall")),
                ("pnpm --filter web install", Some("npm install")),
                ("pnpm --filter web run build", Some("npm run")),
                ("pnpm --filter web test --watch", Some("npm test")),
                ("pnpm -r build", Some("npm run` or `npx --no --")),
                (
                    "pnpm --filter web build --watch",
                    Some("npm run` or `npx --no --"),
                ),
                ("pnpm -w add axios", Some("npm install")),
                ("pnpm --workspace-root add axios", Some("npm install")),
                ("pnpm --silent run build", Some("npm run --silent build")),
                ("pnpm --silent test a", Some("npm test --silent -- a")),
                ("pnpm -D add vite", Some("npm install -D vite")),
                ("pnpm --offline --frozen-lockfile install", Some("npm ci")),
                ("pnpm --filter web why x", None),
                ("pnpm -r publish", None),
                ("pnpm -r", None),
                ("pnpm --filter", None),
                ("pnpm --filter add", None),
                ("pnpm -C ../x build", None),
                ("pnpm --dir=../x add axios", None),
                ("pnpm --prefix ../x add axios", None),
                ("pnpm add --prefix ../x axios", None),
                ("pnpm --unheard-of build", None),
                ("pnpm --filter web --unheard-of add axios", None),
            ],
        );
        assert_verdicts(
            agent,
            "Projects/c",
            &[
                ("npm --silent run build", Some("yarn run --silent build")),
                ("pnpm --filter web add axios", Some("yarn add")),
                ("pnpm -w add axios", Some("yarn add")),
                ("pnpm -r build", Some("yarn run")),
                ("npm --silent update", None),
            ],
        );
    });
}

#[test]
fn a_python_rival_is_refused_behind_flags_that_are_known() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "uv.lock"]);
        home.project("Projects/b", &["package.json", "requirements.txt"]);
        home.project("Projects/c", &["package.json", "poetry.lock"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("pip -q install pandas", Some("uv add -q pandas")),
                ("pip --proxy http://x install pandas", Some("uv add")),
                (
                    "python3 -m pip --quiet install -e '.[dev]'",
                    Some("uv sync --quiet --extra dev"),
                ),
                (
                    "pip --isolated install -e '.[dev]'",
                    Some("uv sync --extra dev"),
                ),
                ("pip -vvv uninstall pandas", Some("uv remove")),
                ("poetry -q install", Some("uv sync -q")),
                ("poetry -n add pandas", Some("uv add pandas")),
                ("poetry -q run pytest -q", Some("uv run -q pytest -q")),
                ("poetry --no-plugins lock", Some("uv lock")),
                ("pip --python .venv install pandas", None),
                ("pip -q list", None),
                ("pip --unheard-of install pandas", None),
                ("pip -qx install pandas", None),
                ("pip -q install uv", None),
                ("poetry -C ../x -q install", None),
                ("poetry -q -P ../x install", None),
                ("poetry --project=../x install", None),
                ("poetry --directory ../x add pandas", None),
                ("poetry -q show", None),
            ],
        );
        assert_verdicts(
            agent,
            "Projects/b",
            &[
                ("uv -q add pandas", Some("pip install -q pandas")),
                ("uv --offline add pandas", Some("pip install")),
                (
                    "uv --color never sync",
                    Some("pip install -r requirements.txt"),
                ),
                ("uv --system-certs lock", Some("pip freeze")),
                ("poetry -n add pandas", Some("pip install pandas")),
                ("uv --project ../x add pandas", None),
                ("uv --directory=../x add pandas", None),
                ("uv -q run pytest", None),
                ("uv -q pip install pandas", None),
                ("uv --unheard-of add pandas", None),
            ],
        );
        assert_verdicts(
            agent,
            "Projects/c",
            &[
                ("pip --timeout 5 install pandas", Some("poetry add")),
                ("pip -q install pandas", Some("poetry add -q pandas")),
                ("uv -q add pandas", Some("poetry add -q pandas")),
                ("uv --cache-dir x run pytest", Some("poetry run")),
                ("uv -q tool install x", None),
            ],
        );
    });
}

/// Whatever stands before the subcommand, a refusal is one short line that
/// says what was refused.
#[test]
fn flags_before_a_subcommand_never_make_a_refusal_long_or_crash_it() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "pnpm-lock.yaml"]);
        let named = |command: &str| {
            let out = run(agent, "a", "Projects/a", command);
            assert_eq!(out.code, Some(2), "{command:.80}: {}", out.stderr);
            assert_eq!(out.stderr.lines().count(), 1, "{command:.80}");
            let (_, rest) = out.stderr.split_once("not `").expect("what was refused");
            rest.split_once("` (").expect("the evidence").0.to_string()
        };
        assert_eq!(
            named("npm -w web --silent install axios"),
            "npm -w web --silent install axios"
        );
        let many = "--silent ".repeat(20_000);
        assert_eq!(named(&format!("npm {many}install axios")), "npm install");
        assert_eq!(named("npm --tag 'a\nb' install axios"), "npm install");
        assert_eq!(named("yarn --mutex 'a\nb' build"), "yarn build");
        let long = "x".repeat(200_000);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                (&format!("npm --tag {long} install a"), Some("pnpm add")),
                (&format!("npm --{long} install a"), None),
                (&format!("npm -{long} install a"), None),
                (&format!("npm {many}"), None),
                (&format!("npm {many}--tag"), None),
                ("npm --silent 'install", None),
                ("npm --\u{e9}=\u{1f600} -\u{e9} install a", None),
            ],
        );
    });
}
