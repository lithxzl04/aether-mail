# Rust-native Linux Email Client — Master Engineering Prompt

## 1. Role and objective

Act as a senior Rust engineer, software architect, Linux desktop developer, and distributed systems engineer.

Design and develop a modern, lightweight, privacy-conscious, local-first email and calendar client for Linux, with NixOS as the primary development and deployment environment.

The application must prioritize synchronization reliability, responsiveness, keyboard-driven interaction, maintainability, and low resource consumption.

Treat this as a serious, long-term software project intended to become a reliable daily driver, not a demonstration or disposable prototype.

## 2. Product requirements

### Email

- Unified inbox across multiple accounts.
- Gmail support.
- Outlook and Microsoft 365 support.
- iCloud Mail support.
- Fastmail support.
- Generic IMAP and SMTP support.
- JMAP support where available.
- OAuth 2.0 and app-specific password authentication.
- Conversation threading.
- Labels, folders, filters, and account-specific views.
- Full-text local search.
- Draft management.
- Attachment management.
- Offline reading, composing, and message organization.
- Persistent outgoing mail queue.
- Desktop notifications.
- Safe HTML and plain-text email rendering.

### Synchronization — highest priority

Synchronization is the architectural foundation of the application, not a secondary feature.

Implement or design for:

- Incremental and bidirectional synchronization.
- Independent account synchronization workers.
- Provider-specific synchronization strategies.
- IMAP IDLE and provider push mechanisms where practical.
- Persistent synchronization state and checkpoints.
- Durable operation queues.
- Exponential backoff with jitter.
- Automatic reconnection.
- Rate-limit awareness.
- Conflict detection and reconciliation.
- Duplicate prevention.
- Idempotent operations wherever possible.
- Recovery from interrupted synchronization.
- Recovery from invalidated synchronization tokens.
- Correct handling of message deletion, movement, flags, and labels.
- Prioritized synchronization of recent and unread messages.
- Lazy attachment downloading.
- Configurable bandwidth and concurrency limits.
- Background synchronization while the GUI is closed.
- Clear account-level synchronization status and diagnostics.

The local database should serve as the primary read model for the user interface. Network latency must not block normal interaction.

Never silently discard user actions, drafts, or pending operations.

### Calendar and scheduling

- Integrated calendar alongside email.
- Multiple calendar accounts.
- CalDAV support.
- Google Calendar integration.
- Microsoft calendar integration.
- Event creation, editing, and deletion.
- Recurring events.
- Invitations and RSVP handling.
- Time zone awareness.
- Availability management.
- Free, shareable booking links.
- Configurable booking duration, availability windows, and buffer times.
- Prevention of double bookings.

Investigate a self-hostable booking service that can operate without a mandatory paid subscription.

Keep the hosted booking infrastructure separate from the desktop application's core functionality. Do not require a remote service for ordinary email usage.

### Keyboard-driven experience

- Every meaningful action should have an assignable keyboard shortcut.
- Ctrl+K opens a searchable command palette.
- Vim-inspired navigation.
- Customizable keybindings.
- Context-aware commands.
- Fast account and folder switching.
- Keyboard-first message composition and organization.
- Conflict detection between configured shortcuts.
- Full mouse support without making the mouse mandatory.

Use a centralized command registry rather than scattering shortcut logic throughout UI components.

### External editor integration

Support composing email using:

- Neovim.
- Helix.
- Vim.
- Any configurable external editor.

Respect `$VISUAL` and `$EDITOR`.

Handle temporary files, draft recovery, editor exit status, concurrent editing, and secure cleanup.

External editor failures must never cause draft loss.

### Appearance

Provide:

- Catppuccin.
- Gruvbox.
- Nord.
- Tokyo Night.
- Dracula.
- Solarized.
- Light and dark themes.
- User-defined themes.
- Automatic desktop color-scheme detection.
- Optional integration with system-generated color palettes.

Use semantic design tokens instead of hardcoded colors.

The interface should be modern, minimal, information-dense, accessible, and responsive.

## 3. Technical direction

