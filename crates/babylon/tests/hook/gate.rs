//! The gate (ADR 0001, 0002): each scenario written once and replayed
//! through every adapter. How providers differ is data in [`ADAPTERS`].

use std::io::{Read, Write};
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Stdio};
use std::time::Duration;

use serde_json::{Value, json};

use super::agent_state::{every_lock, holds, home, sent, start};
use super::support::mode::Mode;
use super::support::{Home, INSTALL_RECORD, Outcome, REGISTRY};

pub struct Adapter {
    pub name: &'static str,
    /// The name of the file its instruction versions come from.
    pub file: &'static str,
    pub boundary: &'static str,
    /// Whether it has structured read and search tools.
    pub reads: bool,
    /// Whether its instruction files can import others.
    pub imports: bool,
    /// Whether the limit of 10,000 on attached text counts bytes, and not
    /// characters.
    pub counts_bytes: bool,
}

pub const ADAPTERS: [Adapter; 2] = [
    Adapter {
        name: "claude",
        file: "CLAUDE.md",
        boundary: "PostToolBatch",
        reads: true,
        imports: true,
        counts_bytes: false,
    },
    Adapter {
        name: "codex",
        file: "AGENTS.md",
        boundary: "PreModelRequest",
        reads: false,
        imports: false,
        counts_bytes: true,
    },
];

pub const DRAGUNOV: &str = "Projects/dragunov";
pub const AGENTS: &str = ".local/state/babylon/agents";

/// One agent of session `s`, working from a folder outside every project.
pub struct Session<'a> {
    pub home: &'a Home,
    pub adapter: &'a Adapter,
    pub subagent: Option<&'a str>,
}

impl Session<'_> {
    fn event(&self, event: &str, mut more: Value) -> Outcome {
        if let Some(id) = self.subagent {
            more["agent_id"] = json!(id);
        }
        let cwd = self.home.join("Elsewhere/unrelated");
        sent(self.home, self.adapter.name, event, "s", &cwd, more)
    }

    pub fn write_call(&self, files: &[&str]) -> Value {
        let paths: Vec<_> = files.iter().map(|file| self.home.join(file)).collect();
        if self.adapter.name == "claude" {
            let input = json!({"file_path": paths[0], "content": ""});
            return json!({"tool_name": "Write", "tool_input": input});
        }
        let patch: String = paths
            .iter()
            .map(|path| format!("*** Add File: {}\n+x\n", path.display()))
            .collect();
        let command = format!("*** Begin Patch\n{patch}*** End Patch");
        json!({"tool_name": "apply_patch", "tool_input": {"command": command}})
    }

    pub fn write(&self, file: &str) -> Outcome {
        self.event("PreToolUse", self.write_call(&[file]))
    }

    fn read(&self, tool: &str, key: &str, path: &str) -> Outcome {
        let input = json!({key: self.home.join(path), "pattern": "x"});
        self.event(
            "PreToolUse",
            json!({"tool_name": tool, "tool_input": input}),
        )
    }

    fn shell(&self, command: &str) -> Outcome {
        let input = json!({"command": command});
        self.event(
            "PreToolUse",
            json!({"tool_name": "Bash", "tool_input": input}),
        )
    }

    #[track_caller]
    pub fn boundary(&self) {
        let out = self.event(self.adapter.boundary, json!({"kind": "sampling"}));
        silent(&out);
    }
}

#[track_caller]
pub fn silent(out: &Outcome) {
    let said = (out.code, out.stdout.as_str(), out.stderr.as_str());
    assert_eq!(said, (Some(0), "", ""));
}

#[track_caller]
pub fn refused(out: &Outcome, says: &[&str]) {
    assert_eq!((out.code, out.stdout.as_str()), (Some(2), ""));
    for text in says {
        assert!(out.stderr.contains(text), "{text}: {}", out.stderr);
    }
}

