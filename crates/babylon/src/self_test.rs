//! The self-test a candidate release passes before `babylon install`
//! activates it (ADR 0008, 0016).
//!
//! A broken `babylon` blocks every tool call of every agent (ADR 0005), so
//! install first runs the candidate, the very file it has just put in the
//! release folder, as Claude Code would: `babylon hook`, with a payload on
//! standard input. It must have no objection to each payload recorded from
//! Claude Code, and must still block a payload it cannot read.
//!
//! The candidate is not active yet, so it must not read or write anything
//! the active release uses. It runs with an empty environment and a
//! scratch home directory: a made-up Babylon checkout and an install
//! record that names it. The payloads are compiled into this program, so
//! nothing is read from the real checkout either.
//!
//! Nothing here uses a pipe. The candidate's standard input, output and
//! error are plain files in the scratch folder, so a candidate that writes
//! without end, or leaves a child holding its output open, cannot make
//! install wait for ever.

use std::fs;
use std::io::{self, Read};
use std::os::unix::process::ExitStatusExt;
use std::path::Path;
use std::process::{Command, ExitStatus};
use std::thread;
use std::time::{Duration, Instant};

use crate::checkout;
use crate::claude;
use crate::files;

/// Builds the table of recorded payloads. `include_str!` copies a file's
/// text into the program when it is compiled; this macro (a piece of code
/// that writes code) spares repeating the folder for every name.
macro_rules! recorded {
    ($($name:literal),* $(,)?) => {
        &[$((
            $name,
            include_str!(concat!("../tests/fixtures/claude-code/2.1.352/", $name, ".json")),
        )),*]
    };
}

/// The payloads recorded from Claude Code, one per event and kind of tool:
/// each one's name and text. They are the contract fixtures `tests/hook.rs`
/// replays, and a unit test below checks that none is missing here.
const RECORDED: &[(&str, &str)] = recorded![
    "pre-tool-use-bash",
    "pre-tool-use-edit",
    "pre-tool-use-glob",
    "pre-tool-use-grep",
    "pre-tool-use-mcp",
    "pre-tool-use-notebook-edit",
    "pre-tool-use-read",
    "pre-tool-use-unknown-tool",
    "pre-tool-use-write",
    "session-start",
];

/// A payload no hook can read. A candidate that lets it through would let
/// an operation run unguarded.
const MALFORMED: &str = "{bad";

/// How long a candidate has to answer when the hook table sets no timeout.
const DEFAULT_DEADLINE: Duration = Duration::from_secs(5);

/// How long the self-test sleeps between two looks at a running candidate.
const POLL: Duration = Duration::from_millis(1);

/// The most of a candidate's output that is read back, and the most that is
/// quoted in an error.
const OUTPUT_LIMIT: u64 = 64 * 1024;
const QUOTE_LIMIT: usize = 300;

/// Runs the self-test on the `babylon` binary at `candidate`, which belongs
/// to the release named `release`. `scratch` is a folder the self-test may
/// wipe and fill; it is removed again before this returns.
///
/// An error says what the candidate did wrong, or why the self-test could
/// not be run, which counts as a failure too. The caller holds Babylon's
/// lock, so no other self-test is using `scratch`.
pub fn run(candidate: &Path, scratch: &Path, release: &str) -> Result<(), String> {
    run_within(candidate, scratch, release, deadline())
}

/// The time a candidate gets for one payload: the shortest timeout the
/// hook table registers, since Claude Code gives a hook no longer.
fn deadline() -> Duration {
    claude::HOOKS
        .iter()
        .filter_map(|hook| hook.timeout_seconds)
        .min()
        .map_or(DEFAULT_DEADLINE, |seconds| {
            Duration::from_secs(u64::from(seconds))
        })
}

