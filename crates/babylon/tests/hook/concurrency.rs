//! Delivery under concurrency and failure (ADR 0002, 0005): ordered
//! payloads of whole model responses, with the ids each provider sends,
//! replayed through every adapter. [`Talk`] plays the provider.

use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::agent::{
    ADAPTERS, AGENTS, Adapter, CHAIN, DRAGUNOV, NODAL, Session, UNPROVEN, at_once, attached,
    every_lock, holds, home, in_turn, refused, sent, silent, start,
};
use super::support::mode::Mode;
use super::support::{Home, Outcome};

/// One agent's conversation: its turns, its model requests and the calls of
/// each response.
struct Talk<'a> {
    agent: Session<'a>,
    session: &'static str,
    turn: AtomicU32,
    attempt: AtomicU32,
    calls: AtomicU32,
    /// The ids of the calls made since the last request.
    batch: Mutex<Vec<String>>,
}

impl<'a> Talk<'a> {
    fn new(home: &'a Home, adapter: &'a Adapter, session: &'static str) -> Talk<'a> {
        let agent = Session {
            home,
            adapter,
            subagent: None,
        };
        Talk {
            agent,
            session,
            turn: AtomicU32::new(0),
            attempt: AtomicU32::new(0),
            calls: AtomicU32::new(0),
            batch: Mutex::default(),
        }
    }

    fn subagent(&self, id: &'a str) -> Talk<'a> {
        let mut talk = Talk::new(self.agent.home, self.agent.adapter, self.session);
        talk.agent.subagent = Some(id);
        talk
    }

    fn turn_id(&self) -> String {
        let agent = self.agent.subagent.unwrap_or("main");
        format!("turn-{agent}-{}", self.turn.load(Relaxed))
    }

    /// `more` as the payload of `event`, with what this provider adds.
    fn payload(&self, event: &str, mut more: Value) -> Value {
        more["hook_event_name"] = json!(event);
        more["session_id"] = json!(self.session);
        more["cwd"] = json!(self.agent.home.join("Elsewhere/unrelated"));
        if let Some(id) = self.agent.subagent {
            more["agent_id"] = json!(id);
        }
        if self.agent.adapter.name == "codex" {
            more["turn_id"] = json!(self.turn_id());
        }
        more
    }

    fn send(&self, event: &str, more: Value) -> Outcome {
        let cwd = self.agent.home.join("Elsewhere/unrelated");
        let payload = self.payload(event, more);
        let name = self.agent.adapter.name;
        sent(self.agent.home, name, event, self.session, &cwd, payload)
    }

    /// The owner's prompt: a new turn, which begins with a request. What an
    /// interrupted response left unfinished gets no boundary of its own.
    fn prompt(&self) {
        self.turn.fetch_add(1, Relaxed);
        self.batch.lock().expect("the batch").clear();
        self.request();
    }

    /// The payload of the boundary the next model request brings, if any.
    fn boundary(&self) -> Option<Value> {
        let batch = std::mem::take(&mut *self.batch.lock().expect("the batch"));
        let more = if self.agent.adapter.name == "codex" {
            let attempt = self.attempt.fetch_add(1, Relaxed) + 1;
            json!({"kind": "sampling", "request_id": "r", "attempt_number": attempt})
        } else if batch.is_empty() {
            return None;
        } else {
            let calls: Vec<_> = batch
                .iter()
                .map(|id| json!({"tool_name": "Write", "tool_input": {}, "tool_use_id": id}))
                .collect();
            json!({"tool_calls": calls})
        };
        Some(self.payload(self.agent.adapter.boundary, more))
    }

    /// The next model request, with the results of every call so far.
    #[track_caller]
    fn request(&self) {
        if let Some(boundary) = self.boundary() {
            silent(&self.send(self.agent.adapter.boundary, boundary));
        }
    }

    fn call(&self, mut call: Value) -> Value {
        let id = format!("call-{}", self.calls.fetch_add(1, Relaxed));
        call["tool_use_id"] = json!(id);
        self.batch.lock().expect("the batch").push(id);
        call
    }

    fn write(&self, folder: &str) -> Outcome {
        let call = self.agent.write_call(&[&format!("{folder}/a.txt")]);
        self.send("PreToolUse", self.call(call))
    }

    fn read(&self, folder: &str) -> Outcome {
        let path = self.agent.home.join(&format!("{folder}/a.txt"));
        let call = json!({"tool_name": "Read", "tool_input": {"file_path": path}});
        self.send("PreToolUse", self.call(call))
    }

    /// A call of the shell command `command`.
    fn shell(&self, command: &str) -> Value {
        self.call(json!({"tool_name": "Bash", "tool_input": {"command": command}}))
    }

    /// A shell command that names a file of `folder`.
    fn look(&self, folder: &str) -> Outcome {
        self.send("PreToolUse", self.shell(&format!("cat ~/{folder}/a.txt")))
    }

    /// How the agent stands to the project's top version.
    fn top(&self) -> Value {
        let Session { home, adapter, .. } = self.agent;
        holds(home, adapter.name, self.session, self.agent.subagent)[1][0][1].clone()
    }

    /// Writes in one response after another until one passes, and returns
    /// what refused it: a way forward takes no more than three.
    #[track_caller]
    fn until_it_passes(&self) -> Vec<String> {
        let mut refusals = Vec::new();
        for _ in 0..4 {
            let out = self.write(DRAGUNOV);
            if out.code == Some(0) {
                silent(&out);
                self.request();
                assert_eq!(self.top(), "delivered");
                return refusals;
            }
            refused(&out, &["did not run"]);
            refusals.push(out.stderr);
            self.request();
        }
        panic!("it never passes: {refusals:#?}");
    }

    /// As [`Talk::until_it_passes`], where the chain must come once more.
    #[track_caller]
    fn passes_only_with(&self, text: &str) {
        let refusals = self.until_it_passes();
        let gave = refusals.iter().filter(|said| said.contains(text)).count();
        assert_eq!(gave, 1, "{text}: {refusals:#?}");
    }

    /// A new epoch, in which the first write was refused with the chain.
    fn refused_once(&self) {
        let Session { home, adapter, .. } = self.agent;
        start(home, adapter.name, self.session, "clear");
        self.prompt();
        refused(&self.write(DRAGUNOV), &CHAIN);
    }

    /// Runs `payload`'s hook, kills it `after` it was started if it still
    /// runs then, and returns what it had written and how long it had until
    /// the kill, which is longer than `after` when this process was held up.
    /// The provider throws what it wrote away. Its status is `None` when the
    /// kill came before it exited.
    fn killed(&self, payload: &Value, after: Duration) -> (Outcome, Duration) {
        let Session { home, adapter, .. } = self.agent;
        let mut hook = home
            .installed_babylon(["hook", adapter.name])
            .stdin(payload.to_string())
            .spawn();
        let started = Instant::now();
        std::thread::sleep(after);
        let had = started.elapsed();
        let _ = hook.kill();
        (hook.wait_with_output().expect("it ends").into(), had)
    }
}

/// Runs `scenario` on every provider at once, each in a home of its own.
fn each(scenario: impl Fn(&Home, &Talk) + Sync) {
    at_once(|adapter| on(adapter, &scenario));
}

fn on(adapter: &Adapter, scenario: impl Fn(&Home, &Talk)) {
    let home = home();
    home.write(&format!("{NODAL}/{}", adapter.file), "Nodal.\n");
    scenario(&home, &Talk::new(&home, adapter, "s"));
}

/// Two shell calls overlap and finish, and only then does a sibling write
/// start: it was made in the same response as the refused one.
#[test]
fn a_call_that_starts_after_its_siblings_finished_is_still_refused() {
    each(|_, agent| {
        agent.prompt();
        refused(&agent.write(DRAGUNOV), &CHAIN);
        let shells = [agent.shell("true"), agent.shell("true")];
        for event in ["PreToolUse", "PostToolUse"] {
            for shell in &shells {
                silent(&agent.send(event, shell.clone()));
            }
        }
        refused(&agent.write(DRAGUNOV), &[UNPROVEN]);
        silent(&agent.look(DRAGUNOV));
        if agent.agent.adapter.reads {
            silent(&agent.read(DRAGUNOV));
        }
        refused(&agent.write(DRAGUNOV), &[UNPROVEN]);
        assert_eq!(agent.top(), "emitted");
        agent.request();
        silent(&agent.write(DRAGUNOV));
        assert_eq!(agent.top(), "delivered");
    });
}

/// A response whose stream failed is asked for again, with the outputs of
/// the calls it had made. That boundary confirms what they were refused
/// with, and nothing refused after it.
#[test]
fn a_retried_request_confirms_what_came_before_it_and_nothing_after() {
    each(|_, agent| {
        agent.prompt();
        for refusal in [CHAIN[0], UNPROVEN] {
            refused(&agent.write(DRAGUNOV), &[refusal]);
        }
        agent.request();
        agent.request();
        refused(&agent.write(NODAL), &["Nodal."]);
        silent(&agent.write(DRAGUNOV));
        refused(&agent.write(NODAL), &[UNPROVEN]);
        agent.request();
        silent(&agent.write(NODAL));
    });
}

#[test]
fn of_first_touches_of_any_kind_at_once_one_delivers() {
    let scenario = |_: &Home, agent: &Talk| {
        agent.prompt();
        let reads = agent.agent.adapter.reads;
        let outcomes = std::thread::scope(|scope| {
            let calls: Vec<_> = (0..6)
                .map(|n| {
                    scope.spawn(move || match n % 3 {
                        0 => agent.look(DRAGUNOV),
                        1 if reads => agent.read(DRAGUNOV),
                        _ => agent.write(DRAGUNOV),
                    })
                })
                .collect();
            calls
                .into_iter()
                .map(|call| call.join().expect("a hook"))
                .collect::<Vec<_>>()
        });
        let gave = |out: &&Outcome| format!("{}{}", out.stdout, out.stderr).contains("Rules.");
        assert_eq!(outcomes.iter().filter(gave).count(), 1);
        agent.request();
        silent(&agent.write(DRAGUNOV));
    };
    in_turn(|adapter| on(adapter, scenario));
}

#[test]
fn a_boundary_is_its_own_agents_only() {
    each(|_, main| {
        let (one, two) = (main.subagent("a"), main.subagent("b"));
        for agent in [main, &one, &two] {
            agent.prompt();
            refused(&agent.write(DRAGUNOV), &CHAIN);
        }
        one.request();
        refused(&main.write(DRAGUNOV), &[UNPROVEN]);
        refused(&two.write(DRAGUNOV), &[UNPROVEN]);
        silent(&one.write(DRAGUNOV));
        main.request();
        refused(&two.write(DRAGUNOV), &[UNPROVEN]);
        silent(&main.write(DRAGUNOV));
        two.request();
        silent(&two.write(DRAGUNOV));
    });
}

/// Four sessions of one machine, two of each provider under the same ids,
/// each one event behind the one before it.
#[test]
fn sessions_interleaved_event_by_event_stay_independent() {
    let home = home();
    let talks: Vec<_> = ADAPTERS
        .iter()
        .flat_map(|adapter| ["s", "t"].map(|session| Talk::new(&home, adapter, session)))
        .collect();
    for round in 0..9 {
        for (behind, talk) in talks.iter().enumerate() {
            match round - behind as i32 {
                0 => talk.prompt(),
                1 => refused(&talk.write(DRAGUNOV), &CHAIN),
                2 => refused(&talk.write(DRAGUNOV), &[UNPROVEN]),
                3 => talk.request(),
                4 => silent(&talk.write(DRAGUNOV)),
                _ => {}
            }
        }
    }
    talks
        .iter()
        .for_each(|talk| assert_eq!(talk.top(), "delivered"));
}

/// The boundary hook cannot get the lock, or cannot write: the chain stays
/// emitted, and the agent still gets through.
#[test]
fn a_boundary_that_fails_leaves_the_chain_emitted() {
    each(|home, agent| {
        for lock in [true, false] {
            agent.refused_once();
            let locks = lock.then(|| every_lock(home));
            let session = format!("{AGENTS}/sessions/{}/s", agent.agent.adapter.name);
            let session = home.join(&session);
            let read_only = (!lock).then(|| Mode::set(&session, 0o500, 0o700));
            agent.request();
            drop((locks, read_only));
            assert_eq!(agent.top(), "emitted");
            refused(&agent.write(DRAGUNOV), &[UNPROVEN]);
            agent.request();
            agent.until_it_passes();
        }
    });
}

/// A hook killed at any moment of a boundary, of a first write or of a first
/// command leaves state the next hook uses, and no credit: the chain comes
/// again. The accepted exception (ADR 0002) is a kill between recording and
/// exiting. The hook has then written its whole answer, which counts as
/// given although the provider throws it away.
#[test]
fn a_hook_killed_at_any_moment_leaves_usable_state_and_no_credit() {
    let scenario = |_: &Home, agent: &Talk| {
        let Session { home, adapter, .. } = agent.agent;
        let file = format!("{DRAGUNOV}/a.txt");
        // The first touch of a new epoch.
        let first = |is_write: bool| {
            start(home, adapter.name, "s", "clear");
            agent.prompt();
            let call = if is_write {
                agent.call(agent.agent.write_call(&[&file]))
            } else {
                agent.shell(&format!("cat ~/{file}"))
            };
            agent.payload("PreToolUse", call)
        };
        // How long a whole hook takes here, when nothing slows it: the kills
        // are spread over that and half as much again. Each hook that ends
        // before its kill corrects a time that other work had stretched, to
        // the time it had: never below what a hook takes.
        let whole = (0..6).map(|n| {
            let call = first(n % 2 == 0);
            let started = Instant::now();
            let hook = home.installed_babylon(["hook", adapter.name]);
            hook.stdin(call.to_string()).run();
            started.elapsed()
        });
        let mut whole = whole.min().expect("a time");
        let mut latest_kill = Duration::ZERO;
        for step in 0..=12 {
            let after = whole * step / 8;
            agent.refused_once();
            let boundary = agent.boundary().expect("a boundary");
            agent.killed(&boundary, after);
            assert_eq!(agent.top(), "emitted", "a boundary, {after:?}");
            agent.until_it_passes();

            for is_write in [true, false] {
                let (out, had) = agent.killed(&first(is_write), after);
                let case = format!("a write: {is_write}, killed after {had:?}");
                let answered = format!("{}{}", out.stdout, out.stderr).contains("Rules.");
                let recorded = agent.top() == "emitted";
                assert_ne!(agent.top(), "delivered", "{case}");
                assert!(answered || !recorded, "{case}: {out:?}");
                match out.code {
                    Some(_) => {
                        assert!(recorded, "{case}: {out:?}");
                        whole = whole.min(had);
                    }
                    None => latest_kill = latest_kill.max(had),
                }
                let again = agent.until_it_passes().concat().contains("Rules.");
                assert_eq!(again, !recorded, "{case}: {out:?}");
            }
        }
        assert!(
            latest_kill > whole / 2,
            "every kill past half of {whole:?} came after the exit"
        );
    };
    in_turn(|adapter| on(adapter, scenario));
}

/// Whenever the state is damaged, emitted, past its boundary or delivered,
/// the chain comes again before a write passes.
#[test]
fn damaged_state_leads_to_delivery_again_and_never_to_a_write_without_it() {
    each(|home, agent| {
        let name = agent.agent.adapter.name;
        let session = format!("{AGENTS}/sessions/{name}/s");
        for (file, damage) in [
            ("main.json", ""),
            ("main.json", "{\"schema\":3,"),
            ("main.json", "\u{0}\u{0}"),
            ("main.epoch", ""),
            ("main.epoch", "{\"number\":1,\"nonce\":1}"),
        ] {
            for stage in 0..3 {
                eprintln!("{name}: {file} is {damage:?} at stage {stage}");
                agent.refused_once();
                if stage > 0 {
                    agent.request();
                }
                if stage > 1 {
                    silent(&agent.write(DRAGUNOV));
                }
                home.write(&format!("{session}/{file}"), damage);
                agent.passes_only_with("Rules.");
            }
        }
    });
}

/// An epoch that starts, or a file that changes, at any stage: what was
/// emitted, past its boundary or delivered before it counts for nothing.
#[test]
fn every_transition_counts_only_for_its_epoch_and_its_content() {
    each(|home, agent| {
        let Adapter { name, file, .. } = agent.agent.adapter;
        let file = format!("{DRAGUNOV}/{file}");
        for stage in 0..3 {
            for clear in [true, false] {
                eprintln!("{name}: stage {stage}, cleared: {clear}");
                let before = format!("Before {stage} {clear}.");
                home.write(&file, &before);
                start(home, name, "s", "clear");
                agent.prompt();
                refused(&agent.write(DRAGUNOV), &[&before]);
                if stage > 0 {
                    agent.request();
                }
                if stage > 1 {
                    silent(&agent.write(DRAGUNOV));
                }
                if clear {
                    // Outside every project, where a start leaves the old
                    // state in place and only marks that its epoch is over.
                    let out = agent.send("SessionStart", json!({"source": "clear"}));
                    assert_eq!(out.code, Some(0), "{}", out.stderr);
                    agent.passes_only_with(&before);
                } else {
                    let after = format!("After {stage}.");
                    home.write(&file, &after);
                    agent.passes_only_with(&after);
                }
            }
        }
    });
}

/// The owner interrupts while the hook of a first touch answers: the
/// provider throws the answer away, and the model never sees it. No later
/// boundary may count it as seen.
#[test]
fn an_answer_lost_to_an_interrupt_is_given_again() {
    each(|_, agent| {
        agent.refused_once();
        agent.prompt();
        agent.passes_only_with("Rules.");
        for (id, reads) in [("a", false), ("b", true)] {
            if reads && !agent.agent.adapter.reads {
                continue;
            }
            let agent = agent.subagent(id);
            let touch = || match reads {
                true => agent.read(DRAGUNOV),
                false => agent.look(DRAGUNOV),
            };
            agent.prompt();
            attached(&touch(), &["Rules."]);
            // A new turn's request is a boundary on one provider, and on the
            // other the next batch's end is: by then the chain came again,
            // once.
            agent.prompt();
            let mut copies = 0;
            for _ in 0..2 {
                let out = touch();
                if !out.stdout.is_empty() {
                    attached(&out, &["Rules."]);
                    copies += 1;
                }
                agent.request();
            }
            assert_eq!(copies, 1);
            silent(&agent.write(DRAGUNOV));
        }
    });
}

/// A provider whose boundaries never name the refused call gets the chain
/// once more and no more often, and is never refused for ever.
#[test]
fn a_boundary_that_never_names_the_call_costs_one_more_copy() {
    each(|_, agent| {
        agent.prompt();
        let mut refusals = Vec::new();
        loop {
            let out = agent.write(DRAGUNOV);
            if out.code == Some(0) {
                break;
            }
            refusals.push(out.stderr);
            assert!(refusals.len() < 5, "it never passes: {refusals:#?}");
            // The turn goes on under another id, or the batch lists others.
            agent.turn.fetch_add(1, Relaxed);
            *agent.batch.lock().expect("the batch") = vec!["another".to_string()];
            agent.request();
        }
        assert_eq!(refusals.len(), 2, "{refusals:#?}");
        refusals
            .iter()
            .for_each(|said| assert!(said.contains("Rules."), "{said}"));
    });
}
