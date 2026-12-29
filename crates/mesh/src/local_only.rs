//! Who may use the control API. It has no login, so it answers only to this
//! machine, and only to inferN's own window or a program, never to another
//! website open in a browser here. Paired devices use the sealed routes.

use axum::{
    extract::{ConnectInfo, Request, State},
    http::{
        header::{HOST, ORIGIN},
        HeaderMap, StatusCode,
    },
    middleware::Next,
    response::{IntoResponse, Response},
};
use std::net::SocketAddr;
use tower_http::cors::{AllowOrigin, Any, CorsLayer};

fn local_name(authority: &str) -> bool {
    let host = match authority.strip_prefix('[') {
        Some(rest) => rest.split(']').next().unwrap_or(""),
        None => authority.split(':').next().unwrap_or(""),
    };
    host.eq_ignore_ascii_case("localhost") || host == "127.0.0.1" || host == "::1"
}

/// The app's own window, and pages served from this machine (the development
/// console).
fn trusted_origin(origin: &str) -> bool {
    match origin.split_once("://") {
        Some(("tauri", host)) => host == "localhost",
        Some(("http" | "https", host)) => host == "tauri.localhost" || local_name(host),
        _ => false,
    }
}

/// CORS alone only hides the response from another site; the request would
/// still run. So refuse it outright.
fn from_another_site(headers: &HeaderMap) -> bool {
    match headers.get(ORIGIN) {
        Some(origin) => !origin.to_str().is_ok_and(trusted_origin),
        // Images and links carry no Origin, but browsers label them.
        None => headers.get("sec-fetch-site").is_some_and(|site| site == "cross-site"),
    }
}

/// `network` is true when the operator chose to open the API to the network.
/// Otherwise the caller must be on this machine and must have asked for it by a
/// local name, which stops DNS rebinding. Needs `ConnectInfo`; without it, a
/// caller is treated as remote.
pub async fn guard(State(network): State<bool>, request: Request, next: Next) -> Response {
    let headers = request.headers();
    if from_another_site(headers) {
        return (StatusCode::FORBIDDEN, "this page may not use the inferN API").into_response();
    }
    if !network {
        let local_caller = request
            .extensions()
            .get::<ConnectInfo<SocketAddr>>()
            .is_some_and(|info| info.0.ip().is_loopback());
        let local_host = headers.get(HOST).is_none_or(|h| h.to_str().is_ok_and(local_name));
        if !local_caller || !local_host {
            return (StatusCode::FORBIDDEN, "inferN's controls only answer on the device itself").into_response();
        }
    }
    next.run(request).await
}

pub fn cors() -> CorsLayer {
    CorsLayer::new()
        .allow_origin(AllowOrigin::predicate(|origin, _| origin.to_str().is_ok_and(trusted_origin)))
        .allow_methods(Any)
        .allow_headers(Any)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_local_pages_are_trusted() {
        for ok in ["tauri://localhost", "http://tauri.localhost", "http://localhost:5173", "http://127.0.0.1:8080", "http://[::1]:8080"] {
            assert!(trusted_origin(ok), "{ok}");
        }
        for bad in ["null", "https://evil.example", "http://localhost.evil.example", "http://192.168.1.9:8080", "https://127.0.0.1.evil.example"] {
            assert!(!trusted_origin(bad), "{bad}");
        }
    }
}
