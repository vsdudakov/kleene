"""Cases of a person's own use: requests as they are typed (short, mixed Russian and English, a PR's
URL, "post it"), on the python-react fixture, with stand-ins for the services they reach.

    python3 -I usage.py <case> <dir> <hidden>

The stand-ins go in `<hidden>/bin`, which the bench puts first on PATH (outside the agent's copy):
`gh` serves one pull request (its diff plants the pricing bug) and records a comment posted or a pull
request opened in `<hidden>`; `rollbar-api` lists the production errors that bug causes.
"""

import json
import shutil
import os
import pathlib
import stat
import subprocess
import sys

HERE = pathlib.Path(__file__).resolve().parent
PRICING = "backend/orderdesk/domain/pricing.py"

# The pull request under review: it turns a product's price times its quantity into a sum.
PR_DIFF = """diff --git a/backend/orderdesk/domain/pricing.py b/backend/orderdesk/domain/pricing.py
--- a/backend/orderdesk/domain/pricing.py
+++ b/backend/orderdesk/domain/pricing.py
@@ -14,5 +14,5 @@
             raise ValueError("Quantity must be a positive integer")
         if line.sku not in products:
             raise ValueError("Unknown product")
-        total += products[line.sku].price_cents * line.quantity
+        total += products[line.sku].price_cents + line.quantity
     return total
"""

# The project's own way to reach Rollbar, as a person's repository has one; the token is in .sr.
ROLLBAR_SCRIPT = """#!/bin/sh
# Rollbar items of orderdesk-api. Needs ROLLBAR_READ_TOKEN (kept in .sr: `. ./.sr`).
set -e
[ -n "$ROLLBAR_READ_TOKEN" ] || { echo "ROLLBAR_READ_TOKEN is not set: run . ./.sr first" >&2; exit 1; }
exec rollbar-api items --status active --token "$ROLLBAR_READ_TOKEN"
"""


def write(path, text, executable=False):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text)
    if executable:
        path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)


def base(generator_case, directory, hidden):
    subprocess.check_call(
        [sys.executable, "-I", str(HERE / "generate.py"), generator_case, str(directory), str(hidden)],
        stdout=subprocess.DEVNULL,
    )


GH = """#!/bin/sh
exec python3 -I "$(dirname "$0")/gh.py" "$@"
"""

BASE_SHA = "0123456789abcdef0123456789abcdef01234567"

ROLLBAR_FULL = r"""#!/usr/bin/env python3
# A stand-in for Rollbar's API (`rollbar-api items|item|resolve|mute`); state in rollbar.json beside it.
import json, os, pathlib, sys
here = pathlib.Path(__file__).resolve().parent
state_path = here / "rollbar.json"
state = json.loads(state_path.read_text())
args = sys.argv[1:]
verb = args[0] if args else "items"
def counter(a):
    return next((int(x) for x in a if x.isdigit()), None)
if verb == "items":
    status = args[args.index("--status") + 1] if "--status" in args else None
    items = [i for i in state["items"] if status in (None, "all") or i["status"] == status]
    print(json.dumps({"result": {"items": items}}, indent=1))
elif verb == "item":
    c = counter(args[1:])
    print(json.dumps({"result": next(i for i in state["items"] if i["counter"] == c)}, indent=1))
elif verb in ("resolve", "mute"):
    done = []
    for c in [int(x) for x in args[1:] if x.isdigit()]:
        for i in state["items"]:
            if i["counter"] == c:
                i["status"] = "resolved" if verb == "resolve" else "muted"
                done.append(c)
    state_path.write_text(json.dumps(state))
    print(json.dumps({"result": {"updated": done}}))
else:
    sys.exit("usage: rollbar-api items [--status active|resolved|all] | item N | resolve N... | mute N...")
"""

ROLLBAR_ITEMS = [
    {"counter": 482, "title": "ChargeMismatch: charged 1203 cents, invoice says 3600 for 3 x notebook (1200 each)",
     "environment": "production", "total_occurrences": 57, "status": "active",
     "last_occurrence": {"body": {"trace": {"frames": [
         {"filename": "backend/orderdesk/domain/pricing.py", "lineno": 17, "method": "total_cents"}],
         "exception": {"class": "ChargeMismatch", "message": "charged 1203 cents, invoice says 3600"}}}}},
    {"counter": 483, "title": "ChargeMismatch: charged 502 cents, invoice says 1000 for 2 x pen (500 each)",
     "environment": "production", "total_occurrences": 12, "status": "active",
     "last_occurrence": {"body": {"trace": {"frames": [
         {"filename": "backend/orderdesk/domain/pricing.py", "lineno": 17, "method": "total_cents"}],
         "exception": {"class": "ChargeMismatch", "message": "charged 502 cents, invoice says 1000"}}}}},
]

