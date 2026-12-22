//! The rule table of command policy (ADR 0012), a test for each declared
//! manager, replayed through every adapter. Verdicts and suggestions are
//! written by hand from the managers' own help and documentation, never
//! taken from the table.

use super::agent::*;
use super::policy::assert_verdicts;

mod flags;
mod tasks;

/// The registry of the installed checkout.
const REGISTRY: &str = "Projects/babylon/config/projects.toml";

#[test]
fn npm_npx_and_yarn_are_refused_where_pnpm_is_declared() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "pnpm-lock.yaml"]);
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
                (
                    "npx eslint .",
                    Some("pnpm exec eslint .` or `pnpm dlx eslint ."),
                ),
                (
                    "npx -y prettier@3 --check .",
                    Some("pnpm dlx prettier@3 --check ."),
                ),
                (
                    "npx -p typescript tsc -g",
                    Some("pnpm dlx --package typescript tsc -g"),
                ),
                ("npx --unheard-of a b", Some("pnpm exec` or `pnpm dlx")),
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
        home.project("Projects/a", &["package.json", "pnpm-lock.yaml"]);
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
                (
                    "npm ci --omit dev",
                    Some("pnpm install --frozen-lockfile --prod"),
                ),
                (
                    "npm ci --omit 'dev' --ignore-scripts",
                    Some("pnpm install --frozen-lockfile --prod --ignore-scripts"),
                ),
                (
                    "npm --omit dev ci",
                    Some("pnpm install --frozen-lockfile --prod"),
                ),
                (
                    "npm ci --omit optional",
                    Some("pnpm install --frozen-lockfile"),
                ),
                ("npm install --omit dev axios", Some("pnpm add")),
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

/// `pnpm exec` runs the version that the project installed, which `pnpm dlx`
/// ignores. It knows a tool only by the name of its program.
#[test]
fn a_tool_the_project_may_have_installed_is_also_run_from_there() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "pnpm-lock.yaml"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("npx tsc", Some("pnpm exec tsc` or `pnpm dlx tsc")),
                (
                    "npx tsc -p .",
                    Some("pnpm exec tsc -p .` or `pnpm dlx tsc -p ."),
                ),
                ("npx --yes tsc", Some("pnpm exec tsc` or `pnpm dlx tsc")),
                ("npm exec tsc", Some("pnpm exec tsc` or `pnpm dlx tsc")),
                ("npm x -y tsc", Some("pnpm exec tsc` or `pnpm dlx tsc")),
                (
                    "npm exec eslint -- --fix",
                    Some("pnpm exec eslint --fix` or `pnpm dlx eslint --fix"),
                ),
                (
                    "npm exec -- eslint --fix",
                    Some("pnpm exec eslint --fix` or `pnpm dlx eslint --fix"),
                ),
                ("npx tsc@5", Some("pnpm dlx tsc@5")),
                ("npm exec tsc@latest", Some("pnpm dlx tsc@latest")),
                (
                    "npx -p typescript tsc",
                    Some("pnpm dlx --package typescript tsc"),
                ),
                (
                    "npx --package=typescript tsc",
                    Some("pnpm dlx --package typescript tsc"),
                ),
                ("npx --unheard-of -p typescript tsc", Some("pnpm dlx")),
                ("npx --unheard-of a tsc@5", Some("pnpm dlx")),
                ("npx @angular/cli new", Some("pnpm dlx @angular/cli new")),
                ("npx user/repo", Some("pnpm dlx user/repo")),
                (
                    "npm exec --package=typescript -- tsc -p .",
                    Some("pnpm dlx --package typescript tsc -p ."),
                ),
                (
                    "npm exec --package typescript tsc",
                    Some("pnpm dlx --package typescript tsc"),
                ),
            ],
        );
    });
}

