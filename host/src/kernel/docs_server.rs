//! Embedded API documentation server (Swagger UI at `/docs/api`).
//!
//! The host serves three things over a localhost-only HTTP server:
//!
//! * `/docs/api` - the Swagger UI page (vendored `swagger-ui-dist` assets
//!   compiled into the binary, no network access needed)
//! * `/docs/api/openapi.json` - the OpenAPI 3.0 spec generated from the
//!   `plugin_api` wire types (`utoipa`, behind the `openapi` feature)
//! * `/docs/api/swagger-ui.css`, `swagger-ui-bundle.js`,
//!   `oauth2-redirect.html` - the UI assets themselves
//!
//! The server is a plain `std::net::TcpListener` on `127.0.0.1` (no async
//! runtime, no extra dependencies): one thread accepts, one thread serves
//! each connection with `Connection: close`. If the configured port is
//! taken (a second host instance, for example) the server retries with an
//! OS-assigned ephemeral port and logs the actual URL; if even that fails
//! the host keeps running without the docs server.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};

/// Default port for the docs server. Override with the `KRONER_DOCS_PORT`
/// environment variable.
const DEFAULT_PORT: u16 = 7741;

const INDEX_HTML: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
  <meta charset="UTF-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>Kroner Host Plugin API - Swagger UI</title>
  <link rel="stylesheet" href="swagger-ui.css">
</head>
<body>
  <div id="swagger-ui"></div>
  <script src="swagger-ui-bundle.js"></script>
  <script>
    window.addEventListener('load', () => {
      window.ui = SwaggerUIBundle({
        url: "openapi.json",
        dom_id: "#swagger-ui",
        deepLinking: true,
        docExpansion: "none",
        displayRequestDuration: false,
        tryItOutEnabled: false,
        supportedSubmitMethods: [],
        presets: [],
      });
    });
  </script>
</body>
</html>
"##;

const NOT_FOUND_HTML: &str = r#"<!DOCTYPE html>
<html><head><meta charset="utf-8"><title>404</title></head>
<body style="font-family: monospace; padding: 2em;">
<h1>404</h1><p>Not found. Try <a href="/docs/api">/docs/api</a>.</p>
</body></html>
"#;

/// Starts the docs server on a background thread. Never panics; a failed
/// bind is logged and the host runs on without Swagger UI.
pub fn spawn() {
    let port = std::env::var("KRONER_DOCS_PORT")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(DEFAULT_PORT);

    std::thread::Builder::new()
        .name("docs-server".into())
        .spawn(move || run(port))
        .expect("docs-server thread spawn");
}

fn run(port: u16) {
    let listener = match bind_listener(port) {
        Ok(l) => l,
        Err(e) => {
            tracing::warn!(error = %e, "Docs server failed to bind; Swagger UI unavailable");
            return;
        }
    };
    let local = listener.local_addr().ok();
    let url = format!("http://{}", local.map_or(port.to_string(), |a| a.to_string()));
    tracing::info!(
        url = %format!("{url}/docs/api"),
        "Swagger UI available (127.0.0.1 only, override port with KRONER_DOCS_PORT)"
    );

    for stream in listener.incoming() {
        match stream {
            Ok(stream) => {
                let _ = std::thread::Builder::new()
                    .name("docs-conn".into())
                    .spawn(move || serve(stream));
            }
            Err(e) => {
                tracing::debug!(error = %e, "Docs server accept error");
            }
        }
    }
}

fn bind_listener(port: u16) -> std::io::Result<TcpListener> {
    match TcpListener::bind(("127.0.0.1", port)) {
        Ok(l) => Ok(l),
        // Configured port busy: fall back to an ephemeral port so a second
        // host instance still gets its own docs server.
        Err(_) if port != 0 => bind_listener(0),
        Err(e) => Err(e),
    }
}

