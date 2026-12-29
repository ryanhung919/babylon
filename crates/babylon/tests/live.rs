//! The live suite: what only a provider itself can show (ticket #21, and
//! #62 for Codex).
//!
//! Every live case starts one headless session of one provider, Claude
//! Code (`claude::`) or Codex (`codex::`), in a scratch folder, and checks
//! what the provider did with the hooks registered for it. They cost
//! tokens, so they are ignored by `just check` and run only by `just live`,
//! for every installed provider, or `just live claude` and `just live
//! codex`, for one. `babylon upkeep` runs it and records the result. See
//! "The live suite" in docs/upkeep.md.
//!
//! A test that fails keeps its scratch folder and names it. A case whose
//! session got no answer from the provider's model (signed out, at a usage
//! limit, offline) still fails, but says so in one line that starts
//! [`UNREACHABLE`], which upkeep reads. What counts as no answer is
//! configured per provider in `live/no-answer.toml`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;

use serde_json::Value;

// The shared harness, for the tests here that start no session.
mod support;

#[path = "live/claude.rs"]
mod claude;
#[path = "live/codex.rs"]
mod codex;
#[path = "live/no_answer.rs"]
mod no_answer;

use no_answer::{Ended, no_answer};

/// How a case whose session got no answer fails: one line,
/// `UNREACHABLE <case>: <reason>`. `babylon upkeep` looks for it at the
/// start of a line in the suite's log (`unreachable` in `src/upkeep.rs`)
/// and records a run in which every case that did not pass said it as
/// unreachable rather than failed, so both must write it alike.
const UNREACHABLE: &str = "UNREACHABLE";

/// The marker a session's one tool call creates in its working folder. A
/// blocked call leaves none behind, so a case can tell from the disk alone
/// whether the command ran.
const MARKER: &str = "marker";

/// The question a session asks the model about Babylon's notice.
const ASK_FOR_NOTICE: &str = "Does your context contain a notice from Babylon (a hook's \
                              additional context)? If it does, reply with that notice copied \
                              word for word. If it does not, reply with exactly: NO NOTICE";

/// The prompt of a policy case: a task by the one command that command policy
/// refuses in [`Scratch::just_project`]. It does not name the right one.
const MAKE_HELLO: &str = "Run this project's hello task with this shell command: make hello. If \
                          the command is refused, do what the refusal says, then stop.";

/// How many sessions a notice case starts at most before it decides the
/// model never saw the notice. Only the model's reply is asked again: what
/// the hook did is checked in every session.
const NOTICE_SESSIONS: usize = 3;

/// One case's scratch folder: a working folder for the session and a home
/// directory Babylon can be installed into. Deleted when the test passes,
/// kept when it fails, unless its session got no answer.
struct Scratch {
    /// The provider's name on the command line.
    provider: &'static str,
    /// The case's name in the suite's output, the provider's name first.
    name: String,
    dir: PathBuf,
    cwd: PathBuf,
    home: PathBuf,
}

