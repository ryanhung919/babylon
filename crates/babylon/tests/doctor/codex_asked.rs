//! The half of the `codex-hooks` check that asks Codex itself (ADR 0021).
//! Once the files give nothing to report, `babylon doctor` starts `codex
//! app-server` and asks it for its hook list, since only Codex can tell a
//! trust record that still matches its entry from one that does not.
//! Session start never asks.
//!
//! The `codex` here is always a stand-in on `PATH`, a shell script in the
//! temporary home: the real one is never started. What it answers is
//! written in the shape recorded from Codex 0.179.0, and every expected
//! text is written by hand.

use std::fs;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::codex_hooks::{approved_codex_hooks, codex_session_start, failure};
use super::support::Home;
use super::{doctor, healthy, section, session_start, stub};

/// The stand-in `codex`: an app server that answers `initialize`, reads
/// `initialized` and `hooks/list`, and prints the answer kept for the
/// folder `CODEX_HOME` names (by the folder's own name, or `default`).
/// Where `stubs/codex.asked` exists it notes there how it was started and
/// each line it was sent. It ends once it has answered. Asked for its
/// version, by the `codex-version` check, it answers and notes nothing.
const STAND_IN: &str = r#"[ "$1" = --version ] && { echo 'codex-cli 0.179.0'; exit 0; }
log="${0%/*}/codex.asked"
say() { [ -e "$log" ] && printf '%s\n' "$1" >> "$log"; }
say "started: CODEX_HOME=$CODEX_HOME cwd=$(pwd -P) arguments=$*"
[ "$1" = app-server ] || exit 64
IFS= read -r line; say "$line"
printf '%s\n' '{"id":1,"result":{"userAgent":"stand-in/0.179.0"}}'
IFS= read -r line; say "$line"
IFS= read -r line; say "$line"
answers="${0%/*}/../codex-answers"
answer="$answers/${CODEX_HOME##*/}"
[ -e "$answer" ] || answer="$answers/default"
/bin/cat "$answer""#;

/// What only the owner can do about an entry of `~/.codex/hooks.json` that
/// Codex does not trust.
const APPROVE: &str =
    "only the owner can act: run `CODEX_HOME=~/.codex codex` and choose \"Trust all and continue\"";

/// Where the stand-in notes what it was asked.
const ASKED: &str = "stubs/codex.asked";

/// One hook entry as Codex 0.179.0 lists it, running `command` for
/// `event` (`preToolUse`) from the hooks file at `source`.
fn listed_running(command: &str, source: &Path, event: &str, trust: &str, enabled: bool) -> Value {
    json!({
        "key": format!("{}:{event}:0:0", source.display()),
        "eventName": event,
        "handlerType": "command",
        "command": command,
        "async": false,
        "matcher": null,
        "timeoutSec": 5,
        "statusMessage": null,
        "additionalContextLimit": null,
        "sourcePath": source,
        "source": "user",
        "pluginId": null,
        "environmentId": null,
        "displayOrder": 0,
        "enabled": enabled,
        "isManaged": false,
        "currentHash": "sha256:474f1ed674966059b7fec340406523a3ddb46efec0aa54ad2c27b98499e4744b",
        "trustStatus": trust
    })
}

/// A managed hook entry as Codex lists it.
fn listed(source: &Path, event: &str, trust: &str, enabled: bool) -> Value {
    listed_running(
        "~/.local/bin/babylon hook codex",
        source,
        event,
        trust,
        enabled,
    )
}

/// The line Codex answers `hooks/list` with when it lists `hooks`.
fn answer(hooks: &[Value]) -> String {
    let answer = json!({
        "id": 2,
        "result": {"data": [{"cwd": "/somewhere", "hooks": hooks, "warnings": [], "errors": []}]}
    });
    format!("{answer}\n")
}

