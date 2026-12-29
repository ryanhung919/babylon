//! `doctor`'s statusline checks: Babylon's statusline is registered with
//! Claude Code and, where Codex is installed, with Codex. A statusline the
//! owner kept is their decision and passes. These checks run in `doctor`
//! only, never at session start.

use std::fs;
use std::path::Path;

use serde_json::Value;

use super::codex_hooks::approved_codex_hooks;
use super::support::{self, Home, Outcome};
use super::{
    ALL_OK, DEADLINE, assert_fails, assert_healthy, assert_session_start_silent, doctor, healthy,
    section,
};

/// Settings holding Babylon's managed hook entries and `statusline` as
/// the `statusLine` value, as JSON text.
fn settings_with_statusline(statusline: &str) -> String {
    let mut settings: Value = serde_json::from_str(support::MANAGED_HOOKS).expect("JSON");
    settings["statusLine"] = serde_json::from_str(statusline).expect("JSON");
    settings.to_string()
}

#[test]
fn a_claude_statusline_missing_or_lacking_what_it_needs_fails_and_one_kept_by_the_owner_passes() {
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

    // Babylon's command, without the interval it needs.
    home.claude_settings(&settings_with_statusline(
        r#"{"type": "command", "command": "~/.local/bin/statusline claude"}"#,
    ));
    let out = doctor(&home, &[]);
    assert_eq!(
        section(&out, "claude-statusline"),
        format!(
            "FAIL  claude-statusline\n      \
             problem: the `statusLine` in {} runs Babylon's statusline without the `type` or \
             `refreshInterval` it needs\n{fix}",
            settings.display()
        )
    );

    // With options the owner set, which install keeps.
    home.claude_settings(&settings_with_statusline(
        r#"{"type": "command", "command": "~/.local/bin/statusline claude", "refreshInterval": 5, "padding": 2}"#,
    ));
    assert_healthy(&home);

    // Settings that are JSON but no object, which install cannot edit.
    home.claude_settings("[]\n");
    assert_fails(
        &doctor(&home, &[]),
        "claude-statusline",
        &[
            &format!(
                "problem: Babylon's statusline cannot be registered in {}: it does not hold a \
                 JSON object",
                settings.display()
            ),
            &format!(
                "fix: repair {} as the problem says, then run `cd {} && just install`",
                settings.display(),
                checkout.display()
            ),
        ],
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

    // Both, as install writes them. With Codex there, a healthy home also
    // holds Babylon's hook entries and the owner's approval of them.
    let approved = approved_codex_hooks(&home);
    home.write(
        CODEX_CONFIG,
        &format!(
            "{CODEX_OWN}\n{CODEX_SELECTION}\n{}\n{approved}",
            codex_entry(&home)
        ),
    );
    assert_healthy(&home);

    // The owner's own selection, which install keeps without
    // --replace-statusline: the owner's decision, so it passes.
    home.write(
        CODEX_CONFIG,
        &format!("{CODEX_OWN}\n{CODEX_OWNERS_SELECTION}\n{approved}"),
    );
    assert_healthy(&home);

    // The owner's selection, with Babylon's server entry left beside it:
    // Codex starts that server in every session for nothing.
    home.write(
        CODEX_CONFIG,
        &format!(
            "{CODEX_OWN}\n{CODEX_OWNERS_SELECTION}\n{}",
            codex_entry(&home)
        ),
    );
    assert_eq!(
        section(&doctor(&home, &[]), "codex-statusline"),
        codex_failure(
            &format!(
                "{config} holds Babylon's server entry `[mcp_servers.babylon-statusline]`, which \
                 Codex starts in every session though the selection is the owner's"
            ),
            &format!("{install}, which takes the entry out")
        )
    );

    // Babylon not installed: nothing of it is missing from Codex either.
    home.write(CODEX_CONFIG, CODEX_OWN);
    fs::remove_file(home.join(support::INSTALL_RECORD)).expect("remove the record");
    let out = doctor(&home, &[]);
    assert_eq!(section(&out, "codex-statusline"), "ok    codex-statusline");
}

/// Options the owner set on Babylon's server entry are theirs, and pass,
/// unless they turn the server off.
#[test]
fn codex_with_the_owners_options_on_babylons_server_entry_passes_unless_it_is_turned_off() {
    let (home, _) = healthy();
    let config = home.join(CODEX_CONFIG);
    let config = config.display();
    let approved = approved_codex_hooks(&home);

    // With options the owner set on the server entry, which install keeps.
    home.write(
        CODEX_CONFIG,
        &format!(
            "{CODEX_OWN}\n{CODEX_SELECTION}\n{}startup_timeout_sec = 5\n\n\
             [mcp_servers.babylon-statusline.tools.statusline]\napproval_mode = \"approve\"\n\n\
             {approved}",
            codex_entry(&home)
        ),
    );
    assert_healthy(&home);

    // Turned off by the owner, Codex does not start the server, and an
    // install would not turn it on again.
    home.write(
        CODEX_CONFIG,
        &format!(
            "{CODEX_OWN}\n{CODEX_SELECTION}\n{}enabled = false\n\n{approved}",
            codex_entry(&home)
        ),
    );
    assert_eq!(
        section(&doctor(&home, &[]), "codex-statusline"),
        codex_failure(
            &format!(
                "{config} sets `enabled = false` on Babylon's server entry \
                 `[mcp_servers.babylon-statusline]`, so Codex does not show Babylon's statusline"
            ),
            &format!(
                "only the owner can act: delete `enabled = false` from that entry in {config}"
            )
        )
    );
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

/// `doctor` run as Codex in Orca runs it, with `CODEX_HOME` naming
/// `codex_home`.
fn doctor_with_codex_home(home: &Home, codex_home: &Path) -> Outcome {
    home.babylon(["doctor"])
        .env("PATH", home.join("stubs"))
        .env("CODEX_HOME", codex_home)
        .run_within(DEADLINE)
}

#[test]
fn a_codex_home_elsewhere_without_babylons_entries_fails_until_a_new_session_in_orca_copies_them() {
    let (home, _) = healthy();
    let registered = format!(
        "{CODEX_OWN}\n{CODEX_SELECTION}\n{}\n{}",
        codex_entry(&home),
        approved_codex_hooks(&home)
    );
    home.write(CODEX_CONFIG, &registered);
    let orca = home.folder("Library/Application Support/orca/codex-accounts/1/home");
    let orca_config = orca.join("config.toml");
    let stale = codex_failure(
        &format!(
            "`CODEX_HOME` is {}, and {} does not hold the Babylon entries {} holds, so Codex \
             started with it does not show Babylon's statusline",
            orca.display(),
            orca_config.display(),
            home.join(CODEX_CONFIG).display()
        ),
        &format!(
            "only the owner can act: open a new Codex session in Orca, which copies them in \
             from {}; Babylon does not edit {}",
            home.join(CODEX_CONFIG).display(),
            orca.display()
        ),
    );

    // No configuration there yet.
    let out = doctor_with_codex_home(&home, &orca);
    assert_eq!(section(&out, "codex-statusline"), stale);
    assert_eq!(out.code, Some(1));
    // Doctor only reads: nothing was written there.
    assert!(!orca_config.exists());

    // A copy from before install registered Babylon.
    home.write(
        "Library/Application Support/orca/codex-accounts/1/home/config.toml",
        CODEX_OWN,
    );
    assert_eq!(
        section(&doctor_with_codex_home(&home, &orca), "codex-statusline"),
        stale
    );

    // Copied in, as a new session in Orca does.
    home.write(
        "Library/Application Support/orca/codex-accounts/1/home/config.toml",
        &registered,
    );
    let out = doctor_with_codex_home(&home, &orca);
    assert_eq!((out.stdout.as_str(), out.code), (ALL_OK, Some(0)));

    // Copied in, and turned off in that copy alone.
    home.write(
        "Library/Application Support/orca/codex-accounts/1/home/config.toml",
        &registered.replace(
            "args = [\"codex\"]\n",
            "args = [\"codex\"]\nenabled = false\n",
        ),
    );
    assert_eq!(
        section(&doctor_with_codex_home(&home, &orca), "codex-statusline"),
        codex_failure(
            &format!(
                "{} sets `enabled = false` on Babylon's server entry \
                 `[mcp_servers.babylon-statusline]`, so Codex does not show Babylon's statusline",
                orca_config.display()
            ),
            &format!(
                "only the owner can act: delete `enabled = false` from that entry in {}",
                orca_config.display()
            )
        )
    );

    // A folder that is not Orca's: no session copies anything into it.
    let other = home.folder("codex-elsewhere");
    assert_eq!(
        section(&doctor_with_codex_home(&home, &other), "codex-statusline"),
        codex_failure(
            &format!(
                "`CODEX_HOME` is {}, and {} does not hold the Babylon entries {} holds, so \
                 Codex started with it does not show Babylon's statusline",
                other.display(),
                other.join("config.toml").display(),
                home.join(CODEX_CONFIG).display()
            ),
            &format!(
                "only the owner can act: Babylon registers only in {}, so copy its entries into \
                 {} or start Codex without `CODEX_HOME`",
                home.join(CODEX_CONFIG).display(),
                other.join("config.toml").display()
            )
        )
    );
}

#[test]
fn a_codex_home_elsewhere_is_not_checked_while_codex_itself_lacks_babylons_entries() {
    let (home, checkout) = healthy();
    let orca = home.folder("Library/Application Support/orca/codex-accounts/1/home");

    // ~/.codex lacks them: that is the one problem, and its fix comes first.
    home.write(CODEX_CONFIG, CODEX_OWN);
    assert_eq!(
        section(&doctor_with_codex_home(&home, &orca), "codex-statusline"),
        codex_failure(
            &format!(
                "{} lacks Babylon's server entry `[mcp_servers.babylon-statusline]` and \
                 Babylon's selection `tui.status_line_provider`, so Codex does not show \
                 Babylon's statusline",
                home.join(CODEX_CONFIG).display()
            ),
            &format!("run `cd {} && just install`", checkout.display())
        )
    );

    // The owner kept a selection of their own: there is nothing of
    // Babylon's to copy in.
    let approved = approved_codex_hooks(&home);
    home.write(
        CODEX_CONFIG,
        &format!("{CODEX_OWN}\n{CODEX_OWNERS_SELECTION}\n{approved}"),
    );
    let out = doctor_with_codex_home(&home, &orca);
    assert_eq!((out.stdout.as_str(), out.code), (ALL_OK, Some(0)));

    // No Codex in the home directory: install registers nothing for it.
    fs::remove_dir_all(home.join(".codex")).expect("remove ~/.codex");
    let out = doctor_with_codex_home(&home, &orca);
    assert_eq!((out.stdout.as_str(), out.code), (ALL_OK, Some(0)));
}
