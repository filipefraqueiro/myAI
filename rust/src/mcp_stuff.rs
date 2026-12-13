
use anyhow::Result;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{
    atomic::AtomicU64,
    Arc,
    Mutex,
};
use tokio::sync::RwLock;

// mine
use md_requests::md_requests::make_request;
use md_requests::md_requests::EndpointDetails;
use md_requests::md_requests::load_enpoints;

const PROTOCOL_VERSION: &str = "2025-11-25";

#[derive(Debug)]
pub struct McpClient {
    url: String,
    protocol_version: Arc<RwLock<String>>,
    session_id: Mutex<Option<String>>,
    request_id: Arc<AtomicU64>,
}

impl McpClient {
    /// Create an MCP client using only the server URL.
    pub fn new(url: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            session_id: Mutex::new(None),
            protocol_version: Arc::new(RwLock::new(PROTOCOL_VERSION.to_string())),
            request_id: Arc::new(AtomicU64::new(1)),
        }
    }

    // Initialize the MCP connection.
    pub async fn initialize(&self) -> Result<Value, Box<dyn std::error::Error>> {
        println!("MCP initialize");

        let endpoints = load_enpoints("mcp.json")?;

        let mut initialize_endpoint: EndpointDetails = endpoints.get("MCP_INITIALIZE").ok_or("")?.clone();
        // println!("{:#?}", initialize_endpoint);

        let mut kargs = HashMap::new();
        kargs.insert("MCP_SERVER_URL".to_string(), self.url.clone());

        let body = initialize_endpoint.body.get_or_insert_with(HashMap::new);

        // body.insert("method".into(), "initialize".into());

        body.insert(
            "params".to_string(),
            json!({
                "protocolVersion": PROTOCOL_VERSION,
                "capabilities": {},
                "clientInfo": {
                    "name": "myAI",
                    "version": "1.0.0"
                }
            })
        );

        let response = make_request(initialize_endpoint.clone(), Some(5), &kargs, Some(false), Some(true)).await?;
        // println!("{:#?}", response);

        // Read mcp session id fro headers
        if let Some(s) = response["headers"]["mcp-session-id"].as_str() {
            *self.session_id.lock().unwrap() = Some(s.to_string());
        }

        let sse_response = sse_to_json(response["data"].clone());
        // println!("{:#?}", sse_response);


        // Read negotiated protocol version
        let negotiated = sse_response["result"]["protocolVersion"]
            .as_str()
            .ok_or("Server did not return a protocol version")?;

        *self.protocol_version.write().await = negotiated.to_string();

        // Notify server that initialization is complete
        println!("MCP initialization complete");

        let headers = initialize_endpoint.headers.get_or_insert_with(HashMap::new);

        if let Some(sid) = self.session_id.lock().unwrap().clone() {
            headers.insert("Mcp-Session-Id".to_string(), sid);
        }

        let body = initialize_endpoint.body.get_or_insert_with(HashMap::new);

        body.insert("method".into(), "notifications/initialized".into());
        body.remove("id");
        body.remove("params");

        let response = make_request(initialize_endpoint, Some(5), &kargs, Some(false), Some(true)).await?;
        // println!("{:#?}", response);

        let sse_response = sse_to_json(response["data"].clone());
        // println!("{:#?}", sse_response);
        
        // Ok(result)
        Ok(().into())
    }

    // Retrieve all available MCP tools (including pagination).
    pub async fn list_tools(&self) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
        println!("MCP list tools");

        let endpoints = load_enpoints("mcp.json")?;

        let mut endpoint: EndpointDetails = endpoints.get("MCP_LIST_TOOLS").ok_or("")?.clone();
        // println!("{:#?}", endpoint);

        let mut kargs = HashMap::new();
        kargs.insert("MCP_SERVER_URL".to_string(), self.url.clone());

        let headers = endpoint.headers.get_or_insert_with(HashMap::new);

        if let Some(sid) = self.session_id.lock().unwrap().clone() {
            headers.insert("Mcp-Session-Id".to_string(), sid);
        }

        let response = make_request(endpoint, Some(5), &kargs, Some(false), Some(true)).await?;
        // println!("{:#?}", response);

        let sse_response = sse_to_json(response["data"].clone());
        // println!("{:#?}", sse_response);

        Ok(sse_response["result"]["tools"]
            .as_array()
            .cloned()
            .unwrap_or_default())
    }

    // Execute an MCP tool.
    pub async fn call_tool(&self, name: &str, arguments: Value) -> Result<Value, Box<dyn std::error::Error>> {
        println!("MCP call tool");

        let endpoints = load_enpoints("mcp.json")?;

        let mut endpoint: EndpointDetails = endpoints.get("MCP_CALL_TOOL").ok_or("")?.clone();
        // println!("{:#?}", endpoint);

        let mut kargs = HashMap::new();
        kargs.insert("MCP_SERVER_URL".to_string(), self.url.clone());

        let headers = endpoint.headers.get_or_insert_with(HashMap::new);

        if let Some(sid) = self.session_id.lock().unwrap().clone() {
            headers.insert("Mcp-Session-Id".to_string(), sid);
        }

        let body = endpoint.body.get_or_insert_with(HashMap::new);

        // body.insert("method".to_string(), "tools/call".into());

        body.insert(
            "params".to_string(),
            json!({
                "name": name,
                "arguments": arguments,
            }),
        );

        let response = make_request(endpoint, Some(5), &kargs, Some(false), Some(true)).await?;
        // println!("{:#?}", response);

        let sse_response = sse_to_json(response["data"].clone());
        println!("{:#?}", sse_response);

        Ok(sse_response["result"].clone())
    }

    /// Retrieve available MCP resources.
    pub async fn list_resources(&self) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
        println!("MCP list resources");

        let endpoints = load_enpoints("mcp.json")?;

        let mut endpoint: EndpointDetails = endpoints.get("MCP_LIST_RESOURCES").ok_or("")?.clone();
        // println!("{:#?}", endpoint);

        let mut kargs = HashMap::new();

        kargs.insert("MCP_SERVER_URL".to_string(), self.url.clone());

        let headers = endpoint.headers.get_or_insert_with(HashMap::new);

        if let Some(sid) = self.session_id.lock().unwrap().clone() {
            headers.insert("Mcp-Session-Id".to_string(), sid);
        }

        let response = make_request(endpoint, Some(5), &kargs, Some(false), Some(true)).await?;
        // println!("{:#?}", response);

        let sse_response = sse_to_json(response["data"].clone());
        println!("{:#?}", sse_response);

        Ok(sse_response["result"]["resources"]
            .as_array()
            .cloned()
            .unwrap_or_default())
    }

    // Read an MCP resource.
    pub async fn read_resource(&self, uri: &str) -> Result<Value, Box<dyn std::error::Error>> {
        println!("MCP read resource");

        let endpoints = load_enpoints("mcp.json")?;

        let mut endpoint: EndpointDetails = endpoints.get("MCP_READ_RESOURCE").ok_or("")?.clone();
        // println!("{:#?}", endpoint);

        let mut kargs = HashMap::new();
        kargs.insert("MCP_SERVER_URL".to_string(), self.url.clone());

        let body = endpoint.body.get_or_insert_with(HashMap::new);

        let headers = endpoint.headers.get_or_insert_with(HashMap::new);

        if let Some(sid) = self.session_id.lock().unwrap().clone() {
            headers.insert("Mcp-Session-Id".to_string(), sid);
        }

        body.insert("method".to_string(), "resources/read".into());

        body.insert(
            "params".to_string(),
            json!({ "uri": uri }),
        );

        let response = make_request(endpoint, Some(5), &kargs, Some(true), Some(true)).await?;
        // println!("{:#?}", response);

        let sse_response = sse_to_json(response["data"].clone());
        println!("{:#?}", sse_response);

        Ok(sse_response["result"].clone())
    }

    // Retrieve available MCP prompts.
    pub async fn list_prompts(&self) -> Result<Vec<Value>, Box<dyn std::error::Error>> {
        println!("MCP list prompts");

        let endpoints = load_enpoints("mcp.json")?;

        let mut endpoint: EndpointDetails = endpoints.get("MCP_INITIALIZE").ok_or("")?.clone();
        // println!("{:#?}", endpoint);

        let mut kargs = HashMap::new();
        kargs.insert("MCP_SERVER_URL".to_string(), self.url.clone());

        let headers = endpoint.headers.get_or_insert_with(HashMap::new);

        if let Some(sid) = self.session_id.lock().unwrap().clone() {
            headers.insert("Mcp-Session-Id".to_string(), sid);
        }

        let body = endpoint.body.get_or_insert_with(HashMap::new);

        body.insert("method".into(), "prompts/list".into());

        let response = make_request(endpoint.clone(), Some(5), &kargs, Some(false), Some(true)).await?;
        // println!("{:#?}", response);

        let sse_response = sse_to_json(response["data"].clone());
        println!("{:#?}", sse_response);

        Ok(sse_response["result"]["prompts"]
            .as_array()
            .cloned()
            .unwrap_or_default())
    }

    // Retrieve a specific MCP prompt.
    pub async fn get_prompt(&self, name: &str, arguments: Value) -> Result<Value, Box<dyn std::error::Error>> {
        println!("MCP get prompt");

        let endpoints = load_enpoints("mcp.json")?;

        let mut endpoint: EndpointDetails = endpoints.get("MCP_INITIALIZE").ok_or("")?.clone();
        // println!("{:#?}", endpoint);

        let mut kargs = HashMap::new();
        kargs.insert("MCP_SERVER_URL".to_string(), self.url.clone());

        let headers = endpoint.headers.get_or_insert_with(HashMap::new);

        if let Some(sid) = self.session_id.lock().unwrap().clone() {
            headers.insert("Mcp-Session-Id".to_string(), sid);
        }

        let body = endpoint.body.get_or_insert_with(HashMap::new);

        body.insert("method".into(), "prompts/get".into());

        body.insert(
            "params".to_string(),
            json!({
                "name": name,
                "arguments": arguments,
            })
        );

        let response = make_request(endpoint.clone(), Some(5), &kargs, Some(false), Some(true)).await?;
        // println!("{:#?}", response);

        let sse_response = sse_to_json(response["data"].clone());
        println!("{:#?}", sse_response);

        Ok(().into())
    }

    // // MCP ping.
    pub async fn ping(&self) -> Result<(), Box<dyn std::error::Error>> {
        println!("MCP ping");

        let endpoints = load_enpoints("mcp.json")?;

        let mut endpoint: EndpointDetails = endpoints.get("MCP_INITIALIZE").ok_or("")?.clone();
        // println!("{:#?}", endpoint);

        let mut kargs = HashMap::new();

        kargs.insert("MCP_SERVER_URL".to_string(), self.url.clone());

        let headers = endpoint.headers.get_or_insert_with(HashMap::new);

        if let Some(sid) = self.session_id.lock().unwrap().clone() {
            headers.insert("Mcp-Session-Id".to_string(), sid);
        }

        let body = endpoint.body.get_or_insert_with(HashMap::new);

        body.insert("method".into(), "ping".into());

        let response = make_request(endpoint, Some(5), &kargs, Some(false), Some(true)).await?;
        // println!("{:#?}", response);

        let sse_response = sse_to_json(response["data"].clone());
        println!("{:#?}", sse_response);

        Ok(())
    }
}

fn sse_to_json(data: Value) -> Value {
    if let Some(text) = data["text"].as_str() {
        for line in text.lines() {
            if let Some(d) = line.trim().strip_prefix("data:") {
                if let Ok(v) = serde_json::from_str(d.trim()) {
                    return v;
                }
            }
        }
    }
    data
}