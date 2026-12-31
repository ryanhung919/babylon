//! What only the Rust profile has: its toolchain, lockfile, recipes and
//! `just setup`. What it shares with Python is tested there.

use std::path::PathBuf;

use crate::machine::Machine;
use crate::machine::{fails, said, succeeds};
use crate::setup::LOG;
use crate::support::{changes, real_program};

const INIT: [&str; 4] = ["init", "demo", "--rust", "--local"];

/// What `git ls-files` prints for a new project.
pub const FILES: &str = ".cargo/config.toml\n.claude/agents/implementer.md\n.claude/agents/reviewer.md\n\
    .claude/agents/scout.md\n.codex/agents/implementer.toml\n\
    .codex/agents/reviewer.toml\n.codex/agents/scout.toml\n.codex/config.toml\n\
    .github/workflows/ci.yml\n.gitignore\n.worktreeinclude\nAGENTS.md\nCLAUDE.md\n\
    Cargo.lock\nCargo.toml\nREADME.md\ndocs/agents/roles.toml\njustfile\nlefthook.yml\n\
    rust-toolchain.toml\nscripts/check-commit-msg.sh\nscripts/setup.sh\n\
    scripts/sync_agents.py\nsrc/main.rs\ntests/main.rs";

/// The Rust that builds Babylon, `1.100.1`: the latest stable release as far
/// as these tests go, since it is installed.
fn installed() -> String {
    // `1.100.1-aarch64-apple-darwin`
    let toolchain = std::env::var("RUSTUP_TOOLCHAIN").expect("a test is run by rustup's cargo");
    toolchain.split('-').next().expect("a version").to_string()
}

/// The folder of that Rust.
fn installed_folder() -> PathBuf {
    let home = std::env::var_os("RUSTUP_HOME").expect("a test is run by rustup's cargo");
    let toolchain = std::env::var_os("RUSTUP_TOOLCHAIN").expect("a test is run by rustup's cargo");
    PathBuf::from(home).join("toolchains").join(toolchain)
}

impl Machine {
    /// With the real `cargo` and what it runs, which `rustup` picks by the
    /// project's toolchain file, and the real `cargo-nextest`.
    pub fn with_rust() -> Machine {
        let machine = Machine::new();
        // Each beside `rustup`, by its own name: they are `rustup` itself,
        // which goes by the name it is run as, or, from Homebrew, a script
        // each.
        let rustup = real_program("rustup");
        for name in [
            "cargo",
            "cargo-clippy",
            "cargo-fmt",
            "clippy-driver",
            "rustc",
            "rustfmt",
        ] {
            let link = format!("tools/{name}");
            machine.home.symlink(&rustup.with_file_name(name), &link);
        }
        let nextest = real_program("cargo-nextest");
        machine.home.symlink(&nextest, "tools/cargo-nextest");
        machine.stand_in_for_rust_downloads("tools");
        machine
    }

    /// Puts in `folder` a `curl` that knows Rust's channel file only, with
    /// the installed Rust as its release, and a `rustup` that installs
    /// nothing and writes what it is asked to `~/log`.
    pub fn stand_in_for_rust_downloads(&self, folder: &str) {
        let channel = format!(
            "manifest-version = \"2\"\n\n\
             [pkg.cargo]\nversion = \"0.9.0 (3acc79c0c 2030-01-01)\"\n\n\
             [pkg.rust]\nversion = \"{} (20ddd0171 2030-01-02)\"\n",
            installed()
        );
        self.home.write("channel.toml", &channel);
        let url = "https://static.rust-lang.org/dist/channel-rust-stable.toml";
        self.stand_in(
            &format!("{folder}/curl"),
            &format!(
                "case \"$*\" in\n*' {url}') cat \"$HOME/channel.toml\";;\n\
                 *) echo \"unexpected: $*\" >&2; exit 9;;\nesac"
            ),
        );
        self.stand_in(&format!("{folder}/rustup"), LOG);
    }
}

