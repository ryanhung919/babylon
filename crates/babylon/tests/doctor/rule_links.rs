//! The `rule-links` check: each place `core/agents.toml` names leads to the
//! rules built for that agent, on a machine that links any.

use super::support::Home;
use super::{assert_healthy, doctor, healthy, notice};

const AGENTS: &str = "[one]\nfrom = [\"BABYLON.md\"]\n\
                      homes = [\"~/.one\", \"~/Accounts/*/home\", \"~/.config/one\"]\n\n\
                      [one.links]\n\"RULES.md\" = \"built/one.md\"\n";

fn with_rules() -> (Home, std::path::PathBuf) {
    let (home, checkout) = healthy();
    home.write("Projects/babylon/core/agents.toml", AGENTS);
    let built = home.write("Projects/babylon/core/built/one.md", "Be brief.\n");
    home.folder(".one");
    // Another program's folder, not this agent's home.
    home.folder(".config");
    home.folder("Accounts/a/home");
    home.folder("Accounts/b/home");
    assert!(built.starts_with(&checkout));
    (home, built)
}

#[test]
fn a_machine_that_links_no_rules_is_told_nothing() {
    let (home, _) = with_rules();
    home.write(".one/RULES.md", "Someone's own rules.\n");
    assert_healthy(&home);
}

#[test]
fn an_account_without_its_link_is_named_until_it_has_one() {
    let (home, built) = with_rules();
    let first = home.symlink(&built, ".one/RULES.md");
    // A link to the linked file leads there too.
    home.symlink(&first, "Accounts/a/home/RULES.md");

    let problem = format!(
        "{} does not lead to {}, so an agent starts without the owner's rules",
        home.join("Accounts/b/home/RULES.md").display(),
        built.display()
    );
    let out = doctor(&home, &[]);
    assert!(
        out.stdout.contains(&format!(
            "FAIL  rule-links\n      problem: {problem}\n      fix: run `cd {} && just \
             link-rules`\n",
            home.join("Projects/babylon").display()
        )),
        "{out:?}"
    );
    assert!(
        out.stdout
            .ends_with("unhealthy: 1 of 15 checks failed (rule-links)\n"),
        "{out:?}"
    );
    let said = notice(&home);
    assert!(
        said.contains(&format!("unhealthy (rule-links): {problem}.")),
        "{said}"
    );

    home.symlink(&built, "Accounts/b/home/RULES.md");
    assert_healthy(&home);
}

#[test]
fn links_into_a_checkout_that_moved_are_reported() {
    let (home, _) = with_rules();
    for place in [
        ".one/RULES.md",
        "Accounts/a/home/RULES.md",
        "Accounts/b/home/RULES.md",
    ] {
        home.symlink(&home.join("old/babylon/core/built/one.md"), place);
    }
    let out = doctor(&home, &[]);
    assert_eq!(out.stdout.matches("does not lead to").count(), 3, "{out:?}");
}

#[test]
fn a_link_to_another_file_of_the_rules_or_a_missing_folder_is_reported() {
    let (home, built) = with_rules();
    home.write(
        "Projects/babylon/core/agents.toml",
        "[one]\nhomes = [\"~/.one\"]\n\n[one.links]\n\"RULES.md\" = \"built/one.md\"\n\
         \"rules/extra.md\" = \"parts/extra.md\"\n",
    );
    home.write("Projects/babylon/core/parts/extra.md", "Extra.\n");
    // To a file of the rules since moved, by a relative path.
    home.symlink("../Projects/babylon/core/ALL.md".as_ref(), ".one/RULES.md");
    let out = doctor(&home, &[]);
    assert_eq!(out.stdout.matches("does not lead to").count(), 2, "{out:?}");

    std::fs::remove_file(home.join(".one/RULES.md")).expect("remove");
    home.symlink(&built, ".one/RULES.md");
    let out = doctor(&home, &[]);
    assert_eq!(out.stdout.matches("does not lead to").count(), 1, "{out:?}");
    assert!(
        out.stdout.contains(".one/rules/extra.md does not"),
        "{out:?}"
    );
}

#[test]
fn an_unreadable_list_of_agents_is_reported() {
    let (home, _) = with_rules();
    home.write("Projects/babylon/core/agents.toml", "[one\n");
    let out = doctor(&home, &[]);
    assert!(
        out.stdout.contains("core/agents.toml is unusable: "),
        "{out:?}"
    );
}
