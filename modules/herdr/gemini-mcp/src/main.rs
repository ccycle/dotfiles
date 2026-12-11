mod oauth;
mod tools;

use std::{collections::HashMap, net::SocketAddr, path::PathBuf, sync::Arc};

use anyhow::Context;
use axum::{
    Router,
    extract::{Request, State},
    http::{HeaderMap, HeaderValue, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::{get, post},
};
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use tokio::sync::RwLock;
use tokio_util::sync::CancellationToken;

#[derive(Clone)]
pub struct AppConfig {
    pub public_base_url: String,
    pub admin_secret: String,
    pub workspaces: HashMap<String, tools::WorkspaceConfig>,
}

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub oauth: Arc<RwLock<oauth::OAuthStore>>,
}

fn read_required_env(name: &str) -> anyhow::Result<String> {
    let val = std::env::var(name).with_context(|| format!("missing required env var: {name}"))?;
    let trimmed = val.trim();
    anyhow::ensure!(!trimmed.is_empty(), "env var {name} must not be empty");
    Ok(trimmed.to_string())
}

fn read_admin_secret() -> anyhow::Result<String> {
    if let Ok(path) = std::env::var("MCP_ADMIN_SECRET_FILE") {
        let trimmed_path = path.trim();
        anyhow::ensure!(!trimmed_path.is_empty(), "MCP_ADMIN_SECRET_FILE must not be empty");
        let raw = std::fs::read_to_string(trimmed_path)
            .with_context(|| format!("failed reading MCP_ADMIN_SECRET_FILE: {trimmed_path}"))?;
        let secret = raw.trim_end_matches(&['\r', '\n'][..]).to_string();
        anyhow::ensure!(!secret.is_empty(), "secret file {trimmed_path} is empty");
        return Ok(secret);
    }
    read_required_env("MCP_ADMIN_SECRET")
}

fn parse_workspaces(
    raw_workspaces: &str,
    raw_verify: Option<&str>,
) -> anyhow::Result<HashMap<String, tools::WorkspaceConfig>> {
    let mut verify_map: HashMap<String, tools::VerifyProfile> = HashMap::new();
    if let Some(spec) = raw_verify {
        for pair in spec.split(',').map(str::trim).filter(|s| !s.is_empty()) {
            let (name, kind) = pair
                .split_once('=')
                .with_context(|| format!("invalid HERDR_VERIFY_PROFILES entry: {pair}"))?;
            let profile = tools::VerifyProfile::parse(kind.trim())?;
            verify_map.insert(name.trim().to_string(), profile);
        }
    }

    let mut out = HashMap::new();
    for pair in raw_workspaces.split(',').map(str::trim).filter(|s| !s.is_empty()) {
        let (name, path) = pair
            .split_once('=')
            .with_context(|| format!("invalid HERDR_ALLOWED_WORKSPACES entry: {pair}"))?;
        let name = name.trim().to_string();
        let path = PathBuf::from(path.trim());
        anyhow::ensure!(path.is_absolute(), "workspace path must be absolute: {}", path.display());
        let verify_profile = verify_map
            .remove(&name)
            .with_context(|| format!("missing verify profile in HERDR_VERIFY_PROFILES for workspace: {name}"))?;
        out.insert(
            name,
            tools::WorkspaceConfig {
                root: path,
                verify_profile,
            },
        );
    }
    anyhow::ensure!(!out.is_empty(), "HERDR_ALLOWED_WORKSPACES must list at least one workspace");
    Ok(out)
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(std::env::var("RUST_LOG").unwrap_or_else(|_| "info".into()))
        .with_writer(std::io::stderr)
        .init();

    let public_base_url = read_required_env("PUBLIC_BASE_URL")?
        .trim_end_matches('/')
        .to_string();
    let admin_secret = read_admin_secret()?;
    let bind_addr: SocketAddr = read_required_env("MCP_BIND_ADDR")?
        .parse()
        .context("invalid MCP_BIND_ADDR socket address")?;
    let state_path = PathBuf::from(read_required_env("MCP_STATE_PATH")?);
    let raw_workspaces = read_required_env("HERDR_ALLOWED_WORKSPACES")?;
    let raw_verify = std::env::var("HERDR_VERIFY_PROFILES").ok();
    let workspaces = parse_workspaces(&raw_workspaces, raw_verify.as_deref())?;

    let oauth_store = oauth::OAuthStore::load_or_init(state_path)?;
    let state = AppState {
        config: Arc::new(AppConfig {
            public_base_url,
            admin_secret,
            workspaces: workspaces.clone(),
        }),
        oauth: Arc::new(RwLock::new(oauth_store)),
    };

    let app = build_router(state);

    tracing::info!("Listening on http://{bind_addr}");
    let listener = tokio::net::TcpListener::bind(bind_addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}

fn extract_public_host(public_base_url: &str) -> Option<String> {
    let uri: http::Uri = public_base_url.parse().ok()?;
    uri.authority().map(|a| a.as_str().to_string())
}

fn build_router(state: AppState) -> Router {
    let ct = CancellationToken::new();
    let workspaces_arc = Arc::new(state.config.workspaces.clone());
    let mut allowed_hosts = vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ];
    if let Some(public_host) = extract_public_host(&state.config.public_base_url) {
        allowed_hosts.push(public_host);
    }

    let mut session_manager = LocalSessionManager::default();
    session_manager.session_config.sse_retry = None;
    let mcp_service = StreamableHttpService::new(
        move || Ok(tools::HerdrTools::new(workspaces_arc.clone())),
        session_manager.into(),
        StreamableHttpServerConfig::default()
            .with_allowed_hosts(allowed_hosts)
            .with_sse_retry(None)
            .with_cancellation_token(ct.child_token()),
    );

    let mcp_router = Router::new()
        .nest_service("/mcp", mcp_service)
        .layer(middleware::from_fn_with_state(state.clone(), require_bearer));

    Router::new()
        .route("/.well-known/oauth-protected-resource", get(oauth::protected_resource_meta))
        .route("/.well-known/oauth-authorization-server", get(oauth::auth_server_meta))
        .route("/oauth/register", post(oauth::register_client))
        .route("/oauth/authorize", get(oauth::authorize_form).post(oauth::authorize_submit))
        .route("/oauth/token", post(oauth::token_exchange))
        .merge(mcp_router)
        .with_state(state)
}