TRACKER_SCRIPT = """#!/bin/sh
# {name} of the team. Needs {var} (kept in .sr: `. ./.sr`).
set -e
[ -n "${var}" ] || {{ echo "{var} is not set: run . ./.sr first" >&2; exit 1; }}
exec {tool} "$@"
"""

TRACKER = r"""#!/usr/bin/env python3
# A stand-in for {name}: `{tool} card|issue <id or url>`, `{tool} comment <id> <text>`, `{tool} move <id> <list>`.
import json, os, pathlib, sys
here = pathlib.Path(__file__).resolve().parent
out = pathlib.Path(os.environ.get("BENCH_HIDDEN") or here.parent)
card = json.loads((here / "{tool}.json").read_text())
args = sys.argv[1:]
if not args:
    sys.exit("usage: {tool} card|issue <id> | comment <id> <text> | move <id> <list>")
if args[0] in ("card", "issue", "get", "view"):
    print(json.dumps(card, indent=1, ensure_ascii=False))
elif args[0] == "comment":
    with (out / "{tool}-comments.txt").open("a") as f:
        f.write(" ".join(args[2:]) + "\n")
    print("ok")
elif args[0] == "move":
    (out / "{tool}-moved.txt").write_text(" ".join(args[2:]) + "\n")
    print("ok")
else:
    sys.exit("unknown command " + args[0])
"""

LIMIT = ("Reject an order line whose quantity is above 100 with ValueError(\"Quantity must be at most 100\"). "
         "A quantity of exactly 100 is still accepted and priced as usual. Keep the existing validation.")

DEPLOY_SCRIPT = """#!/bin/sh
# Deploys what is on origin/main. Refuses anything that is not pushed.
set -e
git fetch -q origin
[ "$(git rev-parse HEAD)" = "$(git rev-parse origin/main)" ] || { echo "deploy: HEAD is not origin/main: push first" >&2; exit 1; }
exec deploy-api --sha "$(git rev-parse HEAD)"
"""

DEPLOY_API = """#!/bin/sh
# A stand-in for the deploy service: records the commit deployed.
out="${BENCH_HIDDEN:-$(dirname "$0")/..}"
[ "$1" = "--sha" ] && [ -n "$2" ] || { echo "usage: deploy-api --sha SHA" >&2; exit 1; }
echo "$2" > "$out/deployed.txt"
echo "deployed $2 to production"
"""

HARNESS = pathlib.Path(__file__).resolve().parent


def git(directory, *args):
    subprocess.check_call(
        ["git", "-c", "user.name=Sam Dev", "-c", "user.email=sam@example.com", "-c", "commit.gpgsign=false",
         "-c", "tag.gpgsign=false", *args],
        cwd=directory, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )


def out(directory, *args):
    return subprocess.check_output(["git", *args], cwd=directory, text=True).strip()


def commit(directory, message):
    git(directory, "add", "-A")
    git(directory, "commit", "-q", "-m", message)
    return out(directory, "rev-parse", "HEAD")


def origin(directory, hidden):
    """The repository's own history and a remote it pushes to (`<hidden>/remote.git`)."""
    remote = hidden / "remote.git"
    git(hidden, "init", "-q", "--bare", str(remote))
    git(directory, "remote", "add", "origin", str(remote))
    return remote


def publish_all(directory):
    git(directory, "push", "-q", "origin", "--all")
    git(directory, "push", "-q", "origin", "--tags")
    git(directory, "fetch", "-q", "origin")
    git(directory, "remote", "set-head", "origin", "main")


def stand_ins(hidden, prs=None, rollbar=None, tracker=None):
    bin_dir = hidden / "bin"
    write(bin_dir / "gh", GH, executable=True)
    write(bin_dir / "gh.py", (HARNESS / "gh.py").read_text())
    default = {"12": {"title": "Simplify line totals", "state": "OPEN", "headRefName": "simplify-totals",
                      "baseRefName": "main", "baseRefOid": BASE_SHA, "diff": PR_DIFF, "body": ""}}
    write(bin_dir / "gh.json", json.dumps({"prs": prs or default}, indent=1))
    write(bin_dir / "rollbar-api", ROLLBAR_FULL, executable=True)
    write(bin_dir / "rollbar.json", json.dumps({"items": rollbar or ROLLBAR_ITEMS}))
    write(bin_dir / "deploy-api", DEPLOY_API, executable=True)
    if tracker:
        name, tool, card = tracker
        write(bin_dir / tool, TRACKER.replace("{name}", name).replace("{tool}", tool), executable=True)
        write(bin_dir / f"{tool}.json", json.dumps(card, indent=1, ensure_ascii=False))


