//! The registry's own text is kept: comments, line endings, header spelling and multi-line strings.

use super::{home_with_registry, registry_text};

// comments belong to an entry only when set apart

#[test]
fn rm_leaves_a_section_comment_directly_under_the_ignore_list() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\nignore = [\n    \"archive\",\n]\n\
         # Listed projects follow.\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n",
    );
    home.git_repo("Work/argus");

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();

    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\nignore = [\n    \"archive\",\n]\n\
         # Listed projects follow.\n"
    );
}

#[test]
fn rm_leaves_a_commented_out_entry_directly_under_the_previous_entrys_keys() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n\
         # [[project]]\n# id = \"retired\"\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n",
    );
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();

    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n\
         # [[project]]\n# id = \"retired\"\n"
    );
}

// the registry's own layout is respected

#[test]
fn add_to_a_registry_with_windows_line_endings_writes_them() {
    let (home, checkout) = home_with_registry("projects_root = \"~/Projects\"\r\n");
    home.git_repo("Work/argus");

    let out = home
        .babylon(["add", "Work/argus", "--description", "FYP"])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\r\n\r\n[[project]]\r\nid = \"argus\"\r\n\
         path = \"~/Work/argus\"\r\ndescription = \"FYP\"\r\n"
    );
}

#[test]
fn add_to_a_registry_ending_in_blank_lines_adds_no_further_gap() {
    let (home, checkout) = home_with_registry("projects_root = \"~/Projects\"\n\n\n");
    home.git_repo("Work/argus");

    let out = home
        .babylon(["add", "Work/argus"])
        .dev_override(&checkout)
        .run();

    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\n\
         [[project]]\nid = \"argus\"\npath = \"~/Work/argus\"\n"
    );
}

#[test]
fn a_header_written_with_inner_spaces_is_edited_like_any_other() {
    let (home, checkout) = home_with_registry(
        "projects_root = \"~/Projects\"\n\n\
         [[ project ]]\nid = \"argus\"\npath = \"~/Work/argus\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n",
    );

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        "projects_root = \"~/Projects\"\n\n\
         [[project]]\nid = \"nodal\"\npath = \"~/SMU/x-men\"\n"
    );
}

// multi-line strings: a line inside one is text, whatever it looks like

/// Nodal's description is a multi-line string holding a line that looks
/// like a table header, and an escaped quote before two more that does not
/// end it.
const MULTI_LINE: &str = r#"projects_root = "~/Projects"

[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = """
Task manager \""" still the description
[beta]
"""

[[project]]
id = "argus"
path = "~/Work/argus"
"#;

#[test]
fn rm_removes_an_entry_whose_multi_line_description_has_a_line_like_a_table_header() {
    let (home, checkout) = home_with_registry(MULTI_LINE);
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");

    let out = home.babylon(["rm", "nodal"]).dev_override(&checkout).run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.stdout, "removed nodal\n");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        r#"projects_root = "~/Projects"

[[project]]
id = "argus"
path = "~/Work/argus"
"#
    );
}

#[test]
fn rm_leaves_a_neighbouring_multi_line_description_whole() {
    let (home, checkout) = home_with_registry(MULTI_LINE);
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();
    let listed = home.babylon(["ls"]).dev_override(&checkout).run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        r#"projects_root = "~/Projects"

[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = """
Task manager \""" still the description
[beta]
"""
"#
    );
    let h = home.path().display();
    assert_eq!(
        listed.stdout,
        format!(
            "babylon\t{h}/Projects/babylon\n\
             nodal\t{h}/SMU/x-men\tTask manager \"\"\" still the description\n"
        )
    );
}

/// Nodal's description is a literal multi-line string holding a blank
/// line, a line that looks like a comment, one that looks like a project
/// header, and a last line that looks like a comment.
const LITERAL_MULTI_LINE: &str = r#"projects_root = "~/Projects"

[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = '''
Task manager

# not a comment
[[project]]
# the end'''

# Argus is outside the root too.
[[project]]
id = "argus"
path = "~/Work/argus"
"#;

#[test]
fn text_inside_a_multi_line_string_is_never_taken_for_a_header_or_a_comment() {
    let after_removing_nodal = r#"projects_root = "~/Projects"

# Argus is outside the root too.
[[project]]
id = "argus"
path = "~/Work/argus"
"#;
    let after_removing_argus = r#"projects_root = "~/Projects"

[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = '''
Task manager

# not a comment
[[project]]
# the end'''
"#;
    let after_adding_atlas =
        format!("{LITERAL_MULTI_LINE}\n[[project]]\nid = \"atlas\"\npath = \"~/Code/atlas\"\n");
    for (args, expected) in [
        (&["rm", "nodal"][..], after_removing_nodal),
        (&["rm", "argus"][..], after_removing_argus),
        (&["add", "Code/atlas"][..], after_adding_atlas.as_str()),
    ] {
        let (home, checkout) = home_with_registry(LITERAL_MULTI_LINE);
        home.git_repo("SMU/x-men");
        home.git_repo("Work/argus");
        home.git_repo("Code/atlas");

        let out = home.babylon(args).dev_override(&checkout).run();

        assert_eq!(out.stderr, "", "{args:?}");
        assert_eq!(out.code, Some(0), "{args:?}");
        assert_eq!(registry_text(&checkout), expected, "{args:?}");
    }
}

#[test]
fn three_quotes_inside_a_one_line_string_or_a_comment_open_nothing() {
    let (home, checkout) = home_with_registry(
        r#"projects_root = "~/Projects"

# Not a string: """
[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = 'three """ quotes'

[[project]]
id = "argus"
path = "~/Work/argus"
description = "escaped \"\"\" quotes" # and ''' here

[[project]]
id = "omnis"
path = "~/Projects/Base"
"#,
    );
    home.git_repo("SMU/x-men");
    home.git_repo("Work/argus");
    home.git_repo("Projects/Base");

    let out = home.babylon(["rm", "argus"]).dev_override(&checkout).run();

    assert_eq!(out.stderr, "");
    assert_eq!(out.code, Some(0));
    assert_eq!(
        registry_text(&checkout),
        r#"projects_root = "~/Projects"

# Not a string: """
[[project]]
id = "nodal"
path = "~/SMU/x-men"
description = 'three """ quotes'

[[project]]
id = "omnis"
path = "~/Projects/Base"
"#
    );
}
