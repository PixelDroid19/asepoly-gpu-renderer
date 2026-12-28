//! Per-launch credentials are inherited from the parent. Keep them out of the
//! WebSocket URL, error responses, and renderer logs.
use model3d_gpu::MAX_MESSAGE;
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::{Duration, Instant};

use tungstenite::handshake::server::{Request, Response};
use tungstenite::protocol::WebSocketConfig;
use tungstenite::{Message as Packet, WebSocket};

const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(2);
pub const MAX_CONNECTIONS: usize = 8;

// Limit the whole greeting, including HTTP, even when it arrives in several reads.
pub struct LocalStream {
    socket: TcpStream,
    deadline: Option<Instant>,
}

impl LocalStream {
    fn remaining(&self) -> io::Result<Option<Duration>> {
        self.deadline
            .map(|end| {
                end.checked_duration_since(Instant::now())
                    .filter(|t| !t.is_zero())
                    .ok_or_else(|| io::Error::from(io::ErrorKind::TimedOut))
            })
            .transpose()
    }
}

impl Read for LocalStream {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(time) = self.remaining()? {
            self.socket.set_read_timeout(Some(time))?;
        }
        self.socket.read(buf)
    }
}

impl Write for LocalStream {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(time) = self.remaining()? {
            self.socket.set_write_timeout(Some(time))?;
        }
        self.socket.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.socket.flush()
    }
}

pub struct Session {
    pub port: u16,
    hello: String,
    request: String,
    response: String,
}

impl Session {
    pub fn parse(value: &str) -> Option<Self> {
        let mut fields = value.split(':');
        let port = fields.next()?.parse::<u16>().ok()?;
        let client = fields.next()?;
        let server = fields.next()?;
        let valid = |s: &str| {
            s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()) && s != "0".repeat(32)
        };
        if port < 1024
            || fields.next().is_some()
            || !valid(client)
            || !valid(server)
            || client.eq_ignore_ascii_case(server)
        {
            return None;
        }
        Some(Self {
            port,
            hello: format!("hello {server}"),
            request: format!("session {client}"),
            response: format!("ready {server}"),
        })
    }

    fn allowed(&self, req: &Request) -> bool {
        let host = format!("127.0.0.1:{}", self.port);
        let origin = format!("ws://{host}");
        let mut hosts = req.headers().get_all("host").iter();
        let mut origins = req.headers().get_all("origin").iter();
        req.uri() == "/"
            && hosts.next().is_some_and(|v| v == host.as_str())
            && hosts.next().is_none()
            && origins.next().is_none_or(|v| v == origin.as_str())
            && origins.next().is_none()
    }

    pub fn connect(
        &self,
        stream: TcpStream,
        adapter: &str,
    ) -> Result<WebSocket<LocalStream>, &'static str> {
        stream.set_nodelay(true).map_err(|_| "socket setup")?;
        let stream = LocalStream {
            socket: stream,
            deadline: Some(Instant::now() + HANDSHAKE_TIMEOUT),
        };
        let config = WebSocketConfig::default()
            .read_buffer_size(8192)
            .max_message_size(Some(128))
            .max_frame_size(Some(128));
        let mut ws = tungstenite::accept_hdr_with_config(
            stream,
            |req: &Request, response: Response| {
                if self.allowed(req) {
                    Ok(response)
                } else {
                    let mut error = tungstenite::http::Response::new(None);
                    *error.status_mut() = tungstenite::http::StatusCode::FORBIDDEN;
                    Err(error)
                }
            },
            Some(config),
        )
        .map_err(|_| "handshake rejected")?;
        ws.send(Packet::text(self.hello.clone()))
            .map_err(|_| "greeting failed")?;
        if !matches!(ws.read(), Ok(Packet::Text(value)) if value.as_str() == self.request) {
            return Err("session rejected");
        }

        // An editor may stay idle indefinitely while its user paints in 2D.
        let stream = ws.get_mut();
        stream.remaining().map_err(|_| "greeting timed out")?;
        stream.deadline = None;
        stream
            .socket
            .set_read_timeout(None)
            .map_err(|_| "socket setup")?;
        stream
            .socket
            .set_write_timeout(Some(Duration::from_secs(15)))
            .map_err(|_| "socket setup")?;
        ws.set_config(|c| {
            c.max_message_size = Some(MAX_MESSAGE);
            c.max_frame_size = Some(MAX_MESSAGE);
        });
        ws.send(Packet::text(format!("{} {adapter}", self.response)))
            .map_err(|_| "greeting failed")?;
        Ok(ws)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn handshake_deadline_expires_but_editor_sessions_can_remain_idle() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let socket = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        let mut stream = LocalStream {
            socket,
            deadline: Some(Instant::now()),
        };
        assert_eq!(
            stream.read(&mut [0; 1]).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(
            stream.write(&[1]).unwrap_err().kind(),
            io::ErrorKind::TimedOut
        );
        stream.deadline = None;
        assert!(stream.remaining().unwrap().is_none());
    }

    #[test]
    fn requires_two_distinct_credentials_and_a_nonprivileged_port() {
        let a = "1".repeat(32);
        let b = "2".repeat(32);
        for bad in [
            "".into(),
            format!("80:{a}:{b}"),
            format!("49152:{a}:{a}"),
            format!("49152:{a}:{b}:extra"),
            format!("49152:{}:{b}", "0".repeat(32)),
        ] {
            assert!(Session::parse(&bad).is_none());
        }
    }

    #[test]
    fn only_local_native_clients_can_start_a_session() {
        let session =
            Session::parse(&format!("49152:{}:{}", "a".repeat(32), "b".repeat(32))).unwrap();
        let mut req = Request::new(());
        req.headers_mut()
            .insert("host", "127.0.0.1:49152".parse().unwrap());
        assert!(session.allowed(&req));
        req.headers_mut()
            .insert("origin", "ws://127.0.0.1:49152".parse().unwrap());
        assert!(session.allowed(&req));
        req.headers_mut().append("origin", "null".parse().unwrap());
        assert!(!session.allowed(&req));
        req.headers_mut()
            .insert("origin", "https://example.org".parse().unwrap());
        assert!(!session.allowed(&req));
        req.headers_mut().remove("origin");
        req.headers_mut()
            .insert("host", "example.org".parse().unwrap());
        assert!(!session.allowed(&req));
    }
}
