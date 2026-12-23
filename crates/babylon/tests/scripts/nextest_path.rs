//! The `PATH` `just test`, `test-one` and `stress` run the tests under
//! (`scripts/nextest.sh`): cargo's, just's, git's and the system's folders,
//! and no other, so a test cannot lean on a provider's program the machine
//! happens to have. A stand-in `cargo` prints the `PATH` it was given.

use super::support::Home;
use super::{run_script, stand_in, stderr, stdout};

#[test]
fn the_tests_see_only_the_folders_of_cargo_just_git_and_the_system() {
    let home = Home::new();
    let cargo = home.folder("rustup/bin");
    let just = home.folder("brew/bin");
    let providers = home.folder("local/bin");
    stand_in(&cargo, "cargo", "echo \"$PATH\"\necho \"$*\"\n");
    stand_in(&just, "just", "");
    stand_in(&providers, "claude", "");
    stand_in(&providers, "codex", "");

    let out = run_script("nextest.sh", home.path(), &cargo, home.path())
        .args(["--workspace", "-E", "test(/x/)"])
        .env(
            "PATH",
            format!(
                "{}:{}:{}:/usr/bin:/bin",
                providers.display(),
                cargo.display(),
                just.display()
            ),
        )
        .output()
        .expect("run scripts/nextest.sh");
    assert!(out.status.success(), "{out:?}");
    // git is the system's, in /usr/bin.
    assert_eq!(
        stdout(&out),
        format!(
            "{}:{}:/usr/bin:/bin:/usr/sbin:/sbin\nnextest run --workspace -E test(/x/)\n",
            cargo.display(),
            just.display()
        )
    );
}

#[test]
fn in_ci_every_test_runs_though_one_fails() {
    let home = Home::new();
    let bin = home.folder("bin");
    stand_in(&bin, "cargo", "echo \"$*\"\n");
    let out = run_script("nextest.sh", home.path(), &bin, home.path())
        .arg("--workspace")
        .env("CI", "true")
        .output()
        .expect("run scripts/nextest.sh");
    assert_eq!(
        stdout(&out),
        "nextest run --no-fail-fast --workspace\n",
        "{out:?}"
    );
}

#[test]
fn without_cargo_nothing_runs() {
    let home = Home::new();
    let bin = home.folder("bin");
    let out = run_script("nextest.sh", home.path(), &bin, home.path())
        .output()
        .expect("run scripts/nextest.sh");
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(
        stderr(&out),
        "error: no `cargo` on PATH; run `just setup`\n"
    );
}

/// `just e2e` needs the real `uv` and `lefthook` on `PATH`.
#[test]
fn a_recipe_can_name_more_programs_to_have_on_path() {
    let home = Home::new();
    let cargo = home.folder("rustup/bin");
    let tools = home.folder("local/bin");
    stand_in(&cargo, "cargo", "echo \"$PATH\"\n");
    stand_in(&tools, "uv", "");

    let out = run_script("nextest.sh", home.path(), &cargo, home.path())
        .env("BABYLON_TEST_PROGRAMS", "uv lefthook")
        .env(
            "PATH",
            format!("{}:{}:/usr/bin:/bin", cargo.display(), tools.display()),
        )
        .output()
        .expect("run scripts/nextest.sh");

    assert!(out.status.success(), "{out:?}");
    assert_eq!(
        stdout(&out),
        format!(
            "{}:/usr/bin:{}:/bin:/usr/sbin:/sbin\n",
            cargo.display(),
            tools.display()
        )
    );
}
