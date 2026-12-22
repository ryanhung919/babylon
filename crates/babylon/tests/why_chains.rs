//! `babylon why <path>`: the instruction chain each installed provider
//! would load (ADR 0006, 0007, 0022), from fixture repositories laid out for
//! each discovery case: nested files, rules, each provider's exclusions,
//! configuration and size budget, and imports that are not delivered.
//!
//! Every expected hash was computed outside Babylon, with Python's `xxhash`
//! package: `xxh3_128_hexdigest` over the file's bytes, followed for each
//! import it delivers by a zero byte, the import's path from the worktree's
//! top folder, a zero byte, its length in eight little-endian bytes and its
//! bytes.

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
         greenfield directory: none\n\
         {}",
        support::project_default_lines(name)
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
             {}\
             claude chain:\n  1. 9f947a34357142749ccfc22411b8d64e  AGENTS.md\n\
             codex chain:\n  1. 9f947a34357142749ccfc22411b8d64e  AGENTS.md\n",
            support::project_default_lines("dragunov")
        ),
    );
}

/// Writes the user's Codex configuration, `~/.codex/config.toml`, which
/// also makes Codex installed.
fn codex_config(home: &Home, toml: &str) {
    home.write(".codex/config.toml", toml);
}

#[test]
fn nested_instruction_files_follow_from_the_top_down_to_the_target_and_no_sibling() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    project(&home, "nested");
    home.write("Projects/nested/CLAUDE.md", "Top Claude rules.\n");
    home.write("Projects/nested/AGENTS.md", "Top agent rules.\n");
    home.write("Projects/nested/sub/CLAUDE.md", "Sub Claude rules.\n");
    home.write("Projects/nested/sub/AGENTS.md", "Sub agent rules.\n");
    home.write(
        "Projects/nested/sub/deep/CLAUDE.local.md",
        "Deep local rules.\n",
    );
    home.write("Projects/nested/other/CLAUDE.md", "Sibling rules.\n");
    home.write("Projects/nested/other/AGENTS.md", "Sibling rules.\n");
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/nested/sub/deep"));

    // A `CLAUDE.md` in the chain keeps every `AGENTS.md` out of Claude
    // Code's.
    assert_prints(
        &out,
        &format!(
            "path: {h}/Projects/nested/sub/deep\n\
             project: nested\n\
             worktree: {h}/Projects/nested\n\
             worktree kind: main checkout\n\
             repository: {h}/Projects/nested/.git\n\
             greenfield directory: none\n\
             {}\
             claude chain:\n\
             \x20 1. 44696d86bdde8bb795e49006a7d746b9  CLAUDE.md\n\
             \x20 2. a5a6446a7fbe5c3d62b1e1ec4c10c55c  sub/CLAUDE.md\n\
             \x20 3. cc7d0306349d5d8a045956410a9c9e0e  sub/deep/CLAUDE.local.md\n\
             codex chain:\n\
             \x20 1. bd08f33bbbda9b6485a3381096a9a69d  AGENTS.md\n\
             \x20 2. 78901a3de268ee0d4eac1001ed7f778f  sub/AGENTS.md\n",
            support::project_default_lines("nested")
        ),
    );
}

/// The lines before the chains for `<path>` in `~/Projects/<name>`, the
/// main checkout.
fn in_main_checkout(h: &str, name: &str, path: &str) -> String {
    format!(
        "path: {h}/Projects/{name}/{path}\n\
         project: {name}\n\
         worktree: {h}/Projects/{name}\n\
         worktree kind: main checkout\n\
         repository: {h}/Projects/{name}/.git\n\
         greenfield directory: none\n\
         {}",
        support::project_default_lines(name)
    )
}

