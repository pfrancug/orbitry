use super::*;

pub(crate) async fn auth_middleware(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    req: Request,
    next: Next,
) -> Response {
    let path = req.uri().path().to_string();
    // Host/Origin allowlist first (also for loopback peers): only loopback,
    // localhost, and bound private addresses pass; anything else is a 403
    // with no state change. Covers HTTP and WebSocket upgrades alike.
    let mut response = if !lan::host_header_allowed(req.headers(), state.port, &state.allowed_ips) {
        (StatusCode::FORBIDDEN, "Forbidden host.").into_response()
    } else if !lan::origin_header_allowed(req.headers(), state.port, &state.allowed_ips) {
        (StatusCode::FORBIDDEN, "Forbidden origin.").into_response()
    } else if is_loopback(&addr) {
        next.run(req).await
    } else if path_is_public(&path) {
        next.run(req).await
    } else if client_authenticated(&state.auth, req.headers()) {
        next.run(req).await
    } else if path.starts_with("/api/") {
        (StatusCode::UNAUTHORIZED, "Authentication required.").into_response()
    } else {
        (
            StatusCode::TEMPORARY_REDIRECT,
            [(LOCATION, login_redirect_location(&path))],
            Body::empty(),
        )
            .into_response()
    };
    // Same security header set as the UI responses (nosniff,
    // Referrer-Policy, X-Frame-Options, partial CSP); the HTML-only
    // `Cache-Control: no-store` is not added here.
    if path.starts_with("/api/") {
        crate::ui::add_security_headers(&mut response);
    }
    response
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
