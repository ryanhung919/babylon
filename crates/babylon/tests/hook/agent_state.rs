//! What Babylon remembers about each agent (ADR 0006, 0007): ordered hook
//! payloads replayed through each adapter, and what `babylon why` then says
//! the agent holds. The state files' contents are never read here, only
//! damaged.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime};

use serde_json::{Value, json};

use super::installed;
use super::support::mode::Mode;
use super::support::{Home, Outcome};

const PROVIDERS: [&str; 2] = ["claude", "codex"];
const PROJECT: &str = "Projects/dragunov";
const SESSIONS: &str = ".local/state/babylon/agents/sessions";
const LOCKS: &str = ".local/state/babylon/agents/locks";
const HOUR: Duration = Duration::from_secs(60 * 60);
const DAY: Duration = Duration::from_secs(24 * 60 * 60);

/// An installed home with both providers, whose project has a chain at its
/// top and one more version under `api/`.
pub fn home() -> Home {
    let (home, _) = installed();
    home.folder(".codex");
    for folder in ["", "api/"] {
        home.write(&format!("{PROJECT}/{folder}AGENTS.md"), "Rules.\n");
        home.write(&format!("{PROJECT}/{folder}CLAUDE.md"), "Rules.\n");
    }
    home
}

/// Runs the installed hook of `provider` with `event`, from session
/// `session` in `cwd`, with `more` fields. It must exit 0, and say nothing
/// but a session start's notice, which this home's settings can earn.
#[track_caller]
fn send(home: &Home, provider: &str, event: &str, session: &str, cwd: &Path, more: Value) {
    let out = sent(home, provider, event, session, cwd, more);
    assert_eq!(out.code, Some(0), "{event}: {}", out.stderr);
    if event != "SessionStart" {
        assert_eq!(out.stdout, "", "{event}");
    }
}

pub fn sent(
    home: &Home,
    provider: &str,
    event: &str,
    session: &str,
    cwd: &Path,
    more: Value,
) -> Outcome {
    let mut payload = json!({"hook_event_name": event, "session_id": session, "cwd": cwd});
    for (key, value) in more.as_object().expect("an object") {
        payload[key] = value.clone();
    }
    home.installed_babylon(["hook", provider])
        .stdin(payload.to_string())
        .run()
}

pub fn start(home: &Home, provider: &str, session: &str, source: &str) {
    let source = json!({"source": source});
    send(
        home,
        provider,
        "SessionStart",
        session,
        &home.join(PROJECT),
        source,
    );
}

/// A tool call no instructions apply to, from `subagent` if any: it writes a
/// file outside every project, so all it can change is the agent's state.
fn tool(home: &Home, provider: &str, session: &str, cwd: &Path, subagent: Option<&str>) {
    let file = home.join("Elsewhere/unrelated/a.txt");
    let mut call = if provider == "claude" {
        json!({"tool_name": "Write", "tool_input": {"file_path": file, "content": ""}})
    } else {
        let file = file.display();
        let patch = format!("*** Begin Patch\n*** Add File: {file}\n+x\n*** End Patch");
        json!({"tool_name": "apply_patch", "tool_input": {"command": patch}})
    };
    if let Some(id) = subagent {
        call["agent_id"] = json!(id);
    }
    send(home, provider, "PreToolUse", session, cwd, call);
}

/// The agent's epoch, `null` with no state, and each version of the chain
/// for `api/` with how the agent stands to it.
pub fn holds(home: &Home, provider: &str, session: &str, subagent: Option<&str>) -> Value {
    let target = home.join(&format!("{PROJECT}/api"));
    let mut args = vec!["why", target.to_str().expect("UTF-8"), "--json"];
    args.extend(["--provider", provider, "--session", session]);
    args.extend(subagent.iter().flat_map(|id| ["--agent", id]));
    let out = home.installed_babylon(args).run();
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    let agent = &serde_json::from_str::<Value>(&out.stdout).expect("JSON")["agent"];
    let versions: Vec<Value> = agent["versions"]
        .as_array()
        .expect("versions")
        .iter()
        .map(|version| json!([version["path"], version["holding"]]))
        .collect();
    json!([agent["epoch"], versions])
}

