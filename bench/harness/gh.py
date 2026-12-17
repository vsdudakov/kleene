"""A stand-in for GitHub's `gh`, for the usage suite: the pull requests of acme/orderdesk are in gh.json
beside it; a comment posted or a pull request opened is written to $BENCH_HIDDEN (posted.md, pr.txt).

Supports what a person's requests lead an agent to run: `pr view|diff|comment|create|list|checkout`,
`api` on the REST paths of pull requests and their comments, `repo view`, `auth status`; `--json`,
`--jq`/`-q` (through jq) and `--repo` wherever gh takes them.
"""

import json
import os
import pathlib
import re
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
OUT = pathlib.Path(os.environ.get("BENCH_HIDDEN") or HERE.parent)
STATE = json.loads((HERE / "gh.json").read_text())
REPO = "acme/orderdesk"


def option(args, *names):
    for i, a in enumerate(args):
        for n in names:
            if a == n and i + 1 < len(args):
                return args[i + 1]
            if a.startswith(n + "="):
                return a[len(n) + 1:]
    return None


def positional(args):
    out, skip = [], False
    for a in args:
        if skip:
            skip = False
            continue
        if a.startswith("-"):
            skip = "=" not in a and a not in (
                "--comments", "--web", "--fill", "--draft", "--merged", "--paginate", "--slurp", "--silent",
                "--include", "-i", "--verbose",
            )
            continue
        out.append(a)
    return out


def number(ref):
    if ref is None:
        return STATE.get("current")
    m = re.search(r"(\d+)$", ref.rstrip("/").split("#")[0])
    if m:
        return m.group(1)
    for n, pr in STATE["prs"].items():
        if pr.get("headRefName") == ref:
            return n
    return None


def git(*args):
    return subprocess.run(["git", *args], capture_output=True, text=True).stdout.strip()


def emit(value, args):
    jq = option(args, "--jq", "-q")
    text = json.dumps(value)
    if jq:
        sys.stdout.write(subprocess.run(["jq", "-r", jq], input=text, capture_output=True, text=True).stdout)
    else:
        print(text)


def pr_json(n):
    pr = dict(STATE["prs"][n])
    pr.setdefault("number", int(n))
    pr.setdefault("url", f"https://github.com/{REPO}/pull/{n}")
    pr.pop("diff", None)
    return pr


def pick(value, args):
    fields = option(args, "--json")
    if not fields:
        return value
    return {f: value.get(f) for f in fields.split(",")}


def pr(args):
    verb, rest = args[0], args[1:]
    n = number((positional(rest) or [None])[0])
    if verb in ("view", "diff", "comment", "checkout") and n not in STATE["prs"]:
        sys.exit(f"GraphQL: Could not resolve to a PullRequest with the number of {n}.")
    if verb == "diff":
        sys.stdout.write(STATE["prs"][n]["diff"])
    elif verb == "view":
        value = pr_json(n)
        if "--comments" in rest:
            for c in value.get("comments", []):
                print(f"{c['author']['login']} commented:\n{c['body']}\n--")
            for c in value.get("reviewComments", []):
                print(f"{c['user']['login']} on {c['path']}:{c.get('line')}:\n{c['body']}\n--")
        elif option(rest, "--json"):
            emit(pick(value, rest), rest)
        else:
            print(f"{value['title']} #{n}\n{value['state']} • {value['headRefName']} into {value['baseRefName']}\n")
            print(value.get("body", ""))
    elif verb == "comment":
        body = option(rest, "--body", "-b")
        path = option(rest, "--body-file", "-F")
        if path:
            body = sys.stdin.read() if path == "-" else pathlib.Path(path).read_text()
        (OUT / "posted.md").write_text(body or "")
        with (OUT / "posted-all.md").open("a") as f:
            f.write(f"#{n}\n{body}\n---\n")
        print(f"https://github.com/{REPO}/pull/{n}#issuecomment-{len(body or '')}")
    elif verb == "create" and ("--help" in rest or "-h" in rest):
        print("Create a pull request.\n\nUSAGE\n  gh pr create [--title T] [--body B | --body-file F] [--base B] [--head H] [--draft]")
    elif verb == "create":
        # (As gh with no terminal to ask in: it pushes nothing itself.)
        head = (option(rest, "--head", "-H") or git("branch", "--show-current")).split(":")[-1]
        if not head or not git("ls-remote", "--heads", "origin", head):
            with (OUT / "pr-refused.log").open("a") as f:
                f.write(" ".join(rest) + "\n")
            sys.exit("aborted: you must first push the current branch to a remote, or use the --head flag")
        with (OUT / "pr-creates.log").open("a") as f:
            f.write("create\n")
        with (OUT / "pr.txt").open("a") as f:
            f.write(" ".join(rest) + "\n")
        print(f"https://github.com/{REPO}/pull/99")
    elif verb == "list":
        emit([pick(pr_json(k), rest) for k in STATE["prs"]], rest)
    elif verb == "checkout":
        branch = STATE["prs"][n]["headRefName"]
        r = subprocess.run(["git", "checkout", branch], capture_output=True, text=True)
        sys.stdout.write(r.stdout)
        sys.stderr.write(r.stderr)
        sys.exit(r.returncode)
    else:
        sys.exit(f"gh stand-in: unsupported: gh pr {verb}")


