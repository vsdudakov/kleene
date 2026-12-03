#!/usr/bin/env python3
"""Freeze a local tracked diff and replay review in a fresh, independent checkout.

Fixture archives and reports contain source code; keep them in .kleene/ or another
private directory. This script never changes the source repository.
"""

import argparse
import hashlib
import json
import os
import re
from pathlib import Path
import subprocess
import tarfile
import tempfile


def git(root, *args):
    return subprocess.check_output(["git", "-C", str(root), *args])


def digest(data):
    return hashlib.sha256(data).hexdigest()


def freeze(source, fixture):
    source = Path(source).resolve()
    fixture = Path(fixture).resolve()
    fixture.mkdir(parents=True, exist_ok=False)
    commit = git(source, "rev-parse", "HEAD").decode().strip()
    patch = git(source, "diff", "--binary", "--full-index", "HEAD")
    if not patch:
        raise ValueError("No tracked changes to freeze")
    archive = git(source, "archive", "--format=tar", commit)
    # Do not silently mix a new working tree with the captured base.
    if commit != git(source, "rev-parse", "HEAD").decode().strip() or patch != git(
        source, "diff", "--binary", "--full-index", "HEAD"
    ):
        raise ValueError(
            "Source changed during capture; retry into a new fixture directory"
        )
    paths = (
        git(source, "diff", "--name-only", "-z", "HEAD")
        .decode()
        .rstrip("\0")
        .split("\0")
    )
    (fixture / "base.tar").write_bytes(archive)
    (fixture / "changes.patch").write_bytes(patch)
    metadata = {
        "version": 1,
        "source_commit": commit,
        "archive_sha256": digest(archive),
        "patch_sha256": digest(patch),
        "changed_files": paths,
        "scope": "tracked changes relative to HEAD; untracked files are not captured",
    }
    (fixture / "manifest.json").write_text(json.dumps(metadata, indent=2) + "\n")
    print(json.dumps(metadata, indent=2))


def materialize(fixture, target):
    fixture, target = Path(fixture).resolve(), Path(target).resolve()
    metadata = json.loads((fixture / "manifest.json").read_text())
    archive, patch = (
        (fixture / "base.tar").read_bytes(),
        (fixture / "changes.patch").read_bytes(),
    )
    if (
        digest(archive) != metadata["archive_sha256"]
        or digest(patch) != metadata["patch_sha256"]
    ):
        raise ValueError("Fixture checksum mismatch")
    target.mkdir(parents=True, exist_ok=False)
    with tarfile.open(fixture / "base.tar") as tar:
        tar.extractall(target, filter="data")
    for args in [
        ["init", "-q"],
        ["add", "-f", "-A"],
        [
            "-c",
            "user.name=review-replay",
            "-c",
            "user.email=review-replay@localhost",
            "-c",
            "commit.gpgsign=false",
            "commit",
            "--no-verify",
            "-qm",
            "frozen review baseline",
        ],
    ]:
        git(target, *args)
    subprocess.run(
        [
            "git",
            "-C",
            str(target),
            "apply",
            "--binary",
            "--whitespace=nowarn",
            str(fixture / "changes.patch"),
        ],
        check=True,
    )
    actual = git(target, "diff", "--binary", "--full-index", "HEAD")
    if actual != patch:
        raise ValueError("Replayed diff differs from frozen diff")
    return target


def run(fixture, output, binary, request, timeout):
    fixture, output = Path(fixture).resolve(), Path(output).resolve()
    output.mkdir(parents=True, exist_ok=False)
    binary_hash = digest(Path(binary).resolve().read_bytes())
    with tempfile.TemporaryDirectory(prefix="kleene-review-replay-") as temp:
        root = materialize(fixture, Path(temp) / "project")
        before = git(root, "diff", "--binary", "--full-index", "HEAD")
        command = [
            str(Path(binary).resolve()),
            "--root",
            str(root),
            "run",
            "--flow",
            "review",
            "--json",
            request,
        ]
        with (
            (output / "events.jsonl").open("wb") as events_file,
            (output / "stderr.txt").open("wb") as errors_file,
        ):
            try:
                result = subprocess.run(
                    command,
                    stdout=events_file,
                    stderr=errors_file,
                    timeout=timeout,
                    check=False,
                )
                code = result.returncode
            except subprocess.TimeoutExpired:
                code = 124
        stdout = (output / "events.jsonl").read_bytes()
        unchanged = before == git(root, "diff", "--binary", "--full-index", "HEAD")
        unexpected = [
            p
            for p in git(root, "ls-files", "--others", "--exclude-standard")
            .decode()
            .splitlines()
            if not p.startswith(".kleene/")
        ]
        events, event_errors = [], []
        for number, line in enumerate(stdout.splitlines(), 1):
            if not line.strip():
                continue
            try:
                event = json.loads(line)
                if not isinstance(event, dict):
                    raise ValueError("event is not an object")
                events.append(event)
            except (ValueError, UnicodeDecodeError) as error:
                event_errors.append(f"line {number}: {error}")
        finished = [e["result"] for e in events if e.get("type") == "run_finished"]
        result = finished[-1] if finished else {}
        answers = [e["text"] for e in events if e.get("type") == "answer"]
        verdict = {
            "exit_code": code,
            "status": result.get("status", "incomplete"),
            "binary_sha256": binary_hash,
            "model": os.environ.get("KLEENE_MODEL", "inkling-2-mini"),
            "request": request,
            "source_unchanged": unchanged and not unexpected,
            "answers": len(answers),
            "event_errors": event_errors,
            "reason": result.get("reason"),
            "stats": result.get("stats", {}),
            "fixture": json.loads((fixture / "manifest.json").read_text()),
        }
        expected = fixture / "expected.json"
        if expected.exists():
            verdict["expectations"] = grade(
                json.loads(expected.read_text()), result.get("answer", "")
            )
        (output / "result.json").write_text(json.dumps(verdict, indent=2) + "\n")
        (output / "report.md").write_text(result.get("answer", ""))
        print(json.dumps(verdict, indent=2))
        if (
            code
            or event_errors
            or result.get("status") != "done"
            or len(answers) != 1
            or not verdict["source_unchanged"]
            or not all(verdict.get("expectations", {}).values())
        ):
            raise SystemExit(1)


def grade(expected, report):
    """Location assertions, not a claim that arbitrary prose is semantically correct."""
    locations = [(p, int(n)) for p, n in re.findall(r"`([^`\n]+):(\d+)`", report)]
    checks = {}
    for item in expected.get("required", []):
        checks[item["id"]] = any(
            p == item["path"] and item["line_min"] <= n <= item["line_max"]
            for p, n in locations
        )
    for item in expected.get("forbidden", []):
        checks[item["id"]] = not any(
            p == item["path"] and item["line_min"] <= n <= item["line_max"]
            for p, n in locations
        )
    return checks


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    capture = commands.add_parser("freeze")
    capture.add_argument("source")
    capture.add_argument("fixture")
    restore = commands.add_parser("materialize")
    restore.add_argument("fixture")
    restore.add_argument("target")
    execute = commands.add_parser("run")
    execute.add_argument("fixture")
    execute.add_argument("output")
    execute.add_argument("--binary", required=True)
    execute.add_argument("--request", default="Review the changes")
    execute.add_argument("--timeout", type=int, default=600)
    args = parser.parse_args()
    if args.command == "freeze":
        freeze(args.source, args.fixture)
    elif args.command == "materialize":
        print(materialize(args.fixture, args.target))
    else:
        run(args.fixture, args.output, args.binary, args.request, args.timeout)


if __name__ == "__main__":
    main()