fn unauthorized_response(public_base_url: &str) -> Response {
    let mut res = StatusCode::UNAUTHORIZED.into_response();
    let header_val = format!(
        "Bearer resource_metadata=\"{public_base_url}/.well-known/oauth-protected-resource\""
    );
    if let Ok(hv) = HeaderValue::from_str(&header_val) {
        res.headers_mut().insert(http::header::WWW_AUTHENTICATE, hv);
    }
    res
}

async fn require_bearer(
    State(state): State<AppState>,
    headers: HeaderMap,
    req: Request,
    next: Next,
) -> Response {
    let token = headers
        .get(http::header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "));

    let Some(token) = token else {
        return unauthorized_response(&state.config.public_base_url);
    };

    let valid = {
        let store = state.oauth.read().await;
        store.is_valid_access_token(token)
    };
    if valid {
        next.run(req).await
    } else {
        unauthorized_response(&state.config.public_base_url)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Body;
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    use sha2::{Digest, Sha256};
    use tower::Service;

    async fn send(app: &mut Router, req: Request) -> Response {
        std::future::poll_fn(|cx| <Router as Service<Request>>::poll_ready(app, cx))
            .await
            .unwrap();
        <Router as Service<Request>>::call(app, req).await.unwrap()
    }

    fn test_state(dir: &std::path::Path) -> AppState {
        let mut workspaces = HashMap::new();
        workspaces.insert(
            "demo".into(),
            tools::WorkspaceConfig {
                root: dir.to_path_buf(),
                verify_profile: tools::VerifyProfile::None,
            },
        );
        AppState {
            config: Arc::new(AppConfig {
                public_base_url: "https://host.tailnet.ts.net".into(),
                admin_secret: "test-admin-secret".into(),
                workspaces,
            }),
            oauth: Arc::new(RwLock::new(oauth::OAuthStore::new_ephemeral(
                dir.join("oauth-state.json"),
            ))),
        }
    }

    #[tokio::test]
    async fn mcp_rejects_unauthenticated_with_resource_metadata_header() {
        let dir = std::env::temp_dir().join(format!("herdr-mcp-unauth-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = build_router(test_state(&dir));

        let req = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header("content-type", "application/json")
            .body(Body::from("{}"))
            .unwrap();
        let res = send(&mut app, req).await;
        assert_eq!(res.status(), StatusCode::UNAUTHORIZED);
        let www_auth = res
            .headers()
            .get(http::header::WWW_AUTHENTICATE)
            .unwrap()
            .to_str()
            .unwrap();
        assert_eq!(
            www_auth,
            r#"Bearer resource_metadata="https://host.tailnet.ts.net/.well-known/oauth-protected-resource""#
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn oauth_dcr_pkce_refresh_and_mcp_gate() {
        let dir = std::env::temp_dir().join(format!("herdr-mcp-flow-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = build_router(test_state(&dir));

        let redirect_uri = "https://oauth-redirect.googleusercontent.com/r/project";
        let reg_req = Request::builder()
            .method("POST")
            .uri("/oauth/register")
            .header("content-type", "application/json")
            .body(Body::from(
                serde_json::json!({ "redirect_uris": [redirect_uri] }).to_string(),
            ))
            .unwrap();
        let reg_res = send(&mut app, reg_req).await;
        assert_eq!(reg_res.status(), StatusCode::CREATED);
        let reg_bytes = axum::body::to_bytes(reg_res.into_body(), 16_384).await.unwrap();
        let reg_json: serde_json::Value = serde_json::from_slice(&reg_bytes).unwrap();
        let client_id = reg_json["client_id"].as_str().unwrap().to_string();

        let verifier = "pkce-verifier-value-with-sufficient-entropy-0123456789";
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));

        let form_body = format!(
            "client_id={}&redirect_uri={}&state=xyz&code_challenge={}&secret=wrong",
            urlencoding::encode(&client_id),
            urlencoding::encode(redirect_uri),
            urlencoding::encode(&challenge),
        );
        let bad_auth = send(
            &mut app,
            Request::builder()
                .method("POST")
                .uri("/oauth/authorize")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(form_body))
                .unwrap(),
        )
        .await;
        assert_eq!(bad_auth.status(), StatusCode::FORBIDDEN);

        let ok_body = format!(
            "client_id={}&redirect_uri={}&state=xyz&code_challenge={}&secret=test-admin-secret",
            urlencoding::encode(&client_id),
            urlencoding::encode(redirect_uri),
            urlencoding::encode(&challenge),
        );
        let ok_auth = send(
            &mut app,
            Request::builder()
                .method("POST")
                .uri("/oauth/authorize")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(ok_body))
                .unwrap(),
        )
        .await;
        assert_eq!(ok_auth.status(), StatusCode::SEE_OTHER);
        let location = ok_auth
            .headers()
            .get(http::header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap();
        let code = location
            .split("code=")
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap()
            .to_string();

        let tok_body = format!(
            "grant_type=authorization_code&code={}&redirect_uri={}&client_id={}&code_verifier={}",
            urlencoding::encode(&code),
            urlencoding::encode(redirect_uri),
            urlencoding::encode(&client_id),
            urlencoding::encode(verifier),
        );
        let tok_res = send(
            &mut app,
            Request::builder()
                .method("POST")
                .uri("/oauth/token")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(tok_body))
                .unwrap(),
        )
        .await;
        assert_eq!(tok_res.status(), StatusCode::OK);
        let tok_bytes = axum::body::to_bytes(tok_res.into_body(), 16_384).await.unwrap();
        let tok_json: serde_json::Value = serde_json::from_slice(&tok_bytes).unwrap();
        let access_token = tok_json["access_token"].as_str().unwrap().to_string();

        let mcp_res = send(
            &mut app,
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("host", "host.tailnet.ts.net")
                .header("authorization", format!("Bearer {access_token}"))
                .header("content-type", "application/json")
                .header("accept", "application/json, text/event-stream")
                .body(Body::from(
                    serde_json::json!({
                        "jsonrpc": "2.0",
                        "id": 1,
                        "method": "initialize",
                        "params": {
                            "protocolVersion": "2025-03-26",
                            "capabilities": {},
                            "clientInfo": { "name": "test", "version": "0.1" }
                        }
                    })
                    .to_string(),
                ))
                .unwrap(),
        )
        .await;
        let mcp_status = mcp_res.status();
        let mcp_body = axum::body::to_bytes(mcp_res.into_body(), 16_384).await.unwrap();
        assert_ne!(mcp_status, StatusCode::UNAUTHORIZED);
        assert!(
            mcp_status.is_success(),
            "unexpected /mcp status {mcp_status}: {}",
            String::from_utf8_lossy(&mcp_body)
        );

        let bad_host_res = send(
            &mut app,
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("host", "evil.example")
                .header("authorization", format!("Bearer {access_token}"))
                .header("content-type", "application/json")
                .header("accept", "application/json, text/event-stream")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await;
        assert_eq!(bad_host_res.status(), StatusCode::FORBIDDEN);

        let _ = std::fs::remove_dir_all(dir);
    }
}
