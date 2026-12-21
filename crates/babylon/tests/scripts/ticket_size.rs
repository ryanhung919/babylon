//! `just ticket-size <issue>` (`scripts/check-ticket-size.sh`), with a
//! stand-in `gh` that answers for one issue with a body written here.

use std::process::Output;

use super::support::Home;
use super::{run_script, stand_in, stderr, stdout};

/// Runs the script for issue 7, whose body `gh` gives as `body`.
fn ticket_size(body: &str) -> Output {
    let home = Home::new();
    let bin = home.folder("bin");
    let file = home.write("body.md", body);
    stand_in(
        &bin,
        "gh",
        &format!(
            "[ \"$*\" = 'issue view 7 --json body --jq .body' ] || exit 9\ncat '{}'\n",
            file.display()
        ),
    );
    run_script("check-ticket-size.sh", home.path(), &bin, home.path())
        .arg("7")
        .output()
        .expect("run scripts/check-ticket-size.sh")
}

#[test]
fn a_ticket_of_few_criteria_and_two_commands_is_one_implementers() {
    let out = ticket_size(
        "## Acceptance criteria\n\n\
         - [ ] `babylon hook claude` behaves as `babylon hook` did.\n\
         - [x] `just bench` stays within its baseline; babylon install is unchanged.\n\
         - [ ] `just check` passes.\n\n\
         ## Notes\n\n- not a criterion, `babylon doctor`\n",
    );
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        stdout(&out),
        "#7 has 3 acceptance criteria and names 2 commands (`babylon hook`, `just bench`): \
         one implementer\n"
    );
    assert_eq!(stderr(&out), "");
}

#[test]
fn a_ticket_naming_three_commands_is_to_be_split() {
    let out = ticket_size(
        "- [ ] `babylon doctor` asks Codex.\n\
         - [ ] It runs `~/.local/bin/babylon hook codex`, and `babylon-shared` is unchanged.\n\
         - [ ] `just live codex` passes, then `just live claude`.\n",
    );
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(stdout(&out), "");
    assert_eq!(
        stderr(&out),
        "#7 has 3 acceptance criteria and names 3 commands (`babylon doctor`, `babylon hook`, \
         `just live`), over the limit of 12 criteria and 2 commands: split it into tickets one \
         implementer can finish\n"
    );
}

#[test]
fn a_ticket_of_more_than_twelve_criteria_is_to_be_split() {
    let twelve = "- [ ] a criterion\n".repeat(12);
    let out = ticket_size(&twelve);
    assert_eq!(out.status.code(), Some(0), "{out:?}");
    assert_eq!(
        stdout(&out),
        "#7 has 12 acceptance criteria and names 0 commands: one implementer\n"
    );

    let out = ticket_size(&format!("{twelve}  * [X] one more, nested\n"));
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert_eq!(
        stderr(&out),
        "#7 has 13 acceptance criteria and names 0 commands, over the limit of 12 criteria \
         and 2 commands: split it into tickets one implementer can finish\n"
    );
}

#[test]
fn an_issue_gh_cannot_read_is_an_error() {
    let home = Home::new();
    let bin = home.folder("bin");
    stand_in(
        &bin,
        "gh",
        "echo 'GraphQL: Could not resolve to an issue' >&2\nexit 1\n",
    );
    let out = run_script("check-ticket-size.sh", home.path(), &bin, home.path())
        .arg("7")
        .output()
        .expect("run scripts/check-ticket-size.sh");
    assert_eq!(out.status.code(), Some(2), "{out:?}");
    assert_eq!(
        stderr(&out),
        "GraphQL: Could not resolve to an issue\nerror: could not read issue #7 with gh\n"
    );
}
