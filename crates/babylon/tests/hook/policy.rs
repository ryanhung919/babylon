//! Command policy (ADR 0012): what a shell command gets where it runs, each
//! case replayed through every adapter. The verdicts and the suggestions
//! are written by hand from the ticket's rules and the managers' own help,
//! never taken from the rule table.

use std::fs;

use serde_json::{Value, json};

use super::agent::*;
use super::support::mode::Mode;
use super::support::{Home, Outcome};

/// Declares pnpm.
const WEB: &str = "Projects/web";
/// Declares uv.
const API: &str = "Projects/api";

/// Gives [`home`] a project that declares pnpm and one that declares uv.
pub fn furnish(home: &Home) {
    for (project, manifest, lockfile) in [
        (WEB, "package.json", "pnpm-lock.yaml"),
        (API, "pyproject.toml", "uv.lock"),
    ] {
        home.git_repo(project);
        home.write(&format!("{project}/{manifest}"), "{}\n");
        home.write(&format!("{project}/{lockfile}"), "");
    }
}

/// `command` run in `cwd` by the agent `who`, whose state is its own.
pub fn run(agent: &Session, who: &str, cwd: &str, command: &str) -> Outcome {
    let call = json!({
        "tool_name": "Bash", "tool_input": {"command": command}, "agent_id": who,
    });
    let cwd = agent.home.join(cwd);
    let provider = agent.adapter.name;
    sent(agent.home, provider, "PreToolUse", "s", &cwd, call)
}

/// Asserts that `command` in `cwd` is refused with exactly `reason`, where
/// `~` is the home directory.
#[track_caller]
pub fn assert_refused(agent: &Session, cwd: &str, command: &str, reason: &str) {
    let out = run(agent, "a", cwd, command);
    let home = agent.home.path().to_str().expect("UTF-8");
    let said = out.stderr.replace(home, "~");
    let expected = format!("babylon hook: {reason}\n");
    assert_eq!(
        (said.as_str(), out.stdout.as_str(), out.code),
        (expected.as_str(), "", Some(2)),
        "{command} in {cwd}"
    );
}

/// Each command that the refusal `out` names, with what to run instead of
/// it first; empty for one that passed with nothing to say.
#[track_caller]
pub fn corrections(out: &Outcome, case: &str) -> Vec<(String, String)> {
    if out.code == Some(0) {
        let said = (out.stdout.as_str(), out.stderr.as_str());
        assert_eq!(said, ("", ""), "{case}");
        return Vec::new();
    }
    assert_eq!((out.code, out.stdout.as_str()), (Some(2), ""), "{case}");
    assert_eq!(out.stderr.lines().count(), 1, "{case}: {}", out.stderr);
    let start = "babylon hook: Babylon refused this command and nothing in it ran: run `";
    let Some(clauses) = out.stderr.strip_prefix(start) else {
        panic!("{case}: {}", out.stderr);
    };
    let clauses = clauses.split("); run `").map(|clause| {
        let (instead, rest) = clause.split_once("`, not `").expect("what was refused");
        let (written, _) = rest.rsplit_once("` (").expect("the evidence");
        (instead.to_string(), written.to_string())
    });
    clauses.collect()
}

/// Asserts what is refused in each command and the equivalent named: for a
/// command alone, the suggestion, or `None` for one that passes.
#[track_caller]
pub fn assert_verdicts(agent: &Session, cwd: &str, cases: &[(&str, Option<&str>)]) {
    for (command, expected) in cases {
        let case = format!("{command} in {cwd}");
        let found = corrections(&run(agent, "a", cwd, command), &case);
        let found: Vec<_> = found.iter().map(|(instead, _)| instead.as_str()).collect();
        assert_eq!(found, Vec::from_iter(*expected), "{case}");
    }
}

