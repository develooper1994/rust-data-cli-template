mod service;

use serde::Serialize;
use service::LocalService;
use std::error::Error;
use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use tiny_http::{Header, Method, Response, Server};

type AppResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

const DEFAULT_PORT: u16 = 8080;

#[derive(Serialize)]
struct Problem {
    #[serde(rename = "type")]
    kind: &'static str,
    title: &'static str,
    status: u16,
    code: &'static str,
}

impl Problem {
    fn new(status: u16, title: &'static str, code: &'static str) -> Self {
        Self {
            kind: "about:blank",
            title,
            status,
            code,
        }
    }
}

fn json_reply<T: Serialize + ?Sized>(
    request: tiny_http::Request,
    status: u16,
    body: &T,
) -> AppResult<()> {
    let content_type = if status >= 400 {
        "application/problem+json"
    } else {
        "application/json"
    };
    let mut response = Response::from_data(serde_json::to_vec(body)?)
        .with_status_code(status)
        .with_header(Header::from_bytes("Content-Type", content_type).expect("static header"));
    if status == 405 {
        response = response.with_header(Header::from_bytes("Allow", "GET").expect("static header"));
    }
    request.respond(response)?;
    Ok(())
}

fn route(request: tiny_http::Request, service: &LocalService) -> AppResult<()> {
    let path = request.url();
    if !matches!(path, "/v1/capabilities" | "/v1/examples") {
        return json_reply(request, 404, &Problem::new(404, "Not Found", "not_found"));
    }
    if request.method() != &Method::Get {
        return json_reply(
            request,
            405,
            &Problem::new(405, "Method Not Allowed", "method_not_allowed"),
        );
    }
    if path == "/v1/capabilities" {
        json_reply(request, 200, &service.capabilities())
    } else {
        json_reply(request, 200, service.list_examples())
    }
}

fn serve(port: u16, service: &LocalService) -> AppResult<()> {
    let server = Server::http(SocketAddrV4::new(Ipv4Addr::LOCALHOST, port))?;
    let addr = server
        .server_addr()
        .to_ip()
        .expect("server binds to an IPv4 socket");
    {
        let mut stdout = io::stdout().lock();
        writeln!(stdout, "LISTENING http://{addr}")?;
        stdout.flush()?;
    }
    for request in server.incoming_requests() {
        if let Err(error) = route(request, service) {
            eprintln!("response failed: {error}");
        }
    }
    Ok(())
}

fn print_json<T: Serialize + ?Sized>(value: &T) -> AppResult<()> {
    let mut stdout = io::stdout().lock();
    serde_json::to_writer(&mut stdout, value)?;
    writeln!(stdout)?;
    Ok(())
}

fn run() -> AppResult<()> {
    let service = LocalService;
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] | ["-h" | "--help"] => {
            println!(
                "Usage: {} <capabilities [--format json]|list-examples|serve [--port PORT]>",
                env!("CARGO_PKG_NAME")
            );
            Ok(())
        }
        ["capabilities"] | ["capabilities", "--format", "json"] => {
            print_json(&service.capabilities())
        }
        ["list-examples"] => print_json(service.list_examples()),
        ["serve"] => serve(DEFAULT_PORT, &service),
        ["serve", "--port", port] => serve(port.parse()?, &service),
        _ => Err("invalid arguments; try --help".into()),
    }
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
