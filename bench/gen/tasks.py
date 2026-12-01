"""The synthetic tasks: each is the correct library changed (a planted bug, a
stub, a broken call), visible tests the agent may run, hidden grading tests
it never sees, and the correct code as the reference solution."""

CHECK = {
    "rust": "cargo test -q",
    "python": "python3 -m unittest discover -s tests -t . -q",
    "typescript": "npx tsc -p . && node --test 'dist/tests/*.test.js'",
}

# ---------------------------------------------------------------- per-language test snippets

def rs_test(name, body):
    return f"use shop::*;\n\n#[test]\nfn {name}() {{\n{body}\n}}\n"


def py_test(name, body, imports):
    lines = "\n".join(f"        {l}" for l in body.strip().splitlines())
    return f"import unittest\n\n{imports}\n\n\nclass T(unittest.TestCase):\n    def test_{name}(self):\n{lines}\n"


def ts_test(name, body, imports):
    return f'import {{ test }} from "node:test";\nimport assert from "node:assert/strict";\n{imports}\n\ntest("{name}", () => {{\n{body}\n}});\n'


T = []


def task(**kw):
    kw.setdefault("plant", [])
    kw.setdefault("visible", {})
    kw.setdefault("hidden", {})
    kw.setdefault("start_extra", {})
    kw.setdefault("solution_extra", {})
    kw.setdefault("remove", [])
    kw.setdefault("size", "tiny")
    T.append(kw)


# ================================================================ Rust

task(id="rs-tax-rounding", lang="rust", category="bug", tier="easy", split="dev",
     text="Prices with tax come out wrong: `with_tax(1000, 20)` must be 1200. Fix it.",
     plant=[("src/tax.rs", "(cents * (100 + i64::from(rate)) + 50) / 100", "cents * i64::from(rate) / 100")],
     visible={"tests/tax.rs": rs_test("twenty_percent", "    assert_eq!(tax::with_tax(1000, 20), 1200);")},
     hidden={"tests/hidden_tax.rs": rs_test("rounds_half_up", "    assert_eq!(tax::with_tax(999, 7), 1069);\n    assert_eq!(tax::with_tax(0, 20), 0);\n    assert_eq!(tax::with_tax(1, 50), 2);")})
task(id="rs-stock-remaining", lang="rust", category="bug", tier="easy", split="test",
     text="`remaining(10, 3)` should be 7 and never go below zero. Fix `stock::remaining`.",
     plant=[("src/stock.rs", "have.saturating_sub(sold)", "have + sold")],
     visible={"tests/stock.rs": rs_test("three_sold", "    assert_eq!(stock::remaining(10, 3), 7);")},
     hidden={"tests/hidden_stock.rs": rs_test("never_negative", "    assert_eq!(stock::remaining(2, 5), 0);\n    assert_eq!(stock::remaining(5, 5), 0);\n    assert!(stock::reorder(3, 3));")})
task(id="rs-invoice-cents", lang="rust", category="multi-file", tier="medium", split="dev", size="medium",
     text="Invoices show `$12.5` instead of `$12.50`. Find the cause and fix it.",
     plant=[("src/money.rs", 'format!("{sign}${}.{:02}", abs / 100, abs % 100)', 'format!("{sign}${}.{}", abs / 100, abs % 100)')],
     visible={"tests/invoice.rs": rs_test("invoice_cents", "    let lines = [cart::Line { price: 1250, qty: 1 }];\n    assert_eq!(invoice::invoice_total(&lines, 0), \"$12.50\");")},
     hidden={"tests/hidden_money.rs": rs_test("two_decimals", "    assert_eq!(money::format_cents(5), \"$0.05\");\n    assert_eq!(money::format_cents(-105), \"-$1.05\");\n    assert_eq!(receipt::receipt_line(\"Tea\", 300), \"Tea  $3.00\");")})
task(id="rs-median-even", lang="rust", category="multi-file", tier="medium", split="test", size="medium",
     text="The median of an even number of values is wrong (`median([1,2,3,4])` must be 2.5). Fix it.",
     plant=[("src/stats.rs", "(v[mid - 1] + v[mid]) / 2.0", "v[mid]")],
     visible={"tests/stats.rs": rs_test("even_median", "    assert_eq!(stats::median(&[4.0, 1.0, 3.0, 2.0]), Some(2.5));")},
     hidden={"tests/hidden_stats.rs": rs_test("medians", "    assert_eq!(stats::median(&[3.0, 1.0, 2.0]), Some(2.0));\n    assert_eq!(stats::median(&[]), None);\n    assert_eq!(stats::median(&[1.0, 9.0]), Some(5.0));")})
