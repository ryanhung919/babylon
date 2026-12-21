//! The boundary's own answers: which provider's file each method reads,
//! what counts as registered, and that a provider with nothing to register
//! somewhere reads and writes nothing there. Expected values are written
//! by hand.

use std::fs;
use std::path::{Path, PathBuf};

use super::Provider;
use crate::health::{Context, RegistryState};
use crate::testing::{Temp, executable, script};

/// Claude Code settings that hold one managed hook entry and nothing else.
const MANAGED_HOOK_ENTRY: &str = r#"{"hooks":{"PreToolUse":[{"matcher":"*","hooks":[{"type":"command","command":"~/.local/bin/babylon hook claude","timeout":5}]}]}}"#;

/// The same entry as a release before ADR 0021 wrote it: the former
/// managed command, which named no provider.
const FORMER_HOOK_ENTRY: &str = r#"{"hooks":{"PreToolUse":[{"matcher":"*","hooks":[{"type":"command","command":"~/.local/bin/babylon hook","timeout":5}]}]}}"#;

/// Claude Code settings that hold Babylon's statusline and nothing else.
const MANAGED_STATUSLINE: &str = r#"{"statusLine":{"type":"command","command":"~/.local/bin/statusline claude","refreshInterval":60}}"#;

/// Whether each provider holds anything of Babylon's, then whether it
/// holds a managed hook entry: Claude Code's pair, then Codex's.
fn registered(home: &Path) -> [(bool, bool); 2] {
    Provider::ALL.map(|provider| {
        (
            provider.is_registered(home),
            provider.hooks_registered(home),
        )
    })
}

#[test]
fn each_provider_is_named_and_found_as_itself() {
    assert_eq!(Provider::ALL, [Provider::Claude, Provider::Codex]);
    assert_eq!(Provider::Claude.title(), "Claude Code");
    assert_eq!(Provider::Claude.program(), "claude");
    assert_eq!(Provider::Codex.title(), "Codex");
    assert_eq!(Provider::Codex.program(), "codex");
}

#[test]
fn each_provider_is_registered_in_its_own_user_level_file() {
    let home = Path::new("/home/owner");
    assert_eq!(
        Provider::Claude.configuration_file(home),
        PathBuf::from("/home/owner/.claude/settings.json")
    );
    assert_eq!(
        Provider::Codex.configuration_file(home),
        PathBuf::from("/home/owner/.codex/config.toml")
    );
}

#[test]
fn claude_code_is_registered_with_on_every_machine_and_codex_only_where_its_folder_is() {
    let home = Temp::new();
    assert!(Provider::Claude.is_installed(home.path()));
    assert!(!Provider::Codex.is_installed(home.path()));

    // A file of that name is not Codex's folder.
    home.write(".codex", "");
    assert!(!Provider::Codex.is_installed(home.path()));
    fs::remove_file(home.join(".codex")).expect("remove the file");
    fs::create_dir(home.join(".codex")).expect("create the folder");
    assert!(Provider::Codex.is_installed(home.path()));
}

#[test]
fn a_missing_configuration_holds_nothing_of_babylons() {
    let home = Temp::new();
    assert_eq!(registered(home.path()), [(false, false), (false, false)]);
}

/// Malformed, truncated, not UTF-8, and a folder where the file should be:
/// none is a crash, and none counts as registered.
#[test]
fn a_configuration_that_cannot_be_read_holds_nothing_and_crashes_nothing() {
    for corrupt in [
        &b"{bad"[..],
        b"",
        b"\xff\xfe{",
        b"[mcp_servers.babylon-statusline",
    ] {
        let home = Temp::new();
        fs::create_dir_all(home.join(".claude")).expect("create .claude");
        fs::create_dir_all(home.join(".codex")).expect("create .codex");
        fs::write(home.join(".claude/settings.json"), corrupt).expect("write settings");
        fs::write(home.join(".codex/config.toml"), corrupt).expect("write config");
        assert_eq!(
            registered(home.path()),
            [(false, false), (false, false)],
            "{corrupt:?}"
        );
    }
    let home = Temp::new();
    fs::create_dir_all(home.join(".claude/settings.json")).expect("create a folder");
    fs::create_dir_all(home.join(".codex/config.toml")).expect("create a folder");
    assert_eq!(registered(home.path()), [(false, false), (false, false)]);
}

