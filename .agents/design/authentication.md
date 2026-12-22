# Credential lifecycle

**Decided and implemented for passwords:** they are stored in the encrypted profile ([ADR-0008](../decisions/ADR-0008-account-passwords.md), [account.rs](../../crates/storage/src/account.rs)). The OAuth parts below are still a proposal. How IMAP and JMAP connect and log in with a stored password or token is [approved separately](connections.md) and not built yet.

[P5](../research/protocols.md), [providers](../research/providers.md). Bind external browser requests to account, issuer, one-time state, PKCE verifier and short-lived loopback listener on numeric loopback only. Validate callback path and issuer, reject replay, close on timeout. Public client identifiers confer no secrecy. Do not log callback URLs.

Use least delegated scopes per feature. Keep access tokens in memory. Store refresh tokens in the encrypted profile under opaque account IDs, like passwords. Serialize refresh and persist replacement before discarding usable predecessor. Rotation crash may require new consent. A locked profile pauses the network, without plaintext fallback. Disconnect stops jobs, attempts revocation, reports failures and offers explicit local retention choices.
