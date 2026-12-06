use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const BIN: &str = env!(concat!("CARGO_BIN_EXE_", env!("CARGO_PKG_NAME")));

struct RunningServer(Child);

impl Drop for RunningServer {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn start_server() -> (RunningServer, SocketAddr) {
    let mut child = RunningServer(
        Command::new(BIN)
            .args(["serve", "--port", "0"])
            .stdout(Stdio::piped())
            .spawn()
            .expect("launch fixture server"),
    );
    let stdout = child.0.stdout.take().unwrap();
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut line = String::new();
        let _ = tx.send(BufReader::new(stdout).read_line(&mut line).map(|_| line));
    });
    let line = rx
        .recv_timeout(Duration::from_secs(15))
        .expect("server startup timeout")
        .expect("read server startup");
    let addr: SocketAddr = line
        .trim_end()
        .strip_prefix("LISTENING http://")
        .expect("startup announcement")
        .parse()
        .expect("IPv4 listener");
    assert_eq!(addr.ip(), Ipv4Addr::LOCALHOST);
    (child, addr)
}

fn cli(args: &[&str]) -> Value {
    let output = Command::new(BIN).args(args).output().unwrap();
    assert!(output.status.success(), "{:?}", output);
    serde_json::from_slice(&output.stdout).unwrap()
}

// Test-only client for this server's loopback response; production HTTP uses tiny_http.
fn http(addr: SocketAddr, method: &str, path: &str) -> (u16, Value) {
    let timeout = Duration::from_secs(5);
    let mut client = TcpStream::connect_timeout(&addr, timeout).unwrap();
    client.set_read_timeout(Some(timeout)).unwrap();
    client.set_write_timeout(Some(timeout)).unwrap();
    write!(
        client,
        "{method} {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .unwrap();
    let mut response = String::new();
    client.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    let status = head
        .lines()
        .next()
        .unwrap()
        .split_whitespace()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap();
    let content_type = if status >= 400 {
        "content-type: application/problem+json"
    } else {
        "content-type: application/json"
    };
    assert!(head.to_ascii_lowercase().contains(content_type));
    if status == 405 {
        assert!(head.to_ascii_lowercase().contains("allow: get"));
    }
    (status, serde_json::from_str(body).unwrap())
}

#[test]
fn cli_and_http_share_the_local_contract() {
    let (_server, addr) = start_server();
    let capabilities = cli(&["capabilities"]);
    assert_eq!(cli(&["capabilities", "--format", "json"]), capabilities);
    assert_eq!(
        capabilities,
        json!({
            "product": env!("CARGO_PKG_NAME"),
            "api_version": "v1",
            "read_source": "local",
            "datasets": ["examples"],
            "operations": ["getCapabilities", "listExamples"]
        })
    );
    assert_eq!(http(addr, "GET", "/v1/capabilities"), (200, capabilities));
    let examples = cli(&["list-examples"]);
    assert_eq!(
        examples,
        json!([
            {"id":"alpha","label":"Local example A"},
            {"id":"beta","label":"Local example B"}
        ])
    );
    assert_eq!(http(addr, "GET", "/v1/examples"), (200, examples));
    assert_eq!(
        http(addr, "GET", "/v1/unknown"),
        (
            404,
            json!({"type":"about:blank","title":"Not Found","status":404,"code":"not_found"})
        )
    );
    assert_eq!(
        http(addr, "POST", "/v1/capabilities"),
        (
            405,
            json!({"type":"about:blank","title":"Method Not Allowed","status":405,"code":"method_not_allowed"})
        )
    );
}

#[test]
fn cli_rejects_non_loopback_configuration() {
    let output = Command::new(BIN)
        .args(["serve", "--bind", "0.0.0.0"])
        .output()
        .unwrap();
    assert!(!output.status.success());
}

#[test]
fn cli_rejects_unsupported_format() {
    let output = Command::new(BIN)
        .args(["capabilities", "--format", "text"])
        .output()
        .unwrap();
    assert!(!output.status.success());
}
