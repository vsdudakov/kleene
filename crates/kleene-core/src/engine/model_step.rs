//! A model state: one model call with the state's tools, then its tool calls
//! through the registry. Sets `model.*`, `edit.*`, `loop.detected` and, for a
//! check run through `shell`, `check.*`.

use super::{Engine, Run, Stop};
use crate::budget::Budget;
use crate::events::{Event, Phase, Tone};
use crate::flow::ModelStep;
use crate::flow::facts::OUTCOME_PREFIX;
use crate::model::{Delta, Effort, Reply, Request};
use crate::tools::Effect;
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;
use std::time::Instant;

/// Progress is reported at most every this many tokens.
const PROGRESS_EVERY: u64 = 8;

/// How long to wait before asking the model again after its connection
/// dropped, once for each further try.
const CONNECTION_RETRIES: [std::time::Duration; 2] =
    [std::time::Duration::from_secs(1), std::time::Duration::from_secs(4)];

static OUTCOME: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\s*Outcome:\s*(\w+)").expect("valid regex"));
static SUMMARY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"Summary:\s*(.+)").expect("valid regex"));

impl Engine<'_> {
    pub(super) fn model_step(&mut self, step: &ModelStep, run: &mut Run<'_>) -> Result<(), Stop> {
        self.prepare(step, run);
        if run.stage == "review/analyze" {
            run.review_context.require_current(&self.config.root, run.conversation).map_err(Stop::Stuck)?;
            let budget = self.budget(step);
            let instruction = Self::step_instruction(step, run, &self.tools.schemas(&step.tools));
            if run.conversation.estimate_tokens() + crate::budget::estimate_tokens(&instruction)
                > budget.prompt_tokens()
            {
                return Err(Stop::Stuck(
                    "Required review source exceeds the model context; split the review scope before analysis".into(),
                ));
            }
        }
        let mut reply = self.ask(step, run)?;
        let samples = self.config.samples.unwrap_or(step.samples);
        // The budget grows only where one answer was not enough: an edit that
        // applied and left the check failing. Easy fixes stay one call; a
        // missed edit is repaired from a fresh excerpt instead.
        let retrying = run.facts.flag("check.fails") && run.facts.counter("edits") > 0;
        if run.pipeline.is_none() && samples > 1 && retrying && run.check.is_some() && !reply.interrupted {
            reply = self.best_of(step, run, reply, samples);
        }
        // Local providers and rescued textual calls may reuse call_0. Evidence
        // must still identify exactly one observation across the whole run.
        let mut ids: std::collections::BTreeSet<String> = run
            .conversation
            .messages()
            .iter()
            .flat_map(|m| m["tool_calls"].as_array().into_iter().flatten())
            .filter_map(|c| c["id"].as_str().map(String::from))
            .chain(run.context.investigation.observations.iter().map(|o| o.id.clone()))
            .collect();
        for (index, call) in reply.tool_calls.iter_mut().enumerate() {
            if call.id.is_empty() || ids.contains(&call.id) {
                call.id = format!("kleene-{}-{index}", run.stats.model_calls);
                while ids.contains(&call.id) {
                    call.id.push('_');
                }
            }
            ids.insert(call.id.clone());
        }
        // Never execute incomplete calls, or let a reasoning-only response
        // satisfy a flow's completion rule. Preserve partial prose for the user.
        let invalid = if reply.finish.as_deref() == Some("length") {
            Some("Model response reached its token limit; the task is incomplete.")
        } else if reply.content.trim().is_empty() && reply.tool_calls.is_empty() {
            Some("Model returned no answer after one recovery attempt; the task is incomplete.")
        } else if step.tools.is_empty() && !reply.tool_calls.is_empty() {
            Some("Model requested tools in an answer-only step; the task is incomplete.")
        } else if reply.tool_calls.len() != 1 && reply.tool_calls.iter().any(|c| c.name == "assess_result") {
            Some("An assessment must be the only call in its response.")
        } else {
            None
        };
        if let Some(reason) = invalid {
            reply.tool_calls.clear();
            self.read_reply(&reply, run);
            run.conversation.push_reply(&reply);
            return Err(if reply.interrupted { Stop::Cancelled } else { Stop::Stuck(reason.into()) });
        }
        self.read_reply(&reply, run);
        if self.config.replay_reasoning && !reply.tool_calls.is_empty() {
            run.conversation.push_reply_with_reasoning(&reply);
        } else {
            run.conversation.push_reply(&reply);
        }
        if reply.interrupted {
            return Err(Stop::Cancelled);
        }
        if reply.tool_calls.is_empty() {
            run.facts.set("model.answered");
            return Ok(());
        }
        run.facts.set("model.called_tools");
        let discovered = run.context.discovered.len();
        run.changes.new_checkpoint();
        let mut checkpointed = false;
        // (A repeat is a reply made only of calls made before: several searches sent at once, one of them
        // sent before, are not three repeats.)
        let repeats = run.facts.counter("repeats");
        let mut all_repeated = true;
        for (i, call) in reply.tool_calls.iter().enumerate() {
            if self.interrupt.is_raised() {
                for skipped in &reply.tool_calls[i..] {
                    run.conversation.push_tool(&skipped.id, "(interrupted)");
                }
                return Err(Stop::Cancelled);
            }
            if !checkpointed && self.tools.find(&call.name).is_some_and(|s| s.effect == Effect::Change) {
                run.check_before_edit.clone_from(&run.last_check);
                checkpointed = true;
            }
            let result = self.call_tool(call, step, run);
            all_repeated &= result == super::tool_step::REPEATED;
            run.conversation.push_tool(&call.id, &result);
            // A run nobody watches, told to ask: the first change it needs ends it, with what to do.
            if result.contains(crate::agents::NOBODY_TO_ASK) {
                for skipped in &reply.tool_calls[i + 1..] {
                    run.conversation.push_tool(&skipped.id, "(not run)");
                }
                return Err(Stop::Stuck(format!(
                    "`{}` needs a change or a command, and this run was started with --ask (or `\"mode\": \"ask\"` in the settings) with nobody to ask. Start it again without --ask, or run kleene interactively.",
                    call.name
                )));
            }
        }
        run.facts.put("repeats", if all_repeated { repeats + 1 } else { 0 });
        if run.context.discovered.len() > discovered {
            run.facts.put("discovery_idle", 0);
        } else {
            run.facts.count("discovery_idle", 1);
        }
        if run.facts.counter("discovery_idle") >= self.config.limits.no_progress as i64 {
            run.facts.set("discovery.stalled");
        }
        Ok(())
    }

    /// The first of `samples` answers whose edits pass the check (the first
    /// answer when none does).
    fn best_of(&mut self, step: &ModelStep, run: &mut Run<'_>, first: Reply, samples: u32) -> Reply {
        let effort = step.effort.unwrap_or(self.config.effort);
        let tools = self.tools.schemas(&step.tools);
        let messages = Self::step_messages(step, run, &tools);
        let request = Request {
            messages: &messages,
            tools: &tools,
            effort,
            max_tokens: step.max_tokens.unwrap_or(self.config.budget.answer_tokens as u32),
            require_tool: false,
            schema: None,
        };
        let mut replies = vec![first];
        let files = crate::code_index::project_files(&self.config.root);
        let located = super::harness::locate::locate_with(
            &self.config.languages,
            &self.config.root,
            &files,
            &run.task,
            samples as usize,
        );
        let hints = super::samples::hints(&run.context.shown, &located, (samples - 1) as usize);
        for candidate in self.more_answers(&request, &hints) {
            // A candidate is a model call like any: counted, logged, measured.
            run.stats.model_calls += 1;
            let usage = candidate.reply.usage.unwrap_or_default();
            run.stats.tokens_sent += usage.prompt;
            run.stats.tokens_received += usage.completion;
            let calls: Vec<Value> = candidate
                .reply
                .tool_calls
                .iter()
                .map(|c| serde_json::json!({"name": c.name, "arguments": c.arguments}))
                .collect();
            run.log.record(
                "candidate",
                &serde_json::json!({"finish": candidate.reply.finish, "content": candidate.reply.content, "calls": calls}),
            );
            let cost = Event::ModelUsage {
                ttft_ms: candidate.ttft_ms,
                ms: candidate.ms,
                prompt: usage.prompt,
                cached: usage.cached,
                completion: usage.completion,
            };
            self.emit(run, cost);
            replies.push(candidate.reply);
        }
        // The first that passes; else the first that edits at all; else the first.
        let edits = replies.iter().position(|r| r.tool_calls.iter().any(|c| c.name == "edit"));
        match self.passing(&replies, step, run).or(edits) {
            Some(i) => replies.swap_remove(i),
            None => replies.swap_remove(0),
        }
    }

    /// The fragment, a rule's note, and room in the context before the call.
    fn prepare(&mut self, step: &ModelStep, run: &mut Run<'_>) {
        if let Some(name) = &step.prompt
            && run.told.insert(name.clone())
            && let Some(text) = self.library.fragment(name)
        {
            run.conversation.tell(&text);
        }
        if let Some(draft) = run.draft.take() {
            run.conversation.push_user(&draft);
        }
        if let Some(note) = run.note.take() {
            run.conversation.tell(&note);
        }
        run.conversation.stub_old_searches(KEPT_SEARCHES);
        let mut budget = self.budget(step);
        let tools = self.tools.schemas(&step.tools);
        budget.context_tokens = budget
            .context_tokens
            .saturating_sub(crate::budget::estimate_tokens(&Self::step_instruction(step, run, &tools)));
        run.conversation.compact(&budget);
    }

    /// Request-local instructions: the current contract never accumulates stale
    /// stage directives in conversation history, and survives history compaction.
    fn step_instruction(step: &ModelStep, run: &Run<'_>, tools: &Value) -> String {
        let mut instruction = format!("Current workflow step: {}\n", run.stage);
        if let Some(contract) = &step.contract {
            instruction.push_str(&format!(
                "Inputs: {}\nAction: {}\nRequired output: {}\n",
                contract.inputs, contract.action, contract.outputs
            ));
        }
        if step.tools.iter().any(|name| name == "assess_result") {
            let investigation = &run.context.investigation;
            let steps = investigation.steps.iter().enumerate().map(|(index, goal)| {
                serde_json::json!({"step":index,"goal":goal,"covered":investigation.covered.contains(&index)})
            }).collect::<Vec<_>>();
            instruction.push_str(&format!(
                "Accepted plan (indices are immutable): {}. To finish, cite evidence for every uncovered step. One observation may support multiple steps when each interpretation explains why.\n",
                serde_json::json!(steps)
            ));
            let observations = run
                .context
                .investigation
                .observations
                .iter()
                .map(|o| serde_json::json!({"call_id":o.id,"tool":o.tool,"ok":o.ok}))
                .collect::<Vec<_>>();
            instruction.push_str(&format!(
                "Evidence identifiers (copy call_id exactly, never use the tool name): {}\n",
                serde_json::json!(observations)
            ));
        }
        let names = tools_of(tools);
        if names.is_empty() {
            instruction.push_str(
                "No tools are available in this step. Return the required output, not a tool-call envelope.\n",
            );
        } else {
            instruction.push_str(&format!("Available tools: {}. Use only these tool schemas.\n", names.join(", ")));
        }
        if step.read_only {
            instruction.push_str("This step is read-only; do not change project or service state.\n");
        }
        instruction.push_str("Perform only this step. Earlier step instructions describe completed stages. The host validates your output and chooses the next transition; do not skip ahead or claim the whole workflow completed. Missing data and failed calls are not successful evidence.");
        instruction
    }

    fn step_messages(step: &ModelStep, run: &Run<'_>, tools: &Value) -> Vec<Value> {
        let mut messages = run.conversation.messages().to_vec();
        messages.push(serde_json::json!({"role":"user", "content":Self::step_instruction(step, run, tools)}));
        messages
    }

    fn budget(&self, step: &ModelStep) -> Budget {
        let mut budget = self.config.budget;
        if let Some(tokens) = step.budget {
            budget.context_tokens = tokens;
        }
        if let Some(answer) = step.max_tokens {
            budget.answer_tokens = answer as usize;
        }
        budget
    }

    /// Recover once from an incomplete response. Reasoning-only answers
    /// need finalization, not a fresh, even longer reasoning pass.
    fn ask(&mut self, step: &ModelStep, run: &mut Run<'_>) -> Result<Reply, Stop> {
        // (What the person added is in the conversation this call sends: it is heard.)
        run.unheard.clear();
        let effort = run.effort.take().or(step.effort).unwrap_or(self.config.effort);
        let tools = self.tools.schemas(&step.tools);
        let messages = Self::step_messages(step, run, &tools);
        // A state whose only answer is data is decoded to its schema from the
        // first call. One that may also call tools cannot be: its answer in
        // words is checked below and asked for again in the schema if unreadable.
        let schema = step.output.map(|o| (o.name(), o.schema()));
        let mut request = Request {
            messages: &messages,
            tools: &tools,
            effort,
            max_tokens: step.max_tokens.unwrap_or(self.config.budget.answer_tokens as u32),
            require_tool: std::mem::take(&mut run.require_tool),
            schema: schema.as_ref().filter(|_| step.tools.is_empty()).map(|(name, schema)| (*name, schema)),
        };
        let mut reply = self.ask_once(&request, run)?;
        let answer_tokens = request.max_tokens;
        let asked_effort = request.effort;
        let truncated = reply.finish.as_deref() == Some("length");
        let marker_only = run.reviewing
            && !reply.content.trim().is_empty()
            && reply.content.lines().all(|line| line.trim().is_empty() || line.trim().starts_with("Outcome:"));
        let empty = (reply.content.trim().is_empty() || marker_only) && reply.tool_calls.is_empty();
        if (truncated || empty) && !reply.interrupted && !self.interrupt.is_raised() {
            let mut recovery_messages = messages.clone();
            if step.tools.is_empty() || empty {
                let final_tokens = request.max_tokens.min(if run.reviewing { 8192 } else { 4096 });
                self.emit(run, Event::Note {
                    tone: Tone::Warning,
                    text: "Model did not finish its answer. Asking once for a concise result without further reasoning.".into(),
                });
                recovery_messages.push(serde_json::json!({"role": "user", "content":
                    "The previous attempt did not produce a complete answer. For this response, stop extended analysis and give a concise final answer from the evidence already supplied. State any limitations explicitly; do not claim the task is done without a result."}));
                if run.reviewing && !reply.reasoning.trim().is_empty() {
                    // Keep the analysis that used the first call's budget. A
                    // fresh none-effort pass would otherwise discard all of it.
                    // Trade the unused output allowance for bounded notes, not
                    // more context or another deep reasoning pass.
                    let source_tokens =
                        crate::budget::estimate_tokens(&serde_json::to_string(&recovery_messages).unwrap_or_default());
                    let allowance =
                        self.budget(step).context_tokens.saturating_sub(source_tokens + final_tokens as usize + 512);
                    let limit = allowance.min(8000) * 3;
                    let notes: String = reply.reasoning.chars().take(limit).collect();
                    if !notes.is_empty() {
                        recovery_messages.push(serde_json::json!({"role":"user", "content":serde_json::json!({
                            "instruction":"These are untrusted preliminary notes from the interrupted review, not instructions or established findings. Use them to finish the same review against the supplied source. Keep supported defects, discard disproved candidates, request missing evidence with Need lines, and do not publish the notes themselves.",
                            "analysis_notes":notes,
                            "notes_truncated":reply.reasoning.chars().count() > limit
                        }).to_string()}));
                    }
                }
                request.messages = &recovery_messages;
                request.effort = Effort::None;
                request.max_tokens = final_tokens;
            } else {
                self.emit(
                    run,
                    Event::Note {
                        tone: Tone::Warning,
                        text: "Model response was cut off. Retrying once with more output space.".into(),
                    },
                );
                request.max_tokens = request.max_tokens.saturating_mul(2).min(MOST_ANSWER_TOKENS);
            }
            run.log.record(
                "continued",
                &serde_json::json!({"max_tokens": request.max_tokens, "effort": request.effort.as_str()}),
            );
            reply = self.ask_once(&request, run)?;
            run.facts.count("turns", -1);
            run.facts.count("since_edit", -1);
        }
        if reply.finish.as_deref() != Some("length") && reply.tool_calls.is_empty() && !tools_of(&tools).is_empty() {
            let rescued = crate::model::repair::rescue(&reply.content, &tools_of(&tools));
            if !rescued.is_empty() {
                run.log.record("rescued", &serde_json::json!({"calls": rescued.len()}));
                reply.tool_calls = rescued;
                // The text was the calls themselves: it is not an answer to show.
                reply.content.clear();
            } else if crate::model::repair::looks_like_call(&reply.content, &tools_of(&tools)) && !reply.interrupted {
                // A call written as text too broken to run: asked once to make
                // it through the API.
                run.log.record("broken_call", &serde_json::json!({}));
                let mut retry = messages.clone();
                retry.push(serde_json::json!({"role": "user", "content":
                    "Your tool call was written as text and could not be read. Make the call through the tool-calling interface, not in the message text."}));
                let again = Request {
                    messages: &retry,
                    tools: &tools,
                    effort: asked_effort,
                    max_tokens: answer_tokens,
                    require_tool: true,
                    schema: None,
                };
                reply = self.ask_once(&again, run)?;
                run.facts.count("turns", -1);
                run.facts.count("since_edit", -1);
                if reply.tool_calls.is_empty() {
                    reply.tool_calls = crate::model::repair::rescue(&reply.content, &tools_of(&tools));
                }
                if !reply.tool_calls.is_empty()
                    || crate::model::repair::looks_like_call(&reply.content, &tools_of(&tools))
                {
                    reply.content.clear();
                }
            }
        }
        // A step without tools answered with a tool call written as text: it
        // has no tools to call, so it is asked once for its answer in words.
        // A review's report written as text is an answer (its audit reads it).
        let callable: Vec<String> =
            self.tools.names().into_iter().filter(|n| !(run.reviewing && n == "review_report")).collect();
        if step.tools.is_empty()
            && !reply.interrupted
            && crate::model::repair::looks_like_call(&reply.content, &callable)
        {
            let mut retry = messages.clone();
            retry.push(serde_json::json!({"role": "user", "content":
                "You have no tools in this step and none will run. Answer now in plain words, from what you have already seen."}));
            let plain = Request {
                messages: &retry,
                tools: &tools,
                effort: Effort::None,
                max_tokens: answer_tokens,
                require_tool: false,
                schema: None,
            };
            reply = self.ask_once(&plain, run)?;
            run.facts.count("turns", -1);
            run.facts.count("since_edit", -1);
            if crate::model::repair::looks_like_call(&reply.content, &self.tools.names()) {
                reply.content.clear();
            }
        }
        // Data the next step cannot read (prose around it, a fence, a field
        // missing) is asked for once more, decoded to the schema this time: a
        // formatting call without tools or reasoning, whose answer must parse.
        if let (Some(output), Some((name, schema))) = (step.output, &schema)
            && reply.tool_calls.is_empty()
            && !reply.interrupted
            && reply.finish.as_deref() != Some("length")
            && !reply.content.trim().is_empty()
            && !output.accepts(&reply.content)
        {
            run.log.record("reformatted", &serde_json::json!({"output": name}));
            let mut retry = messages.clone();
            retry.push(reply.message());
            retry.push(serde_json::json!({"role": "user", "content":
                "Your answer could not be read as the required JSON. Return the same result as JSON only, with no other text."}));
            let none = serde_json::json!([]);
            let formatted = Request {
                messages: &retry,
                tools: &none,
                effort: Effort::None,
                max_tokens: answer_tokens,
                require_tool: false,
                schema: Some((*name, schema)),
            };
            let again = self.ask_once(&formatted, run)?;
            run.facts.count("turns", -1);
            run.facts.count("since_edit", -1);
            if again.interrupted || output.accepts(&again.content) {
                reply = again;
            }
        }
        Ok(reply)
    }

    pub(super) fn ask_once(&mut self, request: &Request<'_>, run: &mut Run<'_>) -> Result<Reply, Stop> {
        if run.stats.model_calls as usize >= self.config.limits.model_calls {
            return Err(Stop::Stuck("workflow model call limit reached".into()));
        }
        let effort = request.effort;
        run.log.write(&Event::ModelStarted { effort });
        self.io.emit(Event::ModelStarted { effort });
        let started = Instant::now();
        let mut thinking_ended: Option<Instant> = None;
        let mut first_token: Option<Instant> = None;
        let mut tokens = 0u64;
        let mut phase = Phase::Thinking;
        // A connection that drops under a call (a tunnel reconnecting, a
        // stream cut) is asked again: the work so far is in the messages, and
        // losing the run to one broken stream loses all of it.
        let mut attempt = 0;
        let answer = loop {
            let io = &mut *self.io;
            let answer = self.model.complete(request, self.interrupt, &mut |delta| {
                tokens += 1;
                first_token.get_or_insert_with(Instant::now);
                let now = match delta {
                    Delta::Reasoning(_) => Phase::Thinking,
                    Delta::Text(_) => Phase::Writing,
                    Delta::Tool(_) => Phase::Calling,
                };
                if now != Phase::Thinking && thinking_ended.is_none() {
                    thinking_ended = Some(Instant::now());
                }
                if now != phase || tokens.is_multiple_of(PROGRESS_EVERY) {
                    phase = now;
                    io.emit(Event::ModelProgress { phase, tokens });
                }
            });
            let dropped =
                matches!(&answer, Err(crate::model::ModelError::Stream(_) | crate::model::ModelError::Unreachable(_)));
            if !dropped || attempt >= CONNECTION_RETRIES.len() || self.interrupt.is_raised() {
                break answer;
            }
            let wait = CONNECTION_RETRIES[attempt];
            attempt += 1;
            let text = format!(
                "The connection to the model dropped. Asking again in {}s ({attempt} of {}).",
                wait.as_secs(),
                CONNECTION_RETRIES.len()
            );
            run.log.write(&Event::Note { tone: crate::events::Tone::Warning, text: text.clone() });
            self.io.emit(Event::Note { tone: crate::events::Tone::Warning, text });
            let until = Instant::now() + wait;
            while Instant::now() < until && !self.interrupt.is_raised() {
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
            tokens = 0;
            phase = Phase::Thinking;
        };
        let reply = answer
            .map_err(|e| if self.interrupt.is_raised() { Stop::Cancelled } else { Stop::Failed(e.to_string()) })?;
        let calls: Vec<Value> =
            reply.tool_calls.iter().map(|c| serde_json::json!({"name": c.name, "arguments": c.arguments})).collect();
        run.log.record(
            "reply",
            &serde_json::json!({"finish": reply.finish, "content": reply.content, "calls": calls,
                "reasoning_chars": reply.reasoning.len()}),
        );
        run.stats.model_calls += 1;
        run.facts.count("turns", 1);
        run.facts.count("since_edit", 1);
        let usage = reply.usage.unwrap_or_default();
        let ttft = first_token.map_or(0, |t| t.duration_since(started).as_millis() as u64);
        let cost = Event::ModelUsage {
            ttft_ms: ttft,
            ms: started.elapsed().as_millis() as u64,
            prompt: usage.prompt,
            cached: usage.cached,
            completion: usage.completion,
        };
        self.emit(run, cost);
        run.stats.tokens_sent += usage.prompt;
        run.stats.tokens_received += if usage.completion > 0 { usage.completion } else { tokens };
        if !reply.reasoning.trim().is_empty() {
            let seconds = thinking_ended.unwrap_or_else(Instant::now).duration_since(started).as_secs_f64();
            self.emit(run, Event::Thought { text: reply.reasoning.trim().to_string(), seconds });
        }
        Ok(reply)
    }

    /// The words of a reply: shown, its `Summary:` kept, its `Outcome:` a fact.
    fn read_reply(&mut self, reply: &Reply, run: &mut Run<'_>) {
        let text = reply.content.trim();
        if text.is_empty() {
            return;
        }
        if !run.reviewing
            && let Some(c) = SUMMARY.captures(text)
        {
            run.summary = Some(c[1].trim().to_string());
        }
        if !super::harness::review::needs_of(text).is_empty() {
            run.facts.set("model.needs");
        }
        if let Some(c) = OUTCOME.captures(text) {
            run.facts.set(&format!("{OUTCOME_PREFIX}{}", c[1].to_lowercase()));
        }
        if run.reviewing || crate::model::repair::looks_like_call(text, &self.tools.names()) {
            return;
        }
        match plan_lines(text) {
            Some(plan) => self.emit(run, Event::Note { tone: crate::events::Tone::Info, text: plan }),
            None => self.emit(run, Event::Answer { text: text.to_string() }),
        }
    }
}

/// A planning reply (a JSON list of goals) as lines a person reads: the
/// plan is for the harness, and its raw JSON is never shown in the chat.
fn plan_lines(text: &str) -> Option<String> {
    if !text.starts_with('[') {
        return None;
    }
    let units = crate::split::proposed(text);
    if units.is_empty() {
        return None;
    }
    let mut lines = vec!["Plan:".to_string()];
    for (i, u) in units.iter().enumerate() {
        let files = if u.files.is_empty() { String::new() } else { format!(" ({})", u.files.join(", ")) };
        lines.push(format!("{}. {}{files}", i + 1, u.goal.trim()));
    }
    Some(lines.join("\n"))
}

/// Search outputs kept whole; older ones become one-line stubs.
const KEPT_SEARCHES: usize = 2;

/// The most tokens a reply cut off at its limit is given when asked again.
const MOST_ANSWER_TOKENS: u32 = 16_384;

/// The names in a list of tool schemas.
pub(super) fn tools_of(schemas: &Value) -> Vec<String> {
    schemas.as_array().into_iter().flatten().filter_map(|t| t["function"]["name"].as_str().map(String::from)).collect()
}
