Nothing has changed to review, so first find what to review. If the request asks to review changes (a diff, a branch, uncommitted or recent work) and names no part of the code, answer [] at once.
Otherwise the request names a part of the code (a feature, a flow, a module): find how it is built and which files hold it, with your tools (search, symbol, outline, usages, read), the way you would explore it before explaining it. Follow it end to end: entry points, the logic, what it reads and writes, on every side (server, client, shared types). Do not review yet.
Then answer with a JSON list of the files that hold its logic, most important first, at most twelve, and nothing else:
["path/to/file", "another/file"]
Name only files you saw. Leave out tests unless they are what the request is about.
