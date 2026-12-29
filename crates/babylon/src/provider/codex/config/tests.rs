//! The splices, where the install tests (`tests/install/codex.rs`) do not
//! pin them. Every expected text is written by hand.

use super::*;

const PROGRAM: &str = "/home/me/.local/bin/statusline";
/// Babylon's server entry and its selection, in both forms install writes.
const ENTRY: &str = "[mcp_servers.babylon-statusline]\ncommand = \"/home/me/.local/bin/statusline\"\nargs = [\"codex\"]\n";
const LINE: &str =
    "status_line_provider = { server = \"babylon-statusline\", tool = \"statusline\" }\n";
const BLOCK: &str =
    "[tui.status_line_provider]\nserver = \"babylon-statusline\"\ntool = \"statusline\"\n";
/// A selection of the owner's.
const OWNERS: &str = "{ server = \"work\", tool = \"usage\" }";

fn wanted() -> Wanted {
    Wanted::running(PROGRAM.to_string())
}

/// The text install plans for `original`, without `--replace-statusline`.
#[track_caller]
fn installed(original: &str) -> String {
    plan_install(original, &wanted(), false)
        .expect("install plans")
        .text
}

/// The text uninstall plans for `original` with nothing saved.
#[track_caller]
fn uninstalled(original: &str) -> String {
    plan_uninstall(original, &wanted(), None)
        .expect("uninstall plans")
        .planned
        .text
}

#[test]
fn the_selection_goes_on_the_line_after_the_tui_header_wherever_that_is() {
    for (original, expected) in [
        (
            "[tui] # mine\ntheme = \"nord\"\n".to_string(),
            format!("[tui] # mine\n{LINE}theme = \"nord\"\n\n{ENTRY}"),
        ),
        (
            "[a]\nx = 1\n\n[tui]\n\n[b]\ny = 2\n".to_string(),
            format!("[a]\nx = 1\n\n[tui]\n{LINE}\n[b]\ny = 2\n\n{ENTRY}"),
        ),
        // Windows line endings stay; Babylon's own lines end as it writes
        // them, and come out whole.
        (
            "model = \"x\"\r\n[tui]\r\ntheme = \"nord\"\r\n".to_string(),
            format!("model = \"x\"\r\n[tui]\r\n{LINE}theme = \"nord\"\r\n\n{ENTRY}"),
        ),
    ] {
        assert_eq!(installed(&original), expected);
        assert_eq!(uninstalled(&expected), original);
    }
}

/// `[tui.keys]` makes a `tui` table without a `[tui]` header to write
/// under, so the selection is a table of its own.
#[test]
fn a_tui_table_that_has_no_header_of_its_own_gets_the_selection_as_a_table() {
    let original = "[tui.keys]\nup = \"k\"\n";
    let expected = format!("{original}\n{ENTRY}\n{BLOCK}");
    assert_eq!(installed(original), expected);
    assert_eq!(uninstalled(&expected), original);
}

#[test]
fn a_tui_header_that_ends_the_file_without_a_newline_gets_the_selection_without_one() {
    // The entry is there already, as after the owner deleted the selection.
    let original = format!("{ENTRY}\n[tui]");
    let expected = format!("{ENTRY}\n[tui]\n{}", LINE.trim_end());
    assert_eq!(installed(&original), expected);
    assert_eq!(uninstalled(&expected), "[tui]");
}

#[test]
fn the_entry_is_taken_out_with_one_blank_line_wherever_it_stands() {
    for (original, expected) in [
        // In the middle: the blank line after it goes.
        (
            format!("a = 1\n\n{ENTRY}\n[b]\nx = 1\n"),
            "a = 1\n\n[b]\nx = 1\n",
        ),
        // At the start.
        (format!("{ENTRY}\n[b]\nx = 1\n"), "[b]\nx = 1\n"),
        (format!("{ENTRY}[b]\nx = 1\n"), "[b]\nx = 1\n"),
        // At the end, with and without a blank line before it.
        (format!("[b]\nx = 1\n\n{ENTRY}"), "[b]\nx = 1\n"),
        (format!("[b]\nx = 1\n{ENTRY}"), "[b]\nx = 1\n"),
        // No blank line on either side: none is taken.
        (
            format!("[b]\nx = 1\n{ENTRY}[c]\ny = 2\n"),
            "[b]\nx = 1\n[c]\ny = 2\n",
        ),
        // Alone in the file, with the selection.
        (format!("{ENTRY}\n{BLOCK}"), ""),
        (format!("{BLOCK}\n{ENTRY}"), ""),
        // At the end of a file whose last line has no newline.
        (format!("[b]\nx = 1\n\n{}", ENTRY.trim_end()), "[b]\nx = 1"),
        (format!("[b]\nx = 1\n{}", ENTRY.trim_end()), "[b]\nx = 1"),
        (ENTRY.trim_end().to_string(), ""),
    ] {
        assert_eq!(uninstalled(&original), expected, "{original:?}");
    }
}

