# 0004: Review drafts are not final reports

Status: superseded by [0014](0014-no-workflows-the-agent-alone.md)
Date: 2026-12-02

## Context

Raw reviews included abandoned hypotheses, self-corrections, and claims whose
helper contracts had not been inspected. A citation alone did not make a claim
true. Another failure spent the entire output allowance on reasoning and then
reported completion with no answer.

## Decision

The ordinary `review` flow keeps analysis drafts private. A separate model step
returns structured findings or exact evidence requests. A finding includes a
path, line, defect, concrete failing scenario, fix, and source excerpt. The
harness validates and renders the accepted report; the raw draft does not become
the public answer or the result used by follow-ups.

Source paths must be contained and lines must exist. The excerpt must match
actual source shown in the diff or the named file's context. Generated prefixes
such as `17 |` are presentation and may be removed; the code still matches exactly,
apart from surrounding whitespace. A citation may point inside its excerpt at
the defective line. Invented code and ambiguous unanchored excerpts are rejected. A finding must
anchor inside its assigned diff. A longer exact excerpt is checked in full
before being shortened around the cited line; shortening cannot hide invented
code.

Evidence fetches and report repair are bounded. Missing evidence or a repeatedly
invalid report ends incomplete, with a reason. An empty accepted report says
"No confirmed findings". The separately typed `review-findings` pipeline retains
its own artifact and verification contract.

Implementation: [review flow](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/flows/developer/review.toml),
[report validation](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/src/engine/harness/review_report.rs),
[regression tests](https://github.com/vsdudakov/kleene/blob/04dec84eb6f36b26f607e835ff2a43b7bdb26e72/crates/kleene-core/tests/flows.rs).

## Consequences

Schema and citation checks are deterministic; the judgment that a defect exists
still belongs to the model. Valid syntax does not establish correctness, and
rejecting a bad report does not mean the review task succeeded. Complex reviews
can still fail to finish after repeated evidence requests. A formatting mismatch
must be tested separately from a missed defect so it is not misdiagnosed as a
model-quality failure.

## Addendum: 2026-12-03 — scope and prompt budgets

When no diff exists, discovery resolves the requested feature using the current
request and available reference context. Only the explicit proposal
`{"changes_only":true}` permits completion without files. An empty or unresolved
code scope stops incomplete, rather than reporting that no changes need review.

Prompt selection does not reduce the assigned review. Splitting considers the
complete input, and any omitted hunks trigger separate file reviews even below
the usual file-count threshold. Both local calls and delegated units cover the
complete file list. A delegated review on a clean checkout reads its assigned
files directly, without rediscovering the feature. Incomplete file responses,
missing evidence, missing child results or unsuccessful children prevent a
successful parent report.

These contracts are tested with scripted models, including a Russian review,
a question about its empty report, and a request to review the related code
again. They do not establish review accuracy for a particular model.
