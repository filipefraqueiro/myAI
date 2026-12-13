use std::{
    collections::HashMap,
    fs::{
        File,
        create_dir,
    },
    pin::Pin,
    path::{
        PathBuf,
        Path,
        Component,
    },
    sync::{
        Arc,
        OnceLock,
    },
    future::Future,
};
use tokio::fs::OpenOptions;
use tokio::sync::mpsc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, AsyncReadExt, AsyncSeekExt, SeekFrom};
use serde_json::{
    Value,
    json,
    Map,
    Number,
};
use regex::Regex;
use chrono::Local;
#[cfg(feature = "cli")]
use colored::Colorize;
use base64::{engine::general_purpose::STANDARD, Engine};

// mine
use md_requests::md_requests::{
    make_request,
    EndpointDetails,
};
use crate::gemini_utils::{
    apply_gemini_overrides,
    extract_message_gemini,
};
use crate::python_tools_pyo3::execute_tool;
use crate::python_parser::{
    extract_function_schema,
    wrap_for_provider,
    // gemini_tools_payload,
};
use crate::structs::{
    DATA_FOLDER,
    Node,
    ModelProvider,
    Message,
    ToolCall,
    ChatAttachment,
    ToolType,
    ParsedTool,
    Mcp,
};
#[cfg(not(feature = "cli"))]
use crate::api::flutter_stuff::{
    emit,
};
#[cfg(not(feature = "cli"))]
use crate::api::native_android_tools::{
    call_native,
    NATIVE_TOOLS,
    native_tool_schema,
};
use crate::mcp_stuff::McpClient;

pub static APP_DIR: OnceLock<PathBuf> = OnceLock::new();

pub(crate) fn app_dir() -> &'static Path {
    APP_DIR.get().expect("init_nodes must run first")
}

fn node_dir(_base: &Path, node_name: &str) -> std::io::Result<PathBuf> {
    // reject anything that could escape the base dir
    if node_name.is_empty()
        || node_name.contains(['/', '\\'])
        || node_name == "."
        || node_name == ".."
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("invalid node name: {node_name}"),
        ));
    }
    Ok(app_dir().join("nodes").join(node_name))
}

pub fn extract_message(json: &Value) -> Option<Message> {
    let message = json
        .get("choices")?
        .get(0)?
        .get("message")?;

    let content = message
        .get("content")
        .and_then(|c| c.as_str())
        .unwrap_or("");

    // keep tool_calls only if present and non-empty
    let tool_calls = message
        .get("tool_calls")
        .filter(|tc| tc.as_array().map_or(false, |a| !a.is_empty()))
        .cloned();

    Some(Message {
        role: message.get("role")?.as_str()?.to_string(),
        content: serde_json::Value::String(strip_thinking(content)),
        tool_call_id: None,
        name: None,
        tool_calls,
    })
}

pub async fn extract_tool_calls(json: &Value) -> Option<Vec<ToolCall>> {
    let tool_calls_value = json
        .get("choices")?
        .get(0)?
        .get("message")?
        .get("tool_calls")?;

    serde_json::from_value(tool_calls_value.clone()).ok()
}

pub async fn load_messages(node_name: &str) -> std::io::Result<Vec<Message>> {
    let file_path: String = format!("{}/{node_name}/messages.json", *DATA_FOLDER);

    let file = match OpenOptions::new().read(true).open(&file_path).await {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Vec::new());
        }
        Err(e) => return Err(e),
    };

    let reader = BufReader::new(file);
    let mut lines = reader.lines();
    let mut messages = Vec::new();
    let mut line_num = 0;

    while let Some(line) = lines.next_line().await? {
        line_num += 1;
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<Message>(&line) {
            Ok(msg) => messages.push(msg),
            Err(e) => {
                eprintln!(
                    "[!] Skipping unparsable message at {}:{}: {e}",
                    file_path, line_num
                );
            }
        }
    }

    Ok(messages)
}