#[test]
fn a_managed_hook_entry_or_the_statusline_alone_counts_as_registered() {
    let home = Temp::new();
    home.write(".claude/settings.json", MANAGED_HOOK_ENTRY);
    assert_eq!(registered(home.path()), [(true, true), (false, false)]);

    home.write(".claude/settings.json", MANAGED_STATUSLINE);
    assert_eq!(registered(home.path()), [(true, false), (false, false)]);

    home.write(".claude/settings.json", "{}");
    let entry = format!(
        "[mcp_servers.babylon-statusline]\ncommand = \"{}/.local/bin/statusline\"\nargs = [\"codex\"]\n",
        home.path().display()
    );
    home.write(".codex/config.toml", &entry);
    assert_eq!(registered(home.path()), [(false, false), (true, false)]);
}

/// The former managed command is a second exact string Babylon owns in
/// Claude Code's settings (ADR 0008, 0021): an entry holding it is found,
/// reported and removed like one holding the managed command string. A
/// command that only begins with either is not, and Codex's is not Claude
/// Code's.
#[test]
fn claude_codes_former_command_is_babylons_and_a_command_that_begins_with_one_is_not() {
    let home = Temp::new();
    home.write(".claude/settings.json", FORMER_HOOK_ENTRY);
    assert_eq!(registered(home.path()), [(true, true), (false, false)]);

    let project = home.join("project");
    let settings = home.write("project/.claude/settings.json", FORMER_HOOK_ENTRY);
    let folders = [project];
    let backup = home.join("backup.json");
    for found in [
        Provider::Claude.registered_elsewhere(home.path(), &folders),
        Provider::Claude
            .removable_elsewhere(home.path(), &folders)
            .expect("the file can be edited"),
    ] {
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].path, settings);
        assert_eq!(found[0].events, ["PreToolUse"]);
    }
    assert!(
        Provider::Claude
            .other_forms(home.path(), &folders)
            .is_empty()
    );
    assert_eq!(Provider::Claude.unregister_at(&settings, &backup), Ok(true));
    assert_eq!(fs::read_to_string(&settings).expect("read"), "{}");
    assert_eq!(
        fs::read_to_string(&backup).expect("read the backup"),
        FORMER_HOOK_ENTRY
    );

    for theirs in [
        "~/.local/bin/babylon hook ",
        "~/.local/bin/babylon hook claude ",
        "~/.local/bin/babylon hook claude --verbose",
        "~/.local/bin/babylon hook codex",
        "~/.local/bin/babylon hook cl",
    ] {
        let text = FORMER_HOOK_ENTRY.replace("~/.local/bin/babylon hook", theirs);
        home.write(".claude/settings.json", &text);
        let settings = home.write("project/.claude/settings.json", &text);
        assert_eq!(
            registered(home.path()),
            [(false, false), (false, false)],
            "{theirs:?}"
        );
        assert!(
            Provider::Claude
                .registered_elsewhere(home.path(), &folders)
                .is_empty(),
            "{theirs:?}"
        );
        assert_eq!(
            Provider::Claude
                .removable_elsewhere(home.path(), &folders)
                .map(|found| found.len()),
            Ok(0),
            "{theirs:?}"
        );
        assert_eq!(
            Provider::Claude.unregister_at(&settings, &backup),
            Ok(false),
            "{theirs:?}"
        );
        // Each still runs Babylon's hook, so each is reported as another
        // spelling: once in the user-level file, once in the project's.
        let others = Provider::Claude.other_forms(home.path(), &folders);
        assert_eq!(others.len(), 2, "{theirs:?}");
        assert!(others.iter().all(|other| other.command == theirs));
    }
}

