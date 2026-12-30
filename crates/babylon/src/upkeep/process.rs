//! Running a program within a time limit, and stopping it and everything
//! it started when it runs past it.

use std::fs::File;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

/// How long a program may run, and how long it is given to stop once
/// asked to.
#[derive(Clone, Copy)]
pub struct Limit {
    pub run: Duration,
    pub grace: Duration,
}

/// How a program run with [`run_within`] ended.
pub enum Ended {
    Exited(ExitStatus),
    /// It ran past its limit and was stopped.
    Stopped,
}

/// Runs `command` in a process group of its own. When it is still running
/// after `limit.run`, the whole group is asked to stop (`SIGTERM`), given
/// `limit.grace`, then killed (`SIGKILL`). The group matters: `just` starts
/// `cargo nextest`, which starts the tests, which start Claude Code
/// sessions; stopping only `just` would leave them running. `cargo nextest`
/// puts each test in a group of its own and stops them itself when asked
/// to, which is what the grace is for.
pub fn run_within(command: &mut Command, limit: Limit) -> std::io::Result<Ended> {
    run_within_using(command, limit, KILL)
}

/// [`run_within`], which also ends what the program left running in its
/// group when it exited by itself.
pub fn run_whole_within(command: &mut Command, limit: Limit) -> std::io::Result<Ended> {
    let mut group = None;
    let mut watcher = None;
    let mut started = |id: &str| {
        group = Some(id.to_string());
        watcher = Watcher::start(id, limit.grace);
    };
    let ended = run_noting(command, limit, KILL, &mut started)?;
    // No new process takes a group's ID while the group has a member.
    if let Some(group) = group {
        signal(KILL, &group, "KILL");
    }
    if let Some(watcher) = watcher {
        watcher.dismiss();
    }
    Ok(ended)
}

/// Stops a program's group when Babylon itself is gone, however it ended:
/// Ctrl-C and a killed Babylon would leave the program running.
struct Watcher(Child);

impl Watcher {
    /// Waits for a line that only [`Watcher::dismiss`] writes. When Babylon
    /// ends, the pipe closes without one.
    fn start(group: &str, grace: Duration) -> Option<Watcher> {
        let script = "read -r line && exit; kill -s TERM -- \"$1\"; left=$2; \
                      while [ \"$left\" -gt 0 ]; do kill -s 0 -- \"$1\" || exit; \
                      sleep 1; left=$((left - 1)); done; kill -s KILL -- \"$1\"";
        let watcher = Command::new("/bin/sh")
            .args(["-c", script, "sh", group, &grace.as_secs().to_string()])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            // Ctrl-C goes to Babylon's group.
            .process_group(0)
            .spawn();
        watcher.ok().map(Watcher)
    }

    fn dismiss(mut self) {
        if let Some(mut line) = self.0.stdin.take() {
            let _ = line.write_all(b"done\n");
        }
        let _ = self.0.wait();
    }
}

/// [`run_whole_within`], with no input and all that `command` prints in a new
/// file at `log`.
pub fn run_to_file(command: &mut Command, log: &Path, limit: Limit) -> Result<Ended, String> {
    let cannot = |error| format!("cannot write {}: {error}", log.display());
    let output = File::options()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(log)
        .map_err(cannot)?;
    let errors = output.try_clone().map_err(cannot)?;
    command.stdin(Stdio::null()).stdout(output).stderr(errors);
    run_whole_within(command, limit).map_err(|error| {
        let program = command.get_program().to_string_lossy();
        format!("cannot run `{program}`: {error}")
    })
}

/// Kills every process whose current folder is `folder` or below it: what a
/// program started there in a group of its own outlives the program's group.
/// One that has left the folder is not found.
pub fn stop_those_in(folder: &Path) {
    let listed = Command::new("/usr/sbin/lsof")
        .args(["-w", "-d", "cwd", "-F", "pn"])
        .stdin(Stdio::null())
        .output();
    let Ok(listed) = listed else { return };
    // `p<process ID>`, then `n<folder>`, a line each.
    let mut process = String::new();
    for line in String::from_utf8_lossy(&listed.stdout).lines() {
        if let Some(id) = line.strip_prefix('p') {
            process = id.to_string();
        } else if let Some(path) = line.strip_prefix('n')
            && Path::new(path).starts_with(folder)
        {
            signal(KILL, &process, "KILL");
        }
    }
}

/// The program that sends a signal to a process group.
pub const KILL: &str = "/bin/kill";

/// How often a running program is looked at.
pub const POLL: Duration = Duration::from_millis(100);

/// [`run_within`], with the program that sends the signals named: a test
/// names one that cannot start.
pub fn run_within_using(command: &mut Command, limit: Limit, kill: &str) -> std::io::Result<Ended> {
    run_noting(command, limit, kill, &mut |_| ())
}

/// [`run_within_using`], which tells `started_group` the group it started.
fn run_noting(
    command: &mut Command,
    limit: Limit,
    kill: &str,
    started_group: &mut dyn FnMut(&str),
) -> std::io::Result<Ended> {
    let mut child = command.process_group(0).spawn()?;
    let group = format!("-{}", child.id());
    started_group(&group);
    let started = Instant::now();
    // The last look comes after the last sleep, at the limit itself: a
    // program that ended during that sleep has exited, not run out of time.
    loop {
        if let Some(status) = child.try_wait()? {
            return Ok(Ended::Exited(status));
        }
        let left = limit.run.saturating_sub(started.elapsed());
        if left.is_zero() {
            break;
        }
        thread::sleep(left.min(POLL));
    }
    // The group's ID is the child's process ID. The child is not waited for
    // until the group has been killed: until then its ID cannot be given to
    // another process, so the signals reach no one else.
    signal(kill, &group, "TERM");
    // The grace ends as soon as nothing in the group is running any more.
    // Signal 0 is sent to no one: it only asks whether anyone is there, and
    // a child that has ended but is not yet waited for does not count.
    let asked = Instant::now();
    while asked.elapsed() < limit.grace && signal(kill, &group, "0") != Some(false) {
        thread::sleep(limit.grace.saturating_sub(asked.elapsed()).min(POLL));
    }
    signal(kill, &group, "KILL");
    // Should the signals not have been sent at all, this still ends the
    // child itself, so the wait below cannot last for ever.
    let _ = child.kill();
    let _ = child.wait();
    Ok(Ended::Stopped)
}

/// Sends signal `name` to the process or group `target` with the program
/// `kill`. Says whether the signal was taken: `Some(false)` when no one was
/// there to take it, `None` when `kill` itself could not run.
fn signal(kill: &str, target: &str, name: &str) -> Option<bool> {
    Command::new(kill)
        .args(["-s", name, "--", target])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .ok()
        .map(|status| status.success())
}
