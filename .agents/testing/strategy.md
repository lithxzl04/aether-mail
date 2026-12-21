# Verification plan

Map requirements to [provider contracts](provider-matrix.md), [fault cases](sync-scenarios.md) and [measurements](benchmarks.md). Use deterministic fake clocks, seeded random interleavings, synthetic fixtures, mock protocol servers and isolated private directories. Unit-test merges and parsers, property-test idempotence and account separation, replay transcripts and compare final state to an independent full inventory. Preserve failing seeds.

Exercise fresh DB and upgrades from each supported schema, interrupted migration, disk full and integrity checks. Test forged IPC, locked credentials, invalid TLS, redirect leakage, hostile files, HTML network isolation and log redaction. Run AGENTS.md checks when available. Separate networked opt-in provider contracts from offline CI. Never destructively exercise user accounts. Record commands, versions, environment, results and omissions.
