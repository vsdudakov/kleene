# Benchmark baseline

Previous result artifacts were cleared at the user’s request on 2026-12-03.

The fresh baseline must use the committed release binary, seed 42, one run per scenario and concurrency 1. Scenario validation and fixture tests must pass first. Agent failures remain failures in the baseline; retries are separate measurements.

The current executable catalog contains 40 scenarios across Python/React, Rust, JavaScript, TypeScript, Go, Java, Kotlin and Ruby. Results will be written under `results/baseline/`. No fresh baseline result is available yet.

The attempt of 2026-12-04 (`f840eaf`, 17 runs, 1 passed) is void: the computer was in maintenance sleep on battery, awake thirteen seconds in every nine minutes, and the tunnel dropped under almost every task. Twelve runs were recorded as crashes and at least one interrupted run as a missing edit. Runs lost to the endpoint or to a suspended machine are now started again and, if lost every time, recorded apart from the agent's failures (see `README.md`, "Runs that measure nothing").