#[test]
fn an_unscoped_rule_always_applies_and_a_path_scoped_one_only_to_its_paths() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    project(&home, "rules");
    home.write("Projects/rules/CLAUDE.md", "Project rules.\n");
    home.write(
        "Projects/rules/.claude/rules/general.md",
        "Always tidy up.\n",
    );
    home.write(
        "Projects/rules/.claude/rules/rust.md",
        "---\npaths:\n  - \"src/**/*.rs\"\n---\nUse rustfmt.\n",
    );
    home.write("Projects/rules/src/main.rs", "fn main() {}\n");
    home.write("Projects/rules/docs/guide.md", "Guide.\n");
    let h = home.path().display().to_string();

    let source = why(&home, &checkout, &format!("{h}/Projects/rules/src/main.rs"));
    let guide = why(
        &home,
        &checkout,
        &format!("{h}/Projects/rules/docs/guide.md"),
    );

    // A directory's rules come after its instruction files. Codex has no
    // rules.
    assert_prints(
        &source,
        &format!(
            "{}claude chain:\n\
             \x20 1. 0f0879e2889c1629cc17ed74ee40a92d  CLAUDE.md\n\
             \x20 2. 3c6add44915ce0d7084cf93de2c665ac  .claude/rules/general.md\n\
             \x20 3. f3d106be84e41cc029d826fd8b68d9a6  .claude/rules/rust.md\n\
             codex chain: none\n",
            in_main_checkout(&h, "rules", "src/main.rs")
        ),
    );
    assert_prints(
        &guide,
        &format!(
            "{}claude chain:\n\
             \x20 1. 0f0879e2889c1629cc17ed74ee40a92d  CLAUDE.md\n\
             \x20 2. 3c6add44915ce0d7084cf93de2c665ac  .claude/rules/general.md\n\
             codex chain: none\n",
            in_main_checkout(&h, "rules", "docs/guide.md")
        ),
    );
}

#[test]
fn claude_md_excludes_from_the_user_project_local_and_managed_settings_all_count() {
    let (home, checkout) = babylon_home();
    project(&home, "excludes");
    home.write("Projects/excludes/CLAUDE.md", "Top rules.\n");
    home.write("Projects/excludes/a/CLAUDE.md", "A rules.\n");
    home.write("Projects/excludes/a/b/CLAUDE.md", "B rules.\n");
    home.write("Projects/excludes/a/b/c/CLAUDE.md", "C rules.\n");
    home.write("Projects/excludes/a/b/c/d/CLAUDE.md", "D rules.\n");
    home.write("Projects/excludes/a/b/c/d/e/CLAUDE.md", "E rules.\n");
    home.claude_settings(r#"{"claudeMdExcludes": ["**/a/CLAUDE.md"]}"#);
    home.write(
        "Projects/excludes/.claude/settings.json",
        r#"{"claudeMdExcludes": ["**/b/CLAUDE.md"]}"#,
    );
    home.write(
        "Projects/excludes/.claude/settings.local.json",
        r#"{"claudeMdExcludes": ["**/c/CLAUDE.md"]}"#,
    );
    home.claude_managed_settings(r#"{"claudeMdExcludes": ["**/d/CLAUDE.md"]}"#);
    let h = home.path().display().to_string();

    let out = why(
        &home,
        &checkout,
        &format!("{h}/Projects/excludes/a/b/c/d/e"),
    );

    // The arrays of every layer merge.
    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n\
             \x20 1. 810d81645c67008f84c0ddceffcb7556  CLAUDE.md\n\
             \x20 2. 88a93b2aa55305eba67016952427bbe6  a/b/c/d/e/CLAUDE.md\n",
            in_main_checkout(&h, "excludes", "a/b/c/d/e")
        ),
    );
}

