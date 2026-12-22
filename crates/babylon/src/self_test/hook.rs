//! The hook half of the self-test: the candidate's `babylon` run as each
//! provider runs a hook (ADR 0021).
//!
//! A broken `babylon` blocks every tool call of every agent (ADR 0005), so
//! install first runs the candidate, the very file it has just put in the
//! release folder, as each provider with recorded payloads would: with the
//! arguments that provider's managed hook entries run, and a payload on
//! standard input. It must have no objection to each payload recorded from
//! that provider, and must still block a payload it cannot read.
//!
//! The scratch home holds a made-up Babylon checkout and an install record
//! that names it. The payloads are compiled into this program. The made-up
//! checkout's registry is a copy of the real one, which install has already
//! read and validated: a candidate that cannot cope with the owner's own
//! registry must not pass.
//!
//! An enforcement payload must be answered with exit status 0 and not a
//! byte of output. A lifecycle payload (`SessionStart`) must be answered
//! with exit status 0; what the candidate prints for it is not checked,
//! because a lifecycle hook may print a notice, and in a scratch home
//! with nothing installed it has reason to.

use std::fs;
use std::path::Path;
use std::time::Duration;

use super::{Ended, answer, clear, describe, quote};
use crate::checkout::{self, InstallationId};
use crate::files;
use crate::hook::HookKind;
use crate::provider::{Parsed, Provider};

/// A payload no hook can read. A candidate that lets it through would let
/// an operation run unguarded.
const MALFORMED: &str = "{bad";

/// How long a candidate has to answer when the hook table sets no timeout.
const DEFAULT_DEADLINE: Duration = Duration::from_secs(5);

/// Whose time a hook's deadline is, for the message when it runs out.
fn hook_time(provider: Provider) -> String {
    format!("the time {} gives a hook", provider.title())
}

/// Runs the self-test on the `babylon` binary at `candidate`, which belongs
/// to the release named `release`. `scratch` is a folder the self-test may
/// wipe and fill; it is removed again before this returns.
///
/// An error says what the candidate did wrong, or why the self-test could
/// not be run, which counts as a failure too. The caller holds Babylon's
/// lock, so no other self-test is using `scratch`.
///
/// `registry` is the text of the real checkout's registry, already
/// validated by the program that is running. The made-up checkout gets a
/// copy, so a candidate that cannot cope with the owner's own registry
/// does not pass.
pub fn run(candidate: &Path, scratch: &Path, release: &str, registry: &str) -> Result<(), String> {
    run_within(candidate, scratch, release, registry, &deadline)
}

/// Whether the `babylon` at `program` starts at all: it must answer
/// `--version` with exit status 0 in the time a hook gets. Install asks
/// this of the release that is active before keeping it as the previous
/// one. `scratch` is used as in [`run`]. The error says what happened.
pub fn starts(program: &Path, scratch: &Path) -> Result<(), String> {
    // Every provider runs it; the one that gives a hook the least time
    // decides.
    let provider = Provider::ALL
        .into_iter()
        .min_by_key(|provider| deadline(*provider))
        .unwrap_or(Provider::Claude);
    let result = (|| {
        clear(scratch)?;
        files::create_folder(scratch, 0o700)?;
        let ended = answer(
            program,
            &["--version"],
            scratch,
            scratch,
            b"",
            (deadline(provider), &hook_time(provider)),
        )?;
        match ended.status.code() {
            Some(0) => Ok(()),
            _ => Err(format!("asked for its version, {}", describe(ended.status))),
        }
    })();
    let _ = clear(scratch);
    result.map_err(|problem| format!("{} does not start: {problem}", program.display()))
}

/// The time a candidate run as `provider` gets for one payload: the
/// shortest timeout its hook table registers, since the provider gives a
/// hook no longer.
fn deadline(provider: Provider) -> Duration {
    provider
        .hooks()
        .iter()
        .filter_map(|hook| hook.timeout_seconds)
        .min()
        .map_or(DEFAULT_DEADLINE, |seconds| {
            Duration::from_secs(u64::from(seconds))
        })
}

