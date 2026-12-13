use std::{
    collections::{HashMap, HashSet},
    fs,
    path::PathBuf,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::Context;
use axum::{
    Form, Json,
    extract::{Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::AppState;

const AUTH_CODE_TTL_SECS: u64 = 300;
const ACCESS_TOKEN_TTL_SECS: u64 = 30 * 86_400;
const REFRESH_TOKEN_TTL_SECS: u64 = 30 * 86_400;
const RATE_LIMIT_WINDOW: Duration = Duration::from_secs(60);
const RATE_LIMIT_MAX_FAILURES: usize = 5;
const OWNER_COOKIE: &str = "__Host-herdr_mcp_owner";
const OWNER_COOKIE_TTL_SECS: u64 = 30 * 86_400;
const CSRF_COOKIE: &str = "__Host-herdr_mcp_csrf";

#[derive(Serialize, Deserialize, Default)]
struct PersistedState {
    clients: HashSet<String>,
    access_tokens: HashMap<String, TokenMeta>,
    refresh_tokens: HashMap<String, RefreshMeta>,
}

#[derive(Clone, Serialize, Deserialize)]
struct TokenMeta {
    expires_at: u64,
}

#[derive(Clone, Serialize, Deserialize)]
struct RefreshMeta {
    client_id: String,
    expires_at: u64,
}

struct AuthCodeEntry {
    client_id: String,
    redirect_uri: String,
    code_challenge: String,
    expires_at: u64,
}

pub struct OAuthStore {
    state_path: PathBuf,
    persisted: PersistedState,
    auth_codes: HashMap<String, AuthCodeEntry>,
    failed_attempts: Vec<Instant>,
}

impl OAuthStore {
    pub fn load_or_init(state_path: PathBuf) -> anyhow::Result<Self> {
        let mut persisted = if state_path.exists() {
            let raw = fs::read_to_string(&state_path)
                .with_context(|| format!("failed reading state file: {}", state_path.display()))?;
            serde_json::from_str::<PersistedState>(&raw)
                .with_context(|| format!("failed parsing state file: {}", state_path.display()))?
        } else {
            PersistedState::default()
        };

        let now = now_unix();
        prune_expired(&mut persisted, now);

        Ok(Self {
            state_path,
            persisted,
            auth_codes: HashMap::new(),
            failed_attempts: Vec::new(),
        })
    }

    #[cfg(test)]
    pub fn new_ephemeral(state_path: PathBuf) -> Self {
        Self {
            state_path,
            persisted: PersistedState::default(),
            auth_codes: HashMap::new(),
            failed_attempts: Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn insert_access_token(&mut self, token: &str) {
        self.persisted.access_tokens.insert(
            token.to_string(),
            TokenMeta {
                expires_at: now_unix() + ACCESS_TOKEN_TTL_SECS,
            },
        );
    }

    pub fn is_valid_access_token(&self, token: &str) -> bool {
        let now = now_unix();
        self.persisted
            .access_tokens
            .get(token)
            .is_some_and(|meta| meta.expires_at > now)
    }

    fn save(&mut self) -> anyhow::Result<()> {
        let now = now_unix();
        prune_expired(&mut self.persisted, now);
        self.auth_codes.retain(|_, entry| entry.expires_at > now);

        write_state_file(&self.state_path, &serde_json::to_vec(&self.persisted)?)?;
        Ok(())
    }

    fn is_rate_limited(&mut self) -> bool {
        let cutoff = Instant::now() - RATE_LIMIT_WINDOW;
        self.failed_attempts.retain(|t| *t >= cutoff);
        self.failed_attempts.len() >= RATE_LIMIT_MAX_FAILURES
    }

    fn record_failure(&mut self) {
        self.failed_attempts.push(Instant::now());
    }
}

pub(crate) fn write_state_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let tmp_path = path.with_extension("json.tmp");
    write_secret_file(&tmp_path, bytes)?;
    fs::rename(&tmp_path, path)
}

fn write_secret_file(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut f = fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(path)?;
        f.write_all(bytes)?;
        f.sync_all()
    }
    #[cfg(not(unix))]
    {
        fs::write(path, bytes)
    }
}

fn prune_expired(state: &mut PersistedState, now: u64) {
    state.access_tokens.retain(|_, meta| meta.expires_at > now);
    state.refresh_tokens.retain(|_, meta| meta.expires_at > now);
}

fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

fn constant_time_eq(a: &str, b: &str) -> bool {
    let a_bytes = a.as_bytes();
    let b_bytes = b.as_bytes();
    a_bytes.len() == b_bytes.len() && bool::from(a_bytes.ct_eq(b_bytes))
}

fn html_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#x27;"),
            _ => out.push(ch),
        }
    }
    out
}

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    rand::rng().fill_bytes(&mut bytes);
    URL_SAFE_NO_PAD.encode(bytes)
}