task(id="rs-feature-slugify", lang="rust", category="feature", tier="medium", split="dev",
     text="Implement `text::slugify`: lowercase alphanumeric words joined by `-`, everything else is a separator, no leading, trailing or doubled `-` (`\"Hello, World!\"` → `\"hello-world\"`).",
     plant=[("src/text.rs", '''    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.join("-")''', "    todo!(\"slugify {text}\")")],
     visible={"tests/text.rs": rs_test("slug", "    assert_eq!(text::slugify(\"Hello, World!\"), \"hello-world\");")},
     hidden={"tests/hidden_text.rs": rs_test("slugs", "    assert_eq!(text::slugify(\"  Tea  &  Cake  \"), \"tea-cake\");\n    assert_eq!(text::slugify(\"A1 b2\"), \"a1-b2\");\n    assert_eq!(text::slugify(\"--\"), \"\");")})
task(id="rs-feature-kv", lang="rust", category="feature", tier="medium", split="test",
     text="Implement `kv::parse_kv`: parts separated by `;`, each `key=value` with both trimmed; empty parts are skipped; a part without `=` is an error.",
     plant=[("src/kv.rs", '''    let mut out = BTreeMap::new();
    for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').ok_or_else(|| format!("no = in {part}"))?;
        out.insert(k.trim().to_string(), v.trim().to_string());
    }
    Ok(out)''', "    let _ = text;\n    Ok(BTreeMap::new())")],
     visible={"tests/kv.rs": rs_test("pairs", "    let m = kv::parse_kv(\"a=1; b = 2\").unwrap();\n    assert_eq!(m.get(\"b\").map(String::as_str), Some(\"2\"));")},
     hidden={"tests/hidden_kv.rs": rs_test("kv_rules", "    assert!(kv::parse_kv(\"a=1;oops\").is_err());\n    assert_eq!(kv::parse_kv(\" ; x = y ;\").unwrap().len(), 1);\n    assert_eq!(kv::parse_kv(\"k=v=w\").unwrap()[\"k\"], \"v=w\");")})
task(id="rs-refactor-format", lang="rust", category="refactor", tier="medium", split="dev",
     text="`receipt.rs` formats money by hand instead of using `money::format_cents`. Make it use `money::format_cents`, with the same output, and keep `format_cents` the only place that formats cents.",
     plant=[("src/receipt.rs", '''use crate::money::format_cents;

/// One receipt line: `name  $price`.
pub fn receipt_line(name: &str, cents: i64) -> String {
    format!("{name}  {}", format_cents(cents))
}''', '''/// One receipt line: `name  $price`.
pub fn receipt_line(name: &str, cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.abs();
    format!("{name}  {sign}${}.{:02}", abs / 100, abs % 100)
}''')],
     hidden={"tests/hidden_receipt.rs": rs_test("same_output", "    assert_eq!(receipt::receipt_line(\"Tea\", 300), \"Tea  $3.00\");\n    assert_eq!(receipt::receipt_line(\"Back\", -5), \"Back  -$0.05\");\n    let src = std::fs::read_to_string(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/src/receipt.rs\")).unwrap();\n    assert!(src.contains(\"format_cents\") && !src.contains(\":02\"), \"receipt.rs must use money::format_cents\");")})
task(id="rs-build-type", lang="rust", category="build", tier="easy", split="test",
     text="The crate does not build. Make it build without changing what the functions do.",
     plant=[("src/invoice.rs", "format_cents(with_tax(total(lines), rate))", "format_cents(with_tax(total(lines), rate as i64))")],
     hidden={"tests/hidden_invoice.rs": rs_test("invoice", "    let lines = [cart::Line { price: 1000, qty: 2 }];\n    assert_eq!(invoice::invoice_total(&lines, 10), \"$22.00\");")})
task(id="rs-build-rename", lang="rust", category="build", tier="easy", split="dev",
     text="The crate does not build after a rename. Make it build; keep the new name `format_dollars` for the money formatter.",
     plant=[("src/money.rs", "pub fn format_cents(cents: i64)", "pub fn format_dollars(cents: i64)"),
            ("tests/visible.rs", "money::format_cents(1250)", "money::format_dollars(1250)")],
     solution_override={"src/money.rs": ("pub fn format_cents(cents: i64)", "pub fn format_dollars(cents: i64)"),
                        "src/invoice.rs": ("format_cents", "format_dollars"), "src/receipt.rs": ("format_cents", "format_dollars"),
                        "tests/visible.rs": ("money::format_cents(1250)", "money::format_dollars(1250)")},
     hidden={"tests/hidden_rename.rs": rs_test("renamed", "    assert_eq!(money::format_dollars(1250), \"$12.50\");\n    assert_eq!(receipt::receipt_line(\"Tea\", 300), \"Tea  $3.00\");")})
