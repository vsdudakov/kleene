Before doing anything, plan. Split the task into units of work that could be done independently, each with the files it will change. Answer with a JSON list and nothing else:
[{"goal": "what this unit does", "files": ["path/to/file", "another/file"]}]
Name real files (from the repository map or the context) or the symbols to change. If the task is one piece of work, answer with a list of one unit.
Use at most four units. Where a code graph is supplied, use its dependencies as evidence; missing edges do not prove independence. You may add "depends_on": [0] to a later unit when it needs the result of unit zero. The engine combines dependent or overlapping writers before execution. Goals describe behavior to implement, not a directory-based partition.
