//! `babylon why <path>`: the root instruction chain each installed provider
//! would load (ADR 0006, 0007, 0022), from fixture repositories laid out for
//! each discovery case.
//!
//! Every expected hash was computed outside Babylon, with Python's `xxhash`
//! package: `xxh3_128_hexdigest` over the file's bytes, followed for each
//! import by a zero byte, the import's path from the worktree's top folder,
//! a zero byte, its length in eight little-endian bytes and its bytes.
//!
//! Codex's fallback names (`project_doc_fallback_filenames`) come from its
//! configuration, which #26 reads; that fixture is #26's.

mod support;

use std::path::{Path, PathBuf};

use support::Home;

/// The Project instructions setting with `value`, as a settings file.
fn instruction_files(value: &str) -> String {
    format!(
        r#"{{"pluginConfigs":{{"cc-plugin-agents-md@builtin":{{"options":{{"instructionFiles":"{value}"}}}}}}}}"#
    )
}

/// A home with a Babylon checkout at `~/Projects/babylon`, whose registry
/// takes every repository under `~/Projects` as a project.
fn babylon_home() -> (Home, PathBuf) {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, "projects_root = \"~/Projects\"\n");
    (home, checkout)
}

/// Makes `~/Projects/<name>` a project with a manifest, so it is no
/// greenfield directory.
fn project(home: &Home, name: &str) -> PathBuf {
    let repo = home.git_repo(&format!("Projects/{name}"));
    home.write(&format!("Projects/{name}/package.json"), "{}\n");
    repo
}

/// Makes Codex installed in `home`: it keeps `~/.codex`.
fn install_codex(home: &Home) {
    home.folder(".codex");
}

fn why(home: &Home, checkout: &Path, path: &str) -> support::Outcome {
    home.babylon(["why", path]).dev_override(checkout).run()
}

/// The lines before the chains for `~/Projects/<name>`, the main checkout.
fn main_checkout(h: &str, name: &str) -> String {
    format!(
        "path: {h}/Projects/{name}\n\
         project: {name}\n\
         worktree: {h}/Projects/{name}\n\
         worktree kind: main checkout\n\
         repository: {h}/Projects/{name}/.git\n\
         greenfield directory: none\n"
    )
}

/// Asserts a successful run printed exactly `expected`.
fn assert_prints(out: &support::Outcome, expected: &str) {
    assert_eq!(out.stderr, "");
    assert_eq!(out.stdout, expected);
    assert_eq!(out.code, Some(0));
}

#[test]
fn an_agents_md_that_claude_md_imports_is_claude_codes_through_the_import_and_codexs_alone() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    project(&home, "imports");
    home.write("Projects/imports/CLAUDE.md", "@AGENTS.md\n");
    home.write(
        "Projects/imports/AGENTS.md",
        "Shared rules for every agent.\n",
    );
    let h = home.path().display().to_string();

    let before = why(&home, &checkout, &format!("{h}/Projects/imports"));
    home.write("Projects/imports/AGENTS.md", "Shared rules, now changed.\n");
    let after = why(&home, &checkout, &format!("{h}/Projects/imports"));

    // A `CLAUDE.md` is there, so Claude Code reads `AGENTS.md` only as
    // its import, and the version's hash covers it.
    assert_prints(
        &before,
        &format!(
            "{}claude chain:\n  1. 84576e9db5b3da676c8bdea6f55491d6  CLAUDE.md\n\
             codex chain:\n  1. c62a287de76a2429e31639493aac6fb0  AGENTS.md\n",
            main_checkout(&h, "imports")
        ),
    );
    // A changed import changes the version that imports it.
    assert_prints(
        &after,
        &format!(
            "{}claude chain:\n  1. a6cd01050f1cf8aaee72e9b8b80cb1e7  CLAUDE.md\n\
             codex chain:\n  1. c1048771ce293c3370570c6bad7ed893  AGENTS.md\n",
            main_checkout(&h, "imports")
        ),
    );
}

#[test]
fn an_agents_md_alone_is_each_providers_chain() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    project(&home, "agents-only");
    home.write("Projects/agents-only/AGENTS.md", "Only AGENTS.md here.\n");
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/agents-only"));

    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n  1. 9fb261db0334d3f8941a46fb320bc659  AGENTS.md\n\
             codex chain:\n  1. 9fb261db0334d3f8941a46fb320bc659  AGENTS.md\n",
            main_checkout(&h, "agents-only")
        ),
    );
}