/// Each manager looks for a repository under another name once it has put
/// `create-` in front.
#[test]
fn an_initializer_is_named_unless_it_is_a_repository() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "pnpm-lock.yaml"]);
        home.project("Projects/b", &["package.json", "package-lock.json"]);
        home.project("Projects/c", &["package.json", "yarn.lock"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                (
                    "yarn create vite app --framework vue",
                    Some("pnpm create vite app --framework vue"),
                ),
                ("yarn create @scope", Some("pnpm create @scope")),
                ("npm init @scope/a@1", Some("pnpm create @scope/a@1")),
                ("npm create user/repo", None),
                ("npm init github:user/repo", None),
                ("npm create -y https://example.com/a.git", None),
                ("npm create --unheard-of a user/repo", None),
                ("yarn create user/repo", None),
                ("yarn create", None),
            ],
        );
        assert_verdicts(
            agent,
            "Projects/b",
            &[
                (
                    "yarn create vite app --framework vue",
                    Some("npm create vite -- app --framework vue"),
                ),
                ("pnpm create @scope/a", Some("npm create @scope/a")),
                ("pnpm create user/repo", None),
                ("yarn create ./a", None),
            ],
        );
        assert_verdicts(agent, "Projects/c", &[("npm create vite", None)]);
    });
}

#[test]
fn a_yarn_install_for_production_stays_one() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "pnpm-lock.yaml"]);
        home.project("Projects/b", &["package.json", "package-lock.json"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("yarn install --production", Some("pnpm install --prod")),
                ("yarn --prod", Some("pnpm install --prod")),
                (
                    "yarn --production=true --frozen-lockfile",
                    Some("pnpm install --prod --frozen-lockfile"),
                ),
                ("yarn install --production=false", Some("pnpm install")),
                // `-W` allows the root, and does not go there.
                (
                    "yarn add -W axios",
                    Some("pnpm add --ignore-workspace-root-check axios"),
                ),
                ("yarn remove -W axios", Some("pnpm remove axios")),
            ],
        );
        assert_verdicts(
            agent,
            "Projects/b",
            &[
                ("yarn install --production", Some("npm install --omit=dev")),
                (
                    "yarn install --frozen-lockfile --production",
                    Some("npm ci --omit=dev"),
                ),
                (
                    "pnpm install --frozen-lockfile --prod",
                    Some("npm ci --omit=dev"),
                ),
                ("yarn --production=true", Some("npm install --omit=dev")),
            ],
        );
    });
}

#[test]
fn pnpm_and_yarn_are_refused_where_npm_is_declared() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "package-lock.json"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("pnpm install", Some("npm install")),
                ("pnpm i axios", Some("npm install axios")),
                ("pnpm add -D vite", Some("npm install -D vite")),
                // Into the top package, from any folder.
                ("pnpm add -w axios", Some("npm install")),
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

/// pnpm runs every script that a pattern between slashes matches. The others
/// look for a script of that name.
#[test]
fn a_pattern_of_scripts_is_not_named_to_another_manager() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "package-lock.json"]);
        home.project("Projects/b", &["package.json", "yarn.lock"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("pnpm run \"/^build/\"", Some("npm run")),
                ("pnpm run '/^build:(a|b)$/' --watch", Some("npm run")),
                ("pnpm run-script /build/", Some("npm run")),
                (r"pnpm run '/^a\/b/'", Some("npm run")),
                ("pnpm --silent run \"/^build/\"", Some("npm run")),
                ("pnpm run build:a", Some("npm run build:a")),
                // Folders and files, which npm reads alike.
                ("pnpm add /a/b/", Some("npm install /a/b/")),
                ("pnpm add /a.tgz", Some("npm install /a.tgz")),
            ],
        );
        assert_verdicts(
            agent,
            "Projects/b",
            &[("pnpm run \"/^build/\"", Some("yarn run"))],
        );
    });
}

#[test]
fn npm_and_pnpm_are_refused_where_yarn_is_declared() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "yarn.lock"]);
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
                ("npm run build -- true a", Some("yarn run build true a")),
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
fn pip_is_refused_where_uv_is_declared() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "uv.lock"]);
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
                (
                    "pip install --requirement=a.txt pandas",
                    Some("uv add -r a.txt pandas"),
                ),
                ("pip install --quiet=1 pandas", Some("uv add")),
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
                ("pipx install x", None),
                ("uvx ruff", None),
                ("uv tool install x", None),
            ],
        );
    });
}

