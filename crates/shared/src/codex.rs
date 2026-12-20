//! The names by which Codex finds Babylon's statusline (ADR 0020,
//! `docs/statusline.md`). `statusline codex` serves under them; `babylon`
//! writes the first two into Codex's configuration, and asks for all three
//! in its self-test and its performance gate. One definition, so the two
//! binaries cannot disagree about them.

/// The MCP server's name: its entry in Codex's configuration
/// (`[mcp_servers.babylon-statusline]`), what the statusline selection
/// names as `server`, and what the server calls itself in `initialize`.
pub const STATUSLINE_SERVER: &str = "babylon-statusline";

/// The server's one tool, which the statusline selection names as `tool`.
/// Its metadata tells Codex which resource to read.
pub const STATUSLINE_TOOL: &str = "statusline";

/// The resource Codex reads for each refresh of its footer.
pub const STATUSLINE_RESOURCE: &str = "ui://babylon-statusline/footer";

#[cfg(test)]
mod tests {
    use super::*;

    /// The resource's address is under the server's name, as Codex's own
    /// statusline servers spell theirs.
    #[test]
    fn the_resource_is_the_servers_footer() {
        assert_eq!(
            STATUSLINE_RESOURCE,
            format!("ui://{STATUSLINE_SERVER}/footer")
        );
    }
}
