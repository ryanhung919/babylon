//! `doctor`'s statusline checks: Babylon's statusline is registered with
//! Claude Code and, where Codex is installed, with Codex. A statusline the
//! owner kept is their decision and passes. These checks run in `doctor`
//! only, never at session start.

use std::fs;

use serde_json::Value;

use super::support::{self, Home};
use super::{assert_fails, assert_healthy, assert_session_start_silent, doctor, healthy, section};

/// Settings holding Babylon's managed hook entries and `statusline` as
/// the `statusLine` value, as JSON text.
fn settings_with_statusline(statusline: &str) -> String {
    let mut settings: Value = serde_json::from_str(support::MANAGED_HOOKS).expect("JSON");
    settings["statusLine"] = serde_json::from_str(statusline).expect("JSON");
    settings.to_string()
}

#[test]
fn a_claude_statusline_missing_or_not_as_install_writes_it_fails_and_one_kept_by_the_owner_passes()
{
    let (home, checkout) = healthy();
    let settings = home.join(".claude/settings.json");
    let fix = format!("      fix: run `cd {} && just install`", checkout.display());

    // No statusLine at all: install would write Babylon's.
    home.claude_settings(support::MANAGED_HOOKS);
    let out = doctor(&home, &[]);
    assert_eq!(
        section(&out, "claude-statusline"),
        format!(
            "FAIL  claude-statusline\n      \
             problem: {} has no `statusLine`, so Claude Code does not show Babylon's statusline\n\
             {fix}",
            settings.display()
        )
    );
    assert_eq!(out.code, Some(1));
    assert_session_start_silent(&home);

    // Babylon's command, but not as install writes it.
    home.claude_settings(&settings_with_statusline(
        r#"{"type": "command", "command": "~/.local/bin/statusline claude"}"#,
    ));
    let out = doctor(&home, &[]);
    assert_eq!(
        section(&out, "claude-statusline"),
        format!(
            "FAIL  claude-statusline\n      \
             problem: the `statusLine` in {} runs Babylon's statusline but is not what install \
             writes\n{fix}",
            settings.display()
        )
    );

    // Someone else's, which install keeps without --replace-statusline:
    // the owner's decision, so it passes and says nothing.
    let theirs = settings_with_statusline(r#"{"type": "command", "command": "~/bin/mine"}"#);
    home.claude_settings(&theirs);
    assert_healthy(&home);
    // Doctor only reads.
    assert_eq!(fs::read_to_string(&settings).expect("read"), theirs);
}

/// Codex's configuration, and where install keeps its backup of it.
const CODEX_CONFIG: &str = ".codex/config.toml";
const CODEX_BACKUP: &str = ".local/state/babylon/codex-config.backup.toml";

/// A setting of the owner's, which Babylon leaves alone.
const CODEX_OWN: &str = "model = \"gpt-5.5\"\n";

/// Babylon's selection, as install writes it under `[tui]`, and one of the
/// owner's own.
const CODEX_SELECTION: &str =
    "[tui]\nstatus_line_provider = { server = \"babylon-statusline\", tool = \"statusline\" }\n";
const CODEX_OWNERS_SELECTION: &str =
    "[tui]\nstatus_line_provider = { server = \"work\", tool = \"usage\" }\n";

/// Babylon's server entry for `home`, as install writes it.
fn codex_entry(home: &Home) -> String {
    format!(
        "[mcp_servers.babylon-statusline]\ncommand = \"{}/.local/bin/statusline\"\n\
         args = [\"codex\"]\n",
        home.path().display()
    )
}

/// The section `doctor` printed for `codex-statusline` when it fails with
/// one problem.
fn codex_failure(problem: &str, fix: &str) -> String {
    format!("FAIL  codex-statusline\n      problem: {problem}\n      fix: {fix}")
}

#[test]
fn codex_without_babylons_server_entry_or_selection_fails_and_a_selection_kept_by_the_owner_passes()
{
    let (home, checkout) = healthy();
    let config = home.join(CODEX_CONFIG);
    let config = config.display();
    let install = format!("run `cd {} && just install`", checkout.display());
    let lacks = |what: &str| {
        codex_failure(
            &format!("{config} lacks {what}, so Codex does not show Babylon's statusline"),
            &install,
        )
    };
    let entry = "Babylon's server entry `[mcp_servers.babylon-statusline]`";
    let selection = "Babylon's selection `tui.status_line_provider`";

    // Codex installed, with no configuration file yet.
    home.folder(".codex");
    let out = doctor(&home, &[]);
    assert_eq!(
        section(&out, "codex-statusline"),
        codex_failure(
            &format!("there is no {config}, so Codex does not show Babylon's statusline"),
            &install
        )
    );
    assert_eq!(out.code, Some(1));

    // Neither entry.
    home.write(CODEX_CONFIG, CODEX_OWN);
    assert_eq!(
        section(&doctor(&home, &[]), "codex-statusline"),
        lacks(&format!("{entry} and {selection}"))
    );

    // The selection without the server entry it names.
    home.write(CODEX_CONFIG, &format!("{CODEX_OWN}\n{CODEX_SELECTION}"));
    assert_eq!(
        section(&doctor(&home, &[]), "codex-statusline"),
        lacks(entry)
    );

    // The server entry, selected some other way than install writes it.
    let misspelled = format!(
        "{CODEX_OWN}\n[tui]\nstatus_line_provider = {{ server = \"babylon-statusline\" }}\n\n{}",
        codex_entry(&home)
    );
    home.write(CODEX_CONFIG, &misspelled);
    assert_eq!(
        section(&doctor(&home, &[]), "codex-statusline"),
        lacks("Babylon's selection `tui.status_line_provider` as install writes it")
    );
    // Doctor only reads: the file is as it was, and no backup was made.
    assert_eq!(
        fs::read_to_string(home.join(CODEX_CONFIG)).expect("read"),
        misspelled
    );
    assert!(!home.join(CODEX_BACKUP).exists());

    // The server entry alone.
    home.write(
        CODEX_CONFIG,
        &format!("{CODEX_OWN}\n{}", codex_entry(&home)),
    );
    assert_eq!(
        section(&doctor(&home, &[]), "codex-statusline"),
        lacks(selection)
    );

    // Both, as install writes them.
    home.write(
        CODEX_CONFIG,
        &format!("{CODEX_OWN}\n{CODEX_SELECTION}\n{}", codex_entry(&home)),
    );
    assert_healthy(&home);

    // The owner's own selection, which install keeps without
    // --replace-statusline: the owner's decision, so it passes.
    home.write(
        CODEX_CONFIG,
        &format!("{CODEX_OWN}\n{CODEX_OWNERS_SELECTION}"),
    );
    assert_healthy(&home);
}

#[test]
fn a_codex_configuration_install_could_not_register_in_fails_with_what_is_wrong() {
    let (home, checkout) = healthy();
    let config = home.join(CODEX_CONFIG);
    let repair = format!(
        "repair {} as the problem says, then run `cd {} && just install`",
        config.display(),
        checkout.display()
    );

    home.write(CODEX_CONFIG, "model = [\n");
    let out = doctor(&home, &[]);
    let text = section(&out, "codex-statusline");
    assert!(
        text.starts_with(&format!(
            "FAIL  codex-statusline\n      problem: Babylon's statusline cannot be registered \
             in {}: it is not valid TOML (",
            config.display()
        )),
        "{text}"
    );
    assert!(text.ends_with(&format!("\n      fix: {repair}")), "{text}");

    // A server entry of Babylon's name that is someone else's.
    home.write(
        CODEX_CONFIG,
        "[mcp_servers.babylon-statusline]\ncommand = \"/opt/theirs\"\n",
    );
    assert_fails(
        &doctor(&home, &[]),
        "codex-statusline",
        &[
            "it already has an MCP server named `babylon-statusline` that is not the one \
             Babylon registers",
            &format!("fix: {repair}"),
        ],
    );
}