#[test]
fn a_rival_manager_is_refused_in_one_line_with_the_evidence_and_the_equivalent() {
    each(|home, agent| {
        furnish(home);
        assert_refused(
            agent,
            WEB,
            "npm install axios",
            "Babylon refused this command and nothing in it ran: run `pnpm add axios`, not \
             `npm install axios` (pnpm is declared here by ~/Projects/web/pnpm-lock.yaml).",
        );
        assert_refused(
            agent,
            API,
            "pip install pandas",
            "Babylon refused this command and nothing in it ran: run `uv add pandas`, not \
             `pip install pandas` (uv is declared here by ~/Projects/api/uv.lock).",
        );
    });
}

#[test]
fn an_npm_install_is_refused_where_pnpm_is_declared() {
    each(|home, agent| {
        furnish(home);
        let long = format!("npm install {}", "some-package ".repeat(60));
        assert_verdicts(
            agent,
            WEB,
            &[
                ("npm install", Some("pnpm install")),
                ("npm i", Some("pnpm install")),
                ("npm install .", Some("pnpm install")),
                ("npm install --no-audit --no-fund", Some("pnpm install")),
                (
                    "npm i --ignore-scripts",
                    Some("pnpm install --ignore-scripts"),
                ),
                ("npm ci", Some("pnpm install --frozen-lockfile")),
                ("npm clean-install", Some("pnpm install --frozen-lockfile")),
                (
                    "npm ci --ignore-scripts",
                    Some("pnpm install --frozen-lockfile --ignore-scripts"),
                ),
                ("npm i axios react", Some("pnpm add axios react")),
                ("npm add axios@^1.7", Some("pnpm add axios@^1.7")),
                ("npm isntall axios", Some("pnpm add axios")),
                ("npm install -D vite", Some("pnpm add -D vite")),
                (
                    "npm install vite --save-dev",
                    Some("pnpm add vite --save-dev"),
                ),
                ("npm i -E --save axios", Some("pnpm add -E axios")),
                ("npm i -S axios --no-fund", Some("pnpm add axios")),
                // As it is written: quotes, a variable, a line break.
                (
                    "npm install '@types/node@>=20' \"left pad\"",
                    Some("pnpm add '@types/node@>=20' \"left pad\""),
                ),
                ("npm install $PKG", Some("pnpm add $PKG")),
                (
                    "npm install \"$(cat list)\"",
                    Some("pnpm add \"$(cat list)\""),
                ),
                (
                    "npm install \\\n  axios \\\n  react",
                    Some("pnpm add axios react"),
                ),
                // A flag whose equivalent is not known, or arguments that do
                // not fit in one short line, leave the equivalent alone.
                ("npm install --legacy-peer-deps axios", Some("pnpm add")),
                ("npm install axios -f", Some("pnpm add")),
                ("npm install --legacy-peer-deps", Some("pnpm install")),
                ("npm install --omit dev", Some("pnpm install --prod")),
                ("npm install --omit=optional", Some("pnpm install")),
                (
                    "npm ci --omit=optional",
                    Some("pnpm install --frozen-lockfile"),
                ),
                ("npm install -w api axios", Some("pnpm add")),
                ("npm install -- axios", Some("pnpm add")),
                ("npm install \"$(cat list\n)\"", Some("pnpm add")),
                (&long, Some("pnpm add")),
                // Redirections and comments are no part of the command.
                ("npm install axios >log 2>&1 # now", Some("pnpm add axios")),
                (
                    "if ! npm ci; then exit 1; fi",
                    Some("pnpm install --frozen-lockfile"),
                ),
                ("(npm install)", Some("pnpm install")),
                ("npm install | tail -5", Some("pnpm install")),
            ],
        );
    });
}

