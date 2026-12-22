//! The `codex-hooks` check (ADR 0021): where `~/.codex` exists and Babylon
//! is installed, `~/.codex/hooks.json` holds one managed hook entry for
//! each row of Codex's hook table, and `~/.codex/config.toml` holds the
//! owner's approval of each where it stands. Codex skips an entry it has no
//! trust record for, without a word, so this check is what says so. It
//! reads files only, and runs at session start in every provider's session.
//!
//! Babylon never writes a trust record. The ones here are written into the
//! temporary home as the owner's approval in Codex would write them. Every
//! expected text is written by hand.

use std::fs;
use std::path::Path;

use serde_json::Value;

use super::support::{self, Home, Outcome};
use super::{ALL_OK, DEADLINE, assert_healthy, doctor, healthy, notice, section, session_start};

const HOOKS: &str = ".codex/hooks.json";
const CONFIG: &str = ".codex/config.toml";

/// The hooks file install creates where there is none: Babylon's two
/// entries, each the first group of its event.
const MANAGED: &str = include_str!("../fixtures/hooks-file/created.json");

/// Babylon's two groups, each as one line of JSON.
const PRE_TOOL_USE: &str = r#"{"matcher": "*", "hooks": [{"type": "command", "command": "~/.local/bin/babylon hook codex", "timeout": 5, "onFailure": "block"}]}"#;
const SESSION_START: &str = r#"{"hooks": [{"type": "command", "command": "~/.local/bin/babylon hook codex", "timeout": 5}]}"#;

/// The group of every other lifecycle event of the hook table.
const LIFECYCLE: &str = SESSION_START;

/// A group of the owner's own.
const OWNERS: &str = r#"{"matcher": "Bash", "hooks": [{"type": "command", "command": "~/bin/audit", "timeout": 2}]}"#;

/// The trust record Codex keeps for the handler at `group`, `handler` of
/// `event` (in snake case) in the hooks file at `file`.
fn record(file: &Path, event: &str, group: usize, handler: usize) -> String {
    format!(
        "[hooks.state.\"{}:{event}:{group}:{handler}\"]\n\
         trusted_hash = \"sha256:1111111111111111111111111111111111111111111111111111111111111111\"\n",
        file.display()
    )
}

/// The trust record of each lifecycle entry at `group` and `handler` in the
/// hooks file at `file`.
fn lifecycle_records(file: &Path, group: usize, handler: usize) -> String {
    ["session_start", "session_end", "pre_model_request", "stop"]
        .map(|event| record(file, event, group, handler))
        .join("\n")
}

/// Trust records for every entry of [`MANAGED`] in `home`.
fn all_trusted(home: &Home) -> String {
    let file = home.join(HOOKS);
    format!(
        "{}\n{}",
        record(&file, "pre_tool_use", 0, 0),
        lifecycle_records(&file, 0, 0)
    )
}

/// Gives `home` a Codex whose hooks file holds Babylon's entries, approved
/// by the owner, and returns the trust records, for a test that writes
/// `config.toml` again.
pub(super) fn approved_codex_hooks(home: &Home) -> String {
    home.write(HOOKS, MANAGED);
    let records = all_trusted(home);
    home.write(CONFIG, &records);
    records
}

/// The section `doctor` printed for `codex-hooks` when it fails with these
/// problems, each with its fix.
pub(super) fn failure(problems: &[(&str, &str)]) -> String {
    let mut text = "FAIL  codex-hooks".to_string();
    for (problem, fix) in problems {
        text.push_str(&format!("\n      problem: {problem}\n      fix: {fix}"));
    }
    text
}

/// What only the owner can do about an entry Codex does not trust.
const APPROVE: &str =
    "only the owner can act: run `CODEX_HOME=~/.codex codex` and choose \"Trust all and continue\"";

/// The problem for entries with no trust record: `events` as the check
/// lists them, and `plural` when there is more than one.
fn untrusted(home: &Home, events: &str, plural: bool) -> String {
    let (entry, it) = if plural {
        ("entries", "them")
    } else {
        ("entry", "it")
    };
    format!(
        "Codex skips the managed hook {entry} for {events} in {}: {} holds no trust record for \
         {it}",
        home.join(HOOKS).display(),
        home.join(CONFIG).display()
    )
}