#[test]
fn a_real_claude_md_with_a_symlinked_agents_md_and_a_claude_folder_one() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    project(&home, "linked");
    home.write(
        "Projects/linked/CLAUDE.md",
        "Claude rules, shared through a link.\n",
    );
    home.symlink(Path::new("CLAUDE.md"), "Projects/linked/AGENTS.md");
    home.write("Projects/linked/.claude/CLAUDE.md", "More Claude rules.\n");
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/linked"));

    // Codex reads the link through, under the link's own name.
    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n  1. 9814590ceb666e3d1d130bbd1c9706bf  CLAUDE.md\n  \
             2. 95bd504c228d5b092745389b0bc8a938  .claude/CLAUDE.md\n\
             codex chain:\n  1. 9814590ceb666e3d1d130bbd1c9706bf  AGENTS.md\n",
            main_checkout(&h, "linked")
        ),
    );
}

#[test]
fn the_project_instructions_setting_in_the_user_settings_reads_both_and_an_import_once() {
    let (home, checkout) = babylon_home();
    home.claude_settings(&instruction_files("claude-md-and-agents-md"));
    project(&home, "both");
    home.write("Projects/both/CLAUDE.md", "Claude rules.\n");
    home.write("Projects/both/AGENTS.md", "Agent rules.\n");
    project(&home, "imports");
    home.write("Projects/imports/CLAUDE.md", "@AGENTS.md\n");
    home.write(
        "Projects/imports/AGENTS.md",
        "Shared rules for every agent.\n",
    );
    let h = home.path().display().to_string();

    let both = why(&home, &checkout, &format!("{h}/Projects/both"));
    let imports = why(&home, &checkout, &format!("{h}/Projects/imports"));

    assert_prints(
        &both,
        &format!(
            "{}claude chain:\n  1. ca4182192868cc00ccc572180c4b8b7b  CLAUDE.md\n  \
             2. b679df8757c8739479c75cd0d94c2e58  AGENTS.md\n",
            main_checkout(&h, "both")
        ),
    );
    // `AGENTS.md` is already loaded, as `CLAUDE.md`'s import.
    assert_prints(
        &imports,
        &format!(
            "{}claude chain:\n  1. 84576e9db5b3da676c8bdea6f55491d6  CLAUDE.md\n",
            main_checkout(&h, "imports")
        ),
    );
}

#[test]
fn the_project_instructions_setting_in_the_managed_settings_wins_over_the_users() {
    let (home, checkout) = babylon_home();
    home.claude_settings(&instruction_files("claude-md-and-agents-md"));
    home.claude_managed_settings(&instruction_files("claude-md"));
    project(&home, "both");
    home.write("Projects/both/CLAUDE.md", "Claude rules.\n");
    home.write("Projects/both/AGENTS.md", "Agent rules.\n");
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/both"));

    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n  1. ca4182192868cc00ccc572180c4b8b7b  CLAUDE.md\n",
            main_checkout(&h, "both")
        ),
    );
}

#[test]
fn a_managed_drop_in_overrides_the_managed_settings_file() {
    let (home, checkout) = babylon_home();
    home.claude_managed_settings(&instruction_files("claude-md-and-agents-md"));
    home.write(
        &format!(
            "{}/managed-settings.d/50-instructions.json",
            support::CLAUDE_MANAGED_FOLDER
        ),
        &instruction_files("claude-md"),
    );
    project(&home, "both");
    home.write("Projects/both/CLAUDE.md", "Claude rules.\n");
    home.write("Projects/both/AGENTS.md", "Agent rules.\n");
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/both"));

    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n  1. ca4182192868cc00ccc572180c4b8b7b  CLAUDE.md\n",
            main_checkout(&h, "both")
        ),
    );
}

