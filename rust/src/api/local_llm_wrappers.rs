use std::{
    sync::{
        atomic::{
            AtomicU64,
            Ordering
        },
        Mutex,
    },
};

use anyhow::{bail, Result};

// mine
use crate::local_llm::{self as core, download_model};
use crate::utils::out;

// node field of the events sent to Dart via out()
const NODE: &str = "local-llm";

// URLs in flight
static DOWNLOADS: Mutex<Vec<String>> = Mutex::new(Vec::new());

struct DownloadGuard(String);

impl Drop for DownloadGuard {
    fn drop(&mut self) {
        DOWNLOADS.lock().unwrap().retain(|u| u != &self.0);
    }
}

/// Streams the .gguf into app_dir/models. Progress arrives through out():
///   kind "download_progress": "42" (percent) or "120MB" when size is unknown
///   kind "download_done":     filename
pub async fn download_local_model(url: String) -> Result<()> {
    if !url.starts_with("https://") {
        bail!("only https:// URLs are allowed");
    }
    {
        let mut active = DOWNLOADS.lock().unwrap();
        if active.contains(&url) {
            bail!("this model is already downloading");
        }
        active.push(url.clone());
    }
    let _guard = DownloadGuard(url.clone()); // removes the URL on every exit path

    // throttle: emit only when the shown value changes
    let last = AtomicU64::new(u64::MAX);

    let path = download_model(&url, &core::models_dir(), |done, total| {
        let (key, text) = match total {
            Some(t) if t > 0 => {
                let pct = done * 100 / t;
                (pct, pct.to_string())
            }
            _ => {
                let mb = done / 1_000_000;
                (mb / 10, format!("{mb}MB"))
            }
        };
        if last.swap(key, Ordering::Relaxed) != key {
            out(NODE, "download_progress", text);
        }
    })
    .await?;

    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    out(NODE, "download_done", name);
    Ok(())
}

/// Downloaded model filenames (*.gguf) in app storage.
pub fn list_local_models() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(core::models_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| e.file_name().into_string().ok())
        .filter(|n| n.ends_with(".gguf"))
        .collect();
    names.sort();
    names
}

/// Filename of the model currently loaded, if any.
pub fn get_active_local_model() -> Option<String> {
    core::active_model()
}

pub fn start_local_model(model_name: String) -> anyhow::Result<()> {
    core::start_model(&model_name)
}

pub fn stop_local_model() -> anyhow::Result<()> {
    core::stop_model()
}