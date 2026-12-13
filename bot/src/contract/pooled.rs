//! Single HTTPS connection for DatsEscape. The caller still enforces the request
//! gate and owns the journal. Never retry a command after an ambiguous reply.
use crate::http::{HttpError, Response};
use std::io::Read;
use std::time::Duration;

pub(super) fn client() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .redirects(0)
        // ureq 2 uses a separate connect timeout, even on requests with a deadline.
        .timeout_connect(Duration::from_millis(2200))
        .max_idle_connections(1)
        .max_idle_connections_per_host(1)
        .build()
}

pub(super) fn request(
    client: &ureq::Agent,
    method: &str,
    url: &str,
    headers: &[(&str, &str)],
    body: Option<&[u8]>,
    timeout: Duration,
) -> Result<Response, HttpError> {
    let mut req = client.request(method, url).timeout(timeout);
    for &(k, v) in headers {
        req = req.set(k, v);
    }
    let outcome = match body {
        Some(bytes) => req
            .set("Content-Type", "application/json")
            .send_bytes(bytes),
        None => req.call(),
    };
    let res = match outcome {
        Ok(r) | Err(ureq::Error::Status(_, r)) => r,
        Err(e) => {
            #[cfg(test)]
            if headers.is_empty() {
                eprintln!("Public request error: {e:?}");
            }
            return Err(HttpError::NoReply(format!(
                "HTTPS transport {:?}",
                e.kind()
            )));
        }
    };
    let status = res.status();
    let mut headers = format!(
        "{} {} {}\r\n",
        res.http_version(),
        status,
        res.status_text()
    );
    for name in res.headers_names() {
        if let Some(value) = res.header(&name) {
            headers.push_str(&format!("{name}: {value}\r\n"));
        }
    }
    headers.push_str("\r\n");
    const MAX: u64 = 8 * 1024 * 1024;
    let mut body = Vec::new();
    res.into_reader()
        .take(MAX + 1)
        .read_to_end(&mut body)
        .map_err(|e| HttpError::NoReply(format!("HTTPS read {:?}", e.kind())))?;
    if body.len() as u64 > MAX {
        return Err(HttpError::NoReply("oversized HTTPS reply".into()));
    }
    Ok(Response {
        status,
        headers,
        body,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Write};
    use std::net::{TcpListener, TcpStream};
    use std::thread;
    use std::time::Instant;

    const LIMIT: Duration = Duration::from_secs(3);
    fn read_req(reader: &mut BufReader<TcpStream>, method: &str) {
        reader.get_ref().set_read_timeout(Some(LIMIT)).unwrap();
        let mut line = String::new();
        reader.read_line(&mut line).unwrap();
        assert!(line.starts_with(&format!("{method} /mock HTTP/")));
        let mut token = false;
        let mut size = 0;
        loop {
            line.clear();
            assert!(reader.read_line(&mut line).unwrap() > 0);
            if line == "\r\n" {
                break;
            }
            let (k, v) = line.trim().split_once(':').unwrap();
            if k.eq_ignore_ascii_case("x-auth-token") {
                token = v.trim() == "fixture"
            }
            if k.eq_ignore_ascii_case("content-length") {
                size = v.trim().parse::<usize>().unwrap()
            }
        }
        assert!(token);
        let mut data = vec![0; size];
        reader.read_exact(&mut data).unwrap();
        if method == "POST" {
            assert_eq!(data, b"{}")
        }
    }
    const HEAD: [(&str, &str); 1] = [("X-Auth-Token", "fixture")];
    #[test]
    fn reuses_socket_and_keeps_status() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mock", l.local_addr().unwrap());
        let server = thread::spawn(move || {
            let mut r = BufReader::new(l.accept().unwrap().0);
            for (m, code) in [("GET", 400), ("GET", 200), ("POST", 200)] {
                read_req(&mut r, m);
                write!(
                    r.get_mut(),
                    "HTTP/1.1 {code} Case\r\nContent-Length: 2\r\n\r\n{{}}"
                )
                .unwrap();
            }
        });
        let c = client();
        for (m, code) in [("GET", 400), ("GET", 200), ("POST", 200)] {
            let r = request(
                &c,
                m,
                &url,
                &HEAD,
                if m == "POST" { Some(b"{}") } else { None },
                LIMIT,
            )
            .unwrap();
            assert_eq!(r.status, code);
            assert_eq!(r.body, b"{}");
        }
        server.join().unwrap();
    }
    #[test]
    fn dropped_post_not_repeated_and_no_redirects() {
        for redirect in [false, true] {
            let l = TcpListener::bind("127.0.0.1:0").unwrap();
            let url = format!("http://{}/mock", l.local_addr().unwrap());
            let target = url.clone();
            let server = thread::spawn(move || {
                let mut r = BufReader::new(l.accept().unwrap().0);
                read_req(&mut r, "GET");
                write!(
                    r.get_mut(),
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{{}}"
                )
                .unwrap();
                read_req(&mut r, "POST");
                if redirect {
                    write!(
                        r.get_mut(),
                        "HTTP/1.1 307 Redirect\r\nLocation: {target}\r\nContent-Length: 0\r\n\r\n"
                    )
                    .unwrap();
                }
                drop(r);
                l
            });
            let c = client();
            request(&c, "GET", &url, &HEAD, None, LIMIT).unwrap();
            let res = request(
                &c,
                "POST",
                &url,
                &HEAD,
                Some(b"{}"),
                Duration::from_millis(750),
            );
            if redirect {
                assert_eq!(res.unwrap().status, 307)
            } else {
                assert!(matches!(res, Err(HttpError::NoReply(_))))
            }
            let l = server.join().unwrap();
            l.set_nonblocking(true).unwrap();
            assert_eq!(
                l.accept().unwrap_err().kind(),
                std::io::ErrorKind::WouldBlock
            );
        }
    }
    #[test]
    fn bounds_time_on_slow_read() {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/mock", l.local_addr().unwrap());
        let server = thread::spawn(move || {
            let mut r = BufReader::new(l.accept().unwrap().0);
            read_req(&mut r, "GET");
            thread::sleep(Duration::from_millis(800));
            drop(r);
        });
        let c = client();
        let start = Instant::now();
        assert!(matches!(
            request(&c, "GET", &url, &HEAD, None, Duration::from_millis(150)),
            Err(HttpError::NoReply(_))
        ));
        assert!(start.elapsed() < Duration::from_millis(650));
        server.join().unwrap();
    }
    #[test]
    #[ignore = "public Swagger asset only, no arena, no auth"]
    fn public_document_connection() {
        let c = client();
        for _ in 0..3 {
            let start = Instant::now();
            let r = request(
                &c,
                "GET",
                "https://games.datsteam.dev/static/ratrace/docs/openapi/openapi.yml",
                &[],
                None,
                Duration::from_secs(5),
            )
            .unwrap();
            assert_eq!(r.status, 200);
            assert!(r.body.starts_with(b"openapi:"));
            println!("doc ms {}", start.elapsed().as_millis());
            thread::sleep(Duration::from_millis(500));
        }
    }
}