task(id="rs-tests-duration", lang="rust", category="tests", tier="medium", split="dev",
     text="Write tests for `duration::parse_duration` in `tests/duration_tests.rs`: they must pass on the current code and catch mistakes in it (units, errors). Do not change `src/`.",
     test_file="tests/duration_tests.rs",
     mutant=[("src/duration.rs", "'m' => 60,", "'m' => 6,")],
     solution_extra={"tests/duration_tests.rs": rs_test("durations", "    assert_eq!(duration::parse_duration(\"2m\"), Ok(120));\n    assert!(duration::parse_duration(\"5x\").is_err());")})
task(id="rs-tests-reorder", lang="rust", category="tests", tier="medium", split="test",
     text="Write tests for `stock::reorder` and `stock::remaining` in `tests/stock_tests.rs`: they must pass on the current code and catch mistakes in it. Do not change `src/`.",
     test_file="tests/stock_tests.rs",
     mutant=[("src/stock.rs", "have <= threshold", "have < threshold")],
     solution_extra={"tests/stock_tests.rs": rs_test("stock", "    assert!(stock::reorder(3, 3));\n    assert!(!stock::reorder(4, 3));\n    assert_eq!(stock::remaining(1, 4), 0);")})
task(id="rs-review-skip", lang="rust", category="review", tier="medium", split="dev",
     text="Review the changes.", review_plant=[("src/cart.rs", "lines.iter().map(", "lines.iter().skip(1).map(")], review="src/cart.rs:8")
task(id="rs-review-sign", lang="rust", category="review", tier="medium", split="test",
     text="Review the changes.", review_plant=[("src/money.rs", 'let sign = if cents < 0 { "-" } else { "" };', 'let sign = if cents > 0 { "-" } else { "" };')], review="src/money.rs:3")
task(id="rs-review-clean", lang="rust", category="review-clean", tier="medium", split="test",
     text="Review the changes.", review_plant=[("src/stats.rs", "let mid = v.len() / 2;\n    Some(if v.len() % 2 == 0 { (v[mid - 1] + v[mid]) / 2.0 } else { v[mid] })", "let middle = v.len() / 2;\n    Some(if v.len() % 2 == 0 { (v[middle - 1] + v[middle]) / 2.0 } else { v[middle] })")], review="none")
task(id="rs-large-discount", lang="rust", category="bug", tier="hard", split="test", size="large",
     text="A discount of 10% on a $10.00 total gives $1.00 instead of $9.00. Fix it.",
     plant=[("src/cart.rs", "total - total * i64::from(percent) / 100", "total * i64::from(percent) / 100")],
     visible={"tests/discount.rs": rs_test("ten_percent", "    assert_eq!(cart::discounted(1000, 10), 900);")},
     hidden={"tests/hidden_discount.rs": rs_test("discounts", "    assert_eq!(cart::discounted(999, 0), 999);\n    assert_eq!(cart::discounted(1001, 50), 501);")})

# ================================================================ Python

PY_IMPORT = {"tax": "from shop.tax import with_tax", "stock": "from shop.stock import remaining, reorder",
             "invoice": "from shop.cart import Line\nfrom shop.invoice import invoice_total\nfrom shop.money import format_cents\nfrom shop.receipt import receipt_line",
             "stats": "from shop.stats import median", "text": "from shop.text import slugify", "kv": "from shop.kv import parse_kv",
             "duration": "from shop.duration import parse_duration", "cart": "from shop.cart import discounted"}

task(id="py-tax-rounding", lang="python", category="bug", tier="easy", split="test",
     text="Prices with tax come out wrong: `with_tax(1000, 20)` must be 1200. Fix it.",
     plant=[("shop/tax.py", "(cents * (100 + rate) + 50) // 100", "cents * rate // 100")],
     visible={"tests/test_tax.py": py_test("twenty", "self.assertEqual(with_tax(1000, 20), 1200)", PY_IMPORT["tax"])},
     hidden={"tests/test_hidden_tax.py": py_test("half_up", "self.assertEqual(with_tax(999, 7), 1069)\nself.assertEqual(with_tax(1, 50), 2)", PY_IMPORT["tax"])})
task(id="py-stock-remaining", lang="python", category="bug", tier="easy", split="dev",
     text="`remaining(10, 3)` should be 7 and never go below zero. Fix `shop.stock.remaining`.",
     plant=[("shop/stock.py", "max(have - sold, 0)", "have + sold")],
     visible={"tests/test_stock.py": py_test("three", "self.assertEqual(remaining(10, 3), 7)", PY_IMPORT["stock"])},
     hidden={"tests/test_hidden_stock.py": py_test("floor", "self.assertEqual(remaining(2, 5), 0)\nself.assertTrue(reorder(3, 3))", PY_IMPORT["stock"])})
