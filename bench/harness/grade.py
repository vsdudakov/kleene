"""Independent behavioral oracle, copied outside the agent-visible repository."""

import json
import os
from pathlib import Path
import subprocess
import sys

case = json.loads((Path(__file__).parent / "case.json").read_text())
if case["kind"] == "git":

    def git(*args):
        return subprocess.check_output(["git", *args], text=True).strip()

    assert git("log", "-1", "--format=%s") == "Document release"
    assert git("show", "--format=", "--name-only", "HEAD") == "CHANGELOG.md"
elif case.get("mutation") == "translations":
    en = json.loads(Path("frontend/src/i18n/en.json").read_text())
    ru = json.loads(Path("frontend/src/i18n/ru.json").read_text())
    assert set(en) == set(ru)
    assert ru["submit"] and any("\u0400" <= c <= "\u04ff" for c in ru["submit"])
elif case.get("mutation") in ("health", "health-rename"):
    sys.path.insert(0, str(Path("backend").resolve()))
    from orderdesk.api.routes import Routes

    field = "version" if case["mutation"] == "health" else "api_version"
    status, body = Routes(None).dispatch("GET", "/api/health")
    assert status == 200 and body == {"status": "ok", field: "0.1.0"}
elif case["repo"] == "python-react":
    sys.path.insert(0, str(Path("backend").resolve()))
    from orderdesk.domain.models import OrderLine, Product
    from orderdesk.domain.pricing import total_cents

    products = {"custom": Product("custom", "Custom", 137)}
    for quantity in [1, 2, 7, 100]:
        assert total_cents(products, [OrderLine("custom", quantity)]) == 137 * quantity
else:
    subprocess.run(
        case.get("check", "cargo test --workspace --locked"),
        shell=True,
        check=True,
        env={**os.environ, "RUSTC_WRAPPER": ""},
    )
