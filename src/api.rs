//! HTTP surface: the agent report callback, the management API and the OAuth helper.

use std::sync::Arc;

use axum::{
    Json, Router,
    extract::{Path, Query, Request, State},
    http::{HeaderMap, StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post, put},
};
use serde::Deserialize;
use serde_json::json;

use crate::{
    engine::{Engine, LoopPatch, NewLoop, ReportError},
    layout::Validation,
    model::{Guardrails, Iteration, Loop, Outcome},
    oauth::OAuth,
    t3::mcp::Credential,
};

#[derive(Clone)]
pub struct AppState {
    pub engine: Arc<Engine>,
    pub oauth: Arc<OAuth>,
    pub credential: Credential,
}

pub fn router(state: AppState) -> Router {
    let management = Router::new()
        .route("/v1/loops", get(list_loops).post(create_loop))
        .route("/v1/info", get(info))
        .route("/v1/projects", get(list_projects))
        .route(
            "/v1/loops/{id}",
            get(get_loop).patch(patch_loop).delete(delete_loop),
        )
        .route("/v1/loops/{id}/pause", post(pause))
        .route("/v1/loops/{id}/resume", post(resume))
        .route("/v1/loops/{id}/stop", post(stop))
        .route("/v1/loops/{id}/guardrails", put(set_guardrails))
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            require_api_token,
        ));

    Router::new()
        .route("/healthz", get(health))
        .route("/v1/report", post(report))
        .route("/oauth/start", get(oauth_start))
        .route("/oauth/callback", get(oauth_callback))
        .merge(management)
        .fallback(crate::ui::serve)
        .with_state(state)
}

pub struct ApiError(StatusCode, String);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({ "error": self.1 }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> Self {
        let msg = format!("{e:#}");
        let status = if msg.starts_with("invalid ") {
            StatusCode::UNPROCESSABLE_ENTITY
        } else if msg.contains("not found") {
            StatusCode::NOT_FOUND
        } else if msg.starts_with("cannot ") || msg.contains("already") {
            StatusCode::CONFLICT
        } else {
            StatusCode::INTERNAL_SERVER_ERROR
        };
        Self(status, msg)
    }
}

type ApiResult<T> = Result<T, ApiError>;

fn bearer(headers: &HeaderMap) -> Option<&str> {
    headers
        .get(header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
        .map(str::trim)
}

async fn require_api_token(
    State(s): State<AppState>,
    req: Request,
    next: Next,
) -> Result<Response, ApiError> {
    if let Some(expected) = s.engine.cfg.api_token.as_deref()
        && bearer(req.headers()) != Some(expected)
    {
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "invalid api token".into(),
        ));
    }
    Ok(next.run(req).await)
}