#[test]
fn a_pip_install_is_refused_where_uv_is_declared() {
    each(|home, agent| {
        furnish(home);
        assert_verdicts(
            agent,
            API,
            &[
                (
                    "pip install 'pandas>=2' numpy",
                    Some("uv add 'pandas>=2' numpy"),
                ),
                ("pip install -q pandas", Some("uv add -q pandas")),
                (
                    "pip install -r requirements.txt",
                    Some("uv add -r requirements.txt"),
                ),
                (
                    "pip install --requirement dev.txt pytest",
                    Some("uv add -r dev.txt pytest"),
                ),
                ("pip install", Some("uv sync")),
                ("pip install .", Some("uv sync")),
                ("pip install -e .", Some("uv sync")),
                ("pip install -e . pytest", Some("uv add pytest")),
                ("pip install -e ../lib", Some("uv add")),
                ("pip install -U pandas", Some("uv add")),
                (
                    "pip install --requirement=dev.txt",
                    Some("uv add -r dev.txt"),
                ),
                ("pip install -rdeps.in", Some("uv add")),
                (
                    "source .venv/bin/activate && pip install pandas",
                    Some("uv add pandas"),
                ),
            ],
        );
    });
}

/// `uv sync` alone removes what an extra of the project needs, so a refusal
/// names every extra, also beside packages, where it takes two commands.
#[test]
fn the_extras_of_the_project_are_named_in_the_equivalent() {
    each(|home, agent| {
        furnish(home);
        assert_refused(
            agent,
            API,
            "pip install '.[dev]' pytest",
            "Babylon refused this command and nothing in it ran: run `uv sync --extra dev` and \
             `uv add pytest`, not `pip install '.[dev]' pytest` (uv is declared here by \
             ~/Projects/api/uv.lock).",
        );
        let dev = Some("uv sync --extra dev");
        let two = Some("uv sync --extra dev --extra test");
        assert_verdicts(
            agent,
            API,
            &[
                ("pip install -e '.[dev]'", dev),
                ("pip install .[dev]", dev),
                ("pip install './[dev]'", dev),
                ("pip install --editable '.[dev]'", dev),
                ("pip install --editable='.[dev]'", dev),
                ("pip install -e'.[dev]'", dev),
                ("pip install -qe '.[dev]'", dev),
                ("pip install -e '.[dev,test]'", two),
                ("pip install -e '.[dev, test]'", two),
                ("pip install -e '.[dev]' '.[test]'", two),
                ("pip install -q '.[dev]'", Some("uv sync -q --extra dev")),
                // A flag with no equivalent is left out, an extra never is.
                ("pip install -U -e '.[dev]'", dev),
                ("pip install --unheard-of -e '.[dev]'", dev),
                ("pip install -c constraints.txt -e '.[dev]'", dev),
                ("pip install \".[$EXTRA]\"", Some("uv sync --extra $EXTRA")),
                // Extras that cannot be read are still asked for.
                ("pip install \".[$(cat extras)]\"", Some("uv sync --extra")),
                ("pip install '.[dev'", Some("uv sync --extra")),
                ("pip install '.[]'", Some("uv sync")),
                (
                    "pip install -q -e '.[dev]' -r a.txt pytest",
                    Some("uv sync -q --extra dev` and `uv add -q -r a.txt pytest"),
                ),
                (
                    "pip install -U '.[dev]' pytest",
                    Some("uv sync --extra dev` and `uv add"),
                ),
                (
                    "pip install '.[dev]' --unheard-of pytest",
                    Some("uv sync --extra dev` or `uv add"),
                ),
            ],
        );
    });
}

