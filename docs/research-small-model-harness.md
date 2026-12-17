# Techniques that improve coding agents on small open models: ranked, evidence-backed

> Research of 2026-12-01, kept as it was written. "Your" fix path, FSM, AST index, best-of-3 and rollback are those of the workflow engine, which [ADR 0014](adr/0014-no-workflows-the-agent-alone.md) removed: kleene is now one agent in one loop ([architecture](architecture.md)).

**Reading guide.** Most 2026 items are arXiv preprints I read at abstract level, plus a few results tables. Every number below comes from the cited source. "Weak" means the result comes from one source, is self-reported, uses a large model only, or was not ablated. Run-to-run noise matters for your bench too: reruns of one model and harness pair on SWE-bench Verified spread by 2.2–6.0 points, and swapping the harness flips about 13% of tasks, the same rate as rerunning the same harness ([2610.04433](https://arxiv.org/html/2610.04433v1)). With 12 "chat" tasks, 5/12 against 12/12 is a real gap, but changes of 1–2 tasks are not.

## Part 1. What the evidence says about your failure mode ("no_edit")

- **Small models fail by not acting, not by acting wrongly.**
  - Mingbird (2–4B models: gemma4:e2b, qwen3.5:4b): "the dominant failure of the open scaffolds is not a wrong answer but an unattempted or abandoned task". One scaffold never called a tool in 21 of 72 cells. Same model, harness swapped: gemma4:e2b scores 0.821 under Mingbird against 0.271 under the strongest baseline. Over the whole matrix, 0.886 against 0.631, 0.479 and 0.405. https://arxiv.org/abs/2610.02001
  - They also log a residual read loop: the model alternated two loads "from step 196 to the iteration cap without writing a file", because the anti-loop detector keyed on identical call signatures and never saw the alternation. This is your no_edit pattern, and it shows that repetition detection alone does not catch it.
- **Small models see the answer but don't act on it.** In a study of Qwen3 0.6–32B and Gemma 4 on 500 SWE-bench localization tasks, the rate at which a shown answer became an acted-on answer was 0.09 at 1.7B, 0.24 at 4B and 0.40 at 32B. Structural tools added +0.06 to +0.10 function Acc@10 for models up to 14B, but only +0.03 at 32B. The gain came from exposure (showing the gold code), mostly through embedding search. Gemma 4 12B, "which rarely submits", gained nothing. https://arxiv.org/abs/2610.33958
  - Implication: better context gathering won't fix a model that doesn't commit. The harness has to make the decision to edit.
- **A truncated final step leaves the repository untouched.** OpenCode's output cap cut Qwen3.8-27B mid-step in 38 of 447 trials. 32 of the 34 cut on the final step ended with the repository untouched. Cut trials passed 7.9%, against 75.9% for the rest. Claude Code re-prompted the model to continue and lost one trial. https://arxiv.org/html/2610.04433v1
  - Check whether some of your no_edit cases are really truncated or malformed edit calls.
- **Thinking matters at this size.** Turning thinking off cost 11.1 points with mini-SWE-agent on Qwen3.6-35B-A3B (a 3B-active MoE close to yours). https://arxiv.org/html/2610.04433v1
- **Error feedback can make small models repeat themselves.** After seeing a failed call, models of 0.1–1.7B repeated it token for token on 19% of items, against 0% before. A plain "do not repeat" instruction raised success 0.42 → 0.58. Banning the failed strings in the decoder cut repeats (0.31 → 0.08) but left success unchanged (0.42). https://arxiv.org/html/2608.23651v1 (weak: tiny models, toy tasks)
- **Why your best-of-3 gave nothing:** if all three samples stall the same way, there is nothing to select from. Agentless got its sampling gain from diversity in *where to edit*: four location sets × 10 patches gave 96 fixes, against 88 for 40 samples on one greedy location set (GPT-4o). https://arxiv.org/html/2407.01489v2

## Part 2. Technique catalogue

### 1. Make the edit a forced harness state, not a model choice (action budget, then edit-only)

- **What:** after K reads (or once the harness context is assembled), go to an EDIT state. Only edit tools are offered (tool_choice required, or a grammar limited to the edit tool). An action that doesn't edit is refused, and the refusal names the next action.
- **Evidence:**
  - Mingbird's escalation ladder is part of the measured whole-harness gap, but its own ablation of that ladder was not clean (they say so).
  - Mingbird's "finish gate" (refuse a done claim while checks fail, and say the next action): disabling five of six completion checks cost 0.152 (95% CI [+0.064, +0.246], p = 0.014) on gemma4:e2b.
  - Showing the agent its remaining budget lets agents keep improving where plain ReAct plateaus. https://arxiv.org/abs/2511.17006 (weak for code: web-search agents, large models)
  - "Analysis paralysis" is a named failure, and higher overthinking scores go with lower SWE-bench resolution. https://arxiv.org/abs/2502.08235
- **Addresses:** no_edit directly. **Cost:** none, and it saves turns. **Risk:** an early forced edit on a wrong location. Pair it with rollback, which you already have.

### 2. Escalation ladder keyed on progress, not on repeated signatures

- **What:** count turns since the last successful edit. At n1, nudge with the specific next action ("edit X in file F"). At n2, hide the read and search tools. At n3, re-plan from a clean context or hand the task to another state.
- **Evidence:**
  - Mingbird thresholds: corrective hint after 3 failures, nudge at 5 consecutive calls of one tool, tool disable at 8. Their failure transcript shows that keying on identical signatures misses alternating reads, so count "no write since …" instead. https://arxiv.org/abs/2610.02001
  - SWE-smith added warnings after repeated commands, then resampling and a higher temperature, which "effectively reduces" repetition. Not quantified as resolve rate. https://arxiv.org/abs/2504.21798
- **Addresses:** no_edit. **Cost:** none.

### 3. Agentless-style fixed pipeline for "chat" tasks (features, refactors, tests)

- **What:** treat a feature like a fix. (a) Localize the target files from a skeleton (signatures only) plus embedding retrieval. (b) Write a target test first (see item 4). (c) Generate the edit in one shot, with the edit locations given. (d) Validate.
- **Evidence (Agentless, GPT-4o, SWE-bench Lite):**
  - File localization: prompting 78.67%, embedding 70.33%, both 81.67%.
  - Skeleton beats full files for finding related elements: 58.33% at $0.02, against 53.67% at $0.15.
  - Final result 32.00% at $0.70 per issue.
  - https://arxiv.org/html/2407.01489v2
- **Small-model evidence:**
  - Kimi-Dev 72B: 60.4% Verified with an Agentless workflow. The authors argue this pipeline teaches the skills an agent later needs. https://arxiv.org/abs/2509.23045
  - Embedding retrieval carries most of the localization gain for ≤14B models. https://arxiv.org/abs/2610.33958
  - No direct study on small models for *feature* tasks.
- **Addresses:** chat 5/12. Your fix path already works this way; chat tasks probably fall back to the model's own loop. **Cost:** fewer turns than a loop; one retrieval index.

### 4. Generated target test as a check for tasks without a failing check

- **What:** for a feature or refactor, the harness first asks for a test (or, for a refactor, takes the existing suite plus a behaviour snapshot), confirms it fails or that it compiles, and then runs your normal fix loop against it. For test-writing tasks, the check is "the new test runs, and fails on a mutant or on the old code".
- **Evidence:**
  - Agentless patch selection: majority vote 25.67%; plus regression tests 27.00%; plus reproduction tests 32.00% (+6.3 points). Going from one greedy test to up to 40 candidate tests raised fixes from 90 to 96. https://arxiv.org/html/2407.01489v2
  - SWT-bench: generated tests double SWE-agent's precision as a patch filter. https://arxiv.org/abs/2406.12952
  - All of this is with large models.
- **Addresses:** turns chat tasks into your strong fix path. **Cost:** one or two extra model calls plus a test run.

### 5. Diversity at localization or plan level, plus selection by execution or a verifier

- **What:** instead of N samples of the same prompt, sample over different location sets, plans or temperatures, run the check on each, and choose with tests (and a verifier model if there are ties).
- **Evidence:**
  - Agentless, cited above: +2.7 points from location diversity.
  - R2E-Gym (32B): 34.4% pass@1. Execution-based or execution-free verifiers alone saturate around 42–43%; hybrid 51% on Verified. https://arxiv.org/abs/2504.07164
  - DeepSWE (Qwen3-32B): 42.2% pass@1; hybrid best@8 57.9%; best@16 59%. https://huggingface.co/agentica-org/DeepSWE-Preview (self-reported)
  - SWE-Gym: fine-tuned agent plus verifier reaches 32.0% Verified. https://arxiv.org/abs/2412.21139
  - Overthinking paper: several low-reasoning samples, keeping the least-overthinking one, gave about 30% better performance with 43% less compute. https://sky.cs.berkeley.edu/project/agentthink/
- **Addresses:** it only helps once some sample edits, so do items 1–4 first. **Cost:** N× tokens, but cheap on 24 parallel sessions with prefix caching, since latency stays about one sample.

### 6. Continuation on truncation and repair of malformed tool calls

- **What:** if the output was cut or the tool call didn't parse, re-prompt "continue", or repair the arguments and rescue tool calls written as plain text. Don't count it as a turn.
- **Evidence:**
  - 32 of 34 final-step truncations left the repository untouched; Claude Code's resume lost 1. Transplanting the resume prompt alone into OpenCode: 0.585 → 0.634, not significant. https://arxiv.org/html/2610.04433v1
  - Mingbird includes plain-text tool-call rescue (M5) and argument repair (M17).
- **Addresses:** part of no_edit. Measure the share first. **Cost:** none.

### 7. Edit format tuned to the model, with flexible apply

- **What:** search/replace or a "high-level" unified diff, applied with whitespace- and indent-tolerant fuzzy matching, falling back to whole function or whole file for short files.
- **Evidence:**
  - Aider, GPT-4 Turbo, laziness benchmark: search/replace 20% → udiff 61%. Disabling flexible patching gave 9× more edit errors; removing high-level diff prompting gave 30–50% more. https://aider.chat/docs/unified-diffs.html (large model)
  - Diff-XYZ: search/replace is best for large models. For smaller ones, v1 says modified udiff is best; v2 says "limited regardless of format". https://arxiv.org/abs/2510.12487 (mixed)
  - Barakhov: fuzzy patch matching "killed almost all patch-related failures" (exact anchors matched about 80%). https://dev.to/dmitry_barakhov/how-far-can-a-small-coding-model-go-with-a-better-harness-18lb (anecdotal)
  - SWE-agent, GPT-4 Turbo: linting at edit 18.0% against 15.0% without. After one failed edit, eventual success drops from 90.5% to 57.2%. https://arxiv.org/html/2405.15793
- **Action:** A/B on your bench, logging edit-apply failures. **Cost:** low.

### 8. Agent–computer interface hygiene: windowing, summarized search, observation masking

- **Evidence, SWE-agent (GPT-4 Turbo, Lite):**
  - 100-line viewer 18.0%; 30 lines 14.3%; full file 12.7%.
  - Summarized search 18.0%; iterative 12.0%.
  - Last 5 observations 18.0%; full history 15.0%.
  - https://arxiv.org/html/2405.15793
- **Evidence, observation masking:** masking old tool outputs more than halves cost and matches LLM summarization (Qwen3-Coder 480B: 53.8 → 54.8%). Observations are about 84% of each turn's tokens. https://arxiv.org/abs/2508.21433
- **Evidence, harness design study:** rule-based elision before summarization is the most efficient. Predefined tools help models weak at bash. Planning helps accuracy only for weaker models. https://arxiv.org/abs/2609.20804 (abstract only, no numbers)
- **Addresses:** speed, and focus at 3.4B active. **Cost:** saves tokens.

### 9. Plan-then-execute: only as a short, harness-held plan re-injected each turn

- **Evidence:**
  - Llama-3.1-8B: Plan-and-Act 18.0 against ReAct 22.5; small models fail to follow a preset plan. https://arxiv.org/abs/2505.15182
  - Barakhov removed a planner that misclassified about 20% of tasks. (anecdotal)
  - Mingbird re-injects the plan after compression and at the finish gate.
- **Verdict:** keep any plan as a harness-checked to-do list (files to edit). Don't let the model plan freely. Weak or negative evidence for small models.

### 10. Constrained decoding: format only, not reasoning

- **Evidence:**
  - Qwen2.5-7B tool selection 49.5 → 78.1% with constrained generation. Renaming tools to names familiar from pretraining: up to +17%. https://arxiv.org/abs/2510.07248
  - Hard schema cut Qwen2.5-1.5B from 91.5% to 48.0% correct, though both were 100% valid. https://arxiv.org/abs/2605.26128 (single author)
- **Rule:** reason free, constrain late. Use it to force the edit-tool call in item 1, not on the whole turn.

### 11. Escalate to a stronger model on a stall

- **Evidence:** SWE-Protégé, Qwen2.5-Coder-7B: 42.4% Verified with about 4 expert calls per task and about 11% of tokens from the expert. Needs post-training to learn when to ask. https://arxiv.org/abs/2602.22124
- **Untrained variant:** on the ladder's last rung, ask a larger model for "edit locations and approach", then let the small model edit.
- **Cost:** some external tokens. Only fits if a stronger model is allowed.

### 12. Fine-tune the small model on your own harness's trajectories (longer term)

- **Evidence:**
  - SWE-smith: Qwen2.5-Coder-32B on about 5k trajectories gives 40.2% Verified. https://arxiv.org/abs/2504.21798
  - SWE-Gym: up to +19 points absolute. https://arxiv.org/abs/2412.21139
  - DeepSWE: RL only, 23 → 42%.
  - Kimi-Dev: Agentless training as a skill prior, then 5k SFT trajectories give 48.6% agentic.
- **Fit for you:** your FSM produces exactly the needed data (passing trajectories plus check results). Train the model to edit after the context is given. **Cost:** a training pipeline.

### Harness rewrites can also regress

Harness releases can shift quality on their own. One study ran 35 Qwen Code releases on 50 SWE-bench tasks with the model held fixed. https://arxiv.org/abs/2607.03691 (abstract only)

## Part 3. Top 10 to implement next, with expected effect

1. **Hard EDIT state after a read budget.**
   - After the harness context plus at most 3–4 model reads, offer only the edit tool (tool_choice or grammar), with one refusal-and-redirect.
   - Expected: removes most no_edit cases on chat tasks; plausibly +3–5 of 12 chat tasks. Rollback limits the damage from wrong edits.
2. **Progress-keyed ladder:** turns since the last write → nudge with a concrete target → hide reads → clean re-plan. This catches alternating reads that signature detection misses.
3. **Classify and fix no_edit causes:** truncated output, malformed call, prose instead of a call. Add continuation and plain-text tool-call rescue. Cheap; recovers whatever share is truncation.
4. **Chat tasks go through your fix path, using a generated target test.** Write a test (or the refactor's behaviour check) → confirm red or compiles → normal edit and check loop. This is the biggest structural lever for 5/12. Expected to bring chat closer to your bug-fix rate (about 86%).
5. **Agentless localization for tasks with no failing output:** repository skeleton plus embedding retrieval plus your AST index, then name the edit locations in the prompt. This directly feeds item 1.
6. **Replace best-of-3 with diverse best-of-N:** different location sets or plans, N = 4–8 in parallel sessions, chosen by check, then generated tests, then a verifier on ties. Adds about one sample's latency. Evidence (+2.7 to +17 points) is on larger models, and it only pays once items 1–4 make samples edit.
7. **Keep thinking on; tune effort per state.** Low effort for edit and localization, higher for test writing. Evidence: −11.1 points without thinking at 35B-A3B; low-effort samples win on cost.
8. **Edit-format A/B with fuzzy apply and lint-on-edit:** search/replace against whole function, logging apply failures. Low cost; the size of the gain is unknown for your model.
9. **Observation masking plus a short, harness-held plan re-injected each turn:** keeps the prompt small and prefix-cache friendly, and preserves your speed advantage.
10. **Log trajectories now for fine-tuning** (SWE-smith or Kimi-Dev style SFT on passing runs of your FSM), and/or a stronger-model hint on the last rung. Largest proven gains for 7–32B models, but the slowest to deliver.

## Where the evidence is weak

- No controlled study isolates "forced edit after budget" for code. The support is indirect: Mingbird's whole-harness gap and finish-gate ablation, the conversion-rate finding, and the overthinking correlation.
- Most edit-format, test-time-scaling and ACI numbers are from GPT-4-class or 32B models. Plan-versus-ReAct results at 8B are negative.
- I could not get effect sizes from the "Don't Blame…" paper (abstract only).
- I could not find the exact title "Better Harnesses, Smaller Models". The closest match is Barakhov's dev.to post, which has no ablations.
- Mingbird's results are the authors' own, on 2–4B models, on non-coding-only tasks.

For an engineer, the claim is: on small models the harness decides the outcome, and the main thing it must enforce is that the model edits.
