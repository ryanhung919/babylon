//! Scaffolding by hand in a greenfield directory is refused with the
//! `babylon init` command to run (ADR 0015). The commands are in the corpus
//! too; here are the places, the writes and what the refusal says. Verdicts
//! written by hand.

use serde_json::json;

use super::agent::*;
use super::policy::{assert_refused, assert_verdicts, corrections, run};
use super::support::{Home, Outcome};

const IDEA: &str = "Projects/idea";
const PYTHON: &str = "~/.local/bin/babylon init idea --python";
const TYPESCRIPT: &str = "~/.local/bin/babylon init idea --typescript";
const RUST: &str = "~/.local/bin/babylon init idea --rust";
const NEXTJS: &str = "~/.local/bin/babylon init idea --typescript --nextjs";

/// Every initializer, with what is named instead of it in `idea`.
const INITIALIZERS: [(&str, &str); 13] = [
    ("uv init", PYTHON),
    ("uv init --bare", PYTHON),
    ("uv init --name a --python 3.13 --lib api", PYTHON),
    ("pnpm init", TYPESCRIPT),
    ("pnpm create vite . --template react-ts", TYPESCRIPT),
    (
        "pnpm create next-app@latest . --ts --import-alias '@/*'",
        NEXTJS,
    ),
    ("npm init -y", TYPESCRIPT),
    ("npm init", TYPESCRIPT),
    ("npm create vite@latest . -- --template vue", TYPESCRIPT),
    ("npm init create-next-app", NEXTJS),
    ("yarn create vite", TYPESCRIPT),
    ("cargo new api --lib", RUST),
    ("cargo +nightly init", RUST),
];

fn write(agent: &Session, file: &str) -> Outcome {
    agent.write(file)
}

#[test]
fn every_initializer_is_refused_in_a_greenfield_directory_and_nowhere_else() {
    each(|home, agent| {
        home.folder(&format!("{IDEA}/src"));
        for cwd in [IDEA, "Projects/idea/src"] {
            for (command, instead) in INITIALIZERS {
                assert_verdicts(agent, cwd, &[(command, Some(instead))]);
            }
        }
        // A repository with no manifest is greenfield still.
        home.git_repo("Projects/fresh");
        let fresh = Some("~/.local/bin/babylon init fresh --rust");
        assert_verdicts(agent, "Projects/fresh", &[("cargo init", fresh)]);

        home.project("Projects/web", &["package.json"]);
        home.write("Projects/draft/pyproject.toml", "");
        home.git_repo("Projects/idea/vendor");
        home.folder("Projects/dragunov-archive");
        for cwd in [
            "Projects/web",
            "Projects/draft",
            "Projects/idea/vendor",
            "Projects/dragunov-archive",
            "Elsewhere/unrelated",
        ] {
            assert_not_redirected(agent, cwd);
        }
    });
}

/// The folder the project is started in decides, not the one the command
/// runs in, and gives the name if `babylon init` takes it.
#[test]
fn the_folder_an_initializer_names_decides() {
    each(|home, agent| {
        home.folder(IDEA);
        home.folder("Projects/My App");
        home.project("Projects/web", &["package.json"]);
        assert_verdicts(
            agent,
            "Projects",
            &[
                ("uv init", Some("~/.local/bin/babylon init <name> --python")),
                ("uv init idea", Some(PYTHON)),
                ("uv init ./idea/api", Some(PYTHON)),
                ("pnpm create next-app idea --ts", Some(NEXTJS)),
                // Perhaps `idea` is the value of the flag.
                (
                    "pnpm create vite --template idea",
                    Some("~/.local/bin/babylon init <name> --typescript"),
                ),
                (
                    "cargo new 'My App'",
                    Some("~/.local/bin/babylon init <name> --rust"),
                ),
                ("cargo new web", None),
                ("pnpm create vite --template react-ts web", None),
                ("pnpm create vite dragunov-archive", None),
            ],
        );
        assert_verdicts(
            agent,
            IDEA,
            &[
                ("uv init /tmp/x", None),
                ("cargo new ../../Elsewhere/x", None),
                ("uv init \"$DIR\"", None),
                ("pnpm create vite --out /tmp/x", None),
                ("pnpm create $STARTER", None),
                ("HOME=/tmp; cargo new ~/Projects/x", None),
                ("uv init ../web/api", None),
            ],
        );
        assert_verdicts(
            agent,
            "Elsewhere/unrelated",
            &[
                ("cargo new ~/Projects/idea", Some(RUST)),
                ("cd ~/Projects/idea && uv init", Some(PYTHON)),
            ],
        );
    });
}

