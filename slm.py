#!/usr/bin/env python3
"""slm: a fix loop for small local models.

The harness does what a small model is slow or unreliable at: it runs the
check, gathers the failing output and the source it points at (files the
output names, and through ast-index the definitions those files call), and
after every edit it runs the check again. The model only reads what it is
given and answers with edits. A run ends when the check passes.

Usage: slm.py "task" [--check CMD] [--protect GLOB ...] [--effort medium]
Model: SLM_BASE_URL (default http://127.0.0.1:18000/v1), SLM_MODEL.
"""

import argparse
import fnmatch
import json
import os
import re
import subprocess
import sys
import time
import urllib.request

BASE_URL = os.environ.get("SLM_BASE_URL", "http://127.0.0.1:18000/v1")
MODEL = os.environ.get("SLM_MODEL", "inkling-2-mini")
MAX_TURNS = 8
CONTEXT_CHARS = 40_000
WHOLE_FILE_LINES = 250
DIGEST_CHARS = 4_000
SOURCE = (".rs", ".py", ".ts", ".tsx", ".js", ".jsx")
DEFAULT_PROTECT = ["tests/*", "*/tests/*", "test_*.py", "*_test.py", "*.test.ts", "*.test.tsx", "*.spec.ts"]

SYSTEM = """You fix code in a repository. You are given the task, the output of the failing check and the relevant source.
Answer by calling `edit`: `old` is text copied exactly from the source shown (enough lines to be unique), `new` replaces it. Make every edit the fix needs in one answer.
After your edits the harness runs the check and tells you the result.
The files under "Source" are shown in full: do not read them again. Call `read` or `search` only for a file that is not shown.
Never edit tests. With your edits, write one line starting with "Summary:" saying what you changed and why."""

TOOLS = [
    {"type": "function", "function": {
        "name": "edit", "description": "Replace exact text in a file.",
        "parameters": {"type": "object", "properties": {
            "path": {"type": "string"}, "old": {"type": "string"}, "new": {"type": "string"}},
            "required": ["path", "old", "new"]}}},
    {"type": "function", "function": {
        "name": "read", "description": "Read lines of a file.",
        "parameters": {"type": "object", "properties": {
            "path": {"type": "string"}, "start": {"type": "integer"}, "end": {"type": "integer"}},
            "required": ["path"]}}},
    {"type": "function", "function": {
        "name": "search", "description": "Find where a symbol is defined (ast-index).",
        "parameters": {"type": "object", "properties": {"name": {"type": "string"}}, "required": ["name"]}}},
]

# ---------------------------------------------------------------- terminal

TTY = sys.stdout.isatty()


def paint(code, text):
    return f"\033[{code}m{text}\033[0m" if TTY else text


def step(title, lines=(), ok=None):
    mark = paint("32", "⏺") if ok is True else paint("31", "⏺") if ok is False else paint("36", "⏺")
    print(f"{mark} {title}")
    for i, line in enumerate(lines):
        print(("  ⎿ " if i == 0 else "    ") + paint("2", line))
    sys.stdout.flush()


# ---------------------------------------------------------------- the check

def detect_check(root):
    if os.path.exists(os.path.join(root, "Cargo.toml")):
        return "cargo test -q"
    if os.path.exists(os.path.join(root, "tsconfig.json")):
        return "npx tsc --noEmit"
    if any(name.startswith("test") for name in os.listdir(root)) or os.path.exists(os.path.join(root, "pyproject.toml")):
        return "python3 -m pytest -q"
    sys.exit("No check found: pass --check CMD")


def run(cmd, root, timeout=900):
    done = subprocess.run(cmd, shell=True, cwd=root, capture_output=True, text=True, timeout=timeout)
    return done.returncode, done.stdout + done.stderr


SIGNAL = re.compile(r"error|fail|panick|assert|traceback|exception|expected|left:|right:|E   ", re.I)


def digest(output, limit=DIGEST_CHARS):
    """The lines of a check's output that say what failed, with a little around them."""
    lines = output.splitlines()
    keep = set()
    for i, line in enumerate(lines):
        if SIGNAL.search(line):
            keep.update(range(max(0, i - 2), min(len(lines), i + 4)))
    picked = [lines[i] for i in sorted(keep)] or lines[-40:]
    text = "\n".join(picked)
    return text if len(text) <= limit else text[:limit] + "\n…"


