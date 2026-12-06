mod archive;
mod service;
mod source;

use serde::Serialize;
use service::{IngestReceipt, LocalError, LocalService, Query, DATASET};
use std::error::Error;
use std::io::{self, Write};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::PathBuf;
use std::process::ExitCode;
use tiny_http::{Header, Method, Response, Server};

type AppResult<T> = Result<T, Box<dyn Error + Send + Sync>>;

const DEFAULT_PORT: u16 = 8080;
const PRODUCT: &str = env!("CARGO_PKG_NAME");

#[derive(Serialize)]
struct Problem {
    #[serde(rename = "type")]
    kind: &'static str,
    title: &'static str,
    status: u16,
    code: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    detail: Option<&'static str>,
}

impl Problem {
    fn new(status: u16, title: &'static str, code: &'static str) -> Self {
        Self {
            kind: "about:blank",
            title,
            status,
            code,
            detail: None,
        }
    }

    fn from_local(error: LocalError) -> Self {
        let (status, detail, code) = error.problem();
        let title = match status {
            400 => "Bad Request",
            404 => "Not Found",
            422 => "Unprocessable Content",
            503 => "Service Unavailable",
            _ => "Internal Server Error",
        };
        Self {
            detail: Some(detail),
            ..Self::new(status, title, code)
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

fn query_from_pairs<'a>(
    dataset: &str,
    pairs: impl Iterator<Item = (&'a str, &'a str)>,
) -> Result<Query<'a>, LocalError> {
    let (mut symbol, mut from, mut to) = (None, None, None);
    for (key, value) in pairs {
        let slot = match key {
            "symbol" => &mut symbol,
            "from" => &mut from,
            "to" => &mut to,
            _ => return Err(LocalError::Input),
        };
        if slot.replace(value).is_some() {
            return Err(LocalError::Input);
        }
    }
    Query::new(
        dataset,
        symbol.ok_or(LocalError::Input)?,
        from.ok_or(LocalError::Input)?,
        to.ok_or(LocalError::Input)?,
    )
}

fn reply<T: Serialize>(
    request: tiny_http::Request,
    result: Result<T, LocalError>,
) -> AppResult<()> {
    match result {
        Ok(value) => json_reply(request, 200, &value),
        Err(error) => {
            let problem = Problem::from_local(error);
            json_reply(request, problem.status, &problem)
        }
    }
}

fn route(request: tiny_http::Request, service: &LocalService) -> AppResult<()> {
    let uri = request.url().to_owned();
    let uri = uri.as_str();
    let (path, raw_query) = uri.split_once('?').unwrap_or((uri, ""));
    let is_dataset = path == "/v1/datasets/examples";
    if !is_dataset && !matches!(uri, "/v1/capabilities" | "/v1/examples" | "/v1/status") {
        return json_reply(request, 404, &Problem::new(404, "Not Found", "not_found"));
    }
    if request.method() != &Method::Get {
        return json_reply(
            request,
            405,
            &Problem::new(405, "Method Not Allowed", "method_not_allowed"),
        );
    }
    match path {
        "/v1/capabilities" => json_reply(request, 200, &service.capabilities()),
        "/v1/examples" => json_reply(request, 200, service.list_examples()),
        "/v1/status" => reply(request, service.status()),
        _ => {
            let pairs = raw_query
                .split('&')
                .map(|part| part.split_once('=').unwrap_or(("", "")));
            let result = query_from_pairs(DATASET, pairs).and_then(|query| service.query(query));
            reply(request, result)
        }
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

fn cli_query<'a>(dataset: &str, flags: &'a [&'a str]) -> Result<Query<'a>, LocalError> {
    let pairs = flags.chunks_exact(2);
    if !pairs.remainder().is_empty() {
        return Err(LocalError::Input);
    }
    let mut formats = 0;
    for pair in pairs.clone().filter(|pair| pair[0] == "--format") {
        formats += 1;
        if pair[1] != "json" || formats != 1 {
            return Err(LocalError::Input);
        }
    }
    query_from_pairs(
        dataset,
        pairs
            .filter(|pair| pair[0] != "--format")
            .map(|pair| (pair[0].strip_prefix("--").unwrap_or(""), pair[1])),
    )
}

fn db_arg(args: &[String]) -> Result<(PathBuf, Vec<&str>), LocalError> {
    let mut rest = Vec::with_capacity(args.len());
    let mut path = None;
    let mut args = args.iter().map(String::as_str);
    while let Some(arg) = args.next() {
        if arg == "--db" {
            if path.is_some() {
                return Err(LocalError::Input);
            }
            let value = args
                .next()
                .filter(|value| !value.is_empty() && !value.starts_with("--"))
                .ok_or(LocalError::Input)?;
            path = Some(PathBuf::from(value));
        } else {
            rest.push(arg);
        }
    }
    let setting = format!("{}_DB", PRODUCT.to_ascii_uppercase().replace('-', "_"));
    let path = path
        .or_else(|| std::env::var_os(setting).map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(format!("{PRODUCT}.sqlite3")));
    Ok((path, rest))
}

fn print_receipt(receipt: IngestReceipt<'_>) -> AppResult<ExitCode> {
    print_json(&receipt)?;
    io::stdout().flush()?;
    Ok(ExitCode::from(receipt.exit_status()))
}

fn run() -> AppResult<ExitCode> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (db, args) = db_arg(&args)?;
    let service = LocalService::new(db);
    match args.as_slice() {
        ["-V" | "--version"] => {
            println!("{PRODUCT} {}", env!("CARGO_PKG_VERSION"));
            Ok(())
        }
        [] | ["-h" | "--help"] => {
            println!(
                concat!(
                    "Usage: {} [--db PATH] COMMAND\n",
                    "  capabilities [--format json]\n",
                    "  list-examples\n",
                    "  query examples --symbol SYMBOL --from YYYY-MM-DD --to YYYY-MM-DD [--format json]\n",
                    "  status [--local] [--format json]\n",
                    "  update [examples]\n",
                    "  backfill examples --from YYYY-MM-DD --to YYYY-MM-DD\n",
                    "  serve [--port PORT]\n",
                    "  --version",
                ),
                PRODUCT
            );
            Ok(())
        }
        ["capabilities"] | ["capabilities", "--format", "json"] => {
            print_json(&service.capabilities())
        }
        ["list-examples"] => print_json(service.list_examples()),
        ["query", dataset, flags @ ..] => {
            let query = cli_query(dataset, flags)?;
            print_json(&service.query(query)?)
        }
        ["status"]
        | ["status", "--local"]
        | ["status", "--format", "json"]
        | ["status", "--local", "--format", "json"]
        | ["status", "--format", "json", "--local"] => print_json(&service.status()?),
        ["update"] => return print_receipt(service.update(DATASET, None)?),
        ["update", dataset] => return print_receipt(service.update(dataset, None)?),
        ["backfill", dataset, "--from", from, "--to", to] => {
            return print_receipt(service.update(dataset, Some((from, to)))?)
        }
        ["serve"] => serve(DEFAULT_PORT, &service),
        ["serve", "--port", port] => serve(port.parse()?, &service),
        _ => Err("invalid arguments; try --help".into()),
    }?;
    Ok(ExitCode::SUCCESS)
}

fn main() -> ExitCode {
    match run() {
        Ok(status) => status,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}
