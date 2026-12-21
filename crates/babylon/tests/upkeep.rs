//! `babylon upkeep` and the checks that read its record (ADR 0019).
//!
//! Every test runs upkeep against a stand-in checkout: a scratch git
//! repository whose `justfile` has a `live` recipe that only leaves marks
//! in the scratch home, and waits while a file in that home says to. A
//! failing suite, run and recorded, is tested inside the crate
//! (`crates/babylon/src/upkeep/tests.rs`), where the minute between its
//! two runs can be shortened. Like the real recipe it
//! needs a `.git` (it asks git for the commit it runs on) and the `PATH`
//! and Claude Code version upkeep gives it. No
//! test starts a real Claude Code session: `~/.local/bin/claude` is a
//! symlink into a `versions` folder, as Claude Code's installer makes it,
//! to a script that only prints its version. Upkeep starts with only the
//! system folders on `PATH`, as a launchd job does, and finds `just` in
//! `~/.local/bin`.

mod support;

use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::Value;
use support::{Home, INSTALL_RECORD, INSTALLATION, Outcome, RELEASE};

const DEADLINE: Duration = Duration::from_secs(60);

/// The upkeep record's path inside the home directory.
const RECORD: &str = ".local/state/babylon/upkeep.toml";

/// Another release and an identity of it, written by hand.
const OTHER_RELEASE: &str = "0.1.1-00000000000000cd";
const OTHER_INSTALLATION: &str = "0.1.1-00000000000000cd.00000000000000b2";

/// The `PATH` a launchd job starts with.
const SYSTEM_PATH: &str = "/usr/bin:/bin:/usr/sbin:/sbin";

/// The stand-in `live` recipe. It appends the provider it was given to
/// `~/live-provider`, the stamp file of the folder it runs in to
/// `~/live-runs` and the commit git sees there to `~/live-commits`, writes
/// down the `PATH`, the provider's version variable
/// (`BABYLON_LIVE_CODEX_VERSION`) and what the provider's program says
/// its version is, then waits while `~/live-holds` exists. Where
/// `~/live-unreachable-<provider>` exists, it ends as `cargo nextest` does
/// when the one case it ran got no answer, with the reason the file
/// holds; otherwise it passes, ending as `cargo nextest` does when its one
/// case passed.
const JUSTFILE: &str = "live provider=\"\":\n    printf '%s\\n' '{{ provider }}' >> \"$HOME/live-provider\"\n    \
                        cat stamp.txt >> \"$HOME/live-runs\"\n    \
                        git rev-parse HEAD >> \"$HOME/live-commits\"\n    \
                        printf '%s\\n' \"$PATH\" > \"$HOME/live-path\"\n    \
                        v=BABYLON_LIVE_$(echo '{{ provider }}' | tr a-z A-Z)_VERSION; \
                        eval \"printf '%s\\n' \\\"\\${$v:-unset}\\\"\" > \"$HOME/live-version-{{ provider }}\"\n    \
                        {{ provider }} --version > \"$HOME/live-{{ provider }}\"\n    \
                        while [ -e \"$HOME/live-holds\" ]; do sleep 0.05; done\n    \
                        if [ -e \"$HOME/live-unreachable-{{ provider }}\" ]; then \
                        echo \"UNREACHABLE lifecycle: $(cat \"$HOME/live-unreachable-{{ provider }}\")\"; \
                        echo 'Summary [   1.0s] 1 test run: 0 passed, 1 failed, 0 skipped'; exit 1; fi\n    \
                        echo 'Summary [   1.0s] 1 test run: 1 passed, 0 skipped'\n";

