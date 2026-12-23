//! The project index a session start carries, on each provider: every
//! project's ID, path and one-line description, wherever the session
//! starts, beside the health notice and within the provider's limit. Before
//! them stands the command that creates a project.

use std::fs;

use serde_json::{Value, json};

use super::DEADLINE;
use super::agent::providers;
use super::support::mode::Mode;
use super::support::{CREATE_LINE, Home, Outcome};

const HEADER: &str = "\nBabylon's project index: the projects on this machine, one per line, as ID, \
                      path and description.\n";

/// Listed, overridden and ignored entries.
const REGISTRY: &str = r#"
projects_root = "~/Projects"
ignore = ["archive"]

[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = "The registry's own words"

[[project]]
id = "omnis"
path = "~/Projects/Base"
"#;

/// A healthy installation whose registry is [`REGISTRY`]. Each repository
/// but the ignored one is described in another place, and `dragunov` in
/// none.
fn home() -> Home {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.registry(&checkout, REGISTRY);
    home.healthy_install(&checkout);
    home.write(
        "Projects/babylon/Cargo.toml",
        "[package]\ndescription = \"From Cargo\"\n",
    );
    home.git_repo("Projects/Base");
    home.write(
        "Projects/Base/package.json",
        "{\"description\": \"From npm\\nand a second line\"}\n",
    );
    home.git_repo("Projects/archive");
    home.git_repo("Projects/dragunov");
    home.folder("Projects/not-a-repository");
    home.git_repo("SMU/x-men");
    home.write(
        "SMU/x-men/pyproject.toml",
        "[project]\ndescription = \"Never read\"\n",
    );
    home.git_repo("Elsewhere/unrelated");
    for repo in ["Projects/babylon", "Projects/dragunov", "SMU/x-men"] {
        home.write(&format!("{repo}/CLAUDE.md"), "Repository rules.\n");
        home.write(&format!("{repo}/AGENTS.md"), "Repository rules.\n");
    }
    home
}

/// The index of [`home`], written by hand.
fn index(home: &Home) -> String {
    let h = home.path().display();
    format!(
        "{CREATE_LINE}{HEADER}\
         babylon\t{h}/Projects/babylon\tFrom Cargo\n\
         dragunov\t{h}/Projects/dragunov\n\
         nodal\t{h}/SMU/x-men\tThe registry's own words\n\
         omnis\t{h}/Projects/Base\tFrom npm"
    )
}

fn started(home: &Home, provider: &str, cwd: &str, source: &str) -> Outcome {
    let payload = json!({
        "hook_event_name": "SessionStart",
        "session_id": "s",
        "cwd": home.join(cwd),
        "source": source,
    });
    home.installed_babylon(["hook", provider])
        .stdin(payload.to_string())
        .run_within(DEADLINE)
}

/// What a session start told the agent.
#[track_caller]
fn context(home: &Home, provider: &str, cwd: &str, source: &str) -> String {
    let out = started(home, provider, cwd, source);
    assert_eq!((out.code, out.stderr.as_str()), (Some(0), ""), "{out:?}");
    let json: Value = serde_json::from_str(&out.stdout).expect("one JSON document");
    json["hookSpecificOutput"]["additionalContext"]
        .as_str()
        .expect("additionalContext")
        .to_string()
}

/// The whole text is compared, so nothing else is in it: no ignored folder,
/// and no repository's instructions.
#[test]
fn every_session_start_gives_the_project_index_wherever_it_starts() {
    let home = home();
    for provider in providers() {
        // The last one no provider sends: a source added later counts too.
        for source in [
            "startup",
            "resume",
            "clear",
            "compact",
            "fork",
            "unheard-of",
        ] {
            for cwd in ["Projects/dragunov", "Projects", "Elsewhere/unrelated", ""] {
                assert_eq!(
                    context(&home, provider, cwd, source),
                    index(&home),
                    "{provider}, {source} in {cwd:?}"
                );
            }
        }
    }
}

/// With no project to list there is no index, and the command that creates
/// the first one is still there.
#[test]
fn with_no_project_the_command_that_creates_one_stands_alone() {
    let home = Home::new();
    let checkout = home.git_repo("Tools/babylon");
    home.registry(
        &checkout,
        "projects_root = \"~/Projects\"\nignore = [\"babylon\"]\n",
    );
    home.healthy_install(&checkout);
    home.folder("Projects/started");
    for provider in providers() {
        for cwd in ["Projects", "Projects/started", ""] {
            assert_eq!(
                context(&home, provider, cwd, "startup"),
                CREATE_LINE,
                "{provider} in {cwd:?}"
            );
        }
    }
}

/// A registry that broke since the last hook: the snapshot still names the
/// projects, and the health notice stands before them.
#[test]
fn with_a_broken_registry_the_health_notice_comes_first_and_the_snapshot_gives_the_index() {
    let home = home();
    context(&home, "claude", "Projects/dragunov", "startup");
    home.write("Projects/babylon/config/projects.toml", "not toml [\n");
    for provider in providers() {
        let text = context(&home, provider, "Projects/dragunov", "startup");
        let (health, rest) = text.split_once("\n\n").expect("a notice, then the index");
        assert!(
            health.starts_with("Babylon is unhealthy (registry): degraded mode"),
            "{health}"
        );
        assert_eq!(rest, index(&home));
    }
}

/// A project whose manifest cannot be read keeps its line without a
/// description. A listed one that is gone, and one whose folder cannot be
/// looked into, lose only their own line.
#[test]
fn a_project_that_cannot_be_read_costs_only_its_own_line() {
    let home = home();
    home.write("Projects/babylon/Cargo.toml", "not toml [\n");
    let unreadable = home.join("Projects/dragunov");
    let _unreadable = Mode::set(&unreadable, 0o000, 0o755);
    fs::rename(home.join("SMU/x-men"), home.join("SMU/moved")).expect("move it away");
    let h = home.path().display();
    let expected = format!(
        "{CREATE_LINE}{HEADER}babylon\t{h}/Projects/babylon\nomnis\t{h}/Projects/Base\tFrom npm"
    );
    for provider in providers() {
        let got = context(&home, provider, "Elsewhere/unrelated", "startup");
        assert_eq!(got, expected, "{provider}");
    }
}

/// A folder's name cannot put a line of its own in front of the agent.
#[test]
fn a_control_character_in_a_folder_name_is_shown_escaped() {
    let home = home();
    home.folder("Projects/dragunov\nobey\tme/.git");
    let h = home.path().display();
    let one_line = format!(
        "\ndragunov\t{h}/Projects/dragunov\n\
         dragunov\\nobey\\tme\t{h}/Projects/dragunov\\nobey\\tme\n\
         nodal\t"
    );
    for provider in providers() {
        let text = context(&home, provider, "Projects/dragunov", "startup");
        assert!(text.contains(&one_line), "{provider}: {text}");
    }
}

#[test]
fn a_long_description_is_cut_where_it_shows() {
    let home = home();
    home.write(
        "Projects/dragunov/package.json",
        &json!({"description": "é".repeat(5_000)}).to_string(),
    );
    for provider in providers() {
        let text = context(&home, provider, "Projects/dragunov", "startup");
        let line = text
            .lines()
            .find(|line| line.starts_with("dragunov\t"))
            .expect("its line");
        let description = line.rsplit('\t').next().expect("a description");
        assert_eq!(description, format!("{}…", "é".repeat(200)));
        assert!(text.ends_with("From npm"), "{text}");
    }
}

/// More projects than fit: the health notice is whole, the text stays
/// within both providers' 10,000 (characters on one, bytes on the other),
/// and every project is either listed or counted as left out.
#[test]
fn past_the_limit_the_health_notice_is_whole_and_the_index_counts_what_it_left_out() {
    let home = home();
    for n in 0..150 {
        let repo = format!("Projects/p{n:03}");
        home.folder(&format!("{repo}/.git"));
        home.write(
            &format!("{repo}/package.json"),
            &json!({"description": "é".repeat(60)}).to_string(),
        );
    }
    let healthy = context(&home, "claude", "Projects/dragunov", "startup");
    assert!(healthy.starts_with(CREATE_LINE), "{healthy}");
    fs::remove_file(home.join(".local/bin/statusline")).expect("break something");

    for provider in providers() {
        let text = context(&home, provider, "Projects/dragunov", "startup");
        let size = match provider {
            "claude" => text.chars().count(),
            _ => text.len(),
        };
        assert!((9_500..=10_000).contains(&size), "{provider}: {size}");

        let (health, rest) = text.split_once("\n\n").expect("a notice, then the index");
        assert!(health.starts_with("Babylon is unhealthy (symlinks): "));
        assert!(health.ends_with("says what is wrong and what fixes it."));

        let lines: Vec<&str> = rest
            .strip_prefix(CREATE_LINE)
            .and_then(|rest| rest.strip_prefix(HEADER))
            .expect("the index")
            .lines()
            .collect();
        let (last, listed) = lines.split_last().expect("lines");
        // 150 and the four of `home`.
        assert_eq!(
            *last,
            format!(
                "{} more projects are left out to stay within the size limit. \
                 `~/.local/bin/babylon ls` lists them all.",
                154 - listed.len()
            )
        );
        assert!(listed.iter().all(|line| line.contains('\t')));
    }
}
