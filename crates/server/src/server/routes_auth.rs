use super::*;

pub(crate) async fn auth_middleware(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    // Host/Origin allowlist first (also for loopback peers): only loopback,
    // localhost, and bound private addresses pass; anything else is a 403
    // with no state change. Covers HTTP and WebSocket upgrades alike.
    if !lan::host_header_allowed(req.headers(), state.port, &state.allowed_ips) {
        return (StatusCode::FORBIDDEN, "Forbidden host.").into_response();
    }
    if !lan::origin_header_allowed(req.headers(), state.port, &state.allowed_ips) {
        return (StatusCode::FORBIDDEN, "Forbidden origin.").into_response();
    }
    if is_loopback(&addr) {
        return next.run(req).await;
    }
    let path = req.uri().path().to_string();
    if path_is_public(&path) {
        return next.run(req).await;
    }
    if client_authenticated(&state.auth, req.headers()) {
        return next.run(req).await;
    }
    if path.starts_with("/api/") {
        return (StatusCode::UNAUTHORIZED, "Authentication required.").into_response();
    }
    (
        StatusCode::TEMPORARY_REDIRECT,
        [(LOCATION, login_redirect_location(&path))],
        Body::empty(),
    )
        .into_response()
}

pub(crate) async fn get_auth_status(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: axum::http::HeaderMap,
) -> Json<AuthStatus> {
    let loopback = is_loopback(&addr);
    let authenticated = loopback || client_authenticated(&state.auth, &headers);
    Json(AuthStatus {
        authenticated,
        loopback,
        lan_required: !loopback,
    })
}

pub(crate) async fn post_auth_login(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(body): Json<LoginBody>,
) -> Result<Response, (StatusCode, String)> {
    let ip = addr.ip().to_string();
    state.auth.begin_login_attempt(&ip).map_err(|err| (StatusCode::TOO_MANY_REQUESTS, err))?;
    let config = load_config_checked(&state).map_err(internal_core)?;
    if !config.lan_password_set() {
        return Err((
            StatusCode::BAD_REQUEST,
            "LAN password is not configured.".into(),
        ));
    }
    if !verify_password(&body.password, &config.lan_password_hash) {
        return Err((StatusCode::UNAUTHORIZED, "Incorrect password.".into()));
    }
    state.auth.clear_failures(&ip);
    let token = state.auth.create_session().map_err(internal)?;
    let mut response = Json(serde_json::json!({ "ok": true })).into_response();
    response.headers_mut().insert(SET_COOKIE, set_session_cookie(&token));
    Ok(response)
}

pub(crate) async fn post_auth_logout(
    State(state): State<Arc<AppState>>,
    headers: axum::http::HeaderMap,
) -> Response {
    if let Some(token) = cookie_value(&headers) {
        state.auth.revoke_session(&token);
    }
    let mut response = Json(serde_json::json!({ "ok": true })).into_response();
    response
        .headers_mut()
        .insert(SET_COOKIE, clear_session_cookie());
    response
}
