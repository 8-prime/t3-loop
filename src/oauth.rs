//! Obtain a t3code MCP credential via OAuth 2.1 (authorization code + PKCE with
//! dynamic client registration), as advertised by t3code's
//! `/.well-known/oauth-authorization-server`.
//!
//! Flow: the user opens `GET /oauth/start` on t3loop in a browser, approves access in
//! t3code, and t3code redirects back to `GET /oauth/callback`, where the code is
//! exchanged and the token persisted.

use std::{collections::HashMap, sync::Mutex};

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine as _;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use url::Url;
use uuid::Uuid;

use crate::{config::Config, store::Store, t3::mcp::Credential};

pub const TOKEN_KEY: &str = "t3_token";
const SCOPES: &str = "orchestration:read orchestration:operate";

pub struct OAuth {
    cfg: std::sync::Arc<Config>,
    store: Store,
    credential: Credential,
    http: reqwest::Client,
    pending: Mutex<HashMap<String, Pending>>,
}

struct Pending {
    verifier: String,
    client_id: String,
    redirect_uri: String,
    token_endpoint: String,
    resource: String,
}

#[derive(Deserialize)]
struct ServerMetadata {
    authorization_endpoint: String,
    token_endpoint: String,
    registration_endpoint: Option<String>,
}

impl OAuth {
    pub fn new(cfg: std::sync::Arc<Config>, store: Store, credential: Credential) -> Self {
        Self {
            cfg,
            store,
            credential,
            http: reqwest::Client::new(),
            pending: Mutex::new(HashMap::new()),
        }
    }

    /// Returns the t3code authorization URL to redirect the browser to.
    pub async fn start(&self) -> Result<String> {
        let t3 = &self.cfg.t3.url;
        let meta: ServerMetadata = self
            .get_json(&format!("{t3}/.well-known/oauth-authorization-server"))
            .await?;
        let resource = self
            .get_json::<Value>(&format!("{t3}/.well-known/oauth-protected-resource"))
            .await
            .ok()
            .and_then(|v| v.get("resource").and_then(Value::as_str).map(str::to_owned))
            .unwrap_or_else(|| format!("{t3}/mcp"));

        // t3code advertises endpoints on its own origin; rebase them onto the URLs
        // t3loop (server-side) and the browser (authorize) actually use.
        let token_endpoint = rebase(&meta.token_endpoint, t3)?;
        let authorize = rebase(&meta.authorization_endpoint, self.cfg.t3_browser_url())?;
        let redirect_uri = format!("{}/oauth/callback", self.cfg.browser_url());
        let client_id = self.client_id(&meta, &redirect_uri).await?;

        let verifier = format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple());
        let challenge = base64::engine::general_purpose::URL_SAFE_NO_PAD
            .encode(Sha256::digest(verifier.as_bytes()));
        let state = Uuid::new_v4().simple().to_string();

        let mut url = Url::parse(&authorize)?;
        url.query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("scope", SCOPES)
            .append_pair("state", &state)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("resource", &resource);

        self.pending
            .lock()
            .map_err(|_| anyhow!("poisoned"))?
            .insert(
                state,
                Pending {
                    verifier,
                    client_id,
                    redirect_uri,
                    token_endpoint,
                    resource,
                },
            );
        Ok(url.into())
    }

    pub async fn callback(&self, code: &str, state: &str) -> Result<()> {
        let p = self
            .pending
            .lock()
            .map_err(|_| anyhow!("poisoned"))?
            .remove(state)
            .ok_or_else(|| {
                anyhow!("unknown or expired OAuth state; start again at /oauth/start")
            })?;
        let resp = self
            .http
            .post(&p.token_endpoint)
            .form(&[
                ("grant_type", "authorization_code"),
                ("code", code),
                ("redirect_uri", &p.redirect_uri),
                ("client_id", &p.client_id),
                ("code_verifier", &p.verifier),
                ("resource", &p.resource),
            ])
            .send()
            .await
            .context("token request")?;
        let status = resp.status();
        let body: Value = resp.json().await.context("decoding token response")?;
        if !status.is_success() {
            bail!("token endpoint returned {status}: {body}");
        }
        let token = body
            .get("access_token")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("token response without access_token"))?;
        self.store.kv_set(TOKEN_KEY, token)?;
        self.credential.set(token.to_owned());
        tracing::info!("stored t3code MCP credential obtained via OAuth");
        Ok(())
    }

    async fn client_id(&self, meta: &ServerMetadata, redirect_uri: &str) -> Result<String> {
        let key = format!("oauth_client:{redirect_uri}");
        if let Some(id) = self.store.kv_get(&key)? {
            return Ok(id);
        }
        let endpoint = meta
            .registration_endpoint
            .as_deref()
            .ok_or_else(|| anyhow!("t3code does not support dynamic client registration"))?;
        let resp = self
            .http
            .post(rebase(endpoint, &self.cfg.t3.url)?)
            .json(&json!({
                "client_name": "t3loop",
                "redirect_uris": [redirect_uri],
                "grant_types": ["authorization_code"],
                "response_types": ["code"],
                "token_endpoint_auth_method": "none",
                "scope": SCOPES,
            }))
            .send()
            .await
            .context("client registration")?;
        let status = resp.status();
        let body: Value = resp
            .json()
            .await
            .context("decoding registration response")?;
        if !status.is_success() {
            bail!("client registration returned {status}: {body}");
        }
        let id = body
            .get("client_id")
            .and_then(Value::as_str)
            .ok_or_else(|| anyhow!("registration response without client_id"))?
            .to_owned();
        self.store.kv_set(&key, &id)?;
        Ok(id)
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T> {
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?;
        if !resp.status().is_success() {
            bail!("GET {url}: {}", resp.status());
        }
        resp.json().await.with_context(|| format!("decoding {url}"))
    }
}

/// Keep the path and query of `endpoint` but use the scheme/host/port of `base`.
fn rebase(endpoint: &str, base: &str) -> Result<String> {
    let e = Url::parse(endpoint).with_context(|| format!("parsing {endpoint}"))?;
    let mut out = format!("{base}{}", e.path());
    if let Some(q) = e.query() {
        out.push('?');
        out.push_str(q);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #[test]
    fn rebases_endpoints() {
        assert_eq!(
            super::rebase(
                "http://127.0.0.1:3773/oauth/mcp/token",
                "http://t3code:3773"
            )
            .unwrap(),
            "http://t3code:3773/oauth/mcp/token"
        );
    }
}
