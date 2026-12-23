//! Two runs of `babylon init` on one project at once. A stand-in holds the
//! first at a command it runs, so nothing here depends on timing.

use std::process::Child;
use std::time::Duration;

use crate::machine::{MARKER, Machine};
use crate::overlays::FILES;
use crate::support::{Outcome, changes};

const PYTHON: [&str; 4] = ["init", "demo", "--python", "--local"];
const TYPESCRIPT: [&str; 4] = ["init", "demo", "--typescript", "--local"];

/// What a stand-in does to wait: it names the command in `~/held` and goes
/// on once `~/go` is there, or the test is over.
const WAIT: &str = "echo \"$(basename \"$0\") $*\" > \"$HOME/held.new\"\n\
    mv \"$HOME/held.new\" \"$HOME/held\"\n\
    while [ -d \"$HOME\" ] && [ ! -e \"$HOME/go\" ]; do sleep 0.02; done\n\
    rm -f \"$HOME/go\"";

/// A run held at each of the commands it was started to wait at.
struct Held<'a> {
    machine: &'a Machine,
    child: Child,
}

impl Held<'_> {
    fn start<'a>(machine: &'a Machine, args: &[&str], commands: &[&str], lines: &str) -> Held<'a> {
        let path = machine.intercept(&commands.join("'*|*'"), lines);
        let child = machine.prepared(&path, args).spawn();
        Held { machine, child }
    }

    /// The command it waits at, or `None` once it has ended.
    fn next(&mut self) -> Option<String> {
        let held = self.machine.home.join("held");
        loop {
            let ended = self.child.try_wait().expect("look at the run").is_some();
            if held.exists() {
                let command = self.machine.home.read("held");
                std::fs::remove_file(&held).expect("remove it");
                return Some(command);
            }
            if ended {
                return None;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    fn go(&self) {
        self.machine.home.write("go", "");
    }

    fn end(self) -> Outcome {
        Outcome::from(self.child.wait_with_output().expect("collect its output"))
    }
}

fn busy(machine: &Machine) -> String {
    format!(
        "babylon: another run of init is at work on {}, so this one has changed nothing\n",
        machine.demo()
    )
}

#[test]
fn a_second_run_stops_at_once_wherever_the_first_is() {
    let machine = Machine::new();
    machine.add_lefthook();
    let commands = [
        "git init --quiet",
        "git config --local push.autoSetupRemote",
        " init --app",
        "git ls-files --others -z --exclude-per",
        "git --literal-pathspecs add",
        "git ls-remote",
        "git update-index",
        " add --dev",
        "just setup",
        "just check",
        "git add --all",
        "git commit --quiet",
    ];
    let mut first = Held::start(&machine, &PYTHON, &commands, WAIT);
    let mut seen = String::new();
    while let Some(command) = first.next() {
        seen.push_str(&command);
        let before = machine.files();
        for args in [PYTHON, TYPESCRIPT] {
            let second = machine.babylon(&args);
            machine.assert_refused(&before, &second, &busy(&machine));
        }
        // A dry run takes no lock, and none stops it.
        let dry_run = machine.babylon(&[&PYTHON[..], &["--dry-run"]].concat());
        assert_eq!(dry_run.code, Some(0), "at {command}: {dry_run:?}");
        assert_eq!(changes(&before, &machine.files()), Vec::<String>::new());
        first.go();
    }
    for command in commands {
        assert!(seen.contains(command), "{command} is not in:\n{seen}");
    }
    machine.assert_created(&first.end(), "demo");
    assert_eq!(machine.git_says(&["ls-files"]), FILES);
    assert_eq!(machine.git_says(&["status", "--porcelain"]), "");
}

/// While there is no folder there is nothing to lock, so a run looks at the
/// project again once it has the lock.
#[test]
fn a_run_that_began_before_the_folder_was_there_sees_what_another_one_made_of_it() {
    let version = "echo 12.3.4";
    let early = |args: &[&str], other: &dyn Fn(&Machine)| {
        let machine = Machine::new();
        for tool in ["fnm", "pnpm"] {
            machine.stand_in(&format!("tools/{tool}"), version);
        }
        let commands = ["run uv@latest --version", "fnm ls-remote"];
        let mut held = Held::start(&machine, args, &commands, WAIT);
        held.next().expect("it is held");
        assert!(!machine.home.join("Projects/demo").exists());
        other(&machine);
        let before = machine.files();
        held.go();
        let out = held.end();
        let mut touched = changes(&before, &machine.files());
        touched.retain(|change| change.contains(" Projects"));
        assert_eq!(touched, Vec::<String>::new());
        let [said, demo] =
            [&out.stdout, &out.stderr].map(|text| text.replace(&machine.demo(), "~"));
        (out.code, said + &demo)
    };

    let nothing = "nothing to do: demo\t~\n".to_string();
    assert_eq!(early(&PYTHON, &Machine::create_demo), (Some(0), nothing));

    let (code, said) = early(&TYPESCRIPT, &Machine::create_demo);
    let established = "babylon: ~ holds an established project, by its pyproject.toml, ";
    assert_eq!(code, Some(1), "{said}");
    assert!(said.starts_with(established), "{said}");

    let (code, said) = early(&TYPESCRIPT, &|machine| {
        machine.home.git_repo("Projects/demo");
        machine.mark_unfinished("python");
    });
    assert_eq!(code, Some(1), "{said}");
    let other = "babylon: ~ holds an unfinished project that was started with `--python`, ";
    assert!(said.starts_with(other), "{said}");
}

/// The initializer goes on after the run that started it was killed.
#[test]
fn a_killed_run_is_resumed_while_a_program_it_started_goes_on() {
    let machine = Machine::new();
    let kill = WAIT.replace("while", "kill -9 $PPID\nwhile");
    let lines = format!("{kill}\nexit 9");
    let mut killed = Held::start(&machine, &PYTHON, &[" init --app"], &lines);
    killed.next().expect("the program is held");
    assert_eq!(killed.child.wait().expect("reap it").code(), None);
    assert!(machine.home.join(MARKER).is_file());

    machine.create_demo();

    // It was there all along: only it takes this away.
    killed.go();
    while machine.home.join("go").exists() {
        std::thread::sleep(Duration::from_millis(5));
    }
}
