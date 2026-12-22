//! The rule table of command policy (ADR 0012), a test for each declared
//! manager, replayed through every adapter. Verdicts and suggestions are
//! written by hand from the managers' own help and documentation, never
//! taken from the table.

use super::agent::*;
use super::policy::assert_verdicts;
use super::support::Home;

/// The registry of the installed checkout.
const REGISTRY: &str = "Projects/babylon/config/projects.toml";

/// A project whose files are `files`, each empty but for its manifest.
fn project(home: &Home, folder: &str, files: &[&str]) {
    home.git_repo(folder);
    home.write(&format!("{folder}/package.json"), "{}");
    for file in files {
        home.write(&format!("{folder}/{file}"), "");
    }
}

#[test]
fn npm_npx_and_yarn_are_refused_where_pnpm_is_declared() {
    each(|home, agent| {
        project(home, "Projects/a", &["pnpm-lock.yaml"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("npm uninstall axios", Some("pnpm remove axios")),
                ("npm rm -D vite", Some("pnpm remove -D vite")),
                ("npm update", Some("pnpm update")),
                ("npm up axios", Some("pnpm update axios")),
                ("npm run build", Some("pnpm run build")),
                (
                    "npm run-script build -- --watch",
                    Some("pnpm run build --watch"),
                ),
                (
                    "npm run build a --silent -- --b",
                    Some("pnpm run --silent build a --b"),
                ),
                (
                    "npm run build --if-present",
                    Some("pnpm run --if-present build"),
                ),
                ("npm run build --workspace=api", Some("pnpm run")),
                ("npm test", Some("pnpm test")),
                ("npm t -- -g 'a b'", Some("pnpm test -g 'a b'")),
                ("npm start --unheard-of", Some("pnpm start")),
                ("npx eslint .", Some("pnpm dlx eslint .")),
                (
                    "npx -y prettier@3 --check .",
                    Some("pnpm dlx prettier@3 --check ."),
                ),
                (
                    "npx -p typescript tsc -g",
                    Some("pnpm dlx --package typescript tsc -g"),
                ),
                ("npx --unheard-of a b", Some("pnpm dlx")),
                ("npm exec eslint -- --fix", Some("pnpm dlx eslint --fix")),
                ("npm exec -- eslint --fix", Some("pnpm dlx eslint --fix")),
                ("yarn", Some("pnpm install")),
                (
                    "yarn --frozen-lockfile",
                    Some("pnpm install --frozen-lockfile"),
                ),
                (
                    "yarn install --immutable",
                    Some("pnpm install --frozen-lockfile"),
                ),
                ("yarn add -D vite", Some("pnpm add -D vite")),
                ("yarn add --dev vite", Some("pnpm add --save-dev vite")),
                ("yarn add react -P", Some("pnpm add react --save-peer")),
                ("yarn remove axios", Some("pnpm remove axios")),
                ("yarn upgrade axios", Some("pnpm update axios")),
                ("yarn up", Some("pnpm update")),
                (
                    "yarn run build --watch",
                    Some("pnpm run build --watch` or `pnpm exec build --watch"),
                ),
                ("yarn tsc -g", Some("pnpm run tsc -g` or `pnpm exec tsc -g")),
                ("yarn test -- --watch", Some("pnpm test --watch")),
                ("yarn exec tsc", Some("pnpm exec tsc")),
                ("yarn dlx cowsay hi", Some("pnpm dlx cowsay hi")),
                ("npm install --color axios", Some("pnpm add")),
                ("npm install --color always axios", Some("pnpm add")),
                ("npm install --color always", Some("pnpm install")),
                ("npm run", None),
                ("npx", None),
                ("npx --version", None),
                ("npx pnpm@9 install", None),
                ("npm exec pnpm install", None),
                ("npx --no-install tsc", None),
                ("npm publish", None),
                ("npm pack", None),
                ("npm cache clean --force", None),
                ("npm config set a b", None),
                ("npm init", None),
                ("npm init -y", None),
                ("npm init --scope @me -w api", None),
                ("npm create", None),
                ("npm install -L global x", None),
                ("npm install -v", None),
                ("npm install --version", None),
                ("npm uninstall -g x", None),
                ("npm run build --prefix ../x", None),
                ("yarn --version", None),
                ("yarn global add x", None),
                ("yarn --cwd ../x add y", None),
                ("yarn why x", None),
                ("yarn env", None),
                ("yarn self-update", None),
                ("yarn workspaces foreach add x", None),
                ("yarn $COMMAND", None),
                ("yarn 'a\nb'", None),
                ("corepack enable", None),
                ("npm run $'a' 'b", None),
            ],
        );
    });
}