/// The session-start hook as Codex runs it, in `Projects/dragunov`, and its
/// answer without the project index.
pub(super) fn codex_session_start(home: &Home) -> Outcome {
    let cwd = home.join("Projects/dragunov");
    let payload = fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/codex/0.179.0/session-start.json"
    ))
    .expect("read fixture")
    .replace("{CWD}", cwd.to_str().expect("UTF-8"))
    .replace("{HOME}", home.path().to_str().expect("UTF-8"));
    home.babylon(["hook", "codex"])
        .env("PATH", home.join("stubs"))
        .stdin(payload)
        .run_within(DEADLINE)
        .without_index()
}

/// The one-line context of the session-start notice in a Codex session.
pub(super) fn codex_notice(home: &Home) -> String {
    let out = codex_session_start(home);
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    assert_eq!(out.stdout.lines().count(), 1, "{out:?}");
    let json: Value = serde_json::from_str(&out.stdout).expect("one JSON line");
    json["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("additionalContext")
        .to_string()
}

/// The check passes. The rest of `doctor` is not looked at: a home with
/// Codex in it and no statusline of Babylon's fails `codex-statusline`.
#[track_caller]
fn assert_passes(home: &Home) {
    let out = doctor(home, &[]);
    assert_eq!(section(&out, "codex-hooks"), "ok    codex-hooks", "{out:?}");
}

#[track_caller]
fn assert_both_session_starts_silent(home: &Home) {
    for out in [
        session_start(home, &home.join("Projects/dragunov")),
        codex_session_start(home),
    ] {
        assert_eq!(
            (out.code, out.stdout.as_str(), out.stderr.as_str()),
            (Some(0), "", ""),
            "{out:?}"
        );
    }
}

#[test]
fn entries_the_owner_approved_pass_in_doctor_and_at_every_providers_session_start() {
    let (home, _) = healthy();
    let records = approved_codex_hooks(&home);
    // A statusline selection of the owner's, which `codex-statusline`
    // passes, so that the whole of `doctor` can be compared.
    let owners = "[tui]\nstatus_line_provider = { server = \"work\", tool = \"usage\" }\n";
    home.write(CONFIG, &format!("{owners}\n{records}"));
    let before = home.files();

    let out = doctor(&home, &[]);

    assert_eq!((out.stdout.as_str(), out.code), (ALL_OK, Some(0)));
    // Right after the check on Claude Code's entries.
    let names: Vec<&str> = out
        .stdout
        .lines()
        .filter_map(|line| line.strip_prefix("ok    "))
        .collect();
    assert_eq!(&names[2..4], ["claude-hooks", "codex-hooks"]);
    assert_both_session_starts_silent(&home);
    // The check only reads: nothing in the home was written, a trust
    // record least of all. The two starts left what every start does, the
    // mark of the epoch it began (ADR 0006).
    let mut changes = support::changes(&before, &home.files());
    changes.retain(|change| !change.contains(".local/state/babylon/agents"));
    assert_eq!(changes, [] as [&str; 0]);

    // Hooks turned on by name, and a record that says the entry is on,
    // change nothing.
    home.write(
        CONFIG,
        &format!(
            "model = \"gpt-5.5\"\n\n{owners}\n[features]\nhooks = true\n\n{}",
            records.replace("trusted_hash", "enabled = true\ntrusted_hash")
        ),
    );
    assert_healthy(&home);
    assert_both_session_starts_silent(&home);
}

#[test]
fn without_codex_or_without_babylon_installed_the_check_says_nothing() {
    // No `~/.codex`: install registers nothing there, so nothing is owed.
    let (home, _) = healthy();
    assert_healthy(&home);

    // Codex there, its entry written another way and nothing trusted, but
    // Babylon not installed: nothing of Babylon's is missing from Codex.
    home.write(
        HOOKS,
        r#"{"hooks": {"Stop": [{"hooks": [{"type": "command", "command": "babylon hook codex"}]}]}}"#,
    );
    home.write(CONFIG, "[features]\nhooks = false\n");
    fs::remove_file(home.join(support::INSTALL_RECORD)).expect("remove the record");
    let out = doctor(&home, &[]);
    assert_eq!(section(&out, "codex-hooks"), "ok    codex-hooks");
}

#[test]
fn an_entry_missing_repeated_or_written_another_way_fails_with_the_fix_and_is_not_asked_for_trust()
{
    let (home, checkout) = healthy();
    let hooks = home.join(HOOKS);
    let hooks = hooks.display();
    let install = format!("run `cd {} && just install`", checkout.display());

    // Codex installed, and no hooks file yet.
    home.folder(".codex");
    let out = doctor(&home, &[]);
    assert_eq!(
        section(&out, "codex-hooks"),
        failure(&[
            (
                &format!("{hooks} has no managed hook entry for `PreToolUse`"),
                &install
            ),
            (
                &format!("{hooks} has no managed hook entry for `SessionStart`"),
                &install
            ),
            (
                &format!("{hooks} has no managed hook entry for `SessionEnd`"),
                &install
            ),
            (
                &format!("{hooks} has no managed hook entry for `PreModelRequest`"),
                &install
            ),
            (
                &format!("{hooks} has no managed hook entry for `Stop`"),
                &install
            ),
        ])
    );
    assert_eq!(out.code, Some(1));
    assert!(
        out.stdout
            .ends_with("unhealthy: 2 of 14 checks failed (codex-hooks, codex-statusline)\n"),
        "{}",
        out.stdout
    );

    // Two entries for one event, another timeout than the hook table's for
    // the other, and Babylon's command under a spelling of the owner's.
    // None is as install writes it, so none is said to lack a trust record:
    // install changes each, and the approval is owed for what it writes.
    let absolute = format!("{}/.local/bin/babylon hook codex", home.path().display());
    home.write(
        HOOKS,
        &format!(
            r#"{{"hooks": {{
              "PreToolUse": [{PRE_TOOL_USE}, {OWNERS}, {PRE_TOOL_USE}],
              "SessionStart": [{}],
              "Interrupt": [{{"hooks": [{{"type": "command", "command": "{absolute}"}}]}}]
            }}}}"#,
            SESSION_START.replace("\"timeout\": 5", "\"timeout\": 9")
        ),
    );
    assert_eq!(
        section(&doctor(&home, &[]), "codex-hooks"),
        failure(&[
            (
                &format!("{hooks} holds 2 managed hook entries for `PreToolUse`"),
                &format!("{install}, which keeps one")
            ),
            (
                &format!(
                    "the managed hook entry for `SessionStart` in {hooks} has another matcher, \
                     timeout or failure rule than Babylon's hook table"
                ),
                &install
            ),
            (
                &format!("{hooks} has no managed hook entry for `SessionEnd`"),
                &install
            ),
            (
                &format!("{hooks} has no managed hook entry for `PreModelRequest`"),
                &install
            ),
            (
                &format!("{hooks} has no managed hook entry for `Stop`"),
                &install
            ),
            (
                &format!(
                    "{hooks} runs `babylon hook` for `Interrupt` as `{absolute}`, a spelling no \
                     `babylon install` or `uninstall` recognises as a managed hook entry, so it \
                     outlives both"
                ),
                &format!(
                    "delete that handler from {hooks}; Babylon only ever changes a handler whose \
                     command is exactly `~/.local/bin/babylon hook codex`"
                )
            ),
        ])
    );
}

