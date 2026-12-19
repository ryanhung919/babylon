//! `babylon upkeep` and the checks that read its record (ADR 0019).
//!
//! Every test runs upkeep against a stand-in checkout: a scratch git
//! repository whose `justfile` has a `live` recipe that only leaves a mark
//! in the scratch home, and passes, fails or waits as files in that home
//! say. No test starts a real Claude Code session: the Claude Code version
//! comes from a stand-in `~/.local/bin/claude` symlink into a `versions`
//! folder, and `PATH` holds only the real `just` and the system folders.

mod support;

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::Value;
use support::{Home, INSTALL_RECORD, INSTALLATION, Outcome, RELEASE};

const DEADLINE: Duration = Duration::from_secs(60);

/// The upkeep record's path inside the home directory.
const RECORD: &str = ".local/state/babylon/upkeep.toml";

/// Another release and an identity of it, written by hand.
const OTHER_RELEASE: &str = "0.1.1-00000000000000cd";
const OTHER_INSTALLATION: &str = "0.1.1-00000000000000cd.00000000000000b2";

/// The stand-in `live` recipe. It appends the stamp file of the folder it
/// runs in to `~/live-runs`, then fails when `~/live-fails` exists, and
/// waits while `~/live-holds` exists.
const JUSTFILE: &str = "live:\n    cat stamp.txt >> \"$HOME/live-runs\"\n    \
                        test ! -e \"$HOME/live-fails\" || { echo \"case lifecycle: the tool call \
                        did not run\"; exit 1; }\n    \
                        while [ -e \"$HOME/live-holds\" ]; do sleep 0.05; done\n";

/// A scratch home with Babylon installed from the stand-in checkout's
/// first commit, whose stamp reads `installed`, and Claude Code 2.1.353.
struct Machine {
    home: Home,
    checkout: PathBuf,
    /// The commit the installed build was made from.
    installed: String,
}

impl Machine {
    fn new() -> Machine {
        let home = Home::new();
        let checkout = home.git_repo("Projects/babylon");
        home.registry(&checkout, "projects_root = \"~/Projects\"\n");
        home.write("Projects/babylon/justfile", JUSTFILE);
        home.write("Projects/babylon/stamp.txt", "installed\n");
        home.write(
            "Projects/babylon/crates/babylon/src/main.rs",
            "fn main() {}\n",
        );
        home.write("Projects/babylon/README.md", "Babylon\n");
        home.healthy_install(&checkout);
        home.git_repo("Projects/dragunov");
        let tools = home.folder("tools");
        std::os::unix::fs::symlink(real_program("just"), tools.join("just")).expect("link just");
        let machine = Machine {
            installed: String::new(),
            home,
            checkout,
        };
        let installed = machine.commit("the installed build");
        machine.record(INSTALLATION, &installed);
        machine.claude_code("2.1.353");
        Machine {
            installed,
            ..machine
        }
    }

    /// Commits everything in the checkout and returns the commit.
    fn commit(&self, message: &str) -> String {
        self.git(&["add", "--all"]);
        self.git(&[
            "-c",
            "user.name=Babylon Test",
            "-c",
            "user.email=test@example.com",
            "commit",
            "--quiet",
            "--message",
            message,
        ]);
        self.git(&["rev-parse", "HEAD"]).trim().to_string()
    }

    fn git(&self, args: &[&str]) -> String {
        let output = Command::new("git")
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", self.home.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .current_dir(&self.checkout)
            .args(args)
            .output()
            .expect("git runs");
        assert!(output.status.success(), "git {args:?}: {output:?}");
        String::from_utf8(output.stdout).expect("UTF-8")
    }

    /// Writes the install record: the checkout, the identity `id` and the
    /// commit, as `babylon install` would.
    fn record(&self, id: &str, commit: &str) {
        self.home.write(
            INSTALL_RECORD,
            &format!(
                "checkout = \"{}\"\ninstallation_id = \"{id}\"\nversion = \"0.1.0\"\n\
                 commit = \"{commit}\"\n",
                self.checkout.display()
            ),
        );
    }

    /// Points `~/.local/bin/claude` at Claude Code `version`, as Claude
    /// Code's own updater does.
    fn claude_code(&self, version: &str) {
        let target = self
            .home
            .write(&format!(".local/share/claude/versions/{version}"), "");
        let _ = fs::remove_file(self.home.join(".local/bin/claude"));
        self.home.symlink(&target, ".local/bin/claude");
    }

