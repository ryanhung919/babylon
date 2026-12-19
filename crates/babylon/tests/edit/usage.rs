//! Usage errors: missing, repeated or unknown arguments to `add` and `rm`.

use super::{ROOT_ONLY, home_with_registry};

// usage

/// Runs `babylon <args>`, checks it is a usage error that names `problem`
/// and prints the usage, and that nothing changed.
fn usage_error(args: &[&str], problem: &str) {
    let (home, checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");
    let before = home.files();

    let out = home.babylon(args).dev_override(&checkout).run();

    assert!(
        out.stderr
            .starts_with(&format!("babylon: {problem}\nusage: babylon <command>\n")),
        "{}",
        out.stderr
    );
    assert_eq!(out.stdout, "");
    assert_eq!(out.code, Some(2));
    assert_eq!(home.files(), before);
}

#[test]
fn add_without_a_path_is_a_usage_error() {
    usage_error(&["add"], "add needs the path of a repository");
}

#[test]
fn add_with_two_paths_is_a_usage_error() {
    usage_error(
        &["add", "Work/argus", "Work/other"],
        "unexpected argument `Work/other` for add",
    );
}

#[test]
fn add_with_an_unknown_flag_is_a_usage_error() {
    usage_error(
        &["add", "Work/argus", "--name", "x"],
        "unexpected argument `--name` for add",
    );
}

#[test]
fn add_with_a_flag_missing_its_value_is_a_usage_error() {
    usage_error(&["add", "Work/argus", "--id"], "--id needs a value");
}

#[test]
fn add_with_a_repeated_flag_is_a_usage_error() {
    usage_error(
        &["add", "Work/argus", "--id", "a", "--id", "b"],
        "--id given twice",
    );
}

#[test]
fn rm_without_an_id_is_a_usage_error() {
    usage_error(&["rm"], "rm needs the ID of a listed project");
}

#[test]
fn rm_with_two_ids_is_a_usage_error() {
    usage_error(&["rm", "a", "b"], "unexpected argument `b` for rm");
}

#[test]
fn add_and_rm_without_an_install_record_or_override_fail() {
    let (home, _checkout) = home_with_registry(ROOT_ONLY);
    home.git_repo("Work/argus");

    let add = home.babylon(["add", "Work/argus"]).run();
    let rm = home.babylon(["rm", "argus"]).run();

    for out in [add, rm] {
        assert!(
            out.stderr
                .starts_with("babylon: Babylon is not installed: "),
            "{}",
            out.stderr
        );
        assert_eq!(out.stdout, "");
        assert_eq!(out.code, Some(1));
    }
}
