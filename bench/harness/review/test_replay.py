import contextlib
import io
import json
from pathlib import Path
import tempfile
import unittest

import replay


class ReplayTests(unittest.TestCase):
    def test_a_partial_event_stream_is_saved_and_fails_even_after_a_done_event(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "source"
            source.mkdir()
            replay.git(source, "init", "-q")
            (source / "code.txt").write_text("before\n")
            replay.git(source, "add", "code.txt")
            replay.git(
                source,
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@localhost",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "base",
            )
            (source / "code.txt").write_text("after\n")
            fixture, output, binary = (
                root / "fixture",
                root / "output",
                root / "fake-client",
            )
            binary.write_text(
                "#!/usr/bin/env python3\n"
                'print(\'{"type":"answer","text":"No confirmed findings."}\')\n'
                'print(\'{"type":"run_finished","result":{"status":"done","answer":"No confirmed findings."}}\')\n'
                'print(\'{"type":\', end="")\n'
            )
            binary.chmod(0o700)
            with contextlib.redirect_stdout(io.StringIO()):
                replay.freeze(source, fixture)
                with self.assertRaises(SystemExit):
                    replay.run(fixture, output, binary, "Review changes", 10)
            verdict = json.loads((output / "result.json").read_text())
            self.assertTrue(verdict["source_unchanged"])
            self.assertEqual(verdict["answers"], 1)
            self.assertEqual(len(verdict["event_errors"]), 1)
            self.assertTrue(
                (output / "events.jsonl").read_bytes().endswith(b'{"type":')
            )
            self.assertEqual(
                verdict["binary_sha256"], replay.digest(binary.read_bytes())
            )

    def test_freeze_and_replay_preserve_the_exact_diff_without_touching_source(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            source = root / "source"
            source.mkdir()
            replay.git(source, "init", "-q")
            (source / "code.txt").write_text("before\n")
            replay.git(source, "add", "code.txt")
            replay.git(
                source,
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@localhost",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-qm",
                "base",
            )
            (source / "code.txt").write_text("after\n")
            before = replay.git(source, "diff", "--binary", "--full-index", "HEAD")
            fixture = root / "fixture"
            with contextlib.redirect_stdout(io.StringIO()):
                replay.freeze(source, fixture)
            for n in range(2):
                copy = replay.materialize(fixture, root / f"copy-{n}")
                self.assertEqual(
                    replay.git(copy, "diff", "--binary", "--full-index", "HEAD"), before
                )
                (copy / "code.txt").write_text("modified in isolated copy\n")
            self.assertEqual(
                replay.git(source, "diff", "--binary", "--full-index", "HEAD"), before
            )
            with self.assertRaises(FileExistsError):
                replay.materialize(fixture, source)
            (fixture / "changes.patch").write_text("corrupted")
            with self.assertRaisesRegex(ValueError, "checksum"):
                replay.materialize(fixture, root / "bad-copy")

    def test_grading_requires_expected_locations_and_rejects_known_false_positives(
        self,
    ):
        expected = {
            "required": [
                {"id": "migration", "path": "app.rs", "line_min": 40, "line_max": 45}
            ],
            "forbidden": [
                {"id": "safe-index", "path": "index.rs", "line_min": 1, "line_max": 100}
            ],
        }
        self.assertTrue(
            all(replay.grade(expected, "- **bug** `app.rs:42` — failure").values())
        )
        self.assertFalse(all(replay.grade(expected, "No confirmed findings.").values()))
        self.assertFalse(
            all(replay.grade(expected, "`app.rs:42`\n`index.rs:5`").values())
        )


if __name__ == "__main__":
    unittest.main()
