
use anyhow::Result;
use serde_json::{json, Value};
use std::sync::Arc;

// mine
use myai::mcp_stuff::McpClient;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // let mcp_url = "https://mcp.deepwiki.com/mcp";
    let mcp_url = "https://mcp.stayker.com/mcp";

    let client = Arc::new(McpClient::new(mcp_url));

    let _ = client.initialize().await;

    // let _ = client.list_resources().await?;

    // let _ = client.read_resource().await?;

    // let _ = client.ping().await?;

    // let _ = client.list_prompts().await?;

    // let _ = client.get_prompt("banana", ().into()).await?;

    let _ = client.list_tools().await?;

    // let tool_args: Value = json!({
    //     "a": 1,
    //     "b": 22,
    // });

    let tool_args: Value = json!({
        "check_in": "2026-12-24",
        "check_out": "2026-12-31",
        "location": "Munich",
    });

    // let _ = client.call_tool("read_wiki_structure", tool_args).await?;
    // let _ = client.call_tool("read_wiki_contents", tool_args).await?;
    let _ = client.call_tool("search_hotels", tool_args).await?;

    Ok(())
}