def summary_of(output):
    """The line that says how the check went: a failure first, else the result
    that ran the most (a crate's doc tests also report `0 passed`)."""
    lines = [line.strip() for line in output.splitlines() if line.strip()]
    for line in lines:
        if re.search(r"\bFAILED\b|[1-9]\d* failed|error(\[|:)", line):
            return line[:110]
    results = [line for line in lines if re.search(r"passed|test result", line, re.I)]
    if results:
        return max(results, key=lambda line: int((re.search(r"(\d+) passed", line) or [0, 0])[1]))[:110]
    return (lines[-1] if lines else "").strip()[:110]


# ---------------------------------------------------------------- context

PATH = re.compile(r"([\w./-]+\.(?:rs|py|tsx?|jsx?))(?::(\d+))?")
CALL = re.compile(r"\b([A-Za-z_]\w{2,})\s*[(<]")
SKIP = {"assert", "assert_eq", "format", "println", "print", "len", "range", "Some", "None", "Ok", "Err",
        "self", "super", "return", "function", "const", "export", "import", "isinstance", "raises", "string"}


def ast_index(root, *args):
    code, out = run("ast-index " + " ".join(args) + " --format json", root, timeout=60)
    try:
        return json.loads(out).get("items", []) if code == 0 else []
    except json.JSONDecodeError:
        return []


def gather(root, failure):
    """Source for the model: files the failure names, then definitions they call."""
    files = []
    for path, _ in PATH.findall(failure):
        path = path.lstrip("./")
        if os.path.isfile(os.path.join(root, path)) and path not in files:
            files.append(path)
    names = []
    for path in list(files):
        for name in CALL.findall(open(os.path.join(root, path), errors="replace").read()):
            if name not in SKIP and name not in names:
                names.append(name)
    for name in names[:15]:
        for item in ast_index(root, "symbol", name):
            if item.get("kind") in ("function", "method", "class", "struct", "interface", "type") \
                    and item["path"] not in files and item["path"].endswith(SOURCE):
                files.append(item["path"])
    parts, size = [], 0
    for path in files:
        text = open(os.path.join(root, path), errors="replace").read()
        lines = text.splitlines()
        if len(lines) > WHOLE_FILE_LINES:
            text = "\n".join(lines[:WHOLE_FILE_LINES]) + f"\n… ({len(lines)} lines; read the rest)"
        block = f"### {path}\n```\n{text}\n```"
        if size + len(block) > CONTEXT_CHARS:
            break
        parts.append(block)
        size += len(block)
    return files[:len(parts)], "\n\n".join(parts)


# ---------------------------------------------------------------- model

