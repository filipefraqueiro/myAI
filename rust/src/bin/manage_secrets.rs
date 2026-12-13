use std::io::{self, Read, Write};
use clap::{Parser, Subcommand};
use rusqlite::Connection;
use zeroize::Zeroizing;

// mine
use myai::vault::{self, Vault};
use myai::db::{self, Res};

#[derive(Parser)]
#[command(name = "myai", version, about = "Manage users, API keys, agent access and secrets")]
struct Cli {
    /// Path to the SQLite database
    #[arg(long, env = "MYAI_DB", default_value = "app.db", global = true)]
    db: String,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Manage users
    User {
        #[command(subcommand)]
        action: UserCmd,
    },
    /// Manage API keys
    ApiKey {
        #[command(subcommand)]
        action: ApiKeyCmd,
    },
    /// Manage agents
    Agent {
        #[command(subcommand)]
        action: AgentCmd,
    },
    /// Manage user <-> agent access
    Iam {
        #[command(subcommand)]
        action: IamCmd,
    },
    /// Manage encrypted secrets (asks for the master password)
    Secret {
        #[command(subcommand)]
        action: SecretCmd,
    },
}

#[derive(Subcommand)]
enum UserCmd {
    /// Create a user (password is prompted)
    Create { email: String },
}

#[derive(Subcommand)]
enum ApiKeyCmd {
    /// Create an API key for a user; the key is printed once
    Create { email: String, name: String },
}

#[derive(Subcommand)]
enum AgentCmd {
    /// Create an agent
    Create { name: String },
}

#[derive(Subcommand)]
enum IamCmd {
    /// Give a user access to an agent
    Grant { email: String, agent: String },
}

#[derive(Subcommand)]
enum SecretCmd {
    /// Add a secret (value is prompted, or read from stdin with --stdin)
    Add {
        name: String,
        #[arg(long)]
        url: String,
        /// Read the secret from stdin instead of prompting
        #[arg(long)]
        stdin: bool,
    },
    /// Print a secret to stdout (its URL goes to stderr)
    Get { name: String },
    /// List secret names and URLs
    List,
    /// Change a secret's value and/or URL
    Update {
        name: String,
        /// New URL
        #[arg(long)]
        url: Option<String>,
        /// Prompt for a new secret value
        #[arg(long)]
        secret: bool,
        /// Read the new secret value from stdin (implies --secret)
        #[arg(long)]
        stdin: bool,
    },
    /// Delete a secret
    Delete {
        name: String,
        /// Skip the confirmation prompt
        #[arg(short, long)]
        yes: bool,
    },
}

// ---------- input helpers ----------

fn prompt_new_password(label: &str) -> Res<Zeroizing<String>> {
    let pw = Zeroizing::new(rpassword::prompt_password(format!("{label}: "))?);
    let confirm = Zeroizing::new(rpassword::prompt_password(format!("Confirm {label}: "))?);
    if *pw != *confirm {
        return Err("passwords do not match".into());
    }
    if !(8..=128).contains(&pw.len()) {
        return Err("password must be 8-128 bytes".into());
    }
    Ok(pw)
}

/// Secret value: hidden prompt, or stdin for scripting (`echo ... | myai secret add ... --stdin`).
fn read_secret_value(from_stdin: bool) -> Res<Zeroizing<String>> {
    let value = if from_stdin {
        let mut buf = Zeroizing::new(String::new());
        io::stdin().read_to_string(&mut *buf)?;
        let len = buf.trim_end_matches(['\n', '\r']).len();
        buf.truncate(len);
        buf
    } else {
        Zeroizing::new(rpassword::prompt_password("Secret: ")?)
    };
    if value.is_empty() {
        return Err("secret must not be empty".into());
    }
    Ok(value)
}

fn confirm(question: &str) -> Res<bool> {
    eprint!("{question} [y/N]: ");
    io::stderr().flush()?;
    let mut line = String::new();
    io::stdin().read_line(&mut line)?;
    Ok(matches!(line.trim().to_lowercase().as_str(), "y" | "yes"))
}

fn user_id(conn: &Connection, email: &str) -> Res<i64> {
    db::user_id_by_email(conn, email)?.ok_or_else(|| format!("no such user: {email}").into())
}

/// Master password is asked once per run; the derived key lives only in memory.
fn unlock_vault(conn: &Connection) -> Res<Vault> {
    vault::init_tables(conn)?;
    let first_run = !vault::is_initialized(conn)?;
    let pw = if first_run {
        eprintln!("No vault yet: choose a master password. If you lose it, the secrets are unrecoverable.");
        prompt_new_password("Master password")?
    } else {
        Zeroizing::new(rpassword::prompt_password("Master password: ")?)
    };
    Vault::unlock(conn, &pw)
}

// ---------- commands ----------

fn run_secret(conn: &Connection, action: SecretCmd) -> Res<()> {
    let vault = unlock_vault(conn)?;

    match action {
        SecretCmd::Add { name, url, stdin } => {
            let value = read_secret_value(stdin)?;
            vault.add_secret(conn, &name, &value, &url)?;
            println!("added secret {name}");
        }
        SecretCmd::Get { name } => match vault.get_secret(conn, &name)? {
            Some((url, secret)) => {
                eprintln!("url: {url}");
                println!("{}", *secret);
            }
            None => return Err(format!("no such secret: {name}").into()),
        },
        SecretCmd::List => {
            for (name, url) in vault.list_secrets(conn)? {
                println!("{name}\t{url}");
            }
        }
        SecretCmd::Update { name, url, secret, stdin } => {
            let change_secret = secret || stdin;
            if url.is_none() && !change_secret {
                return Err("nothing to update: pass --url and/or --secret".into());
            }
            if change_secret {
                let value = read_secret_value(stdin)?;
                if !vault.update_secret(conn, &name, &value)? {
                    return Err(format!("no such secret: {name}").into());
                }
            }
            if let Some(url) = url {
                if !vault.update_url(conn, &name, &url)? {
                    return Err(format!("no such secret: {name}").into());
                }
            }
            println!("updated secret {name}");
        }
        SecretCmd::Delete { name, yes } => {
            if !yes && !confirm(&format!("Delete secret '{name}'?"))? {
                eprintln!("aborted");
                return Ok(());
            }
            if !vault.delete_secret(conn, &name)? {
                return Err(format!("no such secret: {name}").into());
            }
            println!("deleted secret {name}");
        }
    }
    Ok(())
}

fn run() -> Res<()> {
    let cli = Cli::parse();
    let conn = Connection::open(&cli.db)?;
    db::init_tables(&conn)?;

    match cli.command {
        Command::User { action: UserCmd::Create { email } } => {
            let pw = prompt_new_password("Password")?;
            let id = db::create_user(&conn, &email, &pw)?;
            println!("created user {email} (id {id})");
        }
        Command::ApiKey { action: ApiKeyCmd::Create { email, name } } => {
            let uid = user_id(&conn, &email)?;
            let key = db::create_api_key(&conn, uid, &name)?;
            eprintln!("API key '{name}' for {email} (shown once, store it now):");
            println!("{key}");
        }
        Command::Agent { action: AgentCmd::Create { name } } => {
            db::create_agent(&conn, &name)?;
            println!("created agent {name}");
        }
        Command::Iam { action: IamCmd::Grant { email, agent } } => {
            let uid = user_id(&conn, &email)?;
            db::grant_access(&conn, uid, &agent)?;
            println!("{email} now has access to {agent}");
        }
        Command::Secret { action } => run_secret(&conn, action)?,
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}