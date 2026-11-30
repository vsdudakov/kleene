"""Undo the code part of a fix commit, keeping its tests.

Usage (in a clone of the repository): python3 -I revert_fix.py <commit> <path>...

Checks out <commit>, then reverses the hunks of its diff in the given paths
that lie outside a Rust `#[cfg(test)]` module — the fix — so the commit's own
tests fail again. Prints the files it changed. Exits 1 if nothing was reverted.
"""

import re
import subprocess
import sys

commit, paths = sys.argv[1], sys.argv[2:]
run = lambda *a: subprocess.run(a, check=True, capture_output=True, text=True).stdout
run("git", "checkout", "-q", commit)
diff = run("git", "diff", "-U0", f"{commit}^", commit, "--", *paths)


def test_start(path):
    """The first line of the file's test module in the fixed version, else infinity."""
    try:
        for i, line in enumerate(open(path), 1):
            if line.strip().startswith("#[cfg(test)]"):
                return i
    except FileNotFoundError:
        pass
    return float("inf")


out, keep_file, header, hunks, files = [], None, [], [], set()
for line in diff.splitlines(keepends=True):
    if line.startswith("diff --git"):
        if keep_file and hunks:
            out.extend(header + hunks)
            files.add(keep_file)
        keep_file, header, hunks = None, [line], []
        continue
    if line.startswith("+++ "):
        header.append(line)
        name = line[6:].strip() if line.startswith("+++ b/") else None
        keep_file = name if name and name.endswith(".rs") and "/tests/" not in name and not name.endswith("tests.rs") else None
        limit = test_start(keep_file) if keep_file else 0
        continue
    if line.startswith("@@"):
        m = re.match(r"@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@", line)
        start = int(m.group(1))
        current = start < limit
        if current:
            hunks.append(line)
        continue
    if header and not hunks and not line.startswith(("+", "-", " ")) or line.startswith(("---", "index", "new file", "deleted file", "similarity", "rename")):
        header.append(line)
        continue
    if hunks and current:
        hunks.append(line)
if keep_file and hunks:
    out.extend(header + hunks)
    files.add(keep_file)
if not out:
    sys.exit(1)
patch = "".join(out)
subprocess.run(["git", "apply", "-R", "--unidiff-zero", "-"], input=patch, text=True, check=True)
print(" ".join(sorted(files)))