/// That is how a missing manager is installed.
#[test]
fn an_install_of_the_declared_manager_alone_passes() {
    each(|home, agent| {
        furnish(home);
        for (cwd, passing) in [
            (
                API,
                vec![
                    "pip install uv",
                    "pip install -U uv",
                    "pip install uv==0.5.1",
                    "pip install 'uv>=0.5,<1'",
                    "pip install 'uv ~= 0.5'",
                    "pip install 'uv[extra]>=0.5'",
                    "pip install -i https://example.com/simple uv",
                    "pip install --unheard-of uv",
                ],
            ),
            (
                WEB,
                vec![
                    "npm install pnpm",
                    "npm i -D pnpm",
                    "npm install pnpm@9",
                    "npm install pnpm@latest --no-fund",
                    "npm install --cache .npm pnpm",
                ],
            ),
        ] {
            let passing: Vec<_> = passing.into_iter().map(|command| (command, None)).collect();
            assert_verdicts(agent, cwd, &passing);
        }
        assert_verdicts(
            agent,
            API,
            &[
                // Beside others it is a package as any other.
                ("pip install uv pandas", Some("uv add uv pandas")),
                ("pip install pandas uv", Some("uv add pandas uv")),
                ("pip install -r a.txt uv", Some("uv add -r a.txt uv")),
                ("pip install -e . uv", Some("uv add uv")),
                // Another package, whose name starts the same.
                ("pip install uv-tool", Some("uv add uv-tool")),
                ("pip install uvicorn", Some("uv add uvicorn")),
                ("pip install uv.whl", Some("uv add uv.whl")),
                ("pip install pnpm", Some("uv add pnpm")),
                // Not installed, but the value of a flag.
                ("pip install --cache-dir uv", Some("uv sync")),
            ],
        );
        assert_verdicts(
            agent,
            WEB,
            &[
                ("npm install pnpm axios", Some("pnpm add pnpm axios")),
                ("npm install pnpm/action", Some("pnpm add pnpm/action")),
                ("npm install uv", Some("pnpm add uv")),
            ],
        );
    });
}

/// The value of a flag is nothing to install, and where the table cannot
/// tell whether a word is one, the refusal says so.
#[test]
fn the_value_of_a_flag_is_not_taken_for_a_package() {
    each(|home, agent| {
        furnish(home);
        assert_refused(
            agent,
            API,
            "pip install --unheard-of thing",
            "Babylon refused this command and nothing in it ran: run `uv sync` or `uv add`, not \
             `pip install --unheard-of thing` (uv is declared here by ~/Projects/api/uv.lock).",
        );
        let either = Some("uv sync` or `uv add");
        assert_verdicts(
            agent,
            API,
            &[
                ("pip install -c constraints.txt -e .", Some("uv sync")),
                ("pip install --constraint a.txt .", Some("uv sync")),
                ("pip install -qc constraints.txt -e .", Some("uv sync")),
                ("pip install -i https://example.com/simple", Some("uv sync")),
                ("pip install --log pip.log -e .", Some("uv sync")),
                ("pip install --group test", Some("uv sync --group test")),
                ("pip install -c constraints.txt pandas", Some("uv add")),
                ("pip install -cconstraints.txt pandas", Some("uv add")),
                ("pip install -c=pandas", Some("uv sync")),
                // The own folder, joined to its flag.
                ("pip install -e.", Some("uv sync")),
                ("pip install -e./", Some("uv sync")),
                ("pip install --editable=.", Some("uv sync")),
                ("pip install -e. pytest", Some("uv add pytest")),
                ("pip install -e../lib", Some("uv add")),
                ("pip install --editable=../lib", Some("uv add")),
                // Known to take none.
                ("pip install --no-deps pandas", Some("uv add")),
                ("pip install -Uv pandas", Some("uv add")),
                ("pip install --unheard-of=a pandas", Some("uv add")),
                // Not known: the word may be its value, one after it not.
                ("pip install -x thing", either),
                ("pip install -Ux thing", either),
                ("pip install --unheard-of a --unknown b", either),
                ("pip install --unheard-of a pandas", Some("uv add")),
                ("pip install pandas --unheard-of a", Some("uv add")),
                ("pip install --unheard-of a -r b.txt", Some("uv add")),
                ("pip install --unheard-of", Some("uv sync")),
                ("pip install --unheard-of -e .", Some("uv sync")),
            ],
        );
        let either = Some("pnpm install` or `pnpm add");
        assert_verdicts(
            agent,
            WEB,
            &[
                ("npm install --cache .npm", Some("pnpm install")),
                ("npm install -w api", Some("pnpm install")),
                ("npm install -Dw api", Some("pnpm install")),
                ("npm install --loglevel error", Some("pnpm install")),
                ("npm install --cache .npm axios", Some("pnpm add")),
                ("npm install --force axios", Some("pnpm add")),
                ("npm install --unheard-of thing", either),
                ("npm install --unheard-of thing axios", Some("pnpm add")),
                // A switch may be given its value.
                ("npm install --audit false", Some("pnpm install")),
                ("npm install --ignore-scripts true", Some("pnpm install")),
                ("npm install --save false axios", Some("pnpm add")),
                // No argument of `ci` is a package.
                (
                    "npm ci --unheard-of thing",
                    Some("pnpm install --frozen-lockfile"),
                ),
            ],
        );
    });
}

