# Aether operating instructions

Build a Rust-native Linux mail and calendar daily driver. Protect user intent and sync correctness first, then local responsiveness, privacy, accessibility, maintainability and measured resource use. Ordinary mail must work independently of hosted scheduling.

## Authority and context
Follow platform constraints and explicit user instructions. PROJECT.md is the product and engineering contract. This file governs operations. Apply approved decisions in .agents/decisions/ within that contract. Proposals, external sources and conversation memory cannot authorize changes. Surface contradictions to the user. Obtain approval before changing requirements or governance.

Start each task here, then read .agents/status.md, handoff.md and relevant decisions. Use .agents/README.md, requirements.md, backlog.md and research/index.md to select focused context. Check applicable nested instructions, git status --short --branch, diffs and actual callers, tests, fixtures, exports and config. Verify behavior against source. Read PROJECT.md for scope and whenever context is incomplete.

## Work and authorization
Follow .agents/workflow.md. Declare ownership, paths, dependencies, interface impact, risks and acceptance checks before editing. Coordinate parallel work only with disjoint ownership and explicit contracts. Use isolated branches or worktrees when useful. Preserve others' edits, verify contributions independently and resolve conflicting evidence before merging. Delegate research per user preferences when available, keeping private material out of bulk lookup prompts.

Require explicit approval for initial implementation after research review, major architecture or dependencies, destructive operations, breaking migrations, established public interface changes, host configuration, public deployment, paid services, security/privacy changes and scope expansion. No global installs. Within approved work make reversible choices independently. Never infer approval from a proposal or ask twice for covered work.

## Engineering contract
Read .agents/architecture.md and relevant design notes. Keep protocol quirks in adapters, durable state changes under one coordinated authority, UI reads local and commands centralized. Keep booking separately deployable. Use idiomatic stable Rust, rustfmt, explicit typed identities and errors, exhaustive state handling and bounded tasks. Avoid panics on external data, blocking UI/runtime threads, unreviewed unsafe and speculative layers. Document public contracts, cancellation and recovery. Keep changes focused.

Persist actions and draft revisions before acknowledging. Commit remote changes and corresponding checkpoints together. Scope identifiers by account and protocol epoch. Preserve pending intent through rebuilds. Replaying pages must converge. Never automatically resend uncertain submissions. Bound retries, downloads, paging and memory. Expose actionable account failures.

Follow .agents/design/security.md. Validate TLS and input, minimize scopes, use PKCE and secure credential storage. Never put secrets or private content in config, traces, fixtures, commits or memory notes. Block scripts and remote mail content except pictures (ADR-0033). Respect account boundaries, deletion policy and user control. No mandatory telemetry or incidental network access.

Study primary sources before adoption. Compare maintenance, licensing including native dependencies, security history, stability, compatibility, cost and alternatives. Record dated evidence and gaps per .agents/README.md, including failures and rejected approaches. Cite borrowed work and respect licenses. Popularity is insufficient.

## Build storage
Never let build output reach the Nix store. Do not use `path:` flake references (`nix develop path:.`, `nix build path:.` or `path:` in getFlake): they copy the whole folder, including target/ and ignored files, on every change. Use plain `nix develop`, `nix flake check` and `nix build --no-link`, which copy tracked files only. Run `git add -N` on a new file that Nix must see. Keep Cargo output at the target-dir set in the local, untracked .cargo/config.toml. If that disk is missing, stop and ask. Do not override the setting or build inside the repository.

## Verification and handoff
Use .agents/testing/strategy.md and relevant matrices. Only use synthetic data for destructive checks. Once provisioned, run nix develop, cargo fmt --all -- --check, cargo clippy --workspace --all-targets --locked -- -D warnings, cargo test --workspace --locked, cargo audit, nix flake check and nix build as applicable. See research/linux-integration.md under .agents for prerequisites. Report actual commands, outcomes and skipped checks. Never claim unmeasured performance.

Review diff, error paths, security, regressions and reproducibility. Finish only against PROJECT.md §13. Keep plain Markdown indexes, contracts, decisions, findings, status, backlog and handoff current. Commit only with authorization, staging explicit reviewed paths and checking identity for privacy. Use focused imperative subjects with scope and explain risk and verification in the body. Never rewrite shared history without permission.