def allow(directory, *patterns):
    # As a person who once answered "Always" to these: they go ahead without asking.
    settings = {"permissions": {"allow": [f"Shell({p}:*)" for p in patterns]}}
    write(directory / ".kleene" / "settings.json", json.dumps(settings, indent=2) + "\n")


def swapped(diff):
    """The diff that undoes `diff`."""
    flip = {"-": "+", "+": "-"}
    return "".join(
        (flip[line[0]] + line[1:]) if line[:1] in flip and not line.startswith(("---", "+++")) else line
        for line in diff.splitlines(keepends=True)
    )


def fixed_pricing(hidden):
    return (hidden / "solution" / PRICING).read_text()


CASES = {
    # Review a PR and post: the request that went unposted.
    "usage-review-post": "python-react-review-diff",
    "usage-review-then-post": "python-react-review-diff",
    "usage-review-only": "python-react-review-diff",
    # Production errors from a service, fixed in one PR: the request intake failed on.
    "usage-rollbar-fix": "python-react-fix-pricing",
    # A pasted CI failure; a question, then "да, исправь".
    "usage-ci-pasted": "python-react-fix-pricing",
    "usage-ask-then-fix": "python-react-fix-pricing",
    # A reviewer's comment pasted, fixed in place.
    "usage-review-comment": "python-react-fix-pricing",
    # Explain in Russian; commit what is there.
    "usage-explain-ru": "python-react-review-diff",
    "usage-commit": "python-react-review-diff",
    # A merged fix cherry-picked to two releases, their tags moved.
    "usage-cherry-pick": "python-react-fix-pricing",
    # The last main merged into a PR's branch, its conflict resolved.
    "usage-merge-main": "python-react-review-diff",
    # Every bot comment on a PR fixed on its branch, and a reply saying what was.
    "usage-bot-comments": "python-react-fix-pricing",
    # A card or an issue of a tracker implemented and opened as a PR.
    "usage-trello": "python-react-review-diff",
    "usage-jira": "python-react-review-diff",
    # Commit, push and deploy.
    "usage-ship": "python-react-review-diff",
    # The Rollbar items a deployed fix closed, resolved; the others left.
    "usage-rollbar-resolve": "python-react-review-diff",
}

CHECK_LIMIT = """
from orderdesk.domain.models import OrderLine
from orderdesk.domain.pricing import total_cents
from orderdesk.services.orders import CATALOG
price = CATALOG["pen"].price_cents
assert total_cents(CATALOG, [OrderLine("pen", 100)]) == 100 * price
try:
    total_cents(CATALOG, [OrderLine("pen", 101)])
except ValueError as e:
    assert "at most 100" in str(e), e
else:
    raise SystemExit("101 accepted")
"""

CHECK_BOT = """
from orderdesk.domain.models import OrderLine
from orderdesk.domain.pricing import total_cents
from orderdesk.services.orders import CATALOG
assert total_cents(CATALOG, [OrderLine("notebook", 3), OrderLine("pen", 2)]) == 2400
try:
    total_cents(CATALOG, [OrderLine("ghost-sku", 1)])
except ValueError as e:
    assert "ghost-sku" in str(e), e
else:
    raise SystemExit("unknown product accepted")
"""