async fn health(State(s): State<AppState>) -> Json<serde_json::Value> {
    Json(json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "t3_credential": s.credential.get().is_some(),
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReportBody {
    outcome: Outcome,
    #[serde(default)]
    summary: Option<String>,
    /// Ask t3loop to start the next iteration in a fresh thread.
    #[serde(default)]
    fresh_thread: bool,
}

async fn report(
    State(s): State<AppState>,
    headers: HeaderMap,
    Json(body): Json<ReportBody>,
) -> ApiResult<Json<serde_json::Value>> {
    let token = bearer(&headers)
        .ok_or_else(|| ApiError(StatusCode::UNAUTHORIZED, "missing bearer token".into()))?;
    let it = s
        .engine
        .report(token, body.outcome, body.summary, body.fresh_thread)
        .map_err(|e| match e {
            ReportError::UnknownToken => ApiError(StatusCode::UNAUTHORIZED, e.to_string()),
            ReportError::NotReportable(_) => ApiError(StatusCode::BAD_REQUEST, e.to_string()),
            ReportError::AlreadyReported(_) => ApiError(StatusCode::CONFLICT, e.to_string()),
            ReportError::Internal(e) => e.into(),
        })?;
    Ok(Json(json!({
        "accepted": true,
        "iteration": it.number,
        "message": "Report recorded. End your turn now. t3loop then settles this thread or sends the next iteration into it.",
    })))
}

/// Link to a thread in the t3code web UI, if `t3.thread_url` is configured.
fn thread_url(s: &AppState, project_id: &str, thread_id: &str) -> Option<String> {
    let cfg = &s.engine.cfg;
    cfg.t3.thread_url.as_ref().map(|t| {
        t.replace("{base}", cfg.t3_browser_url())
            .replace("{project_id}", project_id)
            .replace("{thread_id}", thread_id)
    })
}

fn iteration_json(s: &AppState, l: &Loop, it: &Iteration) -> serde_json::Value {
    let mut v = json!(it);
    v["thread_url"] = json!(
        it.thread_id
            .as_deref()
            .and_then(|t| thread_url(s, &l.project_id, t))
    );
    v
}

fn loop_json(s: &AppState, l: &Loop) -> serde_json::Value {
    let mut v = json!(l);
    v["setup_thread_url"] = json!(l.setup_thread_id.as_deref().and_then(|t| thread_url(
        s,
        &l.project_id,
        t
    )));
    v
}

async fn info(State(s): State<AppState>) -> Json<serde_json::Value> {
    let cfg = &s.engine.cfg;
    Json(json!({
        "version": env!("CARGO_PKG_VERSION"),
        "t3_url": cfg.t3_browser_url(),
        "t3_credential": s.credential.get().is_some(),
        "oauth_start": "/oauth/start",
        "report_url": cfg.report_url(),
        "layout_dir": cfg.layout_dir,
        "thread_links": cfg.t3.thread_url.is_some(),
        "poll_interval_secs": cfg.poll_interval_secs,
    }))
}

async fn list_projects(State(s): State<AppState>) -> ApiResult<Json<serde_json::Value>> {
    let projects = s
        .engine
        .t3
        .projects()
        .await
        .map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    Ok(Json(json!({ "projects": projects })))
}

async fn list_loops(State(s): State<AppState>) -> ApiResult<Json<serde_json::Value>> {
    let mut out = Vec::new();
    for l in s.engine.store.list_loops()? {
        let iterations = s.engine.store.list_iterations(&l.id)?;
        let current = iterations
            .iter()
            .rev()
            .find(|i| i.state != crate::model::IterationState::Finished)
            .or(iterations.last())
            .map(|i| iteration_json(&s, &l, i));
        let progress = match s.engine.validate(&l) {
            Validation::Valid { progress } => json!({
                "open": progress.open,
                "in_progress": progress.in_progress,
                "done": progress.done,
                "blocked": progress.blocked,
                "total": progress.tasks.len(),
            }),
            _ => serde_json::Value::Null,
        };
        out.push(json!({
            "loop": loop_json(&s, &l),
            "iteration_count": iterations.len(),
            "latest_iteration": current,
            "progress": progress,
        }));
    }
    Ok(Json(json!({ "loops": out })))
}

async fn create_loop(
    State(s): State<AppState>,
    Json(req): Json<NewLoop>,
) -> ApiResult<(StatusCode, Json<serde_json::Value>)> {
    let l = s.engine.create_loop(req).await.map_err(|e| {
        let msg = format!("{e:#}");
        if msg.starts_with("layout invalid") || msg.starts_with("invalid ") {
            ApiError(StatusCode::UNPROCESSABLE_ENTITY, msg)
        } else {
            ApiError(StatusCode::BAD_GATEWAY, msg)
        }
    })?;
    Ok((StatusCode::CREATED, Json(json!({ "loop": l }))))
}

async fn get_loop(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    let l = s
        .engine
        .store
        .get_loop(&id)?
        .ok_or_else(|| ApiError(StatusCode::NOT_FOUND, format!("loop {id} not found")))?;
    let iterations: Vec<_> = s
        .engine
        .store
        .list_iterations(&id)?
        .iter()
        .map(|it| iteration_json(&s, &l, it))
        .collect();
    let layout = s.engine.validate(&l);
    Ok(Json(json!({
        "loop": loop_json(&s, &l),
        "iterations": iterations,
        "layout": layout,
    })))
}

async fn patch_loop(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(p): Json<LoopPatch>,
) -> ApiResult<Json<serde_json::Value>> {
    let l = s.engine.patch(&id, p)?;
    Ok(Json(json!({ "loop": loop_json(&s, &l) })))
}

async fn delete_loop(State(s): State<AppState>, Path(id): Path<String>) -> ApiResult<StatusCode> {
    if s.engine.store.delete_loop(&id)? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(ApiError(
            StatusCode::NOT_FOUND,
            format!("loop {id} not found"),
        ))
    }
}

async fn pause(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(json!({ "loop": s.engine.pause(&id)? })))
}