/// [`run`], with the time allowed per payload for each provider given.
/// Tests shorten it.
fn run_within(
    candidate: &Path,
    scratch: &Path,
    release: &str,
    registry: &str,
    deadline: &dyn Fn(Provider) -> Duration,
) -> Result<(), String> {
    let result = exercise(candidate, scratch, release, registry, deadline);
    // Best effort: a scratch folder that stays is cleared by the next
    // install.
    let _ = clear(scratch);
    result.map_err(|problem| {
        format!(
            "the candidate {} failed its self-test {problem}",
            candidate.display()
        )
    })
}

/// Builds the scratch home and runs every provider's payloads. An error
/// continues the sentence "the candidate failed its self-test".
fn exercise(
    candidate: &Path,
    scratch: &Path,
    release: &str,
    registry: &str,
    deadline: &dyn Fn(Provider) -> Duration,
) -> Result<(), String> {
    let setup = |problem: String| format!("because it could not be set up: {problem}");
    clear(scratch).map_err(setup)?;
    files::create_folder(scratch, 0o700).map_err(setup)?;
    let home = scratch.join("home");
    let made_up_checkout = home.join("Projects/babylon");
    // A folder beside the scratch home, in no project of it.
    let outside = scratch.join("outside");
    let record = checkout::record_text(
        &made_up_checkout,
        &InstallationId::bare(release),
        env!("CARGO_PKG_VERSION"),
        &checkout::Provenance::default(),
    )
    .map_err(setup)?;
    let written = (|| {
        fs::create_dir_all(made_up_checkout.join("config"))?;
        fs::write(made_up_checkout.join("config/projects.toml"), registry)?;
        fs::create_dir_all(&outside)?;
        let record_path = checkout::record_path(&home);
        fs::create_dir_all(record_path.parent().unwrap_or(&home))?;
        fs::write(record_path, record)
    })();
    written.map_err(|error| setup(format!("cannot write under {}: {error}", scratch.display())))?;
    let (Some(home_text), Some(checkout_text), Some(outside_text)) =
        (home.to_str(), made_up_checkout.to_str(), outside.to_str())
    else {
        return Err(setup(format!("{} is not UTF-8", scratch.display())));
    };
    let folders = Folders {
        home: &home,
        home_text,
        checkout_text,
        outside_text,
    };
    for provider in Provider::ALL {
        if !provider.fixtures().is_empty() {
            exercise_as(provider, candidate, scratch, &folders, deadline(provider))?;
        }
    }
    Ok(())
}

/// The scratch home, and the folders a payload's paths are set to.
struct Folders<'a> {
    home: &'a Path,
    home_text: &'a str,
    checkout_text: &'a str,
    outside_text: &'a str,
}

/// Runs the candidate as `provider` runs a hook, on every payload recorded
/// from it.
fn exercise_as(
    provider: Provider,
    candidate: &Path,
    scratch: &Path,
    folders: &Folders,
    deadline: Duration,
) -> Result<(), String> {
    let args = provider.hook_arguments();
    let hook = format!("as {}'s hook,", provider.title());
    let run = |payload: &[u8]| {
        answer(
            candidate,
            args,
            scratch,
            folders.home,
            payload,
            (deadline, &hook_time(provider)),
        )
    };
    // Every recorded payload with the made-up checkout as its working
    // directory. The checkout is always in Babylon's scope (ADR 0009), so
    // the candidate goes all the way through reading the registry and
    // deciding. Then one payload from a folder outside every project,
    // which a hook must leave alone just as quietly.
    let in_checkout = provider.fixtures().iter().map(|(name, text)| {
        let case = format!("{hook} on the recorded payload `{name}`");
        (case, text, folders.checkout_text)
    });
    let outside_any = provider.fixtures().iter().take(1).map(|(name, text)| {
        let case =
            format!("{hook} on the recorded payload `{name}`, in a folder outside every project");
        (case, text, folders.outside_text)
    });
    for (case, text, cwd) in in_checkout.chain(outside_any) {
        let payload = fill(text, cwd, folders.home_text);
        let ended = run(payload.as_bytes()).map_err(|problem| format!("{case}: {problem}"))?;
        // Which rule applies is read from the payload by this program's
        // own adapter, the one `babylon hook` uses.
        let rule = match provider.parse(payload.as_bytes()) {
            Parsed::Event { reading, .. } if reading.kind == HookKind::Lifecycle => did_not_fail,
            _ => no_objection,
        };
        rule(&ended).map_err(|problem| format!("{case}: {problem}"))?;
    }
    let case = format!("{hook} on a payload that is not valid JSON");
    let ended = run(MALFORMED.as_bytes()).map_err(|problem| format!("{case}: {problem}"))?;
    blocked(&ended).map_err(|problem| format!("{case}: {problem}"))
}

