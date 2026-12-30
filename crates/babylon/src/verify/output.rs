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
        let (mut tests, mut has_uncounted) = (None, false);
        for line in &lines {
            let line = line.trim();
            // A tool that runs several packages names each: `web test: …`.
            let after_name = || tests_run(line.split_once(": ")?.1.trim());
            if let Some(more) = tests_run(line).or_else(after_name) {
                tests = Some(tests.unwrap_or(0) + more);
            }
            // Go says which packages passed, not how many tests.
            let ran_none = line.contains("[no tests to run]") || line.contains("[no test files]");
            if ran_none {
                tests = tests.or(Some(0));
            }
            has_uncounted |= line.starts_with("ok  \t") && !ran_none;
            if let Some(name) = failing(line.trim())
                && !found.failing.iter().any(|known| known == name)
            {
                found.failing.push(name.to_string());
            }
        }
        found.tests = tests.map(|tests| u64::try_from(tests).unwrap_or(0));
        if has_uncounted && found.tests == Some(0) {
            found.tests = None;
        }
        found.ran_nothing = found.tests == Some(0) || lines.iter().all(|line| line.is_empty());
        // The end is where a tool without a known form says what went wrong.
        let from = lines
            .iter()
            .position(|line| is_error(line.trim()))
            .unwrap_or(lines.len().saturating_sub(ERROR_LINES));
        found.first_error = lines[from..]
            .iter()
            .filter(|line| !line.is_empty())
            .take(ERROR_LINES)
            .map(|line| line.chars().take(ERROR_WIDTH).collect())
            .collect();
        found
    }
}

/// The number of tests that ran, from a runner's line that sums them up. It
/// is below 0 on a line that says how many of those counted before did not.
fn tests_run(line: &str) -> Option<i64> {
    let number = |word: &str| word.trim_matches(['(', ')', ',']).parse::<i64>().ok();
    let words: Vec<_> = line.split_whitespace().collect();
    // Of `3 passed, 1 failed, 2 skipped`, the first two: skipped tests did
    // not run.
    let ran = |words: &[&str]| -> Option<i64> {
        let counts: Vec<_> = words
            .windows(2)
            .filter_map(|pair| {
                let what = pair[1].trim_matches([',', ';', '.']);
                let count = number(pair[0])?;
                match what {
                    "passed" | "failed" | "error" | "errors" | "xpassed" | "xfailed" => Some(count),
                    "skipped" | "todo" | "ignored" | "deselected" => Some(0),
                    _ => None,
                }
            })
            .collect();
        (!counts.is_empty()).then(|| counts.iter().sum())
    };
    // unittest: `OK (skipped=2)`, `FAILED (failures=1, skipped=2)`
    if line.starts_with("OK (") || line.starts_with("FAILED (") {
        let skipped = line.split_once("skipped=")?.1;
        let end = skipped.find([',', ')'])?;
        return skipped[..end].parse().ok().map(|skipped: i64| -skipped);
    }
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
        ["No", "test" | "tests", what, ..]
            if what.starts_with("files") || what.starts_with("found") =>
        {
            Some(0)
        }
        // Node: `# tests 5` or `ℹ tests 5`
        ["#" | "\u{2139}", "tests", count] => number(count),
        ["#" | "\u{2139}", "skipped" | "todo", count] => number(count).map(|count| -count),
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
    // Jest: `● suite › test`; Node: `✖ test (1.2ms)`
    if let Some(name) = line.strip_prefix("\u{25cf} ") {
        let is_test = !name.starts_with("Console") && !name.ends_with(':');
        return is_test.then_some(name);
    }
    if let Some(name) = line.strip_prefix("\u{2716} ") {
        let name = match name.rsplit_once(" (") {
            Some((name, time)) if time.ends_with("ms)") => name,
            _ => name,
        };
        return (!name.ends_with(':')).then_some(name);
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
        || line.starts_with("\u{25cf} ") && failing(line).is_some()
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
            ("2 skipped in 0.01s", 0),
            ("===== 3 deselected in 0.01s =====", 0),
            ("Ran 2 tests in 0.000s\n\nOK (skipped=2)", 0),
            ("Ran 5 tests in 0.1s\n\nFAILED (failures=1, skipped=2)", 3),
            ("      Tests  1 skipped (1)", 0),
            ("Tests:       1 skipped, 1 total", 0),
            ("No tests found, exiting with code 0", 0),
            (
                "\u{2139} tests 3\n\u{2139} pass 1\n\u{2139} skipped 1\n\u{2139} todo 1",
                1,
            ),
            ("\u{2139} tests 1\n\u{2139} pass 0\n\u{2139} skipped 1", 0),
            (
                "web test:       Tests  12 passed (12)\nui test: No test files found",
                12,
            ),
            ("ui test: No test files found, exiting with code 0", 0),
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
            "ok  \texample.com/shop\t0.012s\ntest result: ok. 0 passed; 0 failed",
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
            ("  \u{25cf} prices \u{203a} adds", "prices \u{203a} adds"),
            ("\u{2716} adds two (1.25ms)", "adds two"),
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
            "\u{2716} failing tests:",
            "  \u{25cf} Console",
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
        // Jest puts the values after the test's name, among empty lines.
        let jest = "FAIL ./a.test.js\n  \u{25cf} adds\n\n    expect(received).toBe(expected)\n\n    \
                    Expected: 3\n    Received: 2\n\n      at Object.toBe (a.test.js:1:1)\n";
        assert_eq!(
            Findings::read(jest).first_error[..4],
            [
                "  \u{25cf} adds",
                "    expect(received).toBe(expected)",
                "    Expected: 3",
                "    Received: 2"
            ]
        );
        let wide = Findings::read(&format!("error: {}", "x".repeat(5000)));
        assert_eq!(wide.first_error[0].len(), 240);
    }
}
