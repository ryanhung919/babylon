//! Tests of the agent state: what a kill, a race and damage leave behind.

use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;

use super::*;
use crate::testing::Temp;

fn installation() -> InstallationId {
    InstallationId::new("0.1.0-test", 7)
}

fn agent(session: &str) -> Agent {
    Agent::new("stand-in", session.to_string(), None).expect("an agent")
}

fn version(path: &str) -> VersionId {
    VersionId {
        repository: "/repo/.git".to_string(),
        path: path.to_string(),
        hash: "00".to_string(),
    }
}

/// Starts an epoch of `agent` that holds `held`, as a hook does.
fn begin(store: &Store, agent: &Agent, held: &[&str]) -> Epoch {
    let epoch = store.start_epoch(agent).expect("start");
    let held = held.iter().map(|path| version(path)).collect();
    store
        .credit(&installation(), agent, epoch, held)
        .expect("credit");
    epoch
}

/// How `agent` stands to the version `a`, if it has trusted state.
fn holds_a(store: &Store, agent: &Agent) -> Option<Holding> {
    store
        .read(&installation(), agent)
        .map(|state| state.holding(&version("a")))
}

/// Makes `session` look unused for 31 days.
fn make_stale(store: &Store, session: &str) {
    fs::File::open(store.session(&agent(session)))
        .and_then(|folder| {
            folder.set_modified(SystemTime::now() - Duration::from_secs(31 * 86_400))
        })
        .expect("set the time");
}

fn sessions(temp: &Temp) -> usize {
    temp.names(&format!("{FOLDER}/sessions/stand-in")).len()
}

#[test]
fn a_delivered_version_is_told_from_a_native_held_one() {
    let epoch = Epoch {
        number: 1,
        nonce: 0,
    };
    let mut state = State::new(&installation(), &agent("s"), epoch, vec![version("a")]);
    state.delivered.push(version("b"));
    assert_eq!(state.holding(&version("a")), Holding::NativeHeld);
    assert_eq!(state.holding(&version("b")), Holding::Delivered);
    assert_eq!(state.holding(&version("c")), Holding::NotHeld);
}

/// A start killed at any step after it has emptied the old mark leaves
/// no credit from the old epoch, and the next hook goes on from there.
#[test]
fn a_start_killed_part_way_leaves_no_credit() {
    let whole = r#"{"number":2,"nonce":7}"#;
    for written in 0..=whole.len() {
        let temp = Temp::new();
        let (store, agent) = (Store::new(temp.path()), agent("s"));
        begin(&store, &agent, &["a"]);
        assert_eq!(holds_a(&store, &agent), Some(Holding::NativeHeld));
        fs::write(store.mark_file(&agent), &whole[..written]).expect("the mark");
        assert_eq!(holds_a(&store, &agent), None, "{written} bytes");
        store.ensure(&installation(), &agent).expect("a tool call");
        assert_eq!(
            holds_a(&store, &agent),
            Some(Holding::NotHeld),
            "{written} bytes"
        );
        begin(&store, &agent, &["a"]);
        assert_eq!(holds_a(&store, &agent), Some(Holding::NativeHeld));
    }
}

/// A hook that read the old state with the lock held writes it back
/// after the next epoch started, in every order that can come in: before
/// the new epoch's credit, after it, and where the start never credits.
#[test]
fn an_old_state_written_back_after_a_start_is_not_trusted() {
    let temp = Temp::new();
    let (store, id, agent) = (Store::new(temp.path()), installation(), agent("s"));
    begin(&store, &agent, &["a"]);
    let lock = store.lock(&agent).expect("the hook's lock");
    let old = store.read(&id, &agent).expect("the old state");
    // The start does not wait for the hook.
    let epoch = store.start_epoch(&agent).expect("start");
    assert_eq!(holds_a(&store, &agent), None);
    store.write(&agent, &old).expect("write it back");
    assert_eq!(holds_a(&store, &agent), None);
    drop(lock);
    store
        .credit(&id, &agent, epoch, Vec::new())
        .expect("credit");
    assert_eq!(holds_a(&store, &agent), Some(Holding::NotHeld));
    store.write(&agent, &old).expect("write it back again");
    assert_eq!(holds_a(&store, &agent), None);
    store.ensure(&id, &agent).expect("a tool call");
    assert_eq!(holds_a(&store, &agent), Some(Holding::NotHeld));
}

/// Of two starts that overlap, the later one's credit counts, whichever
/// is recorded last.
#[test]
fn an_earlier_start_that_credits_late_changes_nothing() {
    let temp = Temp::new();
    let (store, id, agent) = (Store::new(temp.path()), installation(), agent("s"));
    let earlier = store.start_epoch(&agent).expect("start");
    begin(&store, &agent, &[]);
    store
        .credit(&id, &agent, earlier, vec![version("a")])
        .expect("a late credit");
    let state = store.read(&id, &agent).expect("the later epoch's state");
    assert_eq!(state.holding(&version("a")), Holding::NotHeld);
    assert_eq!(state.epoch(), 2);
}