pub fn load_model_providers() -> Result<HashMap<String, ModelProvider>, String> {
    let file_path: &Path = &app_dir().join("model_providers.json");
    let reader = File::open(file_path).map_err(|e| e.to_string())?;
    let model_providers: HashMap<String, ModelProvider> = serde_json::from_reader(reader).map_err(|e| e.to_string())?;
    Ok(model_providers)
}

pub fn get_model_provider_details(model_providers:HashMap<String, ModelProvider>, model_provider: &str) -> Result<(EndpointDetails, Option<EndpointDetails>), String> {
    // get model provide details from the desired model_provider
    let model_provider_details: ModelProvider = model_providers
        .get(model_provider)
        .cloned()
        .ok_or_else(|| {
            format!("[!] Model Provider '{}' not found", model_provider)
        })?;
    // println!("{:#?}", model_provider_details);
    
    // get run_model endpoint details
    let run_model: EndpointDetails = model_provider_details.run_model;

    // get list_models endpoint details
    let list_models: Option<EndpointDetails> = model_provider_details.list_models;
    if list_models.is_none() {
        println!("[!] Provider '{}' does not have list_models", model_provider);
    }

    Ok((run_model, list_models))
}

pub fn load_nodes() -> Result<HashMap<String, Node>, String> {
    let file_path: &Path = &app_dir().join("nodes.json");
    let reader = File::open(file_path).map_err(|e| format!("nodes.json {}", e.to_string()))?;
    let nodes: HashMap<String, Node> = serde_json::from_reader(reader).map_err(|e| e.to_string())?;
    
    // create nodes folders if they do not exist
    for (node_key, _node) in &nodes {
        let folder_path: String = format!("{}/{node_key}", *DATA_FOLDER);
        let _ = create_dir(folder_path);
    }

    Ok(nodes)
}