#[test]
fn what_starts_no_project_is_not_redirected() {
    each(|home, agent| {
        home.folder(IDEA);
        let passing = [
            "git init",
            "npx create-next-app@latest .",
            "npx create-vite app",
            "uv init --script a.py",
            "uv init --help",
            "uv --directory /tmp init",
            "pnpm -C /tmp init",
            "pnpm create",
            "cargo build",
            "cargo --heard-of init",
            "echo uv init",
            "sh -c 'uv init'",
        ];
        assert_verdicts(agent, IDEA, &passing.map(|command| (command, None)));
        assert_verdicts(agent, IDEA, &[("git init && uv init", Some(PYTHON))]);
    });
}

#[test]
fn the_refusal_says_why_and_names_no_command_that_is_refused_there() {
    each(|home, agent| {
        home.folder(IDEA);
        assert_refused(
            agent,
            IDEA,
            "uv init && pip install pandas",
            "Babylon refused this command and nothing in it ran: run `~/.local/bin/babylon init \
             idea --python`, not `uv init` (a new project directly under the projects root \
             starts with it); run `~/.local/bin/babylon init idea --python` and then `uv add \
             pandas`, not `pip install pandas` (uv is declared here by Babylon's default in the \
             greenfield directory ~/Projects/idea).",
        );
        let in_root =
            "~/.local/bin/babylon init <name> --python` and then, in its folder, `uv add a";
        assert_verdicts(agent, "Projects", &[("pip install a", Some(in_root))]);
        let others = [
            "npm install axios",
            "npm create vite /tmp/x",
            "npm create vite /tmp/x --framework vue",
            "yarn create vite \"$X\"",
            "npm exec create-vite",
            "poetry add a",
            "make test",
        ];
        let initializers = INITIALIZERS.map(|(command, _)| command);
        for cwd in ["Projects", IDEA] {
            for command in initializers.iter().chain(&others) {
                let found = corrections(&run(agent, "a", cwd, command), command);
                assert_eq!(found.len(), 1, "{command} in {cwd}");
                for named in found[0].0.split('`').step_by(2) {
                    assert_verdicts(agent, cwd, &[(named, None)]);
                }
            }
        }
    });
}

/// Asserts that no initializer is refused in `cwd`.
#[track_caller]
fn assert_not_redirected(agent: &Session, cwd: &str) {
    for (command, _) in INITIALIZERS {
        let out = run(agent, "a", cwd, command);
        assert!(!out.stderr.contains("babylon init"), "{command} in {cwd}");
    }
    let own = ["uv init", "pnpm init", "npm init -y", "cargo new api"];
    assert_verdicts(agent, cwd, &own.map(|command| (command, None)));
}

/// Existing work is left alone, with no manifest at its root either, however
/// git keeps the commit. The defaults hold there all the same.
#[test]
fn a_repository_with_a_commit_is_not_redirected() {
    each(|home, agent| {
        home.project("Projects/shop", &["api/pyproject.toml"]);
        let shop = home.join("Projects/shop");
        assert_verdicts(
            agent,
            "Projects/shop",
            &[("uv init", Some("~/.local/bin/babylon init shop --python"))],
        );
        home.commit_all(&shop);
        let passes = || {
            for cwd in ["Projects/shop", "Projects/shop/api"] {
                assert_not_redirected(agent, cwd);
            }
            assert_verdicts(agent, "Projects", &[("cargo new shop/core", None)]);
            silent(&write(agent, "Projects/shop/package.json"));
        };
        passes();

        let main = home.join("Projects/shop/.git/refs/heads/main");
        assert!(main.is_file());
        home.git(&shop, ["pack-refs", "--all"]);
        assert!(!main.exists());
        passes();
        home.worktree(&shop, "Projects/shop-tree");
        home.git(&shop, ["worktree", "add", "-q", "-b", "b", "trees/b"]);
        home.git(&shop, ["pack-refs", "--all"]);
        assert_not_redirected(agent, "Projects/shop-tree");
        assert_not_redirected(agent, "Projects/shop/trees/b");
        // A branch with no commit yet, of a repository with some.
        home.git(&shop, ["checkout", "-q", "--orphan", "new"]);
        passes();
        home.git(&shop, ["checkout", "-q", "--detach", "main"]);
        passes();

        assert_verdicts(
            agent,
            "Projects/shop",
            &[
                ("npm install axios", Some("pnpm add axios")),
                (
                    "pip install pandas",
                    Some("uv init --bare` and then `uv add pandas"),
                ),
                ("uv init --bare && uv add pandas", None),
                ("make test", Some("just test")),
            ],
        );
    });
}

