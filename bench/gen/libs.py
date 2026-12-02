"""The correct code of the three synthetic libraries (written for this bench).

Each library is a small shop: money, tax, cart, stock, durations, text,
statistics, key=value parsing, and invoices built from the others. Tasks are
made by changing this correct code (a planted bug, a removed function, a
renamed call), and the hidden tests check it back.
"""

RUST = {
    "Cargo.toml": '[package]\nname = "shop"\nversion = "0.1.0"\nedition = "2021"\n\n[workspace]\n',
    "src/lib.rs": "pub mod cart;\npub mod duration;\npub mod invoice;\npub mod kv;\npub mod money;\npub mod receipt;\npub mod stats;\npub mod stock;\npub mod tax;\npub mod text;\n",
    "src/money.rs": '''/// Cents as dollars: `1250` is `$12.50`, `-105` is `-$1.05`.
pub fn format_cents(cents: i64) -> String {
    let sign = if cents < 0 { "-" } else { "" };
    let abs = cents.abs();
    format!("{sign}${}.{:02}", abs / 100, abs % 100)
}

/// `"12.50"` or `"$12.50"` as cents; `None` for anything else.
pub fn parse_cents(text: &str) -> Option<i64> {
    let text = text.trim().trim_start_matches('$');
    let (whole, frac) = text.split_once('.').unwrap_or((text, "0"));
    if frac.len() > 2 || whole.is_empty() {
        return None;
    }
    let whole: i64 = whole.parse().ok()?;
    let frac: i64 = format!("{frac:0<2}").parse().ok()?;
    Some(whole * 100 + frac)
}
''',
    "src/tax.rs": '''/// A price with `rate` percent tax added, rounded half up to a cent.
pub fn with_tax(cents: i64, rate: u32) -> i64 {
    (cents * (100 + i64::from(rate)) + 50) / 100
}
''',
    "src/cart.rs": '''pub struct Line {
    pub price: i64,
    pub qty: u32,
}

/// The sum of every line's price times its quantity.
pub fn total(lines: &[Line]) -> i64 {
    lines.iter().map(|l| l.price * i64::from(l.qty)).sum()
}

/// Subtract the percentage discount rounded down to whole cents from `total`.
pub fn discounted(total: i64, percent: u32) -> i64 {
    total - total * i64::from(percent) / 100
}
''',
    "src/stock.rs": '''/// Items left after `sold` of `have`; never below zero.
pub fn remaining(have: u32, sold: u32) -> u32 {
    have.saturating_sub(sold)
}

/// Whether to reorder: at or under the threshold.
pub fn reorder(have: u32, threshold: u32) -> bool {
    have <= threshold
}
''',
    "src/duration.rs": '''/// Seconds in a duration such as `1h30m` or `45s`; an error for anything else.
pub fn parse_duration(text: &str) -> Result<u64, String> {
    if text.is_empty() {
        return Err("empty".into());
    }
    let mut total = 0;
    let mut number = String::new();
    for c in text.chars() {
        if c.is_ascii_digit() {
            number.push(c);
            continue;
        }
        let n: u64 = number.parse().map_err(|_| format!("no number before {c}"))?;
        number.clear();
        total += n * match c {
            'h' => 3600,
            'm' => 60,
            's' => 1,
            _ => return Err(format!("unknown unit {c}")),
        };
    }
    if !number.is_empty() {
        return Err("a number without a unit".into());
    }
    Ok(total)
}
''',
    "src/text.rs": '''/// Lowercase words joined by `-`: `"Hello, World!"` is `"hello-world"`.
pub fn slugify(text: &str) -> String {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(str::to_lowercase)
        .collect();
    words.join("-")
}

/// Each word with its first letter capitalised.
pub fn title_case(text: &str) -> String {
    text.split(' ')
        .map(|w| {
            let mut chars = w.chars();
            chars.next().map(|f| f.to_uppercase().chain(chars).collect()).unwrap_or_default()
        })
        .collect::<Vec<String>>()
        .join(" ")
}
''',
    "src/stats.rs": '''/// The mean, or `None` for no values.
pub fn mean(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    Some(values.iter().sum::<f64>() / values.len() as f64)
}

/// The median, or `None` for no values.
pub fn median(values: &[f64]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut v = values.to_vec();
    v.sort_by(f64::total_cmp);
    let mid = v.len() / 2;
    Some(if v.len() % 2 == 0 { (v[mid - 1] + v[mid]) / 2.0 } else { v[mid] })
}
''',
    "src/kv.rs": '''use std::collections::BTreeMap;

/// `"a=1; b = 2"` as pairs, keys and values trimmed; an error on a part without `=`.
pub fn parse_kv(text: &str) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    for part in text.split(';').map(str::trim).filter(|p| !p.is_empty()) {
        let (k, v) = part.split_once('=').ok_or_else(|| format!("no = in {part}"))?;
        out.insert(k.trim().to_string(), v.trim().to_string());
    }
    Ok(out)
}
''',
    "src/invoice.rs": '''use crate::cart::{total, Line};
use crate::money::format_cents;
use crate::tax::with_tax;

/// The invoice's bottom line: the cart's total with tax, as dollars.
pub fn invoice_total(lines: &[Line], rate: u32) -> String {
    format_cents(with_tax(total(lines), rate))
}
''',
    "src/receipt.rs": '''use crate::money::format_cents;

/// One receipt line: `name  $price`.
pub fn receipt_line(name: &str, cents: i64) -> String {
    format!("{name}  {}", format_cents(cents))
}
''',
    "tests/visible.rs": '''use shop::*;

#[test]
fn money_formats() {
    assert_eq!(money::format_cents(1250), "$12.50");
}

#[test]
fn durations_parse() {
    assert_eq!(duration::parse_duration("1h30m"), Ok(5400));
}
''',
}