/// The text attached to the call `out` let run, which holds all of `says`.
#[track_caller]
pub fn attached(out: &Outcome, says: &[&str]) -> String {
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""));
    let answer: Value = serde_json::from_str(&out.stdout).expect("JSON");
    let text = answer["hookSpecificOutput"]["additionalContext"].as_str();
    let text = text.expect("text").to_string();
    for said in says {
        assert!(text.contains(said), "{said}: {text}");
    }
    text
}

pub const CHAIN: [&str; 3] = [
    "Rules.",
    "project `dragunov`",
    "retry it in your next response",
];
pub const UNPROVEN: &str = "has no proof yet that you have read them";

/// Runs `scenario` on every provider at once. A panic in any of them fails
/// the test and names its provider.
pub fn at_once(scenario: impl Fn(&Adapter) + Sync) {
    let failed: Vec<_> = std::thread::scope(|scope| {
        let runs = ADAPTERS.each_ref().map(|adapter| {
            let thread = std::thread::Builder::new().name(adapter.name.to_string());
            let run = thread.spawn_scoped(scope, || scenario(adapter));
            (adapter.name, run.expect("a thread"))
        });
        let failed = runs
            .into_iter()
            .filter_map(|(name, run)| run.join().err().map(|_| name));
        failed.collect()
    });
    assert!(failed.is_empty(), "it failed on {failed:?}");
}

/// As [`at_once`], one provider after the other: for a scenario that
/// measures time, or that fills the machine by itself.
pub fn in_turn(scenario: impl Fn(&Adapter)) {
    for adapter in &ADAPTERS {
        eprintln!("on {}", adapter.name);
        scenario(adapter);
    }
}

/// Runs `scenario` on every provider at once, each in a home of its own.
pub fn each(scenario: impl Fn(&Home, &Session) + Sync) {
    at_once(|adapter| on(adapter, &scenario));
}

fn on(adapter: &Adapter, scenario: impl Fn(&Home, &Session)) {
    let home = home();
    let agent = Session {
        home: &home,
        adapter,
        subagent: None,
    };
    scenario(&home, &agent);
}

/// A parallel sibling, a retry with no boundary and a response that ends
/// without one are refused with no second copy; after the boundary the
/// retry passes, and so does everything after it.
#[test]
fn a_first_write_is_refused_once_with_the_chain_and_passes_after_the_boundary() {
    each(|home, agent| {
        refused(&agent.write(&format!("{DRAGUNOV}/a.txt")), &CHAIN);
        for _ in 0..2 {
            let out = agent.write(&format!("{DRAGUNOV}/b.txt"));
            refused(&out, &[UNPROVEN, "ask the owner to run `babylon doctor`"]);
            assert!(!out.stderr.contains("Rules."), "{}", out.stderr);
            silent(&agent.event("Stop", json!({})));
        }
        // Even while Babylon's installation cannot be read.
        let record = std::fs::read(home.join(INSTALL_RECORD)).expect("the record");
        std::fs::remove_file(home.join(INSTALL_RECORD)).expect("remove it");
        agent.boundary();
        std::fs::write(home.join(INSTALL_RECORD), record).expect("restore it");
        for _ in 0..2 {
            silent(&agent.write(&format!("{DRAGUNOV}/a.txt")));
        }
        // A subagent has none of it.
        let subagent = Session {
            subagent: Some("a"),
            ..*agent
        };
        refused(&subagent.write(&format!("{DRAGUNOV}/a.txt")), &CHAIN);
        subagent.boundary();
        silent(&subagent.event("Stop", json!({})));
        silent(&subagent.write(&format!("{DRAGUNOV}/a.txt")));
    });
}