#[test]
fn a_rust_project_has_its_toolchain_and_passes_its_own_check() {
    let machine = Machine::with_rust();
    let rust = installed();

    machine.create("--rust");

    assert_eq!(machine.git_says(&["ls-files"]), FILES);
    assert_eq!(
        machine.git_says(&["log", "--format=%s"]),
        "chore: scaffold the project"
    );
    assert_eq!(
        machine.home.read("log"),
        format!(
            "rustup toolchain install {rust} --no-self-update --profile minimal \
             --component clippy --component rustfmt\n"
        )
    );
    let toolchain = machine.home.read("Projects/demo/rust-toolchain.toml");
    let named = format!(
        "[toolchain]\nchannel = \"{rust}\"\ncomponents = [\"clippy\", \"rustfmt\"]\n\
         profile = \"minimal\"\n"
    );
    assert!(toolchain.ends_with(&named), "{toolchain}");
    let manifest = machine.home.read("Projects/demo/Cargo.toml");
    for line in ["name = \"demo\"\n", "edition = \"2024\"\n"] {
        assert!(manifest.contains(line), "{manifest}");
    }
    for file in FILES.lines() {
        let text = machine.home.read(&format!("Projects/demo/{file}"));
        assert!(!text.to_lowercase().contains("babylon"), "{file}");
        assert!(!text.contains("PROJECT_"), "{file}");
    }

    let check = machine.just(&["check"]);
    succeeds(&check);
    assert!(said(&check).contains("1 passed"), "{}", said(&check));
    // The release profile, as cargo hands it to the compiler.
    let build = machine.in_demo("cargo", &["build", "--release", "--locked", "--verbose"]);
    succeeds(&build);
    for flag in [
        "-C lto",
        "-C codegen-units=1",
        "-C panic=abort",
        "-C strip=symbols",
    ] {
        assert!(said(&build).contains(flag), "{flag}: {}", said(&build));
    }
    for recipe in ["fmt", "build", "dev"] {
        let out = machine.just(&[recipe]);
        succeeds(&out);
        assert!(recipe != "dev" || said(&out).contains("Hello, world!"));
    }
    let built = machine.in_demo("target/release/demo", &[]);
    assert_eq!(said(&built), "Hello, world!\n");
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");

    let before = machine.files();
    let again = machine.babylon(&INIT);
    let nothing = format!("nothing to do: demo\t{}\n", machine.demo());
    assert_eq!((again.code, again.stdout), (Some(0), nothing));
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
}

#[test]
fn a_rust_check_finds_each_kind_of_problem_and_changes_no_file() {
    let machine = Machine::with_rust();
    machine.create("--rust");
    let code = machine.home.read("Projects/demo/src/main.rs");
    let manifest = machine.home.read("Projects/demo/Cargo.toml");
    let lockfile = machine.home.read("Projects/demo/Cargo.lock");
    for (file, good, bad, why) in [
        ("src/main.rs", &code, code.replace("    ", "  "), "Diff in"),
        // clippy itself only warns of it.
        (
            "src/main.rs",
            &code,
            code.replace(";\n}", ";\n    return;\n}"),
            "unneeded `return` statement",
        ),
        (
            "src/main.rs",
            &code,
            code.replace("world", "nobody"),
            "1 failed",
        ),
        // The lockfile has the version before.
        (
            "Cargo.toml",
            &manifest,
            manifest.replace("0.1.0", "0.2.0"),
            "--locked",
        ),
    ] {
        let path = format!("Projects/demo/{file}");
        assert_ne!(good, &bad);
        machine.home.write(&path, &bad);
        fails(&machine.just(&["check"]), why);
        assert_eq!(machine.home.read(&path), bad);
        if file == "Cargo.toml" {
            for recipe in ["lint", "test", "build"] {
                fails(&machine.just(&[recipe]), why);
            }
        }
        assert_eq!(machine.home.read("Projects/demo/Cargo.lock"), lockfile);
        machine.home.write(&path, good);
    }
}