/// When every commit of the stand-in checkout was made, long before any
/// test runs: an export that kept commit times would show it.
const COMMITTED_AT: &str = "2020-01-01T00:00:00Z";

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
        home.symlink(&real_program("just"), ".local/bin/just");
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
            .env("GIT_AUTHOR_DATE", COMMITTED_AT)
            .env("GIT_COMMITTER_DATE", COMMITTED_AT)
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
    /// Code's own updater does. The version is a script that prints it.
    fn claude_code(&self, version: &str) {
        let relative = format!(".local/share/claude/versions/{version}");
        let target = self.home.write(
            &relative,
            &format!("#!/bin/sh\necho '{version} (Claude Code)'\n"),
        );
        self.home.set_mode(&relative, 0o755);
        let _ = fs::remove_file(self.home.join(".local/bin/claude"));
        self.home.symlink(&target, ".local/bin/claude");
    }

    /// Installs Codex `version` as its standalone installer does: a release
    /// folder whose `codex-package.json` names it, `current` pointing at
    /// it, and `~/.local/bin/codex` leading through `current` to
    /// [`codex_stand_in`].
    fn codex(&self, version: &str) {
        let standalone = ".codex/packages/standalone";
        let release = format!("{standalone}/releases/{version}-aarch64-apple-darwin");
        self.home.write(
            &format!("{release}/codex-package.json"),
            &format!(
                "{{\n  \"layoutVersion\": 1,\n  \"version\": \"{version}\",\n  \
                 \"target\": \"aarch64-apple-darwin\",\n  \"entrypoint\": \"bin/codex\"\n}}\n"
            ),
        );
        self.home
            .write(&format!("{release}/bin/codex"), &codex_stand_in(version));
        self.home.set_mode(&format!("{release}/bin/codex"), 0o755);
        let current = self.home.join(&format!("{standalone}/current"));
        let _ = fs::remove_file(&current);
        self.home
            .symlink(&self.home.join(&release), &format!("{standalone}/current"));
        let _ = fs::remove_file(self.home.join(".local/bin/codex"));
        self.home
            .symlink(&current.join("bin/codex"), ".local/bin/codex");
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

    /// Runs upkeep with only the system folders on `PATH`.
    fn upkeep(&self, args: &[&str]) -> Outcome {
        self.upkeep_with_path(SYSTEM_PATH, args)
    }

    fn upkeep_with_path(&self, path: &str, args: &[&str]) -> Outcome {
        let mut all = vec!["upkeep"];
        all.extend_from_slice(args);
        self.home
            .babylon(all)
            .env("PATH", path)
            .run_within(DEADLINE)
    }

    /// The stamps the `live` recipe left, one for each run.
    fn runs(&self) -> Vec<String> {
        self.lines("live-runs")
    }

    /// The lines of a file the `live` recipe wrote, none when it did not.
    fn lines(&self, name: &str) -> Vec<String> {
        fs::read_to_string(self.home.join(name))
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
            .babylon(["hook", "claude"])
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

/// A stand-in `codex` that prints `version`. Started as an app server, it
/// answers `initialize`, reads `initialized` and `hooks/list`, and prints
/// `~/codex-answer`, the folder beside the `CODEX_HOME` it was given; with
/// no such file it ends before it answers.
fn codex_stand_in(version: &str) -> String {
    format!(
        "#!/bin/sh\n\
         if [ \"$1\" = app-server ]; then\n\
         answer=\"$CODEX_HOME/../codex-answer\"\n\
         [ -e \"$answer\" ] || exit 1\n\
         IFS= read -r line\n\
         printf '%s\\n' '{{\"id\":1,\"result\":{{\"userAgent\":\"stand-in\"}}}}'\n\
         IFS= read -r line; IFS= read -r line\n\
         cat \"$answer\"; exit 0\n\
         fi\n\
         echo 'codex-cli {version}'\n"
    )
}

/// What Codex answers `hooks/list` with when it lists Babylon's two
/// managed hook entries in `hooks`, the first one with `pre_tool_use` as
/// its trust, the second trusted. In the shape Codex 0.179.0 answers.
fn hooks_answer(hooks: &std::path::Path, pre_tool_use: &str) -> String {
    let entry = |event: &str, trust: &str| {
        serde_json::json!({
            "eventName": event,
            "handlerType": "command",
            "command": "~/.local/bin/babylon hook codex",
            "sourcePath": hooks,
            "enabled": true,
            "trustStatus": trust
        })
    };
    let answer = serde_json::json!({
        "id": 2,
        "result": {"data": [{"cwd": "/somewhere", "hooks": [
            entry("preToolUse", pre_tool_use),
            entry("sessionStart", "trusted")
        ], "warnings": [], "errors": []}]}
    });
    format!("{answer}\n")
}

/// When `path` was last modified, in nanoseconds since 1970.
fn modified_nanos(path: &std::path::Path) -> u128 {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .expect("read the modification time")
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_nanos()
}

/// The program `name` as the test's own `PATH` finds it.
fn real_program(name: &str) -> PathBuf {
    let path = std::env::var_os("PATH").expect("PATH is set");
    std::env::split_paths(&path)
        .map(|folder| folder.join(name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_else(|| panic!("{name} is not on the test's PATH"))
}

fn seconds_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
}

/// When `path` was last modified, in whole seconds since 1970.
fn modified(path: &std::path::Path) -> u64 {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .expect("read the modification time")
        .duration_since(UNIX_EPOCH)
        .expect("after 1970")
        .as_secs()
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
    assert_eq!(machine.lines("live-commits"), [machine.installed.as_str()]);
    let record = machine.home.read(RECORD);
    for line in [
        &format!("release = \"{RELEASE}\""),
        "[suites.\"claude\"]",
        "version = \"2.1.353\"",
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
fn each_installed_provider_s_pair_is_run_on_its_own_version_and_recorded_by_itself() {
    let machine = Machine::new();
    machine.codex("0.179.0");

    let first = machine.upkeep(&[]);

    assert_succeeds(
        &first,
        &format!(
            "the live suite passed on Claude Code 2.1.353 with release {RELEASE}; then the live \
             suite passed on Codex 0.179.0 with release {RELEASE}"
        ),
    );
    assert_eq!(machine.lines("live-provider"), ["claude", "codex"]);
    assert_eq!(machine.lines("live-version-claude"), ["2.1.353"]);
    assert_eq!(machine.lines("live-version-codex"), ["0.179.0"]);
    assert_eq!(machine.lines("live-codex"), ["codex-cli 0.179.0"]);
    // One export of the installed commit serves both.
    assert_eq!(machine.lines("live-commits").len(), 2);
    let record = machine.home.read(RECORD);
    for table in [
        "[suites.\"claude\"]\nrelease = \"0.1.0-00000000000000ab\"\nversion = \"2.1.353\"\nresult = \"passed\"\n",
        "[suites.\"codex\"]\nrelease = \"0.1.0-00000000000000ab\"\nversion = \"0.179.0\"\nresult = \"passed\"\n",
    ] {
        assert!(record.contains(table), "{table:?} not in {record}");
    }

    let second = machine.upkeep(&[]);

    assert_succeeds(
        &second,
        &format!(
            "Claude Code 2.1.353 with release {RELEASE} already passed the live suite; nothing \
             run; then Codex 0.179.0 with release {RELEASE} already passed the live suite; \
             nothing run"
        ),
    );
    assert_eq!(machine.runs().len(), 2);

    // A Codex update runs Codex's cases alone.
    machine.codex("0.180.0");
    assert_succeeds(&machine.upkeep(&[]), "passed on Codex 0.180.0");
    assert_eq!(machine.lines("live-provider"), ["claude", "codex", "codex"]);
}

#[test]
fn codex_getting_no_answer_leaves_claude_code_s_pass_untouched_and_neither_is_run_again() {
    let machine = Machine::new();
    machine.codex("0.179.0");
    machine
        .home
        .write("live-unreachable-codex", "Codex is at a usage limit");
    let log = machine
        .home
        .join(".local/state/babylon/upkeep/live-codex.log");

    let first = machine.upkeep(&[]);

    assert_succeeds(
        &first,
        &format!(
            "the live suite passed on Claude Code 2.1.353 with release {RELEASE}; then the live \
             suite could not run on Codex 0.179.0 with release {RELEASE}: Codex is at a usage \
             limit; upkeep tries again by itself; log in {}",
            log.display()
        ),
    );
    // No second attempt: a minute's wait lifts no usage limit.
    assert_eq!(machine.lines("live-provider"), ["claude", "codex"]);
    let record = machine.home.read(RECORD);
    for line in [
        "[suites.\"claude\"]\nrelease = \"0.1.0-00000000000000ab\"\nversion = \"2.1.353\"\nresult = \"passed\"\n",
        "version = \"0.179.0\"\nresult = \"unreachable\"\n",
        "summary = \"Codex is at a usage limit\"\n",
    ] {
        assert!(record.contains(line), "{line:?} not in {record}");
    }

    // The limit lifts. Within the hour neither runs: Claude Code's pass is
    // kept, and Codex waits.
    fs::remove_file(machine.home.join("live-unreachable-codex")).expect("lift the limit");
    let second = machine.upkeep(&[]);
    assert_succeeds(
        &second,
        &format!(
            "Claude Code 2.1.353 with release {RELEASE} already passed the live suite; nothing \
             run; then the live suite could not reach OpenAI on Codex 0.179.0 with release \
             {RELEASE} less than an hour ago"
        ),
    );
    assert_eq!(machine.runs().len(), 2);

    // `--now` runs Codex's cases, and only those.
    assert_succeeds(&machine.upkeep(&["--now"]), "passed on Codex 0.179.0");
    assert_eq!(machine.lines("live-provider"), ["claude", "codex", "codex"]);
}

#[test]
fn upkeep_asks_codex_whether_it_runs_babylon_s_hook_entries_and_records_the_answer() {
    let machine = Machine::new();
    machine.codex("0.179.0");
    let hooks = machine.home.write(".codex/hooks.json", "{}\n");
    let config = machine.home.write(".codex/config.toml", "\n");
    machine
        .home
        .write("codex-answer", &hooks_answer(&hooks, "modified"));
    let problem = format!(
        "Codex reports the managed hook entry for `PreToolUse` in {} as `modified`, not \
         `trusted`, and skips it",
        hooks.display()
    );

    let first = machine.upkeep(&[]);

    assert_succeeds(
        &first,
        &format!(
            "upkeep: Codex does not run every managed hook entry of Babylon's: {problem}; then \
             the live suite passed on Claude Code 2.1.353"
        ),
    );
    let record = machine.home.read(RECORD);
    for part in [
        "\n[hooks.\"codex\"]\nasked_at = ".to_string(),
        "\nanswer = \"not trusted\"\n".to_string(),
        format!(
            "\n[[hooks.\"codex\".files]]\npath = \"{}\"\nmodified = {}\n",
            hooks.display(),
            modified_nanos(&hooks)
        ),
        format!(
            "\n[[hooks.\"codex\".files]]\npath = \"{}\"\nmodified = {}\n",
            config.display(),
            modified_nanos(&config)
        ),
        format!(
            "\n[[hooks.\"codex\".problems]]\nproblem = \"{problem}\"\nfix = \"only the owner can \
             act: start Codex and choose \\\"Trust all and continue\\\"\"\n"
        ),
        "[suites.\"codex\"]\nrelease = \"0.1.0-00000000000000ab\"\nversion = \"0.179.0\"\nresult = \"passed\"\n"
            .to_string(),
    ] {
        assert!(record.contains(&part), "{part:?} not in {record}");
    }
    // Claude Code runs every entry in its settings: nothing to ask.
    assert!(!record.contains("[hooks.\"claude\"]"), "{record}");

    // The owner approved it: the next upkeep asks again, though no suite
    // runs.
    machine
        .home
        .write("codex-answer", &hooks_answer(&hooks, "trusted"));
    let second = machine.upkeep(&[]);
    assert_succeeds(
        &second,
        "upkeep: Codex runs Babylon's managed hook entries; then Claude Code 2.1.353",
    );
    let record = machine.home.read(RECORD);
    assert!(
        record.contains("\nanswer = \"trusted\"\n") && !record.contains("problems"),
        "{record}"
    );
}

#[test]
fn a_codex_that_cannot_be_asked_is_recorded_as_not_answered_and_the_suites_still_run() {
    let machine = Machine::new();
    machine.codex("0.179.0");
    let codex = machine.home.join(".local/bin/codex");

    let out = machine.upkeep(&[]);

    let why = format!(
        "`{} app-server` stopped before it answered `initialize`",
        codex.display()
    );
    assert_succeeds(
        &out,
        &format!(
            "upkeep: Codex could not be asked whether it runs Babylon's managed hook entries: \
             {why}; then the live suite passed on Claude Code 2.1.353 with release {RELEASE}; \
             then the live suite passed on Codex 0.179.0"
        ),
    );
    let record = machine.home.read(RECORD);
    for part in [
        format!("\nanswer = \"not answered\"\nreason = \"{why}\"\n"),
        format!(
            "\n[[hooks.\"codex\".files]]\npath = \"{}\"\n\n",
            machine.home.join(".codex/hooks.json").display()
        ),
        "version = \"0.179.0\"\nresult = \"passed\"\n".to_string(),
    ] {
        assert!(record.contains(&part), "{part:?} not in {record}");
    }
}

#[test]
fn a_provider_installed_after_the_record_was_written_is_run_alone() {
    let machine = Machine::new();
    assert_succeeds(&machine.upkeep(&[]), "passed on Claude Code 2.1.353");
    assert_eq!(machine.lines("live-provider"), ["claude"]);

    machine.codex("0.179.0");
    let out = machine.upkeep(&[]);

    assert_succeeds(
        &out,
        &format!(
            "Claude Code 2.1.353 with release {RELEASE} already passed the live suite; nothing \
             run; then the live suite passed on Codex 0.179.0 with release {RELEASE}"
        ),
    );
    assert_eq!(machine.lines("live-provider"), ["claude", "codex"]);
}

#[test]
fn a_provider_whose_program_is_missing_is_named_and_the_others_still_run() {
    let machine = Machine::new();
    machine.codex("0.179.0");
    // The installer's `current` still names a version, but no `codex` is
    // on any `PATH` upkeep looks in.
    fs::remove_file(machine.home.join(".local/bin/codex")).expect("remove the launcher");

    let out = machine.upkeep(&[]);

    assert_succeeds(
        &out,
        &format!(
            "the live suite passed on Claude Code 2.1.353 with release {RELEASE}; then Codex \
             (`codex`) was not found in "
        ),
    );
    assert!(
        out.stdout.contains(", so its live suite was not run"),
        "{out:?}"
    );
    assert_eq!(machine.lines("live-provider"), ["claude"]);
    let record = machine.home.read(RECORD);
    assert!(
        !record.contains("[suites.\"codex\"]")
            && record.contains("answer = \"not answered\"\nreason = \"`codex` was not found\"\n"),
        "{record}"
    );

    // With no `current` either, its version cannot be told.
    fs::remove_file(machine.home.join(".codex/packages/standalone/current"))
        .expect("remove current");
    let out = machine.upkeep(&[]);
    assert_succeeds(
        &out,
        "then Codex (`codex`) was not found, so its version cannot be told and its live suite \
         was not run",
    );
}

#[test]
fn a_record_from_before_results_per_provider_is_no_result_so_the_suite_runs() {
    let machine = Machine::new();
    machine.home.write(
        RECORD,
        &format!(
            "[suite]\nrelease = \"{RELEASE}\"\nclaude_code = \"2.1.353\"\nresult = \"passed\"\n\
             finished_at = 1\n"
        ),
    );
    // Installed just now: a pair with no result is given an hour.
    assert_eq!(machine.notice(), None);

    assert_succeeds(&machine.upkeep(&[]), "passed on Claude Code 2.1.353");

    assert_eq!(machine.runs(), ["installed"]);
    assert!(
        machine
            .home
            .read(RECORD)
            .starts_with("[suites.\"claude\"]\n")
    );
}

/// A failure is recorded only after `just live` fails twice, a minute
/// apart, and nothing outside the binary can shorten that minute. So the
/// failed result here is written by hand; how a failing suite is run twice
/// and recorded is tested inside the binary (`upkeep::tests`).
#[test]
fn a_failed_pair_is_run_again_only_after_six_hours_or_with_now() {
    let machine = Machine::new();
    let log = machine
        .home
        .join(".local/state/babylon/upkeep/live-claude.log");
    let failed_at = |seconds: u64| {
        result(
            &machine,
            &format!(
                "result = \"failed\"\nfinished_at = {seconds}\n\
                 summary = \"case lifecycle: the tool call did not run\"\nlog = \"{}\"\n",
                log.display()
            ),
        );
    };
    failed_at(seconds_now());
    let notice = machine.notice().expect("a notice");
    assert!(
        notice.starts_with("Babylon is unhealthy (claude-code-version): "),
        "{notice}"
    );
    assert!(
        notice.contains("case lifecycle: the tool call did not run"),
        "{notice}"
    );

    // Within six hours, no run.
    assert_succeeds(&machine.upkeep(&[]), "not run again");
    assert!(machine.runs().is_empty());

    // `--now` runs it, and a pass replaces the failure.
    assert_succeeds(&machine.upkeep(&["--now"]), "passed");
    assert_eq!(machine.runs(), ["installed"]);
    assert_eq!(machine.notice(), None);

    // After six hours it runs without being asked.
    failed_at(seconds_now() - 6 * 60 * 60 - 60);
    assert_succeeds(&machine.upkeep(&[]), "passed");
    assert_eq!(machine.runs(), ["installed", "installed"]);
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

    let started = seconds_now();

    assert_succeeds(&machine.upkeep(&[]), "passed");

    assert_eq!(machine.runs(), ["installed"]);
    // The export is a checkout of its own, on the installed commit.
    assert_eq!(machine.lines("live-commits"), [machine.installed.as_str()]);
    assert_eq!(
        machine.home.read("Projects/babylon/stamp.txt"),
        "uncommitted\n"
    );
    // Its files are new, not dated as their commit was: a build tool that
    // compares modification times builds them again.
    let exported = machine
        .home
        .join(".local/state/babylon/upkeep/checkout/stamp.txt");
    assert!(
        modified(&exported) >= started,
        "{exported:?} kept its commit time"
    );

    // A second run of a new pair gets a new export, not the old files.
    thread::sleep(Duration::from_millis(1100));
    let again = seconds_now();
    machine.claude_code("2.1.354");
    assert_succeeds(&machine.upkeep(&[]), "passed");
    assert!(modified(&exported) >= again, "{exported:?} was reused");
}

#[test]
fn the_suite_gets_a_path_of_its_own_and_the_claude_code_version_upkeep_read() {
    let machine = Machine::new();
    // Another `claude`, of another version, in a folder the caller had on
    // `PATH`.
    machine.home.write(
        "elsewhere/claude",
        "#!/bin/sh\necho '9.9.9 (Claude Code)'\n",
    );
    machine.home.set_mode("elsewhere/claude", 0o755);
    let elsewhere = machine.home.join("elsewhere");
    let inherited = format!("{SYSTEM_PATH}:{}", elsewhere.display());

    assert_succeeds(&machine.upkeep_with_path(&inherited, &[]), "passed");

    let home = machine.home.path().display();
    assert_eq!(
        machine.lines("live-path"),
        [format!(
            "{home}/.local/bin:{home}/.cargo/bin:/opt/homebrew/bin:/usr/local/bin:\
             /usr/bin:/bin:/usr/sbin:/sbin:{}",
            elsewhere.display()
        )]
    );
    assert_eq!(machine.lines("live-version-claude"), ["2.1.353"]);
    // Codex is not installed: only Claude Code's cases run.
    assert_eq!(machine.lines("live-provider"), ["claude"]);
    assert_eq!(machine.lines("live-claude"), ["2.1.353 (Claude Code)"]);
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
    let first = machine.home.babylon(["upkeep"]).env("PATH", SYSTEM_PATH);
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
    assert_succeeds(&second, "another upkeep is running");
    let logs = machine.home.join(".local/state/babylon/upkeep");
    assert!(
        second.stdout.contains(&logs.display().to_string()),
        "{second:?}"
    );
    assert!(second.stdout.contains("again when it ends"), "{second:?}");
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
        &format!("[suites.claude]\nrelease = \"{RELEASE}\"\nversion = \"2.1.353\"\n{fields}"),
    );
}

#[test]
fn session_start_names_a_failed_pair_and_one_left_unverified_for_an_hour() {
    let machine = Machine::new();
    let log = machine
        .home
        .join(".local/state/babylon/upkeep/live-claude.log");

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
            "[suites.claude]\nrelease = \"{RELEASE}\"\nversion = \"2.1.352\"\n\
             result = \"passed\"\nfinished_at = 1\n"
        ),
    );
    assert!(machine.notice().is_some());
}

/// What the `codex-version` check says, from `doctor --json`: its first
/// problem, `None` when it passed. With the installer's `current` symlink
/// in place it reads the version there, as at session start, and starts
/// no program.
fn codex_version(machine: &Machine) -> Option<String> {
    let out = machine
        .home
        .babylon(["doctor", "--json"])
        .env("PATH", machine.home.join("stubs"))
        .run_within(DEADLINE);
    let json: Value = serde_json::from_str(&out.stdout).expect("JSON");
    let check = json["checks"]
        .as_array()
        .and_then(|checks| checks.iter().find(|check| check["name"] == "codex-version"))
        .cloned()
        .expect("the codex-version check");
    check["problems"][0]["problem"].as_str().map(str::to_string)
}

#[test]
fn codex_version_names_a_codex_pair_left_unverified_for_an_hour_and_one_that_failed() {
    let machine = Machine::new();
    machine.codex("0.179.0");
    result(&machine, "result = \"passed\"\nfinished_at = 1\n");

    // Codex updated just now: an hour for upkeep.
    assert_eq!(codex_version(&machine), None);

    // Codex and Babylon both changed long ago, Claude Code's pair passed.
    let status = Command::new("/usr/bin/touch")
        .args(["-h", "-t", "202001010000"])
        .arg(machine.home.join(".codex/packages/standalone/current"))
        .status()
        .expect("touch runs");
    assert!(status.success());
    machine.changed("babylon", "202001010000");
    assert_eq!(
        codex_version(&machine),
        Some(format!(
            "Babylon has not been verified against Codex 0.179.0 with release {RELEASE}"
        ))
    );

    // Codex's own result, read from its own table.
    machine.home.write(
        RECORD,
        &format!(
            "[suites.claude]\nrelease = \"{RELEASE}\"\nversion = \"2.1.353\"\n\
             result = \"passed\"\nfinished_at = 1\n\n\
             [suites.codex]\nrelease = \"{RELEASE}\"\nversion = \"0.179.0\"\n\
             result = \"failed\"\nfinished_at = 1\nsummary = \"case codex-crash failed\"\n"
        ),
    );
    assert_eq!(
        codex_version(&machine),
        Some(format!(
            "the live suite failed on Codex 0.179.0 with release {RELEASE}: case codex-crash \
             failed"
        ))
    );

    // Not installed: nothing to verify.
    fs::remove_dir_all(machine.home.join(".codex")).expect("remove Codex");
    assert_eq!(codex_version(&machine), None);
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
