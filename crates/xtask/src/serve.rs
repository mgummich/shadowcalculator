use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::thread;
use std::time::Duration;

const SOCKET_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REQUEST_BYTES: usize = 32 * 1024;
const MAX_HEADER_LINES: usize = 128;

pub fn serve_static(dir: &Path, port: u16) -> Result<(), String> {
    if !dir.is_dir() {
        return Err(format!("static directory {} does not exist", dir.display()));
    }
    let addr = format!("127.0.0.1:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("bind {addr}: {e}"))?;
    println!("OpenSun static server listening on http://{addr}");

    let root = dir
        .canonicalize()
        .map_err(|e| format!("canonicalize {}: {e}", dir.display()))?;
    for stream in listener.incoming().flatten() {
        let root_clone = root.clone();
        thread::spawn(move || {
            let _ = handle_client(stream, &root_clone);
        });
    }
    Ok(())
}

fn percent_decode_path(raw: &str) -> Option<String> {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            if i + 2 >= bytes.len() {
                return None;
            }
            let hi = (bytes[i + 1] as char).to_digit(16)?;
            let lo = (bytes[i + 2] as char).to_digit(16)?;
            let decoded = ((hi << 4) | lo) as u8;
            if decoded == 0 {
                return None;
            }
            out.push(decoded);
            i += 3;
        } else if bytes[i] == 0 {
            return None;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn handle_client(mut stream: TcpStream, root: &Path) -> std::io::Result<()> {
    let _ = stream.set_read_timeout(Some(SOCKET_TIMEOUT));
    let _ = stream.set_write_timeout(Some(SOCKET_TIMEOUT));

    let bounded = stream.try_clone()?.take((MAX_REQUEST_BYTES as u64) + 1);
    let reader = BufReader::new(bounded);
    handle_http_request(reader, &mut stream, root)
}

fn handle_http_request<R: BufRead, W: Write>(
    mut reader: R,
    writer: &mut W,
    root: &Path,
) -> std::io::Result<()> {
    let mut request_line = String::new();
    let mut total_bytes = reader.read_line(&mut request_line)?;
    if total_bytes == 0 {
        return Ok(());
    }
    if total_bytes > MAX_REQUEST_BYTES {
        return write_response(
            writer,
            "431 Request Header Fields Too Large",
            "text/plain",
            b"Request Header Fields Too Large",
            false,
        );
    }

    let mut line = String::new();
    let mut headers_terminated = false;
    for _ in 0..MAX_HEADER_LINES {
        line.clear();
        let n = reader.read_line(&mut line)?;
        total_bytes += n;
        if total_bytes > MAX_REQUEST_BYTES {
            break;
        }
        if n == 0 || line == "\r\n" || line == "\n" {
            headers_terminated = true;
            break;
        }
    }
    if !headers_terminated {
        return write_response(
            writer,
            "431 Request Header Fields Too Large",
            "text/plain",
            b"Request Header Fields Too Large",
            false,
        );
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");

    if method != "GET" && method != "HEAD" {
        return write_response(
            writer,
            "405 Method Not Allowed",
            "text/plain",
            b"Method Not Allowed",
            method == "HEAD",
        );
    }

    let path_part = raw_target.split('?').next().unwrap_or("/");
    let Some(decoded) = percent_decode_path(path_part) else {
        return write_response(
            writer,
            "400 Bad Request",
            "text/plain",
            b"Bad Request",
            method == "HEAD",
        );
    };
    let trimmed = decoded.trim_start_matches('/');
    let rel = if trimmed.is_empty() {
        "index.html"
    } else {
        trimmed
    };

    let rel_path = Path::new(rel);
    if rel_path.components().any(|c| {
        matches!(
            c,
            Component::ParentDir | Component::RootDir | Component::Prefix(_)
        )
    }) {
        return write_response(
            writer,
            "403 Forbidden",
            "text/plain",
            b"Forbidden",
            method == "HEAD",
        );
    }

    let mut candidate: PathBuf = root.join(rel_path);
    if candidate.is_dir() {
        candidate = candidate.join("index.html");
    }

    let Ok(resolved) = candidate.canonicalize() else {
        return write_response(
            writer,
            "404 Not Found",
            "text/plain",
            b"Not Found",
            method == "HEAD",
        );
    };
    if !resolved.starts_with(root) {
        return write_response(
            writer,
            "403 Forbidden",
            "text/plain",
            b"Forbidden",
            method == "HEAD",
        );
    }
    if !resolved.is_file() {
        return write_response(
            writer,
            "404 Not Found",
            "text/plain",
            b"Not Found",
            method == "HEAD",
        );
    }

    let bytes = fs::read(&resolved)?;
    let mime = content_type(&resolved);
    write_response(writer, "200 OK", mime, &bytes, method == "HEAD")
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|s| s.to_str()) {
        Some("html") => "text/html; charset=utf-8",
        Some("js" | "mjs") => "text/javascript; charset=utf-8",
        Some("wasm") => "application/wasm",
        Some("css") => "text/css; charset=utf-8",
        Some("json") => "application/json; charset=utf-8",
        Some("txt") => "text/plain; charset=utf-8",
        Some("png") => "image/png",
        Some("svg") => "image/svg+xml",
        _ => "application/octet-stream",
    }
}

fn write_response<W: Write>(
    writer: &mut W,
    status: &str,
    content_type: &str,
    body: &[u8],
    head_only: bool,
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    writer.write_all(header.as_bytes())?;
    if !head_only {
        writer.write_all(body)?;
    }
    writer.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn run_req(raw: &str, root: &Path) -> String {
        let mut out = Vec::new();
        handle_http_request(Cursor::new(raw.as_bytes()), &mut out, root).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn percent_decode_handles_valid_paths_and_rejects_malformed_or_nul() {
        assert_eq!(
            percent_decode_path("/maplibre-bridge.js").as_deref(),
            Some("/maplibre-bridge.js")
        );
        assert_eq!(
            percent_decode_path("/%2e%2e/%2e%2e/Cargo.toml").as_deref(),
            Some("/../../Cargo.toml")
        );
        let decoded = percent_decode_path("/%2e%2e/Cargo.toml").unwrap();
        let rel = Path::new(decoded.trim_start_matches('/'));
        assert!(rel.components().any(|c| matches!(c, Component::ParentDir)));
        assert!(percent_decode_path("/bad%2").is_none());
        assert!(percent_decode_path("/bad%ZZ").is_none());
        assert!(percent_decode_path("/nul%00.html").is_none());
    }

    #[test]
    fn handle_http_request_enforces_header_bounds_method_and_containment() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .canonicalize()
            .unwrap();

        let ok = run_req("GET /Cargo.toml HTTP/1.1\r\nHost: localhost\r\n\r\n", &root);
        assert!(ok.starts_with("HTTP/1.1 200 OK\r\n"), "got: {ok}");
        assert!(ok.contains("[package]"));

        let head = run_req("HEAD /Cargo.toml HTTP/1.1\r\n\r\n", &root);
        assert!(head.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(!head.contains("[package]"));

        let traversal = run_req("GET /%2e%2e/Cargo.toml HTTP/1.1\r\n\r\n", &root);
        assert!(traversal.starts_with("HTTP/1.1 403 Forbidden\r\n"));

        let post = run_req("POST /Cargo.toml HTTP/1.1\r\n\r\n", &root);
        assert!(post.starts_with("HTTP/1.1 405 Method Not Allowed\r\n"));

        let mut too_many_headers = String::from("GET /Cargo.toml HTTP/1.1\r\n");
        for i in 0..(MAX_HEADER_LINES + 2) {
            too_many_headers.push_str(&format!("X-Test-{i}: 1\r\n"));
        }
        too_many_headers.push_str("\r\n");
        let resp_lines = run_req(&too_many_headers, &root);
        assert!(resp_lines.starts_with("HTTP/1.1 431 Request Header Fields Too Large\r\n"));

        let huge_header = format!(
            "GET /Cargo.toml HTTP/1.1\r\nCookie: {}\r\n\r\n",
            "a".repeat(MAX_REQUEST_BYTES + 64)
        );
        let resp_bytes = run_req(&huge_header, &root);
        assert!(resp_bytes.starts_with("HTTP/1.1 431 Request Header Fields Too Large\r\n"));
    }
}
