use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::thread;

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

fn handle_client(mut stream: TcpStream, root: &Path) -> std::io::Result<()> {
    let mut reader = BufReader::new(stream.try_clone()?);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line)? == 0 {
        return Ok(());
    }
    // Drain headers
    loop {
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
    let trimmed = path_part.trim_start_matches('/');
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

    if !candidate.is_file() {
        return write_response(
            &mut stream,
            "404 Not Found",
            "text/plain",
            b"Not Found",
            method == "HEAD",
        );
    }

    let bytes = fs::read(&candidate)?;
    let mime = content_type(&candidate);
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
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes())?;
    if !head_only {
        stream.write_all(body)?;
    }
    stream.flush()
}