#[test]
fn a_hooks_file_that_cannot_be_read_fails_with_what_to_repair() {
    let (home, _) = healthy();
    let hooks = home.join(HOOKS);
    let repair = format!(
        "\n      fix: repair {} so that it is valid JSON",
        hooks.display()
    );
    approved_codex_hooks(&home);

    home.write(HOOKS, "{\"hooks\": {\n");
    let out = doctor(&home, &[]);
    let text = section(&out, "codex-hooks");
    assert!(
        text.starts_with(&format!(
            "FAIL  codex-hooks\n      problem: cannot read the Codex hooks file: {} is not valid \
             JSON: ",
            hooks.display()
        )),
        "{text}"
    );
    assert!(text.ends_with(&repair), "{text}");
    assert_eq!(text.matches("problem: ").count(), 1, "{text}");
    assert_eq!(out.code, Some(1));

    // Not a file at all.
    fs::remove_file(&hooks).expect("remove the hooks file");
    home.folder(HOOKS);
    assert_eq!(
        section(&doctor(&home, &[]), "codex-hooks"),
        format!(
            "FAIL  codex-hooks\n      problem: cannot read the Codex hooks file: {} is not a \
             regular file{repair}",
            hooks.display()
        )
    );
}

#[test]
fn an_entry_with_no_trust_record_where_it_stands_fails_and_only_the_owner_can_fix_it() {
    let (home, _) = healthy();
    let file = home.join(HOOKS);
    home.write(HOOKS, MANAGED);
    let all = failure(&[(
        &untrusted(
            &home,
            "`PreToolUse`, `SessionStart`, `SessionEnd`, `PreModelRequest` and `Stop`",
            true,
        ),
        APPROVE,
    )]);
    let all_but_pre_tool_use = failure(&[(
        &untrusted(
            &home,
            "`SessionStart`, `SessionEnd`, `PreModelRequest` and `Stop`",
            true,
        ),
        APPROVE,
    )]);

    // No configuration file: Codex has been told to trust nothing.
    let out = doctor(&home, &[]);
    assert_eq!(section(&out, "codex-hooks"), all);
    assert_eq!(out.code, Some(1));

    // A configuration with no record in it.
    home.write(CONFIG, "model = \"gpt-5.5\"\n");
    assert_eq!(section(&doctor(&home, &[]), "codex-hooks"), all);

    // One entry approved: the problem names the others.
    home.write(CONFIG, &record(&file, "pre_tool_use", 0, 0));
    assert_eq!(
        section(&doctor(&home, &[]), "codex-hooks"),
        all_but_pre_tool_use
    );

    // A record at another position, one for another hooks file, and one
    // under the event's name as the hooks file spells it: none stands where
    // the entry does.
    for stray in [
        record(&file, "session_start", 1, 0),
        record(&file, "session_start", 0, 1),
        record(&home.join("elsewhere/hooks.json"), "session_start", 0, 0),
        record(&file, "SessionStart", 0, 0),
    ] {
        home.write(
            CONFIG,
            &format!("{}\n{stray}", record(&file, "pre_tool_use", 0, 0)),
        );
        assert_eq!(
            section(&doctor(&home, &[]), "codex-hooks"),
            all_but_pre_tool_use,
            "{stray}"
        );
    }

    // A record that holds no hash is no approval.
    home.write(
        CONFIG,
        &format!(
            "{}\n{}",
            record(&file, "pre_tool_use", 0, 0),
            lifecycle_records(&file, 0, 0)
                .lines()
                .next()
                .expect("the table's header")
        ),
    );
    assert_eq!(
        section(&doctor(&home, &[]), "codex-hooks"),
        all_but_pre_tool_use
    );

    // Approved, all.
    home.write(CONFIG, &all_trusted(&home));
    assert_passes(&home);
}