    /// Sets the modification time of the symlink `~/.local/bin/<name>`
    /// itself, as `[[CC]YY]MMDDhhmm`.
    fn changed(&self, name: &str, stamp: &str) {
        let link = self.home.join(&format!(".local/bin/{name}"));
        let status = Command::new("/usr/bin/touch")
            .args(["-h", "-t", stamp])
            .arg(&link)
            .status()
            .expect("touch runs");
        assert!(status.success());
    }

    fn upkeep(&self, args: &[&str]) -> Outcome {
        let mut all = vec!["upkeep"];
        all.extend_from_slice(args);
        self.home
            .babylon(all)
            .env("PATH", self.path())
            .run_within(DEADLINE)
    }

    fn path(&self) -> String {
        format!("{}:/usr/bin:/bin", self.home.join("tools").display())
    }

    /// The stamps the `live` recipe left, one for each run.
    fn runs(&self) -> Vec<String> {
        fs::read_to_string(self.home.join("live-runs"))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    /// The session-start hook's notice in a project, `None` when it is
    /// silent.
    fn notice(&self) -> Option<String> {
        let payload = fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/claude-code/2.1.352/session-start.json"
        ))
        .expect("read fixture")
        .replace(
            "{CWD}",
            self.home.join("Projects/dragunov").to_str().expect("UTF-8"),
        )
        .replace("{HOME}", self.home.path().to_str().expect("UTF-8"));
        let out = self
            .home
            .babylon(["hook"])
            .env("PATH", self.home.join("stubs"))
            .stdin(payload)
            .run_within(DEADLINE);
        assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
        if out.stdout.is_empty() {
            return None;
        }
        let json: Value = serde_json::from_str(&out.stdout).expect("one JSON line");
        Some(
            json["hookSpecificOutput"]["additionalContext"]
                .as_str()
                .expect("additionalContext")
                .to_string(),
        )
    }
}

