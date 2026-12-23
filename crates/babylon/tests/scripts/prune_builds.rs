//! `just prune-builds` and the marker the building recipes leave
//! (`scripts/prune-builds.sh`), against a scratch build base. A stand-in
//! `cargo` answers `cargo metadata` for a scratch checkout whose build
//! folder is in that base.

use std::fs::{self, File, FileTimes};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Output;
use std::time::{Duration, SystemTime};

use super::support::Home;
use super::{run_script, stand_in, stderr, stdout};

const PER_CHECKOUT: &str =
    "[build]\nbuild-dir = \"{cargo-cache-home}/build/{workspace-path-hash}\"\n";

/// The scratch machine: a checkout at `ws`, a Cargo home at `cargo` whose
/// configuration holds `config`, and a stand-in `cargo` whose metadata names
/// the checkout and its build folder, `cargo/build/aa/0000000000000a`.
struct Machine {
    home: Home,
}

impl Machine {
    fn new(config: &str) -> Machine {
        let home = Home::new();
        let checkout = home.folder("ws");
        home.write("cargo/config.toml", config);
        let metadata = format!(
            "{{\"packages\":[],\"target_directory\":\"{ws}/target\",\
             \"build_directory\":\"{build}\",\"version\":1,\"workspace_root\":\"{ws}\"}}",
            ws = checkout.display(),
            build = home.join("cargo/build/aa/0000000000000a").display(),
        );
        stand_in(
            &home.folder("bin"),
            "cargo",
            &format!(
                "[ \"$*\" = 'metadata --format-version 1 --no-deps' ] || exit 9\necho '{metadata}'\n"
            ),
        );
        Machine { home }
    }

    fn prune(&self, env: &[(&str, &str)]) -> Output {
        let home = self.home.path();
        run_script(
            "prune-builds.sh",
            home,
            &self.home.join("bin"),
            &home.join("ws"),
        )
        .env("CARGO_HOME", home.join("cargo"))
        .envs(env.iter().copied())
        .output()
        .expect("run scripts/prune-builds.sh")
    }

    /// A build folder `relative` under the base holding a build of `crates`
    /// and a file of `megabytes`, last changed `days` ago, with a marker
    /// naming `owner` when there is one.
    fn build_folder(
        &self,
        relative: &str,
        crates: &[&str],
        megabytes: usize,
        owner: Option<&str>,
        days: u64,
    ) {
        let folder = self.home.folder(&format!("cargo/build/{relative}"));
        for name in crates {
            fs::create_dir_all(folder.join("debug/build").join(name).join("0123abcd"))
                .expect("crate");
        }
        fs::write(
            folder.join("debug/deps.bin"),
            vec![7u8; megabytes * 1024 * 1024],
        )
        .expect("file");
        if let Some(owner) = owner {
            fs::write(folder.join("babylon-checkout"), format!("{owner}\n")).expect("marker");
        }
        age(&folder, days);
    }

    fn exists(&self, relative: &str) -> bool {
        self.home.join(&format!("cargo/build/{relative}")).exists()
    }
}

/// Sets the modification time of `path` and everything in it to `days` ago.
fn age(path: &Path, days: u64) {
    if path.is_dir() {
        for entry in fs::read_dir(path).expect("read folder") {
            age(&entry.expect("entry").path(), days);
        }
    }
    let then = SystemTime::now() - Duration::from_secs(days * 24 * 60 * 60);
    File::open(path)
        .expect("open")
        .set_times(FileTimes::new().set_modified(then).set_accessed(then))
        .expect("set the time");
}

const OURS: &[&str] = &["babylon", "statusline", "babylon-shared"];