PYTHON = {
    "pyproject.toml": '[project]\nname = "shop"\nversion = "0.1.0"\n',
    "shop/__init__.py": "",
    "shop/money.py": '''def format_cents(cents: int) -> str:
    """Cents as dollars: 1250 is $12.50, -105 is -$1.05."""
    sign = "-" if cents < 0 else ""
    whole, frac = divmod(abs(cents), 100)
    return f"{sign}${whole}.{frac:02d}"


def parse_cents(text: str):
    """"12.50" or "$12.50" as cents; None for anything else."""
    text = text.strip().lstrip("$")
    whole, _, frac = text.partition(".")
    if not whole.isdigit() or len(frac) > 2 or (frac and not frac.isdigit()):
        return None
    return int(whole) * 100 + int((frac or "0").ljust(2, "0"))
''',
    "shop/tax.py": '''def with_tax(cents: int, rate: int) -> int:
    """A price with rate percent tax added, rounded half up to a cent."""
    return (cents * (100 + rate) + 50) // 100
''',
    "shop/cart.py": '''from dataclasses import dataclass


@dataclass
class Line:
    price: int
    qty: int


def total(lines) -> int:
    """The sum of every line's price times its quantity."""
    return sum(line.price * line.qty for line in lines)


def discounted(total_cents: int, percent: int) -> int:
    """Subtract the percentage discount rounded down to whole cents from total."""
    return total_cents - total_cents * percent // 100
''',
    "shop/stock.py": '''def remaining(have: int, sold: int) -> int:
    """Items left after sold of have; never below zero."""
    return max(have - sold, 0)


def reorder(have: int, threshold: int) -> bool:
    """Whether to reorder: at or under the threshold."""
    return have <= threshold
''',
    "shop/duration.py": '''UNITS = {"h": 3600, "m": 60, "s": 1}


def parse_duration(text: str) -> int:
    """Seconds in a duration such as 1h30m or 45s; ValueError for anything else."""
    if not text:
        raise ValueError("empty")
    total, number = 0, ""
    for c in text:
        if c.isdigit():
            number += c
            continue
        if not number:
            raise ValueError(f"no number before {c}")
        if c not in UNITS:
            raise ValueError(f"unknown unit {c}")
        total += int(number) * UNITS[c]
        number = ""
    if number:
        raise ValueError("a number without a unit")
    return total
''',
    "shop/text.py": '''import re


def slugify(text: str) -> str:
    """Lowercase words joined by -: "Hello, World!" is "hello-world"."""
    return "-".join(w.lower() for w in re.split(r"[^0-9A-Za-z]+", text) if w)


def title_case(text: str) -> str:
    """Each word with its first letter capitalised."""
    return " ".join(w[:1].upper() + w[1:] for w in text.split(" "))
''',
    "shop/stats.py": '''def mean(values):
    """The mean, or None for no values."""
    if not values:
        return None
    return sum(values) / len(values)


def median(values):
    """The median, or None for no values."""
    if not values:
        return None
    v = sorted(values)
    mid = len(v) // 2
    return (v[mid - 1] + v[mid]) / 2 if len(v) % 2 == 0 else v[mid]
''',
    "shop/kv.py": '''def parse_kv(text: str) -> dict:
    """"a=1; b = 2" as pairs, keys and values trimmed; ValueError on a part without =."""
    out = {}
    for part in (p.strip() for p in text.split(";")):
        if not part:
            continue
        if "=" not in part:
            raise ValueError(f"no = in {part}")
        key, value = part.split("=", 1)
        out[key.strip()] = value.strip()
    return out
''',
    "shop/invoice.py": '''from shop.cart import total
from shop.money import format_cents
from shop.tax import with_tax


def invoice_total(lines, rate: int) -> str:
    """The invoice's bottom line: the cart's total with tax, as dollars."""
    return format_cents(with_tax(total(lines), rate))
''',
    "shop/receipt.py": '''from shop.money import format_cents


def receipt_line(name: str, cents: int) -> str:
    """One receipt line: name  $price."""
    return f"{name}  {format_cents(cents)}"
''',
    "tests/__init__.py": "",
    "tests/test_visible.py": '''import unittest

from shop.duration import parse_duration
from shop.money import format_cents


class Visible(unittest.TestCase):
    def test_money_formats(self):
        self.assertEqual(format_cents(1250), "$12.50")

    def test_durations_parse(self):
        self.assertEqual(parse_duration("1h30m"), 5400)


if __name__ == "__main__":
    unittest.main()
''',
}