pub async fn get_node_details(desired_node: &str) -> Result<Node, Box<dyn std::error::Error>> {
    // load the nodes
    let mut nodes = load_nodes().map_err(|e| format!("get_node_details on load_nodes: {e}"))?;

    // get the requested node by name
    let mut node: Node = nodes
        .get(desired_node)
        .cloned()
        .ok_or_else(|| {
            format!("[!] Node '{}' not found", desired_node)
        })?;    
    
    // parse python tools
    if let Some(ref node_tools) = node.python_tools {
        for (tool_name, tool) in node_tools {
            let source = std::fs::read_to_string(&app_dir().join(&tool.path)).map_err(|e| format!("get_node_details on std::fs::read_to_string: {e}"))?;

            match extract_function_schema(&source, &tool_name) {
                Ok(schema) => {
                    match serde_json::to_string(&schema) {
                        Ok(_json_str) => {
                            let body = wrap_for_provider(&tool_name, &schema, "openai");

                            let python_tool = ParsedTool {
                                name: tool_name.to_string(),
                                tool_type: ToolType::Python,
                                body: body.to_string(),
                            };
    
                            node.parsed_tools.get_or_insert_with(Vec::new).push(python_tool);
                        }
                        Err(e) => {
                            out(desired_node, "Error", format!("Failed to serialize schema for '{}': {e}", &tool_name));
                            // skip this tool, continue with the rest
                        }
                    }
                },
                Err(e) => {
                    out(desired_node, "Error", format!("Introspection failed: {e}"));
                }
            }
        }
    }

    // parse node tools (native), picked in the UI by name
    #[cfg(not(feature = "cli"))]
    if let Some(ref native) = node.native_tools {
        for name in native {
            // a Python tool with the same name would be shadowed by the native branch
            if node.parsed_tools.as_ref().is_some_and(|t| t.iter().any(|p| p.name == *name)) {
                out(desired_node, "Error", format!("tool name '{name}' is both a python and a native tool"));
                continue;
            }
            match native_tool_schema(name) {
                Some(s) => {
                    let native_tool = ParsedTool {
                        name: name.to_string(),
                        tool_type: ToolType::Native,
                        body: s.to_string(),
                    };

                    node.parsed_tools.get_or_insert_with(Vec::new).push(native_tool);
                },
                None => {
                    out(desired_node, "Error", format!("unknown native tool in node config: {name}"));
                    continue;
                },
            }
        }
    }

    // parse prompts
    if let Some(ref node_prompts) = node.prompts {
        for prompt in node_prompts {
            let content = match prompt.prompt_type.as_str() {
                "string" => prompt.content.clone(),

                "file" => {
                    let base_dir = match app_dir().canonicalize() {
                        Ok(path) => path,
                        Err(e) => {
                            out(desired_node, "Error", format!("Failed to resolve application directory: {e}"));
                            continue;
                        }
                    };

                    let file_path = match base_dir.join(&prompt.content).canonicalize() {
                        Ok(path) => path,
                        Err(e) => {
                            out(desired_node, "Error", format!("Failed to resolve prompt file '{}': {e}", prompt.content));
                            continue;
                        }
                    };

                    if !file_path.starts_with(&base_dir) {
                        out(desired_node, "Error", format!("Prompt file is outside application directory: {}", prompt.content));
                        continue;
                    }

                    match std::fs::read_to_string(file_path) {
                        Ok(content) => content,
                        Err(e) => {
                            out(desired_node, "Error", format!("Failed to read prompt file '{}': {e}", prompt.content));
                            continue;
                        }
                    }
                }

                other => {
                    out(desired_node, "Error", format!("Unsupported prompt type: {other}"));
                    continue;
                }
            };

            let prompt_message = Message {
                role: "system".to_string(),
                content: serde_json::Value::String(content),
                tool_call_id: None,
                name: None,
                tool_calls: None,
            };

            node.parsed_prompts
                .get_or_insert_with(Vec::new)
                .push(prompt_message);
        }
    }

    // parse MCPs
    if let Some(ref node_mcps) = node.mcps {
        for mcp in node_mcps {
            let _ = match load_mcp(mcp).await {
                Ok(tools) => {
                    node.parsed_tools.get_or_insert_with(Vec::new).extend(tools);
                },
                Err(e) => {
                    out(desired_node, "Error", format!("Failed to list MCP tools: {}", e));
                    continue
                }
            };
        }
    }
    
    Ok(node)
}

pub fn strip_thinking(content: &str) -> String {
    let re = regex::Regex::new(r"(?s)<think>.*?</think>\s*").unwrap();
    re.replace_all(content, "").trim().to_string()
}

pub async fn save_debug(new_message: &str, node_name: &str) -> std::io::Result<()> {
    let dir = node_dir(app_dir(), node_name)?;
    tokio::fs::create_dir_all(&dir).await?;

    let date = Local::now().format("%Y-%m-%d");
    let file_path = format!("debug-{date}.json");

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join(file_path))
        .await?;

    file.write_all(new_message.as_bytes()).await?;
    file.write_all("\n".as_bytes()).await?;

    Ok(())
}

pub async fn save_message(new_message: &Message, node_name: &str) -> std::io::Result<()> {
    let dir = node_dir(app_dir(), node_name)?;
    tokio::fs::create_dir_all(&dir).await?;

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("messages.json"))
        .await?;

    let mut json_line = serde_json::to_string(new_message)?;
    json_line.push('\n');

    file.write_all(json_line.as_bytes()).await?;
    file.flush().await?; 

    Ok(())
}

