use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::thread;
use std::time::Duration;

const SOCKET_TIMEOUT: Duration = Duration::from_secs(5);
const MAX_REQUEST_BYTES: u64 = 8 * 1024;
const MAX_HEADER_LINES: usize = 64;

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

    let bounded = stream.try_clone()?.take(MAX_REQUEST_BYTES);
    let mut reader = BufReader::new(bounded);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    for _ in 0..MAX_HEADER_LINES {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 || line == "\r\n" || line == "\n" {
            break;
        }
    }

    let mut parts = request_line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let raw_target = parts.next().unwrap_or("/");

    if method != "GET" && method != "HEAD" {
        return write_response(
            &mut stream,
            "405 Method Not Allowed",
            "text/plain",
            b"Method Not Allowed",
            method == "HEAD",
        );
    }

    let path_part = raw_target.split('?').next().unwrap_or("/");
    let Some(decoded) = percent_decode_path(path_part) else {
        return write_response(
            &mut stream,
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
            &mut stream,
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
            &mut stream,
            "404 Not Found",
            "text/plain",
            b"Not Found",
            method == "HEAD",
        );
    };
    if !resolved.starts_with(root) {
        return write_response(
            &mut stream,
            "403 Forbidden",
            "text/plain",
            b"Forbidden",
            method == "HEAD",
        );
    }
    if !resolved.is_file() {
        return write_response(
            &mut stream,
            "404 Not Found",
            "text/plain",
            b"Not Found",
            method == "HEAD",
        );
    }

    let bytes = fs::read(&resolved)?;
    let mime = content_type(&resolved);
    write_response(&mut stream, "200 OK", mime, &bytes, method == "HEAD")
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

fn write_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    head_only: bool,
) -> std::io::Result<()> {
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nX-Content-Type-Options: nosniff\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    if !head_only {
        stream.write_all(body)?;
    }
    stream.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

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
}
