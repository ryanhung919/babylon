//! What only the Rust profile has: its toolchain, lockfile, recipes and
//! `just setup`. What it shares with Python is tested there.

use crate::machine::Machine;
use crate::overlays::{fails, said, succeeds};
use crate::setup::LOG;
use crate::support::{changes, real_program};

const INIT: [&str; 4] = ["init", "demo", "--rust", "--local"];

/// What `git ls-files` prints for a new project.
pub const FILES: &str = ".cargo/config.toml\n.github/workflows/ci.yml\n.gitignore\n\
    .worktreeinclude\nAGENTS.md\nCLAUDE.md\nCargo.lock\nCargo.toml\nREADME.md\njustfile\n\
    lefthook.yml\nrust-toolchain.toml\nscripts/check-commit-msg.sh\nscripts/setup.sh\n\
    src/main.rs\ntests/main.rs";

/// The Rust that builds Babylon, `1.100.1`: the latest stable release as far
/// as these tests go, since it is installed.
fn installed() -> String {
    // `1.100.1-aarch64-apple-darwin`
    let toolchain = std::env::var("RUSTUP_TOOLCHAIN").expect("a test is run by rustup's cargo");
    toolchain.split('-').next().expect("a version").to_string()
}

impl Machine {
    /// With the real `cargo` and what it runs, which `rustup` picks by the
    /// project's toolchain file, and the real `cargo-nextest`.
    fn with_rust() -> Machine {
        let machine = Machine::new();
        // Each is `rustup` itself, which goes by the name it is run as.
        for name in [
            "cargo",
            "cargo-clippy",
            "cargo-fmt",
            "clippy-driver",
            "rustc",
            "rustfmt",
        ] {
            let link = format!("tools/{name}");
            machine.home.symlink(&real_program("rustup"), &link);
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
/// release is not asked for.
#[test]
fn a_rust_project_is_made_with_the_toolchain_the_owner_recorded() {
    let machine = Machine::with_rust();
    let file = "Projects/my-app_2/rust-toolchain.toml";
    let mine = format!("toolchain.channel = \"{}\"\n", installed());
    machine.home.write(file, &mine);
    machine.stand_in("tools/curl", "exit 9");

    let out = machine.babylon(&["init", "my-app_2", "--rust", "--local"]);

    machine.assert_created(&out, "my-app_2");
    assert_eq!(machine.home.read(file), mine);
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
    for line in [
        "check that `cargo` takes the name `demo`, that of the latest stable Rust, which `rustup` \
         installs where it is missing\n",
        "run `cargo init` in it, for a program on the latest edition of that Rust\n",
        "run `cargo generate-lockfile` in it\n",
    ] {
        assert!(out.stdout.contains(line), "{}", out.stdout);
    }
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

/// The installers and the tools they install are stand-ins.
#[test]
fn a_rust_setup_installs_only_what_is_missing() {
    let machine = Machine::with_rust();
    machine.create("--rust");
    machine.stand_in(
        "made/rustup",
        &format!("{LOG}\n[ \"$1\" != toolchain ] || touch \"$HOME/rust\""),
    );
    // Without clippy until `rustup` has installed the toolchain, and it would
    // install that itself if it were not told not to.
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
         cargo fetch --locked\n"
    );
    let (told, second) = machine.setup_in_ci();
    assert!(!told.contains("setup: "), "{told}");
    assert_eq!(
        second,
        "cargo fmt --version\ncargo clippy --version\ncargo fetch --locked\n"
    );
}
