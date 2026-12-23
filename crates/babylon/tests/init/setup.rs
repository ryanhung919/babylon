//! A new project's `just setup`, run in a fresh clone as a contributor would.
//! The installers are stand-ins that write to `~/installers` when they are
//! run: no test reaches a real one.

use std::path::PathBuf;
use std::process::{Command, Output};

use crate::machine::{Machine, download_folders};
use crate::overlays::{said, succeeds};

/// The home of a contributor who cloned the project and has only `just`.
struct Contributor {
    machine: Machine,
    clone: PathBuf,
}

impl Contributor {
    /// `curl` and `brew` stand in for the installers: the script `curl`
    /// prints puts the real `uv` where it is told to, and `brew install
    /// lefthook` puts the real `lefthook` on `PATH`.
    fn new() -> Contributor {
        let machine = Machine::new();
        machine.create_demo();
        let clone = machine.home.join("clone");
        machine.home.git(
            machine.home.path(),
            ["clone", "--quiet", "Projects/demo", "clone"],
        );
        let bin = machine.home.folder("bin");
        std::fs::copy(machine.home.join("tools/just"), bin.join("just")).expect("copy just");
        machine.add_lefthook();
        machine.stand_in(
            "bin/curl",
            "echo \"curl $*\" >> \"$HOME/installers\"\n\
             echo 'mkdir -p \"$UV_INSTALL_DIR\"'\n\
             echo 'ln -s \"$HOME/tools/uv\" \"$UV_INSTALL_DIR/uv\"'",
        );
        machine.stand_in(
            "bin/brew",
            "echo \"brew $* ask=$HOMEBREW_NO_ASK\" >> \"$HOME/installers\"\n\
             cp \"$HOME/tools/lefthook\" \"$HOME/bin/lefthook\"",
        );
        machine.stand_in(
            "bin/sudo",
            "echo \"sudo $*\" >> \"$HOME/installers\"; exit 1",
        );
        machine.home.write("installers", "");
        Contributor { machine, clone }
    }

    fn run(&self, program: &str, args: &[&str], env: &[(&str, &str)]) -> Output {
        let bin = self.machine.home.join("bin");
        Command::new(bin.join(program))
            .args(args)
            .current_dir(&self.clone)
            .env_clear()
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .env("HOME", self.machine.home.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .envs(download_folders())
            .envs(env.iter().copied())
            .output()
            .expect("run it")
    }

    fn setup(&self, env: &[(&str, &str)]) -> Output {
        self.run("just", &["setup"], env)
    }

    /// The installers run so far, one line each.
    fn installers(&self) -> String {
        self.machine.home.read("installers")
    }

    fn has_hooks(&self) -> bool {
        ["pre-commit", "commit-msg"]
            .iter()
            .all(|hook| self.clone.join(".git/hooks").join(hook).is_file())
    }

    fn remove(&self, program: &str) {
        std::fs::remove_file(self.machine.home.join("bin").join(program)).expect("remove it");
    }
}

/// The lines `setup` itself printed.
fn told(out: &Output) -> Vec<String> {
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|line| line.starts_with("setup: "))
        .map(str::to_string)
        .collect()
}

const CURL: &str = "curl -LsSf https://astral.sh/uv/install.sh\n";
const BREW: &str = "brew install lefthook ask=1\n";

#[test]
fn missing_tools_are_named_and_installed_and_nothing_the_second_time() {
    let contributor = Contributor::new();

    let out = contributor.setup(&[]);

    succeeds(&out);
    assert_eq!(
        told(&out),
        [
            "setup: missing: uv lefthook",
            "setup: installing uv from https://astral.sh/uv/install.sh",
            "setup: installing lefthook with Homebrew",
        ]
    );
    assert_eq!(contributor.installers(), format!("{CURL}{BREW}"));
    assert!(contributor.has_hooks());
    // In the same terminal, where `uv` is not on PATH yet.
    succeeds(&contributor.run("just", &["check"], &[]));

    let again = contributor.setup(&[]);

    succeeds(&again);
    assert_eq!(told(&again), Vec::<String>::new());
    assert_eq!(contributor.installers(), format!("{CURL}{BREW}"));
}