#[test]
fn a_repository_with_no_commit_is_redirected_and_one_that_cannot_be_read_is_not() {
    each(|home, agent| {
        let fresh = home.git_repo("Projects/fresh");
        let instead = "~/.local/bin/babylon init fresh --python";
        let refused = |cwd: &str| assert_verdicts(agent, cwd, &[("uv init", Some(instead))]);
        refused("Projects/fresh");
        home.write("Projects/fresh/README.md", "");
        home.git(&fresh, ["status"]);
        home.git(&fresh, ["pack-refs", "--all"]);
        refused("Projects/fresh");
        // A repository around the projects root is not the folder's own.
        home.git_repo("Projects");
        home.write("Projects/.gitignore", "*");
        home.git(
            &home.join("Projects"),
            ["add", "--force", "--", ".gitignore"],
        );
        home.commit_all(&home.join("Projects"));
        home.folder(IDEA);
        assert_verdicts(agent, IDEA, &[("uv init", Some(PYTHON))]);
        assert_verdicts(agent, "Projects", &[("uv init", None)]);

        // Perhaps there is a commit. A pipe would hold a reader for ever.
        for (at, damage) in ["HEAD", "packed-refs", "refs"].into_iter().enumerate() {
            let name = format!("Projects/damaged{at}");
            let git = home.git_repo(&name).join(".git");
            let part = git.join(damage);
            let _ = std::fs::remove_file(&part);
            let _ = std::fs::remove_dir_all(&part);
            home.fifo(&format!("{name}/.git/{damage}"));
            assert_not_redirected(agent, &name);
            silent(&write(agent, &format!("{name}/Cargo.toml")));
        }
        for (at, head) in ["", "\0", "refs/heads/main"].into_iter().enumerate() {
            let name = format!("Projects/odd{at}");
            home.git_repo(&name);
            home.write(&format!("{name}/.git/HEAD"), head);
            assert_not_redirected(agent, &name);
        }
        // As git leaves these files where it keeps the refs in tables.
        let tables = home.git_repo("Projects/tables").join(".git/refs/heads");
        std::fs::remove_dir(&tables).expect("no branches");
        home.write("Projects/tables/.git/refs/heads", "tables");
        home.write("Projects/tables/.git/HEAD", "ref: refs/heads/.invalid\n");
        assert_not_redirected(agent, "Projects/tables");
    });
}

/// `babylon init` makes no repository around another one, so the redirect must
/// not name it there. What it takes for one is in `tests/init/refusals.rs`.
#[test]
fn a_folder_that_holds_a_repository_is_not_redirected() {
    each(|home, agent| {
        home.git_repo("Projects/demo/api");
        home.folder("Projects/demo/src");
        let demo = home.join("Projects/demo");
        let passes = || {
            assert_not_redirected(agent, "Projects/demo");
            assert_not_redirected(agent, "Projects/demo/src");
            let lines = [
                "uv init demo",
                "cd demo && cargo init",
                "mkdir -p demo/new && cd demo/new && uv init",
                // Perhaps `demo` is the folder.
                "pnpm create vite --template demo",
            ];
            assert_verdicts(agent, "Projects", &lines.map(|line| (line, None)));
            for manifest in ["pyproject.toml", "package.json", "Cargo.toml"] {
                silent(&write(agent, &format!("Projects/demo/{manifest}")));
            }
        };
        passes();
        home.git(&demo, ["init"]);
        passes();
        // `init` stops at a folder it cannot list, too.
        home.set_mode("Projects/demo", 0o311);
        passes();
        home.set_mode("Projects/demo", 0o755);

        // The projects root holds repositories, and a new folder in it none.
        assert_verdicts(
            agent,
            "Projects",
            &[
                ("uv init", Some("~/.local/bin/babylon init <name> --python")),
                ("uv init idea", Some(PYTHON)),
            ],
        );
        // Further down, a link and a file are none directly below it.
        home.git_repo("Projects/idea/libs/api");
        home.symlink(&demo.join("api"), "Projects/idea/api");
        home.write("Projects/idea/web/.git", "not a repository");
        home.write("Projects/idea/notes", "");
        assert_verdicts(agent, IDEA, &[("uv init", Some(PYTHON))]);
        refused(&write(agent, "Projects/idea/pyproject.toml"), &[PYTHON]);
    });
}