#[test]
fn a_symlinked_rule_or_claude_md_is_excluded_by_a_pattern_matching_its_target() {
    let (home, checkout) = babylon_home();
    project(&home, "linked-out");
    home.write("Projects/linked-out/CLAUDE.md", "Top rules.\n");
    home.write("Projects/linked-out/docs/rules/shared.md", "Shared rule.\n");
    home.write("Projects/linked-out/docs/rules/sub.md", "Sub rules.\n");
    home.symlink(
        Path::new("../../docs/rules/shared.md"),
        "Projects/linked-out/.claude/rules/shared.md",
    );
    home.symlink(
        Path::new("../docs/rules/sub.md"),
        "Projects/linked-out/sub/CLAUDE.md",
    );
    home.claude_settings(r#"{"claudeMdExcludes": ["**/docs/rules/**"]}"#);
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/linked-out/sub"));

    // Neither spelt path is under `docs/rules`; both targets are.
    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n\
             \x20 1. 810d81645c67008f84c0ddceffcb7556  CLAUDE.md\n",
            in_main_checkout(&h, "linked-out", "sub")
        ),
    );
}

#[test]
fn codex_takes_a_configured_fallback_name_where_no_agents_md_is() {
    let (home, checkout) = babylon_home();
    codex_config(&home, "project_doc_fallback_filenames = [\"TEAM.md\"]\n");
    project(&home, "fallback");
    home.write("Projects/fallback/TEAM.md", "Team rules.\n");
    home.write("Projects/fallback/sub/AGENTS.md", "Sub agent rules.\n");
    home.write("Projects/fallback/sub/TEAM.md", "Sub team rules.\n");
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/fallback/sub"));

    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n\
             \x20 1. 78901a3de268ee0d4eac1001ed7f778f  sub/AGENTS.md\n\
             codex chain:\n\
             \x20 1. 693ee0c4462305f7247bd634a7c0d9f9  TEAM.md\n\
             \x20 2. 78901a3de268ee0d4eac1001ed7f778f  sub/AGENTS.md\n",
            in_main_checkout(&h, "fallback", "sub")
        ),
    );
}

#[test]
fn codex_takes_a_nested_agents_override_md_in_place_of_the_agents_md_beside_it() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    project(&home, "override");
    home.write("Projects/override/AGENTS.md", "Top agent rules.\n");
    home.write("Projects/override/sub/AGENTS.md", "Sub agent rules.\n");
    home.write(
        "Projects/override/sub/AGENTS.override.md",
        "Sub override.\n",
    );
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/override/sub"));

    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n\
             \x20 1. bd08f33bbbda9b6485a3381096a9a69d  AGENTS.md\n\
             \x20 2. 78901a3de268ee0d4eac1001ed7f778f  sub/AGENTS.md\n\
             codex chain:\n\
             \x20 1. bd08f33bbbda9b6485a3381096a9a69d  AGENTS.md\n\
             \x20 2. 2fa9f787a5403afbacb9b8259caf0ad0  sub/AGENTS.override.md\n",
            in_main_checkout(&h, "override", "sub")
        ),
    );
}

#[test]
fn a_root_marker_from_the_system_configuration_moves_codexs_top_and_a_projects_cannot() {
    let (home, checkout) = babylon_home();
    let h = home.path().display().to_string();
    home.codex_system_config("project_root_markers = [\".codex-root\"]\n");
    codex_config(
        &home,
        &format!("[projects.\"{h}/Projects/marker/pkg/src\"]\ntrust_level = \"trusted\"\n"),
    );
    project(&home, "marker");
    home.write("Projects/marker/AGENTS.md", "Top agent rules.\n");
    home.write("Projects/marker/pkg/.codex-root", "");
    home.write("Projects/marker/pkg/AGENTS.md", "Package rules.\n");
    // A trusted project's own layer may not set the markers.
    home.write(
        "Projects/marker/pkg/.codex/config.toml",
        "project_root_markers = [\".git\"]\n",
    );
    home.folder("Projects/marker/pkg/src");

    let out = why(&home, &checkout, &format!("{h}/Projects/marker/pkg/src"));

    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n\
             \x20 1. bd08f33bbbda9b6485a3381096a9a69d  AGENTS.md\n\
             \x20 2. 7af5aafee55cf8e809c69b71b14d62f7  pkg/AGENTS.md\n\
             codex chain:\n\
             \x20 1. 7af5aafee55cf8e809c69b71b14d62f7  pkg/AGENTS.md\n",
            in_main_checkout(&h, "marker", "pkg/src")
        ),
    );
}