/// Makes the stand-in answer `text` when `CODEX_HOME` names a folder
/// called `folder`.
fn answers(home: &Home, folder: &str, text: &str) {
    home.write(&format!("codex-answers/{folder}"), text);
}

/// Puts the stand-in `codex` on the `PATH` the tests give `doctor`. Asked
/// about any folder, it lists both managed hook entries as trusted and on.
pub(super) fn trusting_codex(home: &Home) {
    stub(home, "codex", STAND_IN);
    let source = home.join(".codex/hooks.json");
    answers(
        home,
        "default",
        &answer(&[
            listed(&source, "preToolUse", "trusted", true),
            listed(&source, "sessionStart", "trusted", true),
            listed(&source, "sessionEnd", "trusted", true),
            listed(&source, "preModelRequest", "trusted", true),
            listed(&source, "stop", "trusted", true),
        ]),
    );
}

/// A healthy home with a Codex whose files hold Babylon's entries, approved
/// by the owner, and a note of what the stand-in `codex` is asked.
fn approved() -> Home {
    let (home, _) = healthy();
    approved_codex_hooks(&home);
    home.write(ASKED, "");
    home
}

/// The `codex-hooks` section of `doctor`.
fn checked(home: &Home) -> String {
    let out = doctor(home, &[]);
    assert!(
        matches!(out.code, Some(0 | 1)) && out.stderr.is_empty(),
        "{out:?}"
    );
    section(&out, "codex-hooks")
}

/// What `doctor` says when Codex could not be asked about `folder`.
fn could_not_ask(folder: &Path, why: &str) -> String {
    failure(&[(
        &format!(
            "could not ask Codex which hook entries it runs with `CODEX_HOME` set to {}: {why}",
            folder.display()
        ),
        "run `~/.local/bin/babylon doctor` again; if it says the same, start Codex and open \
         `/hooks`, which lists each hook entry and whether Codex trusts it",
    )])
}

/// The stand-in as a problem names it.
fn server(home: &Home) -> String {
    format!("`{} app-server`", home.join("stubs/codex").display())
}

#[test]
fn doctor_asks_codex_for_its_hook_list_and_session_start_never_does() {
    let home = approved();
    let folder = home.join(".codex");

    // Neither provider's session start starts a program.
    for out in [
        session_start(&home, &home.join("Projects/dragunov")),
        codex_session_start(&home),
    ] {
        assert_eq!((out.code, out.stdout.as_str()), (Some(0), ""), "{out:?}");
    }
    assert_eq!(home.read(ASKED), "");

    assert_eq!(checked(&home), "ok    codex-hooks");

    // One `codex app-server`, started in `~/.codex` with `CODEX_HOME`
    // naming it, sent the three messages in order.
    let asked = home.read(ASKED);
    let lines: Vec<&str> = asked.lines().collect();
    assert_eq!(lines.len(), 4, "{asked}");
    assert_eq!(
        lines[0],
        format!(
            "started: CODEX_HOME={} cwd={} arguments=app-server",
            folder.display(),
            fs::canonicalize(&folder).expect("the folder").display()
        )
    );
    let sent: Vec<Value> = lines[1..]
        .iter()
        .map(|line| serde_json::from_str(line).expect("a JSON line"))
        .collect();
    assert_eq!(
        sent,
        [
            json!({"id": 1, "method": "initialize", "params": {"clientInfo": {
                "name": "babylon", "title": null, "version": "0.1.0"
            }}}),
            json!({"method": "initialized"}),
            json!({"id": 2, "method": "hooks/list", "params": {"cwds": [folder]}}),
        ]
    );
}

#[test]
fn codex_is_not_asked_while_the_files_already_say_what_is_wrong() {
    let home = approved();
    // No trust record for either entry: the files say so, with the fix.
    home.write(".codex/config.toml", "");

    let text = checked(&home);

    assert!(text.contains("holds no trust record for them"), "{text}");
    assert_eq!(text.matches("problem: ").count(), 1, "{text}");
    assert_eq!(home.read(ASKED), "");
}

