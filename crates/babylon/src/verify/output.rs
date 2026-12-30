//! What a check's output says: how many tests ran, which failed, and the first
//! error. It knows the forms of the test runners named below.

/// How many failing tests are shown.
pub const SHOWN: usize = 10;

/// How much of the first error is shown.
const ERROR_LINES: usize = 8;
const ERROR_WIDTH: usize = 240;

#[derive(Debug, Default, PartialEq)]
pub struct Findings {
    /// The tests of all runners together, if any said a number.
    pub tests: Option<u64>,
    pub failing: Vec<String>,
    pub first_error: Vec<String>,
    /// It ran no test although it has a test runner, or printed nothing.
    pub ran_nothing: bool,
}

impl Findings {
    pub fn read(printed: &str) -> Findings {
        let text = without_colours(printed);
        let lines: Vec<_> = text.lines().map(str::trim_end).collect();
        let mut found = Findings::default();
        for line in &lines {
            if let Some(tests) = tests_run(line.trim()) {
                found.tests = Some(found.tests.unwrap_or(0) + tests);
            }
            if let Some(name) = failing(line.trim())
                && !found.failing.iter().any(|known| known == name)
            {
                found.failing.push(name.to_string());
            }
        }
        found.ran_nothing = found.tests == Some(0) || lines.iter().all(|line| line.is_empty());
        // The end is where a tool without a known form says what went wrong.
        let from = lines
            .iter()
            .position(|line| is_error(line.trim()))
            .unwrap_or(lines.len().saturating_sub(ERROR_LINES));
        found.first_error = lines[from..]
            .iter()
            .take(ERROR_LINES)
            .filter(|line| !line.is_empty())
            .map(|line| line.chars().take(ERROR_WIDTH).collect())
            .collect();
        found
    }
}

/// The number in a runner's line that sums up its tests.
fn tests_run(line: &str) -> Option<u64> {
    let number = |word: &str| word.trim_matches(['(', ')', ',']).parse::<u64>().ok();
    let words: Vec<_> = line.split_whitespace().collect();
    // Of `3 passed, 1 failed`, all the numbers; skipped tests did not run.
    let ran = |words: &[&str]| -> Option<u64> {
        let counts: Vec<_> = words
            .windows(2)
            .filter(|pair| {
                let what = pair[1].trim_matches([',', ';', '.']);
                ["passed", "failed", "error", "errors"].contains(&what)
            })
            .filter_map(|pair| number(pair[0]))
            .collect();
        (!counts.is_empty()).then(|| counts.iter().sum())
    };
    match words.as_slice() {
        // cargo nextest: `Summary [ 1.2s] 5 tests run: 5 passed, 1 skipped`
        ["Summary", rest @ ..] => rest
            .windows(3)
            .find(|three| three[1].starts_with("test") && three[2] == "run:")
            // `5/9 tests run` when it was stopped early
            .and_then(|three| number(three[0].split('/').next()?)),
        // cargo test: `test result: ok. 5 passed; 0 failed; …`
        ["test", "result:", rest @ ..] => ran(rest),
        // unittest: `Ran 5 tests in 0.1s`
        ["Ran", count, tests, "in", ..] if tests.starts_with("test") => number(count),
        // Vitest and Jest: `Tests  5 passed (5)`, `Tests: 1 failed, 4 passed`
        ["Tests" | "Tests:", rest @ ..] => ran(rest),
        ["No", "test", "files", ..] => Some(0),
        // Node: `# tests 5` or `ℹ tests 5`
        ["#" | "\u{2139}", "tests", count] => number(count),
        // pytest: `==== 5 passed, 1 failed in 0.1s ====`, or with -q without
        // the rules; `no tests ran in 0.1s`
        _ => {
            let bare: Vec<_> = words
                .iter()
                .filter(|word| !word.trim_matches('=').is_empty())
                .copied()
                .collect();
            let is_sum = bare
                .windows(2)
                .any(|pair| pair[0] == "in" && pair[1].ends_with('s'));
            match bare.as_slice() {
                ["no", "tests", "ran", ..] => Some(0),
                [first, ..] if is_sum && number(first).is_some() => ran(&bare),
                _ => None,
            }
        }
    }
}

/// The test that `line` says has failed.
fn failing(line: &str) -> Option<&str> {
    // cargo nextest: `FAIL [ 1.2s] (3/9) package::binary module::test`
    if let Some(rest) = ["FAIL [", "TIMEOUT [", "SIGABRT [", "SIGSEGV ["]
        .iter()
        .find_map(|start| line.strip_prefix(start))
    {
        let name = rest.split_once(']')?.1.trim();
        return Some(match name.strip_prefix('(') {
            Some(counted) => counted.split_once(')')?.1.trim(),
            None => name,
        });
    }
    // cargo test: `test module::test ... FAILED`
    if let Some(name) = line
        .strip_prefix("test ")
        .and_then(|rest| rest.strip_suffix(" ... FAILED"))
    {
        return Some(name);
    }
    // pytest: `FAILED path::test - reason`; unittest: `FAIL: test (module)`;
    // Vitest: `FAIL  file > test`
    let name = ["FAILED ", "FAIL: ", "ERROR: ", "FAIL  "]
        .iter()
        .find_map(|start| line.strip_prefix(start))?;
    let name = name.split(" - ").next().unwrap_or(name).trim();
    let is_test = name.contains("::") || name.contains(" (") || name.contains(" > ");
    is_test.then_some(name)
}