#[test]
fn an_import_in_a_fenced_block_holding_a_shorter_fence_is_not_followed() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    project(&home, "fenced");
    // The three backticks inside do not close the four-backtick block.
    home.write(
        "Projects/fenced/CLAUDE.md",
        "````markdown\n```\n@AGENTS.md\n```\n````\n",
    );
    home.write("Projects/fenced/AGENTS.md", "Agent rules.\n");
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/fenced"));

    // Under the default setting a `CLAUDE.md` keeps `AGENTS.md` out of
    // Claude Code's chain, and its hash covers its own bytes alone.
    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n  1. 88781e7021ccea7139da9bceb1a057b6  CLAUDE.md\n\
             codex chain:\n  1. b679df8757c8739479c75cd0d94c2e58  AGENTS.md\n",
            main_checkout(&h, "fenced")
        ),
    );
}

#[test]
fn a_lone_backtick_opens_no_code_span_so_an_import_after_it_is_followed() {
    let (home, checkout) = babylon_home();
    project(&home, "keys");
    home.write(
        "Projects/keys/CLAUDE.md",
        "Press the ` key, then see @docs/keys.md\n",
    );
    home.write("Projects/keys/docs/keys.md", "Keys.\n");
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/keys"));

    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n  1. fee073ab337990f4e2c047672cdf4f12  CLAUDE.md\n",
            main_checkout(&h, "keys")
        ),
    );
}

#[test]
fn codex_takes_an_agents_override_md_in_place_of_the_agents_md_beside_it() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    project(&home, "override");
    home.write(
        "Projects/override/AGENTS.override.md",
        "Override for Codex.\n",
    );
    home.write("Projects/override/AGENTS.md", "Plain agent rules.\n");
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/override"));

    // Claude Code knows no `AGENTS.override.md`.
    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n  1. a575e4ec9179815d961f629135a97057  AGENTS.md\n\
             codex chain:\n  1. 7382244d9d656242c4ce75abd140c784  AGENTS.override.md\n",
            main_checkout(&h, "override")
        ),
    );
}

#[test]
fn a_directory_named_as_an_instruction_file_is_passed_over() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    project(&home, "agents-folder");
    home.write("Projects/agents-folder/AGENTS.md/notes.md", "Not rules.\n");
    project(&home, "override-folder");
    home.write(
        "Projects/override-folder/AGENTS.override.md/notes.md",
        "Not rules.\n",
    );
    home.write("Projects/override-folder/AGENTS.md", "Plain agent rules.\n");
    let h = home.path().display().to_string();

    let agents_folder = why(&home, &checkout, &format!("{h}/Projects/agents-folder"));
    let override_folder = why(&home, &checkout, &format!("{h}/Projects/override-folder"));

    // With no fallback name configured, Codex has nothing after
    // `AGENTS.md`.
    assert_prints(
        &agents_folder,
        &format!(
            "{}claude chain: none\ncodex chain: none\n",
            main_checkout(&h, "agents-folder")
        ),
    );
    // Codex falls through a folder to the next name.
    assert_prints(
        &override_folder,
        &format!(
            "{}claude chain:\n  1. a575e4ec9179815d961f629135a97057  AGENTS.md\n\
             codex chain:\n  1. a575e4ec9179815d961f629135a97057  AGENTS.md\n",
            main_checkout(&h, "override-folder")
        ),
    );
}

#[test]
fn each_installed_provider_is_named_in_order_and_one_not_installed_is_absent() {
    let (home, checkout) = babylon_home();
    project(&home, "agents-only");
    home.write("Projects/agents-only/AGENTS.md", "Only AGENTS.md here.\n");
    let h = home.path().display().to_string();
    let path = format!("{h}/Projects/agents-only");

    let without_codex = why(&home, &checkout, &path);
    install_codex(&home);
    let with_codex = why(&home, &checkout, &path);

    assert_prints(
        &without_codex,
        &format!(
            "{}claude chain:\n  1. 9fb261db0334d3f8941a46fb320bc659  AGENTS.md\n",
            main_checkout(&h, "agents-only")
        ),
    );
    assert_prints(
        &with_codex,
        &format!(
            "{}claude chain:\n  1. 9fb261db0334d3f8941a46fb320bc659  AGENTS.md\n\
             codex chain:\n  1. 9fb261db0334d3f8941a46fb320bc659  AGENTS.md\n",
            main_checkout(&h, "agents-only")
        ),
    );
}