#[test]
fn lines_that_are_not_the_answer_are_passed_over() {
    let home = approved();
    let source = home.join(".codex/hooks.json");
    // A notification, a line that is not JSON, a request of the client's
    // that happens to carry the same id, an answer to another request,
    // and an empty line, all before the answer. Entries after the two
    // that run other commands, one of them no command at all, are not
    // Babylon's to judge.
    let mut hooks = vec![
        listed(&source, "preToolUse", "trusted", true),
        listed(&source, "sessionStart", "trusted", true),
        listed(&source, "sessionEnd", "trusted", true),
        listed(&source, "preModelRequest", "trusted", true),
        listed(&source, "stop", "trusted", true),
        listed_running("~/bin/audit", &source, "preToolUse", "untrusted", true),
        listed_running(
            "~/bin/babylon hook codex",
            &source,
            "stop",
            "modified",
            false,
        ),
        json!({"eventName": "stop", "handlerType": "prompt", "command": null}),
        json!(null),
        json!("a hook"),
    ];
    answers(
        &home,
        ".codex",
        &format!(
            "{}\nwarning: something\n{}\n{}\n\n{}",
            json!({"method": "mcpServer/startupStatus/updated", "params": {"status": "starting"}}),
            json!({"id": 2, "method": "account/chatgptAuthTokens/refresh", "params": {}}),
            json!({"id": 7, "result": {"data": []}}),
            answer(&hooks)
        ),
    );
    assert_eq!(checked(&home), "ok    codex-hooks");

    // The same lines with one of Babylon's entries no longer trusted fail,
    // so the answer was read and not merely passed over.
    hooks[1] = listed(&source, "sessionStart", "modified", true);
    answers(&home, ".codex", &format!("warning\n{}", answer(&hooks)));
    let text = checked(&home);
    assert!(
        text.starts_with("FAIL") && text.contains("`modified`"),
        "{text}"
    );
}

#[test]
fn an_entry_codex_does_not_trust_or_has_turned_off_fails_and_only_the_owner_can_fix_it() {
    let home = approved();
    let source = home.join(".codex/hooks.json");
    let source_shown = source.display();
    let approve = APPROVE;

    // The record stands where the entry is, so the files pass, but the
    // entry has changed since the owner approved it.
    answers(
        &home,
        ".codex",
        &answer(&[
            listed(&source, "preToolUse", "modified", true),
            listed(&source, "sessionStart", "trusted", true),
            listed(&source, "sessionEnd", "trusted", true),
            listed(&source, "preModelRequest", "trusted", true),
            listed(&source, "stop", "trusted", true),
        ]),
    );
    assert_eq!(
        checked(&home),
        failure(&[(
            &format!(
                "Codex reports the managed hook entry for `PreToolUse` in {source_shown} as \
                 `modified`, not `trusted`, and skips it"
            ),
            approve
        )])
    );

    // Both entries, each for its own reason.
    answers(
        &home,
        ".codex",
        &answer(&[
            listed(&source, "preToolUse", "untrusted", true),
            listed(&source, "sessionStart", "trusted", false),
            listed(&source, "sessionEnd", "trusted", true),
            listed(&source, "preModelRequest", "trusted", true),
            listed(&source, "stop", "trusted", true),
        ]),
    );
    assert_eq!(
        checked(&home),
        failure(&[
            (
                &format!(
                    "Codex reports the managed hook entry for `PreToolUse` in {source_shown} \
                     as `untrusted`, not `trusted`, and skips it"
                ),
                approve
            ),
            (
                &format!(
                    "Codex reports the managed hook entry for `SessionStart` in \
                     {source_shown} as turned off, and skips it"
                ),
                &format!(
                    "only the owner can act: remove `enabled = false` from the entry's trust \
                     record in {}",
                    home.join(".codex/config.toml").display()
                )
            ),
        ])
    );
}