/// A recorded payload with its placeholders filled in: `{CWD}` and `{HOME}`
/// stand inside JSON strings, so each path goes in as JSON writes a string,
/// with `"`, `\` and control characters escaped. A home directory whose
/// name holds one of those would otherwise make the payload unreadable,
/// and a good candidate would be blamed for blocking it.
fn fill(text: &str, cwd: &str, home: &str) -> String {
    text.replace("{CWD}", &json_string_body(cwd))
        .replace("{HOME}", &json_string_body(home))
}

/// `text` as it is written inside a JSON string, without the quotes
/// around it.
fn json_string_body(text: &str) -> String {
    let mut body = String::new();
    for character in text.chars() {
        match character {
            '"' => body.push_str("\\\""),
            '\\' => body.push_str("\\\\"),
            control if control.is_control() => {
                body.push_str(&format!("\\u{:04x}", u32::from(control)));
            }
            other => body.push(other),
        }
    }
    body
}

/// What every provider reads as "no objection": exit status 0 and nothing
/// written.
fn no_objection(ended: &Ended) -> Result<(), String> {
    if ended.status.code() != Some(0) {
        let mut problem = format!(
            "{}, where a hook with no objection exits with status 0",
            describe(ended.status)
        );
        if !ended.stderr.is_empty() {
            problem.push_str(&format!(
                "; it wrote {} to standard error",
                quote(&ended.stderr)
            ));
        }
        return Err(problem);
    }
    if !ended.stdout.is_empty() {
        return Err(format!(
            "it wrote {} to standard output, where a hook with no objection writes nothing",
            quote(&ended.stdout)
        ));
    }
    if !ended.stderr.is_empty() {
        return Err(format!(
            "it wrote {} to standard error, where a hook with no objection writes nothing",
            quote(&ended.stderr)
        ));
    }
    Ok(())
}

/// The rule for a lifecycle payload, such as `SessionStart`: the candidate
/// must end with exit status 0. A lifecycle hook may print a notice, and
/// may well do so in this scratch home, where nothing of an installed
/// Babylon is in place; what it prints is not the self-test's business.
/// Failing is: a lifecycle hook fails open (ADR 0005), so any other exit
/// status, or a crash, is a candidate that does not work.
fn did_not_fail(ended: &Ended) -> Result<(), String> {
    if ended.status.code() == Some(0) {
        return Ok(());
    }
    Err(format!(
        "{}, where a lifecycle hook always exits with status 0",
        describe(ended.status)
    ))
}

