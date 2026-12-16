//! The local MCP server of Rustlook (milestone M8).
//!
//! Agents may read and search the cached mail and propose drafts. The server never sends,
//! deletes or moves anything: sending stays a human action in the UI.
#![forbid(unsafe_code)]

/// The tools the server will expose. None of them sends, deletes or moves mail.
pub const PLANNED_TOOLS: [&str; 6] = [
    "list_folders",
    "list_messages",
    "get_message",
    "search",
    "get_thread",
    "create_draft",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_tool_sends_deletes_or_moves() {
        for tool in PLANNED_TOOLS {
            for verb in ["send", "delete", "move", "forward", "reply"] {
                assert!(!tool.contains(verb), "{tool}");
            }
        }
    }
}