#[test]
fn any_other_status_and_a_second_copy_of_an_entry_fail_too() {
    let home = approved();
    let source = home.join(".codex/hooks.json");
    let source_shown = source.display();
    let approve = APPROVE;

    // A status Babylon does not know is not `trusted` either, and nothing
    // is claimed about what Codex does with the entry. Text of Codex's is
    // kept to one line.
    answers(
        &home,
        ".codex",
        &answer(&[
            listed(&source, "preToolUse", "managed", true),
            listed(&source, "sessionStart", "on\nhold", true),
            listed(&source, "sessionEnd", "trusted", true),
            listed(&source, "preModelRequest", "trusted", true),
            listed(&source, "stop", "trusted", true),
        ]),
    );
    assert_eq!(
        checked(&home),
        failure(&[
            (
                &format!(
                    "Codex reports the managed hook entry for `PreToolUse` in {source_shown} \
                     as `managed`, not `trusted`"
                ),
                approve
            ),
            (
                &format!(
                    "Codex reports the managed hook entry for `SessionStart` in \
                     {source_shown} as `on hold`, not `trusted`"
                ),
                approve
            ),
        ])
    );

    // A second copy of an entry, read from another file, is an entry
    // running Babylon's command all the same.
    let elsewhere = home.join(".codex/config.toml");
    answers(
        &home,
        ".codex",
        &answer(&[
            listed(&source, "preToolUse", "trusted", true),
            listed(&source, "sessionStart", "trusted", true),
            listed(&source, "sessionEnd", "trusted", true),
            listed(&source, "preModelRequest", "trusted", true),
            listed(&source, "stop", "trusted", true),
            listed(&elsewhere, "sessionStart", "untrusted", true),
            listed(&elsewhere, "interrupt", "untrusted", true),
        ]),
    );
    assert_eq!(
        checked(&home),
        failure(&[
            (
                &format!(
                    "Codex reports the managed hook entry for `SessionStart` in {} as \
                     `untrusted`, not `trusted`, and skips it",
                    elsewhere.display()
                ),
                approve
            ),
            (
                &format!(
                    "Codex reports the managed hook entry for `interrupt` in {} as `untrusted`, \
                     not `trusted`, and skips it",
                    elsewhere.display()
                ),
                approve
            ),
        ])
    );
}

#[test]
fn an_entry_the_files_hold_and_codex_does_not_list_fails() {
    let home = approved();
    let source = home.join(".codex/hooks.json");
    let fix = format!(
        "only the owner can act: {} holds the entry and Codex does not read it from there; \
         start Codex and open `/hooks` to see the hooks it reads",
        source.display()
    );

    answers(
        &home,
        ".codex",
        &answer(&[
            listed(&source, "sessionStart", "trusted", true),
            listed(&source, "sessionEnd", "trusted", true),
            listed(&source, "preModelRequest", "trusted", true),
            listed(&source, "stop", "trusted", true),
        ]),
    );
    assert_eq!(
        checked(&home),
        failure(&[(
            "Codex does not list a managed hook entry for `PreToolUse`, so it runs none",
            &fix
        )])
    );

    // Codex lists nothing at all: it dropped the file.
    answers(&home, ".codex", &answer(&[]));
    assert_eq!(
        checked(&home),
        failure(&[
            (
                "Codex does not list a managed hook entry for `PreToolUse`, so it runs none",
                &fix
            ),
            (
                "Codex does not list a managed hook entry for `SessionStart`, so it runs none",
                &fix
            ),
            (
                "Codex does not list a managed hook entry for `SessionEnd`, so it runs none",
                &fix
            ),
            (
                "Codex does not list a managed hook entry for `PreModelRequest`, so it runs none",
                &fix
            ),
            (
                "Codex does not list a managed hook entry for `Stop`, so it runs none",
                &fix
            ),
        ])
    );
}