#[test]
fn an_npm_script_install_or_initializer_carries_only_the_flags_pnpm_reads_alike() {
    each(|home, agent| {
        project(home, "Projects/a", &["pnpm-lock.yaml"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                // pnpm hands what follows the name to the script.
                ("npm test --silent", Some("pnpm test")),
                ("npm test --if-present", Some("pnpm test")),
                ("npm start -s -- a", Some("pnpm start")),
                ("npm stop --silent", Some("pnpm stop")),
                ("npm restart --silent", Some("pnpm restart")),
                ("npm t --silent", Some("pnpm test")),
                ("npm tst -s", Some("pnpm test")),
                ("npm run test --silent", Some("pnpm run --silent test")),
                ("npm test -- --silent", Some("pnpm test --silent")),
                ("yarn test --silent", Some("pnpm test --silent")),
                (
                    "npm ci --omit=dev",
                    Some("pnpm install --frozen-lockfile --prod"),
                ),
                (
                    "npm ci --production --ignore-scripts",
                    Some("pnpm install --frozen-lockfile --prod --ignore-scripts"),
                ),
                ("npm install --omit=dev", Some("pnpm install --prod")),
                ("npm i --production", Some("pnpm install --prod")),
                ("npm install --omit=dev axios", Some("pnpm add")),
                (
                    "npm create vite@latest app",
                    Some("pnpm create vite@latest app"),
                ),
                ("npm init vite app", Some("pnpm create vite app")),
                (
                    "npm create -y vite@latest app -- --framework vue",
                    Some("pnpm create vite@latest app --framework vue"),
                ),
                ("npm innit @scope", Some("pnpm create @scope")),
                ("npm create vite app --framework vue", Some("pnpm create")),
            ],
        );
    });
}

#[test]
fn pnpm_and_yarn_are_refused_where_npm_is_declared() {
    each(|home, agent| {
        project(home, "Projects/a", &["package-lock.json"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("pnpm install", Some("npm install")),
                ("pnpm i axios", Some("npm install axios")),
                ("pnpm add -D vite", Some("npm install -D vite")),
                ("pnpm add -w axios", Some("npm install axios")),
                ("pnpm install --frozen-lockfile", Some("npm ci")),
                ("pnpm ci", Some("npm ci")),
                ("pnpm install --prod", Some("npm install --omit=dev")),
                ("pnpm remove axios", Some("npm uninstall axios")),
                ("pnpm update", Some("npm update")),
                ("pnpm run build --watch", Some("npm run build -- --watch")),
                ("pnpm run build", Some("npm run build")),
                ("pnpm test --watch", Some("npm test -- --watch")),
                ("pnpm t", Some("npm test")),
                (
                    "pnpm build --watch",
                    Some("npm run build -- --watch` or `npx --no -- build --watch"),
                ),
                ("pnpm exec tsc --noEmit", Some("npx --no -- tsc --noEmit")),
                ("pnpm dlx cowsay hi", Some("npx cowsay hi")),
                ("pnpx cowsay hi", Some("npx cowsay hi")),
                ("pnpm create vite", Some("npm create vite")),
                (
                    "pnpm create -y vite@latest app --framework vue",
                    Some("npm create -y vite@latest -- app --framework vue"),
                ),
                ("yarn", Some("npm install")),
                ("yarn install --frozen-lockfile", Some("npm ci")),
                ("yarn --immutable", Some("npm ci")),
                (
                    "yarn add --exact axios",
                    Some("npm install --save-exact axios"),
                ),
                ("yarn remove axios", Some("npm uninstall axios")),
                ("yarn upgrade", Some("npm update")),
                (
                    "yarn run build",
                    Some("npm run build` or `npx --no -- build"),
                ),
                (
                    "yarn tsc -p .",
                    Some("npm run tsc -- -p .` or `npx --no -- tsc -p ."),
                ),
                ("yarn start", Some("npm start")),
                ("yarn exec tsc", Some("npx --no -- tsc")),
                ("yarn dlx cowsay", Some("npx cowsay")),
                ("npm install axios", None),
                ("npm ci", None),
                ("npx eslint", None),
                ("pnpm add -g x", None),
                ("pnpm -C ../x add y", None),
                ("pnpm --version", None),
                ("pnpm store prune", None),
                ("pnpm create", None),
                ("pnpm init", None),
                ("yarn env", None),
                ("pnpm dlx npm@10 ci", None),
                ("pnpm run", None),
                ("yarn add", None),
            ],
        );
    });
}