pub fn llm_call<'a>(run_model: EndpointDetails, mut envs: Arc<HashMap<String, String>>, debug: bool, node_name: &'a str, node_details: &'a Node, messages: &'a mut Vec<Message>, out_tx: &'a mpsc::Sender<String>, local: bool) -> Pin<Box<dyn Future<Output = Result<String, Box<dyn std::error::Error + Send + Sync>>> + Send + 'a>> {
    // Make the HTTP request asynchronously
    Box::pin(async move {
        let mut run_model = run_model;
        let is_gemini = node_details.model_provider == "gemini";
        // let mut pending_tool_calls: Option<Vec<ToolCall>> = None;

        // update the request body
        if let Ok(messages_value) = serde_json::to_value(&*messages) {
            let body = run_model.body.get_or_insert_with(HashMap::new);
        
            if is_gemini {
                apply_gemini_overrides(
                    &node_details,
                    &messages_value,
                    Arc::make_mut(&mut envs), // clones the map only if the Arc is shared
                    body,
                );
            }
            else {
                body.insert(
                    "messages".to_string(), 
                    json!(messages_value),
                );

                body.insert(
                    "model".to_string(),
                    serde_json::Value::String(node_details.model.clone()),
                );

                if let Some(strs) = &node_details.parsed_tools {
                    let parsed: Vec<serde_json::Value> = strs
                        .iter()
                        .filter_map(|s| serde_json::from_str::<serde_json::Value>(&s.body).ok())
                        .collect();

                    if !parsed.is_empty() {
      			        body.insert("tools".to_string(), Value::Array(parsed));
                    }
                }
            }

            let body = normalize_body(body);

            if debug {
                out(node_name, "debug", serde_json::to_string_pretty(&body)?);
            }
        }

        match make_request(run_model.clone(), Some(5), &envs, Some(debug), Some(true)).await {
            Ok(json) => {
                let _ = save_usage(node_name, json.get("headers"), Some(&json)).await;

                let json_str = serde_json::to_string_pretty(&json).map_err(|e| e.to_string())?;
                let _ = save_debug(&json_str, node_name).await;

                if debug {
                    let json_str = serde_json::to_string_pretty(&json).map_err(|e| format!("{} {}", Local::now().format("%Y-%m-%d %H:%M:%S"), e.to_string()))?;
                    out(node_name, "debug", json_str);
                }

                if json.get("status").is_some() {
                    let data = json["data"].to_string();
                    if local {
                        out(node_name, "error", &data);
                    }
                    else {
                        let _ = out_tx.send(format!("Error: {data}")).await;
                    }
                    return Err(data.into());
                }

                let extracted = if is_gemini {
                    extract_message_gemini(&json["data"])
                } else {
                    extract_message(&json["data"])
                };

                if let Some(assistant_message) = extracted {
                    // read tool calls before the message is moved into history
                    let pending_tool_calls = if is_gemini {
                        tool_calls_from_message(&assistant_message)
                    } else {
                        extract_tool_calls(&json["data"]).await
                    };

                    messages.push(assistant_message.clone());

                    if local {
                        out(node_name, "Assistant", assistant_message.content.to_string());
                    }
                    else {
                        let _ = out_tx.send(format!("Assistant: {}", assistant_message.content)).await;
                    }

                    let _ = save_message(&assistant_message, node_name).await;

                    // run tools if the response has them
                    if let Some(tool_calls) = pending_tool_calls {
                        // make tool calls
                        for call in &tool_calls {
                            let json_str = serde_json::to_string_pretty(&call).map_err(|e| e.to_string())?;
                            let _ = save_debug(&json_str, node_name).await;

                            if debug {
                                out(node_name, "debug", format!("{} tool call: {:#?}", Local::now().format("%Y-%m-%d %H:%M:%S"), call));
                            }

                            let name = call.function.name.as_str();

                            let outcome: Result<String, String> = run_tool_new(&node_details, name, &call.function.arguments).await;

                            let content = outcome.unwrap_or_else(|e| serde_json::json!({ "error": e }).to_string());
                            out("debug", "rust", &content);
                            
                            // Build the follow-up "tool" message to send back to the model
                            let tool_result_msg = Message {
                                role: String::from("tool"),
                                content: serde_json::Value::String(content),
                                tool_call_id: Some(call.id.clone()),
                                name: None,
                                tool_calls: None,
                            };

                            let json_str = serde_json::to_string_pretty(&tool_result_msg).map_err(|e| e.to_string())?;
                            let _ = save_debug(&json_str, node_name).await;

                            // append tool_result_msg to your `messages` array and send the next request
                            let _ = save_message(&tool_result_msg, node_name).await;
                            messages.push(tool_result_msg);
                        }

                        // tools ran -> send results back to the model, recurse
                        return llm_call(run_model, envs, debug, node_name, node_details, messages, out_tx, local).await;
                    }
                    return Ok(assistant_message.content.to_string());
                }
                Ok(String::new())
            }
            Err(e) => {
                out(node_name, "Error", e.to_string());

                let error = serde_json::json!({ "error": e.to_string() });
                let json_str = serde_json::to_string_pretty(&error).map_err(|e| e.to_string())?;
                let _ = save_debug(&json_str, node_name).await;

                Err(json_str.into())
            }
        }
    })
}

