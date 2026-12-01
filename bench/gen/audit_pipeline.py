"""A0 development fixtures: exact call-site enumeration, including a clean task."""
from pathlib import Path
import sys
count, root, hidden = int(sys.argv[1]), Path(sys.argv[2]), Path(sys.argv[3])
(root / 'src').mkdir(parents=True, exist_ok=True)
hidden.mkdir(parents=True, exist_ok=True)
expected = []
for file in range(max(1, (count + 9) // 10)):
    lines = ['# audit fixture', 'def report():']
    for item in range(min(10, count - file * 10)):
        lines.append(f'    print("message {file * 10 + item}")')
        expected.append(f'src/part_{file}.py:{len(lines)}')
    lines.append('    return 0')
    (root / f'src/part_{file}.py').write_text('\n'.join(lines) + '\n')
(hidden / 'expected.txt').write_text('\n'.join(expected) + '\n')
