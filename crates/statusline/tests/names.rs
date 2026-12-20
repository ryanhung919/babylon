//! The repository's name and the linked worktree's name for a path, read
//! from git layouts written by hand in a temporary folder. Each layout is
//! the shape `git init`, `git worktree add` and `git clone --bare` leave.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

use statusline::names::{Names, names_of};

/// A temporary folder, deleted when the test ends.
struct Temp(PathBuf);

impl Temp {
    fn new() -> Temp {
        // Tests run at the same time, so the name carries the process's ID
        // and a counter.
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!(
            "statusline-names-{}-{}",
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

/// The layout `git clone --bare <url> .bare` leaves when a `.git` file
/// beside it reads `gitdir: ./.bare` and worktrees are added from there.
#[test]
fn a_bare_style_git_file_names_the_repository_after_its_origin_remote() {
    let temp = Temp::new();
    temp.write(
        "proj/.bare/config",
        "[core]\n\tbare = true\n[remote \"origin\"]\n\turl = git@github.com:owner/Tower.git\n",
    );
    temp.write("proj/.git", "gitdir: ./.bare\n");
    temp.write("proj/.bare/worktrees/feature/commondir", "../..\n");
    temp.write("proj/feature/.git", "gitdir: ../.bare/worktrees/feature\n");
    temp.mkdir("proj/feature/src");

    assert_eq!(
        names_of(&temp.join("proj/feature/src")),
        names(Some("Tower"), Some("feature"))
    );
    assert_eq!(names_of(&temp.join("proj")), names(Some("Tower"), None));
}

/// Without an `origin` remote, a worktree of a bare repository has no main
/// checkout to be named after, so its repository is unknown.
#[test]
fn a_worktree_of_a_bare_repository_with_no_origin_remote_has_no_repository_name() {
    let temp = Temp::new();
    temp.write("store/tower.git/config", "[core]\n\tbare = true\n");
    temp.write("store/tower.git/worktrees/feature/commondir", "../..\n");
    temp.write(
        "feature/.git",
        "gitdir: ../store/tower.git/worktrees/feature\n",
    );

    assert_eq!(
        names_of(&temp.join("feature")),
        names(None, Some("feature"))
    );
}

#[test]
fn a_path_in_no_repository_has_no_names() {
    let temp = Temp::new();
    temp.mkdir("loose/folder");
    // Repositories beside the path, or below it, are not its ancestors.
    temp.mkdir("loose/folder/inner/.git");
    temp.mkdir("beside/.git");
    // A `.git` file that names nothing is no repository.
    temp.write("broken/.git", "not a gitdir line\n");

    assert_eq!(names_of(&temp.join("loose/folder")), names(None, None));
    assert_eq!(
        names_of(&temp.join("loose/not/made/yet")),
        names(None, None)
    );
    assert_eq!(names_of(&temp.join("broken")), names(None, None));
}

/// Git also reads a value on the header's own line, and the older dotted
/// header, whose remote's name ignores case. Each was checked with
/// `git config -f <file> remote.origin.url`.
#[test]
fn the_origin_url_is_found_in_each_header_form_git_reads() {
    let cases = [
        "[remote \"origin\"] url = https://host/owner/Tower.git\n",
        "[remote.origin]\n\turl = https://host/owner/Tower.git\n",
        "[remote.Origin]\n\turl = https://host/owner/Tower.git\n",
        "[remote.origin] url = https://host/owner/Tower.git\n",
        "[remote.upstream]\n\turl = https://host/Wrong.git\n\
         [remote \"origin\"]\n\turl = https://host/owner/Tower.git\n",
    ];
    for config in cases {
        let temp = Temp::new();
        temp.write("babel/.git/config", config);
        assert_eq!(
            names_of(&temp.join("babel")),
            names(Some("Tower"), None),
            "{config}"
        );
    }
}

/// Reading is bounded: only the first 64 KiB of a `config` is read, so an
/// `origin` near the top of a longer one still names the repository and
/// one past it does not.
#[test]
fn only_the_start_of_a_long_config_is_read() {
    let temp = Temp::new();
    let padding = format!("# {}\n", "x".repeat(1024)).repeat(64);
    temp.write(
        "top/.git/config",
        &(config_with_origin("git@github.com:owner/Tower.git") + &padding),
    );
    temp.write(
        "bottom/.git/config",
        &(padding.clone() + &config_with_origin("git@github.com:owner/Tower.git")),
    );

    assert_eq!(names_of(&temp.join("top")), names(Some("Tower"), None));
    assert_eq!(names_of(&temp.join("bottom")), names(Some("bottom"), None));
}

/// A line the 64 KiB cut falls inside is not read: a URL cut short would
/// give the wrong name.
#[test]
fn a_config_line_cut_by_the_limit_is_not_read() {
    let temp = Temp::new();
    let header = "[remote \"origin\"]\n\turl = https://host/owner/";
    // The cut falls inside `Tower`, after `To`.
    let filler = format!("# {}\n", "x".repeat(64 * 1024 - header.len() - 2 - 3));
    temp.write("babel/.git/config", &format!("{filler}{header}Tower.git\n"));
    assert_eq!(filler.len() + header.len() + 2, 64 * 1024);

    assert_eq!(names_of(&temp.join("babel")), names(Some("babel"), None));
}

/// A `config` holding bytes that are not UTF-8, such as a comment in
/// another encoding, is still read.
#[test]
fn a_config_with_bytes_that_are_not_utf8_is_still_read() {
    let temp = Temp::new();
    let mut config = b"# caf\xe9 in Latin-1\n".to_vec();
    config.extend(config_with_origin("git@github.com:owner/Tower.git").as_bytes());
    temp.mkdir("babel/.git");
    fs::write(temp.join("babel/.git/config"), config).expect("write the config");

    assert_eq!(names_of(&temp.join("babel")), names(Some("Tower"), None));
}

/// A `.git` file longer than 16 KiB names no git directory.
#[test]
fn a_git_file_past_a_small_fixed_size_is_not_read() {
    let temp = Temp::new();
    temp.write(
        "store/.git/config",
        &config_with_origin("git@github.com:owner/Store.git"),
    );
    let far = format!("gitdir: {}", temp.join("store/.git").display());
    temp.write("long/.git", &format!("{far}{}\n", " ".repeat(16 * 1024)));

    assert_eq!(names_of(&temp.join("long")), names(None, None));
    // The same `.git` file, short enough, is read.
    temp.write("short/.git", &format!("{far}\n"));
    assert_eq!(names_of(&temp.join("short")), names(Some("Store"), None));
}

/// The repository's name is the last part of the URL, in each form a remote
/// takes, as git writes it to the config file and as a person might.
#[test]
fn the_repository_name_is_the_last_part_of_the_origin_url_in_any_form() {
    let cases = [
        ("git@github.com:owner/Tower.git", "Tower"),
        ("git@github.com:Tower.git", "Tower"),
        ("https://github.com/owner/Tower", "Tower"),
        ("https://github.com/owner/Tower.git/", "Tower"),
        ("ssh://git@host:2222/srv/Tower.git", "Tower"),
        ("/srv/git/Tower", "Tower"),
        ("\"https://github.com/owner/Tower.git\"", "Tower"),
        ("https://github.com/owner/Tower.git ; a comment", "Tower"),
        ("https://github.com/owner/Tower.git # a comment", "Tower"),
    ];
    for (url, expected) in cases {
        let temp = Temp::new();
        temp.write("babel/.git/config", &config_with_origin(url));
        assert_eq!(
            names_of(&temp.join("babel")),
            names(Some(expected), None),
            "{url}"
        );
    }
    // The section and key names ignore case; the remote's name does not.
    let temp = Temp::new();
    temp.write(
        "babel/.git/config",
        "[Remote \"Origin\"]\n\turl = https://host/Wrong.git\n\
         [REMOTE \"origin\"]\n\tURL = https://host/Tower.git\n",
    );
    assert_eq!(names_of(&temp.join("babel")), names(Some("Tower"), None));
}
