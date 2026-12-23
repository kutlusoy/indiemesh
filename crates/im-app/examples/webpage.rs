//! A web page served by one node and opened by a browser (here a plain TCP
//! client) behind another (applications/programs section 7). The web server knows nothing
//! about the mesh: `Expose` hands it the connections of the mesh service,
//! and `Dial` makes the service appear on a local port of the other node.
//!
//! ```text
//! cargo run -p im-app --example webpage
//! ```
//!
//! With the desktop daemon the same is two commands:
//! `indiemesh expose site/1 127.0.0.1:8080` on the server side and
//! `indiemesh dial ADDRESS site/1 8080` on the other; a browser then opens
//! `http://127.0.0.1:8080/`.

use im_app::{
    bridge::{Config as BridgeConfig, Dial, Expose},
    Config, Node,
};
use im_core::identity::IdentityKey;
use std::{
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    thread,
    time::{Duration, Instant},
};

const WAIT: Duration = Duration::from_secs(2);
const PAGE: &str = "<html><body><h1>Hello from the mesh</h1></body></html>";

/// A tiny web server on loopback: answers every request with the page.
fn web_server() -> std::net::SocketAddr {
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            thread::spawn(move || {
                let mut request = [0u8; 1024];
                let _ = stream.read(&mut request);
                let _ = write!(
                    stream,
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{PAGE}",
                    PAGE.len()
                );
            });
        }
    });
    address
}

/// Serves the page on one node, dials it on the other and fetches `/`.
pub fn fetch_over_the_mesh() -> String {
    let mut server =
        Node::new(IdentityKey::from_seed(&[1; 32]).unwrap(), Config::default()).unwrap();
    let mut visitor =
        Node::new(IdentityKey::from_seed(&[2; 32]).unwrap(), Config::default()).unwrap();
    let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let address = listener.local_addr().unwrap();
    let left = TcpStream::connect_timeout(&address, WAIT).unwrap();
    let (right, _) = listener.accept().unwrap();
    thread::scope(|scope| {
        let accepted = scope.spawn(|| server.accept_tcp(right, |_| true, WAIT));
        visitor.connect_tcp(left, None, WAIT).unwrap();
        accepted.join().unwrap().unwrap();
    });

    let mut expose = Expose::new("site/1", web_server(), BridgeConfig::default(), |_| true);
    // The service must be listened on before the first visitor arrives.
    expose.poll(&mut server, &[]);
    let mut dial = Dial::bind(
        ([127, 0, 0, 1], 0).into(),
        server.peer_id(),
        "site/1",
        BridgeConfig::default(),
    )
    .unwrap();
    let mut browser = TcpStream::connect(dial.local_addr().unwrap()).unwrap();
    browser.set_nonblocking(true).unwrap();
    browser
        .write_all(b"GET / HTTP/1.1\r\nHost: site\r\nConnection: close\r\n\r\n")
        .unwrap();

    let mut answer = Vec::new();
    let mut buffer = [0u8; 4096];
    let end = Instant::now() + Duration::from_secs(10);
    while Instant::now() < end {
        let events = visitor.poll(Duration::from_millis(2));
        dial.poll(&mut visitor, &events);
        let events = server.poll(Duration::from_millis(2));
        expose.poll(&mut server, &events);
        match browser.read(&mut buffer) {
            Ok(0) => break,
            Ok(n) => answer.extend_from_slice(&buffer[..n]),
            Err(_) => {}
        }
    }
    String::from_utf8_lossy(&answer).into_owned()
}

fn main() {
    println!("{}", fetch_over_the_mesh());
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_page_is_served_across_the_mesh() {
        let answer = super::fetch_over_the_mesh();
        assert!(answer.starts_with("HTTP/1.1 200 OK"), "{answer}");
        assert!(answer.ends_with(super::PAGE), "{answer}");
    }
}