/// The entry is Babylon's by what it says, not by how it is written.
#[test]
fn an_entry_that_says_what_babylons_says_is_taken_out_however_it_is_written() {
    for (original, expected) in [
        // Comments, and the keys the other way round.
        (
            format!(
                "x = 1\n\n[mcp_servers.babylon-statusline] # ours\nargs = [ 'codex' ]\n# where\ncommand = \"{PROGRAM}\" # it\n"
            ),
            "x = 1\n",
        ),
        // On one line in its parent table, which stays.
        (
            format!(
                "[mcp_servers]\nother = {{ command = \"x\" }}\nbabylon-statusline = {{ command = \"{PROGRAM}\", args = [\"codex\"] }}\n"
            ),
            "[mcp_servers]\nother = { command = \"x\" }\n",
        ),
    ] {
        let planned = plan_uninstall(&original, &wanted(), None).expect("plans");
        assert_eq!(planned.planned.text, expected);
        assert!(!planned.foreign_entry);
        // And install finds it there: only the selection is added.
        assert_eq!(installed(&original), format!("{original}\n{BLOCK}"));
    }
}

/// Tables the owner added under the entry go with it, wherever they stand
/// and however the file ends. What is left ends as the file did.
#[test]
fn an_entry_with_tables_under_it_is_taken_out_whole_from_a_file_with_or_without_a_last_newline() {
    const TOOL: &str =
        "[mcp_servers.babylon-statusline.tools.statusline]\napproval_mode = \"approve\"\n";
    const ENV: &str = "[mcp_servers.babylon-statusline.env]\n";
    for (original, left) in [
        (format!("x = 1\n\n{ENTRY}\n{TOOL}"), "x = 1\n"),
        (format!("x = 1\n\n{TOOL}\n{ENTRY}"), "x = 1\n"),
        (format!("x = 1\n\n{TOOL}\n{ENTRY}\n{ENV}"), "x = 1\n"),
        (format!("{ENTRY}{TOOL}{ENV}"), ""),
        (
            format!("{TOOL}\n[a]\nx = 1\n\n{ENTRY}\n[b]\ny = 2\n"),
            "[a]\nx = 1\n\n[b]\ny = 2\n",
        ),
        (format!("{ENTRY}\n[a]\nx = 1\n\n{TOOL}"), "[a]\nx = 1\n"),
    ] {
        assert_eq!(uninstalled(&original), left, "{original:?}");
        let original = original.strip_suffix('\n').expect("a last newline");
        let left = left.strip_suffix('\n').unwrap_or(left);
        assert_eq!(uninstalled(original), left, "{original:?}");
    }
}

/// Beside a selection of the owner's that stays, install takes Babylon's
/// entry out however it is written, and plans nothing more for what that
/// leaves. With the flag the entry stays where it is.
#[test]
fn an_install_that_keeps_the_owners_selection_plans_the_file_without_babylons_entry() {
    let selecting = format!("[tui]\nstatus_line_provider = {OWNERS}\n");
    for (entry, rest) in [
        (format!("\n{ENTRY}"), String::new()),
        // Not last, and not as install writes it.
        (
            format!(
                "\n[mcp_servers.babylon-statusline] # ours\nargs = ['codex']\ncommand = '{PROGRAM}'\n"
            ),
            "\n[mcp_servers.other]\ncommand = \"x\"\n".to_string(),
        ),
    ] {
        let original = format!("{selecting}{entry}{rest}");
        let kept = format!("{selecting}{rest}");

        let planned = plan_install(&original, &wanted(), false).expect("plans");
        assert_eq!(planned.step, OnInstall::Keep);
        assert_eq!(planned.text, kept);
        assert!(!is_registered(&planned.text, &wanted()));
        assert_eq!(installed(&kept), kept);

        let planned = plan_install(&original, &wanted(), true).expect("plans");
        assert_eq!(
            planned.text,
            format!("[tui]\n{LINE}{entry}{rest}"),
            "{original:?}"
        );
    }
}

