# Login

Login is the one part of the protocol that happens *before* there is a
[session](../comms/sessions.md), a [circuit](../comms/circuits.md), or any
[CAPS](../comms/caps.md). It is an **XML-RPC** call over HTTPS to the grid's
login service (historically `login.cgi`), and its response bootstraps everything
else.

What Second Life and OpenSim each actually send — which fields, which the
`options` list gates, `get_grid_info` — is measured in
[Grid Behaviour → Login](../gridspec/login.md).

## The request

The client POSTs an XML-RPC `login_to_simulator` call carrying, among other
things:

- **first name / last name** (or, on Second Life, the account's username),
- the **password**, sent as an MD5 hash with a `$1$` prefix rather than in the
  clear,
- a **start location** — `"last"`, `"home"`, or a specific
  `uri:Region&x&y&z`,
- viewer **channel / name / version / platform / MAC / id0** fields, which grids
  use for statistics and gating.

## The response

A successful response is a large XML-RPC struct. The important parts:

- **Identity & session** — the `agent_id`, a freshly minted `session_id` and
  `secure_session_id`, and the **`circuit_code`** used to bring up the first
  [circuit](../comms/circuits.md).
- **Where you start** — the simulator's IP/port and the start/home positions, so
  the client knows where to send `UseCircuitCode`.
- **The seed capability** — the single CAPS URL from which all other
  [capabilities](../comms/caps.md#the-seed-capability) are fetched.
- **The inventory skeleton** — the *shape* of the avatar's
  [inventory](inventory.md) (every folder's id, name, parent, type, and version)
  but not its contents, plus the separate library skeleton.
- **The buddy list** — the avatar's [friends](friends.md) and the rights each
  side has granted.
- **Account limits** — maturity/access level, and assorted per-account flags.

After parsing this, the client transitions from `New` to `AwaitingHandshake`
(see the [session lifecycle](../comms/sessions.md#the-lifecycle)) and sends
`UseCircuitCode` + `CompleteAgentMovement` to the simulator named in the
response.

## Failure, MFA, gates, and redirects

A login can fail (bad credentials, region down, account on hold). The response
then carries a machine-readable `reason` and a human-readable `message` —
plus, on Second Life, a `message_id` localization key and its `message_args`
substitutions (a suspension-end `TIME`, a required-update `VERSION`), which
it sends whether or not the request set `extended_errors`, and an incident id
(`Linden_Error_Code`). What each grid answers a wrong password, an unknown
account and a second login with is in
[Grid Behaviour → Login](../gridspec/login.md#refusals). Failures surface as
`DisconnectReason::LoginFailed`, which keeps the key, its arguments and the
incident id beside the `reason` and `message`. A second-factor challenge may
carry a `message_id` too (`MfaChallenge::message_id`).

The viewer's login screen says a refusal the way the reference does
(`llstartup.cpp`): it looks the `message_id` up in its own strings, the
reference's `LoginFailed*` and `LogoutFailed*` set kept under `login-refusal-`
keys, with the arguments filled in — a suspension's end put on the user's own
clock when it is an instant, else marked Pacific Time — and shows the grid's
`message` for a key it does not know, and always on OpenSim, which sends none.
The incident id is shown under the notice with a button that copies it.

Several rejections are really *gates* the client can clear by re-sending the
same login with one flag flipped, and the reference viewer does exactly that:

- **`tos`** — the terms of service changed; the message carries the text, and
  accepting re-sends the login with `agree_to_tos` set.
- **`critical`** — a critical grid message must be acknowledged; re-send with
  `read_critical` set.
- **`update`** / **`optional`** — the grid wants a newer viewer
  (`message_args["VERSION"]`).
- **`presence`** — the avatar appears to be logged in already; usually a stale
  ghost the next attempt clears (but the same reason code also covers
  non-retryable cases, so the message text disambiguates).

`LoginRequest::new` sends both flags `false`, as the reference does, so a grid
holding the login gets to show its text first. `LoginRequest::accepting` is
the re-send: the flag set, the one-time MFA code dropped (it is spent; the
grid asks again unless the remembered-device hash answers it). The tokio
driver's `Client::connect_answering` asks its `LoginAnswers::accept_terms`
(declining by default) and re-sends once per gate; the Bevy driver ends the
attempt with `SlLoginAgreement` and leaves the re-send to whoever shows the
text. The viewer shows the terms in a window of their own — the grid's page in
the embedded browser when the message is an address (Second Life's own page
for a Linden grid, which names none), the text otherwise — Continue greyed
until the consent box is ticked, and Cancel back on the login screen saying
the terms must be agreed to; a critical message has only Continue. The REPLs
ask on the terminal.

Second Life can also answer with an **MFA challenge** instead of success or
outright failure: the client must collect a one-time token from the user and
re-submit the login with it. This is a distinct third outcome, not a failure.

Finally, a grid can answer with a **redirect**: `login = "indeterminate"`
plus a `next_url` and `next_method`. The client re-POSTs the identical
request struct to `next_url` (as an XML-RPC call named `next_method`) and
keeps going until a terminal response arrives — our drivers bound the loop at
a handful of hops.

TOTP tokens are valid only within a wall-clock-aligned 30-second window, so a
token generated near the end of a window can expire mid-flight. The
[REPL test client](../tools/sl-repl.md) handles this by reading credentials from
a TOML file (with an optional `mfa_command` per avatar) and, when too little of
the current window remains, waiting out its tail before generating the token so
the re-submitted login survives the round-trip.

The tokio runtime answers a challenge in `Client::connect_answering`: the
embedder hands it a `LoginAnswers` — where a one-time code comes from (the
conformance harness and the REPL run the avatar's `mfa_command`) and whether a
refusal is worth sending again (the harness retries OpenSim's "already logged
in" twice, the REPL asks its user) — and the loop re-submits the login with the
code and the challenge's `mfa_hash`, giving up after three challenges in a row.
`Client::connect` stays the one request, for a caller that wants each answer as
the grid gave it, as the `login-refusals` census does.

The Bevy runtime answers a challenge without leaving the app: its
`SlClientPlugin` reports `SlMfaChallenge`, and the app sends an `SlLogin`
whose request carries the token, which starts the next attempt in place of the
ended one (`SlSessionStatus` says which stage the app is at). A plugin built
with no `params` starts no login until a first `SlLogin`, which is how the
viewer's login screen logs in. The viewer answers a challenge this way on both
roads in, the credentials file's `mfa_command` and the screen's prompt: a
windowed viewer cannot build a second app, because winit allows one event
loop per process.

## Typing to log in

The viewer's login screen can be worked from the keyboard alone, as the
reference's can (`llpanellogin.cpp`'s `giveFocus`). The keyboard starts in the
first blank field: the avatar name, or the password when the last avatar's name
is already filled in. It comes back there when a login fails. A password the
grid refused comes back selected, so typing replaces it, and a second-factor
challenge puts the keyboard in the token field. `Enter` in a field does what its
row's button does. **Log In** stays greyed until there is a name and a password
to send. The pre-login menu carries the reference's chords: `Ctrl+P` for
Preferences and `Ctrl+Q` to exit. Like every menu chord they yield to a focused
text field, and `Ctrl+W` closes the front window as it does everywhere.

## A link to start at

The viewer takes a Second Life URL as its one argument, which is how the
desktop opens a clicked `secondlife://` or `hop://` link with it. A location
(`secondlife://Region/128/128/24`, or its `maps.secondlife.com` form) is where
to log in: the credentials login starts there, and the login screen fills it in
as the start region, with its grid if the link names one that is listed. Any
other link (`secondlife:///app/…`) waits until the avatar has arrived. The
screen's region field takes `Region/x/y/z` or a whole SLURL by hand, too.

With a viewer already running, a second one must not log in. The process the
desktop started offers the URL to the running viewer and ends. On Linux that is
a call of `OpenSlurl(s)` on the session bus name `net.taladar.SlClientViewer`,
which a viewer with a window owns; the reference does the same with `GoSLURL`.
A headless or capture run takes no part in this. A viewer started with both
`--credentials` and a URL logs in itself, since it was told who is to go there,
but takes the links that come while it runs.

The links go to whichever program the desktop has registered for them. The
viewer registers itself only when asked, with **Open with this viewer** on the
General tab of the preferences: it writes a `.desktop` file for its own binary
and makes that the default with `xdg-mime`.

Any web page can open such a link, so it is not trusted. A location is shown on
the map, a teleport asks first, and a link that opens a window is followed at
most once in five seconds. One that acts on somebody, such as an instant
message, a teleport offer, a friendship request, a block or a payment, is
refused, and so is every link to an object's own action. This is what the
reference allows an untrusted browser, but that it refuses a teleport link
outright.

## A remembered password

The password never goes into the viewer's settings. When the login screen's
**Remember password** is ticked, a login that arrives keeps its password in the
OS keychain (`sl-secret-store`: the Secret Service, Keychain or the Credential
Manager, through the `keyring` crate). The keychain keys it by grid and avatar,
named as the per-avatar directories are (`Avatar Tester @ 127.0.0.1:9000`), so
each avatar on each grid remembers its own. Choosing that grid and avatar again
fills the password field, and the text never enters the editor. Unticking the
box, or a refusal for a bad password (`reason` `key`), forgets it.

A keychain call can block on D-Bus or an unlock prompt, so the viewer makes
its calls on a worker thread and gets the answers back as messages. Where no
keychain answers (a headless box, a locked or absent Secret Service), nothing
is remembered and the line beside the box says why. There is no file fallback:
a file encrypted with a key on the same machine is obfuscation, not protection.
A test stage hands its viewers an in-memory store (`--secret-store memory`)
instead, so tests never touch the developer's keychain. The reference keeps its
credentials in a protected store of its own (`llsechandler_basic`).

## When the grid ends the session

A session the grid ends after the agent arrived (a kick, a region that stops
answering, a dropped circuit) does not close the viewer. As the reference's
`forceDisconnect` does, the world goes grey and still behind the interface.
Each display channel is pulled six sevenths of the way to the pixel's average,
the reference's `render_disconnected_background`, by the tone mapper, and
virtual time is paused. The reference's `YouHaveBeenLoggedOut` notice names the
grid and says why: a kick in the grid's words, a timeout in the reference's
`AgentLostConnection` ones, a dropped circuit in its `YouHaveBeenDisconnected`
ones. **View IM & Chat** leaves the window open to read the conversations and
**Quit** ends the run. The menu's Quit then ends the run at once, since there
is no session left to log out of.

**Log In Again** is the viewer's own addition. Nothing can empty a world a
session filled, so the run ends and the binary starts itself again with the
same command line: a credentials run logs straight back in, and a login-screen
run opens the screen. A login to a restarting region is not refused (the grid
puts the avatar in a neighbour), so when a restart had been announced, the new
viewer is told the region's name and says so if it arrives anywhere else. A
host that runs the viewer in its own process (a test stage) offers only the
reference's two buttons. A session that ends before arrival is the login
screen's to report, and a capture run, which nobody is there to read, still
exits.

## The server side

The same codec works in the grid direction, so a login *server* (a fake grid,
a test harness) can serve an unmodified viewer:

- `parse_login_request` reads the struct a viewer POSTs (every
  identification field the reference viewer sends, the acknowledgement
  booleans, the `options` list) without ever trusting it — a malformed
  `start` is preserved verbatim rather than dropped.
- `LoginServer::respond` maps the parsed request plus the account facts to
  the response, enforcing the checks in the order the real grids exhibit:
  **redirect → password → ToS → critical message → MFA → presence →
  success**. The gates are data (`LoginGates`), so a fake grid scripts them
  per scenario.
- `build_login_response` serializes any outcome — including every optional
  success section — such that our own parser (and the reference viewer's)
  reads back exactly what was meant. A server that honours the request's
  `options` list applies `LoginSuccess::filter_options` first; OpenSim
  ignores the list and sends everything.

## The login host's siblings: grid info, map tiles, helper URIs

A login URI is more than the login method. A viewer's grid manager
(Firestorm's, or this workspace's login screen) first fetches
`<login-uri>/get_grid_info`, a flat `<gridinfo><key>value</key>…</gridinfo>`
document, to learn the grid's `gridname`, `gridnick`, `platform`, welcome /
help / register pages, and the `economy` helper URI (`helperuri` is an
alias; `economy` wins when both appear). OpenSim also answers the same
entries as the XML-RPC method `get_grid_info` on the login URL. The set
of keys is whatever the grid configured, so the model keeps an ordered
list of string entries with typed accessors for the known ones.

Two more surfaces hang off values the login response (or `get_grid_info`)
hands out:

- `map-server-url` (login response; a region's `SimulatorFeatures`
  `OpenSimExtras` may override it) is the base under which the world map
  fetches `map-<zoom>-<x>-<y>-objects.jpg` tiles — zoom 1 is one region
  per tile, each level doubles the span, `x`/`y` are the tile's lower-left
  region coordinates.
- The helper URI hosts two XML-RPC scripts: `currency.php`
  (`getCurrencyQuote` → `buyCurrency`) and `landtool.php`
  (`preflightBuyLandPrep` → `buyLandPrep`). Each quote/preflight returns a
  `confirm` token the commit echoes; every response carries `success`
  plus `errorMessage`/`errorURI` on failure. OpenSim regions advertise the
  helper base as the `currency-base-uri` `OpenSimExtras` key, which wins
  over `get_grid_info`'s `economy`; Second Life names it nowhere and the
  viewer knows its grids' helpers (`sl_wire::economy_helper_uri`).

> **In this codebase**
>
> - `sl-wire/src/xmlrpc.rs` is the generic XML-RPC codec (calls,
>   responses, faults over `Llsd` values) the login codec shares.
> - `sl-wire/src/grid_info.rs`: `GridInfo`, `build_grid_info_xml` /
>   `parse_grid_info_xml`, and the XML-RPC pair;
>   `sl-client-bevy/src/grids.rs` fetches it, which is how the viewer's
>   login screen names a grid added by its login URI.
> - `sl-wire/src/map_tile.rs`: `MapTileRef` (file-name build/parse).
> - `sl-wire/src/economy_helper.rs`: typed request/response builders and
>   parsers for all four helper methods, both directions.
> - `sl-fake-grid` serves all of them next to its login endpoint — see
>   [The fake grid](../tools/fake-grid.md).

## Why XML-RPC — and the LLSD variant

Login predates CAPS, which is why its primary codec is XML-RPC rather than
[LLSD](../comms/llsd.md) over HTTP like everything else on the HTTP side. It
is the only XML-RPC call in the protocol; once you are logged in, the HTTP
side is all LLSD-over-CAPS.

Grids do, however, accept an **LLSD login** at the same URL, selected purely
by the POST's `Content-Type`: `text/xml` means XML-RPC,
`application/llsd+xml` means LLSD (OpenSim wires it as its default LLSD
handler; Second Life accepts it too). The reference viewer only ever sends
XML-RPC, so the LLSD variant matters mainly to a login *server* that wants to
accept any conformant client. Both variants carry the identical field set;
only the representation differs (native uuid/integer/boolean values, and the
config-like sections as a one-element array wrapping a map).

---

> **In this codebase**
>
> - The XML-RPC request builder and response parser are in
>   `sl-wire/src/login.rs` (a pure codec — no I/O). The response is modelled
>   as a success / MFA-challenge / redirect / failure union.
> - The server direction lives alongside them: `parse_login_request`,
>   `LoginGates`, `LoginServer::respond`, and `build_login_response`.
> - The LLSD variant is `sl-wire/src/login_llsd.rs`
>   (`build_login_request_llsd`, `parse_login_request_llsd`,
>   `build_login_response_llsd`, `parse_login_response_llsd`).
> - The login parameter and result types (`LoginParams`, `LoginAccount`,
>   `LoginHttpRequest`) live in `sl-proto/src/types/session.rs`. The `Session`
>   consumes the parsed response and establishes the circuit; the login
>   follow-up surfaces as `Event::Account(..)`, `Event::InventorySkeleton(..)`,
>   `Event::LibraryInventory(..)`, and `Event::FriendList(..)`. A redirect
>   keeps the session fresh and re-arms `login_http_request()` at the new
>   endpoint.
> - The actual HTTPS POST is done by the driver — see the login flow in
>   `sl-client-tokio/src/lib.rs` (redirects bounded by
>   `MAX_LOGIN_REDIRECTS`) and the example
>   `sl-client-tokio/examples/tokio_login_hold_logout.rs`.
> - `DisconnectReason::LoginFailed { reason, message, message_id,
>   message_args, error_code }` (`sl-proto/src/types/session.rs`) reports a
>   rejected login (`DisconnectReason::refused` builds it from a
>   `LoginFailure`); the viewer's wording of it is
>   `sl-client-bevy-viewer/src/login_refusal.rs`;
>   `LoginFailure::kind()` classifies the retry-guiding reasons
>   (`Tos`, `CriticalMessage`, `UpdateRequired`, `AlreadyLoggedIn`).
