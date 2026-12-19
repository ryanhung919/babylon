//! Concurrent edits and the lock on the registry's folder, also when two checkouts share a registry.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use super::{NO_HANG, ROOT_ONLY, commented_home, home_with_registry, registry_text};
use crate::support::{self, Home};

// concurrent edits

#[test]
fn concurrent_adds_all_land() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    let names: Vec<String> = (0..8).map(|n| format!("r{n}")).collect();
    for name in &names {
        home.git_repo(&format!("Work/{name}"));
    }

    // Started together, each reads the registry before any has written.
    let outcomes: Vec<_> = std::thread::scope(|scope| {
        let runs: Vec<_> = names
            .iter()
            .map(|name| {
                let (home, checkout) = (&home, &checkout);
                scope.spawn(move || {
                    home.babylon(["add", &format!("Work/{name}")])
                        .dev_override(checkout)
                        .run()
                })
            })
            .collect();
        runs.into_iter()
            .map(|run| run.join().expect("run"))
            .collect()
    });

    for out in &outcomes {
        assert_eq!(out.stderr, "");
        assert_eq!(out.code, Some(0));
    }
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();
    let h = home.path().display();
    let mut expected = format!("babylon\t{h}/Projects/babylon\n");
    for name in &names {
        expected.push_str(&format!("{name}\t{h}/Work/{name}\n"));
    }
    assert_eq!(listed.stdout, expected);
}

#[test]
fn concurrent_removals_all_land() {
    let mut registry = String::from(ROOT_ONLY);
    for name in ["a", "b", "c", "d", "e", "f"] {
        registry.push_str(&format!(
            "\n[[project]]\nid = \"{name}\"\npath = \"~/Work/{name}\"\n"
        ));
    }
    let (home, checkout) = home_with_registry(&registry);

    let outcomes: Vec<_> = std::thread::scope(|scope| {
        let runs: Vec<_> = ["a", "b", "c", "d", "e"]
            .into_iter()
            .map(|name| {
                let (home, checkout) = (&home, &checkout);
                scope.spawn(move || home.babylon(["rm", name]).dev_override(checkout).run())
            })
            .collect();
        runs.into_iter()
            .map(|run| run.join().expect("run"))
            .collect()
    });

    for out in &outcomes {
        assert_eq!(out.stderr, "");
        assert_eq!(out.code, Some(0));
    }
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"f\"\npath = \"~/Work/f\"\n"
    );
}

// the lock on the registry's folder

/// Takes the exclusive lock a running `babylon add` or `rm` holds on the
/// registry's folder. Dropping the returned handle releases it.
fn hold_registry_lock(checkout: &Path) -> fs::File {
    let folder = fs::File::open(checkout.join("config")).expect("open the registry's folder");
    folder.lock().expect("lock the registry's folder");
    folder
}

#[test]
fn an_edit_gives_up_when_another_holds_the_lock_and_writes_nothing() {
    let (home, checkout) = commented_home();
    home.git_repo("Code/atlas");
    let before = home.files();
    let held = hold_registry_lock(&checkout);

    // Both wait out the lock at the same time, to keep the test short.
    let (add, rm) = std::thread::scope(|scope| {
        let add = scope.spawn(|| {
            home.babylon(["add", "Code/atlas"])
                .dev_override(&checkout)
                .run_within(NO_HANG)
        });
        let rm = scope.spawn(|| {
            home.babylon(["rm", "argus"])
                .dev_override(&checkout)
                .run_within(NO_HANG)
        });
        (add.join().expect("add"), rm.join().expect("rm"))
    });
    drop(held);

    for out in [add, rm] {
        assert_eq!(
            out.stderr
                .replace(&home.path().display().to_string(), "<home>"),
            "babylon: cannot edit the registry <home>/Projects/babylon/config/projects.toml: \
             another process still holds the lock on <home>/Projects/babylon/config \
             after 5 seconds, so nothing was written; if it is another `babylon add` or \
             `babylon rm`, wait for it to finish or stop it if it is stuck, then run this \
             command again\n"
        );
        assert_eq!(out.stdout, "");
        assert_eq!(out.code, Some(1));
    }
    assert_eq!(home.files(), before, "a command that gave up wrote a file");
}

#[test]
fn an_edit_waits_for_a_lock_that_is_released_in_time() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    let held = hold_registry_lock(&checkout);

    let out = std::thread::scope(|scope| {
        scope.spawn(|| {
            std::thread::sleep(Duration::from_millis(600));
            drop(held);
        });
        home.babylon(["add", "Work/argus"])
            .dev_override(&checkout)
            .run_within(NO_HANG)
    });

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
}

// a registry shared by two checkouts through a symlink

/// A second checkout at `~/Other/babylon` whose registry is a symlink to
/// the registry of `checkout`.
fn checkout_sharing_the_registry_of(home: &Home, checkout: &Path) -> PathBuf {
    let other = home.git_repo("Other/babylon");
    home.symlink(
        &checkout.join(support::REGISTRY),
        "Other/babylon/config/projects.toml",
    );
    other
}

#[test]
fn the_lock_is_on_the_folder_the_registry_is_really_in() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    let other = checkout_sharing_the_registry_of(&home, &checkout);
    let before = home.files();
    // An edit through the first checkout is running.
    let held = hold_registry_lock(&checkout);

    let out = home
        .babylon(["add", "Work/argus"])
        .dev_override(&other)
        .run_within(NO_HANG);
    drop(held);

    assert_eq!(
        out.stderr
            .replace(&home.path().display().to_string(), "<home>"),
        "babylon: cannot edit the registry <home>/Other/babylon/config/projects.toml: \
         another process still holds the lock on <home>/Projects/babylon/config \
         after 5 seconds, so nothing was written; if it is another `babylon add` or \
         `babylon rm`, wait for it to finish or stop it if it is stuck, then run this \
         command again\n"
    );
    assert_eq!(out.code, Some(1));
    assert_eq!(home.files(), before);
}

#[test]
fn concurrent_adds_through_two_checkouts_sharing_a_registry_all_land() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    let other = checkout_sharing_the_registry_of(&home, &checkout);
    let names: Vec<String> = (0..12).map(|n| format!("r{n:02}")).collect();
    for name in &names {
        home.git_repo(&format!("Work/{name}"));
    }

    // Half the adds go through each checkout, all started together.
    let outcomes: Vec<_> = std::thread::scope(|scope| {
        let runs: Vec<_> = names
            .iter()
            .enumerate()
            .map(|(n, name)| {
                let through = if n % 2 == 0 { &checkout } else { &other };
                let home = &home;
                scope.spawn(move || {
                    home.babylon(["add", &format!("Work/{name}")])
                        .dev_override(through)
                        .run_within(NO_HANG)
                })
            })
            .collect();
        runs.into_iter()
            .map(|run| run.join().expect("run"))
            .collect()
    });

    for out in &outcomes {
        assert_eq!(out.stderr, "");
        assert_eq!(out.code, Some(0));
    }
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();
    let h = home.path().display();
    let mut expected = format!("babylon\t{h}/Projects/babylon\n");
    for name in &names {
        expected.push_str(&format!("{name}\t{h}/Work/{name}\n"));
    }
    assert_eq!(listed.stdout, expected);
    // No temporary file is left beside the registry.
    let in_config: Vec<PathBuf> = home
        .files()
        .into_iter()
        .filter(|(_, entry)| !entry.is_directory())
        .map(|(path, _)| path)
        .filter(|path| path.starts_with("Projects/babylon/config"))
        .collect();
    assert_eq!(
        in_config,
        [PathBuf::from("Projects/babylon/config/projects.toml")]
    );
}