#[test]
fn a_trusted_projects_own_codex_layer_sets_its_fallback_names_and_budget() {
    let (home, checkout) = babylon_home();
    let h = home.path().display().to_string();
    codex_config(
        &home,
        &format!("[projects.\"{h}/Projects/own-layer\"]\ntrust_level = \"trusted\"\n"),
    );
    project(&home, "own-layer");
    home.write(
        "Projects/own-layer/.codex/config.toml",
        "project_doc_fallback_filenames = [\"TEAM.md\"]\n\
         project_doc_max_bytes = 5\n\
         project_root_markers = [\".codex-root\"]\n",
    );
    home.write("Projects/own-layer/TEAM.md", "Team rules.\n");
    home.write("Projects/own-layer/sub/.codex-root", "");
    home.write("Projects/own-layer/sub/AGENTS.md", "Sub rules.\n");

    let out = why(&home, &checkout, &format!("{h}/Projects/own-layer/sub"));

    // The top stays at `.git`, so `TEAM.md` is read; its twelve bytes
    // cross the five-byte budget.
    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n\
             \x20 1. 32bb3783b6a9008a8e00b4eca88a859a  sub/AGENTS.md\n\
             codex chain:\n\
             \x20 1. 693ee0c4462305f7247bd634a7c0d9f9  TEAM.md  (the provider cuts it short)\n\
             \x20 2. 32bb3783b6a9008a8e00b4eca88a859a  sub/AGENTS.md  (the provider skips it)\n",
            in_main_checkout(&h, "own-layer", "sub")
        ),
    );
}

#[test]
fn an_untrusted_codex_project_has_no_codex_chain() {
    let (home, checkout) = babylon_home();
    let h = home.path().display().to_string();
    codex_config(
        &home,
        &format!("[projects.\"{h}/Projects/untrusted\"]\ntrust_level = \"untrusted\"\n"),
    );
    project(&home, "untrusted");
    home.write("Projects/untrusted/AGENTS.md", "Top agent rules.\n");

    let out = why(&home, &checkout, &format!("{h}/Projects/untrusted"));

    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n\
             \x20 1. bd08f33bbbda9b6485a3381096a9a69d  AGENTS.md\n\
             codex chain: none\n",
            main_checkout(&h, "untrusted")
        ),
    );
}

#[test]
fn a_codex_budget_of_zero_bytes_turns_codexs_chain_off() {
    let (home, checkout) = babylon_home();
    codex_config(&home, "project_doc_max_bytes = 0\n");
    project(&home, "no-budget");
    home.write("Projects/no-budget/AGENTS.md", "Top agent rules.\n");
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/no-budget"));

    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n\
             \x20 1. bd08f33bbbda9b6485a3381096a9a69d  AGENTS.md\n\
             codex chain: none\n",
            main_checkout(&h, "no-budget")
        ),
    );
}