/// [`holds`] for an agent in `epoch` that stands to the top version as `top`.
fn standing(provider: &str, epoch: Value, top: &str) -> Value {
    let name = if provider == "claude" {
        "CLAUDE.md"
    } else {
        "AGENTS.md"
    };
    json!([epoch, [[name, top], [format!("api/{name}"), "not_held"]]])
}

/// Takes every lock of the agents' state, as another process would, and
/// holds them for as long as the returned files live.
pub fn every_lock(home: &Home) -> Vec<fs::File> {
    let locks: Vec<_> = fs::read_dir(home.join(LOCKS))
        .expect("the locks")
        .map(|lock| fs::File::open(lock.expect("a lock").path()).expect("open it"))
        .collect();
    assert!(!locks.is_empty(), "there is no lock to take");
    for lock in &locks {
        lock.lock().expect("hold it");
    }
    locks
}

fn session_folder(home: &Home, provider: &str, session: &str) -> PathBuf {
    home.join(&format!("{SESSIONS}/{provider}/{session}"))
}

fn state_file(home: &Home, provider: &str, session: &str) -> PathBuf {
    session_folder(home, provider, session).join("main.json")
}

/// Sets when everything of `session` was last modified, `age` ago.
fn make_old(home: &Home, provider: &str, session: &str, age: Duration) {
    let folder = session_folder(home, provider, session);
    let files = fs::read_dir(&folder).expect("the session").flatten();
    for path in files.map(|entry| entry.path()).chain([folder.clone()]) {
        fs::File::open(path)
            .and_then(|file| file.set_modified(SystemTime::now() - age))
            .expect("set the time");
    }
}

#[test]
fn a_session_start_credits_the_chain_of_its_working_directory_at_its_content() {
    let home = home();
    for provider in PROVIDERS {
        assert_eq!(
            holds(&home, provider, "s", None),
            standing(provider, Value::Null, "not_held")
        );
        start(&home, provider, "s", "startup");
        assert_eq!(
            holds(&home, provider, "s", None),
            standing(provider, json!(1), "native_held")
        );
        // Another session, and the other provider's of the same id, are
        // other agents.
        assert_eq!(
            holds(&home, provider, "other", None),
            standing(provider, Value::Null, "not_held")
        );
        start(&home, provider, "s", "startup");
        assert_eq!(
            holds(&home, provider, "s", None),
            standing(provider, json!(2), "native_held")
        );
    }
    for name in ["CLAUDE.md", "AGENTS.md"] {
        home.write(&format!("{PROJECT}/{name}"), "Changed.\n");
    }
    for provider in PROVIDERS {
        assert_eq!(
            holds(&home, provider, "s", None),
            standing(provider, json!(2), "not_held"),
            "a file edited since is another version"
        );
    }
}

/// The text form, once: the JSON form is what the other tests read.
#[test]
fn why_says_in_text_what_an_agent_holds() {
    let home = home();
    start(&home, "claude", "s", "startup");
    let target = home.join(&format!("{PROJECT}/api"));
    let target = target.to_str().expect("UTF-8");
    let out = home
        .installed_babylon(["why", target, "--provider", "claude", "--session", "s"])
        .run();
    assert!(
        out.stdout.ends_with(
            "\nclaude session s, main agent: epoch 1\n  1. native-held  CLAUDE.md\n  \
             2. not held  api/CLAUDE.md\n"
        ),
        "{}",
        out.stdout
    );
    for (args, problem) in [
        (vec!["--provider", "claude"], "together"),
        (vec!["--session", "s"], "together"),
        (vec!["--agent", "a"], "together"),
        (vec!["--provider", "no", "--session", "s"], "no provider"),
        (
            vec!["--provider", "claude", "--session", "../s"],
            "cannot be used",
        ),
        (vec!["--provider"], "needs a value"),
    ] {
        let out = home
            .installed_babylon([&["why", target], &args[..]].concat())
            .run();
        assert_eq!(out.code, Some(2), "{args:?}");
        assert!(out.stderr.contains(problem), "{args:?}: {}", out.stderr);
    }
}