/// Babylon registers nothing with Codex in a project. Its arms for
/// project-level files must find nothing there and change nothing, even in
/// a file that holds Claude Code's managed hook entry.
#[test]
fn codex_finds_and_changes_nothing_in_a_projects_files() {
    let home = Temp::new();
    let project = home.join("project");
    let settings = home.write("project/.claude/settings.json", MANAGED_HOOK_ENTRY);
    let folders = [project];
    let backup = home.join("backup.json");

    // Claude Code's arms do find the entry: the file is one they read.
    let found = Provider::Claude.registered_elsewhere(home.path(), &folders);
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].path, settings);
    assert_eq!(found[0].events, ["PreToolUse"]);

    assert!(
        Provider::Codex
            .registered_elsewhere(home.path(), &folders)
            .is_empty()
    );
    assert!(
        Provider::Codex
            .removable_elsewhere(home.path(), &folders)
            .expect("nothing to read")
            .is_empty()
    );
    assert!(
        Provider::Codex
            .other_forms(home.path(), &folders)
            .is_empty()
    );
    assert_eq!(Provider::Codex.unregister_at(&settings, &backup), Ok(false));
    assert_eq!(
        fs::read_to_string(&settings).expect("read the settings"),
        MANAGED_HOOK_ENTRY
    );
    assert!(!backup.exists());

    // The same call through Claude Code's arm takes the entry out.
    assert_eq!(Provider::Claude.unregister_at(&settings, &backup), Ok(true));
    assert_eq!(
        fs::read_to_string(&backup).expect("read the backup"),
        MANAGED_HOOK_ENTRY
    );
}

#[test]
fn each_provider_has_its_recorded_payloads_a_hook_table_and_its_hook_arguments() {
    let names: Vec<&str> = Provider::Claude
        .fixtures()
        .iter()
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        names,
        [
            "pre-tool-use-bash",
            "pre-tool-use-edit",
            "pre-tool-use-glob",
            "pre-tool-use-grep",
            "pre-tool-use-mcp",
            "pre-tool-use-notebook-edit",
            "pre-tool-use-read",
            "pre-tool-use-unknown-tool",
            "pre-tool-use-write",
            "session-start",
        ]
    );
    let names: Vec<&str> = Provider::Codex
        .fixtures()
        .iter()
        .map(|(name, _)| *name)
        .collect();
    assert_eq!(
        names,
        [
            "pre-tool-use-apply-patch",
            "pre-tool-use-bash",
            "pre-tool-use-bash-read",
            "session-start",
        ]
    );
    // Each is the recorded text, not an empty stand-in.
    for provider in Provider::ALL {
        for (name, text) in provider.fixtures() {
            assert!(text.contains("\"hook_event_name\""), "{name}");
        }
        let events: Vec<&str> = provider.hooks().iter().map(|hook| hook.event).collect();
        assert_eq!(events, ["PreToolUse", "SessionStart"]);
    }
    // Every provider is named: none is the default (ADR 0021).
    assert_eq!(Provider::Claude.hook_arguments(), ["hook", "claude"]);
    assert_eq!(Provider::Codex.hook_arguments(), ["hook", "codex"]);
}

#[test]
fn the_version_is_the_first_word_claude_prints_and_codex_starts_no_program() {
    let temp = Temp::new();
    let program = temp.join("claude");
    executable(&program, &script("echo '2.1.352 (Claude Code)'"));
    assert_eq!(
        Provider::Claude.version(&program),
        Ok("2.1.352".to_string())
    );

    executable(&program, &script("exit 3"));
    let problem = Provider::Claude.version(&program).expect_err("it failed");
    assert!(problem.contains("--version` failed"), "{problem}");

    // Were it started, this stand-in would leave a file behind.
    let marker = temp.join("started");
    executable(
        &program,
        &script(&format!("touch '{}'; echo 0.179.0", marker.display())),
    );
    assert_eq!(
        Provider::Codex.version(&program),
        Err("Babylon cannot tell Codex's version yet".to_string())
    );
    assert!(!marker.exists());
}