def chat(messages, effort):
    body = {"model": MODEL, "messages": messages, "tools": TOOLS, "max_tokens": 4096,
            "temperature": 1.0, "top_p": 1.0, "reasoning_effort": effort}
    request = urllib.request.Request(BASE_URL + "/chat/completions", json.dumps(body).encode(),
                                     {"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=600) as answer:
        return json.load(answer)


# ---------------------------------------------------------------- tools

def protected(path, globs):
    return any(fnmatch.fnmatch(path, glob) for glob in globs)


def do_edit(root, args, globs, shown=()):
    path = args.get("path", "").lstrip("./")
    if not path:
        # A small model sometimes leaves the path out: the shown file that
        # holds `old` exactly once is the one it meant.
        holders = [f for f in shown if args.get("old") and open(os.path.join(root, f)).read().count(args["old"]) == 1]
        if len(holders) == 1:
            path = args["path"] = holders[0]
    if protected(path, globs):
        return f"Refused: {path} is a test file; fix the code instead.", False
    full = os.path.join(root, path)
    if not os.path.isfile(full):
        return f"No file {path}.", False
    text = open(full).read()
    old = args.get("old", "")
    count = text.count(old) if old else 0
    if count != 1:
        return (f"`old` occurs {count} times in {path}; copy it exactly, with enough lines to be unique."), False
    open(full, "w").write(text.replace(old, args.get("new", ""), 1))
    return f"Edited {path}.", True


def do_read(root, args):
    path = args.get("path", "").lstrip("./")
    full = os.path.join(root, path)
    if not os.path.isfile(full):
        return f"No file {path}."
    lines = open(full, errors="replace").read().splitlines()
    start = max(1, int(args.get("start") or 1))
    end = min(len(lines), int(args.get("end") or start + 199))
    return "\n".join(lines[start - 1:end])


def do_search(root, args):
    items = ast_index(root, "symbol", args.get("name", ""))
    return "\n".join(f"{i['path']}:{i['line']} {i.get('kind')} {i.get('signature', '')}" for i in items[:10]) or "Nothing found."


# ---------------------------------------------------------------- the loop

def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("task")
    parser.add_argument("--check")
    parser.add_argument("--protect", action="append", default=[])
    parser.add_argument("--effort", default="medium")
    parser.add_argument("--root", default=os.getcwd())
    args = parser.parse_args()
    root, globs = args.root, DEFAULT_PROTECT + args.protect
    check = args.check or detect_check(root)
    started, calls, sent = time.time(), 0, 0

    code, output = run(check, root)
    step(f"Check: {check}", [summary_of(output)], ok=code == 0)
    code_index, said = run("ast-index update", root, timeout=600)
    if code_index != 0 or "not found" in said.lower():
        run("ast-index rebuild", root, timeout=1800)
    files, source = gather(root, output)
    step("Context", [", ".join(files) or "none found"])

    state = "passes" if code == 0 else "fails"
    messages = [
        {"role": "system", "content": SYSTEM},
        {"role": "user", "content": f"Task: {args.task}\n\nThe check `{check}` {state}:\n```\n{digest(output)}\n```\n\nSource:\n\n{source}"},
    ]
    summary, passed = "", code == 0
    for _ in range(MAX_TURNS):
        answer = chat(messages, args.effort)
        calls += 1
        sent += answer.get("usage", {}).get("prompt_tokens", 0)
        message = answer["choices"][0]["message"]
        text = message.get("content") or ""
        found = re.search(r"Summary:\s*(.+)", text)
        summary = found.group(1).strip() if found else summary
        messages.append({"role": "assistant", "content": text, "tool_calls": message.get("tool_calls") or []})
        tool_calls = message.get("tool_calls") or []
        if not tool_calls:
            if passed:
                break
            messages.append({"role": "user", "content": "The check still fails. Make the edits that fix it."})
            continue
        edited = False
        results = []
        for call in tool_calls:
            name = call["function"]["name"]
            try:
                fargs = json.loads(call["function"]["arguments"] or "{}")
            except json.JSONDecodeError:
                fargs = {}
            if name == "edit":
                result, ok = do_edit(root, fargs, globs, files)
                edited |= ok
                step(f"Edit {fargs.get('path', '?')}", diff_lines(fargs) if ok else [result], ok=ok if not ok else None)
            elif name == "read" and fargs.get("path", "").lstrip("./") in files and not fargs.get("start"):
                result = "That file is shown in full above under Source; edit it from there."
                step(f"Read {fargs.get('path')}", ["already shown"])
            elif name == "read":
                result = do_read(root, fargs)
                step(f"Read {fargs.get('path', '?')}", [f"lines {fargs.get('start', 1)}–{fargs.get('end', '…')}"])
            elif name == "search":
                result = do_search(root, fargs)
                step(f"Search {fargs.get('name', '?')}", result.splitlines()[:2])
            else:
                result = f"No tool {name}."
            results.append([call["id"], result])
        if edited:
            code, output = run(check, root)
            passed = code == 0
            step(f"Check: {check}", [summary_of(output)], ok=passed)
            verdict = "The check passes." if passed else f"The check still fails:\n```\n{digest(output)}\n```"
            results[-1][1] += "\n\n" + verdict
        for call_id, result in results:
            messages.append({"role": "tool", "tool_call_id": call_id, "content": result})
        if passed:
            break

    print()
    if passed:
        print(paint("1", "Done: ") + (summary or "the check passes."))
    else:
        print(paint("31", "Not done: ") + f"the check still fails after {calls} model calls.")
    print(paint("2", f"✻ {time.time() - started:.1f}s · {calls} model calls · {sent / 1000:.1f}K tokens sent"))
    sys.exit(0 if passed else 1)


def diff_lines(args):
    old = [f"- {line}" for line in args.get("old", "").splitlines()][:6]
    new = [f"+ {line}" for line in args.get("new", "").splitlines()][:6]
    return old + new


if __name__ == "__main__":
    main()
