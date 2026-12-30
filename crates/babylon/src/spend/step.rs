//! What an agent did in one response, from the tools it called.

use crate::policy::{Call, calls};
use crate::resolver::steps;

/// The kinds of step, from the one that says least about a response to the
/// one that says most: a response that calls several tools is the last of
/// its kinds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Step {
    /// It called no tool.
    Reply,
    /// It only read or searched.
    Look,
    /// A command or tool of no kind below.
    Other,
    /// It waited for something to finish.
    Wait,
    /// It gave work to another agent, or wrote to one.
    Delegate,
    /// It ran a build, the tests or another check.
    Check,
    /// It changed a file.
    Edit,
}

impl Step {
    pub fn name(self) -> &'static str {
        match self {
            Step::Reply => "reply",
            Step::Look => "read or search",
            Step::Other => "other command",
            Step::Wait => "wait",
            Step::Delegate => "delegate",
            Step::Check => "build or test",
            Step::Edit => "edit",
        }
    }
}

/// Commands that say nothing of what a line is for.
const NEUTRAL: [&str; 11] = [
    "cd", "echo", "printf", "export", "set", "unset", "true", "pwd", "date", "source", "[",
];

const READERS: [&str; 24] = [
    "awk", "cat", "comm", "cut", "diff", "du", "file", "find", "grep", "head", "jq", "less", "ls",
    "nl", "rg", "sed", "sort", "stat", "tail", "tr", "tree", "uniq", "wc", "which",
];

const GIT_READERS: [&str; 12] = [
    "blame",
    "cat-file",
    "diff",
    "grep",
    "log",
    "ls-files",
    "ls-tree",
    "merge-base",
    "rev-parse",
    "shortlog",
    "show",
    "status",
];

const CHECKERS: [&str; 13] = [
    "biome", "clippy", "eslint", "jest", "just", "make", "mypy", "pyright", "pytest", "ruff",
    "tsc", "ty", "vitest",
];

/// What a package manager or build tool is asked to do when it checks.
const CHECKS: [&str; 10] = [
    "bench",
    "build",
    "check",
    "clippy",
    "lint",
    "nextest",
    "test",
    "typecheck",
    "type-check",
    "vet",
];

/// The step of a response that runs the shell command `line`. What cannot
/// be read is another command.
pub fn of_shell(line: &str) -> Step {
    let mut parts = steps(line);
    let (mut is_unknown, mut writes) = (false, false);
    while let Some(part) = parts.next() {
        is_unknown |= matches!(part, crate::resolver::Step::Unknown(_));
        writes |= parts.may_have_written();
    }
    let least = if is_unknown { Step::Other } else { Step::Look };
    let step = calls(line, None)
        .map(|call| of_call(&call))
        .fold(least, Step::max);
    // `cat > file`, where a test's output sent to a file is still a test.
    if writes && step == Step::Look {
        return Step::Edit;
    }
    step
}

fn of_call(call: &Call) -> Step {
    let words: Vec<_> = call.arguments().iter().map(|word| word.text()).collect();
    let mut words: Vec<&str> = words.iter().map(|word| &**word).collect();
    words.insert(0, call.program);
    of_words(&words)
}

/// The step of a program and its arguments.
fn of_words(words: &[&str]) -> Step {
    let Some((program, arguments)) = words.split_first() else {
        return Step::Look;
    };
    let program = program.rsplit('/').next().unwrap_or(program);
    let subcommand = subcommand(program, arguments);
    let has = |flags: &[&str]| arguments.iter().any(|word| flags.contains(word));
    match program {
        "uv" | "pnpm" | "npm" if has(&["run", "exec"]) => match after_run(arguments) {
            [script, ..] if CHECKS.contains(script) => Step::Check,
            rest => of_words(rest),
        },
        "timeout" | "gtimeout" => of_words(arguments.get(1..).unwrap_or_default()),
        "sleep" | "wait" => Step::Wait,
        "sed" if arguments.iter().any(|word| word.starts_with("-i")) => Step::Edit,
        "tee" | "patch" => Step::Edit,
        "find" if has(&["-exec", "-execdir", "-delete", "-ok"]) => Step::Other,
        "git" if subcommand == "apply" => Step::Edit,
        "git" if GIT_READERS.contains(&subcommand) => Step::Look,
        "gh" if has(&["view", "list", "diff", "status"]) => Step::Look,
        "python" | "python3" if has(&["pytest", "unittest"]) => Step::Check,
        "cargo" | "go" | "npm" | "pnpm" | "yarn" | "bun" if CHECKS.contains(&subcommand) => {
            Step::Check
        }
        _ if CHECKERS.contains(&program) => Step::Check,
        _ if NEUTRAL.contains(&program) || READERS.contains(&program) => Step::Look,
        _ => Step::Other,
    }
}

/// The first argument that is no option. The options of `git` that come
/// before its subcommand and take a value are read with it.
fn subcommand<'a>(program: &str, arguments: &[&'a str]) -> &'a str {
    let mut arguments = arguments.iter();
    while let Some(word) = arguments.next() {
        if program == "git" && matches!(*word, "-C" | "-c") {
            arguments.next();
        } else if !word.starts_with('-') {
            return word;
        }
    }
    ""
}

/// The words a runner such as `uv run` is asked to run.
fn after_run<'w, 'a>(arguments: &'w [&'a str]) -> &'w [&'a str] {
    let runner = arguments
        .iter()
        .position(|word| matches!(*word, "run" | "exec"));
    let rest = runner.map_or(arguments, |at| &arguments[at + 1..]);
    let flags = rest.iter().take_while(|word| word.starts_with('-')).count();
    &rest[flags..]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_line_is_the_step_that_says_most_about_it() {
        let cases = [
            ("cd src && rg -n 'fn main' | head -20", Step::Look),
            ("git -C /work log --oneline -5; git status", Step::Look),
            ("sed -n 1,20p a.rs", Step::Look),
            ("gh issue view 7", Step::Look),
            ("sed -i '' s/a/b/ a.rs", Step::Edit),
            ("cat > a.rs <<'EOF'\nfn main() {}\nEOF", Step::Edit),
            ("cat a.rs 2>/dev/null", Step::Look),
            ("cargo test --workspace > /tmp/log 2>&1", Step::Check),
            ("cargo add serde", Step::Other),
            ("RUST_LOG=debug cargo test", Step::Check),
            ("uv run --locked pytest -q tests/test_a.py", Step::Check),
            ("uv run python -m unittest", Step::Check),
            ("uv run tool.py", Step::Other),
            ("pnpm run build", Step::Check),
            ("timeout 60 just check", Step::Check),
            ("while ! test -f done; do sleep 5; done", Step::Wait),
            ("git commit -m 'a: b'", Step::Other),
            ("find . -name '*.tmp' -delete", Step::Other),
            ("ls 'unclosed", Step::Other),
            ("", Step::Look),
        ];
        for (line, step) in cases {
            assert_eq!(of_shell(line), step, "{line}");
        }
    }
}
