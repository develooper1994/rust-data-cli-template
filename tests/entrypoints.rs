use serde_json::{json, Value};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    mpsc,
};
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

fn start_server(db: Option<&Path>) -> (RunningServer, SocketAddr) {
    let mut command = Command::new(BIN);
    if let Some(path) = db {
        command.arg("--db").arg(path);
    }
    let mut child = RunningServer(
        command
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
    let (_server, addr) = start_server(None);
    let capabilities = cli(&["capabilities"]);
    assert_eq!(cli(&["capabilities", "--format", "json"]), capabilities);
    assert_eq!(
        capabilities,
        json!({
            "product": env!("CARGO_PKG_NAME"),
            "api_version": "v1",
            "read_source": "local",
            "datasets": ["examples"],
            "operations": ["getCapabilities", "listExamples", "queryExamples", "getStatus"]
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

struct ArchiveFixture(PathBuf);

impl ArchiveFixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        loop {
            let dir = std::env::temp_dir().join(format!(
                "data-cli-template-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&dir) {
                Ok(()) => return Self(dir),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("test directory: {error}"),
            }
        }
    }

    fn db(&self) -> PathBuf {
        self.0.join("fixture.sqlite3")
    }

    fn output(&self, args: &[&str]) -> std::process::Output {
        Command::new(BIN)
            .arg("--db")
            .arg(self.db())
            .args(args)
            .output()
            .unwrap()
    }

    fn cli(&self, args: &[&str]) -> Value {
        let output = self.output(args);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn error(&self, args: &[&str], code: &str) {
        let output = self.output(args);
        assert!(!output.status.success(), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).starts_with(code),
            "{output:?}"
        );
    }

    fn query(&self, symbol: &str, from: &str, to: &str) -> Value {
        self.cli(&[
            "query", "examples", "--symbol", symbol, "--from", from, "--to", to, "--format", "json",
        ])
    }
}

impl Drop for ArchiveFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const DATASET_ROUTE: &str = "/v1/datasets/examples";
const QUERY_PATH: &str = "/v1/datasets/examples?symbol=ALPHA&from=2025-01-02&to=2025-01-04";
const PLANNED_DATES: &[&str] = &[
    "query",
    "examples",
    "--symbol",
    "ALPHA",
    "--from",
    "2025-01-02",
    "--to",
    "2025-01-04",
    "--format",
    "json",
];

#[test]
fn canonical_parity_and_no_archive_writes() {
    let fixture = ArchiveFixture::new();
    let updated = fixture.cli(&["update", "examples"]);
    assert_eq!(
        updated,
        json!({
            "dataset":"examples", "outcome":"updated", "changed_rows":2, "newly_covered_days":3,
            "requested_range":{"from":"2025-01-02","to":"2025-01-04"}
        })
    );

    let snapshot = fs::read(fixture.db()).unwrap();
    let (_server, addr) = start_server(Some(&fixture.db()));
    let query = fixture.cli(PLANNED_DATES);
    assert_eq!(
        query,
        json!({
            "api_version":"v1", "dataset":"examples", "source":"local",
            "query":{"symbol":"ALPHA","from":"2025-01-02","to":"2025-01-04"},
            "coverage":{"state":"covered"},
            "rows":[{"symbol":"ALPHA","date":"2025-01-02","value":120},
                    {"symbol":"ALPHA","date":"2025-01-04","value":135}]
        })
    );
    assert_eq!(http(addr, "GET", QUERY_PATH), (200, query.clone()));
    assert_eq!(fixture.query("alpha", "2025-01-02", "2025-01-04"), query);
    assert_eq!(
        http(addr, "GET", &QUERY_PATH.replace("ALPHA", "alpha")),
        (200, query.clone())
    );

    let reordered = Command::new(BIN)
        .args([
            "query",
            "examples",
            "--to",
            "2025-01-04",
            "--symbol",
            "alpha",
            "--from",
            "2025-01-02",
            "--db",
        ])
        .arg(fixture.db())
        .output()
        .unwrap();
    assert!(reordered.status.success(), "{reordered:?}");
    assert_eq!(
        serde_json::from_slice::<Value>(&reordered.stdout).unwrap(),
        query
    );
    assert_eq!(
        fixture.cli(&[
            "query",
            "examples",
            "--to",
            "2025-01-04",
            "--format",
            "json",
            "--from",
            "2025-01-02",
            "--symbol",
            "ALPHA"
        ]),
        query
    );
    let status = fixture.cli(&["status", "--format", "json"]);
    assert_eq!(status["coverage_days"], 3);
    assert!(status["last_run"]["at_utc"]
        .as_str()
        .unwrap()
        .ends_with('Z'));
    for args in [
        &["status", "--local"][..],
        &["status", "--local", "--format", "json"][..],
        &["status", "--format", "json", "--local"][..],
    ] {
        assert_eq!(fixture.cli(args), status);
    }
    assert_eq!(http(addr, "GET", "/v1/status"), (200, status));
    assert_eq!(http(addr, "POST", QUERY_PATH).0, 405);
    assert_eq!(http(addr, "POST", "/v1/status").0, 405);
    assert_eq!(http(addr, "POST", "/v1/update").0, 404);
    assert_eq!(fs::read(fixture.db()).unwrap(), snapshot);
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 1);

    let repeated = fixture.cli(&["update"]);
    assert_eq!(
        repeated,
        json!({
            "dataset":"examples", "outcome":"current", "changed_rows":0, "newly_covered_days":0,
            "requested_range":{"from":"2025-01-02","to":"2025-01-04"}
        })
    );
    assert_eq!(fixture.cli(PLANNED_DATES), query);
    assert_eq!(fixture.cli(&["status"])["coverage_days"], 3);
    assert_eq!(fixture.cli(&["status"])["last_run"]["outcome"], "current");
}

#[test]
fn validation_precedes_io_and_missing_archive_is_not_created() {
    let fixture = ArchiveFixture::new();
    fixture.error(PLANNED_DATES, "archive_missing");
    fixture.error(&["status", "--format", "json"], "archive_missing");
    fixture.error(
        &[
            "query",
            "examples",
            "--symbol",
            "ALPHA",
            "--from",
            "2025-02-29",
            "--to",
            "2025-03-01",
            "--format",
            "json",
        ],
        "invalid_query",
    );
    fixture.error(
        &[
            "backfill",
            "examples",
            "--from",
            "2025-01-01",
            "--to",
            "2025-01-03",
        ],
        "invalid_query",
    );
    let mut duplicate_format = PLANNED_DATES.to_vec();
    duplicate_format.extend(["--format", "json"]);
    fixture.error(&duplicate_format, "invalid_query");
    fixture.error(&["update", "other"], "not_found");
    let (_server, addr) = start_server(Some(&fixture.db()));
    let (status, problem) = http(addr, "GET", QUERY_PATH);
    assert_eq!(status, 503);
    assert_eq!(problem["title"], "Service Unavailable");
    assert!(problem["detail"].as_str().unwrap().contains("update"));
    assert_eq!(http(addr, "GET", "/v1/status").1["code"], "archive_missing");
    assert_eq!(http(addr, "GET", DATASET_ROUTE).0, 400);
    assert_eq!(
        http(addr, "GET", &format!("{QUERY_PATH}&symbol=BETA")).1["code"],
        "invalid_query"
    );
    assert_eq!(http(addr, "GET", "/v1/datasets/other").0, 404);
    assert!(!fixture.db().exists());
    assert_eq!(fs::read_dir(&fixture.0).unwrap().count(), 0);
}

#[test]
fn covered_empty_partial_and_unknown_are_not_conflated() {
    let fixture = ArchiveFixture::new();
    drop(rusqlite::Connection::open(fixture.db()).unwrap());
    let empty_bytes = fs::read(fixture.db()).unwrap();
    let (_server, addr) = start_server(Some(&fixture.db()));
    let empty = fixture.cli(PLANNED_DATES);
    assert_eq!(empty["coverage"]["state"], "unknown");
    assert_eq!(empty["rows"], json!([]));
    assert_eq!(http(addr, "GET", QUERY_PATH), (200, empty));
    let status = fixture.cli(&["status", "--local"]);
    assert_eq!(status["coverage_days"], 0);
    assert_eq!(status.get("last_run"), Some(&Value::Null));
    assert_eq!(http(addr, "GET", "/v1/status"), (200, status));
    assert_eq!(fs::read(fixture.db()).unwrap(), empty_bytes);

    let backfill = [
        "backfill",
        "examples",
        "--from",
        "2025-01-03",
        "--to",
        "2025-01-03",
    ];
    assert_eq!(
        fixture.cli(&backfill),
        json!({
            "dataset":"examples", "outcome":"updated", "changed_rows":0,
            "newly_covered_days":1, "requested_range":{"from":"2025-01-03","to":"2025-01-03"}
        })
    );
    assert_eq!(
        fixture.cli(&backfill),
        json!({
            "dataset":"examples", "outcome":"current", "changed_rows":0,
            "newly_covered_days":0, "requested_range":{"from":"2025-01-03","to":"2025-01-03"}
        })
    );
    let only = fixture.query("ALPHA", "2025-01-03", "2025-01-03");
    assert_eq!(only["coverage"]["state"], "covered");
    assert_eq!(only["rows"], json!([]));
    let partial = fixture.cli(PLANNED_DATES);
    assert_eq!(partial["coverage"]["state"], "partial");
    assert_eq!(partial["rows"], json!([]));
    assert_eq!(http(addr, "GET", QUERY_PATH), (200, partial));
    assert_eq!(
        fixture.query("BETA", "2025-01-03", "2025-01-03")["coverage"]["state"],
        "unknown"
    );
}

#[test]
fn bound_and_transaction_rollback_are_observable() {
    let fixture = ArchiveFixture::new();
    fixture.cli(&[
        "backfill",
        "examples",
        "--from",
        "2025-01-03",
        "--to",
        "2025-01-03",
    ]);
    let known = fixture.cli(PLANNED_DATES);
    let status = fixture.cli(&["status"]);
    let db = rusqlite::Connection::open(fixture.db()).unwrap();
    db.execute_batch(
        "CREATE TRIGGER stop_on_last BEFORE INSERT ON example_rows
            WHEN NEW.day = '2025-01-04' BEGIN SELECT RAISE(ABORT, 'stop fixture'); END;",
    )
    .unwrap();
    fixture.error(&["update"], "archive_error");
    assert_eq!(fixture.cli(PLANNED_DATES), known);
    assert_eq!(fixture.cli(&["status"]), status);
    db.execute_batch(
        "WITH RECURSIVE dates(n) AS (VALUES(0) UNION ALL SELECT n+1 FROM dates WHERE n<1000)
        INSERT INTO example_rows(symbol, day, value)
        SELECT 'BOUND', date('2020-01-01', '+' || n || ' days'), n FROM dates;",
    )
    .unwrap();
    let exactly = fixture.query("BOUND", "2020-01-01", "2022-09-26");
    assert_eq!(exactly["rows"].as_array().unwrap().len(), 1000);
    assert_eq!(exactly["coverage"]["state"], "unknown");
    fixture.error(
        &[
            "query",
            "examples",
            "--symbol",
            "BOUND",
            "--from",
            "2020-01-01",
            "--to",
            "2022-09-27",
            "--format",
            "json",
        ],
        "row_limit",
    );
    let (_server, addr) = start_server(Some(&fixture.db()));
    let (code, problem) = http(
        addr,
        "GET",
        "/v1/datasets/examples?symbol=BOUND&from=2020-01-01&to=2022-09-27",
    );
    assert_eq!(code, 422);
    assert_eq!(problem["code"], "row_limit");
}

#[test]
fn unrelated_archive_is_not_initialized_or_modified() {
    let fixture = ArchiveFixture::new();
    let foreign = rusqlite::Connection::open(fixture.db()).unwrap();
    foreign
        .execute_batch(
            "CREATE TABLE sqlitex (label TEXT); INSERT INTO sqlitex VALUES ('other app');",
        )
        .unwrap();
    drop(foreign);
    let snapshot = fs::read(fixture.db()).unwrap();
    fixture.error(&["update", "examples"], "archive_error");
    fixture.error(PLANNED_DATES, "archive_error");
    assert_eq!(fs::read(fixture.db()).unwrap(), snapshot);
}

#[test]
fn executable_version_and_package_archive_defaults_follow_cargo() {
    let version = Command::new(BIN).arg("--version").output().unwrap();
    assert!(version.status.success());
    assert_eq!(
        String::from_utf8(version.stdout).unwrap().trim(),
        concat!(env!("CARGO_PKG_NAME"), " ", env!("CARGO_PKG_VERSION"))
    );

    let dir = ArchiveFixture::new();
    let package = env!("CARGO_PKG_NAME");
    let setting = format!("{}_DB", package.to_ascii_uppercase().replace('-', "_"));
    let custom = dir.db();
    let implicit = dir.0.join(format!("{package}.sqlite3"));
    let update = Command::new(BIN)
        .current_dir(&dir.0)
        .env_remove(&setting)
        .arg("update")
        .output()
        .unwrap();
    assert!(update.status.success(), "{update:?}");
    assert!(implicit.is_file());
    assert!(!custom.exists());

    let update = Command::new(BIN)
        .current_dir(&dir.0)
        .env(&setting, &custom)
        .arg("update")
        .output()
        .unwrap();
    assert!(update.status.success(), "{update:?}");
    assert!(custom.is_file());
}

#[test]
fn bundled_sqlite_is_at_least_3_51_3() {
    assert!(rusqlite::version_number() >= 3_051_003);
}

#[test]
#[ignore = "requires Python 3; run with PYTHON_EXAMPLE and --ignored"]
fn python_example_matches_both_transports() {
    let python = std::env::var_os("PYTHON_EXAMPLE").expect("set PYTHON_EXAMPLE to Python 3");
    let fixture = ArchiveFixture::new();
    fixture.cli(&["update", "examples"]);
    let db = fixture.db();
    let snapshot = fs::read(&db).unwrap();
    let (_server, addr) = start_server(Some(&db));
    let run_example = |db: &Path, addr: SocketAddr| {
        Command::new(&python)
            .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/local_query.py"))
            .arg(BIN)
            .arg(db)
            .arg(addr.port().to_string())
            .output()
            .expect("run the documented example")
    };
    let output = run_example(&db, addr);
    assert!(output.status.success(), "{output:?}");
    let parsed: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(parsed["query"], fixture.cli(PLANNED_DATES));
    assert_eq!(parsed["status"], fixture.cli(&["status", "--local"]));
    assert_eq!(fs::read(&db).unwrap(), snapshot);

    let missing = fixture.0.join("missing.sqlite3");
    let (_missing_server, missing_addr) = start_server(Some(&missing));
    for (path, address, code) in [
        (missing.as_path(), addr, "archive_missing:"),
        (db.as_path(), missing_addr, "HTTP 503: archive_missing"),
    ] {
        let output = run_example(path, address);
        assert!(!output.status.success(), "{output:?}");
        assert!(output.stdout.is_empty(), "{output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr).starts_with(code),
            "{output:?}"
        );
    }
    assert!(!missing.exists());
}