/// Nor may a refusal of another manager's command name it there.
#[test]
fn what_adds_to_a_folder_that_holds_a_repository_starts_the_project_without_init() {
    each(|home, agent| {
        home.git_repo("Projects/demo/api");
        home.folder("Projects/demo/src");
        let named = "uv init --bare` and then `uv add pandas";
        assert_refused(
            agent,
            "Projects/demo",
            "pip install pandas",
            "Babylon refused this command and nothing in it ran: run `uv init --bare` and then \
             `uv add pandas`, not `pip install pandas` (uv is declared here by Babylon's default \
             in the greenfield directory ~/Projects/demo).",
        );
        for cwd in ["Projects/demo", "Projects/demo/src"] {
            assert_verdicts(
                agent,
                cwd,
                &[
                    ("pip install pandas", Some(named)),
                    ("poetry add pandas", Some(named)),
                    ("uv init --bare && uv add pandas", None),
                    ("npm install axios", Some("pnpm add axios")),
                ],
            );
        }
        let line = "cd demo && pip install pandas";
        assert_verdicts(agent, "Projects", &[(line, Some(named))]);
        // One that cannot be listed may hold evidence for pip.
        home.set_mode("Projects/demo", 0o311);
        assert_verdicts(agent, "Projects/demo", &[("pip install pandas", None)]);
        home.set_mode("Projects/demo", 0o755);

        // Further down is none directly below it.
        home.git_repo("Projects/idea/libs/api");
        let init = "~/.local/bin/babylon init idea --python` and then `uv add pandas";
        assert_verdicts(agent, IDEA, &[("pip install pandas", Some(init))]);
    });
}

/// `babylon init` refuses one that has a manifest staged, so the redirect
/// must not name it there. A plain `git init` leaves no index.
#[test]
fn a_repository_with_something_staged_is_not_redirected() {
    each(|home, agent| {
        let shop = home.folder("Projects/shop");
        home.git(&shop, ["init"]);
        home.furnish("Projects/shop", &["api/pyproject.toml"]);
        let instead = "~/.local/bin/babylon init shop --python";
        for cwd in ["Projects/shop", "Projects/shop/api"] {
            assert_verdicts(agent, cwd, &[("uv init", Some(instead))]);
        }
        let manifest = "Projects/shop/pyproject.toml";
        assert!(write(agent, manifest).stderr.contains(instead));

        home.git(&shop, ["add", "--all"]);

        let passes = || {
            for cwd in ["Projects/shop", "Projects/shop/api"] {
                assert_not_redirected(agent, cwd);
            }
            silent(&write(agent, manifest));
        };
        passes();
        // The hook only looks whether it is there.
        for text in ["", "\0"] {
            home.write("Projects/shop/.git/index", text);
            passes();
        }
        let index = shop.join(".git/index");
        std::fs::remove_file(&index).expect("remove it");
        home.fifo("Projects/shop/.git/index");
        passes();
        std::fs::remove_file(&index).expect("remove it");
        assert_verdicts(agent, "Projects/shop", &[("uv init", Some(instead))]);
    });
}