#[test]
fn npm_and_pnpm_are_refused_where_yarn_is_declared() {
    each(|home, agent| {
        project(home, "Projects/a", &["yarn.lock"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("npm install", Some("yarn install")),
                ("npm install -D vite", Some("yarn add --dev vite")),
                ("npm install -P axios", Some("yarn add axios")),
                ("npm ci", Some("yarn install --frozen-lockfile")),
                ("npm uninstall axios", Some("yarn remove axios")),
                ("npm run build -- --watch", Some("yarn run build --watch")),
                ("npm test", Some("yarn test")),
                ("npm tst", Some("yarn test")),
                (
                    "pnpm install --frozen-lockfile",
                    Some("yarn install --frozen-lockfile"),
                ),
                ("pnpm add --save-peer react", Some("yarn add --peer react")),
                ("pnpm ci", Some("yarn install --frozen-lockfile")),
                ("pnpm rm axios", Some("yarn remove axios")),
                ("pnpm run build --watch", Some("yarn run build --watch")),
                ("pnpm build", Some("yarn run build")),
                ("pnpm start", Some("yarn start")),
                ("pnpm t", Some("yarn test")),
                ("pnpm exec tsc", Some("yarn run tsc")),
                ("yarn add axios", None),
                ("yarn build", None),
                ("yarn dlx cowsay", None),
                ("npx cowsay", None),
                ("npm exec cowsay", None),
                ("pnpm dlx cowsay", None),
                ("npm update", None),
                ("pnpm update", None),
                ("pnpm up axios", None),
                ("pnpm upgrade", None),
            ],
        );
    });
}

#[test]
fn pip_and_venv_are_refused_where_uv_is_declared() {
    each(|home, agent| {
        project(home, "Projects/a", &["uv.lock"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("pip3 install pandas", Some("uv add pandas")),
                ("pip3.12 install pandas", Some("uv add pandas")),
                ("python -m pip install pandas", Some("uv add pandas")),
                (
                    "python3.12 -m pip install -r a.txt",
                    Some("uv add -r a.txt"),
                ),
                ("pip uninstall -y pandas", Some("uv remove pandas")),
                ("python3 -m venv .venv", Some("uv venv .venv")),
                (
                    "python -m venv --prompt x --clear env",
                    Some("uv venv --prompt x --clear env"),
                ),
                ("python -m venv --copies .venv", Some("uv venv")),
                (
                    "virtualenv -p 3.12 .venv",
                    Some("uv venv --python 3.12 .venv"),
                ),
                ("pip install --group=grp", Some("uv sync --group grp")),
                ("pip install -U --group grp", Some("uv sync --group grp")),
                (
                    "pip install --group grp --unheard-of",
                    Some("uv sync --group grp"),
                ),
                (
                    "pip install --group a/pyproject.toml:grp",
                    Some("uv sync --group"),
                ),
                (
                    "pip install --group dev uv",
                    Some("uv sync --group dev` and `uv add uv"),
                ),
                (
                    "pip install --group dev pandas",
                    Some("uv sync --group dev` and `uv add pandas"),
                ),
                ("pip install -U pip pandas", Some("uv add")),
                ("pip install pip pandas", Some("uv add pip pandas")),
                ("pip install UV", None),
                ("pip install --upgrade pip", None),
                ("python3 -m pip install -U pip setuptools wheel", None),
                ("pip install -V", None),
                ("pip freeze", None),
                ("pip check", None),
                ("pip3 --version", None),
                ("python3 -m http.server", None),
                ("python3 -m venv ~/.venvs/tool", None),
                ("python3 -m venv /tmp/x", None),
                ("python3 -m venv ../x", None),
                ("virtualenv --version", None),
                ("python -m venv", None),
                ("pipx install x", None),
                ("uvx ruff", None),
                ("uv tool install x", None),
            ],
        );
    });
}

