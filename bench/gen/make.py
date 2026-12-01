"""Builds the synthetic benchmark (written for this bench; nothing copied).

  python3 -I make.py task <id> <dir> <hidden>   the start of a task in <dir>; grading
                                                 files and the reference solution in <hidden>
  python3 -I make.py suites <out-dir>           the dev and test suite files

Everything is deterministic: the same id gives the same files, byte for byte.
"""

import os
import random
import shutil
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from libs import LIBS  # noqa: E402
from tasks import CHECK, TASKS  # noqa: E402

NODE_MODULES = os.environ.get("KLEENE_BENCH_NODE_MODULES") or os.path.expanduser("~/.cache/kleene-bench/node_modules")
SIZES = {"tiny": 0, "medium": 40, "large": 400}


def write(root, files):
    for path, text in files.items():
        full = os.path.join(root, path)
        os.makedirs(os.path.dirname(full), exist_ok=True)
        with open(full, "w") as f:
            f.write(text)


def replaced(files, edits):
    out = dict(files)
    for path, old, new in edits:
        if old not in out[path]:
            raise SystemExit(f"edit does not apply to {path}: {old[:40]!r}")
        out[path] = out[path].replace(old, new, 1)
    return out


# ---------------------------------------------------------------- distractor modules

WORDS = ["ledger", "zone", "pallet", "route", "batch", "quota", "crate", "label", "audit", "sheet",
         "order", "slot", "bin", "lane", "dock", "carrier", "manifest", "parcel", "shelf", "tally"]


def distractors(lang, count, seed):
    """`count` modules in realistic folders that call each other (and the library), never the target code."""
    rng = random.Random(seed)
    names = [f"{rng.choice(WORDS)}_{i:03d}" for i in range(count)]
    groups = [f"{w}s" for w in rng.sample(WORDS, 10)]
    files, mods = {}, []
    for i, name in enumerate(names):
        group = groups[i % len(groups)]
        k = rng.randint(2, 9)
        callee = names[rng.randrange(i)] if i else None
        cg = groups[names.index(callee) % len(groups)] if callee else None
        if lang == "rust":
            body = f"/// The {name} weight of `x`.\npub fn weigh_{name}(x: i64) -> i64 {{\n    x * {k} + {i}\n}}\n"
            if callee:
                body += f"\n/// {name} through {callee}.\npub fn chain_{name}(x: i64) -> i64 {{\n    crate::{cg}::{callee}::weigh_{callee}(x) - {k}\n}}\n"
            files[f"src/{group}/{name}.rs"] = body
            mods.append((group, name))
        elif lang == "python":
            body = f'def weigh_{name}(x: int) -> int:\n    """The {name} weight of x."""\n    return x * {k} + {i}\n'
            if callee:
                body = f"from shop.{cg}.{callee} import weigh_{callee}\n\n\n" + body + f'\n\ndef chain_{name}(x: int) -> int:\n    """{name} through {callee}."""\n    return weigh_{callee}(x) - {k}\n'
            files[f"shop/{group}/{name}.py"] = body
            files[f"shop/{group}/__init__.py"] = ""
        else:
            body = f"/** The {name} weight of x. */\nexport function weigh_{name}(x: number): number {{\n  return x * {k} + {i};\n}}\n"
            if callee:
                rel = f"./{callee}" if cg == group else f"../{cg}/{callee}"
                body = f'import {{ weigh_{callee} }} from "{rel}";\n\n' + body + f"\n/** {name} through {callee}. */\nexport function chain_{name}(x: number): number {{\n  return weigh_{callee}(x) - {k};\n}}\n"
            files[f"src/{group}/{name}.ts"] = body
    if lang == "rust":
        for group in groups:
            members = sorted(n for g, n in mods if g == group)
            files[f"src/{group}/mod.rs"] = "".join(f"pub mod {n};\n" for n in members)
    return files, groups


def library(task):
    lang = task["lang"]
    files = dict(LIBS[lang])
    count = SIZES[task["size"]]
    if count:
        extra, groups = distractors(lang, count, seed=sum(map(ord, task["id"])))
        files.update(extra)
        if lang == "rust":
            files["src/lib.rs"] += "".join(f"pub mod {g};\n" for g in sorted(groups))
    return files


# ---------------------------------------------------------------- grading

def run_tests(lang):
    return {"rust": "cargo test -q", "python": "python3 -m unittest discover -s tests -t . -q",
            "typescript": "rm -rf dist && npx tsc -p . && node --test 'dist/tests/*.test.js'"}[lang]


def grade_script(task):
    """grade.sh: run in the copy with HIDDEN set; exits 0 when the task is done."""
    lang = task["lang"]
    lines = ["#!/bin/sh", "set -e", 'H="$HIDDEN"']
    if task.get("grade_lines"):
        lines += task["grade_lines"]
    elif task.get("test_file"):
        tf = task["test_file"]
        lines += [
            f'test -s "{tf}" || {{ echo "no tests written in {tf}"; exit 1; }}',
            f"{run_tests(lang)} >/dev/null 2>&1 || {{ echo 'the written tests fail on the correct code'; exit 1; }}",
            'python3 -I "$H/mutate.py" apply',
            f"if {run_tests(lang)} >/dev/null 2>&1; then python3 -I \"$H/mutate.py\" undo; echo 'the written tests miss the planted mistake'; exit 1; fi",
            'python3 -I "$H/mutate.py" undo',
            "echo 'the tests catch the mistake'",
        ]
    else:
        lines += ['cp "$H"/tests/* tests/ 2>/dev/null || true', run_tests(lang)]
    return "\n".join(lines) + "\n"