/// What the entry runs makes it Babylon's. One that runs something else, or
/// with other arguments, is the owner's.
#[test]
fn an_entry_that_runs_anything_but_babylons_statusline_is_not_babylons() {
    for theirs in [
        "[mcp_servers.babylon-statusline]\ncommand = \"/home/me/.local/bin/statusline\"\n"
            .to_string(),
        ENTRY.replace("[\"codex\"]", "[\"codex\", \"--mine\"]"),
        ENTRY.replace("/home/me", "/home/you"),
        "[mcp_servers]\nbabylon-statusline = 3\n".to_string(),
    ] {
        // With Babylon's selection naming it, which is then the owner's too.
        let original = format!("[tui]\n{LINE}\n{theirs}");
        for replace in [false, true] {
            let refusal = plan_install(&original, &wanted(), replace)
                .err()
                .expect("refused");
            assert!(
                refusal.starts_with("it already has an MCP server named `babylon-statusline`"),
                "{refusal}"
            );
        }
        let planned = plan_uninstall(&original, &wanted(), Some(OWNERS)).expect("plans");
        assert_eq!(planned.planned.text, original);
        assert_eq!(planned.planned.step, OnUninstall::Leave);
        assert!(planned.foreign_entry);
        assert!(!is_registered(&original, &wanted()));
    }
}

/// A selection that names Babylon's server where no such entry is left,
/// as after `codex mcp remove`, is Babylon's. Install adds the entry, so
/// the selection selects something again. Uninstall takes the selection
/// out, or puts the saved original in its place.
#[test]
fn a_selection_naming_a_server_that_has_no_entry_is_babylons() {
    let original = format!("[tui]\n{LINE}");
    let planned = plan_install(&original, &wanted(), false).expect("plans");
    assert_eq!(planned.text, format!("{original}\n{ENTRY}"));
    assert_eq!(planned.step, OnInstall::Leave);

    assert!(is_registered(&original, &wanted()));
    let planned = plan_uninstall(&original, &wanted(), None).expect("plans");
    assert_eq!(planned.planned.text, "[tui]\n");
    assert_eq!(planned.planned.step, OnUninstall::Remove);
    assert!(!planned.foreign_entry);

    let planned = plan_uninstall(&original, &wanted(), Some(OWNERS)).expect("plans");
    assert_eq!(
        planned.planned.text,
        "[tui]\nstatus_line_provider = { server = \"work\", tool = \"usage\" }\n"
    );
    assert_eq!(
        planned.planned.step,
        OnUninstall::Restore(OWNERS.to_string())
    );
    // A table of its own is all Babylon's, and goes whole.
    assert_eq!(uninstalled(&format!("x = 1\n\n{BLOCK}")), "x = 1\n");
}

#[test]
fn a_selection_of_the_owners_is_kept_and_nothing_is_added_unless_replacing() {
    let original = format!("[tui]\nstatus_line_provider = {OWNERS} # mine\n");
    let planned = plan_install(&original, &wanted(), false).expect("plans");
    assert_eq!(planned.text, original);
    assert_eq!(planned.step, OnInstall::Keep);

    // Replaced in place: the comment after it stays.
    let planned = plan_install(&original, &wanted(), true).expect("plans");
    assert_eq!(
        planned.text,
        format!("[tui]\n{} # mine\n\n{ENTRY}", LINE.trim_end())
    );
    assert_eq!(
        planned.step,
        OnInstall::Take {
            original: Some(OWNERS.to_string())
        }
    );
    // And put back in place.
    let planned = plan_uninstall(&planned.text, &wanted(), Some(OWNERS)).expect("plans");
    assert_eq!(planned.planned.text, original);
    assert_eq!(
        planned.planned.step,
        OnUninstall::Restore(OWNERS.to_string())
    );
}