#[test]
fn codexs_shared_budget_cuts_the_file_that_crosses_it_and_skips_the_deeper_ones() {
    let (home, checkout) = babylon_home();
    // Twenty bytes for the top file leave ten for the next.
    codex_config(&home, "project_doc_max_bytes = 30\n");
    project(&home, "budget");
    home.write("Projects/budget/AGENTS.md", "Top rules, 20 bytes\n");
    home.write("Projects/budget/sub/AGENTS.md", "Sub rules, 20 bytes\n");
    home.write(
        "Projects/budget/sub/deep/AGENTS.md",
        "Deep rules, 21 bytes\n",
    );
    let h = home.path().display().to_string();
    let target = format!("{h}/Projects/budget/sub/deep");

    let text = why(&home, &checkout, &target);
    let json = home
        .babylon(["why", &target, "--json"])
        .dev_override(&checkout)
        .run();

    assert_prints(
        &text,
        &format!(
            "{}claude chain:\n\
             \x20 1. d1f0c4672a3716a0fcff46f07d477944  AGENTS.md\n\
             \x20 2. 31429bc346c786124abce66345bcb559  sub/AGENTS.md\n\
             \x20 3. 2621b1975c4889c34d0daf7aa42b8f34  sub/deep/AGENTS.md\n\
             codex chain:\n\
             \x20 1. d1f0c4672a3716a0fcff46f07d477944  AGENTS.md\n\
             \x20 2. 31429bc346c786124abce66345bcb559  sub/AGENTS.md  (the provider cuts it short)\n\
             \x20 3. 2621b1975c4889c34d0daf7aa42b8f34  sub/deep/AGENTS.md  (the provider skips it)\n",
            in_main_checkout(&h, "budget", "sub/deep")
        ),
    );
    assert_eq!(json.stderr, "");
    let answer: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
    assert_eq!(
        answer["project"]["chains"]["codex"],
        serde_json::json!([
            {"path": "AGENTS.md", "hash": "d1f0c4672a3716a0fcff46f07d477944",
             "native": "whole", "not_delivered": []},
            {"path": "sub/AGENTS.md", "hash": "31429bc346c786124abce66345bcb559",
             "native": "cut", "not_delivered": []},
            {"path": "sub/deep/AGENTS.md", "hash": "2621b1975c4889c34d0daf7aa42b8f34",
             "native": "skipped", "not_delivered": []},
        ])
    );
}

#[test]
fn a_selected_codex_profile_overrides_the_user_layers_names_markers_and_budget() {
    let (home, checkout) = babylon_home();
    // Without the profile, the budget of zero turns the chain off.
    codex_config(
        &home,
        "profile = \"team\"\n\
         project_doc_fallback_filenames = [\"OTHER.md\"]\n\
         project_doc_max_bytes = 0\n\
         \n\
         [profiles.team]\n\
         project_doc_fallback_filenames = [\"TEAM.md\"]\n\
         project_root_markers = [\".team-root\"]\n\
         project_doc_max_bytes = 8\n",
    );
    project(&home, "profile");
    home.write("Projects/profile/OTHER.md", "Other rules.\n");
    home.write("Projects/profile/TEAM.md", "Team rules.\n");
    home.write("Projects/profile/sub/.team-root", "");
    home.write("Projects/profile/sub/OTHER.md", "Sub other rules.\n");
    home.write("Projects/profile/sub/TEAM.md", "Sub team rules.\n");
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/profile/sub"));

    assert_prints(
        &out,
        &format!(
            "{}claude chain: none\n\
             codex chain:\n\
             \x20 1. 75d3d26782cd1d161c7180739c46db0c  sub/TEAM.md  (the provider cuts it short)\n",
            in_main_checkout(&h, "profile", "sub")
        ),
    );
}

#[test]
fn claude_code_skips_a_file_over_four_mebibytes_and_cuts_one_whose_import_is() {
    let (home, checkout) = babylon_home();
    let over = format!("{}\n", "x".repeat(4 * 1024 * 1024));
    project(&home, "big");
    home.write("Projects/big/CLAUDE.md", "Top rules.\n@notes.md\n");
    home.write("Projects/big/notes.md", &over);
    home.write("Projects/big/sub/CLAUDE.md", &over);
    let h = home.path().display().to_string();

    let out = why(&home, &checkout, &format!("{h}/Projects/big/sub"));

    assert_prints(
        &out,
        &format!(
            "{}claude chain:\n\
             \x20 1. aa2b07408f420a15857f4cb62a0447d2  CLAUDE.md  (the provider cuts it short)\n\
             \x20 2. 633f716232007918ca50fd98f669d874  sub/CLAUDE.md  (the provider skips it)\n",
            in_main_checkout(&h, "big", "sub")
        ),
    );
}