/// Every start whose credit no declaration covers yet ends the credit of the
/// epoch before it.
#[test]
fn any_other_start_credits_nothing_and_drops_what_was_held() {
    let home = home();
    for provider in PROVIDERS {
        for source in ["clear", "resume", "fork", "compact", "unheard-of"] {
            let session = format!("s-{source}");
            start(&home, provider, &session, "startup");
            start(&home, provider, &session, source);
            assert_eq!(
                holds(&home, provider, &session, None),
                standing(provider, json!(2), "not_held"),
                "{source}"
            );
        }
        // Also where the new epoch keeps no state: outside every project,
        // and while Babylon's own installation cannot be read.
        for broken in [false, true] {
            start(&home, provider, "gone", "startup");
            let cwd = home.join(if broken {
                PROJECT
            } else {
                "Elsewhere/unrelated"
            });
            let record = home.join(super::support::INSTALL_RECORD);
            let text = fs::read(&record).expect("the record");
            if broken {
                fs::remove_file(&record).expect("remove the record");
            }
            sent(
                &home,
                provider,
                "SessionStart",
                "gone",
                &cwd,
                json!({"source": "clear"}),
            );
            fs::write(&record, text).expect("restore the record");
            assert_eq!(
                holds(&home, provider, "gone", None),
                standing(provider, Value::Null, "not_held"),
                "broken: {broken}"
            );
        }
    }
}

/// Runs a start of session `s` whose record fails, in `cwd`: it must let the
/// session start and say what failed.
#[track_caller]
fn unrecorded_start(home: &Home, provider: &str, source: &str, cwd: &str, why: &str) {
    let source = json!({"source": source});
    let cwd = home.join(cwd);
    let out = sent(home, provider, "SessionStart", "s", &cwd, source);
    assert_eq!(out.code, Some(0), "{}", out.stderr);
    for said in ["Babylon cannot record what this agent's context holds", why] {
        assert!(out.stdout.contains(said), "{said}: {:?}", out.stdout);
    }
}

/// Another process has every lock, so no start can write a state. The epoch
/// before it is over all the same.
#[test]
fn a_start_that_cannot_take_the_lock_ends_the_epoch_before_it() {
    let home = home();
    for provider in PROVIDERS {
        for source in ["compact", "clear"] {
            start(&home, provider, "s", "startup");
            assert_eq!(holds(&home, provider, "s", None)[1][0][1], "native_held");
            let locks = every_lock(&home);
            unrecorded_start(&home, provider, source, PROJECT, "holds the lock");
            let nothing = standing(provider, Value::Null, "not_held");
            assert_eq!(holds(&home, provider, "s", None), nothing, "{source}");
            drop(locks);
            assert_eq!(holds(&home, provider, "s", None), nothing, "{source}");
            tool(&home, provider, "s", &home.join(PROJECT), None);
            assert_eq!(
                holds(&home, provider, "s", None)[1][0][1],
                "not_held",
                "{source}"
            );
        }
    }
}

