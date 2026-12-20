//! The installation identity of each activation.

use std::fs;

use super::NO_CODEX;
use super::{
    BACKUP, DEADLINE, Machine, NO_PREVIOUS, OWNER, PREVIOUS, RECORD, ROLL_BACK, SNAPSHOT,
    STILL_BLOCKED, assert_no_objection, break_registry, failed, ok, printed_command,
};
use crate::support::{Home, nonce_of, without_nonce};

// The installation identity of each activation.

/// A, then B, then back to A: what A wrote before the upgrade is not valid
/// again, because B ran in between. Each activation records a new identity,
/// and the snapshot is written again under it.
#[test]
fn every_activation_records_a_new_identity_and_state_from_before_it_is_never_valid_again() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    let first_record = home.read(RECORD);
    let first_snapshot = home.read(SNAPSHOT);
    assert_eq!(without_nonce(&first_record), machine.record(&first));

    machine.install_build("statusline two\n");
    let second = machine.release_at(".local/bin/babylon");
    let second_record = home.read(RECORD);
    assert_ne!(nonce_of(&second_record), nonce_of(&first_record));
    assert_eq!(nonce_of(&home.read(SNAPSHOT)), nonce_of(&second_record));

    ok(machine.shell("~/.local/bin/babylon-previous rollback"));

    // The first release again, under an identity it never had.
    let third_record = home.read(RECORD);
    assert_eq!(
        without_nonce(&third_record),
        machine.rolled_back(&first, &second)
    );
    assert_ne!(nonce_of(&third_record), nonce_of(&first_record));
    assert_ne!(nonce_of(&third_record), nonce_of(&second_record));
    // Rollback wrote the activation's snapshot, as install does.
    assert_eq!(
        without_nonce(&home.read(SNAPSHOT)),
        without_nonce(&first_snapshot)
    );
    assert_eq!(nonce_of(&home.read(SNAPSHOT)), nonce_of(&third_record));

    // The snapshot from before the upgrade, put back, is another
    // installation's: with the registry broken the hook blocks.
    home.write(SNAPSHOT, &first_snapshot);
    break_registry(&machine);
    let blocked = machine.hook();
    assert_eq!(blocked.code, Some(2), "{blocked:?}");
    assert!(
        blocked.stderr.contains(&format!(
            "belongs to installation `{first}.{}`, not to the installed `{first}.{}`",
            nonce_of(&first_record),
            nonce_of(&third_record)
        )),
        "{blocked:?}"
    );
}

/// The snapshot of the registry `projects_root = "~/Projects"`, for
/// installation `identity`, written by hand.
fn snapshot_of_projects_root(identity: &str) -> String {
    format!(
        "# Babylon's last-known-good copy of the registry. Babylon writes this file; do not \
         edit it.\n# schema: 1\n# installation: {identity}\n# length: 29\n\
         # fnv1a64: 3f156e0e00a7f7dc\nprojects_root = \"~/Projects\"\n"
    )
}

/// The start of the warning rollback prints when the registry is broken,
/// before what follows the registry's own problem.
fn broken_registry_warning(machine: &Machine) -> String {
    format!(
        "babylon: warning: the registry {} is invalid: ",
        machine.checkout.join("config/projects.toml").display()
    )
}