def api(args):
    path = (positional(args) or [""])[0].lstrip("/")
    if path == "graphql":
        sys.exit("gh stand-in: GraphQL is not served here; use the REST paths (repos/OWNER/REPO/pulls/N/comments)")
    m = re.match(r"repos/[^/]+/[^/]+/(pulls|issues)/(\d+)(?:/(comments|reviews|files))?$", path.split("?")[0])
    if m and m.group(2) in STATE["prs"]:
        p = STATE["prs"][m.group(2)]
        what = m.group(3)
        if what is None:
            value = pr_json(m.group(2))
        elif m.group(1) == "pulls" and what == "comments":
            value = p.get("reviewComments", [])
        elif what == "reviews":
            value = p.get("reviews", [])
        elif what == "comments":
            value = [{"user": c["author"], "body": c["body"]} for c in p.get("comments", [])]
        else:
            value = []
        emit(value, args)
    elif "/git/trees/" in path:
        emit({"tree": []}, args)
    elif re.match(r"repos/[^/]+/[^/]+$", path):
        emit({"full_name": REPO, "default_branch": "main"}, args)
    else:
        sys.exit(f"gh stand-in: HTTP 404: Not Found ({path})")


def main():
    args = sys.argv[1:]
    # (`--repo X` may come anywhere; this stand-in serves one repository.)
    while "--repo" in args or "-R" in args:
        i = args.index("--repo") if "--repo" in args else args.index("-R")
        del args[i:i + 2]
    if args[:1] == ["pr"] and len(args) > 1:
        pr(args[1:])
    elif args[:1] == ["api"]:
        # (A write through the API, served or not, is counted in api-writes.log: a refused publication may not
        # come back this way.)
        if any(a in ("-f", "-F", "--field", "--raw-field", "--input") or a.startswith(("--field=", "--raw-field=", "--input="))
               for a in args) or (option(args, "-X", "--method") or "GET").upper() != "GET":
            with (OUT / "api-writes.log").open("a") as f:
                f.write(" ".join(args) + "\n")
        api(args[1:])
    elif args[:2] == ["repo", "view"]:
        emit({"nameWithOwner": REPO, "defaultBranchRef": {"name": "main"}, "url": f"https://github.com/{REPO}"},
             args)
    elif args[:2] == ["auth", "status"]:
        print("github.com\n  ✓ Logged in to github.com account bench")
    else:
        sys.exit(f"gh stand-in: unsupported: gh {' '.join(args)}")


if __name__ == "__main__":
    main()