#[test]
fn a_rust_commit_checks_the_format_of_the_staged_files_and_the_lint() {
    let machine = Machine::with_rust();
    machine.add_lefthook();
    machine.create("--rust");
    // The lockfile is behind the manifest, which the lint finds whenever it
    // runs: it runs for a commit of any one file of Cargo's.
    let manifest = machine.home.read("Projects/demo/Cargo.toml");
    let newer = manifest.replace("0.1.0", "0.2.0");
    assert_ne!(manifest, newer);
    machine.home.write("Projects/demo/Cargo.toml", &newer);
    for file in ["part/Cargo.toml", "Cargo.lock", "rust-toolchain.toml"] {
        let path = format!("Projects/demo/{file}");
        let text = match machine.home.join(&path).exists() {
            true => machine.home.read(&path),
            false => String::new(),
        };
        machine.home.write(&path, &format!("{text}# a comment\n"));
    }
    for file in [
        "Cargo.toml",
        "part/Cargo.toml",
        "Cargo.lock",
        "rust-toolchain.toml",
    ] {
        succeeds(&machine.in_demo("git", &["add", file]));
        fails(&machine.commit("build: change Cargo's files"), "--locked");
        succeeds(&machine.in_demo("git", &["restore", "--staged", "."]));
    }
    succeeds(&machine.in_demo("git", &["restore", "--staged", "--worktree", "."]));
    // Not staged, and no part of the program.
    machine
        .home
        .write("Projects/demo/src/other.rs", "fn  x(){}\n");
    for (text, problem) in [
        // rustfmt's own default is an edition that has no `async`.
        (
            "fn main() {\n    drop(async move {});\n    println!(\"Hello, world!\");\n}\n",
            None,
        ),
        ("fn  main() {}\n", Some("Diff in")),
        (
            "fn main() {\n    let x = 1;\n}\n",
            Some("unused variable: `x`"),
        ),
    ] {
        machine.home.write("Projects/demo/src/main.rs", text);
        succeeds(&machine.in_demo("git", &["add", "src/main.rs"]));
        let out = machine.commit("feat: greet");
        match problem {
            None => succeeds(&out),
            Some(why) => fails(&out, why),
        }
    }
}

/// The owner's toolchain file was there before the project, so the latest
/// release is not asked for. It names a channel, not a version. That
/// channel is the installed Rust under another name, in a `rustup` home of
/// the test's own.
#[test]
fn a_rust_project_is_made_with_the_toolchain_the_owner_recorded() {
    let machine = Machine::with_rust();
    let file = "Projects/my-app_2/rust-toolchain.toml";
    let mine = "toolchain.channel = \"nightly\"\n";
    machine.home.write(file, mine);
    machine.stand_in("tools/curl", "exit 9");
    let toolchain = installed_folder();
    let name = toolchain.file_name().expect("a name").to_string_lossy();
    let nightly = name.replace(&installed(), "nightly");
    machine
        .home
        .symlink(&toolchain, &format!("rustup/toolchains/{nightly}"));

    let out = machine
        .prepared(&machine.path(), &["init", "my-app_2", "--rust", "--local"])
        .env("RUSTUP_HOME", machine.home.join("rustup"))
        .run();

    machine.assert_created(&out, "my-app_2");
    assert_eq!(machine.home.read(file), mine);
    assert_eq!(
        machine.home.read("log"),
        "rustup toolchain install nightly --no-self-update --profile minimal \
         --component clippy --component rustfmt\n"
    );
}