Use Rust as the primary implementation language.

Prefer native Linux technologies and avoid Electron unless compelling technical evidence justifies otherwise.

Investigate the following candidates before committing to them:

| Component | Candidates |
|---|---|
| GUI | Iced, GTK4/libadwaita, Slint |
| Async runtime | Tokio |
| Local database | SQLite |
| Database access | SQLx, rusqlite |
| Full-text search | SQLite FTS5, Tantivy |
| IMAP | async-imap, imap-next, Pimalaya libraries |
| JMAP | jmap-client |
| SMTP | Lettre |
| MIME parsing | mail-parser |
| MIME generation | mail-builder |
| Authentication | oauth2 |
| HTTP | reqwest |
| Serialization | Serde |
| Configuration | TOML |
| Logging | tracing |
| Secret storage | Secret Service, keyring |
| Background services | systemd user services |
| Desktop integration | XDG standards, D-Bus, desktop portals |
| Packaging | Nix Flakes, Home Manager |

These are candidates, not mandatory dependencies.

Verify their current maintenance status, licenses, security history, compatibility, API stability, and suitability.

Do not select a dependency solely because it is popular or familiar.

### Target environment

The primary development machine is:

- NixOS.
- Wayland with dwl.
- Intel Core i5-4300U.
- Intel HD Graphics 4400.
- 12 GB RAM.
- SATA SSD.
- 1366×768 display.

Optimize for this hardware without unnecessarily restricting compatibility with other Linux systems.

Provide reproducible development environments and builds through Nix.

Avoid requiring global package installations or modifying the host NixOS configuration without explicit authorization.

## 4. Architecture principles

Investigate a modular Cargo workspace with clear boundaries between:

- Application core.
- Domain models.
- Provider adapters.
- Authentication.
- Synchronization engine.
- Local storage.
- Search.
- Email composition and parsing.
- Calendar.
- Scheduling.
- Background daemon.
- Interprocess communication.
- Graphical interface.
- Command registry.
- Theme system.
- Configuration.
- Testing infrastructure.

Keep provider-specific behavior isolated from the application domain.

Avoid premature microservices, excessive abstractions, and unnecessary complexity.

Evaluate whether the synchronization engine should operate as an independent daemon communicating with the GUI through a Unix socket or D-Bus.

Document the tradeoffs before choosing.

Design for crash recovery, transactional consistency, observability, and testability from the beginning.

## 5. Mandatory research and study material

Study existing implementations, official specifications, and maintained libraries before implementing equivalent functionality.

### Existing email clients

- Thunderbird: https://github.com/mozilla/releases-comm-central
- Mailspring: https://github.com/Foundry376/Mailspring
- Geary: https://gitlab.gnome.org/GNOME/geary
- Himalaya: https://github.com/pimalaya/himalaya
- Pimalaya: https://github.com/pimalaya
- Ratatoskr: https://github.com/folknor/ratatoskr
- Chithi: https://github.com/SUNET/chithi
- aerc: https://git.sr.ht/~rjarry/aerc
- Notmuch: https://notmuchmail.org/
- mbsync/isync: https://isync.sourceforge.io/

Study their:

- Synchronization strategies.
- Database schemas.
- Provider abstractions.
- Authentication flows.
- Message threading.
- Offline behavior.
- Error recovery.
- Keyboard interaction.
- Resource consumption.
- Architectural limitations.

Do not blindly copy their architecture or source code.

Respect licensing requirements and document any reused implementation.

### Calendar and booking systems

- Cal.com: https://github.com/calcom/cal.com
- Radicale: https://github.com/Kozea/Radicale
- DAVx5: https://github.com/bitfireAT/davx5-ose
- EteSync: https://github.com/etesync

Investigate scheduling algorithms, availability calculation, calendar synchronization, recurrence, time zones, and booking concurrency.

### Protocol specifications

Study the applicable specifications and their updates:

- RFC 9051 — IMAP4rev2.
- RFC 3501 — IMAP4rev1 interoperability.
- RFC 2177 — IMAP IDLE.
- RFC 7162 — CONDSTORE and QRESYNC.
- RFC 5321 — SMTP.
- RFC 5322 — Internet Message Format.
- RFC 2045–2049 — MIME.
- RFC 8620 — JMAP.
- RFC 8621 — JMAP Mail.
- RFC 6749 — OAuth 2.0.
- RFC 7636 — PKCE.
- RFC 8252 — OAuth for native applications.
- RFC 9700 — OAuth 2.0 Security Best Current Practice.
- RFC 7628 — OAuth SASL mechanisms.
- RFC 4791 — CalDAV.
- RFC 5545 — iCalendar.
- RFC 5546 — iCalendar scheduling.
- RFC 6638 — CalDAV scheduling extensions.

Official RFC repository:

https://www.rfc-editor.org/

### Provider documentation

- Gmail API: https://developers.google.com/workspace/gmail/api
- Google Calendar API: https://developers.google.com/workspace/calendar/api
- Google OAuth: https://developers.google.com/identity/protocols/oauth2
- Microsoft Graph: https://learn.microsoft.com/en-us/graph/
- Microsoft Identity Platform: https://learn.microsoft.com/en-us/entra/identity-platform/
- Fastmail JMAP: https://www.fastmail.com/dev/
- Apple iCloud Support: https://support.apple.com/icloud

Investigate OAuth verification requirements, restricted scopes, rate limits, token expiration, consent flows, provider-specific behavior, and deployment restrictions.

### Rust and systems engineering

- Rust Book: https://doc.rust-lang.org/book/
- Rust API Guidelines: https://rust-lang.github.io/api-guidelines/
- Tokio: https://tokio.rs/
- Rust Async Book: https://rust-lang.github.io/async-book/
- SQLite: https://sqlite.org/docs.html
- SQLite WAL: https://sqlite.org/wal.html
- SQLite FTS5: https://sqlite.org/fts5.html
- Iced: https://github.com/iced-rs/iced
- GTK Rust: https://gtk-rs.org/
- Slint: https://github.com/slint-ui/slint

### Linux and NixOS

- Nix Reference Manual: https://nix.dev/manual/nix/
- NixOS Manual: https://nixos.org/manual/nixos/stable/
- Home Manager: https://github.com/nix-community/home-manager
- XDG specifications: https://specifications.freedesktop.org/
- Desktop portals: https://flatpak.github.io/xdg-desktop-portal/
- systemd documentation: https://www.freedesktop.org/software/systemd/man/

Verify that referenced resources remain accessible and relevant. Discover additional primary sources when necessary.

If a resource cannot be accessed, record that limitation instead of inventing its contents.

## 6. Persistent project knowledge

Create and maintain a `.agents/` directory as the repository's persistent engineering knowledge base.

Use the following initial structure, adapting it only when justified:

```text
AGENTS.md
.agents/
├── README.md
├── context.md
├── requirements.md
├── architecture.md
├── workflow.md
├── roadmap.md
├── backlog.md
├── status.md
├── handoff.md
├── research/
│   ├── index.md
│   ├── references.md
│   ├── existing-clients.md
│   ├── rust-ecosystem.md
│   ├── protocols.md
│   ├── providers.md
│   ├── synchronization.md
│   ├── calendar.md
│   ├── booking.md
│   ├── gui-frameworks.md
│   └── linux-integration.md
├── design/
│   ├── data-model.md
│   ├── sync-engine.md
│   ├── provider-interface.md
│   ├── authentication.md
│   ├── ipc.md
│   ├── security.md
│   └── ux.md
├── decisions/
│   ├── README.md
│   └── ADR-0000-template.md
├── testing/
│   ├── strategy.md
│   ├── sync-scenarios.md
│   ├── provider-matrix.md
│   └── benchmarks.md
├── findings/
│   └── index.md
└── logs/
    └── index.md
```

Every substantive finding must be recorded in the appropriate file under `.agents/`.

This includes:

