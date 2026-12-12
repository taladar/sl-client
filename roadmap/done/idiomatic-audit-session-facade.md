---
id: idiomatic-audit-session-facade
title: Every embedder hand-writes the MFA login loop and the three session pumps
topic: idiomatic
status: done
origin: static code audit (2026-08-26)
points: 5
refs: [protocol-audit-tokio-caps-refetch]
---

Context: [context/idiomatic.md](../context/idiomatic.md).

The login-with-MFA challenge-retry loop is hand-written in every embedder
(locations as of 2026-10-15): `sl-conformance/src/context.rs` (two arms on
`Error::MfaChallenge`, around lines 662 and 818),
`sl-repl-tokio/src/bin/sl-repl-tokio.rs:482`, `sl-client-bevy/src/lib.rs`
(`SlMfaChallenge`, around 1081 and 1296) and the viewer's
`capture_login_outcome` restart loop (`sl-client-bevy-viewer/src/assembly.rs`).

So are the per-session pump tasks every embedder needs, all in
`context.rs`'s connect path (around lines 955-1010): the bounded-to-unbounded
event forwarder, the neighbour drain, the caps drain and the diagnostics
drain.

Scope: a `sl-client-tokio::Session` facade owning login-with-MFA plus the
drains. That deletes ~150 lines in `sl-conformance` alone and more elsewhere,
and it is the natural home for the timeout that
[[protocol-audit-tokio-caps-refetch]] adds.

For the record, `sl-conformance`'s `context.rs` does **not** reimplement login —
it correctly uses `Client::connect` plus `client.run(...)`. This is about the
scaffolding around it.

## Done (2026-12-12)

`sl-client-tokio` gained `live.rs`:

- `Client::connect_answering(params, &mut impl LoginAnswers)` — the login loop.
  `LoginAnswers` says where a one-time code comes from (`mfa_token`) and
  whether a refusal is sent again (`retry_refusal`, default never). It answers
  at most three challenges in a row, then returns the fourth as
  `Error::MfaChallenge`. `Client::connect` stays the one request, for the
  `login-refusals` census and `Session::attempt_login`, which want each answer
  as the grid gave it.
- `LiveSession::spawn` / `spawn_observing(client, observe)` — the run loop
  behind one forwarder that drains events and diagnostics onto unbounded
  channels, and keeps draining when a reader has gone. The region's and the
  neighbours' capability maps arrive as `watch` receivers, installed before
  any later event is forwarded (the bias `sl-conformance` paid for with
  `object-asset-format`). `capability(name)`, `log_out(grace)`,
  `end_within(grace)`, `end()` and `vanish()` finish it, with `EndError`.

Embedders moved onto it: `sl-conformance` (its MFA/already-logged-in loop is
now `ConformanceLoginAnswers`; its forwarder, diagnostic drain, `connected`
flag and the dead-channel swaps on disconnect are gone: the session holds an
`Option<LiveSession>`), `sl-repl-tokio` (`ReplLoginAnswers`, which still asks
its user before retrying "already logged in"), `sl-survey`, every
`sl-client-tokio` example (the hold-and-logout one answers MFA from stdin
through `connect_answering`), and `sl-fake-grid`, whose `client_run` module
(`RunningClient` / `run_client`, the same forwarder a third time) is deleted
for `LiveSession`; its scripted avatars run on it too.

The forwarder's ordering tests moved from `sl-conformance` to `live.rs`, with
one more: an unread session keeps draining until the run loop ends.

Not here, by design: the Bevy runtime's `SlMfaChallenge` and the viewer's
`capture_login_outcome` restart. They answer a challenge with a message and a
fresh `SlLogin` inside the ECS (the viewer's comes from a prompt on screen),
which an `async` loop in the tokio crate cannot serve.