/// Codex's hook check says of each file it cannot read that it cannot,
/// and crashes on neither; Babylon looks for no Codex entry in a project.
#[test]
fn codex_reports_each_file_it_cannot_read_and_has_no_project_problem() {
    let home = Temp::new();
    home.write(".codex/config.toml", "{bad");
    home.write(".codex/hooks.json", "{bad");
    let context = Context {
        home: home.path().to_path_buf(),
        installed: Err("no install record".to_string()),
        not_installed: false,
        checkout: Some(home.path().to_path_buf()),
        registry: RegistryState::Unread,
        starts_programs: false,
        codex_home: None,
    };
    let problems = Provider::Codex.hook_problems(&context);
    let texts: Vec<&str> = problems
        .iter()
        .map(|problem| problem.problem.as_str())
        .collect();
    assert_eq!(texts.len(), 2, "{texts:?}");
    assert!(
        texts[0].starts_with("cannot read the Codex hooks file: "),
        "{texts:?}"
    );
    assert!(
        texts[1].contains("where Codex keeps its trust records: it is not valid TOML ("),
        "{texts:?}"
    );
    assert!(
        Provider::Codex
            .project_settings_problems(&context)
            .is_empty()
    );
}

/// Codex's statusline check looks in the folder its context names, which
/// `doctor` fills from `CODEX_HOME`: nothing here sets that variable.
#[test]
fn codex_checks_take_the_codex_home_folder_from_their_context() {
    let home = Temp::new();
    let config = format!(
        "[tui]\nstatus_line_provider = {{ server = \"babylon-statusline\", tool = \"statusline\" }}\n\n\
         [mcp_servers.babylon-statusline]\ncommand = \"{}/.local/bin/statusline\"\n\
         args = [\"codex\"]\n",
        home.path().display()
    );
    home.write(".codex/config.toml", &config);
    let elsewhere = home.join("elsewhere");
    let mut context = Context {
        home: home.path().to_path_buf(),
        installed: Err("no install record".to_string()),
        not_installed: false,
        checkout: None,
        registry: RegistryState::Unread,
        starts_programs: false,
        codex_home: None,
    };
    assert!(Provider::Codex.statusline_problems(&context).is_empty());

    // A folder that does not hold the entries.
    context.codex_home = Some(elsewhere.clone());
    let problems = Provider::Codex.statusline_problems(&context);
    assert_eq!(problems.len(), 1);
    assert!(
        problems[0].problem.starts_with(&format!(
            "`CODEX_HOME` is {}, and {} does not hold the Babylon entries",
            elsewhere.display(),
            elsewhere.join("config.toml").display()
        )),
        "{}",
        problems[0].problem
    );

    // The same folder once it holds them.
    home.write("elsewhere/config.toml", &config);
    assert!(Provider::Codex.statusline_problems(&context).is_empty());
}

/// What uninstall tells the owner to do by hand in a project is each
/// provider's own: one Babylon registers nothing with in a project says
/// nothing, so a caller that asks every provider prints no empty advice.
#[test]
fn a_provider_with_no_project_entries_has_no_by_hand_advice() {
    assert_eq!(
        Provider::Claude.by_hand_in_projects().as_deref(),
        Some(
            "if a project's .claude/settings.json or .claude/settings.local.json runs \
             `~/.local/bin/babylon hook claude` or `~/.local/bin/babylon hook`, remove that \
             entry by hand"
        )
    );
    assert_eq!(Provider::Codex.by_hand_in_projects(), None);
}
