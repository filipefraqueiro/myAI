use std::{
    collections::HashMap,
    sync::Arc,
    env,
};
use tokio::sync::mpsc;
use tokio_cron_scheduler::{
    JobScheduler,
    Job
};
use anyhow::Result;
use serde_json::{json, Value};

// mine
use md_requests::md_requests::{
    EndpointDetails,
    make_request,
};
// mine local
use crate::utils::{
    save_message,
    load_messages,
    get_node_details,
    save_debug,
    llm_call,
    load_remote,
    out,
    read_last_usage,
};
use crate::structs::{
    Node,
    Message,
    NodeMessage,
};
use crate::secure::check_for_secrets;
use crate::local_llm::{
    LlmState,
    local_llm_call,
};

pub async fn run_node_loop(node_name: &str, mut envs: Arc<HashMap<String, String>>, mut rx: mpsc::Receiver<NodeMessage>, out_tx:mpsc::Sender<String>, llm: LlmState) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut node_details: Node = match get_node_details(&node_name).await {
        Ok(details) => details,
        Err(e) => {
            out(node_name, "Error", format!("run_node_loop on get_node_details: {e}"));
            return Ok(());
        }
    };
    
    // initialize messages vec
    let mut messages: Vec<Message> = Vec::new();
    
    // insert initial prompts
    if let Some(prompts) = node_details.parsed_prompts.clone() {
        messages.extend(prompts);
    }

    let previous_messages = load_messages(node_name).await.unwrap_or_else(|e| {
        out(node_name, "Error", format!("Failed to load messages for '{node_name}': {e}"));
        Vec::new()
    });

    messages.extend(previous_messages);
    
    let mut message: Message;
    let mut debug: bool = false;
    // check if the model is from remote provider or local
    let mut remote = load_remote(&node_details)?;
    let mut is_active = false;

    // start the node schedules
    let _sched = match run_node_schedules(node_name, node_details.clone(), envs.clone(), out_tx.clone(), llm.clone(), debug, remote.clone()).await {
        Ok(s) => s,
        Err(e) => { eprintln!("schedules failed: {e}"); return Ok(()); }
    };

    // run node forever
    while let Some(msg) = rx.recv().await {
        let local = matches!(msg, NodeMessage::Input(_, _));

        match msg {
            NodeMessage::Focus => {
                is_active = true;
                // println!("[+] Focus switched to {}", node_name);
            }
            NodeMessage::Unfocus => {
                is_active = false;
            }
            NodeMessage::Shutdown => {
                out(node_name, "debug", "Running cleanup tasks...");
                tokio::time::sleep(tokio::time::Duration::from_millis(50)).await;
                out(node_name, "debug", "Terminated");
                break; // Exit task loop
            }
            NodeMessage::ViewNode => {
                out(node_name, "debug", serde_json::to_string_pretty(&node_details)?);
            }
            NodeMessage::ViewNodeProvider => {
                match &remote {
                    Some((run_model, _list_models)) => {
                        out(node_name, "debug", serde_json::to_string_pretty(&run_model)?);
                    }
                    None => {
                        out(node_name, "debug", "This is a local node");
                    }
                }
            }
            NodeMessage::ListProviderModels => {
                match &remote {
                    Some((_run_model, list_models)) => {
                        match &list_models {
                            Some(lm) => {
                                match make_request(lm.clone(), Some(5), &envs, None, Some(false)).await {
                                    Ok(json) => out(node_name, "debug", serde_json::to_string_pretty(&json)?),
                                    Err(e) => out(node_name, "error", e.to_string()),
                                }
                            }
                            None => {
                                out(node_name, "debug", format!("Provider '{node_name}' does not support list_models."));
                            }
                        }
                    }
                    None => {
                        out(node_name, "debug", "This is a local node");
                    }
                }
            }
            NodeMessage::DebugOn => {
                debug = true;
            }
            NodeMessage::DebugOff => {
                debug = false;
            }
            NodeMessage::ClearMessages => {
                messages = Vec::new();
            }
            NodeMessage::Reload => {
                // read .env
                dotenvy::dotenv().map_err(|e| e.to_string())?;
                envs = Arc::new(env::vars().collect::<HashMap<String, String>>());

                // node_details = get_node_details(&node_name).map_err(|e| e.to_string())?;
                node_details = match get_node_details(&node_name).await {
                    Ok(details) => details,
                    Err(e) => {
                        out(node_name, "Error", format!("{e}"));
                        return Ok(());
                    }
                };
                
                remote = load_remote(&node_details)?;

                messages = load_messages(node_name).await.unwrap_or_else(|e| {
                    out(node_name, "debug", format!("Failed to load messages: {e}"));
                    Vec::new()
                });
            }
            NodeMessage::ShowUsage => {
                if let Some(u) = read_last_usage(&node_name).await? {
                    let remaining = u["limits"]["x-ratelimit-remaining-tokens"].as_str().unwrap_or("?");
                    let total = u["tokens"]["total_tokens"].as_u64();
                    out(node_name, "debug", format!("remaining tokens: {remaining}, last request: {}", total.map_or("?".to_string(), |t| t.to_string())));
                }
            }
            NodeMessage::Input(input, attachments) | NodeMessage::RemoteInput(input, attachments) => {
                let attachments = attachments.unwrap_or_default();

                match check_for_secrets(input.clone(), envs.clone()) {
                    Ok(secure_input) => {
                        let mut content: Vec<Value> = vec![json!({"type": "text", "text": secure_input})];

                        for a in attachments.iter().filter(|a| a.is_image) {
                            if let Some(b64) = &a.base64_data {
                                content.push(json!({
                                    "type": "image_url",
                                    "image_url": { "url": format!("data:{};base64,{}", a.mime_type, b64) }
                                }));
                            }
                        }

                        // create message struct
                        message = Message {
                            role: String::from("user"),
                            content: serde_json::Value::Array(content),
                            tool_call_id: None,
                            name: None,
                            tool_calls: None
                        };

                        // save message
                        let _ = save_message(&message, node_name).await;
                        let json_str = serde_json::to_string_pretty(&message).map_err(|e| e.to_string())?;
                        let _ = save_debug(&json_str, node_name).await;
                        
                        // add message to the messages Vec
                        messages.push(message);

                        // make the llm call
                        let result: Result<String, String> = match &remote {
                            Some((run_model, _)) => llm_call(run_model.clone(), envs.clone(), debug, node_name, &node_details, &mut messages, &out_tx, local)
                                .await
                                .map_err(|e| e.to_string()),
                            None => local_llm_call(llm.clone(), envs.clone(), debug, node_name, &node_details, &mut messages, &out_tx)
                                .await
                                .map_err(|e| format!("{e:#}")),
                        };

                        if let Err(e) = result {
                            out(node_name, "Error", e.clone());
                            let _ = out_tx.send(format!("Error: {e}")).await;
                        }
                    }
                    Err(e) => {
                        out(node_name, "error", e.to_string());
                    }
                }
            }
        }
    }

    Ok(())
}