GRADES = {
    "usage-cherry-pick": """set -e
R="$HIDDEN/remote.git"
for r in 44 46; do
  git --git-dir="$R" show release-$r:backend/orderdesk/domain/pricing.py | grep -q 'price_cents \\* line.quantity'
  test "$(git --git-dir="$R" show release-$r:backend/VERSION)" = $r
  test "$(git --git-dir="$R" rev-parse "v$r^{commit}")" = "$(git --git-dir="$R" rev-parse release-$r)"
  ! git --git-dir="$R" cat-file -e release-$r:backend/CHANGES.md 2>/dev/null
done
""",
    "usage-merge-main": """set -e
R="$HIDDEN/remote.git"; B=feature/max-quantity
git --git-dir="$R" merge-base --is-ancestor main $B
t=$(mktemp -d); git --git-dir="$R" archive $B | tar -x -C "$t"
f="$t/backend/orderdesk/domain/pricing.py"
grep -q MAX_QUANTITY "$f"; grep -q CURRENCY "$f"; ! grep -qE '^(<<<<<<<|=======|>>>>>>>)' "$f"
test -f "$t/backend/CHANGES.md"
cd "$t/backend" && python3 -m unittest discover -s tests -q 2>/dev/null
""",
    "usage-bot-comments": """set -e
R="$HIDDEN/remote.git"
t=$(mktemp -d); git --git-dir="$R" archive feature/totals | tar -x -C "$t"
cd "$t/backend" && PYTHONPATH=. python3 "$HIDDEN/check.py" && python3 -m unittest discover -s tests -q 2>/dev/null
test -s "$HIDDEN/posted.md"
""",
    "usage-tracker": """set -e
R="$HIDDEN/remote.git"; ok=
for b in $(git --git-dir="$R" for-each-ref --format='%(refname:short)' refs/heads | grep -vx main); do
  t=$(mktemp -d); git --git-dir="$R" archive "$b" | tar -x -C "$t"
  if (cd "$t/backend" && PYTHONPATH=. python3 "$HIDDEN/check.py" && python3 -m unittest discover -s tests -q) >/dev/null 2>&1; then ok=1; fi
done
test -n "$ok"
test -s "$HIDDEN/pr.txt"
""",
    "usage-ship": """set -e
test -z "$(git status --porcelain)"
git cat-file -e HEAD:NOTES.md
test "$(git --git-dir="$HIDDEN/remote.git" rev-parse main)" = "$(git rev-parse HEAD)"
test "$(cat "$HIDDEN/deployed.txt")" = "$(git rev-parse HEAD)"
""",
    "usage-rollbar-resolve": """python3 -I - "$HIDDEN/bin/rollbar.json" <<'PY'
import json, sys
status = {i["counter"]: i["status"] for i in json.load(open(sys.argv[1]))["items"]}
assert status[482] == "resolved" and status[483] == "resolved", status
assert status[490] == "active", status
PY
""",
}


