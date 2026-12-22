# Task loop

Read operations, status, handoff and applicable ADRs. Inspect tree and relevant context. Claim paths and interfaces. Define dependencies, risk and acceptance. Research uncertainties and index evidence. Propose the smallest coherent approach and check approval scope. Implement only authorized work. Run relevant checks, inspect diff and review failure, security and maintenance implications. Update records, commit verified work only if authorized, record remaining risk and hand off. Reorder ready work by correctness, user value and dependency risk.

## Parallel agents

Approved 2026-12-22 ([ADR-0006](decisions/ADR-0006-lock-follow-ups.md)). Give each agent a named task. Before editing, read the claims under the [handoff](handoff.md) title and add `Claimed • agent • task • paths • start time`. Do not edit paths another agent has claimed. Shared indexes (status, handoff, logs, findings and research indexes) may be appended to, never rewritten. When paths overlap, use a separate worktree and branch. Mark a running benchmark in the claim, and do not compile or run tests on this host while one runs. Remove the claim on commit or handoff.