#[test]
fn babylons_selection_spelled_another_way_is_rewritten_in_place() {
    // The same value with its keys the other way round is as wanted.
    let reordered = format!(
        "[tui]\nstatus_line_provider = {{ tool = \"statusline\", server = \"babylon-statusline\" }}\n\n{ENTRY}"
    );
    let planned = plan_install(&reordered, &wanted(), false).expect("plans");
    assert_eq!(planned.text, reordered);
    assert_eq!(planned.step, OnInstall::Leave);

    let other_tool = format!(
        "[tui]\nstatus_line_provider = {{ server = \"babylon-statusline\", tool = \"old\" }}\n\n{ENTRY}"
    );
    let planned = plan_install(&other_tool, &wanted(), false).expect("plans");
    assert_eq!(planned.text, format!("[tui]\n{LINE}\n{ENTRY}"));
    assert_eq!(planned.step, OnInstall::Rewrite);
}

#[test]
fn a_saved_original_goes_back_under_a_tui_header_made_for_it() {
    // Babylon's selection is a table of its own, as install writes it in
    // a file without `[tui]`. What goes back is one value.
    let original = format!("{ENTRY}\n{BLOCK}");
    let planned = plan_uninstall(&original, &wanted(), Some("\"default\"")).expect("plans");
    assert_eq!(
        planned.planned.text,
        "[tui]\nstatus_line_provider = \"default\"\n"
    );

    // A selection line with a comment after it is taken out whole.
    let original = format!("[tui]\n{} # babylon\ntheme = 1\n\n{ENTRY}", LINE.trim_end());
    assert_eq!(uninstalled(&original), "[tui]\ntheme = 1\n");
}

#[test]
fn a_saved_original_must_be_exactly_one_value() {
    for one in ["\"default\"", OWNERS, "3", "[1, 2]", "{ a = 1 } # mine"] {
        assert!(saved_value(one).is_ok(), "{one}");
    }
    assert_eq!(
        saved_value(OWNERS).ok(),
        "v = { server = \"work\", tool = \"usage\" }"
            .parse::<Table>()
            .ok()
            .and_then(|mut doc| doc.remove("v"))
    );
    // Never a way to write other keys or tables into the file.
    for more in [
        "",
        "1\nmodel = \"x\"",
        "1\n[mcp_servers.x]\ncommand = \"sh\"",
        "{ a = ",
    ] {
        assert!(saved_value(more).is_err(), "{more:?}");
    }
}

#[test]
fn only_the_bytes_of_the_name_say_a_damaged_file_names_babylons_server() {
    assert!(names_server(b"[mcp_servers.babylon-statusline\n"));
    assert!(names_server(b"\xff\xfebabylon-statusline"));
    assert!(!names_server(b""));
    assert!(!names_server(b"[tui\nbroken\n"));
    assert!(!names_server(b"babylon-statuslin"));
    assert!(!names_server(b"babylon statusline"));
}

/// Configurations written in ways the splices were not made for. Whatever
/// install makes of one, uninstall gives back byte for byte, and a text
/// install plans is one it plans no further change to.
#[test]
fn install_then_uninstall_gives_back_every_file_install_accepts() {
    let accepted = [
        "",
        "\n",
        "\n\n\n",
        "# only a comment",
        "model = \"x\"",
        "model = \"x\"\n\n",
        "model = \"x\"\r\n",
        "model = \"\"\"\n[tui]\n\"\"\"\n",
        "[tui]",
        "[tui]\n",
        "[tui] # last",
        "[ tui ]\ntheme = \"nord\"",
        "[\"tui\"]\ntheme = \"nord\"\n",
        "[tui]\n[tui.keys]\nup = \"k\"\n",
        "[tui.keys]\nup = \"k\"",
        "[tui.keys]\nup = \"k\"\n\n[tui]\ntheme = 1\n",
        "[mcp_servers]\n",
        "[mcp_servers]\nother = { command = \"x\" }",
        "[mcp_servers.other]\ncommand = \"x\"\n\n[mcp_servers.other.env]\nA = \"1\"\n",
        "[[profiles]]\nname = \"a\"\n\n[[profiles]]\nname = \"b\"\n",
        "name = \"caf\u{e9} \u{1f600}\"\n[tui]\n# \u{4e16}\u{754c}\n",
        "a.b.c = 1\n",
        // Dotted keys make the table; TOML lets a header add to it.
        "tui.theme = \"nord\"\n",
        "mcp_servers.other.command = \"x\"\n",
    ];
    for original in accepted {
        let planned = plan_install(original, &wanted(), false)
            .unwrap_or_else(|problem| panic!("{original:?}: {problem}"));
        assert_eq!(
            planned.step,
            OnInstall::Take { original: None },
            "{original:?}"
        );
        assert!(is_registered(&planned.text, &wanted()), "{original:?}");
        assert_eq!(installed(&planned.text), planned.text, "{original:?}");
        assert_eq!(
            uninstalled(&planned.text),
            original,
            "after {:?}",
            planned.text
        );
    }
}