/// Whatever is in the mark's place, a start puts a mark there.
#[test]
fn a_start_replaces_whatever_is_where_its_mark_goes() {
    let temp = Temp::new();
    let (store, agent) = (Store::new(temp.path()), agent("s"));
    let mark = store.mark_file(&agent);
    begin(&store, &agent, &["a"]);
    for make in ["mkdir", "mkfifo"] {
        remove(&mark).expect("remove the mark");
        let made = std::process::Command::new(make).arg(&mark).status();
        assert!(made.expect("run it").success());
        assert_eq!(holds_a(&store, &agent), None, "{make}");
        begin(&store, &agent, &[]);
        assert_eq!(holds_a(&store, &agent), Some(Holding::NotHeld), "{make}");
    }
    // A symlink is replaced, and what it leads to is left alone.
    let target = temp.write("target", "mine");
    remove(&mark).expect("remove the mark");
    std::os::unix::fs::symlink(&target, &mark).expect("symlink");
    begin(&store, &agent, &[]);
    assert_eq!(holds_a(&store, &agent), Some(Holding::NotHeld));
    assert_eq!(fs::read_to_string(target).expect("the target"), "mine");
}

/// A hook killed while it wrote leaves a half-written temporary file
/// beside the old state, which still counts. The next write clears it.
#[test]
fn a_write_cut_short_leaves_the_old_state() {
    let temp = Temp::new();
    let (store, agent) = (Store::new(temp.path()), agent("s"));
    begin(&store, &agent, &["a"]);
    let folder = format!("{FOLDER}/sessions/stand-in/s");
    fs::write(
        temp.join(&format!("{folder}/.main.json.babylon-999999.tmp")),
        "{\"schema\":1,",
    )
    .expect("the leftover");
    assert_eq!(holds_a(&store, &agent), Some(Holding::NativeHeld));
    begin(&store, &agent, &[]);
    assert_eq!(temp.names(&folder), ["main.epoch", "main.json"]);
}

/// Hooks that write one agent's state at once: a reader finds one of the
/// whole states every time, and nothing is left behind. The writers wait
/// for the lock as long as it takes, since how long one may wait is not
/// what this shows.
#[test]
fn a_reader_racing_writers_always_finds_a_whole_state() {
    let temp = Temp::new();
    let (store, id, agent) = (Store::new(temp.path()), installation(), agent("s"));
    let epoch = begin(&store, &agent, &["a"]);
    let write = |held: usize| {
        let held = (0..held).map(|n| version(&n.to_string())).collect();
        let _locks = store.lock_within(&agent, Duration::MAX)?;
        store.write(&agent, &State::new(&id, &agent, epoch, held))
    };
    let done = AtomicBool::new(false);
    thread::scope(|scope| {
        let writers: Vec<_> = (1..=4)
            .map(|n| scope.spawn(move || (0..50).try_for_each(|_| write(n * 100))))
            .collect();
        let reader = scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                let state = store.read(&id, &agent).expect("a whole state");
                let held = state.native_held.len();
                assert!(held == 1 || held % 100 == 0, "{held}");
            }
        });
        let written: Vec<_> = writers.into_iter().map(|writer| writer.join()).collect();
        done.store(true, Ordering::Relaxed);
        for one in written {
            assert_eq!(one.expect("a writer"), Ok(()));
        }
        reader.join().expect("the reader");
    });
    let folder = format!("{FOLDER}/sessions/stand-in/s");
    assert_eq!(temp.names(&folder), ["main.epoch", "main.json"]);
}

/// Starts and tool calls of one agent at once. As soon as a start is
/// made, nothing an earlier one credited is trusted.
#[test]
fn starts_racing_each_other_and_tool_calls_leave_no_earlier_credit() {
    let temp = Temp::new();
    let (store, id, agent) = (Store::new(temp.path()), installation(), agent("s"));
    thread::scope(|scope| {
        for thread in 0..4 {
            let (store, id, agent) = (&store, &id, &agent);
            scope.spawn(move || {
                for turn in 0..25 {
                    let epoch = store.start_epoch(agent).expect("start");
                    if let Some(state) = store.read(id, agent) {
                        for earlier in 0..turn {
                            let version = version(&format!("{thread}-{earlier}"));
                            assert_eq!(state.holding(&version), Holding::NotHeld);
                        }
                    }
                    // Not getting the lock is allowed; it costs credit.
                    let held = vec![version(&format!("{thread}-{turn}"))];
                    let _ = store.credit(id, agent, epoch, held);
                    if thread % 2 == 0 {
                        let _ = store.ensure(id, agent);
                    }
                }
            });
        }
    });
    begin(&store, &agent, &["a"]);
    assert_eq!(holds_a(&store, &agent), Some(Holding::NativeHeld));
}