pub fn tool_calls_from_message(m: &Message) -> Option<Vec<ToolCall>> {
    let v = m.tool_calls.as_ref()?;
    serde_json::from_value::<Vec<ToolCall>>(v.clone()).ok()
}

pub fn out(node: &str, kind: &str, text: impl Into<String>) {
    #[cfg(feature = "cli")]
    println!("[{}] {}: \n{}", node.bold().red(), kind.bold().red(), text.into());

    #[cfg(not(feature = "cli"))]
    emit(node, kind, text);
}

fn safe_join(base: &Path, rel: &str) -> Result<PathBuf, String> {
    let rel = Path::new(rel);
    if rel.components().any(|c| !matches!(c, Component::Normal(_) | Component::CurDir)) {
        return Err(format!("invalid tool path: {}", rel.display()));
    }
    Ok(base.join(rel))
}

pub fn read_env_file(path: &Path) -> Result<HashMap<String, String>, dotenvy::Error> {
    dotenvy::from_path_iter(path)?.collect()
}

/// Top-level keys sent untouched (strings here must stay strings).
const RAW_KEYS: &[&str] = &["messages", "tools", "model", "stop"];

fn coerce_str(s: &str) -> Option<Value> {
    let t = s.trim();
    match t.to_ascii_lowercase().as_str() {
        "" | "none" | "null" => return None,          // remove
        "true" => return Some(Value::Bool(true)),
        "false" => return Some(Value::Bool(false)),
        _ => {}
    }
    if let Ok(i) = t.parse::<i64>() {
        return Some(Value::from(i));
    }
    if let Ok(f) = t.parse::<f64>() {
        if let Some(n) = Number::from_f64(f) {        // None for NaN/inf -> stays a string
            return Some(Value::Number(n));
        }
    }
    Some(Value::String(s.to_string()))
}

/// None = remove this entry.
fn coerce(v: Value) -> Option<Value> {
    match v {
        Value::Null => None,
        Value::String(s) => coerce_str(&s),
        Value::Array(a) => {
            let a: Vec<Value> = a.into_iter().filter_map(coerce).collect();
            (!a.is_empty()).then(|| Value::Array(a))
        }
        Value::Object(m) => {
            let m: Map<String, Value> =
                m.into_iter().filter_map(|(k, v)| coerce(v).map(|v| (k, v))).collect();
            (!m.is_empty()).then(|| Value::Object(m))
        }
        other => Some(other), // bool and number pass through (0 and false are kept)
    }
}

pub(crate) fn normalize_body(body: &mut HashMap<String, Value>) {
    let old = std::mem::take(body);
    *body = old
        .into_iter()
        .filter_map(|(k, v)| {
            if RAW_KEYS.contains(&k.as_str()) {
                Some((k, v))
            } else {
                coerce(v).map(|v| (k, v))
            }
        })
        .collect();
}