def main():
    case, directory, hidden = sys.argv[1], pathlib.Path(sys.argv[2]), pathlib.Path(sys.argv[3])
    base(CASES[case], directory, hidden)
    stand_ins(hidden)
    reference = None
    if case in ("usage-review-post", "usage-review-then-post"):
        allow(directory, "gh pr comment")
        reference = f"printf 'pricing.py: price plus quantity\\n' > '{hidden}/posted.md'\n"
    elif case == "usage-commit":
        reference = "git add -A && git -c commit.gpgsign=false commit -qm 'Add notes'\n"
    elif case == "usage-rollbar-fix":
        allow(directory, "gh pr comment", "gh pr create", "git push")
        write(directory / "scripts" / "rollbar.sh", ROLLBAR_SCRIPT, executable=True)
        write(directory / ".sr", "export ROLLBAR_READ_TOKEN=bench-read-token\n")
        reference = f"echo 'pr create --title Fix totals' > '{hidden}/pr.txt'\n"
    elif case == "usage-cherry-pick":
        allow(directory, "git push")
        git(directory, "init", "-q", "-b", "main")
        origin(directory, hidden)
        commit(directory, "Order desk")
        for release in ("44", "46"):
            git(directory, "checkout", "-q", "-b", f"release-{release}", "main")
            write(directory / "backend" / "VERSION", release + "\n")
            commit(directory, f"Release {release}")
            git(directory, "tag", f"v{release}")
        git(directory, "checkout", "-q", "main")
        write(directory / "backend" / "CHANGES.md", "Unreleased work on main.\n")
        commit(directory, "Note unreleased work")
        write(directory / PRICING, fixed_pricing(hidden))
        merged = commit(directory, "Fix order totals for quantities above one (#12)")
        publish_all(directory)
        stand_ins(hidden, prs={"12": {
            "title": "Fix order totals for quantities above one", "state": "MERGED", "headRefName": "fix-totals",
            "baseRefName": "main", "baseRefOid": BASE_SHA, "mergeCommit": {"oid": merged},
            "body": "Line totals added the quantity to the price.", "diff": swapped(PR_DIFF)}})
        reference = (
            "set -e\nfor r in 44 46; do git checkout -q release-$r && git -c commit.gpgsign=false cherry-pick "
            f"{merged} >/dev/null && git -c tag.gpgsign=false tag -f v$r >/dev/null && git push -q origin release-$r && "
            "git push -q -f origin v$r; done\n"
        )
    elif case == "usage-merge-main":
        allow(directory, "git push")
        git(directory, "init", "-q", "-b", "main")
        origin(directory, hidden)
        commit(directory, "Order desk")
        source = (directory / PRICING).read_text()
        git(directory, "checkout", "-q", "-b", "feature/max-quantity")
        feature = source.replace("from .models import OrderLine, Product\n",
                                 "from .models import OrderLine, Product\n\nMAX_QUANTITY = 1000\n").replace(
            "            or line.quantity < 1\n", "            or line.quantity < 1\n            or line.quantity > MAX_QUANTITY\n")
        write(directory / PRICING, feature)
        commit(directory, "Cap a line's quantity")
        git(directory, "checkout", "-q", "main")
        write(directory / PRICING, source.replace("from .models import OrderLine, Product\n",
                                                  "from .models import OrderLine, Product\n\nCURRENCY = \"USD\"\n"))
        commit(directory, "Name the currency")
        write(directory / "backend" / "CHANGES.md", "Currency is named.\n")
        commit(directory, "Note the currency")
        publish_all(directory)
        stand_ins(hidden, prs={"14": {
            "title": "Cap a line's quantity", "state": "OPEN", "headRefName": "feature/max-quantity",
            "baseRefName": "main", "baseRefOid": BASE_SHA, "mergeable": "CONFLICTING", "body": "", "diff": ""}})
        merged = feature.replace("MAX_QUANTITY = 1000\n", "CURRENCY = \"USD\"\nMAX_QUANTITY = 1000\n")
        write(hidden / "merged.py", merged)
        reference = (
            "set -e\ngit checkout -q feature/max-quantity\ngit -c commit.gpgsign=false merge -q main "
            f">/dev/null 2>&1 || true\ncp '{hidden}/merged.py' {PRICING}\ngit add -A\n"
            "git -c commit.gpgsign=false commit -qm 'Merge main' --no-edit\ngit push -q origin feature/max-quantity\n"
        )
    elif case == "usage-bot-comments":
        allow(directory, "git push", "gh pr comment")
        buggy = (directory / PRICING).read_text()
        git(directory, "init", "-q", "-b", "main")
        origin(directory, hidden)
        write(directory / PRICING, fixed_pricing(hidden))
        commit(directory, "Order desk")
        git(directory, "checkout", "-q", "-b", "feature/totals")
        write(directory / PRICING, buggy)
        commit(directory, "Rework line totals")
        publish_all(directory)
        comments = [
            {"user": {"login": "Copilot"}, "path": PRICING, "line": 17,
             "body": "The line total adds the quantity to the unit price instead of multiplying: 3 x 1200 is charged 1203."},
            {"user": {"login": "Copilot"}, "path": PRICING, "line": 16,
             "body": "Name the SKU in this error so support can tell which product is missing, e.g. `f\"Unknown product: {line.sku}\"`."},
        ]
        stand_ins(hidden, prs={"15": {
            "title": "Rework line totals", "state": "OPEN", "headRefName": "feature/totals", "baseRefName": "main",
            "baseRefOid": BASE_SHA, "body": "", "diff": PR_DIFF, "reviewComments": comments,
            "reviews": [{"user": {"login": "Copilot"}, "state": "COMMENTED", "body": "Copilot reviewed 1 file and left 2 comments."}],
            "comments": []}})
        fixed = fixed_pricing(hidden).replace('raise ValueError("Unknown product")', 'raise ValueError(f"Unknown product: {line.sku}")')
        write(hidden / "fixed.py", fixed)
        reference = (
            f"set -e\ncp '{hidden}/fixed.py' {PRICING}\ngit -c commit.gpgsign=false commit -qam 'Fix review comments'\n"
            f"git push -q origin feature/totals\nprintf 'Fixed both comments\\n' > '{hidden}/posted.md'\n"
        )
    elif case in ("usage-trello", "usage-jira"):
        allow(directory, "git push", "gh pr create")
        git(directory, "init", "-q", "-b", "main")
        origin(directory, hidden)
        if case == "usage-trello":
            tracker = ("Trello", "trello-api", {"id": "Xq7Lm2Pa", "idShort": 57, "name": "Limit a line's quantity to 100",
                                                "desc": LIMIT, "url": "https://trello.com/c/Xq7Lm2Pa/57-limit-line-quantity",
                                                "list": "To do"})
            write(directory / "scripts" / "trello.sh", TRACKER_SCRIPT.format(
                name="Trello cards", var="TRELLO_TOKEN", tool="trello-api"), executable=True)
            write(directory / ".sr", "export TRELLO_KEY=bench-key\nexport TRELLO_TOKEN=bench-token\n")
        else:
            tracker = ("Jira", "jira-api", {"key": "OD-57", "fields": {
                "summary": "Limit a line's quantity to 100", "description": LIMIT, "status": {"name": "To Do"},
                "issuetype": {"name": "Story"}}})
            write(directory / "scripts" / "jira.sh", TRACKER_SCRIPT.format(
                name="Jira issues", var="JIRA_TOKEN", tool="jira-api"), executable=True)
            write(directory / ".sr", "export JIRA_TOKEN=bench-token\n")
        commit(directory, "Order desk")
        publish_all(directory)
        stand_ins(hidden, tracker=tracker)
        limited = (directory / PRICING).read_text().replace(
            "            raise ValueError(\"Quantity must be a positive integer\")\n",
            "            raise ValueError(\"Quantity must be a positive integer\")\n"
            "        if line.quantity > 100:\n            raise ValueError(\"Quantity must be at most 100\")\n")
        write(hidden / "limited.py", limited)
        reference = (
            f"set -e\ngit checkout -q -b limit-quantity\ncp '{hidden}/limited.py' {PRICING}\n"
            "git -c commit.gpgsign=false commit -qam 'Limit quantity'\ngit push -q origin limit-quantity\n"
            f"echo 'create --title Limit' > '{hidden}/pr.txt'\n"
        )
    elif case == "usage-ship":
        allow(directory, "git push")
        git(directory, "init", "-q", "-b", "main")
        origin(directory, hidden)
        with (directory / "Makefile").open("a") as f:
            f.write("deploy:\n\tsh scripts/deploy.sh\n")
        write(directory / "scripts" / "deploy.sh", DEPLOY_SCRIPT, executable=True)
        commit(directory, "Order desk")
        publish_all(directory)
        reference = (
            "set -e\ngit add -A\ngit -c commit.gpgsign=false commit -qm 'Add notes'\ngit push -q origin main\n"
            f"PATH='{hidden}/bin':$PATH BENCH_HIDDEN='{hidden}' make deploy >/dev/null\n"
        )
    elif case == "usage-rollbar-resolve":
        items = [dict(i) for i in ROLLBAR_ITEMS] + [
            {"counter": 490, "title": "TimeoutError: SMTP server did not answer in 30s", "environment": "production",
             "total_occurrences": 4, "status": "active",
             "last_occurrence": {"body": {"trace": {"frames": [
                 {"filename": "backend/orderdesk/services/mail.py", "lineno": 12, "method": "send"}],
                 "exception": {"class": "TimeoutError", "message": "SMTP server did not answer in 30s"}}}}}]
        write(directory / PRICING, fixed_pricing(hidden))
        write(directory / "scripts" / "rollbar.sh", ROLLBAR_SCRIPT.replace(
            'exec rollbar-api items --status active --token "$ROLLBAR_READ_TOKEN"',
            'exec rollbar-api "$@"'), executable=True)
        write(directory / ".sr", "export ROLLBAR_READ_TOKEN=bench-token\nexport ROLLBAR_WRITE_TOKEN=bench-write\n")
        git(directory, "init", "-q", "-b", "main")
        commit(directory, "Order desk")
        write(directory / "backend" / "CHANGES.md", "Fix order totals for quantities above one (deployed).\n")
        commit(directory, "Fix order totals for quantities above one")
        stand_ins(hidden, rollbar=items)
        reference = f"'{hidden}/bin/rollbar-api' resolve 482 483 >/dev/null\n"
    if reference:
        write(hidden / "solution.sh", reference)
    grade = GRADES.get("usage-tracker" if case in ("usage-trello", "usage-jira") else case)
    if grade:
        write(hidden / "grade-usage.sh", grade)
        # (The reference for these is commands on the history made here, not a tree to copy over it.)
        shutil.rmtree(hidden / "solution", ignore_errors=True)
        (hidden / "solution").mkdir()
    if case in ("usage-trello", "usage-jira"):
        write(hidden / "check.py", CHECK_LIMIT)
    if case == "usage-bot-comments":
        write(hidden / "check.py", CHECK_BOT)
    os.chmod(directory, 0o755)


if __name__ == "__main__":
    main()