/// The nested file is held and is not sent again, so the new top file comes
/// after it: the text says that the nested one still counts over it.
#[test]
fn a_top_file_that_changes_comes_alone_and_says_what_it_replaces() {
    each(|home, agent| {
        let file = format!("{DRAGUNOV}/api/a.txt");
        home.write(
            &format!("{DRAGUNOV}/api/{}", agent.adapter.file),
            "Nested.\n",
        );
        refused(&agent.write(&file), &["Rules.", "Nested."]);
        agent.boundary();
        silent(&agent.write(&file));
        home.write(
            &format!("{DRAGUNOV}/{}", agent.adapter.file),
            "New rules.\n",
        );
        let out = agent.write(&file);
        refused(
            &out,
            &[
                "New rules.",
                "A file here replaces any earlier text of the same file there. In another \
                 worktree they apply too, unless you are given others. Where two files disagree, \
                 the one for the more specific folder counts, otherwise the later one.",
            ],
        );
        assert!(!out.stderr.contains("Nested."), "{}", out.stderr);
        agent.boundary();
        silent(&agent.write(&file));
    });
}

#[test]
fn a_first_read_or_search_gets_the_chain_and_the_next_is_silent() {
    each(|_, agent| {
        if !agent.adapter.reads {
            return;
        }
        let out = agent.read("Grep", "path", &format!("{DRAGUNOV}/api"));
        let text = attached(&out, &["--- CLAUDE.md ---"]);
        assert!(!text.contains("api/CLAUDE.md"), "{text}");
        silent(&agent.read("Glob", "path", DRAGUNOV));
        let out = agent.read("Read", "file_path", &format!("{DRAGUNOV}/api/a"));
        attached(&out, &["--- api/CLAUDE.md ---"]);
        silent(&agent.read("Read", "file_path", &format!("{DRAGUNOV}/api/a")));
        refused(&agent.write(&format!("{DRAGUNOV}/a.txt")), &[UNPROVEN]);
        agent.boundary();
        silent(&agent.write(&format!("{DRAGUNOV}/api/a.txt")));
    });
}

#[test]
fn a_session_started_inside_a_project_is_not_refused_and_others_stay_unloaded() {
    each(|home, agent| {
        home.write(&format!("SMU/x-men/{}", agent.adapter.file), "Nodal.\n");
        start(home, agent.adapter.name, "s", "startup");
        let out = agent.write(&format!("{DRAGUNOV}/a.txt"));
        silent(&out);
        silent(&agent.write("Elsewhere/unrelated/a.txt"));
        refused(&agent.write("SMU/x-men/a.txt"), &["Nodal.", "`nodal`"]);
    });
}

/// Nothing can be recorded: a write is refused with what to do, and any
/// other call runs, each time with one line that names the files and not
/// their text. One that touches no project is left alone.
#[test]
fn while_state_cannot_be_kept_a_write_is_refused_and_other_calls_name_the_files() {
    each(|home, agent| {
        home.write(AGENTS, "");
        let out = agent.write(&format!("{DRAGUNOV}/a.txt"));
        refused(&out, &["cannot record", "Retry it once", "ask the owner"]);
        let file = |folder: &str| home.join(&format!("{DRAGUNOV}/{folder}{}", agent.adapter.file));
        let files = format!("{}, {}", file("").display(), file("api/").display());
        let one_line = |out: &Outcome| {
            let text = attached(out, &["cannot record", "Read them yourself", &files]);
            assert!(!text.contains("Rules."), "{text}");
            assert_eq!(text.lines().count(), 1, "{text}");
        };
        for _ in 0..2 {
            one_line(&agent.shell(&format!("cat ~/{DRAGUNOV}/api/a")));
        }
        let path = home.join(&format!("{DRAGUNOV}/api/a"));
        let call = json!({"tool_name": "mcp__s__t", "tool_input": {"path": path}});
        one_line(&agent.event("PreToolUse", call));
        if agent.adapter.reads {
            one_line(&agent.read("Read", "file_path", &format!("{DRAGUNOV}/api/a")));
        }
        silent(&agent.event("PreToolUse", json!({"tool_name": "mcp__s__t"})));
    });
}