#[test]
fn trust_is_looked_up_at_the_position_the_entry_has_among_the_owners_groups_and_handlers() {
    let (home, _) = healthy();
    let file = home.join(HOOKS);
    // Babylon's group last of three under `PreToolUse`, as install writes
    // it; under `SessionStart`, Babylon's handler second in a group it
    // shares with one of the owner's.
    home.write(
        HOOKS,
        &format!(
            r#"{{"hooks": {{
              "PreToolUse": [{OWNERS}, {OWNERS}, {PRE_TOOL_USE}],
              "SessionStart": [{{"hooks": [
                {{"type": "command", "command": "~/bin/greet"}},
                {{"type": "command", "command": "~/.local/bin/babylon hook codex", "timeout": 5}}
              ]}}],
              "SessionEnd": [{LIFECYCLE}],
              "PreModelRequest": [{LIFECYCLE}],
              "Stop": [{LIFECYCLE}]
            }}}}"#
        ),
    );

    // Records for the owner's own hooks, at the first positions, approve
    // nothing of Babylon's.
    home.write(
        CONFIG,
        &format!(
            "{}\n{}\n{}",
            record(&file, "pre_tool_use", 0, 0),
            record(&file, "pre_tool_use", 1, 0),
            lifecycle_records(&file, 0, 0)
        ),
    );
    assert_eq!(
        section(&doctor(&home, &[]), "codex-hooks"),
        failure(&[(
            &untrusted(&home, "`PreToolUse` and `SessionStart`", true),
            APPROVE
        )])
    );

    home.write(
        CONFIG,
        &format!(
            "{}\n{}",
            record(&file, "pre_tool_use", 2, 0),
            [
                record(&file, "session_start", 0, 1),
                record(&file, "session_end", 0, 0),
                record(&file, "pre_model_request", 0, 0),
                record(&file, "stop", 0, 0)
            ]
            .join("\n")
        ),
    );
    assert_passes(&home);
}