/// The session's folder cannot be written. While its mark still can, a start
/// ends the epoch before it for good. When that cannot be written either,
/// nothing is trusted for as long as it lasts. The start says so, wherever
/// it is.
#[test]
fn a_start_that_cannot_write_says_so_and_no_credit_is_trusted() {
    let home = home();
    for provider in PROVIDERS {
        for (mark_mode, cwds) in [
            (0o600, &[PROJECT][..]),
            (0o400, &[PROJECT, "Elsewhere/unrelated"]),
        ] {
            start(&home, provider, "s", "startup");
            assert_eq!(holds(&home, provider, "s", None)[1][0][1], "native_held");
            let folder = format!("{SESSIONS}/{provider}/s");
            let mark = format!("{folder}/main.epoch");
            home.set_mode(&mark, mark_mode);
            let session_folder = home.join(&folder);
            let read_only = Mode::set(&session_folder, 0o500, 0o700);
            for cwd in cwds {
                unrecorded_start(&home, provider, "clear", cwd, "cannot ");
            }
            let nothing = standing(provider, Value::Null, "not_held");
            assert_eq!(holds(&home, provider, "s", None), nothing, "{mark_mode:o}");
            drop(read_only);
            if mark_mode == 0o600 {
                assert_eq!(holds(&home, provider, "s", None), nothing);
            }
            home.set_mode(&mark, 0o600);
        }
    }
}

/// A subagent shares its session's id. It gets state at its first tool
/// call, or when it starts, and holds nothing of its parent's. One whose id
/// is `main` is still not the main agent.
#[test]
fn a_subagent_has_state_of_its_own_that_inherits_nothing() {
    let home = home();
    for provider in PROVIDERS {
        start(&home, provider, "s", "startup");
        tool(&home, provider, "s", &home.join(PROJECT), Some("main"));
        let started = json!({"agent_id": "b", "agent_type": "default"});
        send(
            &home,
            provider,
            "SubagentStart",
            "s",
            &home.join(PROJECT),
            started,
        );
        for id in ["main", "b"] {
            assert_eq!(
                holds(&home, provider, "s", Some(id)),
                standing(provider, json!(1), "not_held")
            );
        }
        // A subagent's start that does not say which is not the main agent's.
        send(
            &home,
            provider,
            "SubagentStart",
            "s",
            &home.join(PROJECT),
            json!({}),
        );
        assert_eq!(
            holds(&home, provider, "s", None),
            standing(provider, json!(1), "native_held")
        );
    }
}

/// Codex holds a chain over its 32 KiB budget only in part, and a rule that
/// names paths is loaded when one is touched, even where its pattern matches
/// the working directory.
#[test]
fn a_version_not_held_whole_at_the_start_is_not_credited() {
    let home = home();
    home.write(&format!("{PROJECT}/AGENTS.md"), &"x".repeat(33 * 1024));
    start(&home, "codex", "s", "startup");
    assert_eq!(
        holds(&home, "codex", "s", None),
        standing("codex", json!(1), "not_held")
    );

    home.write(&format!("{PROJECT}/.claude/rules/all.md"), "Unscoped.\n");
    let scoped = "---\npaths:\n  - \"**\"\n---\nScoped.\n";
    home.write(&format!("{PROJECT}/.claude/rules/scoped.md"), scoped);
    let api = home.join(&format!("{PROJECT}/api"));
    send(
        &home,
        "claude",
        "SessionStart",
        "s",
        &api,
        json!({"source": "startup"}),
    );
    assert_eq!(
        holds(&home, "claude", "s", None),
        json!([
            1,
            [
                ["CLAUDE.md", "native_held"],
                [".claude/rules/all.md", "native_held"],
                [".claude/rules/scoped.md", "not_held"],
                ["api/CLAUDE.md", "native_held"]
            ]
        ])
    );
}

#[test]
fn a_session_end_removes_its_state_and_no_other() {
    let home = home();
    for provider in PROVIDERS {
        for session in ["s", "t"] {
            start(&home, provider, session, "startup");
            tool(&home, provider, session, &home.join(PROJECT), Some("a"));
        }
        // Wherever it ends, and a second time.
        for _ in 0..2 {
            let cwd = home.join("Elsewhere/unrelated");
            send(
                &home,
                provider,
                "SessionEnd",
                "s",
                &cwd,
                json!({"reason": "other"}),
            );
        }
        for agent in [None, Some("a")] {
            assert_eq!(
                holds(&home, provider, "s", agent),
                standing(provider, Value::Null, "not_held")
            );
        }
        assert_eq!(
            holds(&home, provider, "t", None),
            standing(provider, json!(1), "native_held")
        );
    }
}