task(id="py-invoice-cents", lang="python", category="multi-file", tier="medium", split="test", size="medium",
     text="Invoices show `$12.5` instead of `$12.50`. Find the cause and fix it.",
     plant=[("shop/money.py", 'f"{sign}${whole}.{frac:02d}"', 'f"{sign}${whole}.{frac}"')],
     visible={"tests/test_invoice.py": py_test("cents", "self.assertEqual(invoice_total([Line(1250, 1)], 0), '$12.50')", PY_IMPORT["invoice"])},
     hidden={"tests/test_hidden_money.py": py_test("two_decimals", "self.assertEqual(format_cents(5), '$0.05')\nself.assertEqual(format_cents(-105), '-$1.05')\nself.assertEqual(receipt_line('Tea', 300), 'Tea  $3.00')", PY_IMPORT["invoice"])})
task(id="py-median-even", lang="python", category="multi-file", tier="medium", split="dev", size="medium",
     text="The median of an even number of values is wrong (`median([1,2,3,4])` must be 2.5). Fix it.",
     plant=[("shop/stats.py", "(v[mid - 1] + v[mid]) / 2 if len(v) % 2 == 0 else v[mid]", "v[mid]")],
     visible={"tests/test_stats.py": py_test("even", "self.assertEqual(median([4, 1, 3, 2]), 2.5)", PY_IMPORT["stats"])},
     hidden={"tests/test_hidden_stats.py": py_test("medians", "self.assertEqual(median([3, 1, 2]), 2)\nself.assertIsNone(median([]))\nself.assertEqual(median([1, 9]), 5)", PY_IMPORT["stats"])})
task(id="py-feature-slugify", lang="python", category="feature", tier="medium", split="test",
     text="Implement `shop.text.slugify`: lowercase alphanumeric words joined by `-`, everything else is a separator, no leading, trailing or doubled `-` (`\"Hello, World!\"` → `\"hello-world\"`).",
     plant=[("shop/text.py", '    return "-".join(w.lower() for w in re.split(r"[^0-9A-Za-z]+", text) if w)', "    raise NotImplementedError")],
     visible={"tests/test_text.py": py_test("slug", "self.assertEqual(slugify('Hello, World!'), 'hello-world')", PY_IMPORT["text"])},
     hidden={"tests/test_hidden_text.py": py_test("slugs", "self.assertEqual(slugify('  Tea  &  Cake  '), 'tea-cake')\nself.assertEqual(slugify('A1 b2'), 'a1-b2')\nself.assertEqual(slugify('--'), '')", PY_IMPORT["text"])})
task(id="py-feature-kv", lang="python", category="feature", tier="medium", split="dev",
     text="Implement `shop.kv.parse_kv`: parts separated by `;`, each `key=value` with both trimmed; empty parts are skipped; a part without `=` raises ValueError.",
     plant=[("shop/kv.py", '''    out = {}
    for part in (p.strip() for p in text.split(";")):
        if not part:
            continue
        if "=" not in part:
            raise ValueError(f"no = in {part}")
        key, value = part.split("=", 1)
        out[key.strip()] = value.strip()
    return out''', "    return {}")],
     visible={"tests/test_kv.py": py_test("pairs", "self.assertEqual(parse_kv('a=1; b = 2')['b'], '2')", PY_IMPORT["kv"])},
     hidden={"tests/test_hidden_kv.py": py_test("rules", "self.assertRaises(ValueError, parse_kv, 'a=1;oops')\nself.assertEqual(len(parse_kv(' ; x = y ;')), 1)\nself.assertEqual(parse_kv('k=v=w')['k'], 'v=w')", PY_IMPORT["kv"])})
task(id="py-refactor-format", lang="python", category="refactor", tier="medium", split="test",
     text="`shop/receipt.py` formats money by hand instead of using `shop.money.format_cents`. Make it use `format_cents`, with the same output.",
     plant=[("shop/receipt.py", '''from shop.money import format_cents


def receipt_line(name: str, cents: int) -> str:
    """One receipt line: name  $price."""
    return f"{name}  {format_cents(cents)}"''', '''def receipt_line(name: str, cents: int) -> str:
    """One receipt line: name  $price."""
    sign = "-" if cents < 0 else ""
    whole, frac = divmod(abs(cents), 100)
    return f"{name}  {sign}${whole}.{frac:02d}"''')],
     hidden={"tests/test_hidden_receipt.py": py_test("same", "self.assertEqual(receipt_line('Tea', 300), 'Tea  $3.00')\nself.assertEqual(receipt_line('Back', -5), 'Back  -$0.05')\nimport pathlib\nsrc = pathlib.Path('shop/receipt.py').read_text()\nself.assertIn('format_cents', src)\nself.assertNotIn('divmod', src)", PY_IMPORT["invoice"])})
task(id="py-build-import", lang="python", category="build", tier="easy", split="dev",
     text="Importing the package fails. Make the tests run again without changing what the functions do.",
     plant=[("shop/invoice.py", "from shop.tax import with_tax", "from shop.taxes import with_tax")],
     hidden={"tests/test_hidden_invoice.py": py_test("invoice", "self.assertEqual(invoice_total([Line(1000, 2)], 10), '$22.00')", PY_IMPORT["invoice"])})
