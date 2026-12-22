//! The agents these tests play, on each provider: the providers and how they
//! differ, the homes they work in, the events they send and what they get.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::installed;
use super::support::{Home, Outcome};

/// The providers, each printed as its turn comes: a failure then says whose
/// turn it was.
pub fn providers() -> impl Iterator<Item = &'static str> {
    let names = ADAPTERS.each_ref().map(|adapter| adapter.name);
    names.into_iter().inspect(|name| eprintln!("on {name}"))
}

pub const DRAGUNOV: &str = "Projects/dragunov";

pub const NODAL: &str = "SMU/x-men";

pub const AGENTS: &str = ".local/state/babylon/agents";

const LOCKS: &str = ".local/state/babylon/agents/locks";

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

pub const CHAIN: [&str; 3] = [
    "Rules.",
    "project `dragunov`",
    "retry it in your next response",
];

pub const UNPROVEN: &str = "has no proof yet that you have read them";

/// An installed home with both providers, whose project has a chain at its
/// top and one more version under `api/`.
pub fn home() -> Home {
    let (home, _) = installed();
    home.folder(".codex");
    for folder in ["", "api/"] {
        home.write(&format!("{DRAGUNOV}/{folder}AGENTS.md"), "Rules.\n");
        home.write(&format!("{DRAGUNOV}/{folder}CLAUDE.md"), "Rules.\n");
    }
    home
}

/// Runs the installed hook of `provider` with `event`, from session
/// `session` in `cwd`, with `more` fields. It must exit 0, and say nothing
/// but a session start's notice, which this home's settings can earn.
#[track_caller]
pub fn send(home: &Home, provider: &str, event: &str, session: &str, cwd: &Path, more: Value) {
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
        &home.join(DRAGUNOV),
        source,
    );
}

/// The agent's epoch, `null` with no state, and each version of the chain
/// for `api/` with how the agent stands to it.
pub fn holds(home: &Home, provider: &str, session: &str, subagent: Option<&str>) -> Value {
    let target = home.join(&format!("{DRAGUNOV}/api"));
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

/// One agent of session `s`, working from a folder outside every project.
pub struct Session<'a> {
    pub home: &'a Home,
    pub adapter: &'a Adapter,
    pub subagent: Option<&'a str>,
}

impl Session<'_> {
    pub fn event(&self, event: &str, mut more: Value) -> Outcome {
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

    pub fn read(&self, tool: &str, key: &str, path: &str) -> Outcome {
        let input = json!({key: self.home.join(path), "pattern": "x"});
        self.event(
            "PreToolUse",
            json!({"tool_name": tool, "tool_input": input}),
        )
    }

    pub fn shell(&self, command: &str) -> Outcome {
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

pub fn on(adapter: &Adapter, scenario: impl Fn(&Home, &Session)) {
    let home = home();
    let agent = Session {
        home: &home,
        adapter,
        subagent: None,
    };
    scenario(&home, &agent);
}