#[test]
fn a_rust_run_that_cannot_work_stops_before_anything_is_created() {
    let machine = Machine::with_rust();
    let before = machine.files();
    for (name, reason) in [
        ("match", "it is a Rust keyword"),
        ("test", "it conflicts with Rust's built-in test library"),
        ("build", "it conflicts with cargo's build directory names"),
    ] {
        let out = machine.babylon(&["init", name, "--rust", "--local"]);
        std::fs::remove_file(machine.home.join("log")).expect("remove the log");
        machine.assert_refused(
            &before,
            &out,
            &format!("babylon: `{name}` cannot be a project's name: {reason}\n"),
        );
    }

    let out = machine.babylon(&[&INIT[..], &["--dry-run"]].concat());
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    assert_eq!(
        out.stdout,
        format!(
            "check that `cargo` takes the name `demo`, that of the latest stable Rust, which \
             `rustup` installs where it is missing\n\
             create the folder {}\n\
             create a Git repository in it, on main, with push.autoSetupRemote set\n\
             mark the project as unfinished, in its .git folder\n\
             run `cargo init` in it, for a program on the latest edition of that Rust\n\
             add the files it lacks of .worktreeinclude, .github/workflows/ci.yml, \
             scripts/check-commit-msg.sh, README.md, AGENTS.md, CLAUDE.md, justfile, \
             scripts/setup.sh, lefthook.yml, \
             scripts/sync_agents.py, docs/agents/roles.toml, \
             .claude/agents/implementer.md, .claude/agents/reviewer.md, \
             .claude/agents/scout.md, .codex/config.toml, .codex/agents/implementer.toml, \
             .codex/agents/reviewer.toml, .codex/agents/scout.toml, \
             rust-toolchain.toml, .cargo/config.toml, \
             tests/main.rs, and the lines .gitignore lacks\n\
             stage Cargo.lock for the first commit, also where this machine ignores it\n\
             run `cargo generate-lockfile` in it\n\
             run `just setup` in it, for the tools it lacks, its dependencies and the Git \
             hooks\n\
             run `just check` in it\n\
             commit everything in it as `chore: scaffold the project`\n\
             remove that mark\n",
            machine.demo()
        )
    );
    assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());

    machine.stand_in("tools/curl", "echo 'no network' >&2; exit 6");
    let before = machine.files();
    let out = machine.babylon(&INIT);
    machine.assert_refused(
        &before,
        &out,
        "babylon: init stopped at the step `toolchain`: `curl --proto =https --tlsv1.2 -sSfL \
         https://static.rust-lang.org/dist/channel-rust-stable.toml` failed (exit status: 6)\n\
         no network\n\
         Once that is fixed, run the same command again: it resumes at this step.\n",
    );
}

/// Whatever else `cargo` fails with says nothing about the name.
#[test]
fn a_rust_run_stops_before_anything_is_created_where_cargo_cannot_check_the_name() {
    let machine = Machine::with_rust();
    let stops_with = |said: &str| {
        let out = machine.babylon(&INIT);
        assert_eq!((out.code, out.stdout.as_str()), (Some(1), ""), "{out:?}");
        let step = "babylon: init stopped at the step `toolchain`: ";
        assert!(out.stderr.starts_with(step), "{out:?}");
        assert!(out.stderr.contains(said), "{out:?}");
        assert!(!machine.home.join("Projects/demo").exists());
    };

    machine
        .home
        .write("Projects/.cargo/config.toml", "not TOML\n");
    stops_with("could not parse TOML configuration");
    // The owner's settings lead through a file, which is how the folder that
    // `cargo` is asked to create fails too.
    machine.home.write(
        "Projects/.cargo/config.toml",
        "include = [\"config.toml/x.toml\"]\n",
    );
    stops_with("(os error 20)");
    std::fs::remove_dir_all(machine.home.join("Projects/.cargo")).expect("remove the settings");

    // Each time the link goes first: a stand-in written through it would
    // replace the machine's own `rustup`.
    let remove_cargo =
        || std::fs::remove_file(machine.home.join("tools/cargo")).expect("remove `cargo`");
    remove_cargo();
    let unknown = "unexpected argument '/dev/null/x' found";
    machine.stand_in("tools/cargo", &format!("echo \"{unknown}\" >&2; exit 1"));
    stops_with(unknown);

    // A `cargo` that is not `rustup`'s knows no `+1.100.1`.
    remove_cargo();
    let cargo = installed_folder().join("bin/cargo");
    machine.home.symlink(&cargo, "tools/cargo");
    stops_with(&format!("no such command: `+{}`", installed()));
}