#[test]
fn a_record_keyed_by_the_hooks_files_real_path_counts_when_the_file_is_a_symlink() {
    let (home, _) = healthy();
    let real = home.write("dotfiles/codex-hooks.json", MANAGED);
    home.folder(".codex");
    home.symlink(&real, HOOKS);
    let real = fs::canonicalize(&real).expect("the real path");
    assert_ne!(real, home.join(HOOKS));

    // Keyed by the path through the symlink.
    home.write(CONFIG, &all_trusted(&home));
    assert_passes(&home);

    // Keyed by the path the symlink leads to.
    home.write(
        CONFIG,
        &format!(
            "{}\n{}",
            record(&real, "pre_tool_use", 0, 0),
            lifecycle_records(&real, 0, 0)
        ),
    );
    assert_passes(&home);
}

/// On the response-boundary events, which decide when an instruction
/// counts as delivered, an entry changed, never approved or turned off is
/// reported as on any other.
#[test]
fn a_boundary_entry_changed_unapproved_or_turned_off_fails() {
    let (home, _) = healthy();
    let file = home.join(HOOKS);
    let approved = all_trusted(&home);
    for (event, key) in [("PreModelRequest", "pre_model_request"), ("Stop", "stop")] {
        // Codex skips `PreModelRequest` with this key, and a failing `Stop`
        // hook with it would send the agent back to work.
        let mut changed: serde_json::Value = serde_json::from_str(MANAGED).expect("JSON");
        changed["hooks"][event][0]["hooks"][0]["onFailure"] = "block".into();
        let its_record = record(&file, key, 0, 0);
        for (case, hooks, config) in [
            ("changed", changed.to_string(), approved.clone()),
            (
                "unapproved",
                MANAGED.to_string(),
                approved.replace(&its_record, ""),
            ),
            (
                "turned off",
                MANAGED.to_string(),
                approved.replace(&its_record, &format!("{its_record}enabled = false\n")),
            ),
        ] {
            home.write(HOOKS, &hooks);
            home.write(CONFIG, &config);
            let text = section(&doctor(&home, &[]), "codex-hooks");
            assert!(text.starts_with("FAIL"), "{event}, {case}: {text}");
            assert_eq!(text.matches("problem: ").count(), 1, "{case}: {text}");
            assert!(text.contains(&format!("`{event}`")), "{case}: {text}");
        }
    }
}

