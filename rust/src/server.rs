use std::{
    io::{self, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use serde_json::json;
use tungstenite::{
    Error, HandshakeError, Message, ServerHandshake, WebSocket,
    handshake::{
        MidHandshake,
        server::{Callback, ErrorResponse, Request, Response},
    },
    http::StatusCode,
    protocol::{CloseFrame, WebSocketConfig, frame::coding::CloseCode},
};

/// One loopback listener shared by all OBS sources. Only the worker touches sockets.
pub struct Server {
    tx: Sender<Command>,
    worker: Option<JoinHandle<()>>,
    #[cfg(test)]
    pub(crate) addr: std::net::SocketAddr,
}

enum Command {
    Kill(Instant, Message),
    Stop,
}

impl Server {
    pub fn bind(port: u16) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
        listener.set_nonblocking(true)?;
        #[cfg(test)]
        let addr = listener.local_addr()?;
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("obs".into())
            .spawn(move || serve(listener, rx))?;
        Ok(Self {
            tx,
            worker: Some(worker),
            #[cfg(test)]
            addr,
        })
    }

    pub fn publish_kill(&self, text: &str, in_match: u32, in_match_streak: u32, total_streak: u32) {
        let at = Instant::now();
        let payload = json!({
            "version": 1,
            "type": "kill",
            "text": text,
            "in_match": in_match,
            "in_match_streak": in_match_streak,
            "total_streak": total_streak,
        });
        let _ = self
            .tx
            .send(Command::Kill(at, Message::text(payload.to_string())));
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Stop);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

fn serve(listener: TcpListener, rx: Receiver<Command>) {
    let mut pending = Vec::new();
    let mut clients: Vec<Client> = Vec::new();
    loop {
        // A burst of connections or a partial handshake must not stall broadcasts.
        for stream in listener.incoming().take(32).map_while(Result::ok) {
            if let Ok(handshake) = Pending::new(stream) {
                pending.push(handshake);
            }
        }
        pending = pending
            .into_iter()
            .filter_map(|p| p.poll(&mut clients))
            .collect();
        clients.retain_mut(Client::poll);

        match rx.recv_timeout(Duration::from_millis(50)) {
            Ok(Command::Kill(at, message)) => {
                // Exclude sources that connected while the event was in the channel.
                clients.retain_mut(|c| c.joined > at || c.socket.send(message.clone()).is_ok());
            }
            Err(RecvTimeoutError::Timeout) => {}
            Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    for mut client in clients {
        let _ = client.socket.close(Some(CloseFrame {
            code: CloseCode::Away,
            reason: Default::default(),
        }));
    }
}

struct Client {
    joined: Instant,
    socket: WebSocket<TcpStream>,
}

impl Client {
    fn poll(&mut self) -> bool {
        // Tungstenite queues replies to ping and close frames on read.
        match self.socket.read() {
            Ok(message) => self.socket.flush().is_ok() && !message.is_close(),
            Err(Error::Io(e)) => e.kind() == io::ErrorKind::WouldBlock,
            Err(_) => false,
        }
    }
}

struct EventsPath;

impl Callback for EventsPath {
    fn on_request(self, request: &Request, response: Response) -> Result<Response, ErrorResponse> {
        if request.uri().path() == "/v1/events" {
            return Ok(response);
        }
        let mut error = ErrorResponse::new(None);
        *error.status_mut() = StatusCode::NOT_FOUND;
        Err(error)
    }
}

struct Pending {
    started: Instant,
    stream: TcpStream,
    handshake: MidHandshake<ServerHandshake<TcpStream, EventsPath>>,
}

impl Pending {
    fn new(stream: TcpStream) -> io::Result<Self> {
        stream.set_nonblocking(true)?;
        let config = WebSocketConfig::default()
            .read_buffer_size(4096)
            .write_buffer_size(0)
            .max_frame_size(Some(65536))
            .max_message_size(Some(65536));
        let handshake = ServerHandshake::start(stream.try_clone()?, EventsPath, Some(config));
        Ok(Self {
            started: Instant::now(),
            stream,
            handshake,
        })
    }

    fn poll(mut self, clients: &mut Vec<Client>) -> Option<Self> {
        if self.started.elapsed() > Duration::from_secs(5) {
            return None;
        }
        match self.handshake.handshake() {
            Ok(mut socket) => {
                let joined = Instant::now();
                let ready = Message::text(r#"{"version":1,"type":"ready"}"#);
                if socket.send(ready).is_ok() {
                    clients.push(Client { joined, socket });
                }
            }
            Err(HandshakeError::Interrupted(handshake)) => {
                self.handshake = handshake;
                return Some(self);
            }
            Err(HandshakeError::Failure(Error::Protocol(_))) => {
                // Regular HTTP requests fail before the path callback runs.
                let _ = self.stream.write_all(
                    b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                );
            }
            Err(HandshakeError::Failure(_)) => {}
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;
    use std::io::Read;

    fn connect(server: &Server) -> TcpStream {
        let stream = TcpStream::connect(server.addr).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        stream
    }

    fn subscribe(server: &Server) -> WebSocket<TcpStream> {
        let url = format!("ws://{}/v1/events", server.addr);
        let (mut socket, _) = tungstenite::client(url, connect(server)).unwrap();
        assert_eq!(read(&mut socket), json!({"version": 1, "type": "ready"}));
        socket
    }

    fn read(socket: &mut WebSocket<TcpStream>) -> Value {
        serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap()
    }

    #[test]
    fn broadcasts_only_new_kills_to_each_connected_source() {
        let server = Server::bind(0).unwrap();
        server.publish_kill("old", 1, 1, 3);
        let mut first = subscribe(&server);
        let mut second = subscribe(&server);
        server.publish_kill("Double Kill", 2, 2, 4);
        let kill = json!({
            "version": 1, "type": "kill", "text": "Double Kill",
            "in_match": 2, "in_match_streak": 2, "total_streak": 4,
        });
        assert_eq!(read(&mut first), kill);
        assert_eq!(read(&mut second), kill);
        first.close(None).unwrap();
        let mut replacement = subscribe(&server);
        server.publish_kill("new", 3, 1, 1);
        assert_eq!(read(&mut second)["text"], "new");
        assert_eq!(read(&mut replacement)["text"], "new");
    }

    #[test]
    fn rejects_http_and_unknown_websocket_paths() {
        let server = Server::bind(0).unwrap();
        let mut stream = connect(&server);
        stream
            .write_all(b"GET /v1/events HTTP/1.1\r\nHost: localhost\r\n\r\n")
            .unwrap();
        let mut reply = String::new();
        stream.read_to_string(&mut reply).unwrap();
        assert!(reply.starts_with("HTTP/1.1 404"));

        let url = format!("ws://{}/kill", server.addr);
        assert!(matches!(
            tungstenite::client(url, connect(&server)),
            Err(HandshakeError::Failure(Error::Http(response))) if response.status() == StatusCode::NOT_FOUND
        ));
    }

    #[test]
    fn stalled_handshake_does_not_block_clients_or_shutdown() {
        let server = Server::bind(0).unwrap();
        let _stalled = connect(&server);
        let mut client = subscribe(&server);
        client
            .send(Message::Ping(b"obs".as_slice().into()))
            .unwrap();
        assert_eq!(
            client.read().unwrap(),
            Message::Pong(b"obs".as_slice().into())
        );
        drop(server);
        assert!(
            matches!(client.read().unwrap(), Message::Close(Some(frame)) if frame.code == CloseCode::Away)
        );
    }

    #[test]
    fn drop_releases_the_loopback_port() {
        let server = Server::bind(0).unwrap();
        let port = server.addr.port();
        assert!(Server::bind(port).is_err());
        drop(server);
        let _replacement = Server::bind(port).unwrap();
    }
}
