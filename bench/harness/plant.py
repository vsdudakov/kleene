"""Plant one of the hard suite's defects in the copy this runs in."""

import json
import pathlib
import sys

path, old, new = json.loads(
    (pathlib.Path(__file__).resolve().parents[1] / "scenarios/hard.json").read_text()
)[sys.argv[1]]
file = pathlib.Path(path)
source = file.read_text()
assert source.count(old) == 1, f"{path}: the planted line is not there exactly once"
file.write_text(source.replace(old, new))