/// `mkdir idea && cd idea && uv init` is how a project is usually started.
#[test]
fn a_folder_the_line_makes_is_followed() {
    each(|home, agent| {
        let unnamed = "~/.local/bin/babylon init <name> --python";
        assert_verdicts(
            agent,
            "Projects",
            &[
                ("mkdir idea && cd idea && uv init", Some(PYTHON)),
                (
                    "mkdir -p idea/api && cd idea && pnpm init",
                    Some(TYPESCRIPT),
                ),
                ("mkdir -p idea/api; cd idea/api; cargo init", Some(RUST)),
                ("mkdir idea\ncd idea\nuv init", Some(PYTHON)),
                ("mkdir a idea && cd ./idea/ && uv init", Some(PYTHON)),
                (
                    "mkdir -- idea && cd idea && git init -q && uv init",
                    Some(PYTHON),
                ),
                ("(mkdir idea && cd idea && uv init) && ls", Some(PYTHON)),
                ("mkdir idea 2>/dev/null && cd idea && uv init", Some(PYTHON)),
                (
                    "mkdir idea && cd idea && mkdir -p src/{a,b} && uv init",
                    Some(PYTHON),
                ),
                (
                    "mkdir idea && cd idea && mkdir src && cd src && uv init",
                    Some(PYTHON),
                ),
                (
                    "mkdir idea && mkdir idea/api && cd idea/api && uv init",
                    Some(PYTHON),
                ),
                ("mkdir idea && env -C idea uv init", Some(PYTHON)),
                (
                    "mkdir idea && cd idea && uv init . && uv add a",
                    Some(PYTHON),
                ),
                (
                    "cd ~/Projects && mkdir -p idea/api && cargo new idea/b",
                    Some(RUST),
                ),
                ("uv init idea > a.log", Some(PYTHON)),
                (
                    "cd ~/Projects && mkdir idea; cd idea; uv init",
                    Some(PYTHON),
                ),
                ("mkdir 'My App' && cd 'My App' && uv init", Some(unnamed)),
            ],
        );
        assert_verdicts(
            agent,
            "Elsewhere/unrelated",
            &[
                (
                    "mkdir -p ~/Projects/idea && cd ~/Projects/idea && uv init",
                    Some(PYTHON),
                ),
                ("mkdir idea && cd idea && uv init", None),
            ],
        );
        home.folder(&format!("{IDEA}/src"));
        assert_verdicts(
            agent,
            "Projects/idea/src",
            &[("mkdir ../new && cd ../new && uv init", Some(PYTHON))],
        );
    });
}

/// It may hold something by then, or the line may be elsewhere.
#[test]
fn a_folder_that_is_perhaps_not_new_and_empty_is_not_followed() {
    each(|home, agent| {
        home.project("Projects/web", &["package.json"]);
        home.folder("Projects/dragunov-archive");
        let passing = [
            "mkdir idea && cp -r web/. idea && cd idea && uv init",
            "mkdir idea && cd idea && tar xf ../a.tar && uv init",
            "mkdir idea && cd idea && npx degit a/b . && pnpm init",
            "mkdir idea && cat > idea/pyproject.toml <<E && cd idea && uv init\na\nE",
            "mkdir idea && cd idea && > package.json && pnpm init",
            "mkdir idea && cd idea > idea/package.json && pnpm init",
            "mkdir idea && cd idea && git init \"$(cp -r ../web/. .)\" && pnpm init",
            "mkdir idea && cd idea && git clone https://example.com/foo . && uv init",
            "tar xf a.tar & mkdir idea && cd idea && uv init",
            "mkdir idea & cd idea && uv init",
            "mkdir idea | cd idea; cd idea && uv init",
            "mkdir idea/api; cd idea/api; uv init",
            "mkdir -m 700 idea && cd idea && uv init",
            "mkdir \"$X\" && cd \"$X\" && uv init",
            "mkdir -p idea/{a,b} && cd idea && uv init",
            "mkdir idea web && cd idea && uv init",
            "mkdir -p web && cd web && uv init",
            "mkdir -p web/api && cd web/api && uv init",
            "mkdir dragunov-archive/a && cd dragunov-archive/a && uv init",
            "mkdir idea && cd other && uv init",
            "mkdir idea && cd idea && cd ../web && uv init",
            "if true; then mkdir idea; fi; cd idea && uv init",
            "test -d idea || mkdir idea; cd idea && uv init",
            "f() { mkdir idea; }; f; cd idea && uv init",
            "mkdir idea && pushd idea && uv init",
            "CDPATH=/tmp; mkdir idea && cd idea && uv init",
            // For the redirect alone.
            "mkdir idea && cd idea && npm install axios",
            "mkdir idea && cd idea && git config user.name Jo",
            "mkdir idea && cd idea && npx create-vite .",
        ];
        assert_verdicts(agent, "Projects", &passing.map(|command| (command, None)));
        assert!(!home.join(IDEA).exists());
    });
}