/// [`run`], with the time allowed per payload given. Tests shorten it.
fn run_within(
    candidate: &Path,
    scratch: &Path,
    release: &str,
    deadline: Duration,
) -> Result<(), String> {
    let result = exercise(candidate, scratch, release, deadline);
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

/// Removes the scratch folder and everything in it. Nothing there is fine.
pub fn clear(scratch: &Path) -> Result<(), String> {
    let removed = match fs::symlink_metadata(scratch) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => Err(error),
        // `remove_dir_all` does not follow symlinks inside the folder.
        Ok(metadata) if metadata.is_dir() => fs::remove_dir_all(scratch),
        Ok(_) => fs::remove_file(scratch),
    };
    removed.map_err(|error| format!("cannot remove {}: {error}", scratch.display()))
}

/// Builds the scratch home and runs every payload. An error continues the
/// sentence "the candidate failed its self-test".
fn exercise(
    candidate: &Path,
    scratch: &Path,
    release: &str,
    deadline: Duration,
) -> Result<(), String> {
    let setup = |problem: String| format!("because it could not be set up: {problem}");
    clear(scratch).map_err(setup)?;
    files::create_folder(scratch, 0o700).map_err(setup)?;
    let home = scratch.join("home");
    let made_up_checkout = home.join("Projects/babylon");
    let record = checkout::record_text(&made_up_checkout, release, env!("CARGO_PKG_VERSION"))
        .map_err(setup)?;
    let written = (|| {
        fs::create_dir_all(made_up_checkout.join("config"))?;
        fs::write(
            made_up_checkout.join("config/projects.toml"),
            "projects_root = \"~/Projects\"\n",
        )?;
        let record_path = checkout::record_path(&home);
        fs::create_dir_all(record_path.parent().unwrap_or(&home))?;
        fs::write(record_path, record)
    })();
    written.map_err(|error| setup(format!("cannot write under {}: {error}", scratch.display())))?;
    let (Some(home_text), Some(checkout_text)) = (home.to_str(), made_up_checkout.to_str()) else {
        return Err(setup(format!("{} is not UTF-8", scratch.display())));
    };

    for (name, text) in RECORDED {
        // The working directory is the made-up checkout, which is always
        // in Babylon's scope (ADR 0009): the candidate goes all the way
        // through reading the registry and deciding.
        let payload = text
            .replace("{CWD}", checkout_text)
            .replace("{HOME}", home_text);
        let case = format!("on the recorded payload `{name}`");
        let ended = answer(candidate, scratch, &home, payload.as_bytes(), deadline)
            .map_err(|problem| format!("{case}: {problem}"))?;
        no_objection(&ended).map_err(|problem| format!("{case}: {problem}"))?;
    }
    let case = "on a payload that is not valid JSON";
    let ended = answer(candidate, scratch, &home, MALFORMED.as_bytes(), deadline)
        .map_err(|problem| format!("{case}: {problem}"))?;
    blocked(&ended).map_err(|problem| format!("{case}: {problem}"))
}

/// How one run of the candidate ended.
struct Ended {
    status: ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

/// Runs `candidate hook` once with `payload` on standard input and waits
/// for it, at most `deadline`.
fn answer(
    candidate: &Path,
    scratch: &Path,
    home: &Path,
    payload: &[u8],
    deadline: Duration,
) -> Result<Ended, String> {
    let (stdin, stdout, stderr) = (
        scratch.join("stdin"),
        scratch.join("stdout"),
        scratch.join("stderr"),
    );
    let opened = (|| {
        fs::write(&stdin, payload)?;
        // `File::create` empties a file left by the payload before.
        Ok::<_, io::Error>((
            fs::File::open(&stdin)?,
            fs::File::create(&stdout)?,
            fs::File::create(&stderr)?,
        ))
    })();
    let (input, output, error) =
        opened.map_err(|error| format!("cannot write under {}: {error}", scratch.display()))?;

    let mut child = Command::new(candidate)
        .arg("hook")
        // Nothing of the machine reaches the candidate but the scratch
        // home: no real HOME, no CLAUDE_CONFIG_DIR, no BABYLON_ROOT.
        .env_clear()
        .env("HOME", home)
        .current_dir(home)
        .stdin(input)
        .stdout(output)
        .stderr(error)
        .spawn()
        .map_err(|error| format!("it could not be run: {error}"))?;
    let started = Instant::now();
    let status = loop {
        // `try_wait` returns at once: `Some` when the candidate has ended.
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < deadline => thread::sleep(POLL),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "it did not answer within {}, the time Claude Code gives a hook",
                    seconds(deadline)
                ));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("it could not be waited for: {error}"));
            }
        }
    };
    Ok(Ended {
        status,
        stdout: read_start(&stdout),
        stderr: read_start(&stderr),
    })
}

