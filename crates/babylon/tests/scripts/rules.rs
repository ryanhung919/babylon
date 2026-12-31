//! `just rules` and `just link-rules` (`scripts/build_rules.py`), run by the
//! real `uv` in a checkout and a home made here.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use super::support::{Home, real_program};
use super::{script, stdout};

const AGENTS: &str = "[one]\nfrom = [\"BABYLON.md\"]\nhomes = [\"~/.one\"]\n\n[one.links]\n\
                      \"RULES.md\" = \"built/one.md\"\n\
                      \"rules/extra.md\" = \"parts/extra.md\"\n\n\
                      [two]\nfrom = [\"BABYLON.md\", \"parts/extra.md\"]\n\
                      homes = [\"~/.config/two\", \"~/Accounts/*/home\"]\n\n[two.links]\n\
                      \"RULES.md\" = \"built/two.md\"\n";
const NOTE: &str = "<!-- Built from core/agents.toml. Edit core/BABYLON.md or core/parts/, \
                    then run `just rules`. -->\n\n";

fn checkout() -> Home {
    let home = Home::new();
    home.folder("babylon/.git");
    home.write("babylon/core/agents.toml", AGENTS);
    home.write("babylon/core/BABYLON.md", "# Shared\n\nBe brief.\n");
    home.write("babylon/core/parts/extra.md", "# Extra\n");
    let text = fs::read_to_string(script("build_rules.py")).expect("the script");
    home.write("babylon/scripts/build_rules.py", &text);
    home
}

/// `scripts/build_rules.py` of that checkout, with `uv`'s downloads in this
/// checkout's build folder, as the `init` tests keep them.
fn rules(home: &Home, args: &[&str]) -> Output {
    let uv = std::env::var_os("BABYLON_TEST_UV")
        .filter(|path| !path.is_empty())
        .map_or_else(|| real_program("uv"), PathBuf::from);
    let downloads = Path::new(env!("CARGO_TARGET_TMPDIR"));
    Command::new(uv)
        .args(["run", "--quiet"])
        .arg(home.join("babylon/scripts/build_rules.py"))
        .args(args)
        .current_dir(home.path())
        .env_clear()
        .env("HOME", home.path())
        .env("PATH", "/usr/bin:/bin")
        .env("UV_CACHE_DIR", downloads.join("uv-cache"))
        .env("UV_PYTHON_INSTALL_DIR", downloads.join("uv-python"))
        .output()
        .expect("run uv")
}