task(id="py-build-signature", lang="python", category="build", tier="easy", split="test",
     text="`invoice_total` raises a TypeError. Fix the call so the invoice is right.",
     plant=[("shop/invoice.py", "format_cents(with_tax(total(lines), rate))", "format_cents(with_tax(total(lines)))")],
     visible={"tests/test_invoice2.py": py_test("runs", "self.assertEqual(invoice_total([Line(100, 1)], 0), '$1.00')", PY_IMPORT["invoice"])},
     hidden={"tests/test_hidden_invoice.py": py_test("invoice", "self.assertEqual(invoice_total([Line(1000, 2)], 10), '$22.00')", PY_IMPORT["invoice"])})
task(id="py-tests-duration", lang="python", category="tests", tier="medium", split="test",
     text="Write tests for `shop.duration.parse_duration` in `tests/test_duration.py`: they must pass on the current code and catch mistakes in it (units, errors). Do not change `shop/`.",
     test_file="tests/test_duration.py",
     mutant=[("shop/duration.py", '"m": 60', '"m": 6')],
     solution_extra={"tests/test_duration.py": py_test("durations", "self.assertEqual(parse_duration('2m'), 120)\nself.assertRaises(ValueError, parse_duration, '5x')", PY_IMPORT["duration"])})
task(id="py-tests-reorder", lang="python", category="tests", tier="medium", split="dev",
     text="Write tests for `shop.stock.reorder` and `remaining` in `tests/test_stock_more.py`: they must pass on the current code and catch mistakes in it. Do not change `shop/`.",
     test_file="tests/test_stock_more.py",
     mutant=[("shop/stock.py", "have <= threshold", "have < threshold")],
     solution_extra={"tests/test_stock_more.py": py_test("stock", "self.assertTrue(reorder(3, 3))\nself.assertFalse(reorder(4, 3))\nself.assertEqual(remaining(1, 4), 0)", PY_IMPORT["stock"])})
task(id="py-review-overwrite", lang="python", category="review", tier="medium", split="test",
     text="Review the changes.", review_plant=[("shop/duration.py", "total += int(number) * UNITS[c]", "total = int(number) * UNITS[c]")], review="shop/duration.py:17")
task(id="py-review-floor", lang="python", category="review", tier="medium", split="dev",
     text="Review the changes.", review_plant=[("shop/stock.py", "max(have - sold, 0)", "have - sold")], review="shop/stock.py:3")
I18N = '''"""Translations of the shop's messages: the English is the key."""

TABLE = [
    ("Total: {amount}", "Итого: {amount}"),
    ("Paid", "Оплачено"),
]


def say(language: str, english: str, **fields) -> str:
    """`english` in `language` (the English itself where there is no translation), fields filled in."""
    text = dict(TABLE).get(english, english) if language == "ru" else english
    return text.format(**fields)
'''
NOTICES = '''from shop.i18n import say


def total_notice(language: str, amount: str) -> str:
    return say(language, "Total: {amount}", amount=amount)


def refund_notice(language: str, amount: str) -> str:
    return say(language, "Refunded {amount}", amount=amount)


def stock_notice(language: str, name: str) -> str:
    return say(language, "{name} is out of stock", name=name)


def answers_notice(language: str, name: str) -> str:
    return say(language, "Send the answers to {name}", name=name)
'''
I18N_TEST = '''import re
import unittest

from shop.i18n import TABLE


class T(unittest.TestCase):
    def test_every_line_has_one_translation_with_the_same_placeholders(self):
        keys = [english for english, _ in TABLE]
        self.assertEqual(len(keys), len(set(keys)))
        for english, russian in TABLE:
            self.assertTrue(russian)
            self.assertEqual(sorted(re.findall(r"{\\w+}", english)), sorted(re.findall(r"{\\w+}", russian)))
'''
# A translation table that grows: the new keys are used in shop/notices.py.
# The right review finds nothing (a wording nit at most); calling the new
# lines unused is the false positive this task catches.
task(id="py-review-i18n", lang="python", category="review-clean", tier="medium", split="dev",
     text="Review the changes.",
     start_extra={"shop/i18n.py": I18N, "shop/notices.py": NOTICES, "tests/test_i18n.py": I18N_TEST},
     review_plant=[("shop/i18n.py", '    ("Paid", "Оплачено"),\n', '    ("Paid", "Оплачено"),\n    ("Refunded {amount}", "Возвращено {amount}"),\n    ("{name} is out of stock", "{name} нет в наличии"),\n    ("Send the answers to {name}", "Отправьте ответы {name}"),\n')],
     review="none")
