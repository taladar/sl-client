---
id: test-fake-grid-cap-request-send-error
title: A census's capability request to the fake grid fails "error sending request" now and then
topic: test
status: done
origin: gridspec-group-member-joined-this-login, a fake-sl run of group-chat (2026-12-09)
refs: [gridspec-group-member-joined-this-login]
---

Context: [context/test.md](../context/test.md).

## Observation

One of three back-to-back `group-chat` runs on `fake-sl` (2026-12-09, the
first of the three) failed in the away leg with

```text
a capability request failed: error sending request for url
(http://127.0.0.1:41085/sim/7/cap/e655063d-…)
```

Session 7 was B's, logged in again 40 s before, which is the away leg's
25 s unasked window and 15 s capability wait. The other two runs, and the
four `fake-sl` runs earlier that day, passed. The error is reqwest's for a
request that never got an answer at the connection level (refused, reset or
closed), not an HTTP status.

## To find out

- Which request it was: the away leg asks `ReadOfflineMsgs` with `cap_get`
  and `fetch history` with `cap_post`, both over the census's one
  `reqwest::Client` (`task_inventory::http_client`, default pool).
- Whether the cause is an idle kept-alive connection: the fake grid's HTTP
  server (`sl-fake-grid/src/http_service.rs`) sets hyper's
  `header_read_timeout` to 15 s, which in hyper 1.x may also close a
  connection waiting idle for its next request head, while reqwest keeps
  idle connections pooled for 90 s. A connection the server closes just as
  the client reuses it fails exactly like this. The census's client was idle
  through most of the away leg.
- If so, a `RUST_LOG=hyper=debug` run that loops the away leg should show the
  server closing the connection before the failing request. A fix then
  belongs on one side for every census: a pool idle timeout below the
  server's, or a server that lets an idle connection live longer than a
  client pools it.

## Cause and fix (2026-12-09)

The idle kept-alive connection. hyper 1.13's server starts its header-read
timer each time it waits for a request head (`Conn::poll_read_head`), and on
a kept-alive connection it waits for the next head as soon as a response is
written. So the 15 s `HEADER_READ_TIMEOUT` closed every connection idle for
15 s, while reqwest pools one for 90 s. A request written as the server closes
fails at the connection level, and hyper-util cannot retry it because it was
already sent. Which of the two away-leg requests it was is not known, and it
does not matter: both reuse the pooled connection.

The fix is on the server, so it covers the viewer and Firestorm too, not just
the censuses. `serve_connection` now waits for a fresh connection's first bytes
itself, for 15 s (`FIRST_BYTE_TIMEOUT`), so a silent peer is still dropped.
hyper's timer is now 300 s, longer than reqwest's 90 s and libcurl's 118 s.
Two paused-clock tests in `sl-fake-grid/tests/http_misc.rs` cover it: an idle
kept-alive connection is served again after 120 s (this one fails on the old
server, whose read gets EOF), and a silent connection is dropped after 20 s.
