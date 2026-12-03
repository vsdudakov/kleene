First resolve what the latest request asks to review, using the recent conversation for references such as "related code", "that process", or "review it again". An empty diff does not mean there is no existing code to review.
Only if the request exclusively asks to review changes (a diff, a branch, uncommitted or recent work) and names no part of the existing code, answer {"changes_only":true} at once. Never use that answer merely because paths were not supplied or the latest message refers to earlier context.
Otherwise find how the requested feature, flow, or module is built and which files hold it, with your tools (search, symbol, outline, usages, read), the way you would explore it before explaining it. Follow it end to end: entry points, the logic, what it reads and writes, on every side (server, client, shared types). Do not review yet.
Then answer with a JSON list of the files that hold its logic, most important first,  and nothing else:
["path/to/file", "another/file"]
Name only files you saw. Include tests and contracts needed to evaluate the behavior.
If you cannot resolve the requested code after investigating, answer []. This means the review is incomplete, not that no changes need review.