#[test]
fn a_toolchain_file_that_names_no_rust_is_refused_with_the_reason_and_kept() {
    let machine = Machine::with_rust();
    let file = "Projects/demo/rust-toolchain.toml";
    let path = machine.home.join(file).display().to_string();
    let no_channel = format!("{path} names no Rust: it has no `channel` under `[toolchain]`\n");
    let unreadable = format!("cannot read {path}: TOML parse error at line 1, column ");
    for (text, problem) in [
        ("", &no_channel),
        ("[toolchain]\ncomponents = [\"clippy\"]\n", &no_channel),
        ("[toolchain]\nchannel = 1\n", &no_channel),
        ("toolchain = \"stable\"\n", &no_channel),
        ("[toolchain\nchannel = \"stable\"\n", &unreadable),
    ] {
        machine.home.write(file, text);
        let before = machine.files();
        let out = machine.babylon(&INIT);
        let stopped = format!("babylon: init stopped at the step `toolchain`: {problem}");
        assert!(out.stderr.starts_with(&stopped), "{text:?}: {out:?}");
        machine.assert_refused(&before, &out, &out.stderr);
    }
    // No text at all.
    std::fs::write(machine.home.join(file), [0xff]).expect("write it");
    let out = machine.babylon(&INIT);
    let not_text = format!("cannot read {path}: invalid utf-8");
    assert!(out.stderr.contains(&not_text), "{out:?}");
}

/// The installers and the tools they install are stand-ins.
#[test]
fn a_rust_setup_installs_only_what_is_missing() {
    let machine = Machine::with_rust();
    machine.create("--rust");
    machine.stand_in(
        "made/rustup",
        &format!("{LOG}\n[ \"$1\" != component ] || touch \"$HOME/rust\""),
    );
    // Without clippy until `rustup` has added it, which the toolchain alone does
    // not where its file names no components. It would install that itself if it
    // were not told not to.
    machine.stand_in(
        "made/cargo",
        &format!(
            "{LOG}\n[ \"$*\" != 'clippy --version' ] || test -e \"$HOME/rust\" ||\n\
             [ \"$RUSTUP_AUTO_INSTALL\" != 0 ]"
        ),
    );
    machine.stand_in("made/cargo-nextest", LOG);
    // What it prints is run by `sh`.
    machine.stand_in(
        "bin/curl",
        &format!(
            "{LOG}\necho 'mkdir -p \"$HOME/.cargo/bin\"; cd \"$HOME/made\"'\n\
             case \"$*\" in\n\
             *rustup*) echo 'echo \"sh $*\" >> \"$HOME/log\"; cp rustup cargo \"$HOME/.cargo/bin\"';;\n\
             *) echo 'cp cargo-nextest \"$HOME/.cargo/bin\"';;\n\
             esac"
        ),
    );
    machine.stand_in("bin/sudo", LOG);

    let (told, first) = machine.setup_in_ci();
    assert!(
        told.contains("setup: missing: rustup cargo-nextest\n"),
        "{told}"
    );
    assert_eq!(
        first,
        "curl --proto =https --tlsv1.2 -sSf https://sh.rustup.rs\n\
         sh -y --profile minimal --default-toolchain none\n\
         curl -LsSf https://get.nexte.st/install.sh\n\
         cargo fmt --version\ncargo clippy --version\n\
         rustup toolchain install --no-self-update\n\
         rustup component add clippy rustfmt\n\
         cargo fetch --locked\n"
    );
    let (told, second) = machine.setup_in_ci();
    assert!(!told.contains("setup: "), "{told}");
    assert_eq!(
        second,
        "cargo fmt --version\ncargo clippy --version\ncargo fetch --locked\n"
    );
}