/// A duration as text, such as `5 seconds` or `0.3 seconds`.
fn seconds(duration: Duration) -> String {
    match duration.as_secs_f64() {
        1.0 => "1 second".to_string(),
        other => format!("{other} seconds"),
    }
}

/// The first [`OUTPUT_LIMIT`] bytes of a file the candidate wrote. A file
/// that cannot be read counts as empty: the exit status still decides.
fn read_start(path: &Path) -> Vec<u8> {
    let mut bytes = Vec::new();
    if let Ok(file) = fs::File::open(path) {
        let _ = file.take(OUTPUT_LIMIT).read_to_end(&mut bytes);
    }
    bytes
}

/// How the candidate ended, in words.
fn describe(status: ExitStatus) -> String {
    match (status.code(), status.signal()) {
        (Some(code), _) => format!("it exited with status {code}"),
        (None, Some(signal)) => format!("it was killed by signal {signal}"),
        (None, None) => "it ended without an exit status".to_string(),
    }
}

/// Output for an error message: one line, not too long.
fn quote(bytes: &[u8]) -> String {
    let text = String::from_utf8_lossy(bytes);
    let text = text.trim_end();
    match text.char_indices().nth(QUOTE_LIMIT) {
        Some((cut, _)) => format!("`{}...`", &text[..cut]),
        None => format!("`{text}`"),
    }
}

/// What Claude Code reads as "no objection": exit status 0 and nothing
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