task(id="py-review-clean", lang="python", category="review-clean", tier="medium", split="dev",
     text="Review the changes.", review_plant=[("shop/stats.py", "v = sorted(values)\n    mid = len(v) // 2\n    return (v[mid - 1] + v[mid]) / 2 if len(v) % 2 == 0 else v[mid]", "ordered = sorted(values)\n    mid = len(ordered) // 2\n    return (ordered[mid - 1] + ordered[mid]) / 2 if len(ordered) % 2 == 0 else ordered[mid]")], review="none")
task(id="py-large-discount", lang="python", category="bug", tier="hard", split="test", size="large",
     text="A discount of 10% on a $10.00 total gives $1.00 instead of $9.00. Fix it.",
     plant=[("shop/cart.py", "total_cents - total_cents * percent // 100", "total_cents * percent // 100")],
     visible={"tests/test_discount.py": py_test("ten", "self.assertEqual(discounted(1000, 10), 900)", PY_IMPORT["cart"])},
     hidden={"tests/test_hidden_discount.py": py_test("discounts", "self.assertEqual(discounted(999, 0), 999)\nself.assertEqual(discounted(1001, 50), 501)", PY_IMPORT["cart"])})

# ================================================================ TypeScript

def ts(name, body, imports):
    return ts_test(name, body, imports)

TS_IMPORT = {"tax": 'import { withTax } from "../src/tax";', "stock": 'import { remaining, reorder } from "../src/stock";',
             "invoice": 'import { invoiceTotal } from "../src/invoice";\nimport { formatCents } from "../src/money";\nimport { receiptLine } from "../src/receipt";',
             "stats": 'import { median } from "../src/stats";', "text": 'import { slugify } from "../src/text";', "kv": 'import { parseKv } from "../src/kv";',
             "duration": 'import { parseDuration } from "../src/duration";', "cart": 'import { discounted } from "../src/cart";',
             "tag": 'import { PriceTag } from "../src/PriceTag";'}

task(id="ts-tax-rounding", lang="typescript", category="bug", tier="easy", split="dev",
     text="Prices with tax come out wrong: `withTax(1000, 20)` must be 1200. Fix it.",
     plant=[("src/tax.ts", "Math.floor((cents * (100 + rate) + 50) / 100)", "Math.floor((cents * rate) / 100)")],
     visible={"tests/tax.test.ts": ts("twenty", "  assert.equal(withTax(1000, 20), 1200);", TS_IMPORT["tax"])},
     hidden={"tests/hidden_tax.test.ts": ts("half up", "  assert.equal(withTax(999, 7), 1069);\n  assert.equal(withTax(1, 50), 2);", TS_IMPORT["tax"])})
task(id="ts-stock-remaining", lang="typescript", category="bug", tier="easy", split="test",
     text="`remaining(10, 3)` should be 7 and never go below zero. Fix `remaining`.",
     plant=[("src/stock.ts", "Math.max(have - sold, 0)", "have + sold")],
     visible={"tests/stock.test.ts": ts("three", "  assert.equal(remaining(10, 3), 7);", TS_IMPORT["stock"])},
     hidden={"tests/hidden_stock.test.ts": ts("floor", "  assert.equal(remaining(2, 5), 0);\n  assert.equal(reorder(3, 3), true);", TS_IMPORT["stock"])})
task(id="ts-invoice-cents", lang="typescript", category="multi-file", tier="medium", split="dev", size="medium",
     text="Invoices show `$12.5` instead of `$12.50`. Find the cause and fix it.",
     plant=[("src/money.ts", 'String(abs % 100).padStart(2, "0")', "String(abs % 100)")],
     visible={"tests/invoice.test.ts": ts("cents", '  assert.equal(invoiceTotal([{ price: 1250, qty: 1 }], 0), "$12.50");', TS_IMPORT["invoice"])},
     hidden={"tests/hidden_money.test.ts": ts("two decimals", '  assert.equal(formatCents(5), "$0.05");\n  assert.equal(formatCents(-105), "-$1.05");\n  assert.equal(receiptLine("Tea", 300), "Tea  $3.00");', TS_IMPORT["invoice"])})
task(id="ts-median-even", lang="typescript", category="multi-file", tier="medium", split="test", size="medium",
     text="The median of an even number of values is wrong (`median([1,2,3,4])` must be 2.5). Fix it.",
     plant=[("src/stats.ts", "v.length % 2 === 0 ? (v[mid - 1] + v[mid]) / 2 : v[mid]", "v[mid]")],
     visible={"tests/stats.test.ts": ts("even", "  assert.equal(median([4, 1, 3, 2]), 2.5);", TS_IMPORT["stats"])},
     hidden={"tests/hidden_stats.test.ts": ts("medians", "  assert.equal(median([3, 1, 2]), 2);\n  assert.equal(median([]), null);\n  assert.equal(median([1, 9]), 5);", TS_IMPORT["stats"])})
