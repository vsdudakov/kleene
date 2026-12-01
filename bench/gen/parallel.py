"""Two independent source changes, graded only on their combined behavior."""
from pathlib import Path
import sys
root, hidden = map(Path, sys.argv[1:])
root.mkdir(parents=True, exist_ok=True)
(hidden / "solution").mkdir(parents=True, exist_ok=True)
for name in ["a", "b"]:
    (root / f"{name}.py").write_text(f"def value_{name}():\n    return 1\n")
    (hidden / f"solution/{name}.py").write_text(f"def value_{name}():\n    return 2\n")
(hidden / "grade.py").write_text("import sys\nsys.path.insert(0, '.')\nfrom a import value_a\nfrom b import value_b\nassert value_a() == 2 and value_b() == 2\n")