/// The program `name` as the test's own `PATH` finds it.
fn real_program(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH is set");
    std::env::split_paths(&path)
        .map(|folder| folder.join(name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("{name} is not on the test's PATH"))
}

#[track_caller]
fn assert_succeeds(out: &Outcome, says: &str) {
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    assert_eq!(out.stdout.lines().count(), 1, "one line: {out:?}");
    assert!(out.stdout.contains(says), "{says:?} not in {out:?}");
}

#[test]
fn a_passing_suite_is_recorded_and_not_run_again_for_the_same_pair() {
    let machine = Machine::new();

    let first = machine.upkeep(&[]);

    assert_succeeds(&first, "passed");
    assert_eq!(machine.runs(), ["installed"]);
    let record = machine.home.read(RECORD);
    for line in [
        &format!("release = \"{RELEASE}\""),
        "claude_code = \"2.1.353\"",
        "result = \"passed\"",
    ] {
        assert!(record.contains(line), "{line:?} not in {record}");
    }

    let second = machine.upkeep(&[]);

    assert_succeeds(&second, "already");
    assert_eq!(machine.runs(), ["installed"]);
    assert_eq!(machine.notice(), None);
}

#[test]
fn a_failing_suite_is_recorded_with_a_summary_and_a_log_and_retried_only_with_now() {
    let machine = Machine::new();
    machine.home.write("live-fails", "");

    let first = machine.upkeep(&[]);

    // A failed suite is a recorded result, not an upkeep error.
    assert_succeeds(&first, "failed");
    assert!(
        first
            .stdout
            .contains("case lifecycle: the tool call did not run"),
        "{first:?}"
    );
    assert_eq!(machine.runs(), ["installed"]);
    let record = machine.home.read(RECORD);
    assert!(record.contains("result = \"failed\""), "{record}");
    assert!(
        record.contains("summary = \"case lifecycle: the tool call did not run\""),
        "{record}"
    );
    let log = machine.home.join(".local/state/babylon/upkeep/live.log");
    assert!(
        record.contains(&format!("log = \"{}\"", log.display())),
        "{record}"
    );
    let logged = fs::read_to_string(&log).expect("the log");
    assert!(
        logged.contains("case lifecycle: the tool call did not run"),
        "{logged}"
    );

    let notice = machine.notice().expect("a notice");
    assert!(
        notice.starts_with("Babylon is unhealthy (claude-code-version): "),
        "{notice}"
    );
    assert!(
        notice.contains("case lifecycle: the tool call did not run"),
        "{notice}"
    );

    // Within six hours, no second run.
    let again = machine.upkeep(&[]);
    assert_succeeds(&again, "not run again");
    assert_eq!(machine.runs(), ["installed"]);

    // `--now` runs it, and a pass replaces the failure.
    fs::remove_file(machine.home.join("live-fails")).expect("remove");
    let now = machine.upkeep(&["--now"]);
    assert_succeeds(&now, "passed");
    assert_eq!(machine.runs(), ["installed", "installed"]);
    assert_eq!(machine.notice(), None);
}

#[test]
fn the_suite_runs_in_an_export_of_the_installed_commit() {
    let machine = Machine::new();
    // The checkout moves to another branch with a commit of its own, and
    // holds a change nobody committed.
    machine.git(&["switch", "--quiet", "--create", "elsewhere"]);
    machine
        .home
        .write("Projects/babylon/stamp.txt", "another branch\n");
    machine.commit("another branch");
    machine
        .home
        .write("Projects/babylon/stamp.txt", "uncommitted\n");

    assert_succeeds(&machine.upkeep(&[]), "passed");

    assert_eq!(machine.runs(), ["installed"]);
    assert_eq!(
        machine.home.read("Projects/babylon/stamp.txt"),
        "uncommitted\n"
    );
}

#[test]
fn a_new_claude_code_version_or_a_new_release_makes_the_next_run_start_the_suite() {
    let machine = Machine::new();
    assert_succeeds(&machine.upkeep(&[]), "passed");
    assert_succeeds(&machine.upkeep(&[]), "already");
    assert_eq!(machine.runs().len(), 1);

    machine.claude_code("2.1.354");
    assert_succeeds(&machine.upkeep(&[]), "2.1.354");
    assert_eq!(machine.runs().len(), 2);

    machine.record(OTHER_INSTALLATION, &machine.installed);
    let out = machine.upkeep(&[]);
    assert_succeeds(&out, OTHER_RELEASE);
    assert_eq!(machine.runs().len(), 3);
    assert_succeeds(&machine.upkeep(&[]), "already");
    assert_eq!(machine.runs().len(), 3);
}

#[test]
fn a_second_upkeep_while_one_runs_exits_at_once_without_running_the_suite() {
    let machine = Machine::new();
    machine.home.write("live-holds", "");
    let first = machine.home.babylon(["upkeep"]).env("PATH", machine.path());
    let first = thread::spawn(move || first.run_within(DEADLINE));
    let started = Instant::now();
    while machine.runs().is_empty() {
        assert!(
            started.elapsed() < DEADLINE,
            "the first upkeep never ran the suite"
        );
        thread::sleep(Duration::from_millis(20));
    }

    let second_started = Instant::now();
    let second = machine.upkeep(&[]);

    assert!(second_started.elapsed() < Duration::from_secs(10));
    assert_succeeds(&second, "another upkeep");
    fs::remove_file(machine.home.join("live-holds")).expect("release the first");
    assert_succeeds(&first.join().expect("the first upkeep"), "passed");
    assert_eq!(machine.runs(), ["installed"]);
}

#[test]
fn a_commit_outside_the_build_inputs_leaves_installed_build_passing_and_one_inside_does_not() {
    let machine = Machine::new();
    machine
        .home
        .write("Projects/babylon/README.md", "Babylon, documented\n");
    machine.commit("docs only");
    assert!(
        machine
            .notice()
            .is_some_and(|notice| notice.contains("installed-build"))
    );

    assert_succeeds(&machine.upkeep(&[]), "passed");

    assert_eq!(machine.notice(), None);

    machine.home.write(
        "Projects/babylon/crates/babylon/src/main.rs",
        "fn main() { println!(); }\n",
    );
    let changed = machine.commit("a change to the build");
    assert_succeeds(&machine.upkeep(&[]), "already");

    assert_eq!(
        machine.notice().expect("a notice"),
        format!(
            "Babylon is unhealthy (installed-build): the checkout is at {}, the installed \
             build was made from {}. `~/.local/bin/babylon doctor` says what is wrong and what \
             fixes it.",
            &changed[..7],
            &machine.installed[..7]
        )
    );
}

/// Writes an upkeep record by hand: one result for the pair of the
/// installed release and Claude Code 2.1.353.
fn result(machine: &Machine, fields: &str) {
    machine.home.write(
        RECORD,
        &format!("[suite]\nrelease = \"{RELEASE}\"\nclaude_code = \"2.1.353\"\n{fields}"),
    );
}

#[test]
fn session_start_names_a_failed_pair_and_one_left_unverified_for_an_hour() {
    let machine = Machine::new();
    let log = machine.home.join(".local/state/babylon/upkeep/live.log");

    // A failed pair.
    result(
        &machine,
        &format!(
            "result = \"failed\"\nfinished_at = 1\nsummary = \"case tilde failed\"\n\
             log = \"{}\"\n",
            log.display()
        ),
    );
    assert_eq!(
        machine.notice().expect("a notice"),
        format!(
            "Babylon is unhealthy (claude-code-version): the live suite failed on Claude Code \
             2.1.353 with release {RELEASE}: case tilde failed. `~/.local/bin/babylon doctor` \
             says what is wrong and what fixes it."
        )
    );

    // A passed pair.
    result(&machine, "result = \"passed\"\nfinished_at = 1\n");
    assert_eq!(machine.notice(), None);

    // A pair with no result, Claude Code and Babylon installed just now.
    fs::remove_file(machine.home.join(RECORD)).expect("remove the record");
    assert_eq!(machine.notice(), None);

    // Claude Code changed long ago, Babylon was installed just now: the
    // pair is new, and upkeep has an hour to verify it.
    machine.changed("claude", "202001010000");
    assert_eq!(machine.notice(), None);

    // Both long ago.
    machine.changed("babylon", "202001010000");
    assert_eq!(
        machine.notice().expect("a notice"),
        format!(
            "Babylon is unhealthy (claude-code-version): Babylon has not been verified against \
             Claude Code 2.1.353 with release {RELEASE}. `~/.local/bin/babylon doctor` says what \
             is wrong and what fixes it."
        )
    );
    // The result of another pair is no result for this one.
    machine.home.write(
        RECORD,
        &format!(
            "[suite]\nrelease = \"{RELEASE}\"\nclaude_code = \"2.1.352\"\nresult = \"passed\"\n\
             finished_at = 1\n"
        ),
    );
    assert!(machine.notice().is_some());
}

#[test]
fn session_start_starts_no_claude_when_the_version_cannot_be_read_from_the_symlink() {
    let machine = Machine::new();
    fs::remove_file(machine.home.join(".local/bin/claude")).expect("remove the symlink");
    let marker = machine.home.join("claude-ran");
    machine.home.write(
        "stubs/claude",
        &format!(
            "#!/bin/sh\ntouch '{}'\necho '2.1.353 (Claude Code)'\n",
            marker.display()
        ),
    );
    machine.home.set_mode("stubs/claude", 0o755);

    assert_eq!(machine.notice(), None);
    assert!(!marker.exists());
}

#[test]
fn upkeep_without_an_install_record_or_a_recorded_commit_fails() {
    let machine = Machine::new();
    machine.home.write(
        INSTALL_RECORD,
        &format!(
            "checkout = \"{}\"\ninstallation_id = \"{INSTALLATION}\"\nversion = \"0.1.0\"\n",
            machine.checkout.display()
        ),
    );

    let out = machine.upkeep(&[]);

    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(out.stderr.contains("commit"), "{out:?}");
    assert!(machine.runs().is_empty());

    fs::remove_file(machine.home.join(INSTALL_RECORD)).expect("remove the record");
    let out = machine.upkeep(&[]);
    assert_eq!(out.code, Some(1), "{out:?}");
    assert!(out.stderr.contains("not installed"), "{out:?}");
    assert!(machine.runs().is_empty());
}

#[test]
fn upkeep_takes_only_now_as_an_option() {
    let machine = Machine::new();

    let out = machine.upkeep(&["--later"]);

    assert_eq!(out.code, Some(2), "{out:?}");
    assert!(machine.runs().is_empty());
}