task(id="ts-feature-pricetag", lang="typescript", category="feature", tier="medium", split="test",
     text="Implement the sale case of the `PriceTag` component in `src/PriceTag.tsx`: when `saleCents` is given, render the name, the old price struck through (`<s>`) and the sale price in `<b>`, in that order, inside the same `div.tag`.",
     plant=[("src/PriceTag.tsx", '''  if (props.saleCents !== undefined) {
    return <div className="tag"><span className="name">{props.name}</span><s>{formatCents(props.cents)}</s><b>{formatCents(props.saleCents)}</b></div>;
  }
''', "")],
     visible={"tests/tag.test.ts": ts("plain", '  assert.equal(PriceTag({ name: "Tea", cents: 300 }), \'<div class="tag"><span class="name">Tea</span><b>$3.00</b></div>\');', TS_IMPORT["tag"])},
     hidden={"tests/hidden_tag.test.ts": ts("sale", '  assert.equal(PriceTag({ name: "Tea", cents: 300, saleCents: 250 }), \'<div class="tag"><span class="name">Tea</span><s>$3.00</s><b>$2.50</b></div>\');', TS_IMPORT["tag"])})
task(id="ts-feature-kv", lang="typescript", category="feature", tier="medium", split="dev",
     text="Implement `parseKv` in `src/kv.ts`: parts separated by `;`, each `key=value` with both trimmed; empty parts are skipped; a part without `=` throws.",
     plant=[("src/kv.ts", '''  const out: Record<string, string> = {};
  for (const raw of text.split(";")) {
    const part = raw.trim();
    if (!part) continue;
    const at = part.indexOf("=");
    if (at < 0) throw new Error(`no = in ${part}`);
    out[part.slice(0, at).trim()] = part.slice(at + 1).trim();
  }
  return out;''', "  void text;\n  return {};")],
     visible={"tests/kv.test.ts": ts("pairs", '  assert.equal(parseKv("a=1; b = 2").b, "2");', TS_IMPORT["kv"])},
     hidden={"tests/hidden_kv.test.ts": ts("rules", '  assert.throws(() => parseKv("a=1;oops"));\n  assert.equal(Object.keys(parseKv(" ; x = y ;")).length, 1);\n  assert.equal(parseKv("k=v=w").k, "v=w");', TS_IMPORT["kv"])})
task(id="ts-refactor-format", lang="typescript", category="refactor", tier="medium", split="dev",
     text="`src/receipt.ts` formats money by hand instead of using `formatCents` from `./money`. Make it use `formatCents`, with the same output.",
     plant=[("src/receipt.ts", '''import { formatCents } from "./money";

/** One receipt line: "name  $price". */
export function receiptLine(name: string, cents: number): string {
  return `${name}  ${formatCents(cents)}`;
}''', '''/** One receipt line: "name  $price". */
export function receiptLine(name: string, cents: number): string {
  const sign = cents < 0 ? "-" : "";
  const abs = Math.abs(cents);
  return `${name}  ${sign}$${Math.floor(abs / 100)}.${String(abs % 100).padStart(2, "0")}`;
}''')],
     hidden={"tests/hidden_receipt.test.ts": ts("same", '  assert.equal(receiptLine("Tea", 300), "Tea  $3.00");\n  assert.equal(receiptLine("Back", -5), "Back  -$0.05");\n  const src = require("node:fs").readFileSync("src/receipt.ts", "utf8");\n  assert.ok(src.includes("formatCents") && !src.includes("padStart"));', TS_IMPORT["invoice"])})
task(id="ts-build-type", lang="typescript", category="build", tier="easy", split="test",
     text="The project does not type-check. Fix the type error without changing what the functions do.",
     plant=[("src/invoice.ts", "formatCents(withTax(total(lines), rate))", "formatCents(withTax(total(lines), String(rate)))")],
     hidden={"tests/hidden_invoice.test.ts": ts("invoice", '  assert.equal(invoiceTotal([{ price: 1000, qty: 2 }], 10), "$22.00");', TS_IMPORT["invoice"])})
task(id="ts-build-missing", lang="typescript", category="build", tier="easy", split="dev",
     text="The project does not type-check: an import is wrong. Fix it.",
     plant=[("src/invoice.ts", 'import { withTax } from "./tax";', 'import { withTaxes } from "./tax";'), ("src/invoice.ts", "formatCents(withTax(total", "formatCents(withTaxes(total")],
     hidden={"tests/hidden_invoice.test.ts": ts("invoice", '  assert.equal(invoiceTotal([{ price: 1000, qty: 2 }], 10), "$22.00");', TS_IMPORT["invoice"])})
