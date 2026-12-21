//! The dashboard: the Svelte app from `web/`, built into `web/dist` and embedded in
//! the binary, served for every path no API route matched (SPA fallback).

use axum::{
    http::{StatusCode, Uri, header},
    response::{Html, IntoResponse, Response},
};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "web/dist"]
struct Assets;

const NOT_BUILT: &str = "<!doctype html><title>t3loop</title>\
<body style=\"font-family:system-ui;max-width:40rem;margin:4rem auto\">\
<h1>t3loop</h1><p>The dashboard has not been built into this binary.</p>\
<pre>cd web &amp;&amp; npm ci &amp;&amp; npm run build\ncargo build --release</pre>\
<p>The API is available under <code>/v1</code>.</p></body>";

pub async fn serve(uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    // Unknown API paths should 404 as JSON, not return the app shell.
    if path.starts_with("v1/") || path.starts_with("oauth/") {
        return (
            StatusCode::NOT_FOUND,
            axum::Json(serde_json::json!({ "error": "not found" })),
        )
            .into_response();
    }
    if !path.is_empty()
        && let Some(file) = Assets::get(path)
    {
        let mime = mime_guess::from_path(path).first_or_octet_stream();
        // Vite fingerprints everything under assets/, so it can be cached forever.
        let cache = if path.starts_with("assets/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        return (
            [
                (header::CONTENT_TYPE, mime.as_ref().to_owned()),
                (header::CACHE_CONTROL, cache.to_owned()),
            ],
            file.data,
        )
            .into_response();
    }
    match Assets::get("index.html") {
        Some(index) => ([(header::CACHE_CONTROL, "no-cache")], Html(index.data)).into_response(),
        None => Html(NOT_BUILT).into_response(),
    }
}
