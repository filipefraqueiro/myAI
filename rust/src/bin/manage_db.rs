use clap::{Parser, Subcommand};
use rusqlite::Connection;
use zeroize::Zeroizing;

// mine
use myai::db::{self, Res};

#[derive(Parser)]
#[command(name = "myai", version, about = "Manage users, API keys and agent access")]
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

fn prompt_new_password() -> Res<Zeroizing<String>> {
    let pw = Zeroizing::new(rpassword::prompt_password("Password: ")?);
    let confirm = Zeroizing::new(rpassword::prompt_password("Confirm password: ")?);
    if *pw != *confirm {
        return Err("passwords do not match".into());
    }
    if !(8..=128).contains(&pw.len()) {
        return Err("password must be 8-128 bytes".into());
    }
    Ok(pw)
}

fn user_id(conn: &Connection, email: &str) -> Res<i64> {
    db::user_id_by_email(conn, email)?.ok_or_else(|| format!("no such user: {email}").into())
}

fn run() -> Res<()> {
    let cli = Cli::parse();
    let conn = Connection::open(&cli.db)?;
    db::init_tables(&conn)?;

    match cli.command {
        Command::User { action: UserCmd::Create { email } } => {
            let pw = prompt_new_password()?;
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
    }
    Ok(())
}

fn main() {
    if let Err(e) = run() {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}