#[test]
fn an_approved_entry_the_owner_turned_off_fails_and_names_the_record() {
    let (home, _) = healthy();
    let file = home.join(HOOKS);
    home.write(HOOKS, MANAGED);
    home.write(
        CONFIG,
        &format!(
            "{}enabled = false\n\n{}",
            record(&file, "pre_tool_use", 0, 0),
            lifecycle_records(&file, 0, 0)
        ),
    );

    let out = doctor(&home, &[]);

    assert_eq!(
        section(&out, "codex-hooks"),
        failure(&[(
            &format!(
                "Codex skips the managed hook entry for `PreToolUse` in {}: its trust record \
                 in {} has `enabled = false`",
                file.display(),
                home.join(CONFIG).display()
            ),
            &format!(
                "only the owner can act: remove `enabled = false` from \
                 `[hooks.state.\"{}:pre_tool_use:0:0\"]` in {}",
                file.display(),
                home.join(CONFIG).display()
            )
        )])
    );
    assert_eq!(out.code, Some(1));

    // Both turned off: one problem, naming both records.
    home.write(
        CONFIG,
        &format!(
            "{}enabled = false\n\n{}enabled = false\n\n{}\n{}\n{}",
            record(&file, "pre_tool_use", 0, 0),
            record(&file, "session_start", 0, 0),
            record(&file, "session_end", 0, 0),
            record(&file, "pre_model_request", 0, 0),
            record(&file, "stop", 0, 0)
        ),
    );
    assert_eq!(
        section(&doctor(&home, &[]), "codex-hooks"),
        failure(&[(
            &format!(
                "Codex skips the managed hook entries for `PreToolUse` and `SessionStart` in \
                 {file}: their trust records in {config} have `enabled = false`",
                file = file.display(),
                config = home.join(CONFIG).display()
            ),
            &format!(
                "only the owner can act: remove `enabled = false` from \
                 `[hooks.state.\"{file}:pre_tool_use:0:0\"]` and \
                 `[hooks.state.\"{file}:session_start:0:0\"]` in {config}",
                file = file.display(),
                config = home.join(CONFIG).display()
            )
        )])
    );
}

#[test]
fn hooks_turned_off_for_all_of_codex_fail_though_every_entry_is_approved() {
    let (home, _) = healthy();
    let records = approved_codex_hooks(&home);
    home.write(CONFIG, &format!("[features]\nhooks = false\n\n{records}"));

    let out = doctor(&home, &[]);

    assert_eq!(
        section(&out, "codex-hooks"),
        failure(&[(
            &format!(
                "{config} has `hooks = false` under `[features]`, which turns every hook off, \
                 so Codex skips the managed hook entries in {}",
                home.join(HOOKS).display(),
                config = home.join(CONFIG).display()
            ),
            &format!(
                "only the owner can act: remove `hooks = false` from `[features]` in {}",
                home.join(CONFIG).display()
            )
        )])
    );
    assert_eq!(out.code, Some(1));
}

#[test]
fn hooks_turned_off_under_the_former_name_of_the_switch_fail_the_same_way() {
    let (home, _) = healthy();
    let records = approved_codex_hooks(&home);
    home.write(
        CONFIG,
        &format!("[features]\ncodex_hooks = false\n\n{records}"),
    );

    let out = doctor(&home, &[]);

    assert_eq!(
        section(&out, "codex-hooks"),
        failure(&[(
            &format!(
                "{config} has `codex_hooks = false` under `[features]`, which turns every hook off, \
                 so Codex skips the managed hook entries in {}",
                home.join(HOOKS).display(),
                config = home.join(CONFIG).display()
            ),
            &format!(
                "only the owner can act: remove `codex_hooks = false` from `[features]` in {}",
                home.join(CONFIG).display()
            )
        )])
    );
    assert_eq!(out.code, Some(1));
}

#[test]
fn a_configuration_that_cannot_be_read_is_reported_as_unreadable_not_as_no_trust() {
    let (home, _) = healthy();
    let config = home.join(CONFIG);
    let records = approved_codex_hooks(&home);
    let cannot = format!(
        "FAIL  codex-hooks\n      problem: cannot read {}, where Codex keeps its trust records: ",
        config.display()
    );
    let repair = format!(
        "\n      fix: repair {} so that it is valid TOML",
        config.display()
    );

    // Not TOML.
    home.write(CONFIG, &format!("model = [\n{records}"));
    let out = doctor(&home, &[]);
    let text = section(&out, "codex-hooks");
    assert!(
        text.starts_with(&format!("{cannot}it is not valid TOML (")),
        "{text}"
    );
    assert!(text.ends_with(&repair), "{text}");
    assert_eq!(text.matches("problem: ").count(), 1, "{text}");
    assert_eq!(out.code, Some(1));

    // Not text.
    fs::write(&config, [b'#', 0xff, 0xfe, b'\n']).expect("write bytes");
    assert_eq!(
        section(&doctor(&home, &[]), "codex-hooks"),
        format!("{cannot}it is not UTF-8 text{repair}")
    );

    // Not a file.
    fs::remove_file(&config).expect("remove the configuration");
    home.folder(CONFIG);
    assert_eq!(
        section(&doctor(&home, &[]), "codex-hooks"),
        format!("{cannot}{} is not a regular file{repair}", config.display())
    );
}

