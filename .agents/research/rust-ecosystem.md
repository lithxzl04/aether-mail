# D1 • Direct dependency screen • 2026-12-22

High confidence snapshot of registry declarations [S66–88](references.md) and RustSec S90 archive SHA256 415259b947fd24def133ff8a3a6da99cf9b7c8ad213425eb1a984c1481436795 by exact crate directory. Historical entries include potentially withdrawn or irrelevant issues. Empty means no direct records found. See ledger for MSRV, license and date.

- S66 **iced 0.14.0**
- S67 **gtk4 0.11.5**
- S68 **libadwaita 0.9.2**
- S69 **slint 1.19.1**
- S70 **tokio 1.55.0**
  - [RUSTSEC-2021-0072](https://rustsec.org/advisories/RUSTSEC-2021-0072.html) Task dropped in wrong thread when aborting `LocalSet` task patched = [">= 1.5.1, < 1.6.0", ">= 1.6.3, < 1.7.0", ">= 1.7.2, < 1.8.0", ">= 1.8.1"]
  - [RUSTSEC-2021-0124](https://rustsec.org/advisories/RUSTSEC-2021-0124.html) Data race when sending and receiving after closing a `oneshot` channel patched = [">= 1.8.4, < 1.9.0", ">= 1.13.1"]
  - [RUSTSEC-2023-0001](https://rustsec.org/advisories/RUSTSEC-2023-0001.html) reject_remote_clients Configuration corruption patched = [">= 1.18.4, < 1.19.0", ">= 1.20.3, < 1.21.0", ">= 1.23.1"]
  - [RUSTSEC-2023-0005](https://rustsec.org/advisories/RUSTSEC-2023-0005.html) `tokio::io::ReadHalf<T>::unsplit` is Unsound patched = [">= 1.18.5, < 1.19.0", ">= 1.20.4, < 1.21.0", ">= 1.24.2"]
  - [RUSTSEC-2025-0023](https://rustsec.org/advisories/RUSTSEC-2025-0023.html) Broadcast channel calls clone in parallel, but does not require `Sync` patched = [">= 1.38.2, < 1.39.0", ">= 1.42.1, < 1.43.0", ">= 1.43.1, < 1.44.0", ">= 1.44.2"]
  - [RUSTSEC-2026-0384](https://rustsec.org/advisories/RUSTSEC-2026-0384.html) Race condition in `tokio::time::Interval` on Tokio v1.54.0 patched = [">= 1.54.1"]
  - [RUSTSEC-2026-0386](https://rustsec.org/advisories/RUSTSEC-2026-0386.html) `AsyncFd::new` and related constructors violate I/O safety patched = [">= 1.51.6, < 1.52.0", ">= 1.53.3"]
- S71 **rusqlite 0.44.0**
  - [RUSTSEC-2020-0014](https://rustsec.org/advisories/RUSTSEC-2020-0014.html) Various memory safety issues patched = [">= 0.23.0"]
  - [RUSTSEC-2021-0128](https://rustsec.org/advisories/RUSTSEC-2021-0128.html) Under `cfg(feature = "functions")` patched = [">= 0.26.2", "0.25.4"]
- S72 **sqlx 0.9.1**
  - [RUSTSEC-2024-0363](https://rustsec.org/advisories/RUSTSEC-2024-0363.html) Note: WIP as of 2024-08-15 patched = [">= 0.8.1"]
- S73 **tantivy 0.27.0**
- S74 **async-imap 0.12.0**
- S75 **imap-next 0.3.4**
- S76 **email-lib 0.27.0**
- S77 **jmap-client 0.4.5**
- S78 **lettre 0.11.26**
  - [RUSTSEC-2020-0069](https://rustsec.org/advisories/RUSTSEC-2020-0069.html) sendmail transport patched = [">= 0.10.0-alpha.4", "< 0.10.0-alpha.1, >= 0.9.5", "< 0.9.0, >= 0.8.4", "< 0.8.0, >= 0.7.1"]
  - [RUSTSEC-2021-0069](https://rustsec.org/advisories/RUSTSEC-2021-0069.html) smtp transport patched = [">= 0.10.0-rc.3", "< 0.10.0-alpha.1, >= 0.9.6"]
  - [RUSTSEC-2026-0141](https://rustsec.org/advisories/RUSTSEC-2026-0141.html) TLS hostname verification disabled when using Boring TLS backend patched = [">= 0.11.22"]
  - [RUSTSEC-2026-0560](https://rustsec.org/advisories/RUSTSEC-2026-0560.html) STARTTLS response injection allows a man-in-the-middle to forge SMTP replies patched = [">= 0.11.24"]
  - [RUSTSEC-2026-0561](https://rustsec.org/advisories/RUSTSEC-2026-0561.html) Missing dot-stuffing after a bare LF or CR allows SMTP command injection patched = [">= 0.11.24"]
  - [RUSTSEC-2026-0562](https://rustsec.org/advisories/RUSTSEC-2026-0562.html) Panic on an `EHLO` reply line of only white space allows denial of service patched = [">= 0.11.24"]
  - [RUSTSEC-2026-0563](https://rustsec.org/advisories/RUSTSEC-2026-0563.html) Messages for an address with a quoted local part are sent to a different address patched = [">= 0.11.24"]
  - [RUSTSEC-2026-0564](https://rustsec.org/advisories/RUSTSEC-2026-0564.html) Panic on a mailbox display name containing CR or LF allows denial of service patched = [">= 0.11.24"]
  - [RUSTSEC-2026-0565](https://rustsec.org/advisories/RUSTSEC-2026-0565.html) Unbounded buffering of an SMTP reply allows a malicious server to exhaust memory patched = [">= 0.11.24"]
  - [RUSTSEC-2026-0665](https://rustsec.org/advisories/RUSTSEC-2026-0665.html) Path traversal in `FileTransport::read` allows reading emails outside of its directory patched = [">= 0.11.26"]
  - [RUSTSEC-2026-0666](https://rustsec.org/advisories/RUSTSEC-2026-0666.html) Quadratic conversion of line endings allows denial of service patched = [">= 0.11.26"]
  - [RUSTSEC-2026-0667](https://rustsec.org/advisories/RUSTSEC-2026-0667.html) Predictable MIME boundaries on `wasm32-unknown-unknown` allow MIME part injection patched = [">= 0.11.26"]
  - [RUSTSEC-2026-0668](https://rustsec.org/advisories/RUSTSEC-2026-0668.html) CR and LF in custom header names allow header injection patched = [">= 0.11.26"]
  - [RUSTSEC-2026-0669](https://rustsec.org/advisories/RUSTSEC-2026-0669.html) Line breaks in SMTP command arguments allow SMTP command injection patched = [">= 0.11.26"]
- S79 **mail-parser 1.0.6**
- S80 **mail-builder 2.0.2**
- S81 **oauth2 5.0.0**
- S82 **reqwest 0.13.5**
- S83 **serde 1.0.230**
- S84 **toml 1.2.3+spec-1.1.0**
- S85 **tracing 0.1.45**
  - [RUSTSEC-2023-0078](https://rustsec.org/advisories/RUSTSEC-2023-0078.html) Potential stack use-after-free in `Instrumented::into_inner` patched = [">= 0.1.40"]
- S86 **keyring 4.2.0**
- S87 **secret-service 6.0.0**
- S88 **zbus 6.8.0**

## D2 • Evaluation from D1 and S22–25, S27–28 • 2026-12-22

Medium confidence suitability. Release dates indicate activity only. Before selection inspect upstream issues, API changes, features, transitive licenses, native libraries, advisories, minimum compiler and actual locked builds. Treat 0.x minor upgrades as compatibility reviews. No candidate cleared for adoption.

- S70 Tokio for timers and network tasks. Follow Rust ownership and API guidance for typed errors and cancellation. Isolate blocking SQLite and MIME work. Test stalled tasks and runtime shutdown.
- S71–73 prefer rusqlite on a dedicated writer over SQLx async pool for transaction ownership. SQLx offers query checks at cost of schema/build coordination. Start with FTS5 for atomic updates. Tantivy warrants a second recoverable index only if ranking or measured latency requires it.
- S74–77 compare async-imap convenience with imap-next transport control and Pimalaya email-lib breadth. Require transcript proof of unsolicited events, UID extensions, cancellation and TLS before picking. Test jmap-client against paged changes and per-object errors.
- S78–80 require Lettre fixes through 0.11.26 and inspect whether final SMTP stage is observable. Reject automatic retry wrappers. Compare mail-parser and mail-builder round trips with Lettre generation to avoid two builders. Fuzz hostile input and header injection.
- S81–85 oauth2 has an older stable release, verify continued support, PKCE and reqwest version alignment. Disable automatic redirects on token requests. Serde/TOML for versioned preferences, tracing with explicit safe fields only. Test unknown preferences and redaction.
- S86–88 compare keyring backend selection with explicit Secret Service over session bus. Exercise locked and absent collections and zbus dependency compatibility. Never fall back to disk secrets. GUI candidates in gui-frameworks.md.