/// What every provider reads as "block this operation": exit status 2, with
/// the reason on standard error and nothing on standard output.
fn blocked(ended: &Ended) -> Result<(), String> {
    if ended.status.code() != Some(2) {
        return Err(format!(
            "{}, where a hook must block what it cannot read by exiting with status 2",
            describe(ended.status)
        ));
    }
    if !ended.stdout.is_empty() {
        return Err(format!(
            "it wrote {} to standard output while blocking",
            quote(&ended.stdout)
        ));
    }
    if ended.stderr.is_empty() {
        return Err("it blocked without giving a reason on standard error".to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::time::Instant;

    use super::*;
    use crate::testing::{ANSWERS_AS_A_HOOK_SHOULD, Temp, executable, script};

    /// The registry the made-up checkout is given, unless a test says
    /// otherwise.
    const REGISTRY: &str = "projects_root = \"~/Projects\"\n";

    /// Runs the self-test on a stand-in candidate whose script is `body`,
    /// and returns the result with the candidate's path taken out of the
    /// message.
    fn self_test(body: &str) -> Result<(), String> {
        self_test_within(body, Duration::from_secs(20))
    }

    fn self_test_within(body: &str, deadline: Duration) -> Result<(), String> {
        let temp = Temp::new();
        let candidate = temp.join("release/babylon");
        executable(&candidate, &script(body));
        let scratch = temp.join("state/self-test");
        fs::create_dir_all(temp.join("state")).expect("create the state folder");
        let result = run_within(&candidate, &scratch, "0.1.0-test", REGISTRY, &|_| deadline);
        assert!(!scratch.exists(), "the scratch folder was left behind");
        result.map_err(|problem| problem.replace(&candidate.display().to_string(), "CANDIDATE"))
    }

    #[test]
    fn a_candidate_that_answers_as_the_contract_says_passes() {
        assert_eq!(self_test(ANSWERS_AS_A_HOOK_SHOULD), Ok(()));
    }

    #[test]
    fn a_candidate_that_blocks_a_recorded_payload_fails() {
        assert_eq!(
            self_test("echo 'no registry' >&2; exit 2"),
            Err(
                "the candidate CANDIDATE failed its self-test as Claude Code's hook, on the \
                 recorded payload `pre-tool-use-bash`: it exited with status 2, where a hook with \
                 no objection exits with status 0; it wrote `no registry` to standard error"
                    .to_string()
            )
        );
    }

    #[test]
    fn a_candidate_that_exits_with_a_failure_fails() {
        assert_eq!(
            self_test("exit 1"),
            Err(
                "the candidate CANDIDATE failed its self-test as Claude Code's hook, on the \
                 recorded payload `pre-tool-use-bash`: it exited with status 1, where a hook with \
                 no objection exits with status 0"
                    .to_string()
            )
        );
    }

    #[test]
    fn a_candidate_that_writes_to_standard_output_or_standard_error_fails() {
        assert_eq!(
            self_test("echo '{\"decision\":'; exit 0"),
            Err(
                "the candidate CANDIDATE failed its self-test as Claude Code's hook, on the \
                 recorded payload `pre-tool-use-bash`: it wrote `{\"decision\":` to standard \
                 output, where a hook with no objection writes nothing"
                    .to_string()
            )
        );
        assert_eq!(
            self_test("echo 'warning: something' >&2; exit 0"),
            Err(
                "the candidate CANDIDATE failed its self-test as Claude Code's hook, on the \
                 recorded payload `pre-tool-use-bash`: it wrote `warning: something` to standard \
                 error, where a hook with no objection writes nothing"
                    .to_string()
            )
        );
    }

    /// A crash: the operating system ends the process with a signal, so
    /// there is no exit status at all. `$$` is the script's own process.
    #[test]
    fn a_candidate_that_crashes_fails() {
        assert_eq!(
            self_test("kill -SEGV $$"),
            Err(
                "the candidate CANDIDATE failed its self-test as Claude Code's hook, on the \
                 recorded payload `pre-tool-use-bash`: it was killed by signal 11, where a hook \
                 with no objection exits with status 0"
                    .to_string()
            )
        );
    }

    #[test]
    fn a_candidate_that_hangs_is_stopped_at_the_deadline_and_fails() {
        let started = Instant::now();

        let result = self_test_within("while :; do :; done", Duration::from_millis(300));

        assert_eq!(
            result,
            Err(
                "the candidate CANDIDATE failed its self-test as Claude Code's hook, on the \
                 recorded payload `pre-tool-use-bash`: it did not answer within 0.3 seconds, the \
                 time Claude Code gives a hook"
                    .to_string()
            )
        );
        assert!(started.elapsed() < Duration::from_secs(10));
    }

    /// A candidate that fills its output without end does not hold install
    /// up past the deadline either, and what it wrote is not read whole.
    #[test]
    fn a_candidate_that_writes_without_end_is_stopped_at_the_deadline() {
        let result = self_test_within(
            "while :; do echo aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa; done",
            Duration::from_millis(300),
        );

        assert_eq!(
            result,
            Err(
                "the candidate CANDIDATE failed its self-test as Claude Code's hook, on the \
                 recorded payload `pre-tool-use-bash`: it did not answer within 0.3 seconds, the \
                 time Claude Code gives a hook"
                    .to_string()
            )
        );
    }

    #[test]
    fn a_candidate_that_cannot_be_run_fails() {
        // Not a program at all. Whether the operating system refuses to
        // start it, or hands it to a shell that gives up on it, differs
        // between systems; either way the first payload is not answered.
        let temp = Temp::new();
        let candidate = temp.join("babylon");
        executable(&candidate, b"\x00\x01garbage");
        let problem = run(&candidate, &temp.join("self-test"), "0.1.0-test", REGISTRY)
            .expect_err("garbage does not pass");
        assert!(
            problem.starts_with(&format!(
                "the candidate {} failed its self-test as Claude Code's hook, on the recorded \
                 payload `pre-tool-use-bash`: it ",
                candidate.display()
            )),
            "{problem}"
        );

        // A file nobody may execute.
        std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o644))
            .expect("take the execute permission away");
        let problem = run(&candidate, &temp.join("self-test"), "0.1.0-test", REGISTRY)
            .expect_err("a file that cannot be executed does not pass");
        assert!(problem.contains("it could not be run: "), "{problem}");

        // Not there.
        let missing = temp.join("missing");
        let problem = run(&missing, &temp.join("self-test"), "0.1.0-test", REGISTRY)
            .expect_err("a missing file does not pass");
        assert!(problem.contains("it could not be run: "), "{problem}");
        assert!(!temp.join("self-test").exists());
    }

    /// The opposite failure: a candidate that has no objection to anything,
    /// even a payload it cannot read, would fail open.
    #[test]
    fn a_candidate_that_lets_a_malformed_payload_through_fails() {
        assert_eq!(
            self_test("exit 0"),
            Err(
                "the candidate CANDIDATE failed its self-test as Claude Code's hook, on a payload \
                 that is not valid JSON: it exited with status 0, where a hook must block what it \
                 cannot read by exiting with status 2"
                    .to_string()
            )
        );
    }

    /// Each provider's recorded payloads, in the made-up checkout, then the
    /// first again from a folder outside every project, then the malformed
    /// one, run with the arguments that provider's managed hook entries
    /// run: Claude Code's first, then Codex's. Written out by hand, as each
    /// payload's tool (or event) and folder.
    #[test]
    fn the_candidate_is_run_as_each_provider_runs_a_hook() {
        let temp = Temp::new();
        let candidate = temp.join("release/babylon");
        let seen = temp.join("seen");
        // `printf`, not `echo`, which would turn a patch's `\n` into a line
        // break.
        let body = format!(
            "read -r line\nprintf '%s|%s\\n' \"$*\" \"$line\" >> '{}'\n\
             case \"$line\" in\n  '{{\"session_id\"'*) exit 0 ;;\n  \
             *) echo 'cannot read the payload' >&2; exit 2 ;;\nesac",
            seen.display()
        );
        executable(&candidate, &script(&body));
        let scratch = temp.join("self-test");

        assert_eq!(run(&candidate, &scratch, "0.1.0-test", REGISTRY), Ok(()));

        let outside = format!("{}/outside", scratch.display());
        let seen = fs::read_to_string(seen).expect("the candidate ran");
        let runs: Vec<String> = seen
            .lines()
            .map(|line| {
                let (args, payload) = line.split_once('|').expect("arguments, then the payload");
                let what = match serde_json::from_str::<serde_json::Value>(payload) {
                    Ok(payload) => {
                        let what = payload["tool_name"]
                            .as_str()
                            .or(payload["hook_event_name"].as_str())
                            .expect("a tool or an event")
                            .to_string();
                        if payload["cwd"] == outside.as_str() {
                            format!("{what} outside")
                        } else {
                            what
                        }
                    }
                    Err(_) => format!("not JSON: {payload}"),
                };
                format!("{args}: {what}")
            })
            .collect();
        assert_eq!(
            runs,
            [
                "hook claude: Bash",
                "hook claude: Edit",
                "hook claude: Glob",
                "hook claude: Grep",
                "hook claude: mcp__fixture__ping",
                "hook claude: NotebookEdit",
                "hook claude: Read",
                "hook claude: WebFetch",
                "hook claude: Write",
                "hook claude: SessionStart",
                "hook claude: Bash outside",
                "hook claude: not JSON: {bad",
                "hook codex: apply_patch",
                "hook codex: Bash",
                "hook codex: Bash",
                "hook codex: SessionStart",
                "hook codex: apply_patch outside",
                "hook codex: not JSON: {bad",
            ]
        );
    }

    /// A candidate that answers Claude Code's payloads as it should but
    /// fails Codex's, or lets Codex's malformed payload through, fails,
    /// and the error names Codex.
    #[test]
    fn a_candidate_that_fails_only_as_codex_s_hook_fails() {
        let as_codex = |then: &str| {
            format!("if [ \"$2\" = codex ]; then {then}; fi\n{ANSWERS_AS_A_HOOK_SHOULD}")
        };
        assert_eq!(
            self_test(&as_codex("exit 1")),
            Err(
                "the candidate CANDIDATE failed its self-test as Codex's hook, on the recorded \
                 payload `pre-tool-use-apply-patch`: it exited with status 1, where a hook with \
                 no objection exits with status 0"
                    .to_string()
            )
        );
        assert_eq!(
            self_test(&as_codex("exit 0")),
            Err(
                "the candidate CANDIDATE failed its self-test as Codex's hook, on a payload that \
                 is not valid JSON: it exited with status 0, where a hook must block what it \
                 cannot read by exiting with status 2"
                    .to_string()
            )
        );
    }

    #[test]
    fn a_candidate_that_blocks_a_malformed_payload_without_a_reason_fails() {
        let body = "read -r line\ncase \"$line\" in '{\"session_id\"'*) exit 0 ;; esac\nexit 2";
        assert_eq!(
            self_test(body),
            Err(
                "the candidate CANDIDATE failed its self-test as Claude Code's hook, on a payload \
                 that is not valid JSON: it blocked without giving a reason on standard error"
                    .to_string()
            )
        );
    }

    /// What the candidate is given: an empty environment but for a scratch
    /// home, which holds an install record and a registry, and its working
    /// directory there.
    #[test]
    fn the_candidate_runs_with_an_empty_environment_in_a_scratch_home() {
        let temp = Temp::new();
        let candidate = temp.join("release/babylon");
        let seen = temp.join("seen");
        // `set` lists the shell's variables; `export -p` only those passed
        // on to programs, which is what the environment is.
        let body = format!(
            "if [ ! -e '{seen}' ]; then\n  export -p > '{seen}'\n  echo \"cwd=$PWD\" >> '{seen}'\n  \
             read -r record < \"$HOME/.local/state/babylon/install.toml\"\n  echo \"$record\" >> '{seen}'\n  \
             read -r registry < \"$HOME/Projects/babylon/config/projects.toml\"\n  echo \"$registry\" >> '{seen}'\nfi\n\
             {ANSWERS_AS_A_HOOK_SHOULD}",
            seen = seen.display()
        );
        executable(&candidate, &script(&body));
        let scratch = temp.join("state/self-test");
        fs::create_dir_all(temp.join("state")).expect("create the state folder");

        assert_eq!(run(&candidate, &scratch, "0.1.0-test", REGISTRY), Ok(()));

        let home = scratch.join("home");
        let seen = fs::read_to_string(seen).expect("the candidate ran");
        let mut lines: Vec<&str> = seen.lines().collect();
        lines.sort_unstable();
        // The shell itself sets OLDPWD, PWD and SHLVL; only HOME was given.
        let expected = [
            format!("checkout = \"{}\"", home.join("Projects/babylon").display()),
            format!("cwd={}", home.display()),
            format!("export HOME=\"{}\"", home.display()),
            "export OLDPWD".to_string(),
            format!("export PWD=\"{}\"", home.display()),
            "export SHLVL=\"1\"".to_string(),
            "projects_root = \"~/Projects\"".to_string(),
        ];
        assert_eq!(lines, expected);
    }

    /// A run killed part-way leaves its scratch folder; whatever is at that
    /// path, the next self-test starts from nothing.
    #[test]
    fn whatever_a_killed_run_left_at_the_scratch_path_is_wiped_first() {
        let temp = Temp::new();
        let candidate = temp.join("release/babylon");
        executable(&candidate, &script(ANSWERS_AS_A_HOOK_SHOULD));
        let scratch = temp.join("self-test");

        // A folder holding an install record that names another checkout.
        temp.write(
            "self-test/home/.local/state/babylon/install.toml",
            "checkout = \"/nowhere\"\n",
        );
        temp.write("self-test/stdout", "left over");
        assert_eq!(run(&candidate, &scratch, "0.1.0-test", REGISTRY), Ok(()));
        assert!(!scratch.exists());

        // A file.
        temp.write("self-test", "not a folder");
        assert_eq!(run(&candidate, &scratch, "0.1.0-test", REGISTRY), Ok(()));
        assert!(!scratch.exists());

        // A symlink to a folder that must not be emptied.
        let precious = temp.write("precious/file", "keep");
        std::os::unix::fs::symlink(temp.join("precious"), &scratch).expect("make the symlink");
        assert_eq!(run(&candidate, &scratch, "0.1.0-test", REGISTRY), Ok(()));
        assert_eq!(fs::read_to_string(precious).expect("still there"), "keep");
    }

    #[test]
    fn a_self_test_that_cannot_be_set_up_fails() {
        let temp = Temp::new();
        let candidate = temp.join("release/babylon");
        executable(&candidate, &script(ANSWERS_AS_A_HOOK_SHOULD));
        // The scratch folder's parent is a file, so it cannot be created.
        temp.write("state", "a file");

        let problem = run(
            &candidate,
            &temp.join("state/self-test"),
            "0.1.0-test",
            REGISTRY,
        )
        .expect_err("no scratch folder, no self-test");

        assert!(
            problem.starts_with(&format!(
                "the candidate {} failed its self-test because it could not be set up: ",
                candidate.display()
            )),
            "{problem}"
        );
    }

    /// A path with a quotation mark and a backslash in it goes into the
    /// payload as JSON writes it, so the payload still reads back.
    #[test]
    fn a_path_with_a_quote_or_a_backslash_is_escaped_in_the_payload() {
        let payload = fill(
            r#"{"transcript_path":"{HOME}/t.jsonl","cwd":"{CWD}"}"#,
            "/h/we\"ird\\home/Projects/babylon",
            "/h/we\"ird\\home\ttab",
        );
        assert_eq!(
            payload,
            r#"{"transcript_path":"/h/we\"ird\\home\u0009tab/t.jsonl","cwd":"/h/we\"ird\\home/Projects/babylon"}"#
        );
        let read: serde_json::Value = serde_json::from_str(&payload).expect("valid JSON");
        assert_eq!(read["cwd"], "/h/we\"ird\\home/Projects/babylon");
    }

    /// What a lifecycle hook prints is its own business: ticket 19's
    /// `SessionStart` notice appears exactly in a home like the scratch
    /// one. It must still exit with status 0.
    #[test]
    fn a_lifecycle_payload_may_print_but_must_exit_with_status_0() {
        let on_session_start = |then: &str| {
            format!(
                "read -r line\ncase \"$line\" in\n  \
                 *'\"hook_event_name\":\"SessionStart\"'*) {then} ;;\n  \
                 '{{\"session_id\"'*) exit 0 ;;\n  \
                 *) echo 'cannot read the payload' >&2; exit 2 ;;\nesac"
            )
        };
        assert_eq!(
            self_test(&on_session_start(
                "echo 'Babylon is not healthy'; echo 'see doctor' >&2; exit 0"
            )),
            Ok(())
        );
        for (then, ended) in [
            ("exit 1", "it exited with status 1"),
            ("echo no >&2; exit 2", "it exited with status 2"),
            ("kill -SEGV $$", "it was killed by signal 11"),
        ] {
            assert_eq!(
                self_test(&on_session_start(then)),
                Err(format!(
                    "the candidate CANDIDATE failed its self-test as Claude Code's hook, on the \
                     recorded payload `session-start`: {ended}, where a lifecycle hook always \
                     exits with status 0"
                ))
            );
        }
    }

    /// The made-up checkout holds the registry given, the owner's own, so a
    /// candidate that crashes on it does not pass.
    #[test]
    fn a_candidate_that_crashes_on_the_registry_it_is_given_fails() {
        let temp = Temp::new();
        let candidate = temp.join("release/babylon");
        let body = format!(
            "read -r first < \"$HOME/Projects/babylon/config/projects.toml\"\n\
             if [ \"$first\" = '# the registry that breaks it' ]; then kill -SEGV $$; fi\n\
             {ANSWERS_AS_A_HOOK_SHOULD}"
        );
        executable(&candidate, &script(&body));
        let scratch = temp.join("self-test");
        let registry = "# the registry that breaks it\nprojects_root = \"~/Projects\"\n";

        assert_eq!(run(&candidate, &scratch, "0.1.0-test", REGISTRY), Ok(()));
        assert_eq!(
            run(&candidate, &scratch, "0.1.0-test", registry),
            Err(format!(
                "the candidate {} failed its self-test as Claude Code's hook, on the recorded \
                 payload `pre-tool-use-bash`: it was killed by signal 11, where a hook with no \
                 objection exits with status 0",
                candidate.display()
            ))
        );
    }

    /// After the ten recorded payloads in the made-up checkout comes one
    /// whose working directory is outside every project, then the
    /// malformed one. A candidate that objects outside a project fails.
    #[test]
    fn one_payload_comes_from_a_folder_outside_every_project() {
        let temp = Temp::new();
        let candidate = temp.join("release/babylon");
        let seen = temp.join("seen");
        let body = format!(
            "if [ \"$1\" = hook ]; then\n  read -r line\n  echo \"$line\" >> '{}'\n  \
             case \"$line\" in\n    *'/self-test/outside\"'*) echo 'not here' >&2; exit ${{OBJECT:-0}} ;;\n    \
             '{{\"session_id\"'*) exit 0 ;;\n  esac\nfi\necho 'cannot read the payload' >&2; exit 2",
            seen.display()
        );
        executable(&candidate, &script(&body));
        let scratch = temp.join("self-test");

        let result = run(&candidate, &scratch, "0.1.0-test", REGISTRY);

        assert_eq!(
            result,
            Err(format!(
                "the candidate {} failed its self-test as Claude Code's hook, on the recorded \
                 payload `pre-tool-use-bash`, in a folder outside every project: it wrote `not \
                 here` to standard error, where a hook with no objection writes nothing",
                candidate.display()
            ))
        );
        let seen = fs::read_to_string(seen).expect("the candidate ran");
        let cwds: Vec<bool> = seen
            .lines()
            .map(|line| line.contains(&format!("\"cwd\":\"{}/outside\"", scratch.display())))
            .collect();
        let mut expected = vec![false; 10];
        expected.push(true);
        assert_eq!(cwds, expected);
    }

    /// Whether a release starts at all, which install asks before keeping
    /// it as the previous one.
    #[test]
    fn a_program_starts_only_if_it_answers_version_with_status_0() {
        let temp = Temp::new();
        let program = temp.join("release/babylon");
        let scratch = temp.join("self-test");

        executable(&program, &script(ANSWERS_AS_A_HOOK_SHOULD));
        assert_eq!(starts(&program, &scratch), Ok(()));
        assert!(!scratch.exists());

        executable(&program, &script("kill -ABRT $$"));
        assert_eq!(
            starts(&program, &scratch),
            Err(format!(
                "{} does not start: asked for its version, it was killed by signal 6",
                program.display()
            ))
        );
        executable(&program, &script("exit 3"));
        assert_eq!(
            starts(&program, &scratch),
            Err(format!(
                "{} does not start: asked for its version, it exited with status 3",
                program.display()
            ))
        );
        let problem = starts(&temp.join("missing"), &scratch).expect_err("nothing there");
        assert!(
            problem.contains("does not start: it could not be run: "),
            "{problem}"
        );
    }
}
