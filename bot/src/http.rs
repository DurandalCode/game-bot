//! Minimal blocking HTTP/1.1 over TCP or an inherited worker socket.
//!
//! The client separates "the request never left this process" from "the request was sent and the
//! reply was lost": only the first is safe to repeat, which the recovery rules depend on.

use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
#[cfg(unix)]
use std::net::Shutdown;
#[cfg(unix)]
use std::os::fd::AsFd;
#[cfg(unix)]
use std::os::unix::net::UnixStream;
use std::time::Duration;

const MAX_BODY: usize = 8 * 1024 * 1024;

#[derive(Debug)]
pub enum HttpError {
    /// Connecting or configuring the stream failed before any request bytes were written.
    NotSent(String),
    /// Writing failed or no complete reply arrived; server acceptance is unknown.
    NoReply(String),
}

impl std::fmt::Display for HttpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            HttpError::NotSent(error) => write!(f, "not sent: {error}"),
            HttpError::NoReply(error) => write!(f, "no reply: {error}"),
        }
    }
}

pub struct Response {
    pub status: u16,
    /// Raw response headers; filled by the HTTPS transport only.
    pub headers: String,
    pub body: Vec<u8>,
}

#[derive(Debug)]
pub struct Endpoint {
    pub host: String,
    pub port: u16,
    pub base_path: String,
    transport: Transport,
}

#[derive(Debug)]
enum Transport {
    Tcp(SocketAddr),
    #[cfg(unix)]
    Inherited(UnixStream),
}

pub const INHERITED_ARENA: &str = "http+stdio://arena";

impl Endpoint {
    /// Parse `http://host:port[/base]`. TLS endpoints belong to a contract module that brings its own client.
    pub fn parse(url: &str) -> Result<Self, String> {
        if url == INHERITED_ARENA {
            #[cfg(unix)]
            {
                let fd = io::stdin().as_fd().try_clone_to_owned().map_err(|error| error.to_string())?;
                return Ok(Self {
                    host: "arena".into(), port: 80, base_path: String::new(),
                    transport: Transport::Inherited(UnixStream::from(fd)),
                });
            }
            #[cfg(not(unix))]
            return Err("http+stdio://arena requires a Unix platform".into());
        }
        let rest = url.strip_prefix("http://").ok_or("only http:// URLs are supported by this client")?;
        let (authority, path) = match rest.find('/') {
            Some(index) => (&rest[..index], rest[index..].trim_end_matches('/').to_string()),
            None => (rest, String::new()),
        };
        let (host, port) = match authority.rsplit_once(':') {
            Some((host, port)) => (host.to_string(), port.parse::<u16>().map_err(|_| "invalid port")?),
            None => (authority.to_string(), 80),
        };
        let address = (host.as_str(), port).to_socket_addrs().map_err(|e| e.to_string())?
            .next().ok_or("host did not resolve")?;
        Ok(Endpoint { host, port, base_path: path, transport: Transport::Tcp(address) })
    }

    pub fn request(
        &self, method: &str, path: &str, headers: &[(&str, &str)], body: Option<&[u8]>, timeout: Duration,
    ) -> Result<Response, HttpError> {
        let timeout = timeout.max(Duration::from_millis(1));
        let connection = match self.transport {
            Transport::Tcp(_) => "close",
            #[cfg(unix)]
            Transport::Inherited(_) => "keep-alive",
        };
        let mut head = format!(
            "{method} {}{path} HTTP/1.1\r\nHost: {}:{}\r\nConnection: {connection}\r\nAccept: application/json\r\n",
            self.base_path, self.host, self.port,
        );
        for (name, value) in headers {
            head.push_str(&format!("{name}: {value}\r\n"));
        }
        if let Some(body) = body {
            head.push_str(&format!("Content-Type: application/json\r\nContent-Length: {}\r\n", body.len()));
        }
        head.push_str("\r\n");
        let mut request = head.into_bytes();
        if let Some(body) = body {
            request.extend_from_slice(body);
        }
        let not_sent = |error: io::Error| HttpError::NotSent(error.to_string());
        match &self.transport {
            Transport::Tcp(address) => {
                let stream = TcpStream::connect_timeout(address, timeout).map_err(not_sent)?;
                let _ = stream.set_nodelay(true);
                stream.set_write_timeout(Some(timeout)).map_err(not_sent)?;
                stream.set_read_timeout(Some(timeout)).map_err(not_sent)?;
                exchange(stream, &request)
            }
            #[cfg(unix)]
            Transport::Inherited(stream) => {
                stream.set_write_timeout(Some(timeout)).map_err(not_sent)?;
                stream.set_read_timeout(Some(timeout)).map_err(not_sent)?;
                let result = exchange(stream, &request);
                if result.is_err() {
                    // A late reply on a persistent connection could be mistaken for the next reply.
                    let _ = stream.shutdown(Shutdown::Both);
                }
                result
            }
        }
    }
}

