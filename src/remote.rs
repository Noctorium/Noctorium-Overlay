//! The connection to Noctorium, copied from Noctorium Rust's src/remote.rs: the overlay plays nothing itself. It
//! says what it wants down the player page's own connection, `/api/live`, and shows what Noctorium says back.

use serde_json::{json, Value};
use std::net::TcpStream;
use std::sync::mpsc::{channel, Receiver, Sender, TryRecvError};
use std::time::Duration;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Message, WebSocket};

/// What the overlay says when it was not opened by Noctorium.
pub const NOT_FROM_NOCTORIUM: &str = "Open Noctorium Overlay from Noctorium: Settings › Front end.";

/// Where Noctorium's page is: `given` (NOCTORIUM_ADDRESS), and only one on this computer, the only kind it hands out.
pub fn address(given: Option<String>) -> Result<String, String> {
    let address = given.unwrap_or_default().trim().to_string();
    let ours = ["http://127.0.0.1:", "http://localhost:", "http://[::1]:"].iter().find_map(|p| address.strip_prefix(p));
    let port = ours.map(|rest| rest.split(['/', '?']).next().unwrap_or(""));
    match port {
        Some(port) if !port.is_empty() && port.chars().all(|c| c.is_ascii_digit()) => Ok(address),
        _ => Err(NOT_FROM_NOCTORIUM.into()),
    }
}

/// The page's connection, from the address with its key: `http://127.0.0.1:7320/?key=k` → `ws://127.0.0.1:7320/api/live?key=k`.
fn live_address(address: &str) -> Option<String> {
    let mut url = url::Url::parse(address).ok()?;
    url.set_scheme("ws").ok()?;
    url.set_path("/api/live");
    Some(url.to_string())
}

/// What Noctorium said.
#[derive(Debug)]
pub enum News {
    /// One part of its state, by name, as the page gets it: `playback`, `queue`...
    Part(String, Value),
    /// Something to show for a moment, and whether it went wrong.
    Notice(String, bool),
    /// The connection went; it is made again until Noctorium is back.
    Lost,
}

/// The connection to Noctorium, kept by a thread of its own.
pub struct Remote {
    commands: Sender<Value>,
}

impl Remote {
    pub fn connect(address: &str, tell: impl Fn(News) + Send + 'static) -> Remote {
        let (commands, receiver) = channel::<Value>();
        let live = live_address(address);
        let _ = std::thread::Builder::new().name("noctorium".into()).spawn(move || {
            let Some(live) = live else { return };
            loop {
                match tungstenite::connect(live.as_str()) {
                    Ok((socket, _)) => {
                        if !keep(socket, &receiver, &tell) {
                            return;
                        }
                        tell(News::Lost);
                    }
                    Err(_) => tell(News::Lost),
                }
                std::thread::sleep(Duration::from_secs(1));
            }
        });
        Remote { commands }
    }

    /// One of the page's commands: `{"type": "toggle"}`, `{"type": "jump", "index": 2}`...
    pub fn command(&self, command: Value) {
        let _ = self.commands.send(command);
    }
}

/// Reads and writes until the connection goes (true) or the window does (false).
fn keep(mut socket: WebSocket<MaybeTlsStream<TcpStream>>, commands: &Receiver<Value>, tell: &impl Fn(News)) -> bool {
    if let MaybeTlsStream::Plain(stream) = socket.get_ref() {
        let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
    }
    let mut id = 0u64;
    loop {
        loop {
            match commands.try_recv() {
                Ok(command) => {
                    id += 1;
                    let text = json!({ "kind": "command", "id": id, "command": command }).to_string();
                    if socket.send(Message::text(text)).is_err() {
                        return true;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return false,
            }
        }
        match socket.read() {
            Ok(Message::Text(text)) => {
                if let Some(news) = news_in(text.as_str()) {
                    tell(news);
                }
            }
            Ok(_) => {}
            Err(tungstenite::Error::Io(e)) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
            Err(_) => return true,
        }
    }
}

/// What one message from Noctorium says, if it is anything the overlay shows.
fn news_in(text: &str) -> Option<News> {
    let message: Value = serde_json::from_str(text).ok()?;
    match message["kind"].as_str()? {
        "part" => Some(News::Part(message["name"].as_str()?.to_string(), message["data"].clone())),
        "notice" => Some(News::Notice(message["text"].as_str()?.to_string(), message["tone"].as_str() == Some("bad"))),
        "reply" => message["error"].as_str().map(|e| News::Notice(e.to_string(), true)),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_an_address_on_this_computer_is_taken() {
        assert_eq!(address(Some("http://127.0.0.1:7320/?key=k".into())), Ok("http://127.0.0.1:7320/?key=k".into()));
        for bad in [None, Some(""), Some("nonsense"), Some("http://192.168.1.4:7320/"), Some("http://127.0.0.1:80@example.com/"), Some("https://127.0.0.1:7320/")] {
            assert_eq!(address(bad.map(str::to_string)), Err(NOT_FROM_NOCTORIUM.into()), "{bad:?}");
        }
    }

    #[test]
    fn the_connection_is_the_pages_own() {
        assert_eq!(live_address("http://127.0.0.1:7320/?key=abc").as_deref(), Some("ws://127.0.0.1:7320/api/live?key=abc"));
    }

    #[test]
    fn what_noctorium_says_is_read() {
        assert!(matches!(news_in(r#"{"kind":"part","name":"queue","data":{"tracks":[]}}"#), Some(News::Part(n, _)) if n == "queue"));
        assert!(matches!(news_in(r#"{"kind":"reply","id":1,"error":"No track"}"#), Some(News::Notice(_, true))));
        assert!(news_in(r#"{"kind":"reply","id":1}"#).is_none());
    }

    /// Against a running Noctorium: `NOCTORIUM_ADDRESS=… cargo test -- --ignored playback_comes_from_noctorium`.
    #[test]
    #[ignore]
    fn playback_comes_from_noctorium() {
        let address = address(std::env::var("NOCTORIUM_ADDRESS").ok()).expect("NOCTORIUM_ADDRESS");
        let (tell, heard) = channel();
        let _remote = Remote::connect(&address, move |news| {
            if let News::Part(name, _) = news {
                let _ = tell.send(name);
            }
        });
        while heard.recv_timeout(Duration::from_secs(10)).expect("parts from Noctorium") != "playback" {}
    }
}