#[test]
fn venv_and_virtualenv_are_refused_where_uv_is_declared() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "uv.lock"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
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
                (
                    "python3.12 -m venv .venv",
                    Some("uv venv --python 3.12 .venv"),
                ),
                (
                    "python3.12 -m venv --prompt x .venv",
                    Some("uv venv --python 3.12 --prompt x .venv"),
                ),
                (
                    "python3.12 -m venv --copies .venv",
                    Some("uv venv --python 3.12"),
                ),
                (
                    "python3.13.1 -m virtualenv .venv",
                    Some("uv venv --python 3.13.1 .venv"),
                ),
                // The flag says which one, not the name that runs it.
                (
                    "python3.12 -m virtualenv -p 3.11 .venv",
                    Some("uv venv --python 3.11 .venv"),
                ),
                (
                    "python3.12 -m virtualenv --python=3.11 --copies .venv",
                    Some("uv venv"),
                ),
                ("python3.12 -m virtualenv -qp3.11 .venv", Some("uv venv")),
                (
                    "virtualenv --python=python3.11 .venv",
                    Some("uv venv --python python3.11 .venv"),
                ),
                (
                    "virtualenv -p=3.11 --prompt='a b' .venv",
                    Some("uv venv --python 3.11 --prompt 'a b' .venv"),
                ),
                ("virtualenv '--python=python 3' .venv", Some("uv venv")),
                ("virtualenv --python= .venv", Some("uv venv")),
                ("virtualenv --prompt=-x .venv", Some("uv venv")),
                ("virtualenv --clear=1 .venv", Some("uv venv")),
                ("virtualenv --unheard-of=1 .venv", Some("uv venv")),
                ("python3 -m venv ~/.venvs/tool", None),
                ("python3 -m venv /tmp/x", None),
                ("python3 -m venv ../x", None),
                ("virtualenv --version", None),
                ("python -m venv", None),
            ],
        );
    });
}