pub fn load_remote(node: &Node) -> Result<Option<(EndpointDetails, Option<EndpointDetails>)>, String> {
    if node.model_provider == "local" {
        return Ok(None);
    }
    let model_providers = load_model_providers()
        .map_err(|e| e.to_string())?;
    let details = get_model_provider_details(model_providers, node.model_provider.as_str())
        .map_err(|e| e.to_string())?;

    Ok(Some(details))
}

static IMG_RE: OnceLock<Regex> = OnceLock::new();

pub fn split_img_input(input: &str) -> (Vec<String>, String) {
    let re = IMG_RE.get_or_init(|| {
        Regex::new(r#"/img\s+(?:"([^"]+)"|'([^']+)'|(\S+))"#).unwrap()
    });

    let paths: Vec<String> = re
        .captures_iter(input)
        .filter_map(|c| {
            c.get(1).or_else(|| c.get(2)).or_else(|| c.get(3)).map(|m| m.as_str().to_string())
        })
        .collect();

    let rest = re.replace_all(input, "").trim().to_string();
    (paths, rest)
}

const MAX_IMG_BYTES: u64 = 5 * 1024 * 1024; // 5 MB

fn mime_from_ext(ext: &str) -> Option<(&'static str, bool)> {
    // (mime, is_image)
    match ext.to_ascii_lowercase().as_str() {
        "png"          => Some(("image/png", true)),
        "jpg" | "jpeg" => Some(("image/jpeg", true)),
        "webp"         => Some(("image/webp", true)),
        "gif"          => Some(("image/gif", true)),
        "pdf"          => Some(("application/pdf", false)),
        "txt" | "md"   => Some(("text/plain", false)),
        _ => None,
    }
}

pub(crate) fn build_attachments(paths: &[String]) -> Result<Vec<ChatAttachment>, String> {
    let mut out = Vec::with_capacity(paths.len());

    for p in paths {
        let path = Path::new(p);
        let meta = std::fs::metadata(path).map_err(|e| format!("{p}: {e}"))?;
        if !meta.is_file() {
            return Err(format!("{p}: not a file"));
        }

        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
        let (mime, is_image) =
            mime_from_ext(ext).ok_or_else(|| format!("{p}: unsupported file type"))?;

        let name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("file")
            .to_string();

        if is_image {
            if meta.len() > MAX_IMG_BYTES {
                return Err(format!("{p}: image larger than {} MB", MAX_IMG_BYTES / 1024 / 1024));
            }
            let bytes = std::fs::read(path).map_err(|e| format!("{p}: {e}"))?;
            out.push(ChatAttachment {
                name,
                mime_type: mime.to_string(),
                is_image: true,
                base64_data: Some(STANDARD.encode(bytes)),
                file_path: None,
            });
        } else {
            out.push(ChatAttachment {
                name,
                mime_type: mime.to_string(),
                is_image: false,
                base64_data: None,
                file_path: Some(p.clone()),
            });
        }
    }
    Ok(out)
}

#[cfg(not(feature = "cli"))]
async fn try_native(node_details: &Node, name: &str, args: &str) -> Option<Result<String, String>> {
    if !NATIVE_TOOLS.contains(&name) {
        return None;
    }

    let allowed = node_details
        .native_tools
        .as_ref()
        .map_or(false, |v| v.iter().any(|n| n == name));

    Some(if allowed {
        call_native(name, args).await
    } else {
        Err(format!("tool not enabled for this node: {name}"))
    })
}

#[cfg(feature = "cli")]
async fn try_native(_node_details: &Node, _name: &str, _args: &str) -> Option<Result<String, String>> {
    // no native tools in CLI builds
    None
}

/// Runs a tool call for a node.
/// - Ok(json)  -> tool result, or a `{"error": ...}` payload for tool-level failures
/// - Err(msg)  -> resolution failures (unknown tool, bad path, unreadable source)
// async fn run_tool(node_details: &Node, name: &str, args: &str) -> Result<String, String> {
//     let result: Result<String, String> =
//         if let Some(r) = try_native(node_details, name, args).await {
//             r
//         } else {
//             let tool = node_details.python_tools
//                 .as_ref()
//                 .and_then(|t| t.get(name))
//                 .ok_or_else(|| format!("unknown tool: {name}"))?;
//             let path = safe_join(app_dir(), &tool.path)?;
//             let source = std::fs::read_to_string(&path)
//                 .map_err(|e| format!("could not read {}: {e}", path.display()))?;
//             execute_tool(&source, name, args).await
//         };

//     // Tool-level errors are returned to the model as JSON, not propagated.
//     Ok(result.unwrap_or_else(|e| serde_json::json!({ "error": e }).to_string()))
// }

async fn run_tool_new(node_details: &Node, name: &str, args: &str) -> Result<String, String> {
    println!("run_tool_new");
    // println!("{:#?}", node_details);
    // println!("{:#?}", name);
    // println!("{:#?}", args);

    let tool = node_details
        .parsed_tools
        .as_ref()
        .and_then(|tools| tools.iter().find(|t| t.name == name))
        .ok_or_else(|| format!("Unknown tool: {name}"))?;

    let result: Result<String, String> = match tool.tool_type {
        ToolType::Native => {
            try_native(node_details, name, args)
                .await
                .unwrap_or_else(|| {
                    Err(format!("Native tool not registered: {name}"))
                })
        }
        ToolType::Python => {
            let tool = node_details.python_tools
                .as_ref()
                .and_then(|t| t.get(name))
                .ok_or_else(|| format!("unknown tool: {name}"))?;

            let path = safe_join(app_dir(), &tool.path)?;

            let source = std::fs::read_to_string(&path)
                .map_err(|e| format!("could not read {}: {e}", path.display()))?;

            execute_tool(&source, name, args).await
        }
        ToolType::Mcp => {
            // Call the corresponding MCP server.
            println!("{:#?}", name);
            execute_mcp_tool(node_details, name, args).await
        }
    };

    // Return tool-level errors to the LLM.
    Ok(result.unwrap_or_else(|e| {
        serde_json::json!({ "error": e }).to_string()
    }))
}


fn is_usage_header(k: &str) -> bool {
    let k = k.to_ascii_lowercase();
    k.contains("ratelimit")      // x-ratelimit-*, anthropic-ratelimit-*, ratelimit-*
        || k.contains("rate-limit")
        || k.contains("tokenlimit")  // together: x-tokenlimit-*
        || k.contains("usage")
        || k.contains("quota")
        || k.starts_with("x-trial-") // cohere
        || k == "retry-after"
}

/// Token counts live in the body, and the key differs per provider.
fn usage_from_body(body: &Value) -> Option<Value> {
    body.get("usage")                                   // openai, groq, mistral, anthropic, together
        .or_else(|| body.get("usageMetadata"))          // gemini
        .or_else(|| body.pointer("/meta/billed_units")) // cohere v1
        .or_else(|| body.pointer("/meta/tokens"))       // cohere v1
        .or_else(|| body.pointer("/usage/billed_units")) // cohere v2
        .cloned()
}

pub async fn save_usage(node_name: &str, headers: Option<&Value>, body: Option<&Value>) -> anyhow::Result<()> {
    let limits: Map<String, Value> = headers
        .and_then(|h| h.as_object())
        .map(|m| {
            m.iter()
                .filter(|(k, _)| is_usage_header(k))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
    let tokens = body.and_then(usage_from_body);

    if limits.is_empty() && tokens.is_none() {
        return Ok(()); // nothing to save
    }

    let dir = node_dir(app_dir(), node_name)?;
    tokio::fs::create_dir_all(&dir).await?;

    let mut file = OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("usage.jsonl"))
        .await?;

    let mut line = serde_json::to_string(&json!({
        "ts": chrono::Utc::now().to_rfc3339(),
        "limits": limits,
        "tokens": tokens,
    }))?;
    line.push('\n');
    file.write_all(line.as_bytes()).await?;
    file.flush().await
        .map_err(Into::into)
}

pub async fn read_last_usage(node_name: &str) -> anyhow::Result<Option<Value>> {
    let path = node_dir(app_dir(), node_name)?.join("usage.jsonl");

    let mut file = match tokio::fs::File::open(&path).await {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.into()),
    };

    const TAIL: u64 = 8 * 1024; // one entry is well under 1 KB
    let len = file.metadata().await?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL))).await?;

    let mut buf = Vec::new();
    file.read_to_end(&mut buf).await?;
    let text = String::from_utf8_lossy(&buf); // the first line may be cut, which is fine

    Ok(text
        .lines()
        .rev()
        .filter(|l| !l.trim().is_empty())
        .find_map(|l| serde_json::from_str::<Value>(l).ok()))
}

