use std::{
    collections::HashMap,
    sync::Arc,
    path::{
        Path,
    },
};
use tokio::{
    sync::mpsc,
    sync::Mutex
};
use clap::Parser;
use rusqlite::Connection;

// mine local
mod python_parser;
mod python_tools;
mod python_tools_pyo3;
mod gemini_utils;
mod utils;
mod structs;
mod brain;
mod cmd_line;
mod secure;
mod local_llm;
mod network;
mod db;
mod vault;
mod mcp_stuff;

use utils::{
    APP_DIR,
    load_nodes,
    read_env_file,
    out,
};
use structs::{
    Cli,
    NodeMessage,
    NodeEntry,
};
use brain::run_node_loop;
use cmd_line::run_stdin_router;
use local_llm::LlmState;
use network::{
    start_server,
    start_node_clients,
};
use db::init_tables as db_init_tables;
use vault::init_tables as vault_init_tables;


#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    // get cmd line options
    let cli = Arc::new(Cli::parse());

    // read .env
    let envs = Arc::new(read_env_file(Path::new(&cli.env_file)).unwrap_or_else(|e| {
        eprintln!("[+] Warning: failed to load env file: {e}");
        HashMap::new()
    }));

    // create the dir if it does not exist
    std::fs::create_dir_all(&cli.app_path)?;
    
    let _ = APP_DIR.set(cli.app_path.clone());

    // start database
    let conn_app = Connection::open(cli.app_path.join("app.db"))?;
    db_init_tables(&conn_app)?;
    let conn_secrets = Connection::open(cli.app_path.join("secrets.db"))?;
    vault_init_tables(&conn_secrets)?;

    let llm = LlmState::default();
    let mut node_senders = HashMap::new();
    let mut server_node_entries = HashMap::new();

    // load the local nodes
    let nodes = load_nodes().map_err(|e| e.to_string())?;

    // create node senders and start node loops
    for (node_name, _node_details) in nodes {
        let (tx, rx) = mpsc::channel::<NodeMessage>(1024);
        let (out_tx, out_rx) = mpsc::channel::<String>(1024);
        node_senders.insert(node_name.clone(), tx.clone());

        server_node_entries.insert(
            node_name.clone(),
            NodeEntry { tx, out_rx: Arc::new(Mutex::new(out_rx)) },
        );

        let envs = Arc::clone(&envs);
        let llm = llm.clone();

        // Spawn an async task on the Tokio runtime for each node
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

    // start server if config is present
    out("server", "debug", format!("Starting server (?)"));
    let server_task = tokio::spawn(async move {
        if let Err(e) = start_server(server_node_entries, conn_app).await {
            out("server", "debug", format!("server stopped: {e:#}"));
        }
    });

    // start clients for remote nodes
    out("remote_nodes", "debug", format!("Starting Remote Nodes Clients (?)"));
    let remote_node_senders = start_node_clients().await?;
    node_senders.extend(remote_node_senders);

    if node_senders.len() > 0 {
        run_stdin_router(node_senders, envs.clone(), llm.clone()).await?;
    }
    else {
        out("main", "debug", format!("No valid nodes where found"));
    }

    Ok(())
}