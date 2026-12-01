//! Reports of results: markdown, and one self-contained HTML page.

use crate::summary::{Aggregate, Delta, Summary, compare};
use std::fmt::Write;

fn pct(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

fn interval(a: &Aggregate) -> String {
    format!("{}–{}", pct(a.wilson.0), pct(a.wilson.1))
}

fn opt(x: Option<f64>, f: impl Fn(f64) -> String) -> String {
    x.map_or_else(|| "—".into(), f)
}

/// The suite-level row of one result.
fn row(s: &Summary) -> Vec<String> {
    let a = &s.suite;
    vec![
        s.conditions.suite.clone(),
        s.conditions.agent.clone(),
        s.conditions.label.clone(),
        format!("{}/{}", a.passes, a.runs),
        pct(a.rate),
        interval(a),
        opt(a.pass_at_k.map(|(_, p)| p), pct),
        format!("{:.1}", a.mean_s),
        format!("{:.1}", a.median_s),
        format!("{:.1}", a.p90_s),
        format!("{:.1}", a.mean_model_calls),
        opt(a.mean_ttft_ms, |t| format!("{t:.0}")),
        opt(a.cached_share, pct),
        opt(a.tokens_per_pass, |t| format!("{:.1}K", t / 1000.0)),
    ]
}

const HEAD: [&str; 14] = [
    "suite",
    "agent",
    "label",
    "passed",
    "rate",
    "95% CI",
    "pass@k",
    "mean s",
    "median s",
    "p90 s",
    "calls",
    "TTFT ms",
    "cached",
    "tokens/pass",
];

fn markdown_table(head: &[&str], rows: &[Vec<String>]) -> String {
    let mut out = format!("| {} |\n|{}|\n", head.join(" | "), head.iter().map(|_| "---").collect::<Vec<_>>().join("|"));
    for r in rows {
        let _ = writeln!(out, "| {} |", r.join(" | "));
    }
    out
}

fn delta_rows(rows: &[Delta]) -> Vec<Vec<String>> {
    rows.iter()
        .map(|d| {
            vec![
                d.what.clone(),
                format!("{} → {}", pct(d.a.rate), pct(d.b.rate)),
                format!("{:+.0} pp{}", d.rate_pp, if d.rate_differs { " ⚑" } else { "" }),
                format!("{:.1} → {:.1}", d.a.mean_s, d.b.mean_s),
                format!("{:+.0}%{}", d.time_pct, if d.time_differs { " ⚑" } else { "" }),
            ]
        })
        .collect()
}

const DELTA_HEAD: [&str; 5] = ["what", "pass rate", "Δ rate", "mean s", "Δ time"];

/// Markdown: every result's line, the conditions, then each later result against the first of its suite.
pub fn markdown(results: &[Summary]) -> String {
    let mut out = String::from("# Benchmark results\n\n");
    out.push_str(&markdown_table(&HEAD, &results.iter().map(row).collect::<Vec<_>>()));
    out.push_str("\n⚑: beyond the noise (pass rates: non-overlapping 95% Wilson intervals; time: bootstrap interval of the difference excludes zero).\n");
    for (i, b) in results.iter().enumerate() {
        if let Some(a) = results[..i].iter().find(|a| a.conditions.suite == b.conditions.suite) {
            let _ = write!(
                out,
                "\n## {}: {} ({}) against {} ({})\n\n",
                b.conditions.suite, b.conditions.agent, b.conditions.label, a.conditions.agent, a.conditions.label
            );
            out.push_str(&markdown_table(&DELTA_HEAD, &delta_rows(&compare(a, b))));
        }
    }
    out.push_str("\n## Failures\n\n");
    for s in results {
        let f: Vec<String> = s.suite.failures.iter().map(|(k, v)| format!("{k} {v}")).collect();
        let _ = writeln!(
            out,
            "- {} · {} · {}: {}",
            s.conditions.suite,
            s.conditions.agent,
            s.conditions.label,
            if f.is_empty() { "none".into() } else { f.join(", ") }
        );
    }
    out.push_str("\n## Conditions\n\n");
    for s in results {
        let c = &s.conditions;
        let _ = writeln!(
            out,
            "- {} · {} · {}: kleene {}{}, model {} at {} ({}), {} runs per task, concurrency {}, seed {}, machine {}{}",
            c.suite,
            c.agent,
            c.label,
            c.kleene_commit,
            if c.kleene_dirty { " (dirty)" } else { "" },
            c.model,
            c.endpoint,
            c.engine,
            c.runs,
            c.concurrency,
            c.seed,
            c.machine,
            if c.overrides.is_empty() { String::new() } else { format!(", overrides {:?}", c.overrides) }
        );
    }
    out
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn html_table(head: &[&str], rows: &[Vec<String>], bar_col: Option<usize>, rates: &[f64]) -> String {
    let mut out = String::from("<table><thead><tr>");
    for h in head {
        let _ = write!(out, "<th>{}</th>", escape(h));
    }
    out.push_str("</tr></thead><tbody>");
    for (i, r) in rows.iter().enumerate() {
        out.push_str("<tr>");
        for (j, cell) in r.iter().enumerate() {
            if Some(j) == bar_col {
                let w = rates.get(i).copied().unwrap_or(0.0) * 100.0;
                let _ =
                    write!(out, "<td><div class=bar><span style=\"width:{w:.0}%\"></span></div> {}</td>", escape(cell));
            } else {
                let _ = write!(out, "<td>{}</td>", escape(cell));
            }
        }
        out.push_str("</tr>");
    }
    out.push_str("</tbody></table>");
    out
}

/// One self-contained page: the same tables, with bars for pass rates.
pub fn html(results: &[Summary]) -> String {
    let rates: Vec<f64> = results.iter().map(|s| s.suite.rate).collect();
    let mut body = String::from("<h1>Benchmark results</h1>");
    body.push_str(&html_table(&HEAD, &results.iter().map(row).collect::<Vec<_>>(), Some(4), &rates));
    body.push_str("<p class=note>⚑ beyond the noise (non-overlapping 95% Wilson intervals; bootstrap for time).</p>");
    for (i, b) in results.iter().enumerate() {
        if let Some(a) = results[..i].iter().find(|a| a.conditions.suite == b.conditions.suite) {
            let _ = write!(
                body,
                "<h2>{}: {} ({}) against {} ({})</h2>",
                escape(&b.conditions.suite),
                escape(&b.conditions.agent),
                escape(&b.conditions.label),
                escape(&a.conditions.agent),
                escape(&a.conditions.label)
            );
            body.push_str(&html_table(&DELTA_HEAD, &delta_rows(&compare(a, b)), None, &[]));
        }
    }
    body.push_str("<h2>Per task</h2>");
    for s in results {
        let _ = write!(
            body,
            "<h3>{} · {} · {}</h3>",
            escape(&s.conditions.suite),
            escape(&s.conditions.agent),
            escape(&s.conditions.label)
        );
        let rows: Vec<Vec<String>> = s
            .tasks
            .iter()
            .map(|(t, a)| {
                vec![
                    t.clone(),
                    format!("{}/{}", a.passes, a.runs),
                    format!("{:.1}", a.mean_s),
                    format!("{:.1}", a.mean_model_calls),
                ]
            })
            .collect();
        let task_rates: Vec<f64> = s.tasks.values().map(|a| a.rate).collect();
        body.push_str(&html_table(&["task", "passed", "mean s", "calls"], &rows, Some(1), &task_rates));
    }
    format!(
        "<!doctype html><html lang=en><head><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\"><title>kleene benchmarks</title><style>\
:root{{--bg:#fff;--fg:#1d2523;--dim:#6b7876;--accent:#2EC4B6;--line:#e3e8e7}}\
@media (prefers-color-scheme:dark){{:root{{--bg:#151b1a;--fg:#E3ECEA;--dim:#7E8C8A;--line:#2a3331}}}}\
body{{background:var(--bg);color:var(--fg);font:14px/1.45 -apple-system,system-ui,sans-serif;margin:0 auto;max-width:1100px;padding:16px}}\
table{{border-collapse:collapse;width:100%;margin:8px 0 20px;font-variant-numeric:tabular-nums}}th,td{{border-bottom:1px solid var(--line);padding:4px 8px;text-align:left;white-space:nowrap}}\
th{{color:var(--dim);font-weight:600}}.bar{{display:inline-block;width:60px;height:8px;background:var(--line);border-radius:4px;vertical-align:middle}}\
.bar span{{display:block;height:100%;background:var(--accent);border-radius:4px}}.note{{color:var(--dim)}}div.wrap{{overflow-x:auto}}\
</style></head><body><div class=wrap>{body}</div></body></html>"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::record::Conditions;

    #[test]
    fn reports_hold_every_result_and_compare_within_a_suite() {
        let mk = |agent: &str, passes: usize| Summary {
            conditions: Conditions {
                suite: "toy".into(),
                agent: agent.into(),
                label: "l".into(),
                ..Conditions::default()
            },
            suite: Aggregate {
                runs: 9,
                passes,
                rate: passes as f64 / 9.0,
                wilson: crate::stats::wilson(passes, 9),
                mean_s: 5.0,
                ..Aggregate::default()
            },
            ..Summary::default()
        };
        let results = [mk("kleene", 9), mk("opencode:lean", 3)];
        let md = markdown(&results);
        assert!(md.contains("| toy | kleene | l | 9/9 | 100% |"));
        assert!(md.contains("## toy: opencode:lean (l) against kleene (l)"));
        assert!(md.contains("-67 pp ⚑"), "{md}");
        let page = html(&results);
        assert!(
            page.starts_with("<!doctype html>") && page.contains("width:100%") && !page.contains("http"),
            "no external assets"
        );
    }
}