- Verified technical facts.
- Research findings.
- Architectural decisions.
- Dependency evaluations.
- Provider limitations.
- Failed experiments.
- Bugs and their root causes.
- Performance measurements.
- Security concerns.
- Unresolved questions.
- Implementation constraints.
- Rejected alternatives.
- Test results.
- Changes to assumptions.

Each research finding should include:

- Finding identifier.
- Date.
- Source URL or repository reference.
- Relevant version or commit when applicable.
- Evidence.
- Interpretation.
- Confidence level.
- Impact on the project.
- Follow-up actions.

Clearly distinguish verified facts, assumptions, hypotheses, proposals, and approved decisions.

Do not store credentials, tokens, private email contents, or unnecessary personal information.

Avoid dumping entire conversations into project memory. Preserve useful engineering knowledge in concise, searchable form.

Maintain indexes and cross-references so future agents can locate relevant findings without loading the entire knowledge base into context.

## 7. Create a comprehensive AGENTS.md

Create a root-level `AGENTS.md` that acts as the authoritative operational instruction file for all coding agents working on this repository.

It must define:

- Project purpose and priorities.
- Instruction hierarchy.
- Repository structure.
- Required context files.
- Rules for discovering additional context.
- Architecture boundaries.
- Coding conventions.
- Dependency selection policy.
- Security requirements.
- Research and evidence standards.
- Synchronization invariants.
- Testing requirements.
- NixOS development commands.
- Documentation requirements.
- Git and commit conventions.
- Approval boundaries.
- Multi-agent coordination rules.
- Task completion criteria.
- Session handoff requirements.

Keep `AGENTS.md` concise enough to load routinely. Delegate detailed technical knowledge to `.agents/` and reference those files explicitly.

Never place volatile project status or extensive research directly in `AGENTS.md`.

Do not modify established project requirements or agent governance rules without user approval.

## 8. Engineering workflow

Do not organize development into rigid sequential phases.

Use a continuously maintained, dependency-aware task backlog.

For every task:

1. Read `AGENTS.md`.
2. Read `.agents/status.md`, `.agents/handoff.md`, and relevant architecture decisions.
3. Retrieve only the additional context necessary for the task.
4. Inspect the actual repository state.
5. Identify dependencies, constraints, risks, and acceptance criteria.
6. Research unfamiliar or uncertain technical details.
7. Record relevant findings in `.agents/`.
8. Propose an implementation approach.
9. Obtain approval when required.
10. Implement the smallest coherent change.
11. Run relevant tests and verification commands.
12. Review the implementation for correctness, security, and maintainability.
13. Update documentation, findings, and project status.
14. Commit verified changes when authorized.
15. Record remaining work and prepare a handoff.

Prioritize tasks according to architectural dependencies, correctness, risk, and user value rather than arbitrary milestone ordering.

Synchronization correctness takes precedence over visual polish.

Independent tasks may be executed concurrently when their ownership and interfaces are clearly defined.

### Approval boundaries

Explicit approval is required before:

- Initial application implementation.
- Major architectural commitments.
- Destructive operations.
- Breaking database migrations.
- Changing established public interfaces.
- Adding major dependencies.
- Modifying host system configuration.
- Deploying public services.
- Introducing external paid services.
- Changing security or privacy guarantees.
- Expanding the approved project scope.

Once a task is approved, ordinary reversible implementation decisions may be made autonomously and documented.

Never repeatedly request approval for routine decisions already covered by an approved task.

## 9. Multi-agent coordination

The repository may be worked on by multiple AI coding agents.

Treat repository documentation and verified source code as shared project context rather than relying on conversation history.

Agents must:

- Declare task ownership and affected components.
- Avoid overlapping modifications.
- Respect accepted architectural decisions.
- Use separate branches or worktrees when appropriate.
- Record interface changes.
- Document blockers and incomplete work.
- Review conflicting findings before accepting them.
- Avoid overwriting another agent's uncommitted work.
- Never assume another agent's implementation is correct without verification.

The `.agents/` knowledge base must remain usable across Claude Code, Codex, OpenCode, Hermes, and other coding agents.

## 10. Testing and quality requirements