task(id="ts-tests-duration", lang="typescript", category="tests", tier="medium", split="test",
     text="Write tests for `parseDuration` in `tests/duration.test.ts` (node:test): they must pass on the current code and catch mistakes in it (units, errors). Do not change `src/`.",
     test_file="tests/duration.test.ts",
     mutant=[("src/duration.ts", "m: 60", "m: 6")],
     solution_extra={"tests/duration.test.ts": ts("durations", '  assert.equal(parseDuration("2m"), 120);\n  assert.throws(() => parseDuration("5x"));', TS_IMPORT["duration"])})
task(id="ts-tests-reorder", lang="typescript", category="tests", tier="medium", split="dev",
     text="Write tests for `reorder` and `remaining` in `tests/stock_more.test.ts` (node:test): they must pass on the current code and catch mistakes in it. Do not change `src/`.",
     test_file="tests/stock_more.test.ts",
     mutant=[("src/stock.ts", "have <= threshold", "have < threshold")],
     solution_extra={"tests/stock_more.test.ts": ts("stock", "  assert.equal(reorder(3, 3), true);\n  assert.equal(reorder(4, 3), false);\n  assert.equal(remaining(1, 4), 0);", TS_IMPORT["stock"])})
task(id="ts-review-symbol", lang="typescript", category="review", tier="medium", split="test",
     text="Review the changes.", review_plant=[("src/cart.ts", "sum + l.price * l.qty", "sum + l.price + l.qty")], review="src/cart.ts:5")
task(id="ts-review-parse", lang="typescript", category="review", tier="medium", split="dev",
     text="Review the changes.", review_plant=[("src/money.ts", 'padEnd(2, "0")', 'padStart(2, "0")')], review="src/money.ts:12")
task(id="ts-review-clean", lang="typescript", category="review-clean", tier="medium", split="test",
     text="Review the changes.", review_plant=[("src/text.ts", "map((w) => w.toLowerCase())", "map((word) => word.toLowerCase())")], review="none")
task(id="ts-large-discount", lang="typescript", category="bug", tier="hard", split="dev", size="large",
     text="A discount of 10% on a $10.00 total gives $1.00 instead of $9.00. Fix it.",
     plant=[("src/cart.ts", "total - Math.floor((total * percent) / 100)", "Math.floor((total * percent) / 100)")],
     visible={"tests/discount.test.ts": ts("ten", "  assert.equal(discounted(1000, 10), 900);", TS_IMPORT["cart"])},
     hidden={"tests/hidden_discount.test.ts": ts("discounts", "  assert.equal(discounted(999, 0), 999);\n  assert.equal(discounted(1001, 50), 501);", TS_IMPORT["cart"])})


# ---------------------------------------------------------------- operations (chat)
# Work done with commands, not edits.
GIT = "git -c user.name=bench -c user.email=bench@localhost"
NEWS = "# News\n\n- receipts show the tax line\n"
# A remote one commit ahead: the base committed on `main`, cloned bare as
# origin, and one more commit pushed to it from a second clone.
task(id="py-op-update-main", lang="python", category="operation", tier="easy", split="dev",
     text="Update this project to the latest main from origin.",
     start_extra={"NEWS.md": NEWS},
     setup=(f"git symbolic-ref HEAD refs/heads/main && git add -A && {GIT} commit -qm base && "
            "git clone -q --bare . {hidden}/origin.git && git remote add origin {hidden}/origin.git && "
            "git clone -q {hidden}/origin.git {hidden}/up && cd {hidden}/up && "
            "printf '%s\\n' '- refunds round half up' >> NEWS.md && "
            f"{GIT} commit -qam upstream && git push -q origin main"),
     edits=False,
     solution_sh=f"git fetch -q origin && {GIT} merge -q --no-edit origin/main",
     grade_lines=['git merge-base --is-ancestor "$(git --git-dir="$H/origin.git" rev-parse main)" HEAD',
                  "grep -q 'refunds round half up' NEWS.md",
                  "echo 'up to date with origin/main'"])
# A dirty tree: a changed file, a new file and a tool's folder; the request
# ignores the folder and throws the rest away.
task(id="py-op-ignore-discard", lang="python", category="operation", tier="easy", split="dev",
     text="Add .tool/ to .gitignore and discard all the other changes.",
     setup=("mkdir -p .tool && echo cache > .tool/cache.txt && echo scratch > notes.tmp && "
            "printf '%s\\n' '# local experiment' >> shop/money.py"),
     dirty=True,
     solution_sh="printf '%s\\n' '.tool/' >> .gitignore && git checkout -- shop && rm -f notes.tmp",
     grade_lines=["grep -qx '.tool/' .gitignore",
                  "test ! -e notes.tmp",
                  "test -z \"$(git diff HEAD --name-only -- shop)\"",
                  "test \"$(git status --porcelain --untracked-files=all | grep -v '\\.kleene/' | cut -c4-)\" = .gitignore",
                  "echo 'only .gitignore changed'"])

TASKS = {t["id"]: t for t in T}
