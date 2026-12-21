mod api;
mod config;
mod engine;
mod layout;
mod model;
mod oauth;
mod prompts;
mod schedule;
mod store;
mod t3;
mod ui;

use std::{path::PathBuf, sync::Arc};

use anyhow::Result;
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

use crate::{
    config::Config,
    engine::Engine,
    oauth::OAuth,
    store::Store,
    t3::mcp::{Credential, McpClient},
};

#[derive(Parser)]
#[command(
    version,
    about = "Guardrailed agent-loop orchestration sidecar for t3code"
)]
struct Cli {
    /// Path to a TOML config file.
    #[arg(short, long, env = "T3LOOP_CONFIG", global = true)]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the HTTP server and the loop engine (default).
    Serve,
    /// Validate a project's `.t3loop/` layout and print its progress.
    Validate {
        /// Project root containing the layout directory.
        #[arg(default_value = ".")]
        project: PathBuf,
    },
}

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("t3loop=info")),
        )
        .init();

    let cli = Cli::parse();
    let cfg = Arc::new(Config::load(cli.config.as_deref())?);

    match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => serve(cfg).await,
        Command::Validate { project } => {
            let v = layout::validate(&project, &cfg.layout_dir);
            println!("{}", serde_json::to_string_pretty(&v)?);
            if matches!(v, layout::Validation::Valid { .. }) {
                Ok(())
            } else {
                std::process::exit(1)
            }
        }
    }
}

async fn serve(cfg: Arc<Config>) -> Result<()> {
    let store = Store::open(&cfg.database)?;
    let token = match cfg.t3.token.clone() {
        Some(t) => Some(t),
        None => store.kv_get(oauth::TOKEN_KEY)?,
    };
    if token.is_none() {
        tracing::warn!(
            "no t3code credential: set T3LOOP_T3_TOKEN or open {}/oauth/start in a browser",
            cfg.browser_url()
        );
    }
    let credential = Credential::new(token);
    let t3 = Arc::new(McpClient::new(&cfg.t3.url, credential.clone())?);
    let engine = Arc::new(Engine::new(store.clone(), t3, cfg.clone()));
    let oauth = Arc::new(OAuth::new(cfg.clone(), store, credential.clone()));

    tokio::spawn(engine.clone().run());

    let app = api::router(api::AppState {
        engine,
        oauth,
        credential,
    });
    let listener = tokio::net::TcpListener::bind(cfg.listen).await?;
    tracing::info!(listen = %cfg.listen, public_url = %cfg.public_url, t3 = %cfg.t3.url, "t3loop listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