TYPESCRIPT = {
    "package.json": '{"name": "shop", "private": true, "type": "commonjs"}\n',
    "tsconfig.json": '{"compilerOptions": {"strict": true, "target": "es2022", "module": "commonjs", "outDir": "dist", "rootDir": ".", "types": ["node"], "jsx": "react", "jsxFactory": "h", "jsxFragmentFactory": "Fragment"}, "include": ["src", "tests"]}\n',
    "src/money.ts": '''/** Cents as dollars: 1250 is "$12.50", -105 is "-$1.05". */
export function formatCents(cents: number): string {
  const sign = cents < 0 ? "-" : "";
  const abs = Math.abs(cents);
  return `${sign}$${Math.floor(abs / 100)}.${String(abs % 100).padStart(2, "0")}`;
}

/** "12.50" or "$12.50" as cents; null for anything else. */
export function parseCents(text: string): number | null {
  const m = /^\\$?(\\d+)(?:\\.(\\d{1,2}))?$/.exec(text.trim());
  if (!m) return null;
  return Number(m[1]) * 100 + Number((m[2] ?? "0").padEnd(2, "0"));
}
''',
    "src/tax.ts": '''/** A price with `rate` percent tax added, rounded half up to a cent. */
export function withTax(cents: number, rate: number): number {
  return Math.floor((cents * (100 + rate) + 50) / 100);
}
''',
    "src/cart.ts": '''export interface Line { price: number; qty: number }

/** The sum of every line's price times its quantity. */
export function total(lines: Line[]): number {
  return lines.reduce((sum, l) => sum + l.price * l.qty, 0);
}

/** Subtract the percentage discount rounded down to whole cents from `total`. */
export function discounted(total: number, percent: number): number {
  return total - Math.floor((total * percent) / 100);
}
''',
    "src/stock.ts": '''/** Items left after `sold` of `have`; never below zero. */
export function remaining(have: number, sold: number): number {
  return Math.max(have - sold, 0);
}

/** Whether to reorder: at or under the threshold. */
export function reorder(have: number, threshold: number): boolean {
  return have <= threshold;
}
''',
    "src/duration.ts": '''const UNITS: Record<string, number> = { h: 3600, m: 60, s: 1 };

/** Seconds in a duration such as "1h30m" or "45s"; throws for anything else. */
export function parseDuration(text: string): number {
  if (!text) throw new Error("empty");
  let total = 0;
  let number = "";
  for (const c of text) {
    if (c >= "0" && c <= "9") { number += c; continue; }
    if (!number) throw new Error(`no number before ${c}`);
    if (!(c in UNITS)) throw new Error(`unknown unit ${c}`);
    total += Number(number) * UNITS[c];
    number = "";
  }
  if (number) throw new Error("a number without a unit");
  return total;
}
''',
    "src/text.ts": '''/** Lowercase words joined by "-": "Hello, World!" is "hello-world". */
export function slugify(text: string): string {
  return text.split(/[^0-9A-Za-z]+/).filter(Boolean).map((w) => w.toLowerCase()).join("-");
}

/** Each word with its first letter capitalised. */
export function titleCase(text: string): string {
  return text.split(" ").map((w) => w.slice(0, 1).toUpperCase() + w.slice(1)).join(" ");
}
''',
    "src/stats.ts": '''/** The mean, or null for no values. */
export function mean(values: number[]): number | null {
  if (values.length === 0) return null;
  return values.reduce((a, b) => a + b, 0) / values.length;
}

/** The median, or null for no values. */
export function median(values: number[]): number | null {
  if (values.length === 0) return null;
  const v = [...values].sort((a, b) => a - b);
  const mid = Math.floor(v.length / 2);
  return v.length % 2 === 0 ? (v[mid - 1] + v[mid]) / 2 : v[mid];
}
''',
    "src/kv.ts": '''/** "a=1; b = 2" as pairs, keys and values trimmed; throws on a part without "=". */
export function parseKv(text: string): Record<string, string> {
  const out: Record<string, string> = {};
  for (const raw of text.split(";")) {
    const part = raw.trim();
    if (!part) continue;
    const at = part.indexOf("=");
    if (at < 0) throw new Error(`no = in ${part}`);
    out[part.slice(0, at).trim()] = part.slice(at + 1).trim();
  }
  return out;
}
''',
    "src/invoice.ts": '''import { total, Line } from "./cart";
import { formatCents } from "./money";
import { withTax } from "./tax";

/** The invoice's bottom line: the cart's total with tax, as dollars. */
export function invoiceTotal(lines: Line[], rate: number): string {
  return formatCents(withTax(total(lines), rate));
}
''',
    "src/receipt.ts": '''import { formatCents } from "./money";

/** One receipt line: "name  $price". */
export function receiptLine(name: string, cents: number): string {
  return `${name}  ${formatCents(cents)}`;
}
''',
    "src/jsx.ts": '''/** A tiny JSX runtime: elements render to HTML strings. */
declare global {
  namespace JSX {
    type Element = string;
    interface IntrinsicElements { [tag: string]: Record<string, unknown> }
  }
}
export type Child = string | number | null | undefined | false;
export function h(tag: string | ((props: any) => string), props: Record<string, unknown> | null, ...children: Child[]): string {
  if (typeof tag === "function") return tag({ ...(props ?? {}), children });
  const attrs = Object.entries(props ?? {}).map(([k, v]) => ` ${k === "className" ? "class" : k}="${String(v)}"`).join("");
  const inner = children.filter((c) => c !== null && c !== undefined && c !== false).join("");
  return `<${tag}${attrs}>${inner}</${tag}>`;
}
export function Fragment(props: { children?: Child[] }): string {
  return (props.children ?? []).filter((c) => c !== null && c !== undefined && c !== false).join("");
}
''',
    "src/PriceTag.tsx": '''import { h } from "./jsx";
import { formatCents } from "./money";

/** A product's price tag: its name and its price, struck through when on sale. */
export function PriceTag(props: { name: string; cents: number; saleCents?: number }): string {
  if (props.saleCents !== undefined) {
    return <div className="tag"><span className="name">{props.name}</span><s>{formatCents(props.cents)}</s><b>{formatCents(props.saleCents)}</b></div>;
  }
  return <div className="tag"><span className="name">{props.name}</span><b>{formatCents(props.cents)}</b></div>;
}
''',
    "tests/visible.test.ts": '''import { test } from "node:test";
import assert from "node:assert/strict";
import { formatCents } from "../src/money";
import { parseDuration } from "../src/duration";

test("money formats", () => assert.equal(formatCents(1250), "$12.50"));
test("durations parse", () => assert.equal(parseDuration("1h30m"), 5400));
''',
}

LIBS = {"rust": RUST, "python": PYTHON, "typescript": TYPESCRIPT}