/// `doctor` with `CODEX_HOME` naming `codex_home`, as Codex started with
/// it runs it.
fn checked_with_codex_home(home: &Home, codex_home: &Path) -> String {
    let out = home
        .babylon(["doctor"])
        .env("PATH", home.join("stubs"))
        .env("CODEX_HOME", codex_home)
        .run_within(super::DEADLINE);
    assert!(
        matches!(out.code, Some(0 | 1)) && out.stderr.is_empty(),
        "{out:?}"
    );
    section(&out, "codex-hooks")
}

/// The folders the stand-in was started for, in order.
fn asked_about(home: &Home) -> Vec<String> {
    home.read(ASKED)
        .lines()
        .filter_map(|line| line.strip_prefix("started: CODEX_HOME="))
        .filter_map(|line| line.split(" cwd=").next())
        .map(str::to_string)
        .collect()
}

#[test]
fn with_codex_home_naming_another_folder_codex_is_asked_about_that_folder_too() {
    let home = approved();
    let own = home.join(".codex");
    let orca = home.folder("Library/Application Support/orca/codex-accounts/1/home");
    let before = home.files();

    // Orca's copy holds the entries, trusted: nothing to report, and both
    // folders were asked about, `~/.codex` first.
    assert_eq!(checked_with_codex_home(&home, &orca), "ok    codex-hooks");
    assert_eq!(
        asked_about(&home),
        [own.display().to_string(), orca.display().to_string()]
    );
    let asked = home.read(ASKED);
    let last: Value = serde_json::from_str(asked.lines().last().expect("a line")).expect("JSON");
    assert_eq!(
        last,
        json!({"id": 2, "method": "hooks/list", "params": {"cwds": [orca]}})
    );
    // Babylon wrote nothing there, or anywhere: only the stand-in's note
    // changed.
    assert_eq!(
        super::support::changes(&before, &home.files()),
        ["changed stubs/codex.asked"]
    );

    // `CODEX_HOME` naming `~/.codex` itself, by either path, asks once.
    home.write(ASKED, "");
    assert_eq!(checked_with_codex_home(&home, &own), "ok    codex-hooks");
    let through_link = home.symlink(&own, "codex-link");
    assert_eq!(
        checked_with_codex_home(&home, &through_link),
        "ok    codex-hooks"
    );
    assert_eq!(
        asked_about(&home),
        [own.display().to_string(), own.display().to_string()]
    );
}