/// Rolling back while the registry is broken. The snapshot the release
/// that is left wrote holds a registry the release rolled back to accepts,
/// so rollback carries it over as the activation's first snapshot, and the
/// hook answers from it instead of blocking the agent's tools.
#[test]
fn a_rollback_with_a_broken_registry_carries_over_a_snapshot_the_older_release_accepts() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    machine.install_build("statusline two\n");
    let second = machine.release_at(".local/bin/babylon");
    break_registry(&machine);
    assert_no_objection(&machine.hook());

    let outcome = machine.shell("~/.local/bin/babylon-previous rollback");

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stdout,
        format!("rolled back to babylon 0.1.0, release {first}\n{STILL_BLOCKED}")
    );
    let carried = format!(
        "; the last-known-good registry snapshot was carried over to release {first}, so \
         Babylon's hooks use it until the registry is repaired\n"
    );
    assert!(
        outcome
            .stderr
            .starts_with(&broken_registry_warning(&machine))
            && outcome.stderr.ends_with(&carried)
            && outcome.stderr.lines().count() == 1,
        "{outcome:?}"
    );
    let record = home.read(RECORD);
    assert_eq!(without_nonce(&record), machine.rolled_back(&first, &second));
    assert_eq!(
        home.read(SNAPSHOT),
        snapshot_of_projects_root(&format!("{first}.{}", nonce_of(&record)))
    );
    assert_no_objection(&machine.hook());

    // Rolling back again finds the snapshot already this activation's.
    let before = home.files();
    let again = machine.shell("~/.local/bin/babylon-previous rollback");
    assert_eq!(again.code, Some(0), "{again:?}");
    assert!(again.stderr.ends_with(&carried), "{again:?}");
    assert_eq!(home.files(), before);
}

/// Rolling back while the registry is broken, when there is no snapshot to
/// carry over, or the snapshot holds a registry the release rolled back to
/// rejects (here a key a newer release might know). Rollback writes no
/// snapshot, the incompatible one is never read as valid, the hook blocks,
/// and the warning names the two ways out.
#[test]
fn a_rollback_with_a_broken_registry_and_no_snapshot_the_older_release_accepts_blocks() {
    /// Puts the snapshot in place, and returns what it holds, if any.
    type Prepare = fn(&Machine) -> Option<String>;
    let cases: [(&str, Prepare); 2] = [
        ("a newer registry", |machine| {
            let identity = format!(
                "{}.{}",
                machine.release_at(".local/bin/babylon"),
                nonce_of(&machine.home.read(RECORD))
            );
            let snapshot = format!(
                "# Babylon's last-known-good copy of the registry. Babylon writes this file; do \
                 not edit it.\n# schema: 1\n# installation: {identity}\n# length: 48\n\
                 # fnv1a64: b94072ba8890bb1e\nprojects_root = \"~/Projects\"\n\
                 context_epochs = 3\n"
            );
            machine.home.write(SNAPSHOT, &snapshot);
            Some(snapshot)
        }),
        ("no snapshot", |machine| {
            fs::remove_file(machine.home.join(SNAPSHOT)).expect("remove the snapshot");
            None
        }),
    ];
    for (case, snapshot) in cases {
        let machine = Machine::with_owner_settings();
        let home = &machine.home;
        ok(machine.install());
        let first = machine.release();
        machine.install_build("statusline two\n");
        let second = machine.release_at(".local/bin/babylon");
        let kept = snapshot(&machine);
        break_registry(&machine);

        let outcome = machine.shell("~/.local/bin/babylon-previous rollback");

        assert_eq!(outcome.code, Some(0), "{case}: {outcome:?}");
        assert_eq!(
            outcome.stdout,
            format!("rolled back to babylon 0.1.0, release {first}\n{STILL_BLOCKED}"),
            "{case}"
        );
        let why = match kept {
            Some(_) => format!(
                "{} holds a registry that is not valid: ",
                home.join(SNAPSHOT).display()
            ),
            None => format!("there is no snapshot at {}", home.join(SNAPSHOT).display()),
        };
        let fix = format!(
            "; so Babylon's hooks block until the registry is repaired: repair \
             config/projects.toml in {} from a terminal outside your agent, or remove Babylon's \
             hooks with `~/.local/bin/babylon uninstall`\n",
            machine.checkout.display()
        );
        assert!(
            outcome
                .stderr
                .starts_with(&broken_registry_warning(&machine))
                && outcome.stderr.contains(&format!(
                    "; and the last-known-good registry snapshot could not be carried over to \
                     release {first}: {why}"
                ))
                && outcome.stderr.ends_with(&fix)
                && outcome.stderr.lines().count() == 1,
            "{case}: {outcome:?}"
        );
        // Nothing was written in the snapshot's place.
        assert_eq!(fs::read_to_string(home.join(SNAPSHOT)).ok(), kept, "{case}");
        assert_eq!(
            without_nonce(&home.read(RECORD)),
            machine.rolled_back(&first, &second),
            "{case}"
        );
        let blocked = machine.hook();
        assert_eq!(blocked.code, Some(2), "{case}: {blocked:?}");
        let refused = match kept {
            Some(_) => "belongs to installation ",
            None => "there is no snapshot at ",
        };
        assert!(blocked.stderr.contains(refused), "{case}: {blocked:?}");

        // The first way out: the registry repaired from outside the agent.
        home.registry(&machine.checkout, "projects_root = \"~/Projects\"\n");
        assert_no_objection(&machine.hook());
    }
}

