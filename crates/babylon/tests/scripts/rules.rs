//! `just rules` and `just link-rules` (`scripts/build_rules.py`), run by the
//! real `uv` in a checkout and a home made here.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use super::support::{Home, real_program};
use super::{script, stdout};

const AGENTS: &str = "[one]\nfrom = [\"BABYLON.md\"]\n\n[one.links]\n\
                      \"~/.one/RULES.md\" = \"built/one.md\"\n\
                      \"~/.one/rules/extra.md\" = \"parts/extra.md\"\n\n\
                      [two]\nfrom = [\"BABYLON.md\", \"parts/extra.md\"]\n\n[two.links]\n\
                      \"~/.two/RULES.md\" = \"built/two.md\"\n\
                      \"~/Accounts/*/home/RULES.md\" = \"built/two.md\"\n";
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
        "[two]\nfrom = [\"BABYLON.md\"]\n",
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
    home.folder(".one/rules");
    home.folder("Accounts/a/home");
    home.folder("Accounts/b/home");
    // As the links were before: into core/, one of them to a file since moved.
    home.symlink(&home.join("babylon/core/BABYLON.md"), ".one/RULES.md");
    home.symlink(&home.join("babylon/core/extra.md"), ".one/rules/extra.md");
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
    assert!(!home.join(".two").exists());

    // Someone else's link is left alone as well, and a second run is quiet.
    fs::remove_file(&own).expect("remove");
    let other = home.write("other.md", "Other.\n");
    home.symlink(&other, "Accounts/b/home/RULES.md");
    assert_eq!(rules(&home, &["--link"]).status.code(), Some(1));
    assert_eq!(home.read("Accounts/b/home/RULES.md"), "Other.\n");
    fs::remove_file(&own).expect("remove");
    assert_eq!(rules(&home, &["--link"]).status.code(), Some(0));
    assert_eq!(stdout(&rules(&home, &["--link"])), "");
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