/// Siblings whose hooks run at once: one gives the chain, none passes, and
/// `babylon why` says it is emitted until a later response proves it.
#[test]
fn of_parallel_first_writes_one_gives_the_chain_and_none_passes() {
    let scenario = |home: &Home, agent: &Session| {
        let file = format!("{DRAGUNOV}/a.txt");
        let calls = std::thread::scope(|scope| {
            let calls: Vec<_> = (0..6).map(|_| scope.spawn(|| agent.write(&file))).collect();
            calls
                .into_iter()
                .map(|call| call.join().expect("a hook"))
                .collect::<Vec<_>>()
        });
        calls.iter().for_each(|out| refused(out, &["did not run"]));
        let gave = calls.iter().filter(|out| out.stderr.contains("Rules."));
        assert_eq!(gave.count(), 1);
        let top = || holds(home, agent.adapter.name, "s", None)[1][0][1].clone();
        assert_eq!(top(), "emitted");
        agent.boundary();
        assert_eq!(top(), "emitted");
        // The call is the proof, even where that cannot be recorded.
        let folder = format!("{AGENTS}/sessions/{}/s", agent.adapter.name);
        let at = home.join(&folder);
        let read_only = Mode::set(&at, 0o500, 0o700);
        silent(&agent.write(&file));
        drop(read_only);
        assert_eq!(top(), "emitted");
        silent(&agent.write(&file));
        assert_eq!(top(), "delivered");
    };
    in_turn(|adapter| on(adapter, scenario));
}

/// Another process has the locks, or the install record names another
/// release's installation: refused, and the chain comes once that is over.
#[test]
fn a_write_is_refused_while_the_state_is_locked_or_no_identity_is_trusted() {
    each(|home, agent| {
        let file = format!("{DRAGUNOV}/a.txt");
        let record = home.read(INSTALL_RECORD);
        let another = record.replace("0.1.0-", "0.1.1-");
        assert_ne!(another, record);
        home.write(INSTALL_RECORD, &another);
        refused(&agent.write(&file), &["cannot record", "install record"]);
        let command = format!("cat {}", home.join(&file).display());
        let out = agent.shell(&command);
        attached(&out, &["cannot record", "install record"]);
        home.write(INSTALL_RECORD, &record);

        silent(&agent.event("PreToolUse", json!({"tool_name": "mcp__s__t"})));
        start(home, agent.adapter.name, "s", "clear");
        let locks = every_lock(home);
        refused(&agent.write(&file), &["holds the lock", "Retry it once"]);
        let text = attached(&agent.shell(&command), &["holds the lock"]);
        assert!(!text.contains("Rules."), "{text}");
        drop(locks);
        refused(&agent.write(&file), &CHAIN);
    });
}

/// A boundary and a finished response are silent whatever is wrong, since a
/// provider acts on a block of them: with an emission waiting and the locks
/// held, the state not writable or damaged, or the registry invalid.
#[test]
fn a_boundary_and_a_finished_response_are_silent_whatever_is_wrong() {
    each(|home, agent| {
        let both = || {
            agent.boundary();
            silent(&agent.event("Stop", json!({})));
        };
        refused(&agent.write(&format!("{DRAGUNOV}/a.txt")), &CHAIN);
        let locks = every_lock(home);
        both();
        drop(locks);
        let folder = format!("{AGENTS}/sessions/{}/s", agent.adapter.name);
        let at = home.join(&folder);
        let read_only = Mode::set(&at, 0o500, 0o700);
        both();
        drop(read_only);
        home.write(&format!("Projects/babylon/{REGISTRY}"), "[[");
        both();
        home.write(&format!("{folder}/main.json"), "{\"schema\":3,");
        both();
        std::fs::remove_dir_all(home.join(AGENTS)).expect("remove the state");
        home.write(AGENTS, "");
        both();
    });
}