/// An install or rollback killed after the stable symlinks moved and before
/// the install record was rewritten leaves the new release running under
/// the old release's record. Its hook trusts nothing tagged with that
/// identity: it works from the live registry, does not write the snapshot,
/// and blocks when the registry cannot be used. The next install records
/// the release that runs.
#[test]
fn a_release_left_active_under_another_releases_record_trusts_no_tagged_state() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    let first_record = home.read(RECORD);
    let first_snapshot = home.read(SNAPSHOT);
    machine.install_build("statusline two\n");
    let second = machine.release_at(".local/bin/babylon");
    // What the kill leaves: the second release active, the first's record
    // and snapshot.
    home.write(RECORD, &first_record);
    home.write(SNAPSHOT, &first_snapshot);

    let before = home.files();
    assert_no_objection(&machine.hook());
    assert_eq!(home.files(), before);

    break_registry(&machine);
    let blocked = machine.hook();
    assert_eq!(blocked.code, Some(2), "{blocked:?}");
    assert_eq!(blocked.stdout, "", "{blocked:?}");
    assert!(
        blocked.stderr.ends_with(&format!(
            "; and no last-known-good snapshot was consulted, because the install record {} \
             names installation `{first}.{}`, which is not of the release this hook runs from, \
             `{second}`\n",
            home.join(RECORD).display(),
            nonce_of(&first_record)
        )),
        "{blocked:?}"
    );

    home.registry(&machine.checkout, "projects_root = \"~/Projects\"\n");
    assert_eq!(
        ok(machine.install()),
        format!(
            "installed babylon 0.1.0 as release {second}\n{}{NO_CODEX}{ROLL_BACK}",
            machine.left_statusline()
        )
    );
    assert_eq!(without_nonce(&home.read(RECORD)), machine.record(&second));
    assert_ne!(nonce_of(&home.read(RECORD)), nonce_of(&first_record));
    assert_eq!(nonce_of(&home.read(SNAPSHOT)), nonce_of(&home.read(RECORD)));
}

/// A release folder no stable symlink names, as an install killed before
/// activation leaves, is removed by the next install that succeeds, even
/// one that has nothing else to do.
#[test]
fn a_release_folder_left_by_a_killed_install_is_removed_by_the_next_install() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let release = machine.release();
    home.write(
        ".local/share/babylon/releases/0.1.0-00000000000000ff/babylon",
        "half an install\n",
    );

    assert_eq!(
        ok(machine.install()),
        format!(
            "installed babylon 0.1.0 as release {release}\n{}{NO_CODEX}{NO_PREVIOUS}",
            machine.left_statusline()
        )
    );

    assert_eq!(machine.releases(), [release]);
}

