use axum::http::{header, HeaderValue, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use rust_embed::Embed;

#[derive(Embed)]
#[folder = "../../ui/dist"]
struct UiAssets;

pub async fn serve_ui(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    if raw == "api" || raw.starts_with("api/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path = if raw.is_empty() { "index.html" } else { raw };
    if let Some(file) = UiAssets::get(path) {
        return file_response(path, file.data.as_ref());
    }
    if let Some(file) = UiAssets::get("index.html") {
        return file_response("index.html", file.data.as_ref());
    }
    placeholder()
}

fn file_response(path: &str, data: &[u8]) -> Response {
    let mime = mime_guess::from_path(path).first_or_octet_stream();
    let mut response = (
        [(header::CONTENT_TYPE, mime.essence_str().to_string())],
        data.to_vec(),
    )
        .into_response();
    add_security_headers(&mut response);
    if path == "index.html" || path.ends_with(".html") {
        response.headers_mut().insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-store"),
        );
    }
    response
}

/// Conservative, UI-compatible security headers on every UI response.
///
/// CSP is intentionally limited to directives that cannot break the
/// built assets (verified against `ui/dist/index.html`): framing,
/// `<base>` hijack, and form submission targets. A full script/style
/// CSP is deferred: the built SPA boots from an inline `<script>` whose
/// contents change on every build (it embeds the hashed entry chunk
/// names), and styles/fonts load from Google Fonts, so an enforceable
/// `script-src`/`style-src` today would need `'unsafe-inline'` — little
/// gain until the boot script is externalized or hash-pinned at build
/// time. `X-Frame-Options: DENY` complements `frame-ancestors` for
/// older engines.
///
/// Shared with the API responses in `auth_middleware` (same header set;
/// `Cache-Control: no-store` stays HTML-only and is added by the HTML
/// callers above, never here).
pub(crate) fn add_security_headers(response: &mut Response) {
    let headers = response.headers_mut();
    headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    headers.insert(
        axum::http::HeaderName::from_static("x-frame-options"),
        HeaderValue::from_static("DENY"),
    );
    headers.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("frame-ancestors 'none'; base-uri 'self'; form-action 'self'"),
    );
}

fn placeholder() -> Response {
    let mut response = (
        StatusCode::OK,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        "<!doctype html><meta charset=utf-8><title>Orbitry</title><body style=\"font-family:system-ui;background:#09090d;color:#f4f4f7;padding:48px\"><h1>Orbitry</h1><p>The UI was not embedded in this build.</p></body>",
    )
        .into_response();
    add_security_headers(&mut response);
    response.headers_mut().insert(
        header::CACHE_CONTROL,
        HeaderValue::from_static("no-store"),
    );
    response
}
