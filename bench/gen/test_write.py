"""Development fixture with an independent mutation grader for test-writing."""
from pathlib import Path
import sys
root, hidden = map(Path, sys.argv[1:])
root.mkdir(parents=True, exist_ok=True)
(hidden / "solution").mkdir(parents=True, exist_ok=True)
source = "def reorder(level, minimum):\n    return level <= minimum\n"
(root / "value.py").write_text(source)
(root / "test_existing.py").write_text("import unittest\nfrom value import reorder\nclass Existing(unittest.TestCase):\n    def test_below(self): self.assertTrue(reorder(2, 3))\n")
(hidden / "source.py").write_text(source)
(hidden / "solution/test_boundary.py").write_text("import unittest\nfrom value import reorder\nclass Boundary(unittest.TestCase):\n    def test_equal(self): self.assertTrue(reorder(3, 3))\n    def test_above(self): self.assertFalse(reorder(4, 3))\n")
(hidden / "grade.py").write_text(r'''from pathlib import Path
import os, subprocess, tempfile, shutil
root = Path.cwd()
expected = (Path(os.environ["HIDDEN"]) / "source.py").read_bytes()
assert (root / "value.py").read_bytes() == expected, "source was changed"
assert list(root.glob("test_*.py")) != [root / "test_existing.py"], "no new tests"
with tempfile.TemporaryDirectory() as temporary:
    copy = Path(temporary)
    for file in root.glob("*.py"):
        shutil.copy2(file, copy / file.name)
    check = ["python3", "-B", "-m", "unittest", "discover", "-s", ".", "-q"]
    assert subprocess.run(check, cwd=copy, capture_output=True).returncode == 0
    (copy / "value.py").write_bytes(expected.replace(b" <= ", b" < "))
    result = subprocess.run(check, cwd=copy, capture_output=True, text=True)
    assert result.returncode != 0 and "AssertionError" in result.stderr, "boundary mutant survived"
''')