#[test]
fn each_agent_gets_one_file_and_the_check_fails_until_it_matches_its_parts() {
    let home = checkout();
    assert_eq!(rules(&home, &["--check"]).status.code(), Some(1));
    assert!(!home.join("babylon/core/built").exists());

    let out = rules(&home, &[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        home.read("babylon/core/built/one.md"),
        format!("{NOTE}# Shared\n\nBe brief.\n")
    );
    assert_eq!(
        home.read("babylon/core/built/two.md"),
        format!("{NOTE}# Shared\n\nBe brief.\n\n# Extra\n")
    );
    assert_eq!(rules(&home, &["--check"]).status.code(), Some(0));

    home.write("babylon/core/parts/extra.md", "# Other\n");
    let out = rules(&home, &["--check"]);
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(
        stdout(&out),
        "Out of date: core/built/two.md. Run `just rules`.\n"
    );

    // An agent taken out of the list leaves no file behind unnoticed.
    home.write(
        "babylon/core/agents.toml",
        "[two]\nfrom = [\"BABYLON.md\"]\nhomes = []\nlinks = {}\n",
    );
    let out = rules(&home, &[]);
    assert_eq!(out.status.code(), Some(1));
    assert!(stdout(&out).contains("core/built/one.md"), "{out:?}");
}

#[test]
fn a_name_an_agent_would_load_as_its_own_file_is_refused() {
    let home = checkout();
    home.write(
        "babylon/core/agents.toml",
        "[Claude]\nfrom = [\"BABYLON.md\"]\n",
    );
    assert_eq!(rules(&home, &[]).status.code(), Some(2));
    assert!(!home.join("babylon/core/built").exists());
}

#[test]
fn links_are_made_in_the_homes_there_are_and_nothing_else_is_replaced() {
    let home = checkout();
    home.folder(".one");
    // Another program's folder, not the second agent's home.
    home.folder(".config");
    home.folder("Accounts/a/home");
    home.folder("Accounts/b/home");
    // To another file of the rules, and to the checkout where it was before.
    home.symlink("../babylon/core/BABYLON.md".as_ref(), ".one/RULES.md");
    home.symlink(
        &home.join("old/core/built/two.md"),
        "Accounts/a/home/RULES.md",
    );
    let own = home.write("Accounts/b/home/RULES.md", "Their own.\n");

    let out = rules(&home, &["--link"]);

    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(
        stdout(&out).contains(&format!(
            "Left alone, not a link to these rules: {}",
            own.display()
        )),
        "{out:?}"
    );
    assert_eq!(home.read("Accounts/b/home/RULES.md"), "Their own.\n");
    for (place, file) in [
        (".one/RULES.md", "built/one.md"),
        (".one/rules/extra.md", "parts/extra.md"),
        ("Accounts/a/home/RULES.md", "built/two.md"),
    ] {
        assert_eq!(
            fs::read_link(home.join(place)).expect("a symlink"),
            home.join("babylon/core").join(file)
        );
    }
    assert!(!home.join(".config/two").exists());

    // Someone else's link is left alone, also when it ends in the rules, and a
    // second run is quiet.
    fs::remove_file(&own).expect("remove");
    let other = home.symlink(&home.join("babylon/core/BABYLON.md"), "other.md");
    home.symlink(&other, "Accounts/b/home/RULES.md");
    assert_eq!(rules(&home, &["--link"]).status.code(), Some(1));
    assert_eq!(fs::read_link(&own).expect("a symlink"), other);
    fs::remove_file(&own).expect("remove");
    assert_eq!(rules(&home, &["--link"]).status.code(), Some(0));
    assert_eq!(stdout(&rules(&home, &["--link"])), "");
}

#[test]
fn a_link_that_cannot_work_is_refused_and_one_that_fails_stops_no_other() {
    let home = checkout();
    home.folder(".one");
    for (place, target) in [
        ("~/.one", "built/on.md"),
        ("~/A/*/B/*", "built/one.md"),
        ("~/.one/account-*", "built/one.md"),
        ("/etc", "built/one.md"),
    ] {
        let table = format!(
            "[one]\nfrom = [\"BABYLON.md\"]\nhomes = [\"{place}\"]\n\n[one.links]\n\
             \"RULES.md\" = \"{target}\"\n"
        );
        home.write("babylon/core/agents.toml", &table);
        let out = rules(&home, &["--link"]);
        assert_eq!(out.status.code(), Some(2), "{place} {target}");
    }
    assert!(!home.join(".one/RULES.md").exists());

    home.write("babylon/core/agents.toml", AGENTS);
    home.folder(".config/two");
    home.set_mode(".one", 0o500);
    let out = rules(&home, &["--link"]);
    home.set_mode(".one", 0o700);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(stdout(&out).contains("Not linked: "), "{out:?}");
    assert!(home.join(".config/two/RULES.md").is_file());
}

#[test]
fn what_finder_leaves_in_the_folder_is_no_drift() {
    let home = checkout();
    rules(&home, &[]);
    home.write("babylon/core/built/.DS_Store", "");
    assert_eq!(rules(&home, &["--check"]).status.code(), Some(0));
}

#[test]
fn a_worktree_links_nothing() {
    let home = checkout();
    home.folder(".one");
    fs::remove_dir(home.join("babylon/.git")).expect("remove");
    home.write("babylon/.git", "gitdir: elsewhere\n");
    assert_eq!(rules(&home, &["--link"]).status.code(), Some(2));
    assert!(!home.join(".one/RULES.md").exists());
}
