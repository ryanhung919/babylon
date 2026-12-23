//! The `project-bootstrap` skill: the folder install keeps it in, and the
//! links that lead each skill folder an agent reads to it. Every expected
//! message is written by hand.

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};

use super::{Machine, assert_no_leftovers, assert_unchanged, contents, ok, target};
use crate::support::mode::Mode;
use crate::support::{Entry, Home, changes};

/// The folder install writes, and the skill's text in it.
const FOLDER: &str = ".local/share/babylon/skills/project-bootstrap";
const TEXT: &str = ".local/share/babylon/skills/project-bootstrap/SKILL.md";
/// The link in the shared skill folder and the one in Claude Code's.
const LINKS: [&str; 2] = [
    ".agents/skills/project-bootstrap",
    ".claude/skills/project-bootstrap",
];

/// The skill as it is in the repository, read when the test runs.
fn source() -> String {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../core/skills/project-bootstrap/SKILL.md");
    fs::read_to_string(path).expect("read the skill")
}

/// The skill is in place and both links lead to it, with nothing of a
/// killed run beside them.
#[track_caller]
fn assert_installed(home: &Home) {
    let files = home.files();
    assert_eq!(contents(&files, TEXT), (source(), 0o644));
    for link in LINKS {
        assert_eq!(target(&files, link), home.join(FOLDER), "{link}");
    }
    assert_no_leftovers(&files);
}

/// Nothing of the skill is left, and nothing of a killed run.
#[track_caller]
fn assert_gone(home: &Home) {
    let files = home.files();
    let left: Vec<&PathBuf> = files
        .keys()
        .filter(|path| path.to_string_lossy().contains("project-bootstrap"))
        .collect();
    assert_eq!(left, Vec::<&PathBuf>::new());
    assert!(!home.join(".local/share/babylon").exists());
    assert_no_leftovers(&files);
}

/// What install says of something of the owner's at `link`.
fn left(home: &Home, link: &str) -> String {
    format!(
        "left {} as it is, because it is not Babylon's; the project-bootstrap skill was not \
         linked there\n",
        home.join(link).display()
    )
}

