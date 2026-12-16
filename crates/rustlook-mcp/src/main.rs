use rustlook_core::logging;

fn main() -> anyhow::Result<()> {
    logging::init("info");
    anyhow::bail!(
        "the Rustlook MCP server is not implemented yet (milestone M8); planned tools: {}",
        rustlook_mcp::PLANNED_TOOLS.join(", ")
    )
}