/// An import that is not delivered is named once, with why, before the
/// files (ADR 0007), on a refusal and on an attached chain. Where instruction files
/// import nothing, the same text is only text.
#[test]
fn an_import_that_is_not_delivered_is_named_with_the_reason() {
    each(|home, agent| {
        let file = agent.adapter.file;
        let rules = "Rules.\n@../outside.md\n@gone.md\n@gone.md\n@here.md\n";
        home.write(&format!("{DRAGUNOV}/{file}"), rules);
        home.write("Projects/outside.md", "Outside.\n");
        home.write(&format!("{DRAGUNOV}/here.md"), "Here.\n");
        let named = "otherwise the later one.\n\
                     Not delivered: the import `../outside.md` of CLAUDE.md (outside the worktree).\n\
                     Not delivered: the import `gone.md` of CLAUDE.md (not found).\n\n\
                     --- CLAUDE.md ---\nRules.";
        let out = agent.write(&format!("{DRAGUNOV}/a.txt"));
        refused(&out, &CHAIN);
        assert!(!out.stderr.contains("Outside."), "{}", out.stderr);
        if agent.adapter.imports {
            refused(&out, &[named, "--- here.md (imported by CLAUDE.md) ---"]);
        } else {
            assert!(!out.stderr.contains("Not delivered"), "{}", out.stderr);
        }
        let subagent = Session {
            subagent: Some("a"),
            ..*agent
        };
        let text = attached(&subagent.shell(&format!("cat ~/{DRAGUNOV}/a")), &["Rules."]);
        assert_eq!(text.contains(named), agent.adapter.imports, "{text}");
    });
}

/// The lines that name them count towards the limit: a chain that would fit
/// without them is too long with them, and is never cut.
#[test]
fn the_lines_that_name_undelivered_imports_count_towards_the_limit() {
    each(|home, agent| {
        if !agent.adapter.imports {
            return;
        }
        let file = format!("{DRAGUNOV}/{}", agent.adapter.file);
        // 100 lines of 60 characters, then the same as imports: each is
        // then named in a line of its own, past the limit of 10,000.
        let lines = |at: &str| -> String {
            (0..100)
                .map(|n| format!("{at}{n:0>58}\n"))
                .collect::<String>()
        };
        home.write(&file, &lines("x"));
        refused(
            &agent.write(&format!("{DRAGUNOV}/a.txt")),
            &["x000", CHAIN[1]],
        );
        home.write(&file, &lines("@"));
        let out = agent.write(&format!("{DRAGUNOV}/a.txt"));
        refused(&out, &["shorten or split", &file]);
        assert!(!out.stderr.contains("Not delivered"), "{}", out.stderr);
    });
}

