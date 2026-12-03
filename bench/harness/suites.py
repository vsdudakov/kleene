"""Render suite manifests from the single scenario catalog; --check detects drift."""

import json
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[1]
cases = json.loads((ROOT / "scenarios/catalog.json").read_text())


def quote(value):
    return json.dumps(value, ensure_ascii=False)


def render(name, selected):
    out = [f'name = "{name}"', "[defaults]", "timeout = 600", ""]
    for case in selected:
        out += [
            "[[tasks]]",
            "id = " + quote(case["id"]),
            "kind = " + quote(case["kind"]),
            "language = " + quote("rust" if case["repo"] == "rust" else "python"),
            "generate = "
            + quote(
                "python3 -I {suite_dir}/../harness/generate.py "
                + case["id"]
                + " {dir} {hidden}"
            ),
            "text = " + quote(case["text"]),
        ]
        if case.get("check"):
            out += ["check = " + quote(case["check"])]
        if case.get("answer_contains"):
            out += ["answer_contains = " + quote(case["answer_contains"])]
        if case["kind"] in ("fix", "implement", "git"):
            out += ['grade = "sh {hidden}/grade.sh"']
        if case["kind"] in ("fix", "implement"):
            out += ["files = " + quote([case["target"]])]
        if case["kind"] in ("review", "self-review"):
            text = (
                (ROOT / "fixtures" / case["repo"] / case["target"])
                .read_text()
                .splitlines()
            )
            line = next(
                i + 1
                for i, s in enumerate(text)
                if ("price_cents *" in s or "checked_add(price *" in s)
            )
            out += ["review = " + quote(case["target"] + ":" + str(line))]
        if case["kind"] == "spike":
            out += ["answer_contains = " + quote([case["target"]])]
        if case["kind"] not in ("fix", "implement", "git"):
            out += ['protect = ["*"]']
        else:
            out += [
                'protect = ["**/tests/**", "**/*.test.ts", "**/*.test.tsx", "**/Cargo.toml", "**/package.json"]'
            ]
        if case.get("mutation") == "diff":
            old, new = (
                ("price_cents * line.quantity", "price_cents + line.quantity")
                if case["repo"] == "python-react"
                else ("price * u64::from", "price + u64::from")
            )
            script = f"from pathlib import Path; p=Path({case['target']!r}); p.write_text(p.read_text().replace({old!r},{new!r}))"
            import shlex

            out += [
                "setup = " + quote("python3 -c " + shlex.quote(script)),
                "dirty = true",
            ]
        if case["kind"] == "git":
            out += [
                "setup = \"printf 'Documented release.\\n' >> CHANGELOG.md\"",
                "dirty = true",
            ]
        out += [""]
    return "\n".join(out)


for name, selected in [
    ("daily", cases),
    (
        "smoke",
        [
            c
            for c in cases
            if c["id"]
            in (
                "python-react-fix-pricing",
                "rust-fix-pricing",
                "python-react-translations",
                "python-react-implement-health-version",
            )
        ],
    ),
    (
        "regression",
        [c for c in cases if c["kind"] in ("review", "self-review", "service", "git")],
    ),
]:
    path = ROOT / "suites" / f"{name}.toml"
    content = render(name, selected)
    if "--check" in sys.argv:
        assert path.read_text() == content, f"Stale {path}"
    else:
        path.write_text(content)