fn hmac_sha256(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut k = [0u8; BLOCK];
    if key.len() > BLOCK {
        k[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        k[..key.len()].copy_from_slice(key);
    }
    let pad = |b: u8| k.map(|x| x ^ b);
    let inner = Sha256::new()
        .chain_update(pad(0x36))
        .chain_update(msg)
        .finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

fn owner_cookie_sig(admin_secret: &str, expires_at: u64) -> String {
    URL_SAFE_NO_PAD.encode(hmac_sha256(
        admin_secret.as_bytes(),
        format!("herdr-gemini-mcp owner-cookie v1|{expires_at}").as_bytes(),
    ))
}

fn issue_owner_cookie(admin_secret: &str, now: u64) -> String {
    let expires_at = now + OWNER_COOKIE_TTL_SECS;
    format!(
        "{OWNER_COOKIE}={expires_at}.{}; Max-Age={OWNER_COOKIE_TTL_SECS}; Path=/; HttpOnly; Secure; SameSite=Lax",
        owner_cookie_sig(admin_secret, expires_at)
    )
}

fn is_valid_owner_cookie(admin_secret: &str, value: &str, now: u64) -> bool {
    let Some((exp, sig)) = value.split_once('.') else {
        return false;
    };
    let Ok(expires_at) = exp.parse::<u64>() else {
        return false;
    };
    expires_at > now && constant_time_eq(sig, &owner_cookie_sig(admin_secret, expires_at))
}

fn cookie<'a>(headers: &'a HeaderMap, name: &str) -> Option<&'a str> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .flat_map(|v| v.split(';'))
        .filter_map(|pair| pair.trim().split_once('='))
        .find_map(|(k, v)| (k == name).then_some(v))
}

fn has_owner_cookie(headers: &HeaderMap, admin_secret: &str) -> bool {
    cookie(headers, OWNER_COOKIE)
        .is_some_and(|v| is_valid_owner_cookie(admin_secret, v, now_unix()))
}

pub fn is_allowed_google_redirect(uri: &str) -> bool {
    uri.starts_with("https://oauth-redirect.googleusercontent.com/")
        || uri.starts_with("https://oauth-redirect-sandbox.googleusercontent.com/")
        || uri.starts_with("https://oauth-redirect-test.googleusercontent.com/")
}

pub async fn protected_resource_meta(State(state): State<AppState>) -> impl IntoResponse {
    let base = &state.config.public_base_url;
    Json(serde_json::json!({
        "resource": format!("{base}/mcp"),
        "authorization_servers": [base],
        "scopes_supported": ["mcp"]
    }))
}

pub async fn auth_server_meta(State(state): State<AppState>) -> impl IntoResponse {
    let base = &state.config.public_base_url;
    Json(serde_json::json!({
        "issuer": base,
        "authorization_endpoint": format!("{base}/oauth/authorize"),
        "token_endpoint": format!("{base}/oauth/token"),
        "registration_endpoint": format!("{base}/oauth/register"),
        "response_types_supported": ["code"],
        "grant_types_supported": ["authorization_code", "refresh_token"],
        "code_challenge_methods_supported": ["S256"],
        "scopes_supported": ["mcp"]
    }))
}

#[derive(Deserialize)]
pub struct RegisterReq {
    redirect_uris: Vec<String>,
}

pub async fn register_client(
    State(state): State<AppState>,
    Json(req): Json<RegisterReq>,
) -> Result<impl IntoResponse, StatusCode> {
    if req.redirect_uris.is_empty()
        || !req
            .redirect_uris
            .iter()
            .all(|u| is_allowed_google_redirect(u))
    {
        return Err(StatusCode::BAD_REQUEST);
    }

    let client_id = format!("gemini-{}", random_token());
    {
        let mut store = state.oauth.write().await;
        store.persisted.clients.insert(client_id.clone());
        store
            .save()
            .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    }

    Ok((
        StatusCode::CREATED,
        Json(serde_json::json!({
            "client_id": client_id,
            "redirect_uris": req.redirect_uris,
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "token_endpoint_auth_method": "none"
        })),
    ))
}

#[derive(Deserialize)]
pub struct AuthorizeQuery {
    client_id: String,
    redirect_uri: String,
    state: String,
    code_challenge: String,
    code_challenge_method: Option<String>,
}