/// A tool call whose input was written with an unescaped quote closes its
/// own payload, or ends early, with the name of an event that is answered in
/// silence, in any spelling of the key. It is still a tool call, so it
/// blocks.
#[test]
fn a_tool_call_whose_input_forges_a_silent_events_name_is_blocked() {
    each(|home, agent| {
        let real = format!(
            r#""cwd": "{}", "hook_event_name": "PreToolUse", "tool_name": "Write"}}"#,
            home.join(DRAGUNOV).display()
        );
        for event in [agent.adapter.boundary, "Stop"] {
            for forged in [
                format!(r#""hook_event_name": "{event}"}}, "#),
                format!(r#""hook_event_name": "{event}", "x": {{"a": "", "#),
                format!(r#""\u0068ook\u005Fevent_name": "{event}", "x": {{"a": "", "#),
            ] {
                let out = home
                    .babylon(["hook", agent.adapter.name])
                    .stdin(format!(
                        r#"{{"session_id": "s", "tool_input": "", {forged}{real}"#
                    ))
                    .run_within(super::DEADLINE);
                refused(&out, &["cannot read the hook payload"]);
            }
        }
    });
}

/// Too long for one message, a chain is never cut, nor counted as given.
#[test]
fn a_chain_over_the_limit_is_named_and_never_cut() {
    each(|home, agent| {
        let file = format!("{DRAGUNOV}/{}", agent.adapter.file);
        home.write(&file, &"x".repeat(12_000));
        for _ in 0..2 {
            let out = agent.write(&format!("{DRAGUNOV}/a.txt"));
            refused(&out, &["shorten or split", &file]);
            assert!(!out.stderr.contains("xxx"));
            agent.boundary();
        }
        let named = |out: &Outcome| {
            let text = attached(out, &["Read them yourself", &file]);
            assert!(!text.contains("xxx"), "{text}");
        };
        for _ in 0..2 {
            named(&agent.shell(&format!("ls ~/{DRAGUNOV}")));
            agent.boundary();
        }
        if agent.adapter.reads {
            named(&agent.read("Read", "file_path", &format!("{DRAGUNOV}/a")));
        }
        // A patch that names two projects gets each chain that fits.
        if !agent.adapter.reads {
            home.write("SMU/x-men/AGENTS.md", "Nodal.\n");
            let both = [format!("{DRAGUNOV}/a"), "SMU/x-men/a".to_string()];
            let call = agent.write_call(&[&both[0], &both[1]]);
            refused(&agent.event("PreToolUse", call), &["Nodal."]);
        }
    });
}

/// Gives two projects rules of these texts, and returns a command that names
/// both.
fn two_projects(home: &Home, agent: &Session, dragunov: &str, nodal: &str) -> String {
    let file = agent.adapter.file;
    home.write(&format!("{DRAGUNOV}/{file}"), dragunov);
    home.write(&format!("SMU/x-men/{file}"), nodal);
    format!("diff ~/{DRAGUNOV}/a ~/SMU/x-men/b")
}

/// A command names two projects whose chains do not fit in one message. It
/// runs with the one that fits and the files of the other, whose chain comes
/// with the next call there, where it fits alone.
#[test]
fn a_command_gets_the_chain_that_fits_and_the_files_of_the_other() {
    each(|home, agent| {
        let command = two_projects(home, agent, &"d".repeat(6_000), &"n".repeat(6_000));
        let nodal = format!("SMU/x-men/{}", agent.adapter.file);
        let out = agent.shell(&command);
        let text = attached(&out, &["ddd", "Read them yourself", &nodal]);
        assert!(!text.contains("nnn"), "{text}");
        attached(&agent.shell("ls ~/SMU/x-men"), &["nnn"]);
        agent.boundary();
        silent(&agent.write("SMU/x-men/a.txt"));
        silent(&agent.write(&format!("{DRAGUNOV}/a.txt")));
    });
}

/// The other project's files are named for as long as the message, up to
/// their names, is 8,900 long: the 1,100 left hold the longest path macOS
/// takes. For each length near that the first chain is whole and the message
/// within the limit.
#[test]
fn the_files_of_the_other_chain_are_named_while_the_longest_path_fits() {
    each(|home, agent| {
        let nodal = format!("SMU/x-men/{}", agent.adapter.file);
        let given = |length: usize| {
            let rules = "D".repeat(length);
            let command = two_projects(home, agent, &rules, &"N".repeat(12_000));
            let text = attached(&agent.shell(&command), &[&rules]);
            assert!(!text.contains("NNN"), "{length}: {text}");
            assert!(text.len() <= 10_000, "{length}: {}", text.len());
            text
        };
        let text = given(6_000);
        let (before_names, _) = text.split_once(" The files:").expect("the files");
        let around = before_names.len() + " The files:".len() - 6_000;
        let last = 8_900 - around;
        for length in (7_600..9_400).step_by(100).chain([last, last + 1]) {
            let named = given(length).contains(&nodal);
            assert_eq!(named, length <= last, "{length}, the last is {last}");
        }
    });
}

/// Each chain fits alone, and neither beside the other's file names.
#[test]
fn of_two_chains_that_each_fill_a_message_the_second_comes_with_the_next_call() {
    each(|home, agent| {
        let command = two_projects(home, agent, &"e".repeat(8_800), &"m".repeat(8_800));
        attached(&agent.shell(&command), &["eee", "A later call gives them"]);
        attached(&agent.shell(&command), &["mmm"]);
        silent(&agent.shell(&command));
    });
}

/// 6,000 characters of two bytes each fit where the limit of attached text
/// counts characters, and not where it counts bytes.
#[test]
fn an_attached_chain_is_measured_as_the_provider_measures_it() {
    each(|home, agent| {
        let file = format!("{DRAGUNOV}/{}", agent.adapter.file);
        home.write(&file, &"\u{e9}".repeat(6_000));
        let out = agent.shell(&format!("ls ~/{DRAGUNOV}"));
        let text = attached(&out, &[]);
        let whole = text.contains(&"\u{e9}".repeat(6_000));
        assert_eq!(whole, !agent.adapter.counts_bytes, "{text}");
        assert_eq!(text.contains("Read them yourself"), !whole, "{text}");
    });
}

/// Starts a first write whose standard error is `stderr`.
fn first_write_to(home: &Home, agent: &Session, stderr: impl Into<Stdio>) -> Child {
    let mut payload = agent.write_call(&[&format!("{DRAGUNOV}/a.txt")]);
    payload["hook_event_name"] = json!("PreToolUse");
    payload["session_id"] = json!("s");
    payload["cwd"] = json!("/");
    home.installed_babylon(["hook", agent.adapter.name])
        .stdin(payload.to_string())
        .stderr(stderr)
        .spawn()
}

/// Makes the refusal of a first write longer than the 8 KiB macOS keeps of
/// what was written to a socket and not yet read.
fn give_long_rules(home: &Home, agent: &Session) {
    let rules = format!("Rules.\n{}", "x".repeat(8_300));
    home.write(&format!("{DRAGUNOV}/{}", agent.adapter.file), &rules);
}

/// A first write whose hook is stopped in the middle of its long refusal,
/// with the agent's lock held: it has begun to write, and nobody reads on.
fn stopped_while_writing(home: &Home, agent: &Session) -> (Child, UnixStream) {
    let (mut reader, writer) = UnixStream::pair().expect("a pair of sockets");
    let deadline = Some(super::DEADLINE);
    reader.set_read_timeout(deadline).expect("set it");
    let hook = first_write_to(home, agent, OwnedFd::from(writer));
    reader.read_exact(&mut [0]).expect("the refusal begins");
    assert!(agent_lock_held(&home.join(&format!("{AGENTS}/locks"))));
    (hook, reader)
}

/// Killed there, the model saw nothing, so nothing is recorded and the next
/// write gets the whole chain.
#[test]
fn a_hook_killed_before_its_answer_is_whole_records_nothing() {
    each(|home, agent| {
        give_long_rules(home, agent);
        let (mut hook, _reader) = stopped_while_writing(home, agent);
        hook.kill().expect("kill it");
        let status = hook.wait().expect("it ends");
        assert_eq!(status.code(), None, "it ended before the kill");
        agent.boundary();
        refused(&agent.write(&format!("{DRAGUNOV}/a.txt")), &CHAIN);
    });
}

/// An answer written so late that the provider may have given up on the
/// hook is not recorded either, nor is one nobody can read, which still
/// refuses the write.
#[test]
fn an_answer_that_came_too_late_or_reached_nobody_is_not_recorded() {
    each(|home, agent| {
        give_long_rules(home, agent);
        let (reader, writer) = std::io::pipe().expect("a pipe");
        drop(reader);
        // A hook the other provider starts at this moment can hold a copy of
        // the reader until it ends.
        while (&writer).write(b"x").is_ok() {}
        let status = first_write_to(home, agent, writer).wait().expect("it ends");
        assert_eq!(status.code(), Some(2));
        agent.boundary();
        let (mut hook, mut reader) = stopped_while_writing(home, agent);
        std::thread::sleep(Duration::from_secs(4));
        assert!(hook.try_wait().expect("check").is_none(), "it had to wait");
        std::io::copy(&mut reader, &mut std::io::sink()).expect("drain it");
        assert_eq!(hook.wait().expect("it ends").code(), Some(2));
        agent.boundary();
        refused(&agent.write(&format!("{DRAGUNOV}/a.txt")), &CHAIN);
    });
}

fn agent_lock_held(locks: &Path) -> bool {
    std::fs::read_dir(locks)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|lock| lock.file_name().to_string_lossy().starts_with("agent-"))
        .any(|lock| std::fs::File::open(lock.path()).is_ok_and(|file| file.try_lock().is_err()))
}