#[test]
fn the_session_start_notice_carries_the_check_in_a_claude_code_session_and_in_a_codex_one() {
    let (home, _) = healthy();
    home.write(HOOKS, MANAGED);
    // One line, written by hand: the check's name, its first problem, and
    // the command that says the rest.
    let expected = format!(
        "Babylon is unhealthy (codex-hooks): Codex skips the managed hook entries for \
         `PreToolUse`, `SessionStart`, `SessionEnd`, `PreModelRequest` and `Stop` in {}: {} holds no trust record for them. \
         `~/.local/bin/babylon doctor` says what is wrong and what fixes it.",
        home.join(HOOKS).display(),
        home.join(CONFIG).display()
    );

    assert_eq!(notice(&home), expected);
    assert_eq!(codex_notice(&home), expected);

    // Approved, neither session hears of it.
    home.write(CONFIG, &all_trusted(&home));
    assert_both_session_starts_silent(&home);
}

/// Runs `doctor` and both providers' session starts over `home` as it
/// stands, and returns `doctor`'s section for the check. None of them may
/// crash: a session-start hook that died would say nothing at all, and
/// `doctor` would leave the owner with a panic for a report.
#[track_caller]
fn checked_without_a_crash(home: &Home, what: &str) -> String {
    let out = doctor(home, &[]);
    assert!(
        matches!(out.code, Some(0 | 1)) && out.stderr.is_empty(),
        "{what}: {out:?}"
    );
    assert!(
        out.stdout.contains(" of 14 checks failed (") || out.stdout.ends_with(ALL_OK),
        "{what}: {out:?}"
    );
    for start in [
        session_start(home, &home.join("Projects/dragunov")),
        codex_session_start(home),
    ] {
        assert_eq!(
            (start.code, start.stderr.as_str()),
            (Some(0), ""),
            "{what}: {start:?}"
        );
        assert!(start.stdout.lines().count() <= 1, "{what}: {start:?}");
    }
    section(&out, "codex-hooks")
}