pub async fn authorize_form(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(q): Query<AuthorizeQuery>,
) -> Result<Response, StatusCode> {
    if !is_allowed_google_redirect(&q.redirect_uri)
        || q.code_challenge_method.as_deref() != Some("S256")
        || q.code_challenge.is_empty()
        || !state
            .oauth
            .read()
            .await
            .persisted
            .clients
            .contains(&q.client_id)
    {
        return Err(StatusCode::BAD_REQUEST);
    }

    let secret_field = if has_owner_cookie(&headers, &state.config.admin_secret) {
        "<p>Signed in as owner.</p>"
    } else {
        r#"<label>Admin Secret: <input type="password" name="secret" autofocus /></label>"#
    };
    let csrf = random_token();
    let page = Html(format!(
        r#"<!doctype html><html><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1"><title>Authorize Herdr MCP</title></head><body>
        <h3>Authorize Herdr MCP</h3>
        <form method="post" action="/oauth/authorize">
          <input type="hidden" name="client_id" value="{}" />
          <input type="hidden" name="redirect_uri" value="{}" />
          <input type="hidden" name="state" value="{}" />
          <input type="hidden" name="code_challenge" value="{}" />
          <input type="hidden" name="csrf_token" value="{csrf}" />
          {secret_field}
          <button type="submit" autofocus>Approve</button>
        </form></body></html>"#,
        html_escape(&q.client_id),
        html_escape(&q.redirect_uri),
        html_escape(&q.state),
        html_escape(&q.code_challenge),
    ));
    let csrf_cookie = HeaderValue::from_str(&format!(
        "{CSRF_COOKIE}={csrf}; Path=/; HttpOnly; Secure; SameSite=Strict"
    ))
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(([(header::SET_COOKIE, csrf_cookie)], page).into_response())
}

#[derive(Deserialize)]
pub struct AuthorizeSubmit {
    client_id: String,
    redirect_uri: String,
    state: String,
    code_challenge: String,
    csrf_token: String,
    secret: Option<String>,
}

pub async fn authorize_submit(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<AuthorizeSubmit>,
) -> Result<Response, StatusCode> {
    if !is_allowed_google_redirect(&form.redirect_uri) || form.code_challenge.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }

    let mut store = state.oauth.write().await;
    if !store.persisted.clients.contains(&form.client_id) {
        return Err(StatusCode::BAD_REQUEST);
    }
    if !cookie(&headers, CSRF_COOKIE).is_some_and(|c| constant_time_eq(c, &form.csrf_token)) {
        return Err(StatusCode::FORBIDDEN);
    }
    let set_owner_cookie = if has_owner_cookie(&headers, &state.config.admin_secret) {
        None
    } else {
        if store.is_rate_limited() {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        if !form
            .secret
            .as_deref()
            .is_some_and(|s| constant_time_eq(s, &state.config.admin_secret))
        {
            store.record_failure();
            return Err(StatusCode::FORBIDDEN);
        }
        Some(
            HeaderValue::from_str(&issue_owner_cookie(&state.config.admin_secret, now_unix()))
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?,
        )
    };

    let code = random_token();
    store.auth_codes.insert(
        code.clone(),
        AuthCodeEntry {
            client_id: form.client_id,
            redirect_uri: form.redirect_uri.clone(),
            code_challenge: form.code_challenge,
            expires_at: now_unix() + AUTH_CODE_TTL_SECS,
        },
    );

    let sep = if form.redirect_uri.contains('?') {
        '&'
    } else {
        '?'
    };
    let redirect = Redirect::to(&format!(
        "{}{}code={}&state={}",
        form.redirect_uri,
        sep,
        urlencoding::encode(&code),
        urlencoding::encode(&form.state),
    ));
    Ok(match set_owner_cookie {
        Some(c) => ([(header::SET_COOKIE, c)], redirect).into_response(),
        None => redirect.into_response(),
    })
}

#[derive(Deserialize)]
pub struct TokenReq {
    grant_type: String,
    code: Option<String>,
    redirect_uri: Option<String>,
    client_id: Option<String>,
    code_verifier: Option<String>,
    refresh_token: Option<String>,
}

#[derive(Serialize)]
struct TokenRes {
    access_token: String,
    token_type: &'static str,
    expires_in: u64,
    refresh_token: String,
    scope: &'static str,
}