/// One start looks at no more than 64 sessions, and later starts reach
/// the rest.
#[test]
fn a_prune_is_bounded_and_later_ones_reach_every_stale_session() {
    let temp = Temp::new();
    let (store, id) = (Store::new(temp.path()), installation());
    // As many in use, so that one start's share can hold no stale one.
    for n in 0..100 {
        store
            .ensure(&id, &agent(&format!("new-{n}")))
            .expect("state");
    }
    for n in 0..150 {
        let session = format!("old-{n}");
        store.ensure(&id, &agent(&session)).expect("state");
        make_stale(&store, &session);
    }
    store.prune(&agent("first"));
    assert!(sessions(&temp) >= 250 - 64);
    for n in 0..100 {
        store.prune(&agent(&format!("later-{n}")));
    }
    assert_eq!(sessions(&temp), 100);
}

/// Whoever holds a stale session's lock is using it: a prune leaves it,
/// and any other change waits, then gives up without making it.
#[test]
fn a_session_whose_lock_is_held_is_not_pruned_or_changed() {
    let temp = Temp::new();
    let (store, id) = (Store::new(temp.path()), installation());
    store.ensure(&id, &agent("s")).expect("state");
    make_stale(&store, "s");
    let lock = store.lock(&agent("s")).expect("the lock");
    store.prune(&agent("other"));
    assert!(store.read(&id, &agent("s")).is_some());
    assert!(store.end_session(&agent("s")).is_err());
    assert!(store.read(&id, &agent("s")).is_some());
    // Being seen needs no lock.
    store.seen(&agent("s"));
    assert!(!is_stale(&store.session(&agent("s"))));
    make_stale(&store, "s");
    drop(lock);
    store.prune(&agent("other"));
    assert_eq!(store.read(&id, &agent("s")), None);
}

/// An emission is delivered by an event of a response after a boundary, and
/// by neither alone.
#[test]
fn an_emission_is_delivered_only_after_a_boundary_and_a_later_event() {
    let temp = Temp::new();
    let (store, id, agent) = (Store::new(temp.path()), installation(), agent("s"));
    let emit = || {
        let mut held = store.hold(&id, &agent).expect("hold");
        held.state.emit(version("a"), None);
        held.prepare().expect("prepare")
    };
    drop(emit());
    assert_eq!(holds_a(&store, &agent), None, "prepared, not recorded");
    for by_tool_call in [true, false] {
        begin(&store, &agent, &[]);
        emit().commit().expect("record");
        store.ensure(&id, &agent).expect("a sibling's call");
        store.finished(&agent).expect("a response with no boundary");
        assert_eq!(holds_a(&store, &agent), Some(Holding::Emitted));
        store.boundary(&agent, &[]).expect("boundary");
        store
            .boundary(&agent, &[])
            .expect("the same boundary again");
        assert_eq!(holds_a(&store, &agent), Some(Holding::Emitted));
        if by_tool_call {
            store.ensure(&id, &agent).expect("a tool call");
        } else {
            store.finished(&agent).expect("finished");
        }
        assert_eq!(holds_a(&store, &agent), Some(Holding::Delivered));
    }
    // An epoch that starts after the emission ends it.
    begin(&store, &agent, &[]);
    let late = emit();
    store.start_epoch(&agent).expect("a clear");
    late.commit().expect("record");
    store.boundary(&agent, &[]).expect("boundary");
    assert_eq!(holds_a(&store, &agent), None);
    store.ensure(&id, &agent).expect("a tool call");
    assert_eq!(holds_a(&store, &agent), Some(Holding::NotHeld));
}

/// A boundary and a finished response with no emission waiting change
/// nothing, and make nothing for an agent with no state.
#[test]
fn with_no_emission_waiting_a_boundary_takes_no_lock_and_writes_nothing() {
    let temp = Temp::new();
    let (store, agent) = (Store::new(temp.path()), agent("s"));
    store.boundary(&agent, &[]).expect("boundary");
    store.finished(&agent).expect("finished");
    assert_eq!(temp.names(""), Vec::<String>::new());
    begin(&store, &agent, &["a"]);
    let state = || {
        let file = store.file(&agent);
        let written = fs::metadata(&file).and_then(|data| data.modified());
        (fs::read(&file).expect("state"), written.expect("its time"))
    };
    let before = state();
    let _lock = store.lock(&agent).expect("another hook's lock");
    store.boundary(&agent, &[]).expect("boundary");
    store.finished(&agent).expect("finished");
    assert_eq!(state(), before);
}
