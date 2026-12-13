use serde::{
    Deserialize,
    Serialize
};
use serde_json::Value;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{
        LazyLock,
        Arc,
    },
};
use tokio::sync::{
    Mutex,
    mpsc,
};
#[cfg(feature = "cli")]
use clap::Parser;

// mine
use md_requests::md_requests::EndpointDetails;

pub static DATA_FOLDER: LazyLock<String> = LazyLock::new(|| {
    "data".to_string()
});

// Command line arguments
#[cfg(feature = "cli")]
#[derive(Parser, Debug)]
#[command(author, version, about, long_about = None)]
pub struct Cli {
    // Path to the .env file
    #[arg(long, default_value = ".env")]
    pub env_file: PathBuf,
    // Path to the project folder containing env and json files
    #[arg(short, long, default_value = ".")]
    pub app_path: PathBuf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NodePrompt {
    #[serde(rename = "type")]
    pub prompt_type: String,
    pub content: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Mcp {
    pub name: String,
    pub url: String,
    pub auth_key: Option<String>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct Schedule {
    pub prompt: String,
    pub interval: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolType {
    Native,
    Python,
    Mcp,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct ParsedTool {
    pub name: String,
    pub tool_type: ToolType,
    pub body: String,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct PythonTool {
    pub path: String,
}

#[derive(Clone, Default, Serialize, Deserialize, Debug)]
pub struct Message {
    pub role: String,
    pub content: Value,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub tool_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    pub tool_calls: Option<Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Node {
    pub model_provider: String,
    pub model: String,
    pub prompts: Option<Vec<NodePrompt>>,
    pub parsed_prompts: Option<Vec<Message>>,
    #[serde(rename = "tools")]
    pub python_tools: Option<HashMap<String, PythonTool>>,
    pub native_tools: Option<Vec<String>>,
    pub mcp_tools: Option<Vec<String>>,
    pub parsed_tools: Option<Vec<ParsedTool>>,
    // output_format: String,
    // available_next_nodes: String,
    pub are_next_nodes_conditional: Option<bool>,
    pub next_nodes_condition: Option<String>,
    pub next_nodes_parallel: Option<bool>,
    pub store: Option<bool>,
    pub use_store: Option<bool>,
    pub human_in_the_loop: Option<bool>,
    pub schedules: Option<Vec<Schedule>>,
    #[serde(default)]
    pub mcps: Option<Vec<Mcp>>,
}

#[derive(Clone, Serialize, Deserialize, Debug)]
pub struct ModelProvider {
    pub run_model: EndpointDetails,
    pub list_models: Option<EndpointDetails>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ToolCall {
    pub id: String,
    #[serde(rename = "type")]
    pub call_type: String,
    pub function: FunctionCall,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FunctionCall {
    pub name: String,
    pub arguments: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub enum NodeMessage {
    Focus,
    Unfocus,
    Shutdown,
    ViewNode,
    ViewNodeProvider,
    ListProviderModels,
    DebugOn,
    DebugOff,
    ClearMessages,
    Reload,
    ShowUsage,
    Input(String, Option<Vec<ChatAttachment>>),          // from CLI (local)
    RemoteInput(String, Option<Vec<ChatAttachment>>),    // from the socket
}

#[derive(Serialize, Deserialize, Debug)]
pub struct NodesServer {
    pub host: String,
    pub port: u16,
}

pub struct NodeEntry {
    // socket -> node
    pub tx: mpsc::Sender<NodeMessage>,
    // node -> socket
    pub out_rx: Arc<Mutex<mpsc::Receiver<String>>>,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct NodeRemote {
    pub host: String,
    pub port: i64,
    pub api_key: String,
}

#[derive(Serialize, Deserialize, Debug)]
pub struct ChatAttachment {
    pub name: String,
    pub mime_type: String,
    pub is_image: bool,
    /// Populated with Base64 string when `is_image == true`
    pub base64_data: Option<String>,
    /// Populated with local file path when `is_image == false`
    pub file_path: Option<String>,
}