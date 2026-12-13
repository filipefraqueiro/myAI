use std::{
    sync::{
        Arc,
        OnceLock
    },
};
use flutter_rust_bridge::DartFnFuture;

pub const NATIVE_TOOLS: &[&str] = &["battery_level", "notify", "vibrate", "current_time", "connectivity", "open_url", "get_location", "compose_email", "clipboard_write", "clipboard_read", "get_health_data", ];

type NativeHandler = Arc<dyn Fn(String, String) -> DartFnFuture<String> + Send + Sync>;
static NATIVE: OnceLock<NativeHandler> = OnceLock::new();

/// Dart calls this once at startup.
pub fn register_native_tools(
    dart_callback: impl Fn(String, String) -> DartFnFuture<String> + Send + Sync + 'static,
) {
    let _ = NATIVE.set(Arc::new(dart_callback));
}

// for the UI picker (expose from api/ if Dart needs the list)
pub fn native_tool_names() -> Vec<String> {
    NATIVE_TOOLS.iter().map(|s| s.to_string()).collect()
}

#[cfg(not(feature = "cli"))]
pub(crate) async fn call_native(name: &str, args_json: &str) -> Result<String, String> {
    let h = NATIVE.get().ok_or("native tools not registered")?;
    Ok(h(name.to_string(), args_json.to_string()).await)
}

#[cfg(feature = "cli")]
pub(crate) async fn call_native(name: &str, _args_json: &str) -> Result<String, String> {
    Ok(serde_json::json!({ "ok": false, "error": format!("native tool '{name}' not available in CLI") }).to_string())
}

use serde_json::json;
pub fn native_tool_schema(name: &str) -> Option<String> {
    let v = match name {
        "battery_level" => json!({"type":"function","function":{
            "name":"battery_level",
            "description":"Returns the device battery level as a percentage (0-100).",
            "parameters":{"type":"object","properties":{},"required":[]}}}),
            
        "notify" => json!({"type":"function","function":{
            "name":"notify",
            "description":"Shows a system notification to the user. The user must approve it.",
            "parameters":{"type":"object","properties":{
                "title":{"type":"string","description":"Short notification title"},
                "body":{"type":"string","description":"Notification text"}},
                "required":["title","body"]}}}),

        "vibrate" => json!({"type":"function","function":{
            "name":"vibrate",
            "description":"Vibrates the device briefly.",
            "parameters":{"type":"object","properties":{},"required":[]}}}),

        "current_time" => json!({"type":"function","function":{
            "name":"current_time",
            "description":"Returns the current local date, time, weekday and timezone of the device.",
            "parameters":{"type":"object","properties":{},"required":[]}}}),

        "connectivity" => json!({"type":"function","function":{
            "name":"connectivity",
            "description":"Returns whether the device is online and the connection types (wifi, mobile, ...).",
            "parameters":{"type":"object","properties":{},"required":[]}}}),

        "open_url" => json!({"type":"function","function":{
            "name":"open_url",
            "description":"Opens an https URL in the user's browser. The user must approve it.",
            "parameters":{"type":"object","properties":{
                "url":{"type":"string","description":"Full https URL"}},
                "required":["url"]}}}),

        "get_location" => json!({"type":"function","function":{
            "name":"get_location",
            "description":"Returns the device's approximate latitude and longitude. The user must approve it.",
            "parameters":{"type":"object","properties":{},"required":[]}}}),

        "compose_email" => json!({"type":"function","function":{
            "name":"compose_email",
            "description":"Opens an email draft. The user reviews and sends it. The user must approve it.",
            "parameters":{"type":"object","properties":{
                "to":{"type":"string","description":"Recipient email address"},
                "subject":{"type":"string","description":"Email subject"},
                "body":{"type":"string","description":"Email body"}},
                "required":["to"]}}}),
            
        "clipboard_write" => json!({"type":"function","function":{
            "name":"clipboard_write",
            "description":"Copies text to the device clipboard. The user must approve it.",
            "parameters":{"type":"object","properties":{
                "text":{"type":"string","description":"Text to copy"}},
            "required":["text"]}}}),

        "clipboard_read" => json!({"type":"function","function":{
            "name":"clipboard_read",
            "description":"Reads the current clipboard text. The user must approve it.",
            "parameters":{"type":"object","properties":{},"required":[]}}}),

        "get_health_data" => json!({"type":"function","function":{
            "name":"get_health_data",
            "description":"Returns a summary of the user's health data from Health Connect for the last N days. Request several metrics in one call. The user must approve it.",
            "parameters":{"type":"object","properties":{
                "types":{"type":"array",
                    "items":{"type":"string","enum":["steps","heart_rate","sleep","weight","distance","active_energy"]},
                    "description":"Metrics to read, e.g. [\"steps\",\"sleep\"]"},
                "days":{"type":"integer","description":"Days to look back, 1-30 (default 1)"}},
                "required":["types"]}}}),
                
        _ => return None,
    };
    Some(v.to_string())
}