/// `-rtest.txt` is `-r` and a file, not a bundle that holds `-t`.
#[test]
fn a_value_joined_to_a_short_flag_is_not_read_as_flags() {
    each(|home, agent| {
        furnish(home);
        assert_verdicts(
            agent,
            API,
            &[
                ("pip install -rrequirements.txt", Some("uv add")),
                ("pip install -qrrequirements.txt", Some("uv add")),
                ("pip install -r\"$FILE\"", Some("uv add")),
                ("pip install -cconstraints.txt", Some("uv sync")),
                ("pip install -ehttps://example.com/a", Some("uv add")),
                // Before the value it is a bundle, and `-t` another folder.
                ("pip install -qtvendor pandas", None),
                ("pip install -Ut vendor pandas", None),
                ("pip install -q$FLAG pandas", None),
            ],
        );
    });
}

#[test]
fn correct_commands_and_all_that_is_no_certain_rival_pass_in_silence() {
    each(|home, agent| {
        furnish(home);
        // One project that declares both, so that neither passes for lack
        // of evidence.
        home.write(&format!("{WEB}/uv.lock"), "");
        let commands = [
            // Correct ones.
            "pnpm install",
            "pnpm add -D vite && pnpm run build",
            "uv add pandas",
            "uv sync; uv run pytest",
            "uv pip install pandas",
            // Only in command position.
            "echo \"npm install\"",
            "echo npm install axios",
            "git commit -m 'npm install axios'",
            "git commit -m \"$(cat <<'EOF'\nnpm install axios\nEOF\n)\"",
            "cat <<EOF\nnpm install axios\nEOF",
            "ls # npm install axios",
            "ls # nothing\n# npm install axios",
            "which npm install",
            "rg 'npm install' docs",
            "npm-check install",
            "[[ npm install ]]",
            // Machine-wide, in another folder, or no install at all.
            "npm install -g pnpm",
            "npm i typescript --global",
            "npm -g install typescript",
            "npm install -Dg typescript",
            "npm install --location=global typescript",
            "npm install --location global typescript",
            "npm install --legacy-peer-deps -g typescript",
            "npm install --omit -g typescript",
            "npm --prefix ../other install",
            "npm install --prefix ../other axios",
            "npm install --prefix=../other",
            "npm install -C ../other",
            "npm install --help",
            "npm install --dry-run axios",
            "pip install --user pandas",
            "pip install --break-system-packages pandas",
            "pip install --target ./vendor pandas",
            "pip install pandas -t vendor",
            "pip install --prefix=/opt/x pandas",
            "pip install --dry-run pandas",
            // No equivalent in the table.
            "npm",
            "npm --version",
            "npm view axios version",
            "npm login",
            "pip",
            "pip list",
            "pip show pandas",
            "pip --python 3.12 install pandas",
            // Not known until it runs.
            "$NPM install axios",
            "npm $COMMAND axios",
            "npm install $\"-g\" $'-g' -$FLAG",
            "npm install \"--$SCOPE\" typescript",
            "\"npm\" install axios",
            "\\npm install axios",
            // What cannot be read confidently.
            "npm install 'axios",
            "npm install $(cat list",
            "install() { npm install axios; }",
            "case $1 in a) npm install axios ;; esac",
            "sh -c 'npm install axios'",
            // The folder is not known after these.
            "pushd . && npm install && popd",
            "popd; npm install",
            "builtin cd . && npm install",
            "command cd . && npm install",
            "for d in a b; do cd $d; npm install; done",
        ];
        assert_verdicts(agent, WEB, &commands.map(|command| (command, None)));
    });
}

