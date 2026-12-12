"""Unit tests for inputs crossing the build/publish boundary."""

import argparse
import io
from pathlib import Path
import tarfile
import tempfile
import unittest
from unittest.mock import patch
from zipfile import ZipFile

import release


def package(name, version, publish=None, bins=()):
    return {
        "name": name,
        "version": version,
        "publish": publish,
        "targets": [{"name": binary, "kind": ["bin"]} for binary in bins],
    }


class ReleasePlanTests(unittest.TestCase):
    def plan(self, packages, **options):
        opts = dict(package="", binary="", tag="", library=False, require_publish=False)
        with patch("builtins.print") as output:
            release.release(packages, argparse.Namespace(**(opts | options)))
        return [item.args[0] for item in output.call_args_list]

    def test_matches_selected_package_and_binary(self):
        packages = [
            package("service", "1.2.3", bins=("serve", "doctor")),
            package("ffi", "0.1.0"),
        ]
        self.assertEqual(
            self.plan(packages, package="service", binary="doctor", tag="v1.2.3"),
            ["package=service", "binary=doctor", "version=1.2.3"],
        )

    def test_tag_mismatch_and_unselected_workspace_fail(self):
        packages = [package("sample", "1.2.3", bins=("sample",))]
        with self.assertRaisesRegex(ValueError, "must match"):
            self.plan(packages, tag="v1.2.4")
        with self.assertRaisesRegex(ValueError, "RUST_RELEASE_PACKAGE"):
            self.plan(packages + [package("other", "1.0.0")])

    def test_prerelease_and_library(self):
        self.assertEqual(
            self.plan([package("ffi", "1.2.3-rc.1")], library=True, tag="v1.2.3-rc.1"),
            ["package=ffi", "binary=", "version=1.2.3-rc.1"],
        )

    def test_private_crate_cannot_be_published(self):
        with self.assertRaisesRegex(ValueError, "must allow crates.io"):
            self.plan([package("sample", "1.2.3", publish=[], bins=("sample",))],
                      require_publish=True)

    def test_msrv_checks_exact_earliest_patch(self):
        with patch("builtins.print") as output:
            release.msrv([{"rust_version": "1.89"}, {"rust_version": "1.85.1"}])
        output.assert_called_once_with("1.89.0")


class PythonDistributionTests(unittest.TestCase):
    def test_dist_coverage_and_metadata_must_match(self):
        meta = b"Metadata-Version: 2.3\nName: sample-app\nVersion: 1.2.3\n"
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            for index in range(4):
                with ZipFile(directory / f"sample_app-1.2.3-py3-none-platform{index}.whl", "w") as wheel:
                    wheel.writestr("sample_app-1.2.3.dist-info/METADATA", meta)
            with tarfile.open(directory / "sample_app-1.2.3.tar.gz", "w:gz") as sdist:
                info = tarfile.TarInfo("sample_app-1.2.3/PKG-INFO")
                info.size = len(meta)
                sdist.addfile(info, io.BytesIO(meta))
            release.python_dist(directory, "1.2.3")
            with self.assertRaisesRegex(ValueError, "Invalid project/version"):
                release.python_dist(directory, "1.2.4")
            next(directory.glob("*.whl")).unlink()
            with self.assertRaisesRegex(ValueError, "Expected at least four"):
                release.python_dist(directory, "1.2.3")


if __name__ == "__main__":
    unittest.main()