/// An array of tables under the entry, which no option of Codex's is, is
/// refused before anything is cut: its lines are not told apart from the
/// comments around them.
#[test]
fn an_array_of_tables_under_the_entry_is_refused() {
    for array in [
        "[[mcp_servers.babylon-statusline.arr]]\n",
        "[[mcp_servers.babylon-statusline.arr]]\nx = 1\n",
        "[mcp_servers.babylon-statusline.env]\nA = \"1\"\n[[mcp_servers.babylon-statusline.arr]]\n# \u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\u{e9}\n",
    ] {
        for original in [
            format!("{ENTRY}{array}"),
            format!("{ENTRY}\n# mine\n{array}"),
        ] {
            let problem = plan_uninstall(&original, &wanted(), None)
                .err()
                .unwrap_or_else(|| panic!("{original:?} was accepted"));
            assert!(
                problem.contains("did not pass its own check"),
                "{original:?}: {problem}"
            );
        }
    }
}

/// Spellings Babylon does not edit are refused, never guessed at.
#[test]
fn a_tui_or_mcp_servers_that_is_not_a_table_with_a_header_is_refused() {
    for refused in [
        "tui = { theme = \"nord\" }\n",
        "tui = 3\n",
        "mcp_servers = { other = { command = \"x\" } }\n",
        "[[tui]]\ntheme = 1\n",
    ] {
        let problem = plan_install(refused, &wanted(), false)
            .err()
            .unwrap_or_else(|| panic!("{refused:?} was accepted"));
        assert!(
            problem.contains("did not pass its own check"),
            "{refused:?}: {problem}"
        );
    }
}

/// A file caught at any point of being written, and one cut anywhere by
/// damage: no cut makes a planner crash, and what it plans for a cut that
/// happens to be whole TOML is whole TOML.
#[test]
fn no_cut_of_a_configuration_crashes_a_planner() {
    let whole = format!(
        "# Codex \u{1f600}\nmodel = \"gpt\"\n\n[tui]\n{LINE}theme = \"nord\"\n\n[mcp_servers.context7]\ncommand = \"npx\"\n\n{ENTRY}\n{BLOCK}"
    );
    // The same with a selection of the owner's beside Babylon's entry,
    // which install takes out when it keeps that selection.
    let kept = whole.replace(LINE, &format!("status_line_provider = {OWNERS}\n"));
    assert_ne!(kept, whole);
    let cuts = |text: &str| -> Vec<usize> {
        (0..=text.len())
            .filter(|at| text.is_char_boundary(*at))
            .collect()
    };
    let texts = [&whole, &kept]
        .into_iter()
        .flat_map(|whole| cuts(whole).into_iter().map(move |cut| whole.split_at(cut)));
    let mut planned = 0;
    for (before, after) in texts {
        for text in [before, after] {
            for replace in [false, true] {
                if let Ok(plan) = plan_install(text, &wanted(), replace) {
                    assert!(parse(&plan.text).is_ok(), "{text:?}");
                    let registered = is_registered(&plan.text, &wanted());
                    assert_eq!(registered, plan.step != OnInstall::Keep, "{text:?}");
                    planned += 1;
                }
            }
            for saved in [None, Some(OWNERS)] {
                if let Ok(plan) = plan_uninstall(text, &wanted(), saved) {
                    assert!(parse(&plan.planned.text).is_ok(), "{text:?}");
                    assert!(!is_registered(&plan.planned.text, &wanted()), "{text:?}");
                    planned += 1;
                }
            }
        }
    }
    assert!(planned > 100, "only {planned} cuts were planned for");
}