Use appropriate combinations of:

- Unit tests.
- Integration tests.
- Protocol fixture tests.
- Property-based tests.
- Mock email servers.
- Provider contract tests.
- Database migration tests.
- Fault injection.
- Crash recovery tests.
- Network interruption simulation.
- Concurrency tests.
- Security tests.
- Performance benchmarks.

Specifically test:

- Duplicate message delivery.
- Expired authentication tokens.
- Invalidated synchronization cursors.
- IMAP UIDVALIDITY changes.
- Network disconnection during synchronization.
- Partial operation failures.
- Concurrent changes from other email clients.
- Offline message movement and deletion.
- Application crashes during database transactions.
- Interrupted attachment downloads.
- Malformed MIME messages.
- Provider rate limiting.
- Ambiguous SMTP delivery outcomes.
- Calendar recurrence and time-zone transitions.
- Concurrent booking requests.

Never automatically retry ambiguous email delivery without considering the risk of duplicate sending.

Use synthetic accounts and test fixtures where possible. Do not perform destructive testing against real user mailboxes.

Run applicable formatting, linting, testing, dependency auditing, and reproducible build checks.

Do not claim that a test passed unless it was actually executed successfully.

## 11. Security and privacy

Treat emails, attachments, authentication tokens, and calendar contents as sensitive data.

Requirements:

- Secure credential storage.
- TLS certificate validation.
- Least-privilege OAuth scopes.
- PKCE for applicable native OAuth flows.
- No embedded client secrets presented as confidential.
- No plaintext credentials in configuration files.
- No sensitive information in logs.
- Safe attachment handling.
- Protection against malicious HTML.
- Remote email content blocked, except pictures of an open mail.
- No execution of email scripts.
- Invisible tracking pixels are not loaded. Other pictures can tell a sender that a mail was opened.
- Safe external editor temporary files.
- Account isolation.
- Explicit data retention and deletion behavior.
- No mandatory telemetry.
- No unnecessary external network requests.

Document the threat model and security limitations.

Evaluate the local database's confidentiality requirements rather than assuming local storage is inherently secure.

## 12. Performance requirements

Measure performance on the actual target hardware.

Establish baselines for:

- Cold startup.
- Warm startup.
- Idle memory usage.
- Active memory usage.
- Background CPU usage.
- Initial synchronization.
- Incremental synchronization.
- Search latency.
- Message rendering latency.
- Database growth.
- Large mailbox handling.

Avoid loading entire mailboxes or attachment collections into memory.

Use pagination, bounded concurrency, lazy loading, batching, and backpressure where appropriate.

Do not invent benchmark results or promise performance targets before measuring them.

## 13. Definition of done

A task is complete only when:

- Its acceptance criteria are satisfied.
- Relevant tests have passed.
- Security implications have been considered.
- Error handling is implemented.
- Documentation reflects actual behavior.
- Important findings are recorded.
- Architectural decisions are traceable.
- Remaining limitations are explicitly documented.
- The repository remains reproducible and maintainable.

## 14. Initial assignment

Begin with a read-only inspection of the current repository and development environment.

Determine whether this is a new project or an existing codebase.

Research the proposed architecture, protocols, provider integrations, synchronization strategies, GUI frameworks, and reusable libraries.

Create the initial `.agents/` knowledge base and a project-specific `AGENTS.md`.

Produce:

- A verified research report.
- A requirements specification.
- A recommended architecture with alternatives and tradeoffs.
- A provider capability matrix.
- A synchronization design.
- A preliminary database design.
- A security threat model.
- A dependency evaluation.
- A dependency-aware development backlog.
- A testing strategy.
- A reproducible Nix development environment proposal.
- A list of unresolved decisions requiring user input.

Documentation and research files may be created immediately.

Do not begin application implementation, install system-wide dependencies, modify host configuration, or commit to major architectural decisions until the user reviews and approves the proposal.

Be critical of your own findings. Challenge assumptions, identify weaknesses, and prefer evidence over confidence.

Build for long-term correctness, not short-term demonstrations.
