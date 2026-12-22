//! The test harness itself: a temporary home that is always a new folder,
//! and always one that can be cleared away.

mod support;

use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use support::Home;
use support::mode::Mode;

/// The folder the home after the next `ahead` ones is named after: each
/// test runs in a process of its own, so nothing else takes a name here.
fn name_after(home: &Home, ahead: usize) -> PathBuf {
    let path = home.path().to_str().expect("UTF-8");
    let (start, number) = path.rsplit_once('-').expect("a numbered folder");
    let number: usize = number.parse().expect("a number");
    format!("{start}-{}", number + ahead).into()
}

/// A killed run leaves its homes behind, and one of them may hold a folder
/// that cannot be emptied. A later run can be given the same process ID.
#[test]
fn a_home_never_takes_over_the_folder_of_a_killed_run() {
    let first = Home::new();
    let leftovers = [name_after(&first, 1), name_after(&first, 2)];
    for leftover in &leftovers {
        fs::create_dir_all(leftover.join("locked")).expect("create the leftover");
        fs::write(leftover.join("locked/old"), "old").expect("fill it");
    }
    let folders = leftovers.each_ref().map(|leftover| leftover.join("locked"));
    let locked = folders
        .each_ref()
        .map(|folder| Mode::set(folder, 0o500, 0o700));

    let home = Home::new();
    let found = fs::read_dir(home.path()).expect("list the home").count();
    let kept = folders.each_ref().map(|folder| folder.join("old").exists());

    drop(locked);
    for leftover in &leftovers {
        let _ = fs::remove_dir_all(leftover);
    }
    assert_eq!(found, 0, "a new home is empty");
    assert_eq!(kept, [true, true], "another run's folder is left alone");
}

#[test]
fn a_mode_set_for_part_of_a_test_is_put_back_when_the_test_panics() {
    let home = Home::new();
    let folder = home.folder("locked");
    let panicked = catch_unwind(AssertUnwindSafe(|| {
        let _locked = Mode::set(&folder, 0o500, 0o700);
        assert_eq!(home.mode("locked"), 0o500);
        panic!("a failed assertion");
    }));
    assert!(panicked.is_err());
    assert_eq!(home.mode("locked"), 0o700);
}