/// Installing a fix over a current release that does not start: the broken
/// release is nothing to go back to, so `babylon-previous` stays on the
/// good release before it. The broken one is removed by the install after:
/// the stable symlinks named it when this install began, and a program that
/// read one of them just before it moved is still on its way to the file.
#[test]
fn a_current_release_that_does_not_start_never_becomes_the_previous_release() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let good = machine.release();
    machine.install_build("statusline two\n");
    let broken = machine.release_at(".local/bin/babylon");
    let file = home.join(&format!(".local/share/babylon/releases/{broken}/babylon"));
    fs::write(&file, "#!/bin/sh\nkill -ABRT $$\n").expect("break the current release");
    home.release_build(&machine.checkout, "statusline three\n");

    let outcome = machine.install();

    assert_eq!(outcome.code, Some(0), "{outcome:?}");
    assert_eq!(
        outcome.stderr,
        format!(
            "babylon: warning: the release active until now, {broken}, was not kept as the \
             previous release: {} does not start: asked for its version, it was killed by \
             signal 6\n",
            file.display()
        )
    );
    let fixed = machine.release_at(".local/bin/babylon");
    assert_eq!(
        outcome.stdout,
        format!(
            "installed babylon 0.1.0 as release {fixed}\n{}{NO_CODEX}{ROLL_BACK}",
            machine.left_statusline()
        )
    );
    assert_eq!(machine.release_at(PREVIOUS), good);
    let mut all = vec![good.clone(), broken, fixed.clone()];
    all.sort();
    assert_eq!(machine.releases(), all);
    // The next install has nothing else to do, and removes the broken one.
    assert_eq!(
        ok(machine.install()),
        format!(
            "installed babylon 0.1.0 as release {fixed}\n{}{NO_CODEX}{ROLL_BACK}",
            machine.left_statusline()
        )
    );
    let mut kept = vec![good.clone(), fixed];
    kept.sort();
    assert_eq!(machine.releases(), kept);
    // The way back works.
    ok(machine.shell("~/.local/bin/babylon-previous rollback"));
    assert_eq!(machine.release_at(".local/bin/babylon"), good);
    assert_no_objection(&machine.hook());
}

/// An install that fails after the new release became active still says
/// how to get back. Here the settings' backup cannot be written, which
/// nothing checks before activation.
#[test]
fn an_install_that_fails_after_activation_still_prints_the_recovery_command() {
    let machine = Machine::with_owner_settings();
    let home = &machine.home;
    ok(machine.install());
    let first = machine.release();
    // The hooks are gone from the settings, so install must write them
    // again, and a folder stands where the backup goes.
    home.claude_settings(OWNER);
    fs::remove_file(home.join(BACKUP)).expect("remove the backup");
    home.write(&format!("{BACKUP}/in-the-way"), "");
    home.release_build(&machine.checkout, "statusline two\n");

    let stderr = failed(machine.install());

    let second = machine.release_at(".local/bin/babylon");
    assert_ne!(second, first);
    assert!(
        stderr.ends_with(&format!(
            "\ninstall stopped after it began to make release {second} the active one; put \
             that right and run `babylon install` again. Meanwhile, if this release breaks your \
             agent's tools, go back to the previous one with:\n  \
             ~/.local/bin/babylon-previous rollback\n"
        )),
        "{stderr}"
    );
    ok(machine.shell(printed_command(&stderr)));
    assert_eq!(machine.release_at(".local/bin/babylon"), first);
}

/// The self-test writes the scratch home's path into JSON payloads. A home
/// directory with a quotation mark and a backslash in its name must not
/// make a good candidate fail it.
#[test]
fn a_home_directory_with_a_quote_and_a_backslash_in_its_name_installs() {
    let outer = Home::new();
    let odd = outer.folder("we\"ird\\home");
    let checkout = outer.git_repo("we\"ird\\home/Projects/babylon");
    outer.registry(&checkout, "projects_root = \"~/Projects\"\n");
    let babylon = outer.release_build(&checkout, "statusline\n");

    let stdout = ok(outer
        .run(&babylon, ["install"])
        .env("HOME", &odd)
        .run_within(DEADLINE));

    assert!(
        stdout.starts_with("installed babylon 0.1.0 as release "),
        "{stdout}"
    );
    let version = outer
        .run(&odd.join(".local/bin/babylon"), ["--version"])
        .env("HOME", &odd)
        .run();
    assert_eq!(ok(version), "babylon 0.1.0\n");
}