#[test]
fn what_codex_says_against_the_copy_names_the_folder_and_who_can_fix_it() {
    let home = approved();
    let own = home.join(".codex");
    let orca = home.folder("Library/Application Support/orca/codex-accounts/1/home");
    let copied = orca.join("hooks.json");

    // The copy's record no longer matches the copy's entry.
    answers(
        &home,
        "home",
        &answer(&[
            listed(&copied, "sessionStart", "trusted", true),
            listed(&copied, "sessionEnd", "trusted", true),
            listed(&copied, "preModelRequest", "trusted", true),
            listed(&copied, "stop", "trusted", true),
            listed(&copied, "preToolUse", "modified", true),
        ]),
    );
    assert_eq!(
        checked_with_codex_home(&home, &orca),
        failure(&[(
            &format!(
                "Codex started with `CODEX_HOME` set to {} reports the managed hook entry for \
                 `PreToolUse` in {} as `modified`, not `trusted`, and skips it",
                orca.display(),
                copied.display()
            ),
            &format!(
                "only the owner can act: start Codex with `CODEX_HOME` set to {} and choose \
                 \"Trust all and continue\"",
                orca.display()
            )
        )])
    );

    // Orca has not copied an entry in yet.
    answers(
        &home,
        "home",
        &answer(&[
            listed(&copied, "sessionStart", "trusted", true),
            listed(&copied, "sessionEnd", "trusted", true),
            listed(&copied, "preModelRequest", "trusted", true),
            listed(&copied, "stop", "trusted", true),
        ]),
    );
    assert_eq!(
        checked_with_codex_home(&home, &orca),
        failure(&[(
            &format!(
                "Codex started with `CODEX_HOME` set to {} does not list a managed hook entry \
                 for `PreToolUse`, so it runs none",
                orca.display()
            ),
            &format!(
                "only the owner can act: open a new Codex session in Orca, which copies the \
                 entries in from {}; Babylon does not edit {}",
                own.join("hooks.json").display(),
                orca.display()
            )
        )])
    );

    // A folder that is not Orca's: the owner copies and approves.
    let other = home.folder("work/home");
    assert_eq!(
        checked_with_codex_home(&home, &other),
        failure(&[(
            &format!(
                "Codex started with `CODEX_HOME` set to {} does not list a managed hook entry \
                 for `PreToolUse`, so it runs none",
                other.display()
            ),
            &format!(
                "only the owner can act: Babylon registers only in {}, so copy its entries \
                 into {} and approve them in Codex started with that `CODEX_HOME`, or start \
                 Codex without `CODEX_HOME`",
                own.join("hooks.json").display(),
                other.join("hooks.json").display()
            )
        )])
    );

    // A `CODEX_HOME` that names no folder cannot be asked about.
    let missing = home.join("nowhere");
    assert_eq!(
        checked_with_codex_home(&home, &missing),
        could_not_ask(&missing, &format!("{} is not a folder", missing.display()))
    );

    // While `~/.codex` itself has something to report, the copy waits.
    home.write(ASKED, "");
    answers(&home, ".codex", &answer(&[]));
    let text = checked_with_codex_home(&home, &orca);
    assert!(
        text.starts_with("FAIL") && !text.contains("CODEX_HOME"),
        "{text}"
    );
    assert_eq!(asked_about(&home), [own.display().to_string()]);
}

#[test]
fn an_answer_that_is_not_the_hook_list_is_one_line_of_the_report() {
    let home = approved();
    let folder = home.join(".codex");
    let server = server(&home);
    let command = "~/.local/bin/babylon hook codex";
    let source = home.join(".codex/hooks.json");
    let shape = |what: &str| {
        could_not_ask(
            &folder,
            &format!("{server} answered `hooks/list` in a shape Babylon does not know: {what}"),
        )
    };
    let no_list = shape("it has no list of hooks at `data[0].hooks`");

    // Answers that are whole JSON-RPC and not what was asked for.
    let mut no_trust = listed(&source, "preToolUse", "trusted", true);
    no_trust["trustStatus"] = json!(3);
    let mut no_event = listed(&source, "preToolUse", "trusted", true);
    no_event
        .as_object_mut()
        .expect("object")
        .remove("eventName");
    let mut no_enabled = listed(&source, "preToolUse", "trusted", true);
    no_enabled["enabled"] = json!("yes");
    for (printed, expected) in [
        (
            json!({"id": 2, "error": {"code": -32601, "message": "Method not found:\nhooks/list"}}),
            could_not_ask(
                &folder,
                &format!(
                    "{server} answered `hooks/list` with an error: Method not found: hooks/list"
                ),
            ),
        ),
        (
            json!({"id": 2, "error": "no"}),
            could_not_ask(
                &folder,
                &format!("{server} answered `hooks/list` with an error: \"no\""),
            ),
        ),
        (
            json!({"id": 2}),
            could_not_ask(
                &folder,
                &format!("{server} answered `hooks/list` with no result"),
            ),
        ),
        (json!({"id": 2, "result": null}), no_list.clone()),
        (json!({"id": 2, "result": []}), no_list.clone()),
        (json!({"id": 2, "result": {"data": []}}), no_list.clone()),
        (
            json!({"id": 2, "result": {"data": {"hooks": []}}}),
            no_list.clone(),
        ),
        (
            json!({"id": 2, "result": {"data": [{"hooks": "none"}]}}),
            no_list.clone(),
        ),
        (json!({"id": 2, "result": {"data": [[]]}}), no_list.clone()),
        (
            json!({"id": 2, "result": {"data": [{"hooks": [no_trust]}]}}),
            shape(&format!(
                "an entry running `{command}` has no text `trustStatus`"
            )),
        ),
        (
            json!({"id": 2, "result": {"data": [{"hooks": [no_event]}]}}),
            shape(&format!(
                "an entry running `{command}` has no text `eventName`"
            )),
        ),
        (
            json!({"id": 2, "result": {"data": [{"hooks": [no_enabled]}]}}),
            shape(&format!(
                "an entry running `{command}` has no true or false `enabled`"
            )),
        ),
    ] {
        answers(&home, ".codex", &format!("{printed}\n"));
        assert_eq!(checked(&home), expected, "{printed}");
    }
}