#[test]
fn poetry_is_refused_where_uv_is_declared() {
    each(|home, agent| {
        project(home, "Projects/a", &["uv.lock"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("poetry add 'pandas>=2'", Some("uv add 'pandas>=2'")),
                (
                    "poetry add -G test pytest",
                    Some("uv add --group test pytest"),
                ),
                ("poetry add pandas@^2", Some("uv add")),
                (
                    "poetry add -G test --lock pytest",
                    Some("uv add --group test"),
                ),
                ("poetry remove -D pytest", Some("uv remove --dev pytest")),
                ("poetry install", Some("uv sync")),
                (
                    "poetry install --with docs,test --no-root",
                    Some("uv sync --group docs --group test --no-install-project"),
                ),
                (
                    "poetry install -E 'a b' --compile",
                    Some("uv sync --extra a --extra b"),
                ),
                (
                    "poetry install --all-extras --compile",
                    Some("uv sync --all-extras"),
                ),
                ("poetry sync", Some("uv sync")),
                ("poetry lock", Some("uv lock")),
                ("poetry update", Some("uv sync --upgrade")),
                (
                    "poetry update pandas",
                    Some("uv sync --upgrade-package pandas"),
                ),
                ("poetry update a b", Some("uv sync --upgrade-package")),
                ("poetry run pytest -k 'a b'", Some("uv run pytest -k 'a b'")),
                ("poetry show", None),
                ("poetry build", None),
                ("poetry run uv sync", None),
                ("poetry add --dry-run x", None),
                ("poetry self add x", None),
                ("poetry -C ../x add y", None),
            ],
        );
    });
}

#[test]
fn uv_and_poetry_are_refused_where_pip_is_declared() {
    each(|home, agent| {
        project(home, "Projects/a", &["requirements.txt"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("uv add pandas", Some("pip install pandas")),
                ("uv add --group test pytest", Some("pip install pytest")),
                ("uv add -r a.txt", Some("pip install -r a.txt")),
                ("uv add --dev pytest", Some("pip install pytest")),
                ("uv remove pandas", Some("pip uninstall -y pandas")),
                ("uv sync --extra x", Some("pip install -r requirements.txt")),
                ("uv lock", Some("pip freeze")),
                ("poetry add pandas", Some("pip install pandas")),
                ("poetry remove pandas", Some("pip uninstall -y pandas")),
                ("poetry install", Some("pip install -r requirements.txt")),
                ("poetry lock", Some("pip freeze")),
                (
                    "poetry update",
                    Some("pip install --upgrade -r requirements.txt"),
                ),
                ("poetry update a b", Some("pip install --upgrade a b")),
                ("pip install pandas", None),
                ("python -m venv .venv", None),
                ("uv run pytest", None),
                ("uv pip install pandas", None),
                ("uv venv", None),
                ("uv lock --check", None),
                ("uv sync --dry-run", None),
                ("uv add --script a.py x", None),
                ("uv --directory ../x add y", None),
                ("uv tool install x", None),
                ("uv python install 3.12", None),
                ("uv self update", None),
                ("uv cache clean", None),
                ("poetry run pytest", None),
                ("uv add pip", None),
            ],
        );
    });
}