pub async fn load_mcp(mcp: &Mcp) -> anyhow::Result<Vec<ParsedTool>> {
    let client = Arc::new(McpClient::new(mcp.url.clone()));
    let mut mcp_tools: Vec<ParsedTool> = Vec::new();

    client.initialize()
        .await
        .map_err(|e| anyhow::anyhow!("MCP initialization failed: {}", e))?;

    let tools = client.list_tools()
        .await
        .map_err(|e| anyhow::anyhow!("Failed to list MCP tools: {}", e))?;

    for tool in tools {
        let tool_name = tool.get("name")
            .and_then(Value::as_str)
            .unwrap_or("unknown");

        let full_tool_name = format!("{}::{}", mcp.name, tool_name);

        let schema: Value = json!({
            "description": tool.get("description")
                .and_then(Value::as_str)
                .unwrap_or("MCP tool"),

            "input_schema": tool.get("inputSchema")
                .cloned()
                .unwrap_or_else(|| json!({
                    "type": "object",
                    "properties": {},
                    "required": []
                }))
        });

        let body = wrap_for_provider(&full_tool_name, &schema, "openai");

        let mcp_tool = ParsedTool {
            name: full_tool_name,
            tool_type: ToolType::Mcp,
            body: body.to_string(),
        };
    
        mcp_tools.push(mcp_tool);
    }

    Ok(mcp_tools)
}

