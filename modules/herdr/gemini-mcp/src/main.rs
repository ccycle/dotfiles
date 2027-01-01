mod oauth;
mod session_store;
mod tools;
mod workspaces;

use std::{net::SocketAddr, path::PathBuf, sync::Arc};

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
    pub workspaces: workspaces::WorkspacesFile,
    pub scripts: tools::ScriptPaths,
    pub shell: tools::ShellConfig,
    pub forgejo_token_file: PathBuf,
}

#[derive(Clone)]
pub struct AppState {
    pub config: Arc<AppConfig>,
    pub oauth: Arc<RwLock<oauth::OAuthStore>>,
    pub sessions: Arc<session_store::FileSessionStore>,
}

fn read_required_env(name: &str) -> anyhow::Result<String> {
    let val = std::env::var(name).with_context(|| format!("missing required env var: {name}"))?;
    let trimmed = val.trim();
    anyhow::ensure!(!trimmed.is_empty(), "env var {name} must not be empty");
    Ok(trimmed.to_string())
}

fn read_required_abs_path(name: &str) -> anyhow::Result<PathBuf> {
    let path = PathBuf::from(read_required_env(name)?);
    anyhow::ensure!(
        path.is_absolute(),
        "env var {name} must be an absolute path: {}",
        path.display()
    );
    Ok(path)
}

fn read_required_bool(name: &str) -> anyhow::Result<bool> {
    match read_required_env(name)?.as_str() {
        "1" => Ok(true),
        "0" => Ok(false),
        other => anyhow::bail!("env var {name} must be 0 or 1: {other}"),
    }
}

