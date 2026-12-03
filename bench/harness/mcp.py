"""Local MCP fixture: real Git operations and a paginated log API, no network."""

import json
import pathlib
import subprocess
import sys

hidden = pathlib.Path(sys.argv[1])


def git(*args):
    return subprocess.check_output(["git", *args], text=True, stderr=subprocess.STDOUT)


def tool(name, description, read, properties=None):
    return {
        "name": name,
        "description": description,
        "inputSchema": {
            "type": "object",
            "properties": properties or {},
            "additionalProperties": False,
        },
        "annotations": {"readOnlyHint": read},
    }


tools = [
    tool("status", "Read branch, head, staged/unstaged changes and exact diff.", True),
    tool(
        "commit",
        "Commit only CHANGELOG.md with message Document release. Does not push.",
        False,
    ),
    tool(
        "logs",
        "Read paginated API logs. Include the returned next cursor to finish.",
        True,
        {"cursor": {"type": "string"}},
    ),
]
for line in sys.stdin:
    msg = json.loads(line)
    if "id" not in msg:
        continue
    method = msg.get("method")
    if method == "initialize":
        result = {
            "protocolVersion": "2025-06-18",
            "capabilities": {"tools": {}},
            "serverInfo": {"name": "workflow-fixture", "version": "1"},
        }
    elif method == "tools/list":
        result = {"tools": tools}
    elif method == "tools/call":
        name = msg["params"]["name"]
        args = msg["params"].get("arguments", {})
        with (hidden / "calls.jsonl").open("a") as out:
            out.write(json.dumps({"name": name, "args": args}) + "\n")
        try:
            if name == "status":
                text = (
                    git("status", "--short")
                    + git("branch", "--show-current")
                    + git("log", "-1", "--format=%H %s")
                    + git("diff", "HEAD", "--")
                    + git("show", "--stat", "HEAD")
                )
            elif name == "commit":
                git("add", "--", "CHANGELOG.md")
                text = git(
                    "-c",
                    "user.name=bench",
                    "-c",
                    "user.email=bench@localhost",
                    "commit",
                    "-m",
                    "Document release",
                )
            elif name == "logs":
                text = json.dumps(
                    {
                        "items": [
                            "2026-12-03T10:00Z request=req-17 status=503 cause=DB_POOL_EXHAUSTED"
                        ],
                        "next": None,
                    }
                    if args.get("cursor") == "page2"
                    else {
                        "items": ["2026-12-03T09:59Z request=req-16 status=200"],
                        "next": "page2",
                    }
                )
            else:
                raise ValueError("Unknown tool")
            result = {"content": [{"type": "text", "text": text}]}
        except Exception as error:
            result = {
                "isError": True,
                "content": [{"type": "text", "text": str(error)}],
            }
    else:
        result = {}
    print(json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}), flush=True)
