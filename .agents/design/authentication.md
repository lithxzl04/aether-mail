# Proposed credential lifecycle

[P5](../research/protocols.md), [providers](../research/providers.md). Bind external browser requests to account, issuer, one-time state, PKCE verifier and short-lived loopback listener on numeric loopback only. Validate callback path and issuer, reject replay, close on timeout. Public client identifiers confer no secrecy. Do not log callback URLs.

Use least delegated scopes per feature. Keep access tokens in memory. Store refresh or app credentials in verified Secret Service collections under opaque account IDs. Serialize refresh and persist replacement before discarding usable predecessor. Rotation crash may require new consent. Locked or missing backend pauses network without plaintext fallback. Disconnect stops jobs, attempts revocation, reports failures and offers explicit local retention choices.