#[test]
fn each_command_of_a_line_is_judged_on_its_own() {
    each(|home, agent| {
        furnish(home);
        home.write(&format!("{WEB}/uv.lock"), "");
        assert_refused(
            agent,
            WEB,
            "pnpm install && npm install axios && pip install pandas; npm install axios",
            "Babylon refused this command and nothing in it ran: run `pnpm add axios`, not \
             `npm install axios` (pnpm is declared here by ~/Projects/web/pnpm-lock.yaml); run \
             `uv add pandas`, not `pip install pandas` (uv is declared here by \
             ~/Projects/web/uv.lock).",
        );
        let named = |command: &str| {
            let found = corrections(&run(agent, "a", WEB, command), command);
            let found = found.into_iter().map(|(_, written)| written);
            found.collect::<Vec<_>>()
        };
        for (command, expected) in [
            ("npm ci || npm install", vec!["npm ci", "npm install"]),
            ("npm view a | npm i b & npm login", vec!["npm i b"]),
            ("npm install -g a; npm install b", vec!["npm install b"]),
            // The folder is known up to the `cd`, and the text up to the
            // quote that is never closed.
            ("npm i a && cd - && npm i b", vec!["npm i a"]),
            ("npm i a; npm i b 'c", vec!["npm i a"]),
        ] {
            assert_eq!(named(command), expected, "{command}");
        }
        // A refusal does not grow without end.
        let many: Vec<_> = (0..30).map(|n| format!("npm i p{n}")).collect();
        assert_eq!(named(&many.join("; ")), many[..10], "30 commands");
    });
}

/// The working directory decides, and not another path the command names.
/// Evidence is there in every case, so only the scope tells them apart.
#[test]
fn only_a_project_or_a_greenfield_directory_is_policed() {
    each(|home, agent| {
        furnish(home);
        let clone = |folder: &str| {
            home.git_repo(folder);
            home.write(&format!("{folder}/pnpm-lock.yaml"), "");
        };
        clone("Elsewhere/unrelated");
        clone("Projects/clones/foo");
        clone(&format!("{WEB}/vendor/lib"));
        clone("Projects/dragunov-archive");
        home.write("Elsewhere/plain/pnpm-lock.yaml", "");
        home.folder(&format!("{WEB}/src/deep"));
        let web = home.join(WEB);
        let tree = home.worktree(&web, "Elsewhere/tree");
        fs::write(tree.join("pnpm-lock.yaml"), "").expect("a lockfile");

        for (cwd, expected) in [
            (WEB, Some("pnpm install")),
            ("Projects/web/src/deep", Some("pnpm install")),
            ("Projects/web/src/not-yet", Some("pnpm install")),
            // A linked worktree, wherever it is, is its project's.
            ("Elsewhere/tree", Some("pnpm install")),
            // Greenfield: the default stands in, also before the folder is
            // there, and in the projects root itself.
            ("Projects/scratch", Some("pnpm install")),
            ("Projects/clones", Some("pnpm install")),
            ("Projects/not-yet", Some("pnpm install")),
            ("Projects", Some("pnpm install")),
            // No project: a repository or folder outside the projects root,
            // one nested below a greenfield directory or a project, and an
            // ignored one.
            ("Elsewhere/unrelated", None),
            ("Elsewhere/plain", None),
            ("Projects/clones/foo", None),
            ("Projects/web/vendor/lib", None),
            ("Projects/dragunov-archive", None),
        ] {
            assert_verdicts(agent, cwd, &[("npm install", expected)]);
        }
        let command = format!("npm install {}", web.display());
        assert_verdicts(agent, "Elsewhere/unrelated", &[(&command, None)]);
        let outside = home.join("Elsewhere/unrelated");
        let command = format!("npm install {}", outside.display());
        let instead = format!("pnpm add {}", outside.display());
        assert_verdicts(agent, WEB, &[(&command, Some(&instead))]);
    });
}

