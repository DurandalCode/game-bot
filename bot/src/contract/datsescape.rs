//! HTTPS transport for the data-driven contract.

use crate::http::{HttpError, Response};
use std::io::Write;
use std::process::{Command, Stdio};
use std::time::Duration;

/// A quoted value for curl's config-file syntax. Headers are passed on stdin so the token
/// does not appear in argv. Curl's default config and automatic redirects are disabled.
fn quoted(value: &str) -> String {
    format!(
        "\"{}\"",
        value
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r")
    )
}

pub(crate) fn request(
    base: &str,
    method: &str,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<Response, HttpError> {
    let url = format!("{}{path}", base.trim_end_matches('/'));
    let timeout = format!("{:.3}", timeout.as_secs_f64().max(0.001));
    let mut config = String::new();
    for (name, value) in headers {
        config += &format!("header = {}\n", quoted(&format!("{name}: {value}")));
    }
    if let Some(body) = body {
        let body = std::str::from_utf8(body)
            .map_err(|_| HttpError::NotSent("command must be UTF-8".into()))?;
        config += &format!(
            "header = \"Content-Type: application/json\"\ndata-raw = {}\n",
            quoted(body)
        );
    }
    let mut child = Command::new("curl")
        .args([
            "-q",
            "--silent",
            "--show-error",
            "--include",
            "--globoff",
            "--path-as-is",
            "--proto",
            "=https",
            "--max-time",
            &timeout,
            "--max-filesize",
            "8388608",
            "--request",
            method,
            "--url",
            &url,
            "--write-out",
            "\n%{http_code}",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| HttpError::NotSent(format!("could not start curl: {error}")))?;
    let written = child.stdin.take().unwrap().write_all(config.as_bytes());
    if written.is_err() {
        let _ = child.kill();
        let _ = child.wait();
        return Err(HttpError::NoReply(
            "failed to write HTTPS request options".into(),
        ));
    }
    let output = child
        .wait_with_output()
        .map_err(|error| HttpError::NoReply(error.to_string()))?;
    if !output.status.success() {
        return Err(HttpError::NoReply(format!(
            "HTTPS request failed ({}): {}",
            output.status,
            String::from_utf8_lossy(&output.stderr).trim()
        )));
    }
    let mut body = output.stdout;
    let split = body
        .len()
        .checked_sub(4)
        .filter(|index| body[*index] == b'\n')
        .ok_or_else(|| HttpError::NoReply("missing HTTPS response status".into()))?;
    let status = std::str::from_utf8(&body[split + 1..])
        .ok()
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| HttpError::NoReply("invalid HTTPS response status".into()))?;
    body.truncate(split);
    let (headers, body) = split_headers(body);
    Ok(Response { status, headers, body })
}

/// Split `curl --include` output. Interim and proxy header blocks are kept with the headers.
fn split_headers(mut output: Vec<u8>) -> (String, Vec<u8>) {
    let mut end = 0;
    while output[end..].starts_with(b"HTTP/") {
        match output[end..].windows(4).position(|w| w == b"\r\n\r\n") {
            Some(at) => end += at + 4,
            None => break,
        }
    }
    let body = output.split_off(end);
    (String::from_utf8_lossy(&output).into_owned(), body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_every_header_block_from_the_body() {
        let output = b"HTTP/1.1 200 Connection established\r\n\r\nHTTP/2 429\r\nretry-after: 1\r\n\r\n{}".to_vec();
        let (headers, body) = split_headers(output);
        assert!(headers.ends_with("retry-after: 1\r\n\r\n"));
        assert_eq!(body, b"{}");
    }

    #[test]
    fn curl_config_values_escape_line_breaks_and_quotes() {
        assert_eq!(quoted("x\"\\\nnext"), "\"x\\\"\\\\\\nnext\"");
    }
}
