"""Exercise release retries without credentials or registry writes."""

import hashlib
import io
import json
import tarfile
import unittest
from urllib.error import HTTPError

from check_crate_release import pending

VERSION = "1.2.3"
COMMIT = "a" * 40


def workspace(*names):
    return {
        "workspace_root": "/repo",
        "packages": [
            {
                "name": name,
                "version": VERSION,
                "publish": ["crates-io"],
                "manifest_path": f"/repo/crates/{name}/Cargo.toml",
            }
            for name in names
        ],
    }


def release(name, *, commit=COMMIT, dirty=False, path=None, yanked=False):
    vcs = {
        "git": {"sha1": commit, "dirty": dirty},
        "path_in_vcs": path or f"crates/{name}",
    }
    payload = json.dumps(vcs).encode()
    data = io.BytesIO()
    with tarfile.open(fileobj=data, mode="w:gz") as archive:
        entry = tarfile.TarInfo(f"{name}-{VERSION}/.cargo_vcs_info.json")
        entry.size = len(payload)
        archive.addfile(entry, io.BytesIO(payload))
    record = {
        "name": name,
        "vers": VERSION,
        "yanked": yanked,
        "cksum": hashlib.sha256(data.getvalue()).hexdigest(),
    }
    return {
        f"https://index.crates.io/si/tu/{name}": json.dumps(record).encode(),
        f"https://static.crates.io/crates/{name}/{name}-{VERSION}.crate": data.getvalue(),
    }


class ReleaseTests(unittest.TestCase):
    def test_resume_then_repeat(self):
        metadata = workspace("situ-cli", "situ-core")
        registry = release("situ-core")
        registry["https://index.crates.io/si/tu/situ-cli"] = (
            b'{"name":"situ-cli","vers":"1.2.2"}'
        )
        self.assertEqual(
            pending(metadata, VERSION, COMMIT, registry.__getitem__), ["situ-cli"]
        )
        registry.update(release("situ-cli"))
        self.assertEqual(pending(metadata, VERSION, COMMIT, registry.__getitem__), [])

    def test_conflict_stops_the_entire_plan(self):
        for mismatch in [
            {"commit": "b" * 40},
            {"dirty": True},
            {"path": "crates/other"},
            {"yanked": True},
        ]:
            with self.subTest(mismatch=mismatch), self.assertRaises(ValueError):
                registry = release("situ-core", **mismatch)
                registry["https://index.crates.io/si/tu/situ-cli"] = (
                    b'{"name":"situ-cli","vers":"1.2.2"}'
                )
                pending(
                    workspace("situ-cli", "situ-core"),
                    VERSION,
                    COMMIT,
                    registry.__getitem__,
                )

    def test_wrong_bytes_are_not_accepted(self):
        registry = release("situ-cli")
        registry[
            f"https://static.crates.io/crates/situ-cli/situ-cli-{VERSION}.crate"
        ] += b"!"
        with self.assertRaisesRegex(ValueError, "checksum"):
            pending(workspace("situ-cli"), VERSION, COMMIT, registry.__getitem__)

    def test_only_an_index_404_means_missing(self):
        metadata = workspace("situ-cli")
        registry = {}

        def fetch(url):
            if url in registry:
                return registry[url]
            error = HTTPError(url, status, "unavailable", {}, io.BytesIO())
            self.addCleanup(error.close)
            raise error

        status = 404
        self.assertEqual(pending(metadata, VERSION, COMMIT, fetch), ["situ-cli"])
        status = 503
        with self.assertRaises(HTTPError):
            pending(metadata, VERSION, COMMIT, fetch)

        status = 404
        index = "https://index.crates.io/si/tu/situ-cli"
        registry[index] = release("situ-cli")[index]
        with self.assertRaises(HTTPError):
            pending(metadata, VERSION, COMMIT, fetch)