#[test]
fn a_codex_that_ends_without_the_answer_is_one_line_of_the_report() {
    let home = approved();
    let folder = home.join(".codex");
    let server = server(&home);

    // Output that never holds the answer, from a `codex` that then ends.
    let stopped = could_not_ask(
        &folder,
        &format!("{server} stopped before it answered `hooks/list`"),
    );
    let deep = "[".repeat(100_000);
    for printed in [
        "",
        "not JSON\n",
        "\u{0}\u{1}\n",
        "{\"id\": 2\n",
        "[]\n3\nnull\n\"id\"\n{\"id\": \"2\", \"result\": {}}\n{\"id\": 2.5}\n{\"id\": -2}\n",
        // The answer without the end of its line was not finished.
        "{\"id\": 2, \"result\": {\"data\": [{\"hooks\": []}]}}",
        deep.as_str(),
    ] {
        answers(&home, ".codex", printed);
        assert_eq!(checked(&home), stopped, "{printed:?}");
    }
    fs::write(home.join("codex-answers/.codex"), b"\xff\xfe\n{\"id\": 2").expect("write bytes");
    assert_eq!(checked(&home), stopped);

    // A `codex` that ends at once, whatever it leaves behind it.
    let early = could_not_ask(
        &folder,
        &format!("{server} stopped before it answered `initialize`"),
    );
    for body in [
        "exit 0",
        "exit 3",
        "echo 'error: unrecognized subcommand' >&2; exit 2",
        "echo 'not JSON'",
        "kill -9 $$",
        "exec 0<&-; exec 1>&-",
    ] {
        stub(&home, "codex", body);
        assert_eq!(checked(&home), early, "{body}");
    }
    // It refuses `initialize`.
    stub(
        &home,
        "codex",
        r#"IFS= read -r line; echo '{"id":1,"error":{"message":"unsupported client"}}'"#,
    );
    assert_eq!(
        checked(&home),
        could_not_ask(
            &folder,
            &format!("{server} answered `initialize` with an error: unsupported client")
        )
    );
}

#[test]
fn a_codex_that_cannot_be_run_or_is_not_there_is_one_line_of_the_report() {
    let home = approved();
    let folder = home.join(".codex");
    let server = server(&home);

    // A `codex` that cannot be run, and none at all.
    home.write("stubs/codex", "#!/nowhere/sh\n");
    let text = checked(&home);
    assert!(
        text.starts_with(&format!(
            "FAIL  codex-hooks\n      problem: could not ask Codex which hook entries it runs \
             with `CODEX_HOME` set to {}: cannot run {server}: ",
            folder.display()
        )) && text.lines().count() == 3,
        "{text}"
    );
    fs::remove_file(home.join("stubs/codex")).expect("remove codex");
    assert_eq!(
        checked(&home),
        failure(&[(
            "could not ask Codex which hook entries it runs: `codex` is not on PATH",
            "run `~/.local/bin/babylon doctor` where `codex` is on PATH"
        )])
    );
}

/// Whether the process `pid` is still there.
fn is_running(pid: &str) -> bool {
    Command::new("/bin/kill")
        .args(["-0", pid])
        .output()
        .expect("run kill")
        .status
        .success()
}