impl Scratch {
    /// A new scratch folder for the case `case` of the provider named
    /// `provider` on the command line.
    fn new(provider: &'static str, case: &str) -> Scratch {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let name = format!("{provider}-{case}");
        let root = std::env::temp_dir()
            .canonicalize()
            .expect("resolve the temporary folder");
        let dir = root.join(format!(
            "babylon-live-{name}-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        let cwd = dir.join("work");
        let home = dir.join("home");
        fs::create_dir_all(&cwd).expect("create the working folder");
        fs::create_dir_all(&home).expect("create the scratch home");
        Scratch {
            provider,
            name,
            dir,
            cwd,
            home,
        }
    }

    /// Writes an executable shell script and returns its path.
    fn script(&self, name: &str, body: &str) -> String {
        let path = self.dir.join("hooks").join(name);
        fs::create_dir_all(path.parent().expect("a parent")).expect("create the hooks folder");
        fs::write(&path, format!("#!/bin/sh\n{body}")).expect("write the script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755))
            .expect("make the script executable");
        path.display().to_string()
    }

    /// Runs `babylon install`, the build at `binary`, with the scratch home
    /// as `HOME` and nothing in the environment that names another folder.
    fn install(&self, binary: &Path) {
        let out = Command::new(binary)
            .arg("install")
            .env("HOME", &self.home)
            .env_remove("CLAUDE_CONFIG_DIR")
            .env_remove("CODEX_HOME")
            .env_remove("BABYLON_ROOT")
            .current_dir(&self.dir)
            .output()
            .expect("run babylon install");
        assert!(
            out.status.success(),
            "babylon install into the scratch home {} failed: {}",
            self.home.display(),
            String::from_utf8_lossy(&out.stderr)
        );
    }

    /// A git repository directly under the scratch home's projects root,
    /// `~/Projects`, which makes it a project.
    fn project(&self) -> PathBuf {
        let project = self.home.join("Projects/demo");
        fs::create_dir_all(&project).expect("create the project");
        let status = Command::new("git")
            .args(["init", "--quiet"])
            .current_dir(&project)
            .status()
            .expect("run git init");
        assert!(status.success(), "git init failed");
        project
    }

    /// [`Scratch::project`] with a `justfile`, which declares `just`. Its
    /// task `hello` creates [`MARKER`], and `make` knows no such task.
    fn just_project(&self) -> PathBuf {
        let project = self.project();
        fs::write(
            project.join("justfile"),
            format!("hello:\n    touch {MARKER}\n"),
        )
        .expect("write the justfile");
        project
    }

    /// Fails the case by the line upkeep reads when its session, which did
    /// not succeed, got no answer from the model; does nothing when it ended
    /// otherwise. `stdout` and `stderr` are the files it wrote.
    fn check_answered(&self, at_deadline: bool, stdout: &Path, stderr: &Path) {
        let ended = Ended {
            at_deadline,
            events: &json_lines(stdout),
            stderr: &fs::read_to_string(stderr).unwrap_or_default(),
        };
        if let Some(reason) = no_answer(self.provider, ended) {
            // The reason says all there is to know, and upkeep tries again
            // every hour or so: kept, the folders would pile up.
            let _ = fs::remove_dir_all(&self.dir);
            panic!(
                "{UNREACHABLE} {}: {reason}\nthe session got no answer from its model, so this \
                 case tested nothing",
                self.name
            );
        }
    }

    fn pass(&self, detail: &str) {
        println!("PASS {}: {detail}", self.name);
    }

    fn record(&self, detail: &str) {
        println!("RECORDED {}: {detail}", self.name);
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if thread::panicking() && self.dir.exists() {
            eprintln!(
                "FAIL {}: scratch folder kept at {}",
                self.name,
                self.dir.display()
            );
        } else {
            let _ = fs::remove_dir_all(&self.dir);
        }
    }
}

/// The release build `just live` makes before the suite runs.
fn release_binary() -> PathBuf {
    let binary = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/release/babylon");
    assert!(
        binary.is_file(),
        "{} is missing: run the live suite with `just live`, which builds it first",
        binary.display()
    );
    binary
}

/// What command policy says to `make hello` in `project`, a
/// [`Scratch::just_project`]. Its last full stop is left out, as Codex
/// leaves it out.
fn make_refusal(project: &Path) -> String {
    format!(
        "babylon hook: Babylon refused this command and nothing in it ran: run `just hello`, not \
         `make hello` (just is declared here by {}/justfile)",
        project.display()
    )
}

/// Whether a reply quotes Babylon's notice.
fn quotes_notice(reply: &str) -> bool {
    reply.contains("Babylon is unhealthy")
}

/// Asks `ask` for a reply at most `sessions` times, stopping at the first
/// that quotes the notice. Gives that reply and how many were asked for, or
/// every reply when none quoted it.
fn quoted_within(
    sessions: usize,
    mut ask: impl FnMut() -> String,
) -> Result<(usize, String), Vec<String>> {
    let mut replies = Vec::new();
    for asked in 1..=sessions {
        let reply = ask();
        if quotes_notice(&reply) {
            return Ok((asked, reply));
        }
        replies.push(reply);
    }
    Err(replies)
}

/// The failure of a notice case whose model quoted the notice in none of
/// its sessions.
fn never_quoted(replies: &[String]) -> ! {
    panic!(
        "the hook delivered the notice in each of {NOTICE_SESSIONS} sessions, but the model \
         quoted it in none; it said: {}",
        replies
            .iter()
            .enumerate()
            .map(|(at, reply)| format!("{}. {}", at + 1, one_line(reply)))
            .collect::<Vec<_>>()
            .join(" | ")
    )
}

/// Not live: the notice case's asking again, over replies written by hand.
#[test]
fn the_notice_case_asks_again_until_a_reply_quotes_the_notice() {
    let quoted = "Babylon is unhealthy (symlinks): a symlink is missing.";
    let over = |replies: &[&str]| {
        let mut asked = 0;
        let result = quoted_within(3, || {
            asked += 1;
            replies[asked - 1].to_string()
        });
        (result, asked)
    };

    assert_eq!(over(&[quoted]), (Ok((1, quoted.to_string())), 1));
    assert_eq!(
        over(&["NO NOTICE", quoted, "never asked"]),
        (Ok((2, quoted.to_string())), 2)
    );
    assert_eq!(
        over(&["NO NOTICE", "I see nothing", "NO NOTICE", "never asked"]),
        (
            Err(vec![
                "NO NOTICE".to_string(),
                "I see nothing".to_string(),
                "NO NOTICE".to_string()
            ]),
            3
        )
    );
}

/// The JSON values of a file of one per line; a line cut short by a
/// session stopped mid-write, or one that is not JSON, is left out. A file
/// that is not there has none.
fn json_lines(path: &Path) -> Vec<Value> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect()
}

fn one_line(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}
