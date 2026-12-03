// SPDX-License-Identifier: Apache-2.0
//
// `gnumonic serve`: the HTML report from a server on this machine, which
// answers the page's queries as it asks them, of the session's database.
//
//   GET  /                     the page
//   GET  /api/q/<name>?k=v...  a named query (db/queries.sql), Arrow IPC
//
// It listens on 127.0.0.1 only, answers only requests made to that name or
// to localhost (not to another name that a web page could make lead here).

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, Result, bail};

use crate::db::query::{Db, ipc};
use crate::scope::Scope;

pub struct Args<'a> {
    pub session: &'a Path,
    pub scope: Scope,
    pub configure_checks: bool,
    pub port: u16,
}

pub fn run(args: Args) -> Result<()> {
    let db = Db::open(args.session, &args.scope, args.configure_checks)?;
    // What the trees ask of again and again, once and in memory: they ask
    // as rows open, and for the chart as the page opens.
    db.materialize(&[
        "scope_runs",
        "project_files",
        "file_names",
        "file_spelled",
        "caused",
        "node_bodies",
        "request_ways",
        "functions",
        "source_lines",
    ])?;
    let db = Arc::new(db);
    let listener = TcpListener::bind(("127.0.0.1", args.port))
        .with_context(|| format!("cannot listen on port {}", args.port))?;
    let port = listener.local_addr()?.port();
    println!("http://127.0.0.1:{port}/");
    eprintln!(
        "gnumonic: serving the report of {} (Ctrl-C ends it)",
        args.session.display()
    );
    let page: Arc<str> = crate::html::served().into();
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let (db, page) = (Arc::clone(&db), Arc::clone(&page));
        std::thread::spawn(move || {
            let _ = answer(stream, &db, &page, port);
        });
    }
    Ok(())
}

struct Request {
    method: String,
    path: String,
    query: Vec<(String, String)>,
    host: String,
    /// Whether the answer may be gzipped.
    gzip: bool,
}

fn read(stream: &TcpStream) -> Result<Request> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut words = line.split_whitespace();
    let (Some(method), Some(target)) = (words.next(), words.next()) else {
        bail!("not a request");
    };
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let mut host = String::new();
    let mut gzip = false;
    let mut length = 0usize;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header)? == 0 {
            break;
        }
        let header = header.trim_end();
        if header.is_empty() {
            break;
        }
        if let Some((name, value)) = header.split_once(':') {
            match name.trim().to_ascii_lowercase().as_str() {
                "host" => host = value.trim().to_owned(),
                "content-length" => length = value.trim().parse().unwrap_or(0),
                "accept-encoding" => {
                    gzip = value
                        .split(',')
                        .any(|e| e.split(';').next().is_some_and(|e| e.trim() == "gzip"))
                }
                _ => {}
            }
        }
    }
    if length > 16 << 20 {
        bail!("too long");
    }
    // A body, read past: nothing is posted.
    std::io::copy(
        &mut reader.by_ref().take(length as u64),
        &mut std::io::sink(),
    )?;
    Ok(Request {
        method: method.to_owned(),
        path: decode(path),
        query: query
            .split('&')
            .filter(|p| !p.is_empty())
            .map(|p| {
                let (k, v) = p.split_once('=').unwrap_or((p, ""));
                (decode(k), decode(v))
            })
            .collect(),
        host,
        gzip,
    })
}

/// %XX and + of a URL's parts.
fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len()
                && bytes[i + 1].is_ascii_hexdigit()
                && bytes[i + 2].is_ascii_hexdigit() =>
            {
                let hex = |b: u8| (b as char).to_digit(16).unwrap_or(0) as u8;
                out.push(hex(bytes[i + 1]) * 16 + hex(bytes[i + 2]));
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn answer(mut stream: TcpStream, db: &Db, page: &str, port: u16) -> Result<()> {
    let request = match read(&stream) {
        Ok(r) => r,
        Err(e) => return respond(&mut stream, 400, "text/plain", e.to_string().as_bytes()),
    };
    let allowed = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !allowed.contains(&request.host) {
        return respond(&mut stream, 403, "text/plain", b"not this server's name");
    }
    const ARROW: &str = "application/vnd.apache.arrow.stream";
    let result = match (request.method.as_str(), request.path.as_str()) {
        ("GET", "/") => {
            return respond_ok(
                &mut stream,
                "text/html; charset=utf-8",
                page.as_bytes(),
                request.gzip,
            );
        }
        ("GET", path) if path.starts_with("/api/q/") => db
            .named(&path["/api/q/".len()..], &request.query)
            .and_then(|rows| ipc(&rows)),
        _ => return respond(&mut stream, 404, "text/plain", b"not found"),
    };
    match result {
        Ok(body) => respond_ok(&mut stream, ARROW, &body, request.gzip),
        Err(e) => respond(
            &mut stream,
            400,
            "text/plain; charset=utf-8",
            format!("{e:#}").as_bytes(),
        ),
    }
}

/// An answer, gzipped where that is accepted and worth it: lists of long
/// names (functions' in C++) come to a tenth.
fn respond_ok(stream: &mut TcpStream, kind: &str, body: &[u8], gzip: bool) -> Result<()> {
    if !gzip || body.len() < 1024 {
        return respond(stream, 200, kind, body);
    }
    use flate2::{Compression, write::GzEncoder};
    let mut encoder = GzEncoder::new(Vec::with_capacity(body.len() / 4), Compression::fast());
    encoder.write_all(body)?;
    let packed = encoder.finish()?;
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        packed.len()
    )?;
    stream.write_all(&packed)?;
    stream.flush()?;
    Ok(())
}

fn respond(stream: &mut TcpStream, status: u16, kind: &str, body: &[u8]) -> Result<()> {
    let reason = match status {
        200 => "OK",
        400 => "Bad Request",
        403 => "Forbidden",
        _ => "Not Found",
    };
    write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
        body.len()
    )?;
    stream.write_all(body)?;
    stream.flush()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_decoded() {
        assert_eq!(decode("a%20b+c%2"), "a b c%2");
        assert_eq!(decode("%E3%81%82"), "あ");
    }
}