/// Whatever could write before an initializer may have started the project
/// already, in any folder, on disk or not.
#[test]
fn an_initializer_after_something_that_could_write_is_not_redirected() {
    each(|home, agent| {
        home.project("Projects/web", &["package.json"]);
        let anywhere = [
            "npx create-next-app idea && mkdir -p idea/api && cd idea/api && uv init",
            "~/.local/bin/babylon init idea --typescript && mkdir -p idea/api && cd idea/api && uv init",
            "cp -r web idea && mkdir -p idea/api && cd idea/api && uv init",
            "tar xf idea.tar; mkdir -p idea/api; cd idea/api; uv init",
            "$(npx create-next-app idea) mkdir -p idea && cd idea && uv init",
            "npx create-next-app idea; mkdir idea; cd idea; uv init",
            "npx create-next-app idea; mkdir idea && cd idea && uv init",
            "npx create-vite idea && cargo new idea/native",
            "npx create-vite idea; uv init idea",
            "npx create-vite idea && mkdir other && cargo new idea/native",
            "cp -r web idea && pnpm create vite --template vue idea/app",
            "cp -r web idea && npm create vite --template vue idea/app",
            "tar xf idea.tar & uv init idea",
            "(npx create-vite idea) && uv init idea",
            // What only reads, with a redirection or a substitution.
            "echo a > a.log; mkdir idea && cd idea && uv init",
            "echo a > idea/package.json; uv init idea",
            "cat <<E > idea/package.json\n{}\nE\nuv init idea",
            "ls \"$(npx create-vite idea)\"; uv init idea",
            "echo `npx create-vite idea`; uv init idea",
            "cat <(npx create-vite idea); uv init idea",
            "export A=$(npx create-vite idea) && uv init idea",
            "\"$(npx create-vite idea)\" --version; uv init idea",
            "npx create-vite --version idea; uv init idea",
        ];
        let inside = [
            "npx create-next-app . && uv init",
            "npx create-next-app . && mkdir api && cd api && uv init",
            "npx create-next-app .; mkdir -p api; cd api; uv init",
            // Its rival's equivalent would be refused here.
            "npx create-next-app . && npm init -y",
            "> package.json; npm init -y",
        ];
        assert_verdicts(agent, "Projects", &anywhere.map(|line| (line, None)));
        home.folder(IDEA);
        assert_verdicts(agent, "Projects", &anywhere.map(|line| (line, None)));
        assert_verdicts(agent, IDEA, &inside.map(|line| (line, None)));
    });
}

/// A harmless start does not switch the redirect off.
#[test]
fn an_initializer_after_what_only_reads_is_redirected() {
    each(|home, agent| {
        let lines = [
            "ls && uv init idea",
            "uv --version && uv init idea",
            "git --version; uv init idea",
            "set -e; mkdir -p idea; cd idea; uv init",
            "pwd; echo a; printf a; true; which uv; cat a.md; uv init idea",
            "export CI=\"${CI:-1}\" && uv init idea",
            "echo '$(cp a b)' && uv init idea",
            "ls -la 2>/dev/null; which uv 2>&1; mkdir idea && cd idea && uv init",
            "ls & uv init idea",
        ];
        let lines = lines.map(|line| (line, Some(PYTHON)));
        assert_verdicts(agent, "Projects", &lines);
        home.folder(IDEA);
        assert_verdicts(agent, "Projects", &lines);
    });
}

/// Nothing is made or recorded by a refusal, so it is the same each time.
#[test]
fn a_write_of_a_root_manifest_is_refused_in_a_greenfield_directory() {
    each(|home, agent| {
        home.folder(IDEA);
        home.git_repo("Projects/fresh");
        let refused_with = |file: &str, instead: &str, manifest: &str| {
            let expected = format!(
                "babylon hook: Babylon refused this change and nothing was written: run \
                 `~/.local/bin/babylon init {instead}`, not a `{manifest}` written by hand (a new \
                 project directly under the projects root starts with it).\n"
            );
            let out = write(agent, file);
            let said = (out.code, out.stdout.as_str(), out.stderr.as_str());
            assert_eq!(said, (Some(2), "", expected.as_str()), "{file}");
        };
        for _ in 0..2 {
            refused_with(
                "Projects/idea/pyproject.toml",
                "idea --python",
                "pyproject.toml",
            );
        }
        refused_with(
            "Projects/idea/package.json",
            "idea --typescript",
            "package.json",
        );
        refused_with("Projects/fresh/Cargo.toml", "fresh --rust", "Cargo.toml");
        // Before the folder is there, and by another way to it.
        refused_with("Projects/new/Cargo.toml", "new --rust", "Cargo.toml");
        refused_with(
            "Projects/idea/../new/Cargo.toml",
            "new --rust",
            "Cargo.toml",
        );
        refused_with("Projects/My App/Cargo.toml", "<name> --rust", "Cargo.toml");
        assert!(!home.join("Projects/new").exists());
        assert!(!home.join("Projects/idea/pyproject.toml").exists());
    });
}