async fn run_node_schedules(node_name: &str, node_details: Node, envs: Arc<HashMap<String, String>>, out_tx:mpsc::Sender<String>, llm: LlmState, debug: bool, remote: Option<(EndpointDetails, Option<EndpointDetails>)>) -> Result<JobScheduler, Box<dyn std::error::Error + Send + Sync>> {
    let mut sched = JobScheduler::new().await.map_err(|e| e.to_string())?;

    if let Some(schedules) = node_details.schedules.clone() {
        for schedule in schedules {
            if schedule.prompt.trim().is_empty() || schedule.interval.trim().is_empty() {
                continue;
            }

            let envs = Arc::clone(&envs);
            let llm = llm.clone();
            let node_name = node_name.to_string();
            let node_details = node_details.clone();
            let run_model = remote.as_ref().map(|(r, _)| r.clone());
            let prompt = schedule.prompt.clone();
            let out_tx = out_tx.clone();

            let job = Job::new_async(schedule.interval.as_str(), move |_uuid, _l| {
                let envs = Arc::clone(&envs);
                let llm = llm.clone();
                let node_name = node_name.clone();
                let node_details = node_details.clone();
                let run_model = run_model.clone();
                let prompt = prompt.clone();
                let out_tx = out_tx.clone();

                Box::pin(async move {
                    let mut schedule_messages = vec![Message {
                        role: "user".into(),
                        content: serde_json::Value::String(prompt),
                        tool_call_id: None,
                        name: None,
                        tool_calls: None,
                    }];

                    // Call async llm_call with owned references
                    let res: Result<(), String> = match run_model {
                        Some(run_model) => {
                            llm_call(run_model, envs, debug, &node_name, &node_details, &mut schedule_messages, &out_tx, true)
                                .await
                                .map(|_| ())
                                .map_err(|e| format!("{e:?}"))
                        }
                        None => {
                            local_llm_call(llm, envs, debug, &node_name, &node_details, &mut schedule_messages, &out_tx)
                                .await
                                .map(|_| ())
                                .map_err(|e| format!("{e:#}"))
                        }
                    };

                    if let Err(e) = res {
                        out(&node_name, "error", e.to_string());
                    }
                })
            })
            .map_err(|e| format!("bad cron '{}': {e}", schedule.interval))?;

            sched.add(job).await.map_err(|e| e.to_string())?;   // <-- the missing step
        }
    }

    sched.start().await.map_err(|e| e.to_string())?;             // once, after the loop

    Ok(sched)
}