#[test]
fn no_shape_of_hooks_file_or_configuration_crashes_the_check() {
    let (home, _) = healthy();
    let file = home.join(HOOKS);
    let key = format!("{}:pre_tool_use:0:0", file.display());
    let lifecycle_records = lifecycle_records(&file, 0, 0);
    home.folder(".codex");

    // Hooks files that are JSON and hold no entry where one is looked for.
    home.write(CONFIG, &all_trusted(&home));
    for hooks in [
        "null",
        "[]",
        "3",
        "{}",
        r#"{"hooks": []}"#,
        r#"{"hooks": "none"}"#,
        r#"{"hooks": {"PreToolUse": {}, "SessionStart": 3}}"#,
        r#"{"hooks": {"PreToolUse": [null, 3, "x", [], {"hooks": "x"}, {"hooks": {}}]}}"#,
        r#"{"hooks": {"PreToolUse": [{"hooks": [null, 3, [], {"command": 5}, {"command": null}]}]}}"#,
    ] {
        home.write(HOOKS, hooks);
        let text = checked_without_a_crash(&home, hooks);
        assert!(
            text.contains("has no managed hook entry for `PreToolUse`")
                && text.contains("has no managed hook entry for `SessionStart`"),
            "{hooks}: {text}"
        );
    }
    // Hooks files that are not JSON at all.
    for bytes in [
        &b""[..],
        b"\xff\xfe",
        b"{\"hooks\": {\"PreToolUse\": [",
        b"\0",
    ] {
        fs::write(&file, bytes).expect("write bytes");
        let text = checked_without_a_crash(&home, &format!("{bytes:?}"));
        assert!(
            text.contains("cannot read the Codex hooks file"),
            "{bytes:?}: {text}"
        );
    }

    // Configurations that are TOML and hold no approval where one is looked
    // for: each leaves `PreToolUse` without a trust record, and none turns
    // anything off.
    home.write(HOOKS, MANAGED);
    for config in [
        String::new(),
        "hooks = 3\n".to_string(),
        "hooks = []\n".to_string(),
        "[hooks]\nstate = \"all\"\n".to_string(),
        "[[hooks.state]]\nname = 1\n".to_string(),
        format!("[hooks.state]\n\"{key}\" = 3\n"),
        format!("[hooks.state]\n\"{key}\" = [\"trusted_hash\"]\n"),
        format!("[hooks.state.\"{key}\"]\ntrusted_hash = 5\n"),
        format!("[hooks.state.\"{key}\"]\ntrusted_hash = [\"sha256:11\"]\n"),
        format!("features = false\n[hooks.state.\"{key}\"]\nenabled = \"yes\"\n"),
        format!("[features]\nhooks = \"off\"\n[hooks.state.\"{key}\"]\nenabled = false\n"),
    ] {
        home.write(CONFIG, &config);
        let text = checked_without_a_crash(&home, &config);
        assert!(
            text.contains("Codex skips the managed hook entries for `PreToolUse`, ")
                && text.contains("holds no trust record for them"),
            "{config}: {text}"
        );
        assert_eq!(text.matches("problem: ").count(), 1, "{config}: {text}");
    }
    // An `enabled` that is not `false` turns nothing off.
    home.write(
        CONFIG,
        &format!(
            "{}enabled = 0\n\n{lifecycle_records}",
            record(&file, "pre_tool_use", 0, 0)
        ),
    );
    assert_eq!(
        checked_without_a_crash(&home, "enabled = 0"),
        "ok    codex-hooks"
    );
}

#[test]
fn a_hooks_file_with_a_top_level_key_codex_does_not_know_fails_since_codex_drops_the_file() {
    let (home, _) = healthy();
    approved_codex_hooks(&home);
    let file = home.join(HOOKS);
    let entries = MANAGED.trim().strip_prefix('{').expect("an object");

    // The two keys Codex knows.
    home.write(HOOKS, &format!("{{\"description\": \"mine\",{entries}"));
    assert_passes(&home);
    assert_both_session_starts_silent(&home);

    // One it does not: the entries are there and approved, and none runs.
    home.write(HOOKS, &format!("{{\"version\": 1,{entries}"));
    assert_eq!(
        section(&doctor(&home, &[]), "codex-hooks"),
        failure(&[(
            &format!(
                "{} has the top-level key `version`, and Codex drops a hooks file with any \
                 top-level key but `description` and `hooks`, so it runs no hook entry in it",
                file.display()
            ),
            &format!("only the owner can act: take it out of {}", file.display())
        )])
    );
    // Session start says so too, in either provider's session.
    for notice in [notice(&home), codex_notice(&home)] {
        assert!(
            notice.starts_with("Babylon is unhealthy (codex-hooks): ")
                && notice.contains("has the top-level key `version`"),
            "{notice}"
        );
    }

    // Several, one of them with a line break in its name.
    home.write(
        HOOKS,
        &format!("{{\"$schema\": \"x\", \"a\\nb\": null, \"description\": \"\",{entries}"),
    );
    assert_eq!(
        section(&doctor(&home, &[]), "codex-hooks"),
        failure(&[(
            &format!(
                "{} has the top-level keys `$schema` and `a b`, and Codex drops a hooks file \
                 with any top-level key but `description` and `hooks`, so it runs no hook \
                 entry in it",
                file.display()
            ),
            &format!(
                "only the owner can act: take them out of {}",
                file.display()
            )
        )])
    );
}
