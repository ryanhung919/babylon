//! `doctor`'s check that Claude Code adds no attribution to commits or pull
//! requests, which runs at session start too. The verdicts are written by
//! hand from Claude Code's settings reference.

use std::fs;

use serde_json::Value;

use super::support::{self, INSTALL_RECORD};
use super::{assert_healthy, assert_session_start_silent, doctor, healthy, notice, section};

/// The user-level settings with `own` for the owner's settings on
/// attribution: none, or keys that end with a comma.
fn settings_with(own: &str) -> String {
    let theirs = r#""attribution": { "commit": "", "pr": "" },"#;
    assert!(support::managed_settings().contains("\"attribution\""));
    let hooks = support::MANAGED_HOOKS.replace(theirs, own);
    let mut settings: Value = serde_json::from_str(&hooks).expect("JSON");
    settings["statusLine"] = serde_json::from_str(support::MANAGED_STATUSLINE).expect("JSON");
    settings.to_string()
}

const COMMITS: Option<(&str, &str)> = Some(("commits", "`attribution.commit`"));
const PULL_REQUESTS: Option<(&str, &str)> = Some(("pull requests", "`attribution.pr`"));
const BOTH: Option<(&str, &str)> = Some((
    "commits and pull requests",
    "`attribution.commit` and `attribution.pr`",
));

/// Each setting, and what Claude Code adds with it to what, by which keys.
#[rustfmt::skip]
const SETTINGS: &[(&str, Option<(&str, &str)>)] = &[
    // Nothing is set: both have a default text.
    ("", BOTH),
    (r#""attribution": {},"#, BOTH),
    (r#""attribution": {"sessionUrl": false},"#, BOTH),
    (r#""attribution": {"commit": "", "pr": ""},"#, None),
    (r#""attribution": false,"#, None),
    (r#""attribution": {"commit": ""},"#, PULL_REQUESTS),
    (r#""attribution": {"pr": ""},"#, COMMITS),
    (r#""attribution": {"commit": "Co-Authored-By: Claude", "pr": ""},"#, COMMITS),
    (r#""attribution": {"commit": "a", "pr": "b"},"#, BOTH),
    // The older setting, which one text of the newer one overrules.
    (r#""includeCoAuthoredBy": false,"#, None),
    (r#""includeCoAuthoredBy": true,"#, BOTH),
    (r#""includeCoAuthoredBy": false, "attribution": {},"#, None),
    (r#""includeCoAuthoredBy": false, "attribution": {"commit": ""},"#, PULL_REQUESTS),
    (r#""includeCoAuthoredBy": false, "attribution": {"pr": "b"},"#, BOTH),
    (r#""includeCoAuthoredBy": true, "attribution": {"commit": "", "pr": ""},"#, None),
    // Values that are none of Claude Code's.
    (r#""attribution": true,"#, BOTH),
    (r#""attribution": null,"#, BOTH),
    (r#""attribution": "",  "includeCoAuthoredBy": "false","#, BOTH),
    (r#""attribution": ["commit", "pr"],"#, BOTH),
    (r#""attribution": {"commit": null, "pr": 0},"#, BOTH),
];

#[test]
fn settings_that_would_add_attribution_fail_with_the_ones_that_end_it() {
    let (home, _) = healthy();
    for (own, added) in SETTINGS {
        let settings = settings_with(own);
        let path = home.claude_settings(&settings);
        let Some((to, keys)) = added else {
            assert_healthy(&home);
            assert_session_start_silent(&home);
            continue;
        };
        let problem = format!(
            "Claude Code adds its attribution to {to}: {} does not set {keys} to \"\"",
            path.display()
        );
        let out = doctor(&home, &[]);
        assert_eq!(
            section(&out, "claude-attribution"),
            format!(
                "FAIL  claude-attribution\n      problem: {problem}\n      \
                 fix: only the owner can act: set {keys} to \"\" in {}",
                path.display()
            ),
            "{own}"
        );
        assert_eq!(out.code, Some(1), "{own}");
        assert!(
            out.stdout
                .ends_with("unhealthy: 1 of 14 checks failed (claude-attribution)\n"),
            "{own}: {}",
            out.stdout
        );
        // The session-start notice carries it as any other problem.
        assert_eq!(
            notice(&home),
            format!(
                "Babylon is unhealthy (claude-attribution): {problem}. \
                 `~/.local/bin/babylon doctor` says what is wrong and what fixes it."
            ),
            "{own}"
        );
        // It only reads: the setting is the owner's.
        assert_eq!(fs::read_to_string(&path).expect("read"), settings);
    }
}

/// With no file Claude Code adds both. One that is cut off or no JSON is
/// reported once, by the hooks check.
#[test]
fn missing_settings_add_attribution_and_damaged_ones_are_the_hooks_checks_to_report() {
    let (home, _) = healthy();
    let path = home.join(".claude/settings.json");
    for damaged in ["", "{ \"attribution\": ", "\u{0}", "not json"] {
        home.claude_settings(damaged);
        let out = doctor(&home, &[]);
        assert_eq!(
            section(&out, "claude-attribution"),
            "ok    claude-attribution",
            "{damaged:?}"
        );
        assert!(section(&out, "claude-hooks").starts_with("FAIL"));
    }
    home.claude_settings("[]");
    let out = doctor(&home, &[]);
    assert!(section(&out, "claude-attribution").starts_with("FAIL"));

    fs::remove_file(&path).expect("remove the settings");
    let out = doctor(&home, &[]);
    let text = section(&out, "claude-attribution");
    assert!(text.contains("to commits and pull requests: "), "{text}");

    // Babylon not installed: that is the one thing to report.
    fs::remove_file(home.join(INSTALL_RECORD)).expect("remove the record");
    let out = doctor(&home, &[]);
    assert_eq!(
        section(&out, "claude-attribution"),
        "ok    claude-attribution"
    );
}