#[test]
fn poetry_is_refused_where_uv_is_declared() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "uv.lock"]);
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
                    "poetry install --no-root",
                    Some("uv sync --no-install-project"),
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
                (
                    "poetry update -q pandas",
                    Some("uv sync -q --upgrade-package pandas"),
                ),
                ("poetry update 'a\nb'", Some("uv sync --upgrade-package")),
                // Poetry's own flags for groups are not carried over.
                ("poetry install --only main,docs", Some("uv sync")),
                ("poetry install -q --with=docs", Some("uv sync")),
                ("poetry sync --without dev --no-root", Some("uv sync")),
                ("poetry update --only docs", Some("uv sync --upgrade")),
                (
                    "poetry update --with docs pandas",
                    Some("uv sync --upgrade-package"),
                ),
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
        home.project("Projects/a", &["package.json", "requirements.txt"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                ("uv add pandas", Some("pip install pandas")),
                ("uv add --group test pytest", Some("pip install pytest")),
                ("uv add -r a.txt", Some("pip install -r a.txt")),
                ("uv add --dev pytest", Some("pip install pytest")),
                ("uv add ./lib --editable", Some("pip install -e ./lib")),
                (
                    "uv add -q --editable './my lib' ../b[x] /c",
                    Some("pip install -q -e './my lib' -e ../b[x] -e /c"),
                ),
                ("uv add --editable lib/a", Some("pip install -e lib/a")),
                // pip's `-e` takes no name, and a repository only with one.
                ("uv add --editable ./lib pandas", Some("pip install")),
                (
                    "uv add --editable git+https://example.com/a",
                    Some("pip install"),
                ),
                ("uv add --editable -r a.txt ./lib", Some("pip install")),
                ("uv add --editable=./lib pandas", Some("pip install")),
                ("uv add ./lib", Some("pip install ./lib")),
                ("uv add --requirements=a.txt", Some("pip install -r a.txt")),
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

/// pip looks for a requirements file in the folder it runs in, so one that
/// is elsewhere is named by its path.
#[test]
fn the_requirements_file_of_a_pip_project_is_named_from_any_folder() {
    each(|home, agent| {
        for (folder, quoted) in [
            ("Projects/a", false),
            ("Projects/b c", true),
            ("Projects/d$(x)`'e", true),
        ] {
            home.project(
                folder,
                &["package.json", "requirements.txt", "api/src/a.py"],
            );
            let there = home.join(&format!("{folder}/requirements.txt"));
            let there = there.to_str().expect("UTF-8").to_string();
            let there = if quoted {
                format!("'{}'", there.replace('\'', "'\\''"))
            } else {
                there
            };
            let install = format!("pip install -r {there}");
            let quiet = format!("{install} -q");
            let upgrade = format!("pip install --upgrade -r {there}");
            assert_verdicts(
                agent,
                &format!("{folder}/api/src"),
                &[
                    ("uv sync", Some(install.as_str())),
                    ("uv sync --quiet -q", Some(&format!("{install} --quiet -q"))),
                    ("uv sync --unheard-of", Some(&install)),
                    ("poetry install -q", Some(&quiet)),
                    ("poetry update", Some(&upgrade)),
                    // The caller's own file, where the caller is.
                    (
                        "uv add -r requirements.txt",
                        Some("pip install -r requirements.txt"),
                    ),
                    ("poetry update a", Some("pip install --upgrade a")),
                ],
            );
            assert_verdicts(
                agent,
                folder,
                &[
                    ("uv sync", Some("pip install -r requirements.txt")),
                    // Where the command runs, not where the line starts.
                    ("cd api/src && uv sync", Some(&install)),
                    (
                        "cd api/src; cd ../.. && uv sync",
                        Some("pip install -r requirements.txt"),
                    ),
                ],
            );
        }
        // A folder that is not there yet holds no such file.
        let there = home.join("Projects/a/requirements.txt");
        let install = format!("pip install -r {}", there.display());
        assert_verdicts(agent, "Projects/a/new", &[("uv sync", Some(&install))]);
        // The nearest file is the one meant.
        home.write("Projects/a/api/requirements.txt", "");
        assert_verdicts(
            agent,
            "Projects/a/api",
            &[("uv sync", Some("pip install -r requirements.txt"))],
        );
    });
}

/// `--flag=value` says what `--flag value` does, where the flag takes one.
#[test]
fn a_flag_joined_to_its_value_is_carried_over_like_one_beside_it() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "pnpm-lock.yaml"]);
        assert_verdicts(
            agent,
            "Projects/a",
            &[
                (
                    "npx --package=typescript tsc",
                    Some("pnpm dlx --package typescript tsc"),
                ),
                (
                    "npx -y --package='a@1' b -c=d",
                    Some("pnpm dlx --package 'a@1' b -c=d"),
                ),
                // Two flags once the shell is done with it.
                ("npx --package={a,b} c", Some("pnpm dlx")),
                ("npx --package=pnpm x", Some("pnpm dlx --package pnpm x")),
                // A switch: `false` turns it off.
                ("npm run build --silent=false", Some("pnpm run")),
                ("npm install --save-dev=false axios", Some("pnpm add")),
            ],
        );
    });
}

#[test]
fn pip_and_uv_are_refused_where_poetry_is_declared() {
    each(|home, agent| {
        home.project("Projects/a", &["package.json", "poetry.lock"]);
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
                (
                    "uv add ./lib --editable",
                    Some("poetry add ./lib --editable"),
                ),
                (
                    "uv add https://example.com/a.whl",
                    Some("poetry add https://example.com/a.whl"),
                ),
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
                ("uv run https://example.com/a.py", None),
                ("uv run -q http://example.com/a --b", None),
                ("uv run -- https://example.com/a.py", None),
                ("uv run --unheard-of=1 https://example.com/a.py", None),
                ("uv pip install --system x", None),
                ("uv pip list", None),
                ("uv venv", None),
                ("uv run", None),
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
        home.project("Projects/a", &files);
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
        home.project("Projects/a", &["package.json", "pnpm-lock.yaml", "uv.lock"]);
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
        home.project(
            "Projects/a",
            &[
                "package.json",
                "pnpm-lock.yaml",
                "api/uv.lock",
                "old/package-lock.json",
            ],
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
