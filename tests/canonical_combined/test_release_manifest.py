#!/usr/bin/env python3

from __future__ import annotations

import json
import pathlib
import subprocess
import sys
import tempfile
import unittest


REPOSITORY = pathlib.Path(__file__).resolve().parents[2]
PROGRAM = REPOSITORY / "tools/release/artifact_manifest.py"


class ReleaseManifestTests(unittest.TestCase):
    def run_program(self, *arguments: str, success: bool = True) -> subprocess.CompletedProcess[str]:
        result = subprocess.run(
            [sys.executable, str(PROGRAM), *arguments],
            check=False,
            capture_output=True,
            text=True,
        )
        self.assertEqual(result.returncode == 0, success, result.stderr)
        return result

    def test_create_is_canonical_sorted_and_verifiable(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary)
            (root / "z.bin").write_bytes(b"last")
            (root / "a.bin").write_bytes(b"first")
            manifest = root / "checksums.json"
            self.run_program(
                "create", "--root", str(root), "--output", str(manifest), "z.bin", "a.bin"
            )
            raw = manifest.read_bytes()
            self.assertTrue(raw.endswith(b"\n"))
            document = json.loads(raw)
            self.assertEqual([item["path"] for item in document["artifacts"]], ["a.bin", "z.bin"])
            self.assertEqual(
                raw,
                (json.dumps(document, sort_keys=True, separators=(",", ":")) + "\n").encode(),
            )
            self.run_program("verify", "--root", str(root), "--manifest", str(manifest))

    def test_verify_rejects_mutated_artifact(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary)
            artifact = root / "package.tar.gz"
            artifact.write_bytes(b"candidate-a")
            manifest = root / "checksums.json"
            self.run_program(
                "create", "--root", str(root), "--output", str(manifest), artifact.name
            )
            artifact.write_bytes(b"candidate-b")
            result = self.run_program(
                "verify", "--root", str(root), "--manifest", str(manifest), success=False
            )
            self.assertIn("artifact receipt mismatch", result.stderr)

    def test_rejects_escape_alias_duplicate_and_symlink(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary)
            outside = root.parent / f"{root.name}-outside"
            outside.mkdir()
            self.addCleanup(outside.rmdir)
            (outside / "escaped").write_bytes(b"outside")
            self.addCleanup((outside / "escaped").unlink)
            (root / "artifact").write_bytes(b"x")
            (root / "link").symlink_to("artifact")
            (root / "hop").symlink_to(outside, target_is_directory=True)
            manifest = root / "checksums.json"
            for artifacts in (
                ["."],
                ["../artifact"],
                ["./artifact"],
                ["sub//artifact"],
                ["artifact", "artifact"],
                ["link"],
                ["hop/escaped"],
            ):
                with self.subTest(artifacts=artifacts):
                    self.run_program(
                        "create",
                        "--root",
                        str(root),
                        "--output",
                        str(manifest),
                        *artifacts,
                        success=False,
                    )

    def test_verify_rejects_non_utf8_and_nul_paths(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary)
            manifest = root / "checksums.json"
            for malformed in ("nul\0path", "\ud800"):
                with self.subTest(path=repr(malformed)):
                    document = {
                        "artifacts": [{"bytes": 0, "path": malformed, "sha256": "0" * 64}],
                        "schema": 1,
                    }
                    manifest.write_text(
                        json.dumps(document, sort_keys=True, separators=(",", ":")) + "\n",
                        encoding="utf-8",
                    )
                    result = self.run_program(
                        "verify", "--root", str(root), "--manifest", str(manifest), success=False
                    )
                    self.assertIn("release manifest error", result.stderr)

    def test_verify_rejects_non_integer_numeric_fields(self) -> None:
        with tempfile.TemporaryDirectory() as temporary:
            root = pathlib.Path(temporary)
            (root / "artifact").write_bytes(b"x")
            manifest = root / "checksums.json"
            self.run_program(
                "create", "--root", str(root), "--output", str(manifest), "artifact"
            )
            document = json.loads(manifest.read_bytes())
            for field, malformed in (("schema", True), ("schema", 1.0)):
                with self.subTest(field=field, malformed=malformed):
                    changed = dict(document)
                    changed[field] = malformed
                    manifest.write_text(
                        json.dumps(changed, sort_keys=True, separators=(",", ":")) + "\n",
                        encoding="utf-8",
                    )
                    self.run_program(
                        "verify", "--root", str(root), "--manifest", str(manifest), success=False
                    )
            for malformed in (True, 1.0):
                with self.subTest(bytes=malformed):
                    changed = json.loads(json.dumps(document))
                    changed["artifacts"][0]["bytes"] = malformed
                    manifest.write_text(
                        json.dumps(changed, sort_keys=True, separators=(",", ":")) + "\n",
                        encoding="utf-8",
                    )
                    self.run_program(
                        "verify", "--root", str(root), "--manifest", str(manifest), success=False
                    )


if __name__ == "__main__":
    unittest.main()
