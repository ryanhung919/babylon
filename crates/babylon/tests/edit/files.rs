//! Registries and config folders that cannot be read or are not plain files, and temporary files left by killed runs.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::{NO_HANG, ROOT_ONLY, commented_home, home_with_registry, registry_text};
use crate::support::Home;

// a registry that cannot be read

/// Runs `add` and `rm` against a checkout whose registry cannot be read,
/// and checks each fails with `problem`, in the words `ls` uses, having
/// written nothing.
fn cannot_read_the_registry(home: &Home, checkout: &Path, problem: &str) {
    for args in [&["add", "Work/argus"][..], &["rm", "argus"][..]] {
        let out = home
            .babylon(args)
            .dev_override(checkout)
            .run_within(NO_HANG);

        assert_eq!(
            out.stderr
                .replace(&home.path().display().to_string(), "<home>"),
            format!(
                "babylon: cannot read the registry \
                 <home>/Projects/babylon/config/projects.toml: {problem}\n"
            )
        );
        assert_eq!(out.stdout, "");
        assert_eq!(out.code, Some(1));
    }
}

#[test]
fn an_edit_in_a_checkout_with_no_config_folder_says_the_registry_cannot_be_read() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.git_repo("Work/argus");
    let before = home.files();

    cannot_read_the_registry(&home, &checkout, "No such file or directory (os error 2)");

    assert_eq!(home.files(), before);
}

#[test]
fn an_edit_with_no_registry_in_the_config_folder_says_the_registry_cannot_be_read() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.folder("Projects/babylon/config");
    home.git_repo("Work/argus");
    let before = home.files();

    cannot_read_the_registry(&home, &checkout, "No such file or directory (os error 2)");

    assert_eq!(home.files(), before);
}

#[test]
fn an_edit_with_an_unreadable_config_folder_says_the_registry_cannot_be_read() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    let config = checkout.join("config");
    fs::set_permissions(&config, fs::Permissions::from_mode(0o000)).expect("set mode");
    // The superuser can open any folder, so this case cannot be set up.
    if fs::File::open(&config).is_ok() {
        return;
    }

    cannot_read_the_registry(&home, &checkout, "Permission denied (os error 13)");

    // Make the folder usable again so the temporary home can be deleted.
    fs::set_permissions(&config, fs::Permissions::from_mode(0o755)).expect("restore mode");
    assert_eq!(registry_text(&checkout), ROOT_ONLY);
}

#[test]
fn a_registry_that_is_a_pipe_is_refused_without_waiting_on_it() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.git_repo("Work/argus");
    // Opening a named pipe to read it waits until something writes to it.
    home.fifo("Projects/babylon/config/projects.toml");

    cannot_read_the_registry(&home, &checkout, "it is not a regular file");
}

// nothing an edit reads can make it wait

#[test]
fn an_edit_never_waits_on_a_manifest_that_is_a_pipe() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n",
    );
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");
    // Two projects whose manifests are named pipes: one found by location,
    // one listed. Reading either manifest would wait for ever.
    home.git_repo("Projects/stuck");
    home.fifo("Projects/stuck/Cargo.toml");
    home.fifo("SMU/x-men/package.json");
    let run = |args: &[&str]| {
        home.babylon(args)
            .dev_override(&checkout)
            .run_within(NO_HANG)
    };

    let added = run(&["add", "Work/argus"]);
    let not_listed = run(&["rm", "stuck"]);
    let unknown = run(&["rm", "atlas"]);
    let removed = run(&["rm", "nodal"]);

    assert_eq!(added.stderr, "");
    assert_eq!(added.code, Some(0));
    assert_eq!(
        not_listed.stderr,
        "babylon: `stuck` is a project because it is under the projects root, not because \
         the registry lists it, so there is nothing to remove\n"
    );
    assert_eq!(not_listed.code, Some(1));
    assert_eq!(
        unknown.stderr,
        "babylon: no project with the ID `atlas` is listed in the registry; \
         listed: argus, nodal\n"
    );
    assert_eq!(unknown.code, Some(1));
    assert_eq!(removed.stderr, "");
    assert_eq!(removed.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
}

// a run killed mid-write leaves its temporary file behind