#[test]
fn pip_and_uv_are_refused_where_poetry_is_declared() {
    each(|home, agent| {
        project(home, "Projects/a", &["poetry.lock"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("pip install pandas", Some("poetry add pandas")),
                (
                    "python3 -m pip install -q pandas",
                    Some("poetry add -q pandas"),
                ),
                ("pip install -r requirements.txt", Some("poetry install")),
                (
                    "pip install -e '.[dev]'",
                    Some("poetry install --extras dev"),
                ),
                (
                    "pip install --group test",
                    Some("poetry install --with test"),
                ),
                ("pip uninstall -y pandas", Some("poetry remove pandas")),
                ("uv pip install pandas", Some("poetry add pandas")),
                ("uv add --dev pytest", Some("poetry add --group dev pytest")),
                ("uv remove pandas", Some("poetry remove pandas")),
                ("uv sync", Some("poetry install")),
                (
                    "uv sync --extra a --no-dev",
                    Some("poetry install --extras a --without dev"),
                ),
                ("uv lock", Some("poetry lock")),
                ("uv run pytest -q", Some("poetry run pytest -q")),
                (
                    "uv run -m pytest -q",
                    Some("poetry run python -m pytest -q"),
                ),
                ("uv run a.py --b", Some("poetry run python a.py --b")),
                ("uv run -- pytest -q", Some("poetry run pytest -q")),
                ("poetry add pandas", None),
                ("pip install poetry", None),
                ("python -m venv .venv", None),
                ("uv run --with x y", None),
                ("uv run --no-project a.py", None),
                ("uv pip install --system x", None),
                ("uv pip list", None),
                ("uv venv", None),
                ("uv run", None),
            ],
        );
    });
}

#[test]
fn make_is_refused_where_a_justfile_stands_alone() {
    each(|home, agent| {
        project(home, "Projects/a", &["justfile"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("make", Some("just")),
                ("make test", Some("just test")),
                ("make lint test", Some("just lint test")),
                ("make -j4 test V=1", Some("just test")),
                ("make -j 4 test", Some("just test")),
                ("make -j test", Some("just test")),
                ("make -s CC=clang", Some("just")),
                ("just test", None),
                ("make -C ../x test", None),
                ("make -f a.mk", None),
                ("make --file=a.mk", None),
                ("make -n test", None),
                ("make --version", None),
                ("cmake .", None),
            ],
        );
    });
}

#[test]
fn a_makefile_or_conflicting_evidence_leaves_every_manager_alone() {
    each(|home, agent| {
        let files = [
            "justfile",
            "Makefile",
            "pnpm-lock.yaml",
            "yarn.lock",
            "uv.lock",
            "poetry.lock",
        ];
        project(home, "Projects/a", &files);
        let commands = [
            "make test",
            "npm run a",
            "npx a",
            "yarn",
            "pnpm i",
            "pip install a",
            "uv add a",
            "poetry add a",
            "python -m venv a",
        ];
        assert_verdicts(
            agent,
            "Projects/a",
            &commands.map(|command| (command, None)),
        );
    });
}

/// The override wins over the lockfile, and only in its own ecosystem.
#[test]
fn a_registry_override_changes_the_verdicts() {
    each(|home, agent| {
        project(home, "Projects/a", &["pnpm-lock.yaml", "uv.lock"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[("npm test", Some("pnpm test")), ("pnpm i", None)],
        );
        let registry = home.read(REGISTRY);
        let entry =
            "\n[[project]]\nid = \"a\"\npath = \"~/Projects/a\"\npackage_manager = \"npm\"\n";
        home.write(REGISTRY, &(registry + entry));
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("npm test", None),
                ("pnpm i", Some("npm install")),
                ("pip install a", Some("uv add a")),
            ],
        );
    });
}

#[test]
fn a_mixed_repository_and_a_nested_package_are_judged_by_the_nearest_manifest() {
    each(|home, agent| {
        project(
            home,
            "Projects/a",
            &["pnpm-lock.yaml", "api/uv.lock", "old/package-lock.json"],
        );
        home.write("Projects/a/old/requirements.txt", "");
        home.write("Projects/a/api/src/a.py", "");
        let commands = ["npm run a", "pnpm run a", "pip install a", "uv add a"];
        let judged = |folder: &str, expected: [Option<&str>; 4]| {
            let cases: Vec<_> = commands.into_iter().zip(expected).collect();
            assert_verdicts(agent, folder, &cases);
        };
        judged("Projects/a", [Some("pnpm run a"), None, None, None]);
        judged(
            "Projects/a/api/src",
            [Some("pnpm run a"), None, Some("uv add a"), None],
        );
        judged(
            "Projects/a/old",
            [None, Some("npm run a"), None, Some("pip install a")],
        );
    });
}