pub async fn execute_mcp_tool(node_details: &Node, name: &str, args: &str) -> anyhow::Result<String, String> {
    println!("{:#?}", args);

    let (mcp_name, mcp_tool_name) = name
        .split_once("::")
        .ok_or_else(|| format!("Invalid MCP tool name: {name}"))?;
    
    let mcp = node_details.mcps
        .as_ref()
        .and_then(|mcps| mcps.iter().find(|m| m.name == mcp_name))
        .ok_or_else(|| format!("unknown mcp: {mcp_name}"))?;
    

    let client = Arc::new(McpClient::new(mcp.url.clone()));

    client.initialize()
        .await
        .map_err(|e| format!("MCP initialization failed: {}", e))?;

    let results = client.call_tool("read_wiki_structure", args.into()).await
        .map_err(|e| format!("error running tool: {name}"))?;
    println!("{:#?}", results);



    Ok("".to_string())
}

// pub async fn save_message(new_message: &Message, node_name: &str) -> std::io::Result<()> {
//     tokio::fs::create_dir_all(node_name).await?;
//     let date = Local::now().format("%Y-%m-%d");
//     let file_path = format!("{node_name}/messages-{date}.json");

//     let mut file = OpenOptions::new()
//         .create(true)
//         .append(true)
//         .open(&file_path)
//         .await?;

//     let mut json_line = serde_json::to_string(new_message)?;
//     json_line.push('\n');

//     file.write_all(json_line.as_bytes()).await?;

//     Ok(())
// }