pub async fn token_exchange(
    State(state): State<AppState>,
    Form(req): Form<TokenReq>,
) -> Result<Response, StatusCode> {
    let mut store = state.oauth.write().await;
    let now = now_unix();

    match req.grant_type.as_str() {
        "authorization_code" => {
            let (Some(code), Some(verifier), Some(redirect_uri), Some(client_id)) =
                (req.code, req.code_verifier, req.redirect_uri, req.client_id)
            else {
                return Err(StatusCode::BAD_REQUEST);
            };
            let entry = store
                .auth_codes
                .remove(&code)
                .ok_or(StatusCode::BAD_REQUEST)?;
            if entry.expires_at <= now
                || entry.client_id != client_id
                || entry.redirect_uri != redirect_uri
            {
                return Err(StatusCode::BAD_REQUEST);
            }
            let expected = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
            if !constant_time_eq(&expected, &entry.code_challenge) {
                return Err(StatusCode::BAD_REQUEST);
            }

            let access_token = random_token();
            let refresh_token = random_token();
            store.persisted.access_tokens.insert(
                access_token.clone(),
                TokenMeta {
                    expires_at: now + ACCESS_TOKEN_TTL_SECS,
                },
            );
            store.persisted.refresh_tokens.insert(
                refresh_token.clone(),
                RefreshMeta {
                    client_id,
                    expires_at: now + REFRESH_TOKEN_TTL_SECS,
                },
            );
            store
                .save()
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

            Ok(Json(TokenRes {
                access_token,
                token_type: "Bearer",
                expires_in: ACCESS_TOKEN_TTL_SECS,
                refresh_token,
                scope: "mcp",
            })
            .into_response())
        }
        "refresh_token" => {
            let Some(rt) = req.refresh_token else {
                return Err(StatusCode::BAD_REQUEST);
            };
            let Some(meta) = store.persisted.refresh_tokens.get(&rt) else {
                return Err(StatusCode::UNAUTHORIZED);
            };
            if meta.expires_at <= now
                || req
                    .client_id
                    .as_ref()
                    .is_some_and(|req_client_id| req_client_id != &meta.client_id)
            {
                return Err(StatusCode::UNAUTHORIZED);
            }

            let access_token = random_token();
            store.persisted.access_tokens.insert(
                access_token.clone(),
                TokenMeta {
                    expires_at: now + ACCESS_TOKEN_TTL_SECS,
                },
            );
            store
                .save()
                .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;

            Ok(Json(TokenRes {
                access_token,
                token_type: "Bearer",
                expires_in: ACCESS_TOKEN_TTL_SECS,
                refresh_token: rt,
                scope: "mcp",
            })
            .into_response())
        }
        _ => Err(StatusCode::BAD_REQUEST),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_redirect_allows_expected_origins_only() {
        assert!(is_allowed_google_redirect(
            "https://oauth-redirect.googleusercontent.com/r/abc"
        ));
        assert!(is_allowed_google_redirect(
            "https://oauth-redirect-sandbox.googleusercontent.com/r/abc"
        ));
        assert!(is_allowed_google_redirect(
            "https://oauth-redirect-test.googleusercontent.com/r/abc"
        ));
        assert!(!is_allowed_google_redirect("https://evil.example/cb"));
        assert!(!is_allowed_google_redirect(
            "https://oauth-redirect.googleusercontent.com.evil.example/cb"
        ));
    }

    #[test]
    fn html_escape_neutralizes_attribute_breakout() {
        assert_eq!(
            html_escape(r#"a" onclick="alert(1)&<>"#),
            "a&quot; onclick=&quot;alert(1)&amp;&lt;&gt;"
        );
    }

    #[test]
    fn hmac_sha256_matches_rfc4231_vectors() {
        let hex = |b: [u8; 32]| b.iter().map(|x| format!("{x:02x}")).collect::<String>();
        assert_eq!(
            hex(hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn owner_cookie_rejects_expired_and_other_secret() {
        let now = now_unix();
        let set_cookie = issue_owner_cookie("s1", now);
        let value = set_cookie
            .split(';')
            .next()
            .unwrap()
            .split_once('=')
            .unwrap()
            .1;
        assert!(is_valid_owner_cookie("s1", value, now));
        assert!(!is_valid_owner_cookie("s2", value, now));
        assert!(!is_valid_owner_cookie(
            "s1",
            value,
            now + OWNER_COOKIE_TTL_SECS + 1
        ));
    }

    #[test]
    fn constant_time_eq_checks_length_and_bytes() {
        assert!(constant_time_eq("secret-1", "secret-1"));
        assert!(!constant_time_eq("secret-1", "secret-2"));
        assert!(!constant_time_eq("secret-1", "secret-10"));
    }

    #[test]
    fn persisted_state_roundtrip_and_expiry() {
        let dir = std::env::temp_dir().join(format!("herdr-mcp-test-{}", random_token()));
        let path = dir.join("oauth-state.json");

        let mut store = OAuthStore::new_ephemeral(path.clone());
        store.persisted.clients.insert("client-a".into());
        store.persisted.access_tokens.insert(
            "valid-tok".into(),
            TokenMeta {
                expires_at: now_unix() + 60,
            },
        );
        store
            .persisted
            .access_tokens
            .insert("expired-tok".into(), TokenMeta { expires_at: 1 });
        store.save().expect("save succeeds");

        let reloaded = OAuthStore::load_or_init(path).expect("reload succeeds");
        assert!(reloaded.persisted.clients.contains("client-a"));
        assert!(reloaded.is_valid_access_token("valid-tok"));
        assert!(!reloaded.is_valid_access_token("expired-tok"));

        let _ = fs::remove_dir_all(dir);
    }
}