async fn resume(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(json!({ "loop": s.engine.resume(&id)? })))
}

async fn stop(
    State(s): State<AppState>,
    Path(id): Path<String>,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(json!({ "loop": s.engine.stop(&id)? })))
}

async fn set_guardrails(
    State(s): State<AppState>,
    Path(id): Path<String>,
    Json(g): Json<Guardrails>,
) -> ApiResult<Json<serde_json::Value>> {
    Ok(Json(json!({ "loop": s.engine.update_guardrails(&id, g)? })))
}

async fn oauth_start(State(s): State<AppState>) -> ApiResult<Redirect> {
    let url = s
        .oauth
        .start()
        .await
        .map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    Ok(Redirect::to(&url))
}

#[derive(Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
    error_description: Option<String>,
}

async fn oauth_callback(
    State(s): State<AppState>,
    Query(q): Query<CallbackQuery>,
) -> ApiResult<&'static str> {
    if let Some(err) = q.error {
        let detail = q.error_description.unwrap_or_default();
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            format!("authorization denied: {err} {detail}"),
        ));
    }
    let (Some(code), Some(state)) = (q.code, q.state) else {
        return Err(ApiError(
            StatusCode::BAD_REQUEST,
            "missing code or state".into(),
        ));
    };
    s.oauth
        .callback(&code, &state)
        .await
        .map_err(|e| ApiError(StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    s.engine.wake();
    Ok("t3loop is now connected to t3code. You can close this tab.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{config::Config, store::Store, t3::fake::FakeT3};
    use axum::body::Body;
    use http_body_util::BodyExt;
    use tower::ServiceExt;

    fn app(api_token: Option<&str>) -> (Router, Arc<Engine>) {
        let cfg = Arc::new(Config {
            api_token: api_token.map(str::to_owned),
            ..Config::default()
        });
        let store = Store::in_memory().unwrap();
        let fake = Arc::new(FakeT3::with_project("p1", "/nonexistent"));
        let engine = Arc::new(Engine::new(store.clone(), fake, cfg.clone()));
        let credential = Credential::new(Some("x".into()));
        let oauth = Arc::new(OAuth::new(cfg, store, credential.clone()));
        (
            router(AppState {
                engine: engine.clone(),
                oauth,
                credential,
            }),
            engine,
        )
    }

    async fn call(
        app: &Router,
        method: &str,
        uri: &str,
        token: Option<&str>,
        body: serde_json::Value,
    ) -> (StatusCode, serde_json::Value) {
        let mut req = axum::http::Request::builder()
            .method(method)
            .uri(uri)
            .header("content-type", "application/json");
        if let Some(t) = token {
            req = req.header("authorization", format!("Bearer {t}"));
        }
        let resp = app
            .clone()
            .oneshot(req.body(Body::from(body.to_string())).unwrap())
            .await
            .unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    #[tokio::test]
    async fn management_requires_token() {
        let (app, _) = app(Some("secret"));
        let (s, _) = call(&app, "GET", "/v1/loops", None, json!(null)).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);
        let (s, v) = call(&app, "GET", "/v1/loops", Some("secret"), json!(null)).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["loops"], json!([]));
    }

    #[tokio::test]
    async fn create_and_report_flow() {
        let (app, engine) = app(None);
        let (s, v) = call(
            &app,
            "POST",
            "/v1/loops",
            None,
            json!({
                "name": "demo",
                "project_id": "p1",
                "brief": "do it",
                "guardrails": { "max_iterations": 5 }
            }),
        )
        .await;
        assert_eq!(s, StatusCode::CREATED, "{v}");
        let id = v["loop"]["id"].as_str().unwrap().to_owned();
        assert_eq!(v["loop"]["state"], "setting_up");

        let (s, v) = call(&app, "GET", &format!("/v1/loops/{id}"), None, json!(null)).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["layout"]["status"], "unavailable");

        let (s, _) = call(
            &app,
            "POST",
            "/v1/report",
            Some("bogus"),
            json!({ "outcome": "continue" }),
        )
        .await;
        assert_eq!(s, StatusCode::UNAUTHORIZED);

        // Force the loop into running (workspace is not visible, so validation is skipped).
        engine.tick().await;
        let l = engine.store.get_loop(&id).unwrap().unwrap();
        let setup = l.setup_thread_id.unwrap();
        engine
            .t3
            .organize(&setup, crate::t3::OrganizeAction::Settle)
            .await
            .unwrap();
        engine.tick().await;
        engine.tick().await;
        let it = engine.store.open_iteration(&id).unwrap().unwrap();

        let (s, _) = call(
            &app,
            "POST",
            "/v1/report",
            Some(&it.token),
            json!({ "outcome": "manually_settled" }),
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        let (s, v) = call(
            &app,
            "POST",
            "/v1/report",
            Some(&it.token),
            json!({ "outcome": "continue", "summary": "ok" }),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["iteration"], 1);

        let (s, v) = call(
            &app,
            "POST",
            &format!("/v1/loops/{id}/pause"),
            None,
            json!(null),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["loop"]["state"], "paused");
        let (s, _) = call(
            &app,
            "POST",
            &format!("/v1/loops/{id}/pause"),
            None,
            json!(null),
        )
        .await;
        assert_eq!(s, StatusCode::CONFLICT);
    }

    #[tokio::test]
    async fn projects_info_patch_and_ui() {
        let (app, _) = app(None);
        let (s, v) = call(&app, "GET", "/v1/projects", None, json!(null)).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["projects"][0]["id"], "p1");

        let (s, v) = call(&app, "GET", "/v1/info", None, json!(null)).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["t3_credential"], true);

        let (_, v) = call(
            &app,
            "POST",
            "/v1/loops",
            None,
            json!({ "name": "a", "project_id": "p1" }),
        )
        .await;
        let id = v["loop"]["id"].as_str().unwrap().to_owned();
        let (s, v) = call(
            &app,
            "PATCH",
            &format!("/v1/loops/{id}"),
            None,
            json!({
                "name": "renamed",
                "thread_options": { "runtime_mode": "full-access" }
            }),
        )
        .await;
        assert_eq!(s, StatusCode::OK, "{v}");
        assert_eq!(v["loop"]["name"], "renamed");
        assert_eq!(v["loop"]["thread_options"]["runtime_mode"], "full-access");
        let (s, _) = call(
            &app,
            "PATCH",
            &format!("/v1/loops/{id}"),
            None,
            json!({ "name": " " }),
        )
        .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

        let (s, _) = call(&app, "PUT", &format!("/v1/loops/{id}/guardrails"), None, json!({
            "schedule": { "timezone": "Nowhere", "windows": [{ "start": "01:00", "end": "08:00" }] }
        }))
        .await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);

        let (s, v) = call(&app, "GET", "/v1/loops", None, json!(null)).await;
        assert_eq!(s, StatusCode::OK);
        assert_eq!(v["loops"][0]["iteration_count"], 0);

        // Unknown API paths are JSON 404s; everything else falls back to the app.
        let (s, _) = call(&app, "GET", "/v1/nope", None, json!(null)).await;
        assert_eq!(s, StatusCode::NOT_FOUND);
        let (s, _) = call(&app, "GET", "/loops/whatever", None, json!(null)).await;
        assert_eq!(s, StatusCode::OK);
    }
}
