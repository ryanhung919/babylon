//! The repository's name and the linked worktree's name for a path, read
//! from git layouts written by hand in a temporary folder. Each layout is
//! the shape `git init`, `git worktree add` and `git clone --bare` leave.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use babylon_core::{Names, names_of};

/// A temporary folder, deleted when the test ends.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        // Tests run at the same time, so the name carries the process's ID
        // and a counter.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "babylon-core-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create the temporary folder");
        Temp(path)
    }

    fn join(&self, relative: &str) -> PathBuf {
        self.0.join(relative)
    }

    /// Writes `text` to the file at `relative`, making its folders.
    fn write(&self, relative: &str, text: &str) {
        let path = self.join(relative);
        fs::create_dir_all(path.parent().expect("a parent")).expect("make the folders");
        fs::write(path, text).expect("write the file");
    }

    fn mkdir(&self, relative: &str) {
        fs::create_dir_all(self.join(relative)).expect("make the folder");
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn names(repository: Option<&str>, worktree: Option<&str>) -> Names {
    Names {
        repository: repository.map(str::to_string),
        worktree: worktree.map(str::to_string),
    }
}

/// A repository's `config` as `git init` then `git remote add origin <url>`
/// leave it.
fn config_with_origin(url: &str) -> String {
    format!(
        "[core]\n\trepositoryformatversion = 0\n\tfilemode = true\n\tbare = false\n\
         [remote \"origin\"]\n\turl = {url}\n\tfetch = +refs/heads/*:refs/remotes/origin/*\n"
    )
}

#[test]
fn a_main_checkout_is_named_after_its_origin_remote_and_has_no_worktree_name() {
    let temp = Temp::new();
    temp.write("babel/.git/HEAD", "ref: refs/heads/main\n");
    temp.write(
        "babel/.git/config",
        &config_with_origin("git@github.com:owner/Tower.git"),
    );
    temp.mkdir("babel/src");

    assert_eq!(
        names_of(&temp.join("babel/src")),
        names(Some("Tower"), None)
    );
    assert_eq!(names_of(&temp.join("babel")), names(Some("Tower"), None));
}

/// `git worktree add ../trees/fix-login` names the worktree `fix-login`;
/// `git worktree move` then changes its folder but not that name.
#[test]
fn a_linked_worktree_is_named_as_git_names_it_not_after_its_folder() {
    let temp = Temp::new();
    temp.write(
        "babel/.git/config",
        &config_with_origin("https://github.com/owner/Tower.git"),
    );
    temp.write(
        "babel/.git/worktrees/fix-login/HEAD",
        "ref: refs/heads/fix\n",
    );
    temp.write("babel/.git/worktrees/fix-login/commondir", "../..\n");
    temp.write(
        "trees/moved-here/.git",
        &format!(
            "gitdir: {}\n",
            temp.join("babel/.git/worktrees/fix-login").display()
        ),
    );
    temp.mkdir("trees/moved-here/src/deep");

    assert_eq!(
        names_of(&temp.join("trees/moved-here/src/deep")),
        names(Some("Tower"), Some("fix-login"))
    );
}

/// With no `origin` remote, the repository is named after its main
/// checkout's folder, from the main checkout and from a linked worktree. A
/// remote under another name does not count.
#[test]
fn a_repository_with_no_origin_remote_is_named_after_its_main_checkout_folder() {
    let temp = Temp::new();
    temp.write(
        "babel/.git/config",
        "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = https://github.com/owner/Tower.git\n",
    );
    temp.write("babel/.git/worktrees/topic/commondir", "../..\n");
    temp.write(
        "trees/topic/.git",
        "gitdir: ../../babel/.git/worktrees/topic\n",
    );
    // No config at all.
    temp.mkdir("plain/.git");

    assert_eq!(names_of(&temp.join("babel")), names(Some("babel"), None));
    assert_eq!(
        names_of(&temp.join("trees/topic")),
        names(Some("babel"), Some("topic"))
    );
    assert_eq!(names_of(&temp.join("plain")), names(Some("plain"), None));
}