#[test]
fn only_the_missing_tool_is_installed() {
    let contributor = Contributor::new();
    let home = &contributor.machine.home;
    home.symlink(&home.join("tools/uv"), "bin/uv");

    let out = contributor.setup(&[]);

    succeeds(&out);
    assert_eq!(
        told(&out),
        [
            "setup: missing: lefthook",
            "setup: installing lefthook with Homebrew",
        ]
    );
    assert_eq!(contributor.installers(), BREW);
}

/// Homebrew's own installer asks for a password, so setup does not run it.
#[test]
fn without_homebrew_or_with_a_failing_one_setup_goes_on_without_lefthook() {
    let contributor = Contributor::new();
    contributor
        .machine
        .stand_in("bin/brew", "echo 'no bottle' >&2; exit 1");
    let how = [
        "setup: lefthook is not installed, so no Git hook checks a commit here.",
        "setup: Install it as https://lefthook.dev/install/ says, then run 'just setup' again.",
    ];

    let failing = contributor.setup(&[]);
    contributor.remove("brew");
    let without = contributor.setup(&[]);

    succeeds(&failing);
    succeeds(&without);
    assert_eq!(told(&failing)[3..], how);
    assert_eq!(told(&without)[1..], how);
    assert!(!contributor.has_hooks());
    assert_eq!(contributor.installers(), CURL);
}

/// `lefthook` does not write to a hooks folder that is not the project's.
#[test]
fn hooks_that_cannot_be_activated_do_not_fail_the_setup() {
    let contributor = Contributor::new();
    let home = &contributor.machine.home;
    home.write(".gitconfig", "[core]\n\thooksPath = ~/hooks\n");

    let out = contributor.setup(&[]);

    succeeds(&out);
    assert!(
        said(&out).contains("setup: the Git hooks are not active"),
        "{}",
        said(&out)
    );
}

#[test]
fn in_ci_no_git_hook_is_activated_and_lefthook_not_installed() {
    let contributor = Contributor::new();

    let out = contributor.setup(&[("CI", "true")]);

    succeeds(&out);
    assert_eq!(told(&out)[0], "setup: missing: uv");
    assert_eq!(contributor.installers(), CURL);
    assert!(!contributor.has_hooks());
    assert!(contributor.clone.join(".venv").is_dir());

    // Not where it is installed either.
    std::fs::copy(
        contributor.machine.home.join("tools/lefthook"),
        contributor.machine.home.join("bin/lefthook"),
    )
    .expect("copy lefthook");
    succeeds(&contributor.setup(&[("CI", "true")]));
    assert!(!contributor.has_hooks());
}

/// The stand-in for `uv` finds the project's Python only once it was asked
/// to install it. An old `uv` does not know a newer Python, so the newest
/// one is what installs it.
#[test]
fn a_missing_python_is_installed_by_the_newest_uv() {
    let contributor = Contributor::new();
    contributor.machine.stand_in(
        "bin/uv",
        "echo \"$*\" >> \"$HOME/uv-log\"\n\
         case \"$*\" in\n\
         'python find') test -e \"$HOME/python\";;\n\
         'tool run uv@latest python install --no-bin') touch \"$HOME/python\";;\n\
         esac",
    );
    let log = || contributor.machine.home.read("uv-log");

    let out = contributor.setup(&[]);

    succeeds(&out);
    assert_eq!(
        log(),
        "python find\ntool run uv@latest python install --no-bin\nsync --locked\n"
    );
    assert!(
        told(&out).contains(&"setup: installing the Python that .python-version names".to_string()),
        "{}",
        said(&out)
    );

    contributor.machine.home.write("uv-log", "");
    succeeds(&contributor.setup(&[]));
    assert_eq!(log(), "python find\nsync --locked\n");
}

#[test]
fn a_failed_installer_fails_the_setup() {
    let contributor = Contributor::new();
    contributor
        .machine
        .stand_in("bin/curl", "echo 'no network' >&2; exit 6");

    let out = contributor.setup(&[]);

    assert!(!out.status.success(), "{}", said(&out));
    assert!(said(&out).contains("no network"), "{}", said(&out));
    // It stops there, and does not go on to what needs `uv`.
    assert_eq!(
        told(&out),
        [
            "setup: missing: uv lefthook",
            "setup: installing uv from https://astral.sh/uv/install.sh",
        ]
    );
    assert!(!contributor.clone.join(".venv").exists());
}