#[test]
fn an_edit_clears_temporary_files_left_by_killed_runs() {
    for args in [&["add", "Code/atlas"][..], &["rm", "argus"][..]] {
        let (home, checkout) = commented_home();
        home.git_repo("Code/atlas");
        // What two killed runs left: half a registry each, one of them
        // read-only as a registry kept read-only would leave it.
        let left = home.write(
            "Projects/babylon/config/.projects.toml.babylon-4242.tmp",
            "projects_ro",
        );
        let left_read_only = home.write("Projects/babylon/config/.projects.toml.babylon-7.tmp", "");
        fs::set_permissions(&left_read_only, fs::Permissions::from_mode(0o444)).expect("set mode");
        // Not Babylon's temporary files, whatever they are.
        let unrelated = [
            home.write("Projects/babylon/config/.projects.toml.swp", "an editor's"),
            home.write(
                "Projects/babylon/config/.projects.toml.old.tmp",
                "someone's",
            ),
            home.write(
                "Projects/babylon/config/.hooks.toml.babylon-4242.tmp",
                "another file's",
            ),
        ];

        let out = home.babylon(args).dev_override(&checkout).run();

        assert_eq!(out.stderr, "", "{args:?}");
        assert_eq!(out.code, Some(0), "{args:?}");
        assert!(
            !left.exists(),
            "{args:?} left a killed run's temporary file"
        );
        assert!(
            !left_read_only.exists(),
            "{args:?} left a killed run's temporary file"
        );
        for file in &unrelated {
            assert!(file.exists(), "{args:?} deleted {}", file.display());
        }
        // The half-written text went nowhere near the registry.
        let listed = home.babylon(["ls"]).dev_override(&checkout).run();
        assert_eq!(listed.stderr, "", "{args:?}");
        assert_eq!(listed.code, Some(0), "{args:?}");
    }
}

#[test]
fn an_edit_clears_temporary_files_named_as_every_other_babylon_write_names_them() {
    // Babylon names the temporary file of every file it replaces the same
    // way, the registry's included.
    for args in [&["add", "Code/atlas"][..], &["rm", "argus"][..]] {
        let (home, checkout) = commented_home();
        home.git_repo("Code/atlas");
        let left = home.write(
            "Projects/babylon/config/.projects.toml.babylon-4242.tmp",
            "projects_ro",
        );
        let unrelated = home.write(
            "Projects/babylon/config/.projects.toml.babylon-old.tmp",
            "someone's",
        );

        let out = home.babylon(args).dev_override(&checkout).run();

        assert_eq!(out.stderr, "", "{args:?}");
        assert_eq!(out.code, Some(0), "{args:?}");
        assert!(
            !left.exists(),
            "{args:?} left a killed run's temporary file"
        );
        assert!(unrelated.exists(), "{args:?} deleted someone's file");
    }
}

#[test]
fn an_edit_replaces_a_temporary_file_a_killed_run_left_under_its_own_process_id() {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    // The shell writes the file a killed run would have left under its
    // process ID, then becomes babylon under that same ID.
    let leave_a_temporary_file =
        "printf 'projects_ro' > \"$HOME/Projects/babylon/config/.projects.toml.babylon-$$.tmp\"";
    let before: Vec<PathBuf> = home.files().into_keys().collect();

    let out = home
        .babylon_after(leave_a_temporary_file, ["add", "Work/argus"])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
    let after: Vec<PathBuf> = home.files().into_keys().collect();
    assert_eq!(after, before, "a temporary file is left");
}

#[test]
fn beside_a_symlinked_registry_an_edit_clears_leftover_temporary_files_too() {
    // The registry is a symlink into another folder. That folder is where
    // the temporary file is written, so it is the one locked and swept.
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.git_repo("Work/argus");
    let real = home.write("dotfiles/projects.toml", ROOT_ONLY);
    let link = home.symlink(&real, "Projects/babylon/config/projects.toml");
    let another_runs = home.write("dotfiles/.projects.toml.babylon-4242.tmp", "projects_ro");
    let leave_a_temporary_file =
        "printf 'projects_ro' > \"$HOME/dotfiles/.projects.toml.babylon-$$.tmp\"";

    let out = home
        .babylon_after(leave_a_temporary_file, ["add", "Work/argus"])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        fs::read_to_string(&real).expect("read the registry"),
        "projects_root = \"~/Projects\"\n\n[[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
    assert_eq!(fs::read_link(&link).expect("still a symlink"), real);
    let in_dotfiles: Vec<PathBuf> = home
        .files()
        .into_iter()
        .filter(|(_, entry)| !entry.is_directory())
        .map(|(path, _)| path)
        .filter(|path| path.starts_with("dotfiles"))
        .collect();
    assert_eq!(in_dotfiles, [PathBuf::from("dotfiles/projects.toml")]);
    assert!(!another_runs.exists());
}

// a config folder that is not a folder

#[test]
fn a_config_folder_that_is_a_pipe_is_refused_without_waiting_on_it() {
    // Opening a named pipe waits until something writes to it, so the
    // folder must be known to be one before it is opened to lock it.
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.git_repo("Work/argus");
    home.fifo("Projects/babylon/config");

    cannot_read_the_registry(&home, &checkout, "Not a directory (os error 20)");
}

#[test]
fn a_config_folder_that_is_a_symlink_to_a_pipe_is_refused_without_waiting_on_it() {
    let home = Home::new();
    let checkout = home.git_repo("Projects/babylon");
    home.git_repo("Work/argus");
    let pipe = home.fifo("elsewhere/pipe");
    home.symlink(&pipe, "Projects/babylon/config");

    cannot_read_the_registry(&home, &checkout, "Not a directory (os error 20)");
}