fn is_error(line: &str) -> bool {
    let is_labelled = ["error", "Error", "ERROR", "fatal", "FATAL"]
        .iter()
        .any(|label| {
            line.strip_prefix(label)
                .is_some_and(|rest| rest.starts_with([':', '[']))
        });
    is_labelled
        || line.contains("panicked at")
        || line.contains(": error")
        || line.starts_with("Traceback (most recent call last)")
        || line.starts_with("AssertionError")
        || line.starts_with("E   ")
}

/// `text` without the sequences that colour a terminal.
fn without_colours(text: &str) -> String {
    let mut plain = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once("\u{1b}[") {
        plain.push_str(before);
        let end = after.find(|character: char| character.is_ascii_alphabetic());
        rest = end.map_or("", |end| &after[end + 1..]);
    }
    plain + rest
}

#[cfg(test)]
mod tests {
    use super::Findings;

    /// Real last lines of each runner, copied from its output.
    #[test]
    fn the_number_of_tests_is_read_from_each_runner() {
        for (printed, tests) in [
            (
                "     Summary [ 351.988s] 1400 tests run: 1400 passed (1 slow), 28 skipped",
                1400,
            ),
            (
                "     Summary [   0.010s] 1 test run: 1 passed, 146 skipped",
                1,
            ),
            (
                "     Summary [   0.010s] 3/9 tests run: 2 passed, 1 failed, 0 skipped",
                3,
            ),
            (
                "     Summary [   0.000s] 0 tests run: 0 passed, 9 skipped",
                0,
            ),
            (
                "test result: ok. 7 passed; 0 failed; 2 ignored; 0 measured; 18 filtered out",
                7,
            ),
            ("test result: FAILED. 7 passed; 5 failed; 0 ignored", 12),
            (
                "test result: ok. 0 passed; 0 failed; 0 ignored\ntest result: ok. 4 passed; 0 failed",
                4,
            ),
            ("Ran 9 tests in 8.095s\n\nFAILED (failures=1)", 9),
            ("Ran 0 tests in 0.000s\n\nNO TESTS RAN", 0),
            ("===== 1 failed, 5 passed, 2 skipped in 0.12s =====", 6),
            ("5 passed in 0.12s", 5),
            ("===== no tests ran in 0.01s =====", 0),
            (" Test Files  2 passed (2)\n      Tests  12 passed (12)", 12),
            ("Tests:       1 failed, 5 passed, 6 total", 6),
            ("No test files found, exiting with code 1", 0),
            ("\u{2139} tests 5\n\u{2139} pass 5", 5),
            (
                "\u{1b}[32m     Summary\u{1b}[0m [   0.010s] \u{1b}[1m2\u{1b}[0m tests run: 2 passed",
                2,
            ),
        ] {
            let found = Findings::read(printed);
            assert_eq!(found.tests, Some(tests), "{printed}");
            assert_eq!(found.ran_nothing, tests == 0, "{printed}");
        }
        for printed in [
            "All checks passed!",
            "12 files checked in 3s",
            "found 3 passed in review",
        ] {
            let found = Findings::read(printed);
            assert_eq!((found.tests, found.ran_nothing), (None, false), "{printed}");
        }
        assert!(Findings::read("\n\n").ran_nothing);
    }

    #[test]
    fn each_failing_test_is_named_once() {
        for (printed, name) in [
            (
                "        FAIL [   4.480s] (31/32) babylon::eval a_test",
                "babylon::eval a_test",
            ),
            (
                "        FAIL [   4.480s] babylon::eval a_test",
                "babylon::eval a_test",
            ),
            ("test commit_msg::a_test ... FAILED", "commit_msg::a_test"),
            (
                "FAILED tests/test_a.py::test_b - assert 1 == 2",
                "tests/test_a.py::test_b",
            ),
            (
                "FAIL: test_b (tests.test_a.Case.test_b)",
                "test_b (tests.test_a.Case.test_b)",
            ),
            (
                " FAIL  src/a.test.ts > adds > two",
                "src/a.test.ts > adds > two",
            ),
        ] {
            let found = Findings::read(&format!("{printed}\nother\n{printed}\n"));
            assert_eq!(found.failing, [name], "{printed}");
        }
        for printed in [
            "FAILED (failures=1)",
            "test a ... ok",
            "ERROR: cannot start",
        ] {
            assert!(Findings::read(printed).failing.is_empty(), "{printed}");
        }
    }

    #[test]
    fn the_first_error_is_shown_with_what_follows_and_no_more() {
        let after: String = (0..20).map(|line| format!("line {line}\n")).collect();
        let found = Findings::read(&format!("Compiling\nerror[E0308]: mismatched\n{after}"));
        assert_eq!(found.first_error.len(), 8);
        assert_eq!(
            found.first_error[..2],
            ["error[E0308]: mismatched", "line 0"]
        );
        // Without a known form, the end.
        let found = Findings::read(&after);
        assert_eq!(
            found.first_error.last().map(String::as_str),
            Some("line 19")
        );
        let wide = Findings::read(&format!("error: {}", "x".repeat(5000)));
        assert_eq!(wide.first_error[0].len(), 240);
    }
}