fn serve(mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(5)));

    // Read the request head only (the docs endpoints have no bodies).
    let mut head = Vec::with_capacity(1024);
    let mut buf = [0u8; 1024];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                head.extend_from_slice(&buf[..n]);
                if head.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
                if head.len() > 16 * 1024 {
                    break; // oversized head: give up
                }
            }
            Err(_) => break,
        }
    }

    let head = String::from_utf8_lossy(&head);
    let mut lines = head.lines();
    let request_line = lines.next().unwrap_or_default();
    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or_default();
    let raw_path = parts.next().unwrap_or_default();
    // Strip any query string and percent-decode nothing (paths here are ASCII).
    let path = raw_path.split('?').next().unwrap_or_default().trim_end_matches('/').to_string();

    tracing::debug!(%method, %path, "Docs server request");

    let response = match (method, path.as_str()) {
        ("GET" | "HEAD", "/docs/api") => match method {
            "GET" => http_response(200, "text/html; charset=utf-8", INDEX_HTML.as_bytes()),
            _ => http_response(200, "text/html; charset=utf-8", b""),
        },
        ("GET" | "HEAD", "/docs/api/openapi.json") => {
            let spec = kroner_plugin_api::openapi_json();
            let body = serde_json::to_vec_pretty(&spec).unwrap_or_default();
            match method {
                "GET" => http_response(200, "application/json; charset=utf-8", &body),
                _ => http_response(200, "application/json; charset=utf-8", b""),
            }
        }
        ("GET" | "HEAD", "/docs/api/swagger-ui-bundle.js") => asset(
            method,
            "application/javascript; charset=utf-8",
            include_bytes!("../../assets/swagger-ui/swagger-ui-bundle.js"),
        ),
        ("GET" | "HEAD", "/docs/api/swagger-ui.css") => asset(
            method,
            "text/css; charset=utf-8",
            include_bytes!("../../assets/swagger-ui/swagger-ui.css"),
        ),
        ("GET" | "HEAD", "/docs/api/oauth2-redirect.html") => asset(
            method,
            "text/html; charset=utf-8",
            include_bytes!("../../assets/swagger-ui/oauth2-redirect.html"),
        ),
        (_, "/docs/api") => http_response(405, "text/plain; charset=utf-8", b"Method not allowed\n"),
        _ => {
            if method == "GET" || method == "HEAD" {
                http_response(404, "text/html; charset=utf-8", NOT_FOUND_HTML.as_bytes())
            } else {
                http_response(405, "text/plain; charset=utf-8", b"Method not allowed\n")
            }
        }
    };

    let _ = stream.write_all(&response);
    let _ = stream.flush();
}

fn asset(method: &str, content_type: &str, bytes: &'static [u8]) -> Vec<u8> {
    if method == "HEAD" {
        http_response(200, content_type, b"")
    } else {
        http_response(200, content_type, bytes)
    }
}

fn http_response(status: u16, content_type: &str, body: &[u8]) -> Vec<u8> {
    let reason = match status {
        200 => "OK",
        404 => "Not Found",
        405 => "Method Not Allowed",
        _ => "Error",
    };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\n\
         Content-Type: {content_type}\r\n\
         Content-Length: {}\r\n\
         Access-Control-Allow-Origin: *\r\n\
         Cache-Control: no-cache\r\n\
         Connection: close\r\n\
         \r\n",
        body.len()
    );
    let mut out = head.into_bytes();
    out.extend_from_slice(body);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spec_endpoint_serves_json() {
        // The spec is generated from the plugin_api schemas; check a few keys.
        let spec = kroner_plugin_api::openapi_json();
        assert_eq!(spec["info"]["title"], "Kroner Host Plugin API");
        assert!(spec["components"]["schemas"]["UiNode"].is_object());
    }

    #[test]
    fn openapi_json_is_valid_json() {
        // Serialize + parse round trip does not panic.
        let json = serde_json::to_vec_pretty(&kroner_plugin_api::openapi_json()).unwrap();
        let back: serde_json::Value = serde_json::from_slice(&json).unwrap();
        assert!(back.is_object());
    }

    #[test]
    fn server_serves_swagger_ui_and_spec_over_http() {
        let listener = bind_listener(0).expect("ephemeral bind");
        let port = listener.local_addr().unwrap().port();

        std::thread::Builder::new()
            .name("docs-server-test".into())
            .spawn(move || {
                for stream in listener.incoming() {
                    let Ok(stream) = stream else { break };
                    let _ = std::thread::spawn(move || serve(stream));
                }
            })
            .unwrap();

        let fetch = |path: &str| {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
            stream.write_all(req.as_bytes()).unwrap();
            let mut response = Vec::new();
            stream.set_read_timeout(Some(std::time::Duration::from_secs(5))).unwrap();
            stream.read_to_end(&mut response).unwrap();
            response
        };

        // Index page
        let index = fetch("/docs/api");
        let head = String::from_utf8_lossy(&index[..index.len().min(200)]).to_string();
        assert!(head.starts_with("HTTP/1.1 200 OK"), "index head: {head}");
        assert!(String::from_utf8_lossy(&index).contains("SwaggerUIBundle"));

        // Spec
        let spec = fetch("/docs/api/openapi.json");
        let spec_str = String::from_utf8_lossy(&spec);
        assert!(spec_str.starts_with("HTTP/1.1 200 OK"));
        assert!(spec_str.contains("\"Kroner Host Plugin API\""));

        // Vendored assets
        for path in [
            "/docs/api/swagger-ui.css",
            "/docs/api/swagger-ui-bundle.js",
            "/docs/api/oauth2-redirect.html",
        ] {
            let resp = fetch(path);
            let head = String::from_utf8_lossy(&resp[..resp.len().min(200)]).to_string();
            assert!(head.contains("HTTP/1.1 200 OK"), "{path}: {head}");
        }

        // Unknown path
        let missing = fetch("/docs/api/nope");
        let head = String::from_utf8_lossy(&missing[..missing.len().min(200)]).to_string();
        assert!(head.contains("HTTP/1.1 404"), "{head}");
    }
}
