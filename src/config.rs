use std::{
    net::SocketAddr,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::Deserialize;

/// Runtime configuration. Loaded from an optional TOML file; selected values can be
/// overridden through environment variables (see `main.rs`).
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// Address the HTTP server binds to.
    pub listen: SocketAddr,
    /// Base URL under which *agents running inside t3code* reach t3loop.
    /// Used to build the report callback URL handed to iteration threads.
    pub public_url: String,
    /// Base URL under which the *user's browser* reaches t3loop (OAuth callback).
    /// Defaults to `public_url`.
    pub browser_url: Option<String>,
    /// SQLite database file.
    pub database: PathBuf,
    /// How often the engine reconciles loops against t3code.
    pub poll_interval_secs: u64,
    /// Bearer token required for the management API (`/v1/loops…`). `None` disables
    /// the check, which is only sensible on a private network.
    pub api_token: Option<String>,
    /// Directory (relative to the project root) holding the loop state files.
    pub layout_dir: String,
    pub t3: T3Config,
    /// Rewrites t3code workspace paths into paths visible to this process, e.g. when
    /// the sidecar mounts the workspace volume somewhere else.
    pub path_map: Vec<PathMapping>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct T3Config {
    /// Base URL of the t3code server as reachable from t3loop.
    pub url: String,
    /// Base URL of the t3code server as reachable from the user's browser
    /// (OAuth authorize page). Defaults to `url`.
    pub browser_url: Option<String>,
    /// Static MCP bearer credential. If unset, use the OAuth flow at `/oauth/start`.
    pub token: Option<String>,
    /// Link template for opening a thread in the t3code web UI, used by the
    /// dashboard. Placeholders: `{thread_id}`, `{project_id}`, `{base}`.
    pub thread_url: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PathMapping {
    pub from: PathBuf,
    pub to: PathBuf,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            listen: "0.0.0.0:7373".parse().expect("valid default address"),
            public_url: "http://127.0.0.1:7373".into(),
            browser_url: None,
            database: PathBuf::from("data/t3loop.sqlite"),
            poll_interval_secs: 10,
            api_token: None,
            layout_dir: ".t3loop".into(),
            t3: T3Config::default(),
            path_map: Vec::new(),
        }
    }
}

impl Default for T3Config {
    fn default() -> Self {
        Self {
            url: "http://127.0.0.1:3773".into(),
            browser_url: None,
            token: None,
            thread_url: None,
        }
    }
}

impl Config {
    pub fn load(path: Option<&Path>) -> Result<Self> {
        let mut cfg = match path {
            Some(p) => {
                let raw = std::fs::read_to_string(p)
                    .with_context(|| format!("reading config {}", p.display()))?;
                toml::from_str(&raw).with_context(|| format!("parsing config {}", p.display()))?
            }
            None => Config::default(),
        };
        cfg.apply_env();
        cfg.normalize();
        Ok(cfg)
    }

    fn apply_env(&mut self) {
        let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        if let Some(v) = var("T3LOOP_LISTEN").and_then(|v| v.parse().ok()) {
            self.listen = v;
        }
        if let Some(v) = var("T3LOOP_PUBLIC_URL") {
            self.public_url = v;
        }
        if let Some(v) = var("T3LOOP_BROWSER_URL") {
            self.browser_url = Some(v);
        }
        if let Some(v) = var("T3LOOP_DATABASE") {
            self.database = v.into();
        }
        if let Some(v) = var("T3LOOP_API_TOKEN") {
            self.api_token = Some(v);
        }
        if let Some(v) = var("T3LOOP_T3_URL") {
            self.t3.url = v;
        }
        if let Some(v) = var("T3LOOP_T3_BROWSER_URL") {
            self.t3.browser_url = Some(v);
        }
        if let Some(v) = var("T3LOOP_T3_TOKEN") {
            self.t3.token = Some(v);
        }
        if let Some(v) = var("T3LOOP_T3_THREAD_URL") {
            self.t3.thread_url = Some(v);
        }
    }

    fn normalize(&mut self) {
        trim_slash(&mut self.public_url);
        trim_slash(&mut self.t3.url);
        if let Some(u) = self.browser_url.as_mut() {
            trim_slash(u);
        }
        if let Some(u) = self.t3.browser_url.as_mut() {
            trim_slash(u);
        }
        self.poll_interval_secs = self.poll_interval_secs.max(1);
    }

    pub fn browser_url(&self) -> &str {
        self.browser_url.as_deref().unwrap_or(&self.public_url)
    }

    pub fn t3_browser_url(&self) -> &str {
        self.t3.browser_url.as_deref().unwrap_or(&self.t3.url)
    }

    pub fn report_url(&self) -> String {
        format!("{}/v1/report", self.public_url)
    }

    /// Map a t3code workspace path into a path readable by this process.
    pub fn local_path(&self, workspace_root: &Path) -> PathBuf {
        for m in &self.path_map {
            if let Ok(rest) = workspace_root.strip_prefix(&m.from) {
                return m.to.join(rest);
            }
        }
        workspace_root.to_path_buf()
    }
}

fn trim_slash(s: &mut String) {
    while s.ends_with('/') {
        s.pop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn path_mapping_rewrites_prefix() {
        let cfg = Config {
            path_map: vec![PathMapping {
                from: "/workspace".into(),
                to: "/mnt/ws".into(),
            }],
            ..Config::default()
        };
        assert_eq!(
            cfg.local_path(Path::new("/workspace/app")),
            PathBuf::from("/mnt/ws/app")
        );
        assert_eq!(
            cfg.local_path(Path::new("/other/app")),
            PathBuf::from("/other/app")
        );
    }

    #[test]
    fn parses_toml() {
        let cfg: Config = toml::from_str(
            r#"
            public_url = "http://t3loop:7373/"
            [t3]
            url = "http://t3code:3773"
            [[path_map]]
            from = "/workspace"
            to = "/data/workspace"
            "#,
        )
        .unwrap();
        assert_eq!(cfg.t3.url, "http://t3code:3773");
        assert_eq!(cfg.path_map.len(), 1);
    }
}