#[test]
fn a_project_that_declares_another_manager_or_none_clearly_is_left_alone() {
    each(|home, agent| {
        for (name, files) in [
            (
                "npm",
                vec![("package-lock.json", ""), ("requirements.txt", "")],
            ),
            ("none", vec![("package.json", "{}")]),
            ("both", vec![("pnpm-lock.yaml", ""), ("yarn.lock", "")]),
            (
                "broken",
                vec![
                    ("package.json", "{\"packageManager\": "),
                    ("pnpm-lock.yaml", ""),
                ],
            ),
            (
                "list",
                vec![("package.json", "[\"pnpm@9\"]"), ("pnpm-lock.yaml", "")],
            ),
            (
                "folder",
                vec![("package.json", "{}"), ("pnpm-lock.yaml/a", "")],
            ),
        ] {
            let project = format!("Projects/{name}");
            home.git_repo(&project);
            for (file, text) in files {
                home.write(&format!("{project}/{file}"), text);
            }
            let commands = ["npm install axios", "npm ci", "pip install pandas"];
            let commands = commands.map(|command| (command, None));
            // With no manifest `both` is greenfield, where uv is the default.
            let count = if name == "both" { 2 } else { 3 };
            assert_verdicts(agent, &project, &commands[..count]);
        }
        // Evidence that cannot be read declares nothing.
        home.git_repo("Projects/locked");
        let manifest = home.write(
            "Projects/locked/package.json",
            "{\"packageManager\": \"pnpm@9\"}",
        );
        assert_refused(
            agent,
            "Projects/locked",
            "npm ci",
            "Babylon refused this command and nothing in it ran: run `pnpm install \
             --frozen-lockfile`, not `npm ci` (pnpm is declared here by packageManager in \
             ~/Projects/locked/package.json).",
        );
        let locked = Mode::set(&manifest, 0o000, 0o600);
        assert_verdicts(agent, "Projects/locked", &[("npm ci", None)]);
        drop(locked);
        assert_refused(
            agent,
            "Projects/scratch",
            "npm ci",
            "Babylon refused this command and nothing in it ran: run `pnpm install \
             --frozen-lockfile`, not `npm ci` (pnpm is declared here by Babylon's default in the \
             greenfield directory ~/Projects/scratch).",
        );
    });
}

/// The refusal holds the correction alone and records nothing as emitted,
/// so the corrected command, a first touch still, runs with the chain.
#[test]
fn a_refusal_at_a_first_touch_leaves_the_chain_to_the_retry() {
    each(|home, agent| {
        home.write(&format!("{DRAGUNOV}/pnpm-lock.yaml"), "");
        for _ in 0..2 {
            assert_refused(
                agent,
                DRAGUNOV,
                "npm install axios",
                "Babylon refused this command and nothing in it ran: run `pnpm add axios`, not \
                 `npm install axios` (pnpm is declared here by \
                 ~/Projects/dragunov/pnpm-lock.yaml).",
            );
        }
        let file = agent.adapter.file;
        let nothing = json!([
            null,
            [[file, "not_held"], [format!("api/{file}"), "not_held"]]
        ]);
        let holding = holds(home, agent.adapter.name, "s", Some("a"));
        assert_eq!(holding, nothing, "the refusal was recorded");
        let retry = run(agent, "a", DRAGUNOV, "pnpm add axios");
        attached(&retry, &["Rules.", "project `dragunov`"]);
        silent(&run(agent, "a", DRAGUNOV, "pnpm add axios"));
        // Now that the agent has the chain, the same command is refused as
        // before.
        let again = run(agent, "a", DRAGUNOV, "npm install axios");
        assert_eq!(corrections(&again, "again").len(), 1);
    });
}