/// Damaged state of any shape holds nothing, blocks nothing, and is
/// replaced by the agent's next tool call.
#[test]
fn state_that_cannot_be_trusted_is_discarded_and_replaced() {
    let home = home();
    for provider in PROVIDERS {
        start(&home, provider, "s", "startup");
        let file = state_file(&home, provider, "s");
        let whole = fs::read_to_string(&file).expect("the state");
        // A valid state of another agent, as on a volume that ignores case.
        let anothers = whole.replace(r#""session":"s""#, r#""session":"S""#);
        assert_ne!(anothers, whole);
        for damaged in [
            "",
            "{",
            "[]",
            "\u{0}\u{0}",
            &whole[..whole.len() / 2],
            &whole.replace(r#""schema":3"#, r#""schema":2"#),
            &whole.replace(r#""installation":""#, r#""installation":"x"#),
            &anothers,
            &"[".repeat(100_000),
            &" ".repeat(2 << 20),
        ] {
            fs::write(&file, damaged).expect("damage it");
            let case = damaged.get(..damaged.len().min(40)).unwrap_or_default();
            assert_eq!(
                holds(&home, provider, "s", None),
                standing(provider, Value::Null, "not_held"),
                "{case}"
            );
            tool(&home, provider, "s", &home.join(PROJECT), None);
            assert_eq!(
                holds(&home, provider, "s", None),
                standing(provider, json!(1), "not_held"),
                "{case}"
            );
        }
        // Something that is no file at all.
        for make in ["mkdir", "mkfifo"] {
            fs::remove_file(&file).expect("remove it");
            let made = Command::new(make).arg(&file).status().expect("run it");
            assert!(made.success());
            tool(&home, provider, "s", &home.join(PROJECT), None);
            assert_eq!(
                holds(&home, provider, "s", None),
                standing(provider, json!(1), "not_held"),
                "{make}"
            );
        }
    }
}

/// No problem with the state changes an answer: here the state folder is a
/// file, so nothing can be kept.
#[test]
fn a_state_folder_that_cannot_be_used_stops_no_hook() {
    let home = home();
    home.write(".local/state/babylon/agents", "");
    for provider in PROVIDERS {
        start(&home, provider, "s", "startup");
        tool(&home, provider, "s", &home.join(PROJECT), None);
        send(
            &home,
            provider,
            "SessionEnd",
            "s",
            &home.join(PROJECT),
            json!({}),
        );
    }
}

/// A tool call that changes nothing leaves every file as it was, and one
/// outside every project makes none.
#[test]
fn a_tool_call_that_changes_nothing_writes_nothing() {
    let home = home();
    for provider in PROVIDERS {
        start(&home, provider, "s", "startup");
        let modified = || {
            [
                session_folder(&home, provider, "s"),
                state_file(&home, provider, "s"),
            ]
            .map(|path| {
                fs::metadata(path)
                    .and_then(|metadata| metadata.modified())
                    .expect("the time")
            })
        };
        make_old(&home, provider, "s", Duration::from_secs(3600));
        let (files, time) = (home.files(), modified());
        tool(&home, provider, "s", &home.join(PROJECT), None);
        tool(
            &home,
            provider,
            "new",
            &home.join("Elsewhere/unrelated"),
            None,
        );
        assert!(home.files() == files, "a file changed");
        assert_eq!(modified(), time);
    }
}

/// A session start removes sessions nobody was seen in for a month. One
/// seen since, in a project or not, keeps its state however old it is.
#[test]
fn a_session_start_prunes_stale_sessions_and_never_an_active_one() {
    let home = home();
    for provider in PROVIDERS {
        let used = [
            "active",
            "outside",
            "parent",
            "stateless",
            "unnamed",
            "blocked",
        ];
        for session in ["stale", "quiet"].iter().chain(&used) {
            start(&home, provider, session, "startup");
        }
        tool(&home, provider, "parent", &home.join(PROJECT), Some("a"));
        for session in ["stale"].iter().chain(&used) {
            make_old(&home, provider, session, 31 * DAY);
        }
        make_old(&home, provider, "quiet", 29 * DAY);
        let unrelated = home.join("Elsewhere/unrelated");
        tool(&home, provider, "active", &home.join(PROJECT), None);
        tool(&home, provider, "outside", &unrelated, None);
        tool(&home, provider, "parent", &home.join(PROJECT), Some("a"));
        // A subagent that has no state and gets none.
        tool(&home, provider, "stateless", &unrelated, Some("a"));
        // A subagent's start that does not say which.
        let (event, nobody) = ("SubagentStart", json!({}));
        send(&home, provider, event, "unnamed", &unrelated, nobody);
        // A tool call Babylon blocks because its own installation is broken.
        let record = home.join(super::support::INSTALL_RECORD);
        let text = fs::read(&record).expect("the record");
        fs::remove_file(&record).expect("remove the record");
        let call = json!({"tool_name": "mcp__s__t", "tool_input": {}});
        let out = sent(&home, provider, "PreToolUse", "blocked", &unrelated, call);
        assert_eq!(out.code, Some(2));
        fs::write(&record, text).expect("restore the record");

        start(&home, provider, "s", "startup");
        assert_eq!(
            holds(&home, provider, "stale", None),
            standing(provider, Value::Null, "not_held")
        );
        for session in ["quiet", "s"].iter().chain(&used) {
            assert_eq!(
                holds(&home, provider, session, None),
                standing(provider, json!(1), "native_held"),
                "{session}"
            );
        }
    }
}

/// A session used all day is recorded as seen once, by whichever agent's
/// hook runs first.
#[test]
fn a_session_is_recorded_as_seen_at_most_once_a_day() {
    let home = home();
    for provider in PROVIDERS {
        start(&home, provider, "s", "startup");
        make_old(&home, provider, "s", 25 * HOUR);
        let folder = session_folder(&home, provider, "s");
        let seen = || {
            fs::metadata(&folder)
                .and_then(|metadata| metadata.modified())
                .expect("the time")
        };
        let before = seen();
        let unrelated = home.join("Elsewhere/unrelated");
        tool(&home, provider, "s", &unrelated, Some("a"));
        let after = seen();
        assert!(after > before + 24 * HOUR, "{before:?} {after:?}");
        tool(&home, provider, "s", &unrelated, Some("b"));
        tool(&home, provider, "s", &unrelated, None);
        assert_eq!(seen(), after);
    }
}

/// Agents of one session whose first tool calls come at once each get
/// their own state, and the main agent keeps its credit.
#[test]
fn agents_of_one_session_racing_each_keep_their_own_state() {
    let home = home();
    for provider in PROVIDERS {
        start(&home, provider, "s", "startup");
        let ids = ["a", "b", "c", "d", "e", "f", "g", "h"];
        std::thread::scope(|scope| {
            for id in ids {
                let home = &home;
                for _ in 0..2 {
                    scope.spawn(move || {
                        tool(home, provider, "s", &home.join(PROJECT), Some(id));
                    });
                }
            }
        });
        for id in ids {
            assert_eq!(
                holds(&home, provider, "s", Some(id)),
                standing(provider, json!(1), "not_held"),
                "{id}"
            );
        }
        assert_eq!(
            holds(&home, provider, "s", None),
            standing(provider, json!(1), "native_held")
        );
    }
}
