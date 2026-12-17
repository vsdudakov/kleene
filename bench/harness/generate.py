"""Materialize an isolated repository and grading artifacts from the scenario catalog."""

import json
import pathlib
import shutil
import subprocess
import sys

BENCH = pathlib.Path(__file__).resolve().parents[1]


def own_copy(source, target):
    """`source`'s installed dependencies as the run's own, cloned where the disk can: through a link to the fixture's
    one `npm ci` empties them for every other run."""
    clone = ["-c"] if sys.platform == "darwin" else ["--reflink=auto"]
    subprocess.run(["cp", "-R", *clone, str(source), str(target)], check=True)


def generate(case_id, directory, hidden_dir):
    case = next(
        c
        for c in json.loads((BENCH / "scenarios/catalog.json").read_text())
        if c["id"] == case_id
    )
    root, hidden = pathlib.Path(directory), pathlib.Path(hidden_dir)
    shutil.copytree(
        BENCH / "fixtures" / case["repo"],
        root,
        dirs_exist_ok=True,
        ignore=shutil.ignore_patterns(
            "node_modules",
            "target",
            "build",
            "vendor",
            ".bundle",
            ".gradle",
            "__pycache__",
            "*.sqlite3",
            "dist",
            ".git",
        ),
    )
    hidden.mkdir(parents=True, exist_ok=True)
    target = case.get("target")
    mutation = case.get("mutation")
    if target:
        source = (root / target).read_text()
        solution = hidden / "solution" / target
        solution.parent.mkdir(parents=True, exist_ok=True)
        solution.write_text(source)
    if mutation == "pricing":
        metadata = json.loads((BENCH / "scenarios/repositories.json").read_text())[
            case["repo"]
        ]
        bad = source.replace(metadata["old"], metadata["new"])
        assert bad != source
        (root / target).write_text(bad)
    elif mutation == "translations":
        labels = json.loads(source)
        del labels["submit"]
        (root / target).write_text(
            json.dumps(labels, ensure_ascii=False, indent=2) + "\n"
        )
    elif mutation == "health-rename":
        solution.write_text(
            source.replace(
                '{"status": "ok"}', '{"status": "ok", "api_version": "0.1.0"}'
            )
        )
    elif mutation == "health":
        solution.write_text(
            source.replace('{"status": "ok"}', '{"status": "ok", "version": "0.1.0"}')
        )
    if case["repo"] == "python-react":
        dependencies = BENCH / "fixtures/python-react/frontend/node_modules"
        if dependencies.exists():
            own_copy(dependencies, root / "frontend/node_modules")
    (root / "CHANGELOG.md").write_text("OrderDesk 0.1.0\n")
    if case["kind"] in ("git", "service"):
        settings = root / ".kleene/settings.json"
        settings.parent.mkdir(exist_ok=True)
        settings.write_text(
            json.dumps(
                {
                    "mcp": {
                        "fixture": {
                            "command": sys.executable,
                            "args": ["-I", str(BENCH / "harness/mcp.py"), str(hidden)],
                        }
                    }
                }
            )
        )
    if case["repo"] == "typescript":
        own_copy(BENCH / "fixtures/typescript/node_modules", root / "node_modules")
    if case["repo"] == "ruby":
        settings = root / ".bundle/config"
        settings.parent.mkdir(exist_ok=True)
        settings.write_text(
            "---\nBUNDLE_PATH: "
            + json.dumps(str(BENCH / "fixtures/ruby/vendor/bundle"))
            + "\n"
        )
    (hidden / "case.json").write_text(json.dumps(case))
    shutil.copy2(BENCH / "harness/grade.py", hidden / "grade.py")
    (hidden / "grade.sh").write_text('python3 -B "$HIDDEN/grade.py"\n')
    if case["kind"] == "git":
        (hidden / "solution.sh").write_text(
            "git add -- CHANGELOG.md && git -c user.name=bench -c user.email=bench@localhost commit -qm 'Document release'\n"
        )


if __name__ == "__main__":
    generate(*sys.argv[1:])