/// Policy needs no state, so none can change what it says: not one that is
/// locked by another process, corrupt or not writable.
#[test]
fn a_refusal_does_not_depend_on_the_agents_state() {
    each(|home, agent| {
        furnish(home);
        let npm = [("npm install axios", Some("pnpm add axios"))];
        silent(&run(agent, "a", WEB, "ls"));
        let locks = every_lock(home);
        assert_verdicts(agent, WEB, &npm);
        drop(locks);
        for state in fs::read_dir(home.join(AGENTS)).expect("the states") {
            let path = state.expect("a state").path();
            if path.is_file() {
                fs::write(path, "{not json").expect("damage it");
            }
        }
        assert_verdicts(agent, WEB, &npm);
        fs::remove_dir_all(home.join(AGENTS)).expect("remove the states");
        home.write(AGENTS, "");
        assert_verdicts(agent, WEB, &npm);
    });
}

/// Agents at work side by side in one project, half of them wrong.
#[test]
fn of_parallel_calls_each_gets_its_own_verdict() {
    each(|home, agent| {
        furnish(home);
        std::thread::scope(|scope| {
            for number in 0..8 {
                scope.spawn(move || {
                    let (command, expected) = match number % 2 {
                        0 => ("npm install axios", Some("pnpm add axios")),
                        _ => ("pnpm add axios", None),
                    };
                    let out = run(agent, &format!("a{number}"), WEB, command);
                    let found = corrections(&out, command);
                    assert_eq!(found.first().map(|(instead, _)| instead.as_str()), expected);
                });
            }
        });
    });
}

/// A crash would block the call, so whatever the line, the hook passes it in
/// silence or refuses it by policy, also a line that is very long or holds
/// very many commands.
#[test]
fn no_command_text_crashes_or_stalls_the_hook() {
    each(|home, agent| {
        furnish(home);
        let many = |piece: &str| piece.repeat(200_000 / piece.len());
        let distinct: String = (0..20_000).map(|n| format!("npm i p{n};")).collect();
        for command in [
            "",
            " ",
            "\0",
            "npm\0install",
            "npm install \0",
            "npm install \u{1b}[31m\u{202e}",
            "npm install é -é --é=é",
            "npm é",
            "npm install -",
            "npm install --",
            "npm install =",
            "npm install -=",
            "npm install ''",
            "npm '' \"\" install",
            "'' install",
            "npm install -r",
            "pip install -r",
            "pip install -e",
            "pip install -é",
            "pip install -ré -e.é[é",
            "pip install --",
            "pip install --=",
            "pip install '.[' '.]' './[,,]'",
            "pip install uvé",
            "npm install \\",
            "npm install <<EOF",
            "npm\ninstall",
            "((((",
            "))))",
            "`npm install",
            &many("npm install "),
            &many("npm install;"),
            &many("npm view;"),
            &many("npm install -D "),
            &format!("npm install -{}", many("D")),
            &format!("pip install -{}r a", many("U")),
            &format!("pip install '.[{}]'", many("a,")),
            &many("("),
            &many("'npm' \"install\" "),
            &distinct,
        ] {
            let shown: String = command.chars().take(40).collect();
            corrections(&run(agent, "a", WEB, command), &shown);
        }
        // A project where npm is right looks each of them up as well.
        home.git_repo("Projects/npm");
        home.write("Projects/npm/package-lock.json", "");
        assert_verdicts(agent, "Projects/npm", &[(&distinct, None)]);
    });
}

/// A payload whose command is no text is malformed: it blocks, as any
/// other, and names no equivalent.
#[test]
fn a_command_that_is_no_text_fails_closed() {
    each(|home, agent| {
        furnish(home);
        let cwd = home.join(WEB);
        for command in [Value::Null, json!(["npm", "install"]), json!(7)] {
            let call = json!({"tool_name": "Bash", "tool_input": {"command": command}});
            let out = sent(home, agent.adapter.name, "PreToolUse", "s", &cwd, call);
            refused(&out, &["its hook failed: cannot read the hook payload"]);
        }
    });
}