#[test]
fn a_linked_worktree_walks_its_own_folders_and_codex_trusts_it_as_its_main_checkout() {
    let (home, checkout) = babylon_home();
    install_codex(&home);
    let spiked = project(&home, "spiked");
    home.worktree(&spiked, "scratch/spiked");
    home.write("Projects/spiked/AGENTS.md", "Main checkout rules.\n");
    home.write("scratch/spiked/AGENTS.md", "Spike rules.\n");
    home.write("scratch/spiked/src/AGENTS.md", "Spike src rules.\n");
    let h = home.path().display().to_string();
    let target = format!("{h}/scratch/spiked/src");
    let head = format!(
        "path: {h}/scratch/spiked/src\n\
         project: spiked\n\
         worktree: {h}/scratch/spiked\n\
         worktree kind: linked worktree\n\
         repository: {h}/Projects/spiked/.git\n\
         greenfield directory: none\n\
         {}",
        support::project_default_lines("spiked")
    );

    let trusted = why(&home, &checkout, &target);
    codex_config(
        &home,
        &format!("[projects.\"{h}/Projects/spiked\"]\ntrust_level = \"untrusted\"\n"),
    );
    let untrusted = why(&home, &checkout, &target);

    assert_prints(
        &trusted,
        &format!(
            "{head}claude chain:\n\
             \x20 1. 9f947a34357142749ccfc22411b8d64e  AGENTS.md\n\
             \x20 2. 4fde1947a95a97f850ec88da20ee7082  src/AGENTS.md\n\
             codex chain:\n\
             \x20 1. 9f947a34357142749ccfc22411b8d64e  AGENTS.md\n\
             \x20 2. 4fde1947a95a97f850ec88da20ee7082  src/AGENTS.md\n"
        ),
    );
    // Codex reads a linked worktree's trust from its main checkout's entry.
    assert_prints(
        &untrusted,
        &format!(
            "{head}claude chain:\n\
             \x20 1. 9f947a34357142749ccfc22411b8d64e  AGENTS.md\n\
             \x20 2. 4fde1947a95a97f850ec88da20ee7082  src/AGENTS.md\n\
             codex chain: none\n"
        ),
    );
}

#[test]
fn an_import_outside_the_worktree_and_a_missing_one_are_listed_as_not_delivered() {
    let (home, checkout) = babylon_home();
    project(&home, "unresolved");
    home.write("Projects/outside.md", "Outside rules.\n");
    home.write(
        "Projects/unresolved/CLAUDE.md",
        "Read these.\n@../outside.md\n@missing.md\n",
    );
    let h = home.path().display().to_string();
    let target = format!("{h}/Projects/unresolved");

    let text = why(&home, &checkout, &target);
    let json = home
        .babylon(["why", &target, "--json"])
        .dev_override(&checkout)
        .run();

    // Neither import adds to the hash.
    assert_prints(
        &text,
        &format!(
            "{}claude chain:\n\
             \x20 1. 9f036359b3b80efed3435a07cab1f6cd  CLAUDE.md\n\
             \x20   import not delivered: ../outside.md (outside the worktree)\n\
             \x20   import not delivered: missing.md (not found)\n",
            main_checkout(&h, "unresolved")
        ),
    );
    assert_eq!(json.stderr, "");
    let answer: serde_json::Value = serde_json::from_str(&json.stdout).expect("valid JSON");
    assert_eq!(
        answer["project"]["chains"]["claude"],
        serde_json::json!([{
            "path": "CLAUDE.md",
            "hash": "9f036359b3b80efed3435a07cab1f6cd",
            "native": "whole",
            "not_delivered": [
                {"import": "../outside.md", "reason": "outside_worktree"},
                {"import": "missing.md", "reason": "not_found"},
            ],
        }])
    );
}
