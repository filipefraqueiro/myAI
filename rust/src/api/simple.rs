use std::{
    collections::HashMap,
    sync::{
        Arc,
        OnceLock,
    },
    path::PathBuf,
};
use tokio::{
    sync::mpsc,
    sync::Mutex
};
use pyo3::Python;

// mine
use crate::utils::{
    load_nodes,
    APP_DIR,
    app_dir,
    out,
};
use crate::structs::{
    NodeMessage,
    NodeEntry,
};
use crate::brain::{
    run_node_loop,
};
use crate::local_llm::llm_state;
#[cfg(not(feature = "cli"))]
use super::flutter_stuff::{
    lock,
    senders,
};

#[flutter_rust_bridge::frb(init)]
pub fn init_app() {
    // Default utilities - feel free to customize
    flutter_rust_bridge::setup_default_user_utils();

    init_logging();
}

pub fn init_logging() {
    #[cfg(target_os = "android")]
    android_logger::init_once(
        android_logger::Config::default()
            .with_max_level(log::LevelFilter::Debug)
            .with_tag("rust"),
            // .with_filter(
            //     FilterBuilder::new()
            //         .filter_level(LevelFilter::Info)                       // default for everything
            //         .filter_module("rust_lib_myai", LevelFilter::Debug) // your crate
            //         .filter_module("rustls", LevelFilter::Warn)
            //         .filter_module("reqwest", LevelFilter::Warn)
            //         .filter_module("hyper_util", LevelFilter::Warn)
            //         .build(),
            // ),
    );

    #[cfg(not(target_os = "android"))]
    {
        let _ = env_logger::Builder::from_env(
            env_logger::Env::default().default_filter_or("debug"),
        )
        .try_init();
    }
}

static PY_INIT: OnceLock<Result<(), String>> = OnceLock::new();

pub fn ensure_python() -> Result<(), String> {
    PY_INIT
        .get_or_init(|| {
            let home = app_dir().join("python");
            let h = home.display();
            if !home.join(".ok").exists() {
                return Err(format!("python files missing in {h}"));
            }
            // SAFETY: runs once, before Python starts and before other threads read env
            unsafe {
                std::env::set_var("PYTHONHOME", &home);
                std::env::set_var(
                    "PYTHONPATH",
                    format!("{h}/bootstrap.imy:{h}/stdlib-common.imy:{h}/stdlib-arm64:{h}/bootstrap-native/arm64-v8a"),
                );
                std::env::set_var("PYTHONNOUSERSITE", "1");
                std::env::set_var("PYTHONDONTWRITEBYTECODE", "1");
            }
            
            // set the current working dir to the app dir and not root
            let work = app_dir().join("nodes");
            std::fs::create_dir_all(&work).map_err(|e| e.to_string())?;
            std::env::set_current_dir(&work).map_err(|e| e.to_string())?;
            
            // initialize python interpreter 
            Python::initialize();

            Ok(())
        })
        .clone()
}

pub async fn init_nodes(app_path: String, envs: HashMap<String, String>) -> Result<Vec<String>, String> {
    // guard against double init (hot restart)
    #[cfg(not(feature = "cli"))]
    {
        let s = lock(senders());
        if !s.is_empty() {
            return Ok(s.keys().cloned().collect());
        }
    }

    let _ = APP_DIR.set(PathBuf::from(&app_path));

    // initialize python interpreter required whenpyo3 feature auto-initialize in not enabled
    #[cfg(all(not(feature = "cli"), target_os = "android"))]
    {
        ensure_python()?;
    }

    let envs = Arc::new(envs);
    let base = PathBuf::from(&app_path);
    let model_providers_file_path = base.join("model_providers.json").to_string_lossy().into_owned();
    let nodes_file_path = base.join("nodes.json").to_string_lossy().into_owned();

    // load the nodes, ensuring that if the file does not exist or its empty it return a empty HashMap
    let nodes = match std::fs::read_to_string(&nodes_file_path) {
        Ok(s) if s.trim().is_empty() => HashMap::new(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => HashMap::new(),
        Err(e) => return Err(format!("{nodes_file_path}: {e}")),
        Ok(_) => {
            // Fall back to an empty map if parsing fails due to invalid JSON/types
            match load_nodes() {
                Ok(n) => n,
                Err(e) => {
                    eprintln!("Warning: Failed to parse nodes.json ({e}), resetting to empty.");
                    out("global", "error", "Warning: Failed to parse nodes.json ({e}), resetting to empty.");
                    HashMap::new()
                }
            }
        }
    };

    let node_names: Vec<String> = nodes.keys().cloned().collect();

    let llm = llm_state();
    let mut server_node_entries = HashMap::new();

    for (node_name, _node_details) in nodes {
        let (tx, rx) = mpsc::channel::<NodeMessage>(32);
        let (out_tx, out_rx) = mpsc::channel::<String>(1024);
        #[cfg(not(feature = "cli"))]
        lock(senders()).insert(node_name.clone(), tx.clone());

        server_node_entries.insert(
            node_name.clone(),
            NodeEntry { tx, out_rx: Arc::new(Mutex::new(out_rx)) },
        );
        
        let envs = Arc::clone(&envs);
        let llm = llm.clone();

        tokio::spawn(async move {
            let name = node_name.clone();

            let handle = tokio::spawn(async move {
                run_node_loop(&node_name, envs, rx, out_tx, llm).await
            });

            let msg = match handle.await {
                Ok(Ok(())) => format!("node {name} loop exited"),
                Ok(Err(e)) => format!("node {name} failed: {e:?}"),
                Err(e) => format!("node {name} panicked: {e}"),
            };
            out("error", "rust", msg);
        });
    }

    Ok(node_names)
}