fn exchange(mut stream: impl Read + Write, request: &[u8]) -> Result<Response, HttpError> {
    let unknown = |error: io::Error| HttpError::NoReply(error.to_string());
    stream.write_all(request).map_err(unknown)?;
    stream.flush().map_err(unknown)?;
    read_response(stream).map_err(unknown)
}

fn read_response(stream: impl Read) -> io::Result<Response> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    if reader.read_line(&mut line)? == 0 {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "connection closed before the status line"));
    }
    let status = line.split_whitespace().nth(1).and_then(|code| code.parse().ok())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "malformed status line"))?;
    let (length, chunked) = read_headers(&mut reader)?;
    let mut body = Vec::new();
    if chunked {
        loop {
            line.clear();
            reader.read_line(&mut line)?;
            let size = usize::from_str_radix(line.trim().split(';').next().unwrap_or(""), 16)
                .map_err(|_| io::Error::new(io::ErrorKind::InvalidData, "bad chunk size"))?;
            if size == 0 { break; }
            if body.len() + size > MAX_BODY { return Err(io::Error::new(io::ErrorKind::InvalidData, "body too large")); }
            let start = body.len();
            body.resize(start + size, 0);
            reader.read_exact(&mut body[start..])?;
            line.clear();
            reader.read_line(&mut line)?;
        }
    } else if let Some(length) = length {
        if length > MAX_BODY { return Err(io::Error::new(io::ErrorKind::InvalidData, "body too large")); }
        body.resize(length, 0);
        reader.read_exact(&mut body)?;
    } else {
        reader.take(MAX_BODY as u64).read_to_end(&mut body)?;
    }
    Ok(Response { status, headers: String::new(), body })
}

/// Returns (Content-Length, chunked).
fn read_headers(reader: &mut impl BufRead) -> io::Result<(Option<usize>, bool)> {
    let mut length = None;
    let mut chunked = false;
    let mut line = String::new();
    for _ in 0..100 {
        line.clear();
        if reader.read_line(&mut line)? == 0 {
            return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "connection closed in headers"));
        }
        let trimmed = line.trim_end();
        if trimmed.is_empty() {
            return Ok((length, chunked));
        }
        if let Some((name, value)) = trimmed.split_once(':') {
            let name = name.trim().to_ascii_lowercase();
            let value = value.trim();
            if name == "content-length" {
                length = value.parse().ok();
            } else if name == "transfer-encoding" && value.eq_ignore_ascii_case("chunked") {
                chunked = true;
            }
        }
    }
    Err(io::Error::new(io::ErrorKind::InvalidData, "too many headers"))
}

pub struct ServerRequest {
    pub method: String,
    pub path: String,
    pub query: Vec<(String, String)>,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl ServerRequest {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(key, _)| key.eq_ignore_ascii_case(name)).map(|(_, v)| v.as_str())
    }

    pub fn param(&self, name: &str) -> Option<&str> {
        self.query.iter().find(|(key, _)| key == name).map(|(_, v)| v.as_str())
    }
}

pub fn read_request(stream: &TcpStream) -> io::Result<ServerRequest> {
    let mut reader = BufReader::new(stream);
    let mut line = String::new();
    reader.read_line(&mut line)?;
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/").to_string();
    let (path, query) = match target.split_once('?') {
        Some((path, query)) => (path.to_string(), query),
        None => (target.clone(), ""),
    };
    let query = query.split('&').filter(|pair| !pair.is_empty()).map(|pair| {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        (key.to_string(), value.to_string())
    }).collect();
    let mut headers = Vec::new();
    let mut length = 0usize;
    for _ in 0..100 {
        line.clear();
        if reader.read_line(&mut line)? == 0 { break; }
        let trimmed = line.trim_end();
        if trimmed.is_empty() { break; }
        if let Some((name, value)) = trimmed.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                length = value.trim().parse().unwrap_or(0);
            }
            headers.push((name.trim().to_string(), value.trim().to_string()));
        }
    }
    if length > MAX_BODY {
        return Err(io::Error::new(io::ErrorKind::InvalidData, "body too large"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body)?;
    Ok(ServerRequest { method, path, query, headers, body })
}

pub fn write_json(mut stream: &TcpStream, status: u16, body: &serde_json::Value) -> io::Result<()> {
    let text = if status == 204 { Vec::new() } else { serde_json::to_vec(body)? };
    let reason = match status { 200 => "OK", 204 => "No Content", 400 => "Bad Request", 401 => "Unauthorized",
        404 => "Not Found", 409 => "Conflict", 422 => "Unprocessable Entity", _ => "Error" };
    let head = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        text.len(),
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&text)?;
    stream.flush()
}