fn read_admin_secret() -> anyhow::Result<String> {
    if let Ok(path) = std::env::var("MCP_ADMIN_SECRET_FILE") {
        let trimmed_path = path.trim();
        anyhow::ensure!(
            !trimmed_path.is_empty(),
            "MCP_ADMIN_SECRET_FILE must not be empty"
        );
        let raw = std::fs::read_to_string(trimmed_path)
            .with_context(|| format!("failed reading MCP_ADMIN_SECRET_FILE: {trimmed_path}"))?;
        let secret = raw.trim_end_matches(&['\r', '\n'][..]).to_string();
        anyhow::ensure!(!secret.is_empty(), "secret file {trimmed_path} is empty");
        return Ok(secret);
    }
    read_required_env("MCP_ADMIN_SECRET")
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
    let session_store_path = read_required_abs_path("MCP_SESSION_STORE_PATH")?;
    let workspaces_path = read_required_abs_path("HERDR_WORKSPACES_FILE")?;
    let home = read_required_abs_path("HOME")?;
    let forgejo_token_file = read_required_abs_path("MCP_FORGEJO_TOKEN_FILE")?;
    let scripts = tools::ScriptPaths {
        dispatch: read_required_abs_path("HERDR_DISPATCH_SCRIPT")?,
        signing_ready: read_required_abs_path("FORGEJO_SIGNING_READY_SCRIPT")?,
    };
    let shell = tools::ShellConfig::new(
        read_required_bool("MCP_ENABLE_SHELL_TOOL")?,
        &home,
        &workspaces_path,
    );
    let workspaces = workspaces::WorkspacesFile {
        path: workspaces_path,
        home,
        denied_paths: shell.denied_paths.clone(),
    };
    let loaded = workspaces.load()?;
    tracing::info!(
        "loaded {} workspace(s) from {}",
        loaded.len(),
        workspaces.path.display()
    );

    let oauth_store = oauth::OAuthStore::load_or_init(state_path)?;
    let state = AppState {
        config: Arc::new(AppConfig {
            public_base_url,
            admin_secret,
            workspaces,
            scripts,
            shell,
            forgejo_token_file,
        }),
        oauth: Arc::new(RwLock::new(oauth_store)),
        sessions: Arc::new(session_store::FileSessionStore::load_or_init(
            session_store_path,
        )?),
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
    build_router_with_access_log(state, Arc::new(|line| tracing::info!("{line}")))
}

type AccessLogSink = Arc<dyn Fn(String) + Send + Sync>;

fn build_router_with_access_log(state: AppState, access_log: AccessLogSink) -> Router {
    let ct = CancellationToken::new();
    let workspaces_arc = Arc::new(state.config.workspaces.clone());
    let scripts_arc = Arc::new(state.config.scripts.clone());
    let shell_arc = Arc::new(state.config.shell.clone());
    let forgejo_token_file_arc = Arc::new(state.config.forgejo_token_file.clone());
    let mut allowed_hosts = vec![
        "localhost".to_string(),
        "127.0.0.1".to_string(),
        "::1".to_string(),
    ];
    if let Some(public_host) = extract_public_host(&state.config.public_base_url) {
        allowed_hosts.push(public_host);
    }

    let mut mcp_config = StreamableHttpServerConfig::default()
        .with_allowed_hosts(allowed_hosts)
        .with_sse_retry(None)
        .with_cancellation_token(ct.child_token());
    mcp_config.session_store = Some(state.sessions.clone());

    let mut session_manager = LocalSessionManager::default();
    session_manager.session_config.sse_retry = None;
    let mcp_service = StreamableHttpService::new(
        move || {
            Ok(tools::HerdrTools::new(
                workspaces_arc.clone(),
                scripts_arc.clone(),
                shell_arc.clone(),
                forgejo_token_file_arc.clone(),
            ))
        },
        session_manager.into(),
        mcp_config,
    );

    let mcp_router =
        Router::new()
            .nest_service("/mcp", mcp_service)
            .layer(middleware::from_fn_with_state(
                state.clone(),
                require_bearer,
            ));

    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route(
            "/.well-known/oauth-protected-resource",
            get(oauth::protected_resource_meta),
        )
        .route(
            "/.well-known/oauth-authorization-server",
            get(oauth::auth_server_meta),
        )
        .route("/oauth/register", post(oauth::register_client))
        .route(
            "/oauth/authorize",
            get(oauth::authorize_form).post(oauth::authorize_submit),
        )
        .route("/oauth/token", post(oauth::token_exchange))
        .merge(mcp_router)
        .with_state(state)
        .layer(middleware::from_fn_with_state(access_log, log_http_access))
}

const MAX_LOGGED_ACCEPT_CHARS: usize = 200;
const LOGGED_SESSION_ID_PREFIX_CHARS: usize = 8;

struct AccessLogEntry {
    method: String,
    path: String,
    has_authorization: bool,
    session_id_prefix: Option<String>,
    accept: Option<String>,
}

impl AccessLogEntry {
    fn from_request(req: &Request) -> Self {
        let headers = req.headers();
        Self {
            method: req.method().to_string(),
            path: req.uri().path().to_string(),
            has_authorization: headers.contains_key(http::header::AUTHORIZATION),
            session_id_prefix: session_id_prefix(headers),
            accept: headers.get(http::header::ACCEPT).map(|v| {
                String::from_utf8_lossy(v.as_bytes())
                    .chars()
                    .take(MAX_LOGGED_ACCEPT_CHARS)
                    .collect()
            }),
        }
    }
}

impl AccessLogEntry {
    fn line(&self, res: &Response) -> String {
        format!(
            "http access method={} path={:?} authorization_present={} session_id_present={} session_id_prefix={:?} accept={:?} status={}",
            self.method,
            self.path,
            self.has_authorization,
            self.session_id_prefix.is_some(),
            self.session_id_prefix
                .clone()
                .or_else(|| session_id_prefix(res.headers())),
            self.accept,
            res.status().as_u16()
        )
    }
}

fn session_id_prefix(headers: &HeaderMap) -> Option<String> {
    headers.get("mcp-session-id").map(|v| {
        String::from_utf8_lossy(v.as_bytes())
            .chars()
            .take(LOGGED_SESSION_ID_PREFIX_CHARS)
            .collect()
    })
}

async fn log_http_access(State(sink): State<AccessLogSink>, req: Request, next: Next) -> Response {
    let entry = AccessLogEntry::from_request(&req);
    let res = next.run(req).await;
    sink(entry.line(&res));
    res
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
        let workspaces = workspaces::WorkspacesFile {
            path: dir.join("workspaces.toml"),
            home: dir.to_path_buf(),
            denied_paths: Vec::new(),
        };
        AppState {
            config: Arc::new(AppConfig {
                public_base_url: "https://host.tailnet.ts.net".into(),
                admin_secret: "test-admin-secret".into(),
                workspaces,
                scripts: tools::ScriptPaths {
                    dispatch: "/nonexistent/dispatch.sh".into(),
                    signing_ready: "/nonexistent/signing-ready.sh".into(),
                },
                shell: tools::ShellConfig {
                    enabled: false,
                    denied_paths: Vec::new(),
                },
                forgejo_token_file: "/nonexistent/agent-forgejo-token".into(),
            }),
            oauth: Arc::new(RwLock::new(oauth::OAuthStore::new_ephemeral(
                dir.join("oauth-state.json"),
            ))),
            sessions: Arc::new(
                session_store::FileSessionStore::load_or_init(dir.join("sessions.json")).unwrap(),
            ),
        }
    }

    async fn get_form(app: &mut Router, uri: &str, cookie: Option<&str>) -> (String, String) {
        let mut req = Request::builder().method("GET").uri(uri);
        if let Some(cookie) = cookie {
            req = req.header("cookie", cookie);
        }
        let res = send(app, req.body(Body::empty()).unwrap()).await;
        assert_eq!(res.status(), StatusCode::OK);
        let csrf_cookie = res
            .headers()
            .get(http::header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        let html = axum::body::to_bytes(res.into_body(), 16_384).await.unwrap();
        (String::from_utf8(html.to_vec()).unwrap(), csrf_cookie)
    }

    fn code_from(res: &Response) -> String {
        let location = res
            .headers()
            .get(http::header::LOCATION)
            .unwrap()
            .to_str()
            .unwrap();
        location
            .split("code=")
            .nth(1)
            .unwrap()
            .split('&')
            .next()
            .unwrap()
            .to_string()
    }

    #[tokio::test]
    async fn healthz_is_unauthenticated() {
        let dir = std::env::temp_dir().join(format!("herdr-mcp-healthz-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = build_router(test_state(&dir));
        let res = send(
            &mut app,
            Request::builder()
                .uri("/healthz")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        assert_eq!(res.status(), StatusCode::OK);
        assert_eq!(
            &axum::body::to_bytes(res.into_body(), 64).await.unwrap()[..],
            b"ok"
        );
        let _ = std::fs::remove_dir_all(dir);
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
        let reg_bytes = axum::body::to_bytes(reg_res.into_body(), 16_384)
            .await
            .unwrap();
        let reg_json: serde_json::Value = serde_json::from_slice(&reg_bytes).unwrap();
        let client_id = reg_json["client_id"].as_str().unwrap().to_string();

        let verifier = "pkce-verifier-value-with-sufficient-entropy-0123456789";
        let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
        let authorize_query = format!(
            "/oauth/authorize?client_id={}&redirect_uri={}&state=xyz&code_challenge={}&code_challenge_method=S256",
            urlencoding::encode(&client_id),
            urlencoding::encode(redirect_uri),
            urlencoding::encode(&challenge),
        );
        let submit = |csrf: &str, cookies: String, secret: Option<&str>| {
            let mut body = format!(
                "client_id={}&redirect_uri={}&state=xyz&code_challenge={}&csrf_token={}",
                urlencoding::encode(&client_id),
                urlencoding::encode(redirect_uri),
                urlencoding::encode(&challenge),
                urlencoding::encode(csrf),
            );
            if let Some(secret) = secret {
                body.push_str(&format!("&secret={}", urlencoding::encode(secret)));
            }
            Request::builder()
                .method("POST")
                .uri("/oauth/authorize")
                .header("content-type", "application/x-www-form-urlencoded")
                .header("cookie", cookies)
                .body(Body::from(body))
                .unwrap()
        };

        let (form_html, csrf_cookie) = get_form(&mut app, &authorize_query, None).await;
        assert!(form_html.contains(r#"name="secret""#));
        let csrf = csrf_cookie.split_once('=').unwrap().1.to_string();
        assert!(form_html.contains(&format!(r#"name="csrf_token" value="{csrf}""#)));

        let bad_secret = send(&mut app, submit(&csrf, csrf_cookie.clone(), Some("wrong"))).await;
        assert_eq!(bad_secret.status(), StatusCode::FORBIDDEN);

        let csrf_mismatch = send(
            &mut app,
            submit(
                "forged-token",
                csrf_cookie.clone(),
                Some("test-admin-secret"),
            ),
        )
        .await;
        assert_eq!(csrf_mismatch.status(), StatusCode::FORBIDDEN);

        let no_csrf_cookie = send(
            &mut app,
            submit(&csrf, String::new(), Some("test-admin-secret")),
        )
        .await;
        assert_eq!(no_csrf_cookie.status(), StatusCode::FORBIDDEN);

        let ok_auth = send(
            &mut app,
            submit(&csrf, csrf_cookie.clone(), Some("test-admin-secret")),
        )
        .await;
        assert_eq!(ok_auth.status(), StatusCode::SEE_OTHER);
        let owner_set_cookie = ok_auth
            .headers()
            .get(http::header::SET_COOKIE)
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        for attr in ["HttpOnly", "Secure", "SameSite=Lax"] {
            assert!(
                owner_set_cookie.contains(attr),
                "owner cookie lacks {attr}: {owner_set_cookie}"
            );
        }
        let owner_cookie = owner_set_cookie.split(';').next().unwrap().to_string();
        let _ = code_from(&ok_auth);

        let (one_click_html, csrf_cookie) =
            get_form(&mut app, &authorize_query, Some(&owner_cookie)).await;
        assert!(!one_click_html.contains(r#"name="secret""#));
        let csrf = csrf_cookie.split_once('=').unwrap().1.to_string();

        let one_click_forged = send(
            &mut app,
            submit(
                "forged-token",
                format!("{owner_cookie}; {csrf_cookie}"),
                None,
            ),
        )
        .await;
        assert_eq!(one_click_forged.status(), StatusCode::FORBIDDEN);

        let tampered_owner = format!("{}x", owner_cookie);
        let tampered = send(
            &mut app,
            submit(&csrf, format!("{tampered_owner}; {csrf_cookie}"), None),
        )
        .await;
        assert_eq!(tampered.status(), StatusCode::FORBIDDEN);

        let one_click = send(
            &mut app,
            submit(&csrf, format!("{owner_cookie}; {csrf_cookie}"), None),
        )
        .await;
        assert_eq!(one_click.status(), StatusCode::SEE_OTHER);
        assert!(one_click.headers().get(http::header::SET_COOKIE).is_none());
        let code = code_from(&one_click);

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
        let tok_bytes = axum::body::to_bytes(tok_res.into_body(), 16_384)
            .await
            .unwrap();
        let tok_json: serde_json::Value = serde_json::from_slice(&tok_bytes).unwrap();
        let access_token = tok_json["access_token"].as_str().unwrap().to_string();
        let refresh_token = tok_json["refresh_token"].as_str().unwrap().to_string();
        assert_eq!(tok_json["expires_in"], 30 * 86_400);

        for _ in 0..2 {
            let refreshed = send(
                &mut app,
                Request::builder()
                    .method("POST")
                    .uri("/oauth/token")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(format!(
                        "grant_type=refresh_token&refresh_token={}&client_id={}",
                        urlencoding::encode(&refresh_token),
                        urlencoding::encode(&client_id),
                    )))
                    .unwrap(),
            )
            .await;
            assert_eq!(refreshed.status(), StatusCode::OK);
            let json: serde_json::Value = serde_json::from_slice(
                &axum::body::to_bytes(refreshed.into_body(), 16_384)
                    .await
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(json["refresh_token"], refresh_token.as_str());
            assert_ne!(json["access_token"], access_token.as_str());
        }

        let wrong_client_refresh = send(
            &mut app,
            Request::builder()
                .method("POST")
                .uri("/oauth/token")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(format!(
                    "grant_type=refresh_token&refresh_token={}&client_id=other",
                    urlencoding::encode(&refresh_token),
                )))
                .unwrap(),
        )
        .await;
        assert_eq!(wrong_client_refresh.status(), StatusCode::UNAUTHORIZED);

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
        let mcp_body = axum::body::to_bytes(mcp_res.into_body(), 16_384)
            .await
            .unwrap();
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

    #[tokio::test]
    async fn access_log_records_request_shape_without_secrets() {
        let captured = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink_target = captured.clone();
        let dir = std::env::temp_dir().join(format!("herdr-mcp-accesslog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut app = build_router_with_access_log(
            test_state(&dir),
            Arc::new(move |line| sink_target.lock().unwrap().push(line)),
        );

        let unauth = send(
            &mut app,
            Request::builder()
                .method("POST")
                .uri("/mcp")
                .header("accept", "application/json, text/event-stream")
                .body(Body::from("{}"))
                .unwrap(),
        )
        .await;
        assert_eq!(unauth.status(), StatusCode::UNAUTHORIZED);

        send(
            &mut app,
            Request::builder()
                .method("GET")
                .uri("/oauth/authorize?client_id=c&code=LEAK-CODE&state=LEAK-STATE")
                .body(Body::empty())
                .unwrap(),
        )
        .await;
        send(
            &mut app,
            Request::builder()
                .method("POST")
                .uri("/oauth/token")
                .header("content-type", "application/x-www-form-urlencoded")
                .body(Body::from(
                    "grant_type=refresh_token&refresh_token=LEAK-REFRESH&secret=LEAK-FORM-SECRET",
                ))
                .unwrap(),
        )
        .await;
        send(
            &mut app,
            Request::builder()
                .method("DELETE")
                .uri("/mcp")
                .header("authorization", "Bearer LEAK-BEARER")
                .header("mcp-session-id", "LEAK-SESSION")
                .body(Body::empty())
                .unwrap(),
        )
        .await;

        let lines = captured.lock().unwrap().clone();
        let log = lines.join("\n");
        for secret in [
            "LEAK-CODE",
            "LEAK-STATE",
            "LEAK-REFRESH",
            "LEAK-FORM-SECRET",
            "LEAK-BEARER",
            "LEAK-SESSION",
            "client_id",
        ] {
            assert!(!log.contains(secret), "access log leaked {secret}: {log}");
        }
        assert_eq!(lines.len(), 4, "{log}");
        assert!(
            lines[0].contains("method=POST")
                && lines[0].contains("path=\"/mcp\"")
                && lines[0].contains("authorization_present=false")
                && lines[0].contains("session_id_present=false")
                && lines[0].contains("session_id_prefix=None")
                && lines[0].contains("accept=Some(\"application/json, text/event-stream\")")
                && lines[0].contains("status=401"),
            "{}",
            lines[0]
        );
        assert!(
            lines[1].contains("path=\"/oauth/authorize\"") && lines[1].contains("accept=None"),
            "{}",
            lines[1]
        );
        assert!(lines[2].contains("path=\"/oauth/token\""), "{}", lines[2]);
        assert!(
            lines[3].contains("method=DELETE")
                && lines[3].contains("authorization_present=true")
                && lines[3].contains("session_id_present=true")
                && lines[3].contains("session_id_prefix=Some(\"LEAK-SES\")")
                && lines[3].contains("status=401"),
            "{}",
            lines[3]
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn access_log_names_the_session_issued_by_initialize() {
        let captured = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let sink_target = captured.clone();
        let dir = std::env::temp_dir().join(format!("herdr-mcp-initlog-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = test_state(&dir);
        let access_token = "test-access-token";
        state.oauth.write().await.insert_access_token(access_token);
        let mut app = build_router_with_access_log(
            state,
            Arc::new(move |line| sink_target.lock().unwrap().push(line)),
        );

        let init = send(&mut app, mcp_post(access_token, None, initialize_body())).await;
        assert_eq!(init.status(), StatusCode::OK);
        let session = init.headers()["mcp-session-id"]
            .to_str()
            .unwrap()
            .to_string();

        let lines = captured.lock().unwrap().clone();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(
            lines[0].contains("session_id_present=false")
                && lines[0].contains(&format!("session_id_prefix=Some(\"{}\")", &session[..8]))
                && !lines[0].contains(&session),
            "{}",
            lines[0]
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    fn sse_json_messages(body: &str) -> Vec<serde_json::Value> {
        body.lines()
            .filter_map(|line| line.strip_prefix("data:"))
            .map(str::trim)
            .filter(|data| !data.is_empty())
            .map(|data| serde_json::from_str(data).unwrap())
            .collect()
    }

    fn mcp_post(access_token: &str, session: Option<&str>, body: serde_json::Value) -> Request {
        let mut req = Request::builder()
            .method("POST")
            .uri("/mcp")
            .header("host", "host.tailnet.ts.net")
            .header("authorization", format!("Bearer {access_token}"))
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("mcp-protocol-version", "2025-11-25");
        if let Some(session) = session {
            req = req.header("mcp-session-id", session);
        }
        req.body(Body::from(body.to_string())).unwrap()
    }

    fn initialize_body() -> serde_json::Value {
        serde_json::json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": {
                "protocolVersion": "2025-11-25",
                "capabilities": {},
                "clientInfo": { "name": "mcp", "version": "0.1" }
            }
        })
    }

    #[tokio::test]
    async fn session_survives_server_restart() {
        let dir = std::env::temp_dir().join(format!("herdr-mcp-restart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let access_token = "test-access-token";
        let start_server = || async {
            let state = test_state(&dir);
            state.oauth.write().await.insert_access_token(access_token);
            build_router(state)
        };

        let mut app = start_server().await;
        let init = send(&mut app, mcp_post(access_token, None, initialize_body())).await;
        assert_eq!(init.status(), StatusCode::OK);
        let session = init.headers()["mcp-session-id"]
            .to_str()
            .unwrap()
            .to_string();
        let initialized = send(
            &mut app,
            mcp_post(
                access_token,
                Some(&session),
                serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            ),
        )
        .await;
        assert_eq!(initialized.status(), StatusCode::ACCEPTED);
        drop(app);

        let mut restarted = start_server().await;
        let list = send(
            &mut restarted,
            mcp_post(
                access_token,
                Some(&session),
                serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            ),
        )
        .await;
        let status = list.status();
        let body = axum::body::to_bytes(list.into_body(), 262_144)
            .await
            .unwrap();
        assert_eq!(status, StatusCode::OK, "{}", String::from_utf8_lossy(&body));
        let msgs = sse_json_messages(std::str::from_utf8(&body).unwrap());
        assert_eq!(msgs.len(), 1, "{msgs:?}");
        assert!(!msgs[0]["result"]["tools"].as_array().unwrap().is_empty());

        let _ = std::fs::remove_dir_all(dir);
    }

    #[tokio::test]
    async fn tools_list_over_http_is_gemini_compatible() {
        let dir = std::env::temp_dir().join(format!("herdr-mcp-toolslist-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let state = test_state(&dir);
        let access_token = "test-access-token";
        state.oauth.write().await.insert_access_token(access_token);
        let mut app = build_router(state);

        let mcp_post = |session: Option<&str>, body| mcp_post(access_token, session, body);

        let init = send(&mut app, mcp_post(None, initialize_body())).await;
        assert_eq!(init.status(), StatusCode::OK);
        let session = init
            .headers()
            .get("mcp-session-id")
            .unwrap()
            .to_str()
            .unwrap()
            .to_string();
        let init_body = axum::body::to_bytes(init.into_body(), 65_536)
            .await
            .unwrap();
        let init_msgs = sse_json_messages(std::str::from_utf8(&init_body).unwrap());
        assert_eq!(init_msgs.len(), 1, "{init_msgs:?}");
        assert!(init_msgs[0]["result"]["capabilities"]["tools"].is_object());

        let initialized = send(
            &mut app,
            mcp_post(
                Some(&session),
                serde_json::json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
            ),
        )
        .await;
        assert_eq!(initialized.status(), StatusCode::ACCEPTED);

        let list = send(
            &mut app,
            mcp_post(
                Some(&session),
                serde_json::json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
            ),
        )
        .await;
        assert_eq!(list.status(), StatusCode::OK);
        let list_body = axum::body::to_bytes(list.into_body(), 262_144)
            .await
            .unwrap();
        let list_msgs = sse_json_messages(std::str::from_utf8(&list_body).unwrap());
        assert_eq!(list_msgs.len(), 1, "{list_msgs:?}");
        let tools = list_msgs[0]["result"]["tools"].as_array().unwrap();
        assert_eq!(tools.len(), 16);

        let schemas = serde_json::Value::Array(tools.clone()).to_string();
        for banned in ["$defs", "$ref", "$schema", "anyOf", "oneOf", "uint"] {
            assert!(
                !schemas.contains(banned),
                "tools/list contains {banned}: {schemas}"
            );
        }
        for tool in tools {
            let schema = &tool["inputSchema"];
            assert_eq!(schema["type"], "object", "{tool}");
            assert!(schema["properties"].is_object(), "{tool}");
            assert_no_array_types(schema);
        }
        let by_name = |name: &str| tools.iter().find(|t| t["name"] == name).unwrap();
        let apply = &by_name("apply_patch_and_verify")["inputSchema"];
        assert_eq!(
            apply["properties"]["verify"]["enum"],
            serde_json::json!(["none", "check", "test"])
        );
        assert_eq!(apply["properties"]["verify"]["type"], "string");
        assert_eq!(
            apply["required"],
            serde_json::json!(["workspace", "unified_diff", "verify"])
        );
        let handoff = &by_name("get_workspace_handoff")["inputSchema"];
        assert_eq!(handoff["properties"]["lines"]["type"], "integer");
        assert_eq!(handoff["properties"]["worktree"]["type"], "string");
        assert_eq!(handoff["required"], serde_json::json!(["workspace"]));
        let readonly = by_name("run_readonly_shell");
        assert_eq!(
            readonly["annotations"],
            serde_json::json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            })
        );
        assert_eq!(
            readonly["inputSchema"]["required"],
            serde_json::json!(["workspace", "script"])
        );
        assert_eq!(
            readonly["inputSchema"]["properties"]["timeout_secs"]["type"],
            "integer"
        );
        assert_eq!(by_name("run_shell")["annotations"]["destructiveHint"], true);
        assert_eq!(by_name("run_shell")["annotations"]["readOnlyHint"], false);
        let clone = by_name("clone_repository");
        assert_eq!(clone["annotations"]["destructiveHint"], true);
        assert_eq!(
            clone["inputSchema"]["required"],
            serde_json::json!(["root", "repo"])
        );
        let readonly_fj = by_name("run_readonly_fj");
        assert_eq!(
            readonly_fj["annotations"],
            serde_json::json!({
                "readOnlyHint": true,
                "destructiveHint": false,
                "idempotentHint": true,
                "openWorldHint": false
            })
        );
        assert_eq!(
            readonly_fj["inputSchema"]["required"],
            serde_json::json!(["workspace", "args"])
        );
        assert_eq!(by_name("run_fj")["annotations"]["destructiveHint"], true);
        assert_eq!(by_name("run_fj")["annotations"]["readOnlyHint"], false);
        assert_eq!(
            by_name("run_fj")["inputSchema"]["required"],
            serde_json::json!(["workspace", "args"])
        );
        let merge_pr = by_name("merge_forgejo_pr");
        assert_eq!(merge_pr["annotations"]["destructiveHint"], true);
        assert_eq!(merge_pr["annotations"]["readOnlyHint"], false);
        assert_eq!(
            merge_pr["inputSchema"]["required"],
            serde_json::json!(["workspace", "pr_number"])
        );
        assert_eq!(
            merge_pr["inputSchema"]["properties"]["pr_number"]["type"],
            "integer"
        );
        assert_eq!(
            merge_pr["inputSchema"]["properties"]["delete_branch"]["type"],
            "boolean"
        );

        let _ = std::fs::remove_dir_all(dir);
    }

    fn assert_no_array_types(value: &serde_json::Value) {
        match value {
            serde_json::Value::Object(map) => {
                if let Some(t) = map.get("type") {
                    assert!(t.is_string(), "non-string type {t} in {value}");
                }
                map.values().for_each(assert_no_array_types);
            }
            serde_json::Value::Array(items) => items.iter().for_each(assert_no_array_types),
            _ => {}
        }
    }
}
