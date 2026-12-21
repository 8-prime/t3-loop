//! Everything t3loop needs from t3code, behind a trait so the engine can be tested
//! against a fake.

pub mod mcp;

use anyhow::Result;
use async_trait::async_trait;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Clone, Serialize)]
pub struct Project {
    pub id: String,
    pub title: String,
    pub workspace_root: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct ThreadInfo {
    pub id: String,
    /// t3code run status: idle, preparing, queued, starting, running, waiting,
    /// completed, interrupted, failed, cancelled, rolled_back.
    pub status: String,
    pub settled: bool,
    pub archived: bool,
    pub link: Option<String>,
    /// Timeline items in the thread (messages, tool calls…). The only size signal
    /// t3code exposes; used as a proxy for how much context the agent carries.
    pub item_count: Option<u32>,
}

impl ThreadInfo {
    /// True while the agent is still mid-turn. A report is only acted on once the
    /// turn has ended, so settling never races the agent's final message.
    pub fn is_busy(&self) -> bool {
        matches!(
            self.status.as_str(),
            "preparing" | "queued" | "starting" | "running" | "waiting"
        )
    }
}

#[derive(Debug, Clone)]
pub struct LaunchRequest {
    pub project_id: String,
    pub title: String,
    pub message: String,
    /// Idempotency key: retrying with the same id never creates a second thread.
    pub client_request_id: String,
    pub model_selection: Option<Value>,
    pub runtime_mode: Option<String>,
}

#[derive(Debug, Clone, Copy)]
pub enum OrganizeAction {
    Settle,
    Unsettle,
}

impl OrganizeAction {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Settle => "settle",
            Self::Unsettle => "unsettle",
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum T3Error {
    #[error("t3code rejected the credential (configure t3.token or visit /oauth/start)")]
    Unauthorized,
    #[error("no t3code credential configured (set t3.token or visit /oauth/start)")]
    NoCredential,
}

#[async_trait]
pub trait T3: Send + Sync {
    async fn project(&self, project_id: &str) -> Result<Project>;
    async fn projects(&self) -> Result<Vec<Project>>;
    async fn launch_thread(&self, req: LaunchRequest) -> Result<String>;
    /// `Ok(None)` when the thread does not exist (anymore).
    async fn thread(&self, thread_id: &str) -> Result<Option<ThreadInfo>>;
    async fn organize(&self, thread_id: &str, action: OrganizeAction) -> Result<()>;
    async fn send_message(&self, thread_id: &str, message: &str) -> Result<()>;
}

#[cfg(test)]
pub mod fake {
    //! In-memory t3code used by engine and API tests.

    use std::{collections::HashMap, sync::Mutex};

    use super::*;

    #[derive(Debug, Clone)]
    pub struct FakeThread {
        pub info: ThreadInfo,
        pub messages: Vec<String>,
    }

    #[derive(Default)]
    pub struct FakeT3 {
        pub threads: Mutex<HashMap<String, FakeThread>>,
        pub by_request: Mutex<HashMap<String, String>>,
        pub projects: Mutex<HashMap<String, Project>>,
    }

    impl FakeT3 {
        pub fn with_project(id: &str, root: &str) -> Self {
            let f = Self::default();
            f.projects.lock().unwrap().insert(
                id.into(),
                Project {
                    id: id.into(),
                    title: id.into(),
                    workspace_root: root.into(),
                },
            );
            f
        }

        pub fn set(&self, id: &str, f: impl FnOnce(&mut FakeThread)) {
            f(self.threads.lock().unwrap().get_mut(id).expect("thread"));
        }

        pub fn get(&self, id: &str) -> FakeThread {
            self.threads
                .lock()
                .unwrap()
                .get(id)
                .cloned()
                .expect("thread")
        }

        pub fn count(&self) -> usize {
            self.threads.lock().unwrap().len()
        }
    }

    #[async_trait]
    impl T3 for FakeT3 {
        async fn project(&self, project_id: &str) -> Result<Project> {
            self.projects
                .lock()
                .unwrap()
                .get(project_id)
                .cloned()
                .ok_or_else(|| anyhow::anyhow!("project {project_id} not found"))
        }

        async fn projects(&self) -> Result<Vec<Project>> {
            Ok(self.projects.lock().unwrap().values().cloned().collect())
        }

        async fn launch_thread(&self, req: LaunchRequest) -> Result<String> {
            if let Some(id) = self.by_request.lock().unwrap().get(&req.client_request_id) {
                return Ok(id.clone());
            }
            let id = format!("thread-{}", self.by_request.lock().unwrap().len() + 1);
            self.threads.lock().unwrap().insert(
                id.clone(),
                FakeThread {
                    info: ThreadInfo {
                        id: id.clone(),
                        status: "running".into(),
                        settled: false,
                        archived: false,
                        link: None,
                        item_count: Some(1),
                    },
                    messages: vec![req.message],
                },
            );
            self.by_request
                .lock()
                .unwrap()
                .insert(req.client_request_id, id.clone());
            Ok(id)
        }

        async fn thread(&self, thread_id: &str) -> Result<Option<ThreadInfo>> {
            Ok(self
                .threads
                .lock()
                .unwrap()
                .get(thread_id)
                .map(|t| t.info.clone()))
        }

        async fn organize(&self, thread_id: &str, action: OrganizeAction) -> Result<()> {
            self.set(thread_id, |t| {
                t.info.settled = matches!(action, OrganizeAction::Settle)
            });
            Ok(())
        }

        async fn send_message(&self, thread_id: &str, message: &str) -> Result<()> {
            self.set(thread_id, |t| {
                t.messages.push(message.into());
                t.info.status = "running".into();
            });
            Ok(())
        }
    }
}
