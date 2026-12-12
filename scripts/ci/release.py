"""Shared release metadata checks. Uses only the Python standard library."""

import argparse
import json
import re
import sys
from pathlib import Path
from zipfile import ZipFile
import tarfile
from email.parser import BytesParser
from email.policy import default


RUST_NAME = re.compile(r"[A-Za-z0-9][A-Za-z0-9_-]*")
RUST_VERSION = re.compile(r"[0-9]+\.[0-9]+(?:\.[0-9]+)?")
RELEASE_VERSION = re.compile(
    r"(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)\.(?:0|[1-9][0-9]*)"
    r"(?:-[0-9A-Za-z-]+(?:\.[0-9A-Za-z-]+)*)?"
)


def members(data):
    wanted = set(data["workspace_members"])
    packages = [p for p in data["packages"] if p["id"] in wanted]
    if not packages:
        raise ValueError("Cargo metadata has no workspace members")
    return packages


def msrv(packages):
    versions = [p.get("rust_version") for p in packages]
    if not all(v and RUST_VERSION.fullmatch(v) for v in versions):
        raise ValueError("Declare a numeric rust-version on each workspace member")
    version = max(versions, key=lambda v: tuple(int(x) for x in (v + ".0").split(".")[:3]))
    print(version if version.count(".") == 2 else version + ".0")


def release(packages, options):
    selected = [p for p in packages if not options.package or p["name"] == options.package]
    if len(selected) != 1:
        raise ValueError("Set RUST_RELEASE_PACKAGE to one workspace package")
    package = selected[0]
    bins = [
        t["name"]
        for t in package["targets"]
        if "bin" in t["kind"] and (not options.binary or t["name"] == options.binary)
    ] if not options.library else []
    if not options.library and len(bins) != 1:
        raise ValueError("Set RUST_RELEASE_BIN to one binary, or enable library mode")
    version = package["version"]
    name = package["name"]
    binary = bins[0] if bins else ""
    if not RUST_NAME.fullmatch(name) or (binary and not RUST_NAME.fullmatch(binary)):
        raise ValueError("Package and binary names must be safe archive/output names")
    if not RELEASE_VERSION.fullmatch(version):
        raise ValueError("Release version must be SemVer without build metadata")
    if options.tag and options.tag != f"v{version}":
        raise ValueError(f"Tag {options.tag!r} must match v{version}")
    if options.require_publish and package.get("publish") not in (None, ["crates-io"]):
        raise ValueError("Selected crate must allow crates.io publishing")
    for key, value in (("package", name), ("binary", binary), ("version", version)):
        print(f"{key}={value}")


def python_dist(directory, version):
    files = sorted(path for path in directory.iterdir() if path.is_file())
    wheels = [p for p in files if p.suffix == ".whl"]
    sdists = [p for p in files if p.name.endswith(".tar.gz")]
    if len(wheels) < 4 or len(sdists) != 1 or len(files) != len(wheels) + len(sdists):
        raise ValueError("Expected at least four wheels, one sdist and no unexpected files")
    names = set()
    for wheel in wheels:
        with ZipFile(wheel) as z:
            entries = [n for n in z.namelist() if n.endswith(".dist-info/METADATA")]
            if len(entries) != 1:
                raise ValueError(f"Missing/ambiguous metadata in {wheel.name}")
            meta = BytesParser(policy=default).parsebytes(z.read(entries[0]))
        if not meta.get("Name") or meta.get("Version") != version:
            raise ValueError(f"Invalid project/version in {wheel.name}")
        names.add(re.sub(r"[-_.]+", "-", meta["Name"]).lower())
    with tarfile.open(sdists[0], "r:gz") as tar:
        entries = [m for m in tar.getmembers() if m.isfile() and m.name.count("/") == 1
                   and m.name.endswith("/PKG-INFO")]
        if len(entries) != 1:
            raise ValueError("Missing/ambiguous metadata in sdist")
        with tar.extractfile(entries[0]) as f:
            meta = BytesParser(policy=default).parsebytes(f.read())
    if not meta.get("Name") or meta.get("Version") != version:
        raise ValueError("Wrong name or version in sdist")
    names.add(re.sub(r"[-_.]+", "-", meta["Name"]).lower())
    if len(names) != 1:
        raise ValueError("Wheels and sdist name different Python projects")
    print(f"Validated {len(wheels)} wheels and the sdist for {next(iter(names))} {version}")


def main():
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="command", required=True)
    sub.add_parser("msrv")
    plan = sub.add_parser("plan")
    plan.add_argument("--package", default="")
    plan.add_argument("--binary", default="")
    plan.add_argument("--tag", default="")
    plan.add_argument("--library", action="store_true")
    plan.add_argument("--require-publish", action="store_true")
    dist = sub.add_parser("python-dist")
    dist.add_argument("directory", type=Path)
    dist.add_argument("version")
    options = parser.parse_args()
    try:
        if options.command == "python-dist":
            python_dist(options.directory, options.version)
        elif options.command == "msrv":
            msrv(members(json.load(sys.stdin)))
        else:
            release(members(json.load(sys.stdin)), options)
    except (ValueError, KeyError, OSError) as e:
        parser.exit(1, f"{e}\n")


if __name__ == "__main__":
    main()