#[test]
fn any_other_write_passes() {
    each(|home, agent| {
        home.folder(IDEA);
        home.write("Projects/draft/pyproject.toml", "");
        home.folder("Projects/dragunov-archive");
        home.git_repo("Projects/idea/vendor");
        for file in [
            "Projects/idea/README.md",
            "Projects/idea/api/package.json",
            "Projects/idea/vendor/Cargo.toml",
            "Projects/idea/requirements.txt",
            "Projects/package.json",
            "Projects/draft/pyproject.toml",
            "Projects/draft/package.json",
            "Projects/dragunov-archive/Cargo.toml",
            "Elsewhere/scratch/Cargo.toml",
        ] {
            let out = write(agent, file);
            assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{file}");
        }
        home.write("Projects/package.json", "{}");
        silent(&write(agent, "Projects/package.json"));
    });
}

/// A patch that makes a manifest among other files, or moves one there.
#[test]
fn one_manifest_in_a_codex_patch_refuses_all_of_it() {
    let codex = ADAPTERS.iter().find(|one| one.name == "codex");
    on(codex.expect("codex"), |home, _| {
        home.write("Projects/idea/a.toml", "");
        let cwd = home.join(IDEA);
        for body in [
            "*** Add File: a.md\n+x\n*** Add File: Cargo.toml\n+x\n",
            "*** Update File: a.toml\n*** Move to: Cargo.toml\n@@\n-a\n+b\n",
        ] {
            let patch = format!("*** Begin Patch\n{body}*** End Patch");
            let call = json!({"tool_name": "apply_patch", "tool_input": {"command": patch}});
            let out = sent(home, "codex", "PreToolUse", "s", &cwd, call);
            refused(&out, &[RUST, "`Cargo.toml` written by hand"]);
        }
    });
}

/// Claude Code's `Edit` can create a file too.
#[test]
fn a_claude_edit_that_makes_a_manifest_is_refused() {
    on(&ADAPTERS[0], |home: &Home, _: &Session| {
        let cwd = home.folder(IDEA);
        let input = json!({"file_path": "package.json", "old_string": "", "new_string": "{}"});
        let call = json!({"tool_name": "Edit", "tool_input": input});
        let out = sent(home, "claude", "PreToolUse", "s", &cwd, call);
        refused(&out, &[TYPESCRIPT]);
    });
}

/// Without a registry nothing says what is greenfield: such a call is
/// blocked, and the last registry that was good answers instead of a bad one.
/// No path or argument crashes the hook.
#[test]
fn a_broken_registry_and_odd_input_never_let_a_manifest_through_or_crash() {
    each(|home, agent| {
        home.folder(IDEA);
        for file in [
            "Projects/idea\0/Cargo.toml",
            "Projects/idea/Cargo.toml/",
            "",
            "/",
        ] {
            let code = write(agent, file).code;
            assert!(matches!(code, Some(0 | 2)), "{file:?}: {code:?}");
        }
        let many = format!("cargo new {}", "a ".repeat(50_000));
        let words = format!("pnpm create vite --x {}", "a ".repeat(50_000));
        for command in [
            &many,
            &words,
            "uv init ''",
            "uv init \0",
            "cargo new -",
            "uv init --",
        ] {
            let code = run(agent, "a", IDEA, command).code;
            assert!(matches!(code, Some(0 | 2)), "{code:?}");
        }
        home.write("Projects/babylon/config/projects.toml", "not = [toml");
        assert_eq!(write(agent, "Projects/idea/Cargo.toml").code, Some(2));
        assert_eq!(run(agent, "a", IDEA, "cargo init").code, Some(2));
    });
}