/// The process id the stand-in wrote to `stubs/codex.pid`.
fn stand_in_pid(home: &Home) -> String {
    home.read("stubs/codex.pid").trim().to_string()
}

#[test]
fn a_codex_that_never_answers_is_given_up_on_at_the_deadline_and_killed() {
    let home = approved();
    // It reads nothing and prints nothing, for longer than any test.
    stub(
        &home,
        "codex",
        "echo $$ > \"${0%/*}/codex.pid\"\nexec /bin/sleep 600",
    );

    let started = Instant::now();
    let text = checked(&home);

    assert!(started.elapsed() < Duration::from_secs(25), "{text}");
    assert_eq!(
        text,
        could_not_ask(
            &home.join(".codex"),
            &format!(
                "{} did not answer `initialize` within 10 seconds of being started",
                server(&home)
            )
        )
    );
    assert!(!is_running(&stand_in_pid(&home)));
}

#[test]
fn a_codex_that_answers_initialize_and_then_nothing_shares_the_one_deadline_and_is_killed() {
    let home = approved();
    stub(
        &home,
        "codex",
        "echo $$ > \"${0%/*}/codex.pid\"\nIFS= read -r line\n\
         echo '{\"id\":1,\"result\":{}}'\nexec /bin/sleep 600",
    );

    let started = Instant::now();
    let text = checked(&home);

    assert!(started.elapsed() < Duration::from_secs(25), "{text}");
    assert_eq!(
        text,
        could_not_ask(
            &home.join(".codex"),
            &format!(
                "{} did not answer `hooks/list` within 10 seconds of being started",
                server(&home)
            )
        )
    );
    assert!(!is_running(&stand_in_pid(&home)));
}

#[test]
fn a_codex_that_answers_and_keeps_running_as_the_real_one_does_is_killed_once_it_has_answered() {
    let home = approved();
    let source = home.join(".codex/hooks.json");
    answers(
        &home,
        ".codex",
        &answer(&[
            listed(&source, "preToolUse", "trusted", true),
            listed(&source, "sessionStart", "trusted", true),
            listed(&source, "sessionEnd", "trusted", true),
            listed(&source, "preModelRequest", "trusted", true),
            listed(&source, "stop", "trusted", true),
        ]),
    );
    // The stand-in, which then serves on instead of ending.
    stub(
        &home,
        "codex",
        &format!("echo $$ > \"${{0%/*}}/codex.pid\"\n{STAND_IN}\nexec /bin/sleep 600"),
    );

    let started = Instant::now();
    assert_eq!(checked(&home), "ok    codex-hooks");

    // Well inside the deadline: nothing waited for it to end.
    assert!(started.elapsed() < Duration::from_secs(8));
    assert!(!is_running(&stand_in_pid(&home)));
}

#[test]
fn a_codex_that_prints_without_end_is_read_only_so_far_and_killed() {
    let home = approved();
    let too_much = could_not_ask(
        &home.join(".codex"),
        &format!(
            "{} printed more than 1048576 bytes before it answered `initialize`",
            server(&home)
        ),
    );
    // Lines without end, then one line without end.
    for endless in ["exec /usr/bin/yes", "exec /bin/cat /dev/zero"] {
        stub(
            &home,
            "codex",
            &format!(
                "[ \"$1\" = --version ] && {{ echo 'codex-cli 0.179.0'; exit 0; }}\n\
                 echo $$ > \"${{0%/*}}/codex.pid\"\n{endless}"
            ),
        );

        let started = Instant::now();
        let text = checked(&home);

        // The limit on what is read ended it, not the deadline.
        assert!(started.elapsed() < Duration::from_secs(8), "{endless}");
        assert_eq!(text, too_much, "{endless}");
        assert!(!is_running(&stand_in_pid(&home)), "{endless}");
    }
}
