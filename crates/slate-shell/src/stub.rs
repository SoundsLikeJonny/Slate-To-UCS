//! A loopback stub of `ttucs serve` for the unit tests.
//!
//! The stub answers a fixed number of connections on a port the operating system picks, so
//! no test binds a fixed port, reads the wall clock or waits on a timer.

use std::io::{Read, Write};
use std::net::TcpListener;
use std::time::Duration;

use slate_engine::{Client, Endpoint};

/// Serve `requests` connections, answering each with the status and body `handler` returns
/// for that request line. Returns the port the listener bound.
pub(crate) fn spawn_router<F>(requests: usize, handler: F) -> u16
where
    F: Fn(&str) -> (u16, String) + Send + 'static,
{
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    std::thread::spawn(move || {
        for _ in 0..requests {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            let mut sink = [0u8; 4096];
            let n = stream.read(&mut sink).unwrap_or(0);
            let request_line = String::from_utf8_lossy(&sink[..n])
                .lines()
                .next()
                .unwrap_or_default()
                .to_string();
            let (status, body) = handler(&request_line);
            let response = format!(
                "HTTP/1.1 {status} X\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    port
}

/// A client bound to the stub on `port`, with a short timeout so a stuck stub fails fast.
pub(crate) fn client_on(port: u16) -> Client {
    Client::with_timeout(
        Endpoint {
            schema_version: 1,
            host: "127.0.0.1".to_string(),
            port,
            token: "t".to_string(),
            pid: 1,
            started: String::new(),
            ttucs_version: String::new(),
        },
        Duration::from_secs(5),
    )
}