#[test]
fn run_from_the_babylon_checkout_another_projects_chain_is_its_own() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    // Babylon's own files would suppress the project's `AGENTS.md` for
    // Claude Code, and replace it for Codex, were they part of its chain.
    home.write("Projects/babylon/CLAUDE.md", "Babylon's own rules.\n");
    home.write("Projects/babylon/AGENTS.md", "Babylon's own agents.\n");
    home.write(
        "Projects/babylon/AGENTS.override.md",
        "Babylon's own override.\n",
    );
    project(&home, "plain");
    home.write("Projects/plain/AGENTS.md", "Project rules.\n");
    let h = home.path().display().to_string();

    let out = home
        .babylon(["why", "../plain"])
        .dev_override(&checkout)
        .current_dir(&checkout)
        .run();

    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n  1. 0f0879e2889c1629cc17ed74ee40a92d  AGENTS.md\n\
             codex chain:\n  1. 0f0879e2889c1629cc17ed74ee40a92d  AGENTS.md\n",
            main_checkout(&h, "plain")
        ),
    );
}

#[test]
fn user_level_instructions_are_never_part_of_a_chain() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    home.write(".claude/CLAUDE.md", "User-level Claude rules.\n");
    home.write(".codex/AGENTS.md", "User-level Codex rules.\n");
    home.write(".codex/AGENTS.override.md", "User-level Codex override.\n");
    project(&home, "plain");
    home.write("Projects/plain/AGENTS.md", "Project rules.\n");
    project(&home, "home-import");
    home.write(
        "Projects/home-import/CLAUDE.md",
        "@~/.claude/CLAUDE.md\nProject Claude rules.\n",
    );
    let h = home.path().display().to_string();

    let plain = why(&home, &checkout, &format!("{h}/Projects/plain"));
    let home_import = why(&home, &checkout, &format!("{h}/Projects/home-import"));

    // `~/.claude/CLAUDE.md` would suppress the project's `AGENTS.md` for
    // Claude Code, were it part of the chain.
    assert_prints(
        &plain,
        &format!(
            "{}claude chain:\n  1. 0f0879e2889c1629cc17ed74ee40a92d  AGENTS.md\n\
             codex chain:\n  1. 0f0879e2889c1629cc17ed74ee40a92d  AGENTS.md\n",
            main_checkout(&h, "plain")
        ),
    );
    // An import of the user-level file is outside the worktree, so the
    // hash is the file's bytes alone, and the import is not delivered.
    assert_prints(
        &home_import,
        &format!(
            "{}claude chain:\n  1. 16c6eb0363f037374d1e06a2fe4a6640  CLAUDE.md\n    \
             import not delivered: ~/.claude/CLAUDE.md (outside the worktree)\n\
             codex chain: none\n",
            main_checkout(&h, "home-import")
        ),
    );
}

#[test]
fn a_linked_worktree_gives_its_own_files_and_the_repository_is_the_common_directory() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    let dragunov = project(&home, "dragunov");
    home.worktree(&dragunov, "scratch/spike");
    home.write("Projects/dragunov/AGENTS.md", "Main checkout rules.\n");
    home.write("scratch/spike/AGENTS.md", "Spike rules.\n");
    home.folder("scratch/spike/src");
    let h = home.path().display().to_string();

    let main = why(&home, &checkout, &format!("{h}/Projects/dragunov"));
    let spike = why(&home, &checkout, &format!("{h}/scratch/spike/src"));

    assert_prints(
        &main,
        &format!(
            "{}claude chain:\n  1. 3a024a8d859fdb4a2e8d08868ac7157f  AGENTS.md\n\
             codex chain:\n  1. 3a024a8d859fdb4a2e8d08868ac7157f  AGENTS.md\n",
            main_checkout(&h, "dragunov")
        ),
    );
    assert_prints(
        &spike,
        &format!(
            "path: {h}/scratch/spike/src\n\
             project: dragunov\n\
             worktree: {h}/scratch/spike\n\
             worktree kind: linked worktree\n\
             repository: {h}/Projects/dragunov/.git\n\
             greenfield directory: none\n\
             claude chain:\n  1. 9f947a34357142749ccfc22411b8d64e  AGENTS.md\n\
             codex chain:\n  1. 9f947a34357142749ccfc22411b8d64e  AGENTS.md\n"
        ),
    );
}
