"""Read the same local archive through the CLI and loopback HTTP."""

import http.client
import json
import subprocess
import sys
from contextlib import closing
from urllib.parse import urlencode


def cli_json(binary, db, *args):
    result = subprocess.run(
        [binary, "--db", db, *args, "--format", "json"],
        capture_output=True, text=True, encoding="utf-8", timeout=10,
    )
    if result.returncode:
        raise RuntimeError(result.stderr.strip() or f"CLI exit {result.returncode}")
    return json.loads(result.stdout)


def http_json(port, path):
    # Direct loopback only: no environment proxy and no redirect handling.
    with closing(http.client.HTTPConnection("127.0.0.1", port, timeout=5)) as client:
        client.request("GET", path, headers={"Accept": "application/json"})
        response = client.getresponse()
        if response.status != 200:
            if response.headers.get_content_type() == "application/problem+json":
                problem = json.load(response)
                raise RuntimeError(f"HTTP {response.status}: {problem['code']}")
            raise RuntimeError(f"HTTP {response.status}")
        return json.load(response)


def main(binary, db, port):
    symbol, start, end = "ALPHA", "2025-01-02", "2025-01-04"
    query = urlencode({"symbol": symbol, "from": start, "to": end})
    via_cli = cli_json(binary, db, "query", "examples",
                       "--symbol", symbol, "--from", start, "--to", end)
    via_http = http_json(port, f"/v1/datasets/examples?{query}")
    status = cli_json(binary, db, "status", "--local")
    if via_cli != via_http or status != http_json(port, "/v1/status"):
        raise RuntimeError("The CLI and server did not return the same archive data")
    print(json.dumps({"query": via_cli, "status": status}, indent=2))


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit("Usage: python docs/local_query.py BINARY ARCHIVE PORT")
    try:
        main(sys.argv[1], sys.argv[2], int(sys.argv[3]))
    except (OSError, ValueError, RuntimeError, subprocess.TimeoutExpired) as exc:
        sys.exit(str(exc))