MUTATE = '''import json, os, sys
here = os.path.dirname(os.path.abspath(__file__))
edits = json.load(open(os.path.join(here, "mutant.json")))
for path, old, new in edits:
    text = open(path).read()
    a, b = (old, new) if sys.argv[1] == "apply" else (new, old)
    if a not in text:
        sys.exit(f"cannot {sys.argv[1]} the mutant in {path}")
    open(path, "w").write(text.replace(a, b, 1))
'''

PLANT = '''import json, os
here = os.path.dirname(os.path.abspath(__file__))
for path, old, new in json.load(open(os.path.join(here, "plant.json"))):
    text = open(path).read()
    if old not in text:
        raise SystemExit(f"cannot plant in {path}")
    open(path, "w").write(text.replace(old, new, 1))
'''


def build(task_id, root, hidden):
    import json
    task = TASKS[task_id]
    lang = task["lang"]
    correct = library(task)
    correct.update(task["visible"])
    start = replaced(correct, task["plant"])
    start.update(task["start_extra"])
    write(root, start)
    if lang == "typescript":
        target = os.path.join(root, "node_modules")
        if os.path.isdir(NODE_MODULES) and not os.path.exists(target):
            os.symlink(NODE_MODULES, target)
        with open(os.path.join(root, ".gitignore"), "w") as f:
            f.write("node_modules\ndist\n")
    if lang == "rust":
        with open(os.path.join(root, ".gitignore"), "w") as f:
            f.write("target\n")
    if lang == "python":
        with open(os.path.join(root, ".gitignore"), "w") as f:
            f.write("__pycache__\n")
    shutil.rmtree(hidden, ignore_errors=True)
    os.makedirs(hidden)
    write(hidden, task["hidden"])
    # The reference solution: the files the task changed, as they are correct.
    solution = {}
    for path, _, _ in task["plant"]:
        solution[path] = correct[path]
    for path, (old, new) in task.get("solution_override", {}).items():
        solution[path] = correct[path].replace(old, new)
    solution.update(task["solution_extra"])
    write(os.path.join(hidden, "solution"), solution)
    if task.get("mutant"):
        with open(os.path.join(hidden, "mutant.json"), "w") as f:
            json.dump(task["mutant"], f)
        with open(os.path.join(hidden, "mutate.py"), "w") as f:
            f.write(MUTATE)
    if task.get("review_plant"):
        with open(os.path.join(hidden, "plant.json"), "w") as f:
            json.dump(task["review_plant"], f)
        with open(os.path.join(hidden, "plant.py"), "w") as f:
            f.write(PLANT)
    with open(os.path.join(hidden, "grade.sh"), "w") as f:
        f.write(grade_script(task))
    if task.get("expected"):
        with open(os.path.join(hidden, "expected.txt"), "w") as f:
            f.write("".join(p + "\n" for p in task["expected"]))
    if task.get("solution_sh"):
        with open(os.path.join(hidden, "solution.sh"), "w") as f:
            f.write(task["solution_sh"] + "\n")


def toml_str(s):
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'


def suites(out):
    for split in ("dev", "test"):
        lines = [f"# Synthetic tasks, {split} split. Generated by bench/gen/make.py; do not edit by hand.",
                 f'name = "synthetic-{split}"', ""]
        for t in sorted((t for t in TASKS.values() if t["split"] == split), key=lambda t: t["id"]):
            review = t.get("review")
            # Writing tests and refactoring start from a passing check: they are asked as chat.
            kind = "review" if review else "chat" if t["category"] in ("tests", "refactor", "operation", "audit") else "fix"
            protect = ["tests/*"] if not t.get("test_file") else ["src/*", "shop/*"]
            tags = [f"lang:{t['lang']}", f"category:{t['category']}", f"tier:{t['tier']}", f"size:{t['size']}", f"split:{split}"]
            lines += ["[[tasks]]", f'id = "{t["id"]}"', f'kind = "{kind}"', f'language = "{t["lang"]}"',
                      "tags = [" + ", ".join(toml_str(x) for x in tags) + "]",
                      f'generate = "python3 -I {{suite_dir}}/../gen/make.py task {t["id"]} {{dir}} {{hidden}}"',
                      f"text = {toml_str(t['text'])}",
                      "timeout = " + ("1200" if t["size"] == "large" else "600")]
            if t.get("setup"):
                lines.append(f"setup = {toml_str(t['setup'])}")
            if t.get("dirty"):
                lines.append("dirty = true")
            if t.get("edits") is False:
                lines.append("edits = false")
            if t.get("expected"):
                lines += [f"check = {toml_str(CHECK[t['lang']])}", 'list = "{hidden}/expected.txt"', "edits = false",
                          "protect = [" + ", ".join(toml_str(p) for p in protect) + "]"]
            elif review:
                lines += ['setup = "python3 -I {hidden}/plant.py"', f"review = {toml_str(review)}"]
            else:
                lines += [f"check = {toml_str(CHECK[t['lang']])}", 'grade = "sh {hidden}/grade.sh"',
                          "protect = [" + ", ".join(toml_str(p) for p in protect) + "]"]
            lines.append("")
        with open(os.path.join(out, f"synthetic-{split}.toml"), "w") as f:
            f.write("\n".join(lines))


if __name__ == "__main__":
    if sys.argv[1] == "task":
        build(sys.argv[2], sys.argv[3], sys.argv[4])
    elif sys.argv[1] == "suites":
        suites(sys.argv[2])
    else:
        sys.exit(__doc__)