#[test]
fn removes_the_build_folders_of_gone_and_unused_checkouts_and_nothing_else() {
    let machine = Machine::new(PER_CHECKOUT);
    let gone = machine.home.join("worktrees/gone");
    let gone = gone.to_str().unwrap();
    let alive = machine.home.folder("worktrees/alive");
    // The current checkout's, though everything else would remove it.
    machine.build_folder("aa/0000000000000a", OURS, 0, Some(gone), 9);
    machine.build_folder("bb/0000000000000b", OURS, 3, Some(gone), 0);
    machine.build_folder(
        "cc/0000000000000c",
        OURS,
        1,
        Some(alive.to_str().unwrap()),
        9,
    );
    machine.build_folder("dd/0000000000000d", OURS, 2, None, 4);
    machine.build_folder("dd/0000000000000e", OURS, 1, None, 2);
    // Another project's, and one with a crate of ours but not all three.
    machine.build_folder("ee/0000000000000f", &["serde", "toml"], 1, None, 9);
    machine.build_folder("ee/00000000000010", &["babylon"], 1, None, 9);
    // Not a <xx>/<hash> folder Cargo made.
    machine.build_folder("zz/not-a-hash", OURS, 1, Some(gone), 9);

    // Six days' grace: only the folder of the gone checkout goes.
    let out = machine.prune(&[("BABYLON_PRUNE_AFTER_DAYS", "6")]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        stdout(&out),
        "prune-builds: removed 1 build folder of removed or unused checkouts, freeing 3 MB\n"
    );
    assert_eq!(stderr(&out), "");
    assert!(!machine.exists("bb"), "its emptied parent goes too");
    assert!(machine.exists("dd/0000000000000d"));

    // Three, by default: the unmarked folder unused for four days goes.
    let out = machine.prune(&[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        stdout(&out),
        "prune-builds: removed 1 build folder of removed or unused checkouts, freeing 2 MB\n"
    );
    assert!(!machine.exists("dd/0000000000000d"));
    for kept in [
        "aa/0000000000000a",
        "cc/0000000000000c",
        "dd/0000000000000e",
        "ee/0000000000000f",
        "ee/00000000000010",
        "zz/not-a-hash",
    ] {
        assert!(machine.exists(kept), "{kept} is kept");
    }

    // Nothing left to remove: nothing said.
    let out = machine.prune(&[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), "");
    assert_eq!(stderr(&out), "");
}

#[test]
fn counts_every_folder_removed_and_reads_another_base_when_told_to() {
    let machine = Machine::new(PER_CHECKOUT);
    let gone = machine.home.join("gone");
    let gone = gone.to_str().unwrap();
    let base = machine.home.folder("other-base");
    machine.build_folder("aa/0000000000000b", OURS, 1, Some(gone), 0);
    for (relative, megabytes) in [("aa/0000000000000c", 2), ("ab/0000000000000d", 3)] {
        let folder = base.join(relative);
        fs::create_dir_all(&folder).expect("folder");
        fs::write(folder.join("babylon-checkout"), format!("{gone}\n")).expect("marker");
        fs::write(folder.join("deps.bin"), vec![1u8; megabytes * 1024 * 1024]).expect("file");
    }

    let out = machine.prune(&[("BABYLON_PRUNE_BASE", base.to_str().unwrap())]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        stdout(&out),
        "prune-builds: removed 2 build folders of removed or unused checkouts, freeing 5 MB\n"
    );
    assert_eq!(fs::read_dir(&base).expect("base").count(), 0);
    assert!(
        machine.exists("aa/0000000000000b"),
        "the configured base is not read"
    );
}

#[test]
fn removes_nothing_when_the_build_folder_is_not_one_per_checkout() {
    let machine = Machine::new("[build]\nbuild-dir = \"{cargo-cache-home}/build/shared\"\n");
    machine.build_folder("bb/0000000000000b", OURS, 1, Some("/nowhere/gone"), 9);

    let out = machine.prune(&[]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(stdout(&out), "");
    assert!(machine.exists("bb/0000000000000b"));

    // The environment's setting comes before the configuration's.
    let out = machine.prune(&[(
        "CARGO_BUILD_BUILD_DIR",
        "{cargo-cache-home}/build/{workspace-path-hash}",
    )]);
    assert!(out.status.success(), "{out:?}");
    assert!(!machine.exists("bb/0000000000000b"), "{out:?}");
}

#[test]
fn a_cargo_that_fails_fails_nothing() {
    let machine = Machine::new(PER_CHECKOUT);
    machine.build_folder("bb/0000000000000b", OURS, 1, Some("/nowhere/gone"), 9);
    stand_in(&machine.home.join("bin"), "cargo", "exit 101\n");

    let out = machine.prune(&[]);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(stdout(&out), "");
    assert_eq!(
        stderr(&out),
        "prune-builds: cargo metadata failed, so no build folder was checked\n"
    );
    assert!(machine.exists("bb/0000000000000b"));
}

#[test]
fn the_marker_names_the_checkout_in_its_build_folder() {
    let machine = Machine::new(PER_CHECKOUT);
    let home = machine.home.path();
    let out = run_script(
        "prune-builds.sh",
        home,
        &machine.home.join("bin"),
        &home.join("ws"),
    )
    .arg("--mark")
    .output()
    .expect("run scripts/prune-builds.sh --mark");
    assert!(out.status.success(), "{out:?}");
    assert_eq!((stdout(&out), stderr(&out)), (String::new(), String::new()));
    assert_eq!(
        machine
            .home
            .read("cargo/build/aa/0000000000000a/babylon-checkout"),
        format!("{}\n", home.join("ws").display())
    );

    // A Cargo with no separate build folder: the target folder holds it.
    let metadata = format!(
        "{{\"target_directory\":\"{ws}/target\",\"workspace_root\":\"{ws}\"}}",
        ws = home.join("ws").display()
    );
    stand_in(
        &machine.home.join("bin"),
        "cargo",
        &format!("echo '{metadata}'\n"),
    );
    let out = run_script(
        "prune-builds.sh",
        home,
        &machine.home.join("bin"),
        &home.join("ws"),
    )
    .arg("--mark")
    .output()
    .expect("run scripts/prune-builds.sh --mark");
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        machine.home.read("ws/target/babylon-checkout"),
        format!("{}\n", home.join("ws").display())
    );
}

#[test]
fn removes_the_old_scratch_folders_of_tests_and_no_other_folder() {
    let machine = Machine::new(PER_CHECKOUT);
    let temporary = machine.home.folder("tmp");
    let folder = |name: &str, days: u64| {
        let path = machine.home.folder(&format!("tmp/{name}"));
        fs::write(path.join("file"), "left").expect("file");
        age(&path, days);
    };
    folder("babylon-test-123-0", 4);
    folder("babylon-unit-9-12", 4);
    folder("babylon-live-codex-notice-77-0", 4);
    folder("statusline-names-6-1", 4);
    let locked = machine.home.folder("tmp/babylon-shared-5-0/locked");
    fs::write(locked.join("file"), "left").expect("file");
    age(&temporary.join("babylon-shared-5-0"), 4);
    for shut in [&locked, &temporary.join("babylon-unit-9-12")] {
        fs::set_permissions(shut, fs::Permissions::from_mode(0o000)).expect("lock it");
    }
    folder("babylon-test-123-1", 2);
    // Read by lines, its name would be two, the second one a folder of the
    // checkout the script runs in.
    folder("notes\nbabylon-test-9-0", 9);
    let checkouts = machine.home.folder("ws/babylon-test-9-0");
    folder("babylon-test-notes", 9);
    folder("babylon-other-123-0", 9);
    folder("project/babylon-test-5-0", 9);
    fs::write(temporary.join("babylon-test-7-0"), "a file").expect("file");
    age(&temporary.join("babylon-test-7-0"), 9);
    let elsewhere = machine.home.folder("elsewhere");
    std::os::unix::fs::symlink(&elsewhere, temporary.join("babylon-test-8-0")).expect("link");

    let out = machine.prune(&[("TMPDIR", temporary.to_str().unwrap())]);
    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        stdout(&out),
        format!(
            "prune-builds: removed 5 old test folders from {}\n",
            temporary.display()
        )
    );
    assert_eq!(stderr(&out), "");
    let mut left: Vec<String> = fs::read_dir(&temporary)
        .expect("read the folder")
        .map(|entry| entry.expect("entry").file_name().into_string().unwrap())
        .collect();
    left.sort();
    assert_eq!(
        left,
        [
            "babylon-other-123-0",
            "babylon-test-123-1",
            "babylon-test-7-0",
            "babylon-test-8-0",
            "babylon-test-notes",
            "notes\nbabylon-test-9-0",
            "project",
        ]
    );
    assert!(machine.home.join("tmp/project/babylon-test-5-0").exists());
    assert!(checkouts.exists());
}
