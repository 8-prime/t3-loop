use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::schedule::Schedule;

/// Lifecycle of a loop.
///
/// ```text
/// setting_up ──(setup thread settled + layout valid)──▶ running ⇄ paused
///                                                          │
///                                       complete reported  ├──▶ completed
///                                  guardrail / user stop   └──▶ halted ──(resume)──▶ running
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LoopState {
    SettingUp,
    Running,
    Paused,
    Completed,
    Halted,
}

impl LoopState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SettingUp => "setting_up",
            Self::Running => "running",
            Self::Paused => "paused",
            Self::Completed => "completed",
            Self::Halted => "halted",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "setting_up" => Self::SettingUp,
            "running" => Self::Running,
            "paused" => Self::Paused,
            "completed" => Self::Completed,
            "halted" => Self::Halted,
            _ => return None,
        })
    }
}

/// Configurable limits that keep a loop from running away.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Guardrails {
    /// Halt after this many finished iterations.
    pub max_iterations: Option<u32>,
    /// Halt after this many failed or abandoned iterations in a row.
    pub max_consecutive_failures: Option<u32>,
    /// Halt once this instant has passed.
    pub deadline: Option<DateTime<Utc>>,
    /// Minimum pause between the end of one iteration and the start of the next.
    pub cooldown_secs: u64,
    /// Throttle: at most this many iterations may start in any rolling 24h window.
    /// Unlike the other limits this waits instead of halting.
    pub max_iterations_per_day: Option<u32>,
    /// Treat a thread the user settled without a report as `failed` instead of
    /// `continue`.
    pub manual_settle_counts_as_failure: bool,
    /// Only start iterations inside these local-time windows (e.g. nightly).
    pub schedule: Option<Schedule>,
    /// Run up to this many iterations in one thread before starting a fresh one.
    /// The next iteration reuses the thread (and its loaded context) when the agent
    /// reports `continue` and no thread limit is reached. `None` or `1` means a
    /// fresh thread per iteration.
    pub max_iterations_per_thread: Option<u32>,
    /// Start a fresh thread once the current one has this many timeline items.
    /// Item count is the size proxy t3code exposes; one item is roughly one tool
    /// call or message, about 2k tokens of context on average.
    pub max_thread_items: Option<u32>,
}

impl Guardrails {
    pub fn validate(&self) -> anyhow::Result<()> {
        if let Some(s) = &self.schedule {
            s.validate()?;
        }
        Ok(())
    }
}

impl Default for Guardrails {
    fn default() -> Self {
        Self {
            max_iterations: None,
            max_consecutive_failures: Some(3),
            deadline: None,
            cooldown_secs: 0,
            max_iterations_per_day: None,
            manual_settle_counts_as_failure: false,
            schedule: None,
            max_iterations_per_thread: Some(3),
            max_thread_items: Some(45),
        }
    }
}

/// Options forwarded to t3code when launching threads.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ThreadOptions {
    /// Passed through as `modelSelection`, e.g. `{"model": "claude-opus-5-5"}`.
    pub model_selection: Option<Value>,
    /// `approval-required` | `auto-accept-edits` | `auto` | `full-access`.
    pub runtime_mode: Option<String>,
    /// Overrides for the setup thread only; falls back to the fields above.
    pub setup_model_selection: Option<Value>,
    pub setup_runtime_mode: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Loop {
    pub id: String,
    pub name: String,
    pub project_id: String,
    pub brief: String,
    pub workspace_root: String,
    pub state: LoopState,
    /// Human-readable explanation of the current state (why halted, validation errors…).
    pub state_reason: Option<String>,
    pub setup_thread_id: Option<String>,
    /// Bumped whenever a new setup thread is needed; part of its idempotency key.
    #[serde(skip)]
    pub setup_attempt: u32,
    pub guardrails: Guardrails,
    pub thread_options: ThreadOptions,
    pub consecutive_failures: u32,
    /// Last reconciliation error talking to t3code, cleared on success.
    pub last_error: Option<String>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    pub started_at: Option<DateTime<Utc>>,
    /// Thread of the last finished iteration, kept unsettled so the next iteration
    /// can continue in it. Cleared once the thread is settled or reused.
    pub reuse_thread_id: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IterationState {
    /// Row exists, thread launch not yet confirmed by t3code.
    Launching,
    /// Thread is live; waiting for the agent's report.
    Active,
    /// Agent reported; waiting for its turn to end so the thread can be settled.
    Reported,
    /// Thread settled and outcome applied to the loop.
    Finished,
}

impl IterationState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Launching => "launching",
            Self::Active => "active",
            Self::Reported => "reported",
            Self::Finished => "finished",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "launching" => Self::Launching,
            "active" => Self::Active,
            "reported" => Self::Reported,
            "finished" => Self::Finished,
            _ => return None,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// Reported by the agent: progress made, more to do.
    Continue,
    /// Reported by the agent: definition of done met.
    Complete,
    /// Reported by the agent: no progress possible.
    Failed,
    /// No report; the user settled the thread themselves.
    ManuallySettled,
    /// No report; the thread disappeared or was archived.
    Abandoned,
}

impl Outcome {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Continue => "continue",
            Self::Complete => "complete",
            Self::Failed => "failed",
            Self::ManuallySettled => "manually_settled",
            Self::Abandoned => "abandoned",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "continue" => Self::Continue,
            "complete" => Self::Complete,
            "failed" => Self::Failed,
            "manually_settled" => Self::ManuallySettled,
            "abandoned" => Self::Abandoned,
            _ => return None,
        })
    }

    /// Outcomes an agent may report through the callback.
    pub fn is_reportable(self) -> bool {
        matches!(self, Self::Continue | Self::Complete | Self::Failed)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Iteration {
    pub id: String,
    pub loop_id: String,
    pub number: u32,
    pub thread_id: Option<String>,
    #[serde(skip)]
    pub token: String,
    pub state: IterationState,
    pub outcome: Option<Outcome>,
    pub summary: Option<String>,
    /// The agent asked for the next iteration to start in a fresh thread.
    pub fresh_thread: bool,
    /// Why t3loop kept this thread or chose a fresh one for the next iteration.
    pub thread_decision: Option<String>,
    pub created_at: DateTime<Utc>,
    pub reported_at: Option<DateTime<Utc>>,
    pub finished_at: Option<DateTime<Utc>>,
}
