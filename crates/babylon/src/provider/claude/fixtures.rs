//! Claude Code's contract fixtures: the hook payloads recorded from it,
//! compiled into the program.

/// Builds the table of recorded payloads. `include_str!` copies a file's
/// text into the program when it is compiled; this macro (a piece of code
/// that writes code) spares repeating the folder for every name.
macro_rules! recorded {
    ($($name:literal),* $(,)?) => {
        &[$((
            $name,
            include_str!(concat!("../../../tests/fixtures/claude-code/2.1.352/", $name, ".json")),
        )),*]
    };
}

/// The payloads recorded from Claude Code, one per event and kind of tool:
/// each one's name and text. They are the contract fixtures `tests/hook.rs`
/// replays and the self-test runs a candidate on, and a unit test below
/// checks that none is missing here.
pub const RECORDED: &[(&str, &str)] = recorded![
    "pre-tool-use-bash",
    "pre-tool-use-edit",
    "pre-tool-use-glob",
    "pre-tool-use-grep",
    "pre-tool-use-mcp",
    "pre-tool-use-notebook-edit",
    "pre-tool-use-read",
    "pre-tool-use-unknown-tool",
    "pre-tool-use-write",
    "session-start",
];

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    /// Every payload recorded in the fixture folder is compiled in, so a
    /// fixture added for a new event cannot be left out of the self-test.
    #[test]
    fn every_recorded_payload_in_the_fixture_folder_is_in_the_self_test() {
        let folder = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/claude-code/2.1.352"
        );
        let mut on_disk: Vec<String> = fs::read_dir(folder)
            .expect("read the fixture folder")
            .map(|entry| {
                entry
                    .expect("entry")
                    .file_name()
                    .into_string()
                    .expect("UTF-8")
            })
            .filter_map(|name| name.strip_suffix(".json").map(str::to_string))
            .collect();
        on_disk.sort();
        let compiled_in: Vec<&str> = RECORDED.iter().map(|(name, _)| *name).collect();

        assert_eq!(on_disk, compiled_in);
        assert_eq!(compiled_in.len(), 10);
    }
}