/// What a run killed at some step leaves: its name, and how to get there.
type Killed = (&'static str, fn(&Home));

/// What `home` holds at `place` and below it.
fn held_at(home: &Home, place: &str) -> BTreeMap<PathBuf, Entry> {
    let mut files = home.files();
    files.retain(|path, _| path.starts_with(place));
    files
}

#[test]
fn install_links_the_skill_into_both_skill_folders_and_a_second_install_changes_nothing() {
    let machine = Machine::new();
    ok(machine.install());
    assert_installed(&machine.home);
    let before = machine.home.files();

    let stdout = ok(machine.install());

    assert!(stdout.contains(": nothing changed\n"), "{stdout}");
    assert_eq!(machine.home.files(), before);
}

/// Claude Code and Codex read both fields at the top of the file; what the
/// skill runs is the command every session start gives.
#[test]
fn the_skill_is_named_for_its_folder_and_runs_the_command_every_session_start_gives() {
    let text = source();
    assert!(
        text.starts_with("---\nname: project-bootstrap\ndescription: "),
        "{text}"
    );
    let command = "~/.local/bin/babylon init <name> --python|--typescript|--rust \
                   [--fastapi|--nextjs] [--local] [--dry-run]";
    assert!(text.contains(&format!("\n{command}\n")), "{text}");
    assert!(crate::support::CREATE_LINE.contains(&format!("`{command}`")));
}

#[test]
fn an_install_with_a_changed_skill_replaces_its_text_and_leaves_the_links() {
    let machine = Machine::new();
    let home = &machine.home;
    ok(machine.install());
    let before = home.files();
    home.write(TEXT, "The skill of an older build.\n");

    let stdout = ok(machine.install());

    assert!(stdout.starts_with("installed babylon "), "{stdout}");
    assert_installed(home);
    assert_eq!(
        changes(&before, &home.files()),
        [format!("rewritten {TEXT}")]
    );
}

#[test]
fn uninstall_takes_out_the_links_and_nothing_else_in_either_skill_folder() {
    let machine = Machine::new();
    let home = &machine.home;
    for folder in [".agents/skills", ".claude/skills"] {
        home.write(&format!("{folder}/own/SKILL.md"), "The owner's.\n");
        home.write(&format!("{folder}/project-bootstrap-2/SKILL.md"), "Too.\n");
        home.symlink(&home.join("dotfiles/none"), &format!("{folder}/linked"));
        // Named like a temporary file of Babylon's, beside the link.
        home.write(&format!("{folder}/.project-bootstrap.tmp"), "Kept.\n");
    }
    let before = home.files();
    ok(machine.install());
    assert_eq!(contents(&home.files(), TEXT).0, source());

    ok(machine.uninstall());

    let after = home.files();
    assert!(!home.join(".local/share/babylon").exists());
    let of_skills: Vec<String> = changes(&before, &after)
        .into_iter()
        .filter(|line| line.contains("skills"))
        .collect();
    assert_eq!(of_skills, Vec::<String>::new());
}

/// Whatever the owner has at that name stays, by install and by uninstall,
/// and the other folder's link is made and removed as ever.
#[test]
fn whatever_the_owner_has_at_the_skills_name_is_kept_by_install_and_uninstall() {
    type Put = fn(&Home, &str);
    let kinds: [(&str, Put); 5] = [
        ("a skill", |home, at| {
            home.write(&format!("{at}/SKILL.md"), "The owner's own.\n");
        }),
        ("an empty folder", |home, at| {
            home.folder(at);
        }),
        ("a file", |home, at| {
            home.write(at, "A note.\n");
        }),
        ("a link to a checkout", |home, at| {
            home.symlink(
                &home.join("Projects/babylon/core/skills/project-bootstrap"),
                at,
            );
        }),
        // Below Babylon's folder, and so not at it.
        ("a link to the skill's text", |home, at| {
            home.symlink(&home.join(TEXT), at);
        }),
    ];
    for (n, (kind, put)) in kinds.into_iter().enumerate() {
        // In the shared skill folder and in Claude Code's by turns.
        let (owners, other) = (LINKS[n % 2], LINKS[(n + 1) % 2]);
        let machine = Machine::new();
        let home = &machine.home;
        put(home, owners);
        let before = held_at(home, owners);

        let first = ok(machine.install());
        let second = ok(machine.install());

        for stdout in [&first, &second] {
            assert!(stdout.contains(&left(home, owners)), "{kind}: {stdout}");
            assert!(!stdout.contains(&left(home, other)), "{kind}: {stdout}");
        }
        assert!(second.contains(": nothing changed\n"), "{kind}: {second}");
        assert_eq!(target(&home.files(), other), home.join(FOLDER), "{kind}");

        ok(machine.uninstall());

        assert_eq!(held_at(home, owners), before, "{kind} at {owners}");
        assert!(fs::symlink_metadata(home.join(other)).is_err(), "{kind}");
    }
}

/// A link is Babylon's by where it leads, however it is written. Install
/// leaves such a link alone and uninstall takes it out.
#[test]
fn a_relative_link_to_the_skill_is_babylons() {
    let machine = Machine::new();
    let home = &machine.home;
    ok(machine.install());
    for link in LINKS {
        fs::remove_file(home.join(link)).expect("remove the link");
        symlink(Path::new("../..").join(FOLDER), home.join(link)).expect("link");
    }
    let before = home.files();

    let stdout = ok(machine.install());
    assert!(stdout.contains(": nothing changed\n"), "{stdout}");
    assert!(!stdout.contains("left "), "{stdout}");
    assert_unchanged(&before, home);

    ok(machine.uninstall());
    assert_gone(home);
}

/// One skill folder can be a link to the other, so both links are one.
#[test]
fn with_one_skill_folder_linked_to_the_other_there_is_one_link() {
    let machine = Machine::new();
    let home = &machine.home;
    let shared = home.folder(".agents/skills");
    home.symlink(&shared, ".claude/skills");

    let stdout = ok(machine.install());
    assert!(!stdout.contains("left "), "{stdout}");
    assert_eq!(target(&home.files(), LINKS[0]), home.join(FOLDER));
    assert_eq!(target(&home.files(), ".claude/skills"), shared);

    ok(machine.uninstall());
    assert_gone(home);
    assert_eq!(target(&home.files(), ".claude/skills"), shared);
}

/// What an install killed after each of its steps leaves, from the last
/// step back to the first: each takes one more thing away.
const KILLED_INSTALLS: [Killed; 7] = [
    ("the shared link made", |home| {
        fs::remove_file(home.join(LINKS[1])).expect("remove the link");
    }),
    ("Claude Code's skill folder not made", |home| {
        fs::remove_dir(home.join(".claude/skills")).expect("remove the folder");
    }),
    ("no link made", |home| {
        fs::remove_file(home.join(LINKS[0])).expect("remove the link");
    }),
    ("the shared skill folder not made", |home| {
        fs::remove_dir_all(home.join(".agents")).expect("remove the folder");
    }),
    ("the text half written", |home| {
        fs::remove_file(home.join(TEXT)).expect("remove the text");
        home.write(&format!("{FOLDER}/.SKILL.md.babylon-1.tmp"), "---\nname");
    }),
    ("the folder empty", |home| {
        fs::remove_file(home.join(&format!("{FOLDER}/.SKILL.md.babylon-1.tmp"))).expect("remove");
    }),
    ("nothing of the skill", |home| {
        fs::remove_dir_all(home.join(".local/share/babylon/skills")).expect("remove the folder");
    }),
];

#[test]
fn an_install_killed_after_any_step_is_finished_by_a_second_install() {
    let machine = Machine::new();
    ok(machine.install());
    for killed in 0..KILLED_INSTALLS.len() {
        for (_, take_away) in &KILLED_INSTALLS[..=killed] {
            take_away(&machine.home);
        }
        ok(machine.install());
        assert_installed(&machine.home);
    }
}

#[test]
fn an_install_killed_after_any_step_is_undone_by_uninstall() {
    let machine = Machine::new();
    for killed in 0..KILLED_INSTALLS.len() {
        ok(machine.install());
        for (_, take_away) in &KILLED_INSTALLS[..=killed] {
            take_away(&machine.home);
        }
        ok(machine.uninstall());
        assert_gone(&machine.home);
    }
}

/// What an uninstall killed after each of its steps leaves of the skill.
/// The last is a link left alone with everything else gone, which counts
/// as something to remove.
#[test]
fn an_uninstall_killed_after_any_step_is_finished_by_a_second_one_or_by_install() {
    let states: [Killed; 3] = [
        ("one link removed", |home| {
            fs::remove_file(home.join(LINKS[0])).expect("remove the link");
        }),
        ("both links removed", |home| {
            for link in LINKS {
                fs::remove_file(home.join(link)).expect("remove the link");
            }
        }),
        ("the folder removed, a link left", |home| {
            fs::remove_dir_all(home.join(".local/share/babylon")).expect("remove the folder");
            fs::remove_file(home.join(LINKS[0])).expect("remove the link");
        }),
    ];
    let machine = Machine::new();
    let home = &machine.home;
    for (state, killed) in states {
        ok(machine.install());
        killed(home);
        ok(machine.install());
        assert_installed(home);

        killed(home);
        ok(machine.uninstall());
        assert_gone(home);
        assert_eq!(
            ok(machine.uninstall()),
            "babylon is not installed: nothing to remove\n",
            "{state}"
        );
    }
    // Only the link: everything else is gone, and uninstall still sees it.
    home.symlink(&home.join(FOLDER), LINKS[1]);
    assert_eq!(ok(machine.uninstall()), "uninstalled babylon\n");
    assert_gone(home);
}

/// The hooks are what matters: a skill folder nothing can be written in
/// costs a warning, and the next run finishes once that is put right.
#[test]
fn a_skill_folder_that_cannot_be_written_in_stops_neither_install_nor_uninstall() {
    let machine = Machine::new();
    let home = &machine.home;
    let shared = home.folder(".agents/skills");
    let link = home.join(LINKS[0]);
    {
        let _locked = Mode::set(&shared, 0o555, 0o755);
        let out = machine.install();
        assert_eq!(out.code, Some(0), "{out:?}");
        assert_eq!(
            out.stderr,
            format!(
                "babylon: warning: the project-bootstrap skill was not linked at {}: Permission \
                 denied (os error 13). The hooks are registered and work without it; put that \
                 right and install again\n",
                link.display()
            )
        );
        assert_eq!(target(&home.files(), LINKS[1]), home.join(FOLDER));
    }
    ok(machine.install());
    assert_installed(home);
    {
        let _locked = Mode::set(&shared, 0o555, 0o755);
        let out = machine.uninstall();
        assert_eq!(out.code, Some(0), "{out:?}");
        assert_eq!(
            out.stderr,
            format!(
                "babylon: warning: the link {} was not removed: Permission denied (os error 13); \
                 delete it by hand or run `babylon uninstall` again\n",
                link.display()
            )
        );
        assert!(!home.join(LINKS[1]).exists());
    }
    ok(machine.uninstall());
    assert_gone(home);
}

/// Babylon's own folder made a link to a checkout, as someone editing the
/// skill might: install does not write through it (ADR 0008).
#[test]
fn install_does_not_write_the_skill_through_a_link_into_a_checkout() {
    let machine = Machine::new();
    let home = &machine.home;
    let skill = home.write("Projects/babylon/core/skills/x/SKILL.md", "Being edited.\n");
    home.symlink(skill.parent().expect("its folder"), FOLDER);

    let out = machine.install();

    assert_eq!(out.code, Some(0), "{out:?}");
    assert_eq!(
        out.stderr,
        format!(
            "babylon: warning: the project-bootstrap skill was not installed: {} is not a folder \
             of Babylon's. The hooks are registered and work without it; put that right and \
             install again\n",
            home.join(FOLDER).display()
        )
    );
    assert_eq!(fs::read_to_string(skill).expect("read"), "Being edited.\n");
    assert!(fs::symlink_metadata(home.join(LINKS[0])).is_err());
}

/// Two installs at once: one makes the links and the other finds them.
#[test]
fn installs_at_once_leave_one_whole_skill_and_both_links() {
    let machine = Machine::new();
    std::thread::scope(|scope| {
        let runs: Vec<_> = (0..4).map(|_| scope.spawn(|| machine.install())).collect();
        for run in runs {
            let stdout = ok(run.join().expect("install ran"));
            assert!(!stdout.contains("skill was not linked"), "{stdout}");
        }
    });
    assert_installed(&machine.home);
}