/// What Claude Code reads as "block this operation": exit status 2, with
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

    use super::*;
    use crate::testing::{ANSWERS_AS_A_HOOK_SHOULD, Temp, executable, script};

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
        let result = run_within(&candidate, &scratch, "0.1.0-test", deadline);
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
                "the candidate CANDIDATE failed its self-test on the recorded payload \
                 `pre-tool-use-bash`: it exited with status 2, where a hook with no objection \
                 exits with status 0; it wrote `no registry` to standard error"
                    .to_string()
            )
        );
    }

    #[test]
    fn a_candidate_that_exits_with_a_failure_fails() {
        assert_eq!(
            self_test("exit 1"),
            Err(
                "the candidate CANDIDATE failed its self-test on the recorded payload \
                 `pre-tool-use-bash`: it exited with status 1, where a hook with no objection \
                 exits with status 0"
                    .to_string()
            )
        );
    }

    #[test]
    fn a_candidate_that_writes_to_standard_output_or_standard_error_fails() {
        assert_eq!(
            self_test("echo '{\"decision\":'; exit 0"),
            Err(
                "the candidate CANDIDATE failed its self-test on the recorded payload \
                 `pre-tool-use-bash`: it wrote `{\"decision\":` to standard output, where a hook \
                 with no objection writes nothing"
                    .to_string()
            )
        );
        assert_eq!(
            self_test("echo 'warning: something' >&2; exit 0"),
            Err(
                "the candidate CANDIDATE failed its self-test on the recorded payload \
                 `pre-tool-use-bash`: it wrote `warning: something` to standard error, where a \
                 hook with no objection writes nothing"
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
                "the candidate CANDIDATE failed its self-test on the recorded payload \
                 `pre-tool-use-bash`: it was killed by signal 11, where a hook with no objection \
                 exits with status 0"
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
                "the candidate CANDIDATE failed its self-test on the recorded payload \
                 `pre-tool-use-bash`: it did not answer within 0.3 seconds, the time Claude \
                 Code gives a hook"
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
                "the candidate CANDIDATE failed its self-test on the recorded payload \
                 `pre-tool-use-bash`: it did not answer within 0.3 seconds, the time Claude \
                 Code gives a hook"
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
        let problem = run(&candidate, &temp.join("self-test"), "0.1.0-test")
            .expect_err("garbage does not pass");
        assert!(
            problem.starts_with(&format!(
                "the candidate {} failed its self-test on the recorded payload \
                 `pre-tool-use-bash`: it ",
                candidate.display()
            )),
            "{problem}"
        );

        // A file nobody may execute.
        std::fs::set_permissions(&candidate, std::fs::Permissions::from_mode(0o644))
            .expect("take the execute permission away");
        let problem = run(&candidate, &temp.join("self-test"), "0.1.0-test")
            .expect_err("a file that cannot be executed does not pass");
        assert!(problem.contains("it could not be run: "), "{problem}");

        // Not there.
        let missing = temp.join("missing");
        let problem = run(&missing, &temp.join("self-test"), "0.1.0-test")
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
                "the candidate CANDIDATE failed its self-test on a payload that is not valid \
                 JSON: it exited with status 0, where a hook must block what it cannot read by \
                 exiting with status 2"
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
                "the candidate CANDIDATE failed its self-test on a payload that is not valid \
                 JSON: it blocked without giving a reason on standard error"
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

        assert_eq!(run(&candidate, &scratch, "0.1.0-test"), Ok(()));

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
        assert_eq!(run(&candidate, &scratch, "0.1.0-test"), Ok(()));
        assert!(!scratch.exists());

        // A file.
        temp.write("self-test", "not a folder");
        assert_eq!(run(&candidate, &scratch, "0.1.0-test"), Ok(()));
        assert!(!scratch.exists());

        // A symlink to a folder that must not be emptied.
        let precious = temp.write("precious/file", "keep");
        std::os::unix::fs::symlink(temp.join("precious"), &scratch).expect("make the symlink");
        assert_eq!(run(&candidate, &scratch, "0.1.0-test"), Ok(()));
        assert_eq!(fs::read_to_string(precious).expect("still there"), "keep");
    }

    #[test]
    fn a_self_test_that_cannot_be_set_up_fails() {
        let temp = Temp::new();
        let candidate = temp.join("release/babylon");
        executable(&candidate, &script(ANSWERS_AS_A_HOOK_SHOULD));
        // The scratch folder's parent is a file, so it cannot be created.
        temp.write("state", "a file");

        let problem = run(&candidate, &temp.join("state/self-test"), "0.1.0-test")
            .expect_err("no scratch folder, no self-test");

        assert!(
            problem.starts_with(&format!(
                "the candidate {} failed its self-test because it could not be set up: ",
                candidate.display()
            )),
            "{problem}"
        );
    }

    /// Every payload recorded in the fixture folder is compiled in, so a
    /// fixture added for a new event cannot be left out of the self-test.
    #[test]
    fn every_recorded_payload_in_the_fixture_folder_is_in_the_self_test() {
        let folder = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/claude-code/2.1.352"
        );
        let mut on_disk: Vec<String> = fs::read_dir(folder)
            .expect("read the fixture folder")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .into_string()
                    .expect("UTF-8")
            })
            .filter_map(|name| name.strip_suffix(".json").map(str::to_string))
            .collect();
        on_disk.sort();
        let compiled_in: Vec<&str> = RECORDED.iter().map(|(name, _)| *name).collect();

        assert_eq!(on_disk, compiled_in);
        assert_eq!(compiled_in.len(), 10);
    }
}
