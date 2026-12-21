//! The reconciler. On every tick it compares each loop's recorded state with what
//! t3code reports and advances the state machine by at most one step per loop.
//!
//! Invariant: a loop has at most one unfinished iteration. The next iteration is
//! only launched after the previous one is finished (reported + settled, or settled
//! by the user), which is what makes "ask the user in chat" a natural pause.

use std::{path::Path, sync::Arc, time::Duration};

use anyhow::{Context, Result, anyhow};
use chrono::Utc;
use serde::Deserialize;
use tokio::sync::Notify;
use uuid::Uuid;

use crate::{
    config::Config,
    layout::{self, Validation},
    model::{Guardrails, Iteration, IterationState, Loop, LoopState, Outcome, ThreadOptions},
    prompts,
    store::Store,
    t3::{LaunchRequest, OrganizeAction, T3, ThreadInfo},
};

enum Blocked {
    Halt(String),
    Wait(String),
}

pub struct Engine {
    pub store: Store,
    pub t3: Arc<dyn T3>,
    pub cfg: Arc<Config>,
    wake: Notify,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewLoop {
    pub name: String,
    pub project_id: String,
    #[serde(default)]
    pub brief: String,
    #[serde(default)]
    pub guardrails: Guardrails,
    #[serde(default)]
    pub thread_options: ThreadOptions,
    /// Skip the setup agent because `.t3loop/` already exists in the project.
    #[serde(default)]
    pub skip_setup: bool,
}

/// Editable loop fields. Omitted fields stay unchanged.
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LoopPatch {
    pub name: Option<String>,
    pub brief: Option<String>,
    pub thread_options: Option<ThreadOptions>,
}

#[derive(Debug, thiserror::Error)]
pub enum ReportError {
    #[error("unknown report token")]
    UnknownToken,
    #[error("outcome `{0}` cannot be reported by an agent")]
    NotReportable(&'static str),
    #[error("iteration already reported with outcome `{0}`")]
    AlreadyReported(&'static str),
    #[error(transparent)]
    Internal(#[from] anyhow::Error),
}

impl Engine {
    pub fn new(store: Store, t3: Arc<dyn T3>, cfg: Arc<Config>) -> Self {
        Self {
            store,
            t3,
            cfg,
            wake: Notify::new(),
        }
    }

    /// Ask the background task to reconcile now instead of at the next interval.
    pub fn wake(&self) {
        self.wake.notify_one();
    }

    pub async fn run(self: Arc<Self>) {
        let interval = Duration::from_secs(self.cfg.poll_interval_secs);
        loop {
            self.tick().await;
            tokio::select! {
                _ = tokio::time::sleep(interval) => {}
                _ = self.wake.notified() => {}
            }
        }
    }

    pub async fn tick(&self) {
        let loops = match self.store.list_loops() {
            Ok(l) => l,
            Err(e) => {
                tracing::error!("listing loops: {e:#}");
                return;
            }
        };
        for l in loops {
            let id = l.id.clone();
            if let Err(e) = self.reconcile(l).await {
                tracing::warn!(loop_id = %id, "reconcile failed: {e:#}");
                if let Ok(Some(mut l)) = self.store.get_loop(&id) {
                    l.last_error = Some(format!("{e:#}"));
                    let _ = self.store.update_loop(&l);
                }
            }
        }
    }

    // ── commands ───────────────────────────────────────────────────────────

    pub async fn create_loop(&self, req: NewLoop) -> Result<Loop> {
        req.guardrails
            .validate()
            .map_err(|e| anyhow!("invalid guardrails: {e:#}"))?;
        let project = self
            .t3
            .project(&req.project_id)
            .await
            .context("looking up project in t3code")?;
        let now = Utc::now();
        let l = Loop {
            id: Uuid::new_v4().to_string(),
            name: req.name,
            project_id: project.id,
            brief: req.brief,
            workspace_root: project.workspace_root,
            state: LoopState::SettingUp,
            state_reason: req
                .skip_setup
                .then(|| "setup skipped; validating existing layout".into()),
            setup_thread_id: None,
            setup_attempt: 0,
            guardrails: req.guardrails,
            thread_options: req.thread_options,
            consecutive_failures: 0,
            last_error: None,
            created_at: now,
            updated_at: now,
            started_at: None,
            reuse_thread_id: None,
        };
        self.store.insert_loop(&l)?;
        if req.skip_setup {
            let mut l = l;
            match self.validate(&l) {
                Validation::Invalid { problems } => {
                    self.store.delete_loop(&l.id)?;
                    return Err(anyhow!("layout invalid: {}", problems.join("; ")));
                }
                _ => self.start_running(&mut l)?,
            }
            self.wake();
            return Ok(l);
        }
        self.wake();
        Ok(l)
    }

    pub fn pause(&self, id: &str) -> Result<Loop> {
        self.transition(id, |l| match l.state {
            LoopState::Running => {
                l.state = LoopState::Paused;
                l.state_reason = Some("paused by user".into());
                Ok(())
            }
            s => Err(anyhow!("cannot pause a loop in state {}", s.as_str())),
        })
    }

    /// Resume a paused or halted loop. Resets the failure streak so a halt on
    /// `max_consecutive_failures` does not immediately re-trigger.
    pub fn resume(&self, id: &str) -> Result<Loop> {
        let l = self.transition(id, |l| match l.state {
            LoopState::Paused | LoopState::Halted if l.started_at.is_some() => {
                l.state = LoopState::Running;
                l.state_reason = None;
                l.consecutive_failures = 0;
                Ok(())
            }
            LoopState::Halted => {
                // Halted during setup. If the setup thread is gone, the next tick
                // launches a fresh one; otherwise it resumes waiting for it.
                if l.setup_thread_id.is_none() {
                    l.setup_attempt += 1;
                }
                l.state = LoopState::SettingUp;
                l.state_reason = None;
                Ok(())
            }
            s => Err(anyhow!("cannot resume a loop in state {}", s.as_str())),
        })?;
        self.wake();
        Ok(l)
    }

    pub fn stop(&self, id: &str) -> Result<Loop> {
        self.transition(id, |l| match l.state {
            LoopState::Completed | LoopState::Halted => {
                Err(anyhow!("loop is already {}", l.state.as_str()))
            }
            _ => {
                l.state = LoopState::Halted;
                l.state_reason = Some("stopped by user".into());
                Ok(())
            }
        })
    }

    pub fn patch(&self, id: &str, p: LoopPatch) -> Result<Loop> {
        if p.name.as_deref().is_some_and(|n| n.trim().is_empty()) {
            return Err(anyhow!("invalid input: name must not be empty"));
        }
        self.transition(id, |l| {
            if let Some(n) = p.name {
                l.name = n.trim().to_owned();
            }
            if let Some(b) = p.brief {
                l.brief = b;
            }
            if let Some(o) = p.thread_options {
                l.thread_options = o;
            }
            Ok(())
        })
    }

    pub fn update_guardrails(&self, id: &str, g: Guardrails) -> Result<Loop> {
        g.validate()
            .map_err(|e| anyhow!("invalid guardrails: {e:#}"))?;
        let l = self.transition(id, |l| {
            l.guardrails = g;
            Ok(())
        })?;
        self.wake();
        Ok(l)
    }

    fn transition(&self, id: &str, f: impl FnOnce(&mut Loop) -> Result<()>) -> Result<Loop> {
        let mut l = self
            .store
            .get_loop(id)?
            .ok_or_else(|| anyhow!("loop {id} not found"))?;
        f(&mut l)?;
        self.store.update_loop(&l)?;
        Ok(l)
    }

    /// Record an agent's report. The engine settles the thread once its turn ends.
    pub fn report(
        &self,
        token: &str,
        outcome: Outcome,
        summary: Option<String>,
        fresh_thread: bool,
    ) -> Result<Iteration, ReportError> {
        if !outcome.is_reportable() {
            return Err(ReportError::NotReportable(outcome.as_str()));
        }
        let mut it = self
            .store
            .iteration_by_token(token)?
            .ok_or(ReportError::UnknownToken)?;
        match it.state {
            IterationState::Launching | IterationState::Active => {}
            _ if it.outcome == Some(outcome) => return Ok(it), // idempotent retry
            _ => {
                return Err(ReportError::AlreadyReported(
                    it.outcome.map_or("none", Outcome::as_str),
                ));
            }
        }
        it.state = IterationState::Reported;
        it.outcome = Some(outcome);
        it.summary = summary;
        it.fresh_thread = fresh_thread;
        it.thread_decision = None;
        it.reported_at = Some(Utc::now());
        self.store.update_iteration(&it)?;
        tracing::info!(loop_id = %it.loop_id, iteration = it.number, outcome = outcome.as_str(), "iteration reported");
        self.wake();
        Ok(it)
    }

    pub fn validate(&self, l: &Loop) -> Validation {
        let root = self.cfg.local_path(Path::new(&l.workspace_root));
        layout::validate(&root, &self.cfg.layout_dir)
    }

    // ── reconciliation ─────────────────────────────────────────────────────

    async fn reconcile(&self, mut l: Loop) -> Result<()> {
        let had_error = l.last_error.is_some();
        // Finish whatever iteration is in flight regardless of loop state, so pausing
        // or stopping never strands a reported thread unsettled.
        let open = self.store.open_iteration(&l.id)?;
        if let Some(it) = open {
            self.reconcile_iteration(&mut l, it).await?;
        } else {
            match l.state {
                LoopState::SettingUp => self.reconcile_setup(&mut l).await?,
                LoopState::Running => self.maybe_launch_iteration(&mut l).await?,
                LoopState::Paused | LoopState::Completed | LoopState::Halted => {
                    self.release_thread(&mut l).await?
                }
            }
        }
        if had_error {
            // Reload: reconcile_* may have persisted changes.
            if let Some(mut fresh) = self.store.get_loop(&l.id)? {
                fresh.last_error = None;
                self.store.update_loop(&fresh)?;
            }
        }
        Ok(())
    }

    async fn reconcile_setup(&self, l: &mut Loop) -> Result<()> {
        let Some(thread_id) = l.setup_thread_id.clone() else {
            let opts = &l.thread_options;
            let thread_id = self
                .t3
                .launch_thread(LaunchRequest {
                    project_id: l.project_id.clone(),
                    title: format!("loop: {} · setup", l.name),
                    message: prompts::setup(&l.name, &l.brief, &self.cfg.layout_dir),
                    client_request_id: format!("t3loop-setup-{}-{}", l.id, l.setup_attempt),
                    model_selection: opts
                        .setup_model_selection
                        .clone()
                        .or_else(|| opts.model_selection.clone()),
                    runtime_mode: opts
                        .setup_runtime_mode
                        .clone()
                        .or_else(|| opts.runtime_mode.clone()),
                })
                .await
                .context("launching setup thread")?;
            tracing::info!(loop_id = %l.id, %thread_id, "setup thread launched");
            l.setup_thread_id = Some(thread_id);
            l.state_reason = Some("waiting for the user to settle the setup thread".into());
            return self.store.update_loop(l);
        };

        let gone = match self.t3.thread(&thread_id).await? {
            None => Some("setup thread no longer exists; resume to start a new one"),
            Some(t) if t.archived => Some("setup thread was archived; resume to start a new one"),
            Some(t) if !t.settled => return Ok(()),
            Some(_) => None,
        };
        if let Some(reason) = gone {
            l.setup_thread_id = None;
            return self.halt(l, reason.into());
        }
        match self.validate(l) {
            Validation::Invalid { problems } => {
                tracing::info!(loop_id = %l.id, ?problems, "setup layout invalid; reopening setup thread");
                self.t3
                    .organize(&thread_id, OrganizeAction::Unsettle)
                    .await?;
                self.t3
                    .send_message(&thread_id, &prompts::setup_invalid(&problems))
                    .await?;
                l.state_reason = Some(format!("layout invalid: {}", problems.join("; ")));
                self.store.update_loop(l)
            }
            Validation::Unavailable { path } => {
                tracing::warn!(loop_id = %l.id, %path, "workspace not visible; starting without layout validation");
                self.start_running(l)
            }
            Validation::Valid { .. } => self.start_running(l),
        }
    }

    fn start_running(&self, l: &mut Loop) -> Result<()> {
        tracing::info!(loop_id = %l.id, "loop is ready; starting iterations");
        l.state = LoopState::Running;
        l.state_reason = None;
        l.started_at.get_or_insert_with(Utc::now);
        self.store.update_loop(l)
    }

    async fn reconcile_iteration(&self, l: &mut Loop, mut it: Iteration) -> Result<()> {
        let Some(thread_id) = it.thread_id.clone() else {
            // Launch was interrupted (crash, t3code down). Retrying with the same
            // client request id is idempotent.
            if it.state == IterationState::Launching && l.state == LoopState::Running {
                return self.launch(l, &mut it).await;
            }
            return self.finish(l, it, Outcome::Abandoned);
        };

        let Some(thread) = self.t3.thread(&thread_id).await? else {
            let outcome = it.outcome.unwrap_or(Outcome::Abandoned);
            return self.finish(l, it, outcome);
        };

        if it.state == IterationState::Launching {
            it.state = IterationState::Active;
            self.store.update_iteration(&it)?;
        }

        match it.state {
            IterationState::Reported => {
                if thread.is_busy() {
                    return Ok(()); // let the agent finish its turn
                }
                let outcome = it.outcome.unwrap_or(Outcome::Continue);
                if outcome == Outcome::Continue {
                    let decision = if l.state != LoopState::Running {
                        "T3 Loop chose a new thread because the loop is not running".to_string()
                    } else {
                        self.thread_decision(l, &it, &thread)?
                    };
                    let keep = decision.starts_with("T3 Loop kept");
                    it.thread_decision = Some(decision);
                    if keep {
                        tracing::info!(loop_id = %l.id, iteration = it.number, %thread_id, "keeping thread for the next iteration");
                        l.reuse_thread_id = Some(thread_id);
                    } else if !thread.settled {
                        self.t3.organize(&thread_id, OrganizeAction::Settle).await?;
                    }
                } else if !thread.settled {
                    it.thread_decision = Some(
                        "T3 Loop chose a new thread because this iteration did not continue".into(),
                    );
                    self.t3.organize(&thread_id, OrganizeAction::Settle).await?;
                }
                self.finish(l, it, outcome)
            }
            IterationState::Active if thread.settled => {
                self.finish(l, it, Outcome::ManuallySettled)
            }
            IterationState::Active if thread.archived => self.finish(l, it, Outcome::Abandoned),
            // Idle or waiting without a report: the agent is talking to the user,
            // or forgot to report. Either way the user will see an unsettled thread.
            _ => Ok(()),
        }
    }

    fn finish(&self, l: &mut Loop, mut it: Iteration, outcome: Outcome) -> Result<()> {
        it.state = IterationState::Finished;
        it.outcome = Some(outcome);
        it.finished_at = Some(Utc::now());
        self.store.update_iteration(&it)?;
        tracing::info!(loop_id = %l.id, iteration = it.number, outcome = outcome.as_str(), "iteration finished");

        let failed = match outcome {
            Outcome::Continue | Outcome::Complete => false,
            Outcome::Failed | Outcome::Abandoned => true,
            Outcome::ManuallySettled => l.guardrails.manual_settle_counts_as_failure,
        };
        l.consecutive_failures = if failed {
            l.consecutive_failures + 1
        } else {
            0
        };
        if outcome == Outcome::Complete {
            l.state = LoopState::Completed;
            l.state_reason = it
                .summary
                .clone()
                .or(Some("agent reported complete".into()));
        }
        self.store.update_loop(l)
    }

    async fn maybe_launch_iteration(&self, l: &mut Loop) -> Result<()> {
        if let Some(blocked) = self.launch_blocked(l)? {
            // Do not keep a thread waiting (its prompt cache expires anyway).
            self.release_thread(l).await?;
            return match blocked {
                Blocked::Halt(reason) => self.halt(l, reason),
                Blocked::Wait(reason) => self.waiting(l, reason),
            };
        }
        let now = Utc::now();
        let number = self.store.count_iterations(&l.id)? + 1;
        let mut it = Iteration {
            id: Uuid::new_v4().to_string(),
            loop_id: l.id.clone(),
            number,
            thread_id: None,
            token: format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()),
            state: IterationState::Launching,
            outcome: None,
            summary: None,
            fresh_thread: false,
            thread_decision: None,
            created_at: now,
            reported_at: None,
            finished_at: None,
        };
        self.store.insert_iteration(&it)?;
        if l.state_reason.is_some() {
            l.state_reason = None;
            self.store.update_loop(l)?;
        }
        self.launch(l, &mut it).await
    }

    /// Why no iteration may start right now, if anything stops it.
    fn launch_blocked(&self, l: &Loop) -> Result<Option<Blocked>> {
        let g = &l.guardrails;
        let now = Utc::now();
        if let Some(deadline) = g.deadline
            && now >= deadline
        {
            return Ok(Some(Blocked::Halt(format!("deadline {deadline} passed"))));
        }
        let finished = self.store.count_iterations(&l.id)?;
        if let Some(max) = g.max_iterations
            && finished >= max
        {
            return Ok(Some(Blocked::Halt(format!(
                "reached max_iterations ({max})"
            ))));
        }
        if let Some(max) = g.max_consecutive_failures
            && l.consecutive_failures >= max
        {
            return Ok(Some(Blocked::Halt(format!(
                "{} consecutive failed iterations",
                l.consecutive_failures
            ))));
        }
        if let Some(schedule) = &g.schedule
            && let Some(reason) = schedule.blocked_reason(now)?
        {
            return Ok(Some(Blocked::Wait(reason)));
        }
        if let Some(per_day) = g.max_iterations_per_day {
            let started = self
                .store
                .count_iterations_since(&l.id, now - chrono::Duration::hours(24))?;
            if started >= per_day {
                return Ok(Some(Blocked::Wait(format!(
                    "throttled: {per_day} iterations in the last 24h"
                ))));
            }
        }
        if g.cooldown_secs > 0
            && let Some(last) = self.store.last_iteration(&l.id)?
            && let Some(done) = last.finished_at
        {
            let ready_at = done + chrono::Duration::seconds(g.cooldown_secs as i64);
            if now < ready_at {
                return Ok(Some(Blocked::Wait(format!(
                    "cooling down until {ready_at}"
                ))));
            }
        }

        Ok(None)
    }

    /// Whether the next iteration may continue in the thread that just reported.
    fn thread_decision(&self, l: &Loop, it: &Iteration, thread: &ThreadInfo) -> Result<String> {
        let g = &l.guardrails;
        if it.fresh_thread {
            return Ok("Agent requested a new thread".into());
        }
        if thread.settled || thread.archived {
            return Ok(
                "T3 Loop chose a new thread because this thread was settled or archived".into(),
            );
        }
        if let (Some(max), Some(items)) = (g.max_thread_items, thread.item_count)
            && items >= max
        {
            return Ok(format!(
                "T3 Loop chose a new thread because the thread reached its {max} item limit"
            ));
        }
        if let Some(max) = g.max_iterations_per_thread
            && self.store.count_iterations_on_thread(&thread.id)? >= max
        {
            return Ok(format!(
                "T3 Loop chose a new thread because the thread reached its {max} iteration limit"
            ));
        }
        Ok("T3 Loop kept this thread for the next iteration".into())
    }

    /// Settle a thread kept for reuse when no iteration will continue in it.
    async fn release_thread(&self, l: &mut Loop) -> Result<()> {
        let Some(thread_id) = l.reuse_thread_id.clone() else {
            return Ok(());
        };
        if let Some(t) = self.t3.thread(&thread_id).await?
            && !t.settled
            && !t.archived
        {
            self.t3.organize(&thread_id, OrganizeAction::Settle).await?;
        }
        tracing::info!(loop_id = %l.id, %thread_id, "released kept thread");
        l.reuse_thread_id = None;
        self.store.update_loop(l)
    }

    async fn launch(&self, l: &mut Loop, it: &mut Iteration) -> Result<()> {
        if let Some(thread_id) = l.reuse_thread_id.clone() {
            match self.t3.thread(&thread_id).await? {
                // The user is talking in it; try again on the next tick.
                Some(t) if t.is_busy() => return Ok(()),
                Some(t) if !t.settled && !t.archived => {
                    let message = prompts::continuation(
                        &l.name,
                        it.number,
                        &self.cfg.layout_dir,
                        &self.cfg.report_url(),
                        &it.token,
                    );
                    self.t3
                        .send_message(&thread_id, &message)
                        .await
                        .with_context(|| format!("continuing iteration {}", it.number))?;
                    tracing::info!(loop_id = %l.id, iteration = it.number, %thread_id, "iteration continues in kept thread");
                    l.reuse_thread_id = None;
                    self.store.update_loop(l)?;
                    return self.mark_launched(it, thread_id);
                }
                // Settled, archived or deleted by the user: start fresh.
                _ => {
                    if let Some(previous) = self
                        .store
                        .list_iterations(&l.id)?
                        .into_iter()
                        .rev()
                        .find(|prev| prev.thread_id.as_deref() == Some(thread_id.as_str()))
                    {
                        let mut previous = previous;
                        previous.thread_decision = Some("T3 Loop opened a new thread because the kept thread became unavailable before reuse".into());
                        self.store.update_iteration(&previous)?;
                    }
                    l.reuse_thread_id = None;
                    self.store.update_loop(l)?;
                }
            }
        }
        let message = prompts::iteration(
            &l.name,
            it.number,
            &self.cfg.layout_dir,
            &self.cfg.report_url(),
            &it.token,
        );
        let thread_id = self
            .t3
            .launch_thread(LaunchRequest {
                project_id: l.project_id.clone(),
                title: format!("loop: {} · #{}", l.name, it.number),
                message,
                client_request_id: format!("t3loop-iter-{}", it.id),
                model_selection: l.thread_options.model_selection.clone(),
                runtime_mode: l.thread_options.runtime_mode.clone(),
            })
            .await
            .with_context(|| format!("launching iteration {}", it.number))?;
        tracing::info!(loop_id = %l.id, iteration = it.number, %thread_id, "iteration launched");
        self.mark_launched(it, thread_id)
    }

    fn mark_launched(&self, it: &mut Iteration, thread_id: String) -> Result<()> {
        it.thread_id = Some(thread_id);
        // A fast agent may already have reported between launch and now.
        if let Some(current) = self.store.iteration_by_token(&it.token)?
            && current.state == IterationState::Reported
        {
            it.state = current.state;
            it.outcome = current.outcome;
            it.summary = current.summary;
            it.fresh_thread = current.fresh_thread;
            it.reported_at = current.reported_at;
        } else {
            it.state = IterationState::Active;
        }
        self.store.update_iteration(it)
    }

    fn halt(&self, l: &mut Loop, reason: String) -> Result<()> {
        tracing::warn!(loop_id = %l.id, %reason, "loop halted");
        l.state = LoopState::Halted;
        l.state_reason = Some(reason);
        self.store.update_loop(l)
    }

    fn waiting(&self, l: &mut Loop, reason: String) -> Result<()> {
        if l.state_reason.as_deref() != Some(reason.as_str()) {
            l.state_reason = Some(reason);
            self.store.update_loop(l)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::t3::fake::FakeT3;

    fn setup(project_root: &str) -> (Arc<Engine>, Arc<FakeT3>) {
        let fake = Arc::new(FakeT3::with_project("p1", project_root));
        let cfg = Arc::new(Config {
            public_url: "http://t3loop:7373".into(),
            ..Config::default()
        });
        let engine = Arc::new(Engine::new(Store::in_memory().unwrap(), fake.clone(), cfg));
        (engine, fake)
    }

    fn new_loop(guardrails: Guardrails) -> NewLoop {
        NewLoop {
            name: "demo".into(),
            project_id: "p1".into(),
            brief: "build a thing".into(),
            guardrails,
            thread_options: ThreadOptions::default(),
            skip_setup: false,
        }
    }

    fn write_layout(root: &Path) {
        let dir = root.join(".t3loop");
        std::fs::create_dir_all(&dir).unwrap();
        for (name, body) in layout::FILES {
            std::fs::write(dir.join(name), body).unwrap();
        }
        std::fs::write(dir.join("goal.md"), "# Goal\nShip.\n").unwrap();
        std::fs::write(dir.join("working-model.md"), "# WM\nRoot.\n").unwrap();
        std::fs::write(dir.join("milestones.md"), "## M1: Core\nStatus: active\n").unwrap();
        std::fs::write(dir.join("tasks.md"), "## M1: Core\n- [ ] T-001 a\n").unwrap();
    }

    fn temp_root() -> std::path::PathBuf {
        let p = std::env::temp_dir().join(format!("t3loop-engine-{}", Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    fn token_from_prompt(prompt: &str) -> String {
        let start = prompt.find("Bearer ").unwrap() + 7;
        prompt[start..].split('\'').next().unwrap().to_owned()
    }

    #[tokio::test]
    async fn full_lifecycle() {
        let root = temp_root();
        let (engine, fake) = setup(root.to_str().unwrap());
        let l = engine
            .create_loop(new_loop(Guardrails::default()))
            .await
            .unwrap();

        // Setup thread launched; nothing else happens until the user settles it.
        engine.tick().await;
        let setup_id = engine
            .store
            .get_loop(&l.id)
            .unwrap()
            .unwrap()
            .setup_thread_id
            .unwrap();
        engine.tick().await;
        assert_eq!(fake.count(), 1);

        // User settles without the agent having written the layout: reopened.
        fake.set(&setup_id, |t| {
            t.info.status = "idle".into();
            t.info.settled = true;
        });
        engine.tick().await;
        let t = fake.get(&setup_id);
        assert!(!t.info.settled);
        assert!(t.messages.last().unwrap().contains("layout is invalid"));
        assert_eq!(
            engine.store.get_loop(&l.id).unwrap().unwrap().state,
            LoopState::SettingUp
        );

        // Layout written, settled again: loop starts and iteration 1 launches.
        write_layout(&root);
        fake.set(&setup_id, |t| t.info.settled = true);
        engine.tick().await;
        assert_eq!(
            engine.store.get_loop(&l.id).unwrap().unwrap().state,
            LoopState::Running
        );
        engine.tick().await;
        assert_eq!(fake.count(), 2);
        let it = engine.store.open_iteration(&l.id).unwrap().unwrap();
        let thread1 = it.thread_id.clone().unwrap();
        let prompt = fake.get(&thread1).messages[0].clone();
        assert!(prompt.contains("http://t3loop:7373/v1/report"));
        let token = token_from_prompt(&prompt);

        // Idle without report (agent asked the user something): nothing happens.
        fake.set(&thread1, |t| t.info.status = "idle".into());
        engine.tick().await;
        assert_eq!(fake.count(), 2);

        // Agent reports while still mid-turn: not settled until the turn ends.
        fake.set(&thread1, |t| t.info.status = "running".into());
        // The agent asks for a fresh thread, so this one is settled.
        engine
            .report(&token, Outcome::Continue, Some("did T-001".into()), true)
            .unwrap();
        engine.tick().await;
        assert!(!fake.get(&thread1).info.settled);
        fake.set(&thread1, |t| t.info.status = "completed".into());
        engine.tick().await;
        assert!(fake.get(&thread1).info.settled);

        // Next iteration launches on the following tick.
        engine.tick().await;
        assert_eq!(fake.count(), 3);
        let it2 = engine.store.open_iteration(&l.id).unwrap().unwrap();
        assert_eq!(it2.number, 2);
        let token2 = token_from_prompt(&fake.get(it2.thread_id.as_ref().unwrap()).messages[0]);

        // Old token cannot be reused for a different outcome.
        assert!(matches!(
            engine.report(&token, Outcome::Complete, None, false),
            Err(ReportError::AlreadyReported(_))
        ));

        engine
            .report(&token2, Outcome::Complete, Some("all done".into()), false)
            .unwrap();
        fake.set(it2.thread_id.as_ref().unwrap(), |t| {
            t.info.status = "completed".into()
        });
        engine.tick().await;
        let done = engine.store.get_loop(&l.id).unwrap().unwrap();
        assert_eq!(done.state, LoopState::Completed);
        engine.tick().await;
        assert_eq!(fake.count(), 3);
        std::fs::remove_dir_all(root).unwrap();
    }

    async fn running_loop(g: Guardrails) -> (Arc<Engine>, Arc<FakeT3>, String, std::path::PathBuf) {
        let root = temp_root();
        write_layout(&root);
        let (engine, fake) = setup(root.to_str().unwrap());
        let mut req = new_loop(g);
        req.skip_setup = true;
        let l = engine.create_loop(req).await.unwrap();
        assert_eq!(l.state, LoopState::Running);
        (engine, fake, l.id, root)
    }

    async fn run_iteration(engine: &Engine, fake: &FakeT3, loop_id: &str, outcome: Outcome) {
        engine.tick().await;
        let it = engine
            .store
            .open_iteration(loop_id)
            .unwrap()
            .expect("iteration launched");
        engine.report(&it.token, outcome, None, false).unwrap();
        fake.set(it.thread_id.as_ref().unwrap(), |t| {
            t.info.status = "completed".into()
        });
        engine.tick().await;
    }

    #[tokio::test]
    async fn halts_on_consecutive_failures_and_resumes() {
        let g = Guardrails {
            max_consecutive_failures: Some(2),
            ..Guardrails::default()
        };
        let (engine, fake, id, root) = running_loop(g).await;
        run_iteration(&engine, &fake, &id, Outcome::Failed).await;
        run_iteration(&engine, &fake, &id, Outcome::Failed).await;
        engine.tick().await;
        let l = engine.store.get_loop(&id).unwrap().unwrap();
        assert_eq!(l.state, LoopState::Halted);
        assert!(l.state_reason.unwrap().contains("consecutive"));

        engine.resume(&id).unwrap();
        engine.tick().await;
        assert!(engine.store.open_iteration(&id).unwrap().is_some());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn halts_on_max_iterations() {
        let g = Guardrails {
            max_iterations: Some(2),
            ..Guardrails::default()
        };
        let (engine, fake, id, root) = running_loop(g).await;
        run_iteration(&engine, &fake, &id, Outcome::Continue).await;
        run_iteration(&engine, &fake, &id, Outcome::Continue).await;
        engine.tick().await;
        let l = engine.store.get_loop(&id).unwrap().unwrap();
        assert_eq!(l.state, LoopState::Halted);
        // Both iterations ran in one thread, which is settled on halt.
        assert_eq!(fake.count(), 1);
        assert!(l.reuse_thread_id.is_none());
        let its = engine.store.list_iterations(&id).unwrap();
        assert!(fake.get(its[0].thread_id.as_ref().unwrap()).info.settled);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn reuses_thread_up_to_limit() {
        let (engine, fake, id, root) = running_loop(Guardrails::default()).await;
        run_iteration(&engine, &fake, &id, Outcome::Continue).await;
        let its = engine.store.list_iterations(&id).unwrap();
        let thread1 = its[0].thread_id.clone().unwrap();
        assert!(!fake.get(&thread1).info.settled, "kept for reuse");
        assert_eq!(
            engine.store.get_loop(&id).unwrap().unwrap().reuse_thread_id,
            Some(thread1.clone())
        );

        // Iteration 2 continues in the same thread with a new token.
        engine.tick().await;
        let it2 = engine.store.open_iteration(&id).unwrap().unwrap();
        assert_eq!(it2.thread_id.as_deref(), Some(thread1.as_str()));
        assert_eq!(fake.count(), 1);
        let msg = fake.get(&thread1).messages.last().unwrap().clone();
        assert!(msg.contains("iteration **2**") && msg.contains("continuing"));
        assert_eq!(token_from_prompt(&msg), it2.token);
        assert_ne!(it2.token, its[0].token);
        engine
            .report(&it2.token, Outcome::Continue, None, false)
            .unwrap();
        fake.set(&thread1, |t| t.info.status = "completed".into());
        engine.tick().await;

        // Iteration 3 is the third in this thread (the default limit): settled after.
        run_iteration(&engine, &fake, &id, Outcome::Continue).await;
        assert_eq!(fake.count(), 1);
        assert!(fake.get(&thread1).info.settled);
        engine.tick().await;
        assert_eq!(fake.count(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn large_thread_is_not_reused() {
        let (engine, fake, id, root) = running_loop(Guardrails::default()).await;
        engine.tick().await;
        let it = engine.store.open_iteration(&id).unwrap().unwrap();
        let thread1 = it.thread_id.clone().unwrap();
        engine
            .report(&it.token, Outcome::Continue, None, false)
            .unwrap();
        fake.set(&thread1, |t| {
            t.info.status = "completed".into();
            t.info.item_count = Some(45);
        });
        engine.tick().await;
        assert!(fake.get(&thread1).info.settled);
        engine.tick().await;
        assert_eq!(fake.count(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn kept_thread_released_on_pause_and_skipped_if_settled() {
        let (engine, fake, id, root) = running_loop(Guardrails::default()).await;
        run_iteration(&engine, &fake, &id, Outcome::Continue).await;
        let thread1 = engine
            .store
            .get_loop(&id)
            .unwrap()
            .unwrap()
            .reuse_thread_id
            .unwrap();
        engine.pause(&id).unwrap();
        engine.tick().await;
        assert!(fake.get(&thread1).info.settled);
        assert!(
            engine
                .store
                .get_loop(&id)
                .unwrap()
                .unwrap()
                .reuse_thread_id
                .is_none()
        );

        // A kept thread the user settled in the meantime is not reused.
        engine.resume(&id).unwrap();
        run_iteration(&engine, &fake, &id, Outcome::Continue).await;
        let kept = engine
            .store
            .get_loop(&id)
            .unwrap()
            .unwrap()
            .reuse_thread_id
            .unwrap();
        fake.set(&kept, |t| t.info.settled = true);
        engine.tick().await;
        let it = engine.store.open_iteration(&id).unwrap().unwrap();
        assert_ne!(it.thread_id.as_deref(), Some(kept.as_str()));
        assert_eq!(fake.count(), 3);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn cooldown_and_throttle_wait() {
        let g = Guardrails {
            cooldown_secs: 3600,
            ..Guardrails::default()
        };
        let (engine, fake, id, root) = running_loop(g).await;
        run_iteration(&engine, &fake, &id, Outcome::Continue).await;
        engine.tick().await;
        let l = engine.store.get_loop(&id).unwrap().unwrap();
        assert_eq!(l.state, LoopState::Running);
        assert!(l.state_reason.unwrap().contains("cooling down"));
        assert_eq!(fake.count(), 1);

        engine
            .update_guardrails(
                &id,
                Guardrails {
                    max_iterations_per_day: Some(1),
                    ..Guardrails::default()
                },
            )
            .unwrap();
        engine.tick().await;
        let l = engine.store.get_loop(&id).unwrap().unwrap();
        assert!(l.state_reason.unwrap().contains("throttled"));
        assert_eq!(fake.count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn manual_settle_and_pause() {
        let (engine, fake, id, root) = running_loop(Guardrails::default()).await;
        engine.tick().await;
        let it = engine.store.open_iteration(&id).unwrap().unwrap();
        engine.pause(&id).unwrap();

        // User settles the thread themselves: iteration finishes, but paused loop
        // does not launch another one.
        fake.set(it.thread_id.as_ref().unwrap(), |t| {
            t.info.status = "idle".into();
            t.info.settled = true;
        });
        engine.tick().await;
        engine.tick().await;
        let its = engine.store.list_iterations(&id).unwrap();
        assert_eq!(its.len(), 1);
        assert_eq!(its[0].outcome, Some(Outcome::ManuallySettled));

        engine.resume(&id).unwrap();
        engine.tick().await;
        assert_eq!(fake.count(), 2);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn stopping_still_settles_reported_iteration() {
        let (engine, fake, id, root) = running_loop(Guardrails::default()).await;
        engine.tick().await;
        let it = engine.store.open_iteration(&id).unwrap().unwrap();
        engine
            .report(&it.token, Outcome::Continue, None, false)
            .unwrap();
        engine.stop(&id).unwrap();
        fake.set(it.thread_id.as_ref().unwrap(), |t| {
            t.info.status = "completed".into()
        });
        engine.tick().await;
        engine.tick().await;
        assert!(fake.get(it.thread_id.as_ref().unwrap()).info.settled);
        assert_eq!(fake.count(), 1);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn deleted_thread_is_abandoned() {
        let (engine, fake, id, root) = running_loop(Guardrails::default()).await;
        engine.tick().await;
        let it = engine.store.open_iteration(&id).unwrap().unwrap();
        fake.threads
            .lock()
            .unwrap()
            .remove(it.thread_id.as_ref().unwrap());
        engine.tick().await;
        let its = engine.store.list_iterations(&id).unwrap();
        assert_eq!(its[0].outcome, Some(Outcome::Abandoned));
        assert_eq!(
            engine
                .store
                .get_loop(&id)
                .unwrap()
                .unwrap()
                .consecutive_failures,
            1
        );
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn schedule_gates_iteration_starts() {
        use crate::schedule::{Schedule, Window};
        let hhmm = |d: chrono::Duration| (Utc::now() + d).format("%H:%M").to_string();
        let window = |from: i64, to: i64| Guardrails {
            schedule: Some(Schedule {
                timezone: "UTC".into(),
                windows: vec![Window {
                    start: hhmm(chrono::Duration::hours(from)),
                    end: hhmm(chrono::Duration::hours(to)),
                    days: vec![],
                }],
                min_remaining_mins: 0,
            }),
            ..Guardrails::default()
        };

        // Window opens in two hours: nothing starts, the reason says why.
        let (engine, fake, id, root) = running_loop(window(2, 3)).await;
        engine.tick().await;
        assert_eq!(fake.count(), 0);
        let l = engine.store.get_loop(&id).unwrap().unwrap();
        assert_eq!(l.state, LoopState::Running);
        assert!(l.state_reason.unwrap().contains("waiting for next window"));

        // Inside the window: the iteration starts and the reason is cleared.
        engine.update_guardrails(&id, window(-1, 1)).unwrap();
        engine.tick().await;
        assert_eq!(fake.count(), 1);
        assert!(
            engine
                .store
                .get_loop(&id)
                .unwrap()
                .unwrap()
                .state_reason
                .is_none()
        );

        // Invalid schedules are rejected.
        let mut bad = window(1, 2);
        bad.schedule.as_mut().unwrap().timezone = "Nowhere/Land".into();
        assert!(engine.update_guardrails(&id, bad).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[tokio::test]
    async fn deleted_setup_thread_can_be_restarted() {
        let (engine, fake) = setup("/nonexistent");
        let l = engine
            .create_loop(new_loop(Guardrails::default()))
            .await
            .unwrap();
        engine.tick().await;
        let first = engine
            .store
            .get_loop(&l.id)
            .unwrap()
            .unwrap()
            .setup_thread_id
            .unwrap();
        fake.threads.lock().unwrap().remove(&first);
        engine.tick().await;
        let halted = engine.store.get_loop(&l.id).unwrap().unwrap();
        assert_eq!(halted.state, LoopState::Halted);
        assert!(halted.setup_thread_id.is_none());

        engine.resume(&l.id).unwrap();
        engine.tick().await;
        let again = engine.store.get_loop(&l.id).unwrap().unwrap();
        assert_eq!(again.state, LoopState::SettingUp);
        let second = again.setup_thread_id.unwrap();
        assert_ne!(first, second, "a new setup thread must be launched");
    }
}
