# The LSL probe corpus

An LSL question — how many events a queue holds, what a run-time error
says, how fast a loop runs — is settled by asking each grid, not the
documentation. The probe corpus is the committed set of scripts that ask,
and the result files are what each grid answered:

- `sl-lsl-runtime/probes/<area>/<probe>.lsl` — a probe of one script, or
  `sl-lsl-runtime/probes/<area>/<probe>/*.lsl` — a probe of several, which
  run together in one or more prims, beside the `<name>.notecard`s it reads,
  which the runner puts into prim A under their stems (percent-decoded:
  `%C3%A9lan.notecard` is `élan`, since the repository takes only ASCII file
  names);
- `sl-lsl-runtime/probes/results/<grid>/<area>/<probe>.txt` — one run's
  transcript, for each of `aditi` (Second Life's Mono), `opensim-yengine`,
  `opensim-xengine` and, later, `fake-sl` and `fake-opensim`.

The format lives in `sl_lsl_runtime::probe`; the test
`sl-lsl-runtime/tests/probe_corpus.rs` compiles every probe and holds every
result file to it.

## Writing a probe

A probe's id is its path below `probes/` without the extension
(`events/queue-limit`). Every script opens with a header of comment lines:

```lsl
// probe: errors/runtime-errors
// script: Listener far
// prim: B
// order: 5
// distance: 50
// drive: none
// skip-on: opensim-xengine
```

| key | meaning |
| --- | --- |
| `probe` | the id; required |
| `drive` | `none` (runs from `state_entry`), or the stimuli the probe asks for with `waiting` records, comma-separated: `touch`, `chat`, `answer`, `sit`, `stand`, `control`, `dialog`, `away`, `attach`, `drop`, `rerez`, `fetch`, `pay`, `pay-price`, `revoke`, `restart`, `edit`, `contents`, `buy`; required |
| `script` | the inventory name, which the probe's scripts find each other by; required in a probe of several |
| `order` | where the script comes in the save order; required in a probe of several. The runner reads on for a quarter of a second after each compile before it saves the next, so an earlier script has run its `state_entry` before a later one is there to hear it, as a grid's compile of a second or more makes sure; the fake grid answers an upload at once |
| `prim` | the object that holds it, `A` (the default), `B`, … |
| `distance` | how far east of prim A its prim stands, in metres |
| `height` | how far above prim A its prim stands, in metres — for a range no parcel is wide enough for (a chat range is a distance in three dimensions) |
| `skip-on` | the grids it is left out on, comma-separated, where it would take the region down instead of measuring anything — the comment says why |
| `vary` | the fields that are measurements (a duration, a rate, a clock), comma-separated: a comparison sets them side by side and never counts them as a difference |
| `unordered` | the records whose order among a run of their own kind is not defined, comma-separated: a comparison takes such a run as a set |
| `bare` | prims that hold no script, comma-separated as `<label>@<east>` or `<label>@<east>/<up>` in metres from prim A — the targets a sensor or a ray is to find; they are rezzed in the order listed, after the script's own prim |
| `target` | the compile target the script is uploaded for: `mono` (the default) or `lsl2`, Second Life's LSO with its 16 KB; OpenSim ignores the upload's target and compiles every script for the engine its first line picks |
| `deadline` | the seconds the probe may run before its transcript is written as incomplete, for one that needs longer than the runner's three minutes |
| `stats` | region statistics the runner notes, from the `SimStats` the grid sends the owner's viewer, each time one changes while the probe runs, comma-separated: `active-scripts` (the active-script count, `active_scripts`), `scripts-run` (the percentage of scripts that ran in the last frame, `scripts_run`), `script-time` (a frame's milliseconds spent on scripts, `script_ms`), `time-dilation` (how far the region's time keeps up with real time, `time_dilation`) |
| `object` | the object the script travels in: the runner makes a cube of that name above prim A, saves the scripts that name it in it, running, takes it into the owner's Trash and drops the item into the script's `prim`, before any notecard-reading or other script of the probe is saved; the probe rezzes it. A rezzed object is no probe prim, so its lines are not kept: have it say them on a channel to a script that prints them |
| `library` | the library the script is written against: `sl` (the default) or `opensim`, Second Life's plus OpenSim's `os*`, `ls*` and `mod*` functions and their constants; the corpus test compiles every script against Second Life's library, and lets a script for OpenSim name what OpenSim adds. The runner uploads it to every grid all the same: Second Life's compile error is its measurement there |

A probe that needs something done to it prints a `waiting` record and
waits; the runner answers each one, a second after it arrives, in order:

```text
PROBE events/other-avatar rec=waiting drive=chat channel=7 text="from the owner"
PROBE events/other-avatar rec=waiting drive=chat by=other channel=8 text="hi"
PROBE events/other-avatar rec=waiting drive=touch by=other
```

`drive=touch` touches prim A, with no surface block — what a viewer that picked
no point sends, and what a script then reads as `TOUCH_INVALID_*`.
`drive=touch face=<n> uv=<u>,<v> st=<s>,<t> at=<x>,<y>,<z> normal=<x>,<y>,<z> binormal=<x>,<y>,<z>`
(all six, or none) sends that surface block with the grab and the release
instead, as it is: `at` is the point in metres from prim A's centre, which the
runner puts in the region. `drive=chat` says `text` on `channel` at normal range
(20 m). `drive=answer grant=<mask>` answers the permission question the probe's
script puts next (`llRequestPermissions`) with that mask as it is — `0` denies,
and a mask beyond the question is sent too — or notes that no question came
within ten seconds. `drive=sit` sits on prim A and `drive=stand` stands up.
`drive=control keys=<mask>` holds the movement controls `keys` (the `CONTROL_*`
bits, which are the agent's own control flags) down for a second, then lets go.
`drive=dialog reply="…"` replies to the newest dialog (`llDialog`, `llTextBox`)
the probe put to that avatar — the button with that label, which need not be one
of the dialog's (index 0 then), or the text typed into a text box — or notes
that none came within ten seconds; an older dialog the probe put without asking
for a reply is left unanswered. A reply is cut to the 254 bytes
`ScriptDialogReply` carries, as the reference viewer cuts it.
`drive=away seconds=<n>` teleports the owner out of the region (to a neighbour
on OpenSim; on aditi, where Mauve has none on the map, to the first of the
fixtures' `ban_line_regions` the map knows), keeps it there `n` seconds, brings
it back where it stood and walks it to the build location again; it is the
owner's alone, and the probe should hold back its own lines meanwhile, since
`llOwnerSay` may not reach an owner away. `drive=attach point=<n>` attaches prim
A from the ground to the owner at that attachment point (`ATTACH_*`), beside
whatever is worn there, and `drive=drop` drops it, worn, to the ground.
`drive=rerez` takes prim A into the owner's Trash and rezzes the item back where
the prim stood: the prim that comes back has a new key, which the runner takes
for prim A's from then on. All three are the owner's alone. `drive=fetch`
(`url=<url>`, and optionally `method=<name>`, `path="…"`, `body="…"`,
`repeat=<n>`, `type="…"`, `header="<name>: <value>"`) sends an HTTP request from
the runner itself — outside the grid, no avatar — to the URL the probe's script
was given (`llRequestURL`) followed by `path`: the method (`GET` when absent),
the body (`body` repeated `repeat` times, so a record of a few characters can
send one longer than a line of chat), its `Content-Type` and one more header,
each only when named. The runner sends the user agent `sl-conformance-probe`,
follows no redirect and waits up to a minute; it keeps the probe's lines
meanwhile, then notes the status, the `Content-Type`, the length and start of
the body and how many seconds the answer took (`# fetched`), or `status=none`
and why. The URL names the simulator's host and changes with every run, so the
transcript keeps the record with `url=<url>`. `drive=pay amount=<n>` (and
optionally `prim=<label>`, prim A by default) pays that prim `n` L$ as a
viewer's pay dialog does — a `MoneyTransferRequest` of type `5008` to the
object, the amount as it is, which may be 0 or one the pay buttons do not offer
— notes it (`# pay`) and keeps the probe's lines and both avatars' balances for
five seconds. `drive=pay-price` (optionally `prim=<label>`) asks that prim for
its pay buttons (`RequestPayPrice`) and notes the answer, the default amount and
the four buttons as sent (`# pay-price`), or `response=none` after five seconds.
`drive=revoke perms=<mask>` sends the `RevokePermissions` a viewer sends: of
prim A's scripts, or with `target=region` of every object in the region (what
the reference sends when its avatar stops all animations); the mask goes as it
is, so `perms=4294967295` is the every-permission revocation the reference sends
for an object its avatar stands up from. `drive=restart seconds=<n>` has the
region restarted in `n` seconds, as an estate manager does (`EstateOwnerMessage`
`restart`): the runner logs in the credentials' `estate-owner` avatar for that
alone — it stands in the region for nothing else — and sends the request,
listens to the owner until the region drops it, then logs the owner and the
other avatar in again as soon as the region takes them (a login that lands in
another region, OpenSim's fallback while the region is down, is logged out and
tried again) and walks them back to the build location. With no `estate-owner`
in the credentials (aditi's) nothing is sent. The time it takes is not counted
against the probe's three minutes. `drive=edit what=<kind> value=<value>`
(optionally `prim=<label>`) changes that prim as the build floater does, as the
owner: `color` (`value=<r>,<g>,<b>`, bytes) and `alpha` (a byte), `texture` (a
uuid), `repeats`, `glow` and `fullbright` (`0`/`1`) of every face, as an
`ObjectImage` carrying the faces the prim has with that one thing changed;
`scale` (`<x>,<y>,<z>`), `move` (that far from where it is) and `turn` (degrees
about the vertical) as a `MultipleObjectUpdate`; `cut` (the path cut's start in
per cent) as an `ObjectShape`; `light` (`0`/`1`) as an `ObjectExtraParams`;
`name` and `description` (`value="…"`); `phantom` (`0`/`1`); and `media`
(`value="<url>"` on face 0, `""` clearing every face) over `ObjectMedia`.
`drive=contents op=<op> name="…"` (optionally `prim=<label>`) changes the prim's
contents as a viewer does: `drop` makes a notecard of that name in the avatar's
Trash and drops it in — the only op the other avatar may do too, into a prim it
may not edit — `rename` (`to="…"`) renames the item in the contents tab,
`remove` deletes it, `new-script` makes a script, not running, and `save-script`
saves a script again with a body that does nothing, not running; an item that is
not there is noted `found=0`. `drive=buy by=other` has the owner put prim A up
for sale, the original at no price, and the other avatar buy it: a probe that
asks for it should have prim A report through a prim the owner keeps, since its
owner-says go to the buyer, and delete itself before the end, since the runner
cannot clear away a prim it no longer owns (it skips any prim the region already
removed). `drive=deed` has the owner deed prim A's object to the fixtures'
`census_group` (a group the owner founded) as the build floater's General tab
does: it sets the object to the group (`ObjectGroup`), shares it with the group
(the Share box, move, modify and copy, which Second Life asks of a deed), and
deeds it (`ObjectOwner` with no owner, naming the root alone). It is the owner's
alone, the run fails without a `census_group`, and a probe that asks for it
should report and clear away as one that is bought does, since a group-owned
object's owner-says reach nobody. `by=other` has the runner's second avatar do
it, which owns nothing of the probe's; without `by` it is the owner (a `fetch`
and a `restart` take no `by`). A probe asks only for the drives its header
declares, and the run fails if it asks for another.

```text
PROBE avatar/permissions rec=waiting drive=answer grant=1044
PROBE avatar/sit rec=waiting drive=sit by=other
PROBE avatar/controls rec=waiting drive=control keys=256
PROBE comms/dialog rec=waiting drive=dialog by=other reply="No"
PROBE comms/owner-away rec=waiting drive=away seconds=20
PROBE events/attach rec=waiting drive=attach point=5
PROBE events/attach rec=waiting drive=drop
PROBE events/attach rec=waiting drive=rerez
PROBE http/url rec=waiting drive=fetch url=<url> method=PUT path="/put" body=changed
PROBE money/pay rec=waiting drive=pay by=other amount=7
PROBE money/pay-price rec=waiting drive=pay-price prim=B
PROBE money/lapse rec=waiting drive=revoke target=region perms=32784
PROBE persistence/restart rec=waiting drive=restart seconds=15
PROBE events/changed-edits rec=waiting drive=edit what=color value=255,0,0 prim=B
PROBE events/changed-contents rec=waiting drive=contents op=rename name=A to=B
PROBE events/changed-contents rec=waiting drive=contents by=other op=drop name=Gift
PROBE events/changed-owner rec=waiting drive=buy by=other
PROBE events/changed-deed rec=waiting drive=deed
```

What a probe prints is one `llOwnerSay` line per observation:

```text
PROBE <id> rec=<record> key=value key="quoted value" …
```

`rec` comes first. A value is a bare token, or a `"…"` string with `\\`,
`\"` and `\n` escapes — the `q()` helper every probe carries prints that.
The probe's leading script prints one `rec=start` (region, `sim_channel`,
`sim_version`) and, when it is done, one `rec=end`, last. Scripts saved
before the leader may print first. Never print an avatar's name: print
whether a key is the owner's (`key_is_owner=1`) instead, because results
are committed.

What has bitten already, and how a probe should be shaped for it:

- **`llGetTime` moves in whole frames on Second Life** (1/45 s, measured by
  `time/get-time-frames`). A loop timed over 50 000 iterations is off by a
  frame, about a quarter. Time a million, as `vm/throughput` does.
- **The first run after a save is slower** while Mono compiles. Run the
  measurement twice and read the second (`run=1`).
- **Keep a probe in one state** and toggle a global instead. A `state`
  statement discards the queue, so a `state x;` at the end of a handler
  throws away everything the probe just queued (`events/state-change`).
- **Do not queue 64 events before a timer you want to see.** Second Life's
  and YEngine's queue holds 64, and a full queue drops the timer
  (`events/queue-limit`). Set the timer once the queue has drained.
- **Merging is timing.** Touches, collisions and `changed` merge on the
  grid by frame timing no script controls. A probe that depends on how
  they merge measures the frame, not the rule.
- **A function name is not free.** `control`, `timer` and the other event
  names cannot name a function.
- **Second Life evaluates an expression right to left.** In
  `"code=" + (string)llLinksetDataDelete(n) + cost()`, `cost()` runs before
  the delete. YEngine builds a list literal right to left and XEngine
  evaluates everything left to right (`vm/eval-order`). Call what changes
  state in a statement of its own first.
- **Never look for a JSON sentinel with a string function on OpenSim.** It
  finds `JSON_INVALID` at the start of every string and splits on it between
  every character (`data/json`), so a replace loop over the sentinels grows
  without end and wedges an engine thread until the region restarts. Compare
  character by character with `llListFindList`.
- **OpenSim throws where Second Life answers.** Its `llGetParcelFlags` of a
  position outside the region raises a `NullReferenceException` that stops
  the script (`land/parcel`), and so does an `llSetKeyframedMotion` whose
  list has the wrong type where it expects a vector, a rotation or a time
  (`physics/keyframed`). Put each call that may throw in a script of its
  own, saved before the leader, so the rest of the probe still runs; where
  the call acts on the whole object, in a prim of its own.
- **XEngine cannot parse a vector literal followed by an operator.**
  `<a, b, c> - v` is a `syntax error` there (`land/ground`); assign the
  literal first.
- **A member of a call's result is not LSL.** LSL selects a member of a
  variable only, so the corpus test rejects `llGetPos().z` as a syntax
  error; assign the call to a variable first (`physics/forces` keeps a
  `rise()` helper for it).
- **OpenSim keeps what a prim is given while it is not physical.** An
  `llApplyImpulse` or an `llPushObject` of a prim that is not physical does
  nothing then, and is applied when the prim turns physical a second later
  (`physics/forces`). A probe that times a physical leg should not
  follow one that pushed the prim while it was not physical.
- **Some failures take the region with them.** Unbounded recursion under
  XEngine overflows the simulator's own stack, and the whole OpenSim
  process aborts. So does one under YEngine that calls a library function
  at every level (`memory/recursion`): YEngine catches a recursion that
  calls nothing, but the native stack then runs out inside its own stack
  check. That is what `skip-on` is for.
- **A script that ran out of memory says nothing more**, and on YEngine
  still reads as running. Where a probe needs to know how far a script got
  before it stopped, have it write its progress into the prim's
  description (`llSetObjectDesc`) as it goes, and have another script read
  it once it stops changing (`memory/recursion`, `memory/collision`).
  OpenSim has no linkset data store to keep it in instead.
- **Stopping a timer does not stop the event already queued.** XEngine
  still runs a timer event queued before `llSetTimerEvent(0.0)`, so a
  sequence driven by a timer reports its last step twice unless it marks
  itself finished and returns early (`memory/recursion`).
- **A key's truth is no test on OpenSim.** `if ((key)text)` is true there for
  any text that is not empty, so a probe that looks for keys in a string
  (`money/debit`, in `transaction_result`'s data) checks the form itself.
- **OpenSim changes a list argument in place.** Its `llSetPayPrice` pads a
  list of fewer than four buttons with `PAY_HIDE` in the caller's own list,
  so a list printed after the call is not the one that was passed
  (`money/pay-price` prints it after, which is how this was found).
- **An OSSL call the region denies throws.** A denial, like an OSSL
  argument error, ends the event, and under YEngine stops the script until
  it is reset (`ossl/errors`); a deprecated function costs a one-second sleep
  and a shout. Give each call that may be denied a script of its own, and
  read the region's `[OSSL]` configuration before calling anything that
  would do harm were it allowed.
- **An owner-say to an owner who is not there is lost.** A probe that asks
  for something that logs its owner out — a `restart` — keeps its lines in a
  list and says them once `llGetAgentSize(llGetOwner())` is not
  `ZERO_VECTOR` again (`persistence/restart`). Its patience should count only
  while the owner is there, and a timer may not survive what it asked for, so
  start a repeating sensor as a second clock when the event it waits for
  comes.
- **OpenSim throws on a face it cannot index.** A get of face 100 or −2
  (`llGetPrimitiveParams([PRIM_COLOR, 100])`) is an exception there, which
  under YEngine stops the script, and so is a particle rule with no value
  after it (`prim/params-rules`, `prim/effects`). Ask for each in a script of
  its own.
- **Some calls never return on XEngine.** `llSetPrimitiveParams` of rule 24
  (`PRIM_CAST_SHADOWS`) did not come back, and a script stuck in it held the
  engine up so long that the next upload went unanswered and the run failed
  (`prim/params`); that script is `skip-on: opensim-xengine`. Separately,
  XEngine can stop answering uploads late in a long run (once at the eighth
  of the `prim/*` set): run a large set of probes under XEngine in batches,
  restarting OpenSim between them. It has also left the *first* upload of a
  run unanswered, minutes after a YEngine run on the same simulator
  (`experience/sit-on-link`, whose compile error a rerun got at once): a
  probe whose XEngine transcript holds neither output nor a compile error
  wants a second run before it is read as a result.
- **Every script in the prim hears an `http_response`**, the answer to a
  request another of its scripts sent included. A script that prints
  answers should print only those to the key its own `llHTTPRequest`
  returned (`http/options`).
- **A move past the region's edge can lose the prim on Second Life.**
  `llSetRegionPos` a few metres past an edge with no neighbour moved the
  prim off the region, which returned it to its owner's inventory and ended
  the probe (`prim/placement`). Keep moves inside the region.
- **Second Life reads some things back late.** `llGetBoundingBox` after a
  scale change is the old box until the next frame, or until a second after
  the box last caught up (`prim/box-beat`); read it again a second later.
- **OpenSim can say half a character.** It counts a string in UTF-16 units,
  so `llGetSubString` or `llDeleteSubString` of text outside the Basic
  Multilingual Plane can cut a surrogate pair in half, and the chat line that
  carries the half is cut off at it (`strings/functions`). Print such text as
  `llStringToBase64` of it.
- **XEngine does not compile `-rotation`** (`CS0023`), and a compile error
  costs the whole script; the case has a probe of its own
  (`math/negate-rotation`).
- **A probe printing floats with `(string)` sees seven digits on Second
  Life.** To tell a float from its neighbour, print its mantissa and exponent
  found by scaling by two, as `math/rotation-bits` does; and parse the
  literals you start from on the probe's own grid, since YEngine reads some
  decimal literals a unit in the last place off the nearest double.
- **A rate under a hundred calls is coarse.** The `vm/call-cost-*` probes
  read the clock every ten calls; a function slow enough to make fewer than a
  hundred calls in its run and a half is measured to the nearest ten. And on
  Second Life a function that builds a new list varies by tens of per cent
  between two runs an hour apart, so time it twice.
- **An item name that is not ASCII does not survive being made.** Made over
  UDP (`CreateInventoryItem`, the reference viewer's message too), `élan`
  becomes `lan` on Second Life and a hex dump of its bytes on OpenSim
  (`inventory/listing`). Name a probe's notecards in ASCII unless the name is
  the measurement.
- **OpenSim throws on an inventory index out of range.** Its
  `llGetInventoryName(type, -1)` raises an `ArgumentOutOfRangeException`,
  which stops a YEngine script (`inventory/listing`, whose out-of-range calls
  have a script each in prim B). OpenSim also lacks `INVENTORY_MATERIAL`, so a
  probe writes 57.
- **XEngine starts a rezzed object's scripts again.** A child rezzed from
  inventory runs `state_entry` before its `on_rez` there, where Second Life
  and YEngine run `on_rez` alone (`inventory/rez`): a child that must not act
  on being saved into its object should act in `on_rez` only, and expect
  `state_entry` too. It also runs `state_entry` again in a worn object each
  time its wearer arrives in a region (`events/changed-worn`), globals lost: a
  probe that sends a wearer `away` keeps what it must not lose in the object's
  description, and tells a fresh start from such a restart by
  `llGetAttached`. An object that crosses a border by itself is started again
  in every prim on each arrival likewise, with no `changed` at all
  (`events/changed-crossing`, `events/os-teleport-crossing` and
  `events/os-teleport-far`, whose prims keep the region they began in, the
  edge they cross or the region they reach and the restarts not yet reported
  in their descriptions, and go home on a restart in the other region).
- **`osTeleportObject` needs the local OpenSim's `[OSSL]` changed.** Stock
  `osslDefaultEnable.ini` allows it only the estate's owner and managers, and
  the probes' owner is neither, so `events/os-teleport-crossing` and
  `events/os-teleport-far` run against `Allow_osTeleportObject = true`, which
  their transcripts' header states (the operator's `lsl_settings` fixture);
  the conformance fake grid's probe regions allow it likewise.
- **`events/os-teleport-far` needs a region two west of Default Region.**
  The local OpenSim has one for it, Far West Region at 998,1000, which
  touches no other region, and the conformance fake grid has its stand-in,
  Fake Region Two West. Its `diagonal` leg reaches the local OpenSim's
  Northeast Region; the fake grid has no region there, so its transcript of
  that leg stays home.
- **The runner is slow back from a trip `away`.** It settles the owner in and
  walks it to the build location before it answers anything, which can take
  half a minute on Second Life; a probe that asks a question right after the
  owner returns should wait longer for the answer than it otherwise would
  (`money/lapse`), or its timeout and the late answer cross. The same holds
  back from a restart, where it settles both avatars in again before it
  answers (`persistence/restart`). Each settle ends on a quiet gap in the
  object stream, 5 s on a live grid and 1 s on the fake grid, which streams a
  scene at once.
- **A refused HTTP request counts on Second Life.** After the burst of 25,
  a script that retries every half second is refused every time, for as long
  as it retries; twenty seconds of silence reopen the whole allowance
  (`throttle/http-window`). Back off rather than retry at once.
- **An error on OpenSim costs the script a second.** Every library error
  message goes through one function that sleeps 1 s after it, so a probe that
  provokes errors in a loop runs a second per error there (`throttle/delays`,
  `throttle/email`), and a timing taken across one includes it.
- **`llLoadURL` sleeps ten seconds on OpenSim**, against 0.1 s on Second
  Life (`throttle/delays`); leave it out of a probe that has other things to
  time.
- **Second Life's timer and sleep move in frames.** No timer runs more often
  than every second frame (0.044 s), and a sleep is rounded up to a whole
  frame, so `llSleep(0.01)` takes 22 ms and `llSleep(0.05)` 67 ms
  (`time/timer-floor`, `time/sleep-lengths`). Time a sleep by
  `llGetTimestamp`'s microseconds, not by `llGetTime`.
- **`!` takes no key on Second Life.** `if (!(key)k)` is a compile-time
  `Type mismatch` there, where OpenSim's engines compile it; test a key with
  `if ((key)k) {} else …` (`data/generate-key`).
- **XEngine throws on a negative sleep.** `llSleep(-1.0)` is an
  `ArgumentOutOfRangeException` there, which ends the event
  (`time/sleep-negative`); the other grids return at once. A negative
  `llSetTimerEvent` stops the timer on Second Life and runs it at the floor
  on OpenSim (`time/timer-floor`).

## Running

`sl-conformance` runs the whole corpus on a live grid in one login and
writes the result files:

```sh
# Second Life, Mono
sl-conformance run --grid aditi lsl-probes
# OpenSim, YEngine
sl-conformance run --grid opensim lsl-probes
# OpenSim, XEngine
sl-conformance run --grid opensim lsl-probes-xengine
# the fake grid, imitating each
sl-conformance run --grid fake-sl lsl-probes
sl-conformance run --grid fake-opensim lsl-probes
```

The fake grid runs in the runner's own process, as for every case, and its
transcripts go to `results/fake-sl/` and `results/fake-opensim/`. It runs one
OpenSim engine, so `fake-opensim` is set against `opensim-yengine` and has no
XEngine twin. The probes' prims stand south of the arrival point, clear of the
catalogue, the owner restarts the region itself (it is an estate manager
there), and a script a header skips on the live grid is skipped on its fake
twin too, so the two transcripts compare. It takes the corpus's real time —
the fake grid ticks at its live grid's frame — so it is a runner case only
(`fake::RUNNER_ONLY`), never part of `cargo test`, where the probes are
replayed in the VM instead.

`--probe <id>` (repeatable) runs only the probes it names and writes only
their files:

```sh
sl-conformance run --grid opensim --probe events/other-avatar lsl-probes
```

The cases log in two avatars: the primary owns and runs the probes, the
secondary is the other avatar a `by=other` stimulus comes from and does
nothing else. On Second Life both walk from wherever the login put them
(Mauve's telehub) to the build location, so the second stands within chat
range of the prims.

For each probe, in id order, the case rezzes a cube per prim against the
region's reference primitive (prim A 1 m above it, the others `distance` east
and `height` above it, the `bare` ones after the prim of the script that lists
them). On OpenSim that is the workspace's test object, the cube Default Region
streams at `<120, 128, 26.25>` (`OPENSIM_TEST_OBJECT`), matched by position —
the region holds other prims, some left right above it — and a run whose region
does not stream it fails; on aditi it is the fixtures' build location. The run
log names the anchor (`rezzing the probes' prims against this anchor`). It used
to be whichever prim streamed first, which in most runs on 2026-11-05 was a
child prim at its offset `<0, 0, 0>`, and put the probes' prims at the region's
corner, under the ground. It puts the probe's notecards into prim A — each made
in the owner's Trash, saved with its text and dropped into the prim
(`# notecard`, with the name the grid gave it when that is another) — and each
`object` into its prim (`# object`). It makes each other script in its prim
under its name with `RezScript`, in save order, and uploads the source running,
prefixed on OpenSim with the line that picks the engine (`//YEngine:` or
`//XEngine:`), for the header's `target` (a script uploaded for `lsl2` is noted
`# target:`). It answers each `waiting` record and notes what it did (`# touch`,
`# chat by=other channel=7 text="…"`; the runner clears the other avatar's
active group before the first probe, since it decides what `llDetectedGroup`
answers of its touch and no script can read it, and a touch by the other
avatar says whether it still has one, `active_group=set|none`; every touch
says the surface it sent, `surface=none` or
`face=… uv=… st=… pos=… normal=… binormal=…`
with `pos` in the region). It keeps the probe's owner-say lines from its prims,
and every `DEBUG_CHANNEL` message they send as a `# debug-channel:` note
(`# debug-channel by=other:` for what the other avatar is sent; an owner-say
line that is not a probe line as `# owner-say:`), and every place a script
points an avatar at (`# map-destination`, with `flags=none` where the message
has no options block), until `end` or three minutes
(the header's `deadline`, if it has one), then derezzes the prims to the Trash,
one `DeRezObject` for each region's circuit they stand in, since a prim that
crossed a border (`events/changed-crossing`) is the neighbour's to derez —
and so it does when the grid refuses one of a probe's rezzes, with the prims
already rezzed, before the run fails. Then it puts each avatar back on the spot
it stood on before the first probe, so that nothing a probe did to an avatar
reaches the next one: one still seated is stood up, and one standing more than a
metre from its spot (a stand leaves it beside the prim it sat on, where the next
probe's prim A then hears it collide every frame; a script's teleport may land
it at a telehub) walks back, flying first only from more than 32 m, and is
steered again if it comes to rest elsewhere. Where an avatar stands is what its
session's event forwarder last saw of it (`Session::whereabouts`), not what the
runner's waits happened to read. For a probe whose header asks (`stats`),
it notes each statistic asked for as `# sim-stats <key>=…` whenever it changes.
It also notes what the grid sent the two viewers meanwhile, about the avatars: a
permission question from the probe's prims (`# question`, the mask, the object's
name, how the owner's name was put), a dialog from them (`# dialog`, the
message, the buttons in the order sent, the channel) and the reply
(`# dialog-reply`, the index and how many bytes went), an instant message from
an object (`# im`, the dialog, who the grid names as sender and what the message
id is, as roles — `owner`, `other`, `probe`), any other line of the prims' chat
an avatar hears (`# chat`, its type and length, `# owner-say:` for the owner's
own), the sit response (`# sit`, seat position and rotation, camera offsets), a
`ScriptControlChange` (`# script-control-change`), a follow camera
(`# follow-cam`, the parameters by code, or `# follow-cam-clear`), an avatar's
animation list when it changes (`# animations`, the built-in ones by name, each
with `@probe` when the probe's prim is its source; an uploaded one is the
account's own and left out), the teleport messages a script's `llTeleportAgent`
brings (`# teleport-started`, `# teleport-local`, `# teleport-failed`, with
their flags; an avatar a script teleported inside the region is walked back to
the build location before the next probe), the balance replies each avatar is
sent (`# money-balance`, when a balance changed or a reply names a transaction:
whether it succeeded, how much the balance **changed** — never what it is, which
differs between accounts and runs — the transaction's type, its source and
destination as roles, the amount, the item and the description; for a probe that
declares `pay` the runner asks both balances first, so the first change is
known) and alerts. A long text is quoted to its first 60 characters, with its
length beside it. A trip `away` is noted as `# away` and `# back`, with how each
teleport went. An attach is noted as `# attach` and, once the region shows prim
A worn, `# attached` with the point and whether it kept its key; a drop as
`# drop` and `# dropped`; a re-rez as `# take`, `# taken` (how the grid
announced the item), `# rez` and `# rezzed`; a restart as `# restart`,
`# region-down` (what the owner was told as the region dropped it),
`# region-up` and `# back` (whether the region brought every prim back), or
`# restart sent=no` and why; a `response=none` says the region did not show it
within twenty seconds. A line prim A prints before the update that names its new
key is kept, not lost. A prim still worn when a probe ends is detached into the
owner's inventory rather than derezzed. Names are never written: both avatars'
names in anything a grid wrote become `<first>`, `<last>`, `<other-first>`,
`<other-last>`. Every wait inside a run keeps what arrives during it, so a line
printed while the case waits for a compile or a listing is not lost.

A result file's header says where and how the run was made:

```text
grid: aditi
date: 2026-10-23
runner: sl-conformance lsl-probes (rezzed, uploaded and read by our client)
region: Mauve
engine: Mono
settings: Linden Lab's; a resident cannot set them

PROBE events/queue-limit rec=start region="Mauve" channel="Luau" …
PROBE events/queue-limit rec=received sent=100 got=64 lowest=0 highest=63
PROBE events/queue-limit rec=end
```

`settings` on OpenSim is the `lsl_settings` fixture (`fixtures.toml`): the
engine settings the operator configured (`MinTimerInterval`,
`ScriptDelayFactor`, the sensor limits), which no script can read. A run that
never printed `end` says `complete: no`, and the conformance record is
`partial`. A probe the grid would not compile prints nothing at all: its run
holds a `# compile error in …` note per error in place of the `start`, and that
is the measurement. On Second Life the case needs the fixtures' build location,
as every case that rezzes does.

The case collects; it never compares.

## Comparing

`sl-conformance compare-probes` sets the committed result files side by
side, grid against grid, with no login:

```sh
# every probe, aditi against each OpenSim engine
sl-conformance compare-probes
# one probe, two grids, the first the baseline
sl-conformance compare-probes --grid opensim-yengine --grid opensim-xengine \
  events/queue-limit
```

For each probe the first grid that has a result is the baseline, compared
with each other grid that has one. The comparison
(`sl_lsl_runtime::probe::compare`) knows what may legitimately differ:

- **minted ids**: any key but `NULL_KEY`, anywhere in a value, reads as one
  placeholder;
- **a float's last digit**: two decimals agree within one unit of the last
  place the coarser prints (`5.0` and `5.000000`, `0.123456` and
  `0.123457`); an integer has to match; vectors and rotations component by
  component;
- **measurements**: the header's `vary` fields are reported as `measured`,
  never as a difference;
- **context**: the `start` record's region, channel and version;
- **order**: the lines before `start`, and a run of an `unordered` record,
  are compared as sets.

Records are matched by the longest common sequence of records that agree;
between two matched ones, a left and a right record of the same name are
one record whose fields differ, and the rest were printed by one run only.
The `#` notes are not compared. What is left is a finding:

```text
== events/queue-limit: aditi | opensim-xengine — 2 difference(s)
  differs     received sent=100 lowest=0: got 64 | 100
  differs     received sent=100 lowest=0: highest 63 | 99
== vm/throughput: aditi | opensim-yengine — agree
  measured    loop loop=empty run=0 iterations=1000000: per_second 505586 | 27777779
```

Each row names the record with the fields both runs agree on, then the
field and the two values. Nothing yet needs a tolerance for merging (a
grid coalescing what another sends apart): that is the frame timing no
probe should depend on (above).

### Accepted differences

A difference that is understood is recorded in `probes/accepted.toml`, so it
is a finding once and a record after that:

```toml
[[difference]]
probe = "math/rotations"
between = ["opensim-yengine", "fake-opensim"]
record = "euler2rot-back"
fields = { case = "past-a-turn" }
field = "value"
reason = "OpenSim computes in double; the fake grid's values are floats"
```

`record` names the record (every record of the comparison when absent),
`fields` the values that pick it out, `field` the field that differs (any
difference of the record, a record only one run printed included, when
absent). An entry without a `task` is a **deliberate** difference; with one,
a known defect that roadmap task removes. `compare-probes` lists what an
entry covers as `accepted`, with its reason, apart from the findings; a test
fails an entry that no longer covers anything, and one whose `task` is not an
open roadmap task (once the task is done, the defect is gone and so is the
entry).

Most of what a fake flavour shows against its grid falls into a few kinds,
each recorded so: the live region's other residents' objects and avatars,
which fill a sensor's sweeps (the fake region holds the probe's prims alone);
the fake region's own terrain and build height; OpenSim's doubles against the
runtime's floats; values a grid gives differently each run
(`llBase64ToInteger` of junk on Second Life); and races a grid loses either
way, such as a sensor sweep on OpenSim's 100 ms command loop against the
probe's timer. A measurement that is random by nature (`llFrand`'s least and
greatest draw) is a `vary` field of its probe instead.

A live run is only as clean as its region: a cancelled run leaves its prims
behind at the build position, still running their scripts, and the next run
sweeps them, hears them and measures from them. Delete them before trusting
a live result that suddenly finds objects at distance 0.

### One script on both grids

`sl-conformance differential` runs probes on a live grid and on the fake
flavour imitating it, then prints the comparison of the two runs:

```sh
# the differential suite, on the local OpenSim and on fake-opensim
sl-conformance differential
# named probes, on aditi and on fake-sl
sl-conformance differential --grid aditi math/rotations prim/placement
```

Without probe names it runs the differential suite
(`probe_corpus::DIFFERENTIAL_SUITE`): the probes where an expectation and an
implementation could share one misunderstanding — the rotation helpers,
negative list and string indices, `llSetPos`' reach, event order around a
state change, a sensor's results, the forced delays and the chat throttle.
Against the local OpenSim it needs nobody at the keyboard.

A probe can also be run by hand: drop its scripts into prims in `order`,
under their `script` names (prefixed on OpenSim with the engine line), and
copy the `PROBE` lines out of the chat.

## What the corpus has measured

The first runs, 2026-10-23: aditi's Mauve (`sim_channel` `Luau`, version
`2026-07-24.30110090421`, scripts compiled to Mono) and the local OpenSim
0.9.2.1 under each engine. The result files hold every number; this is
the reading. The grid tasks (`gridspec-lsl-events`, `-time-timers`,
`-runtime-errors`) take them from here into the grid chapters.

| probe | Second Life (Mono) | OpenSim YEngine | OpenSim XEngine |
| --- | --- | --- | --- |
| `vm/throughput`, a million iterations | 511 000/s empty, 500 000 with three operations, 228 000 calling `llAbs` | 30 million, 29 million, 11 million | 416 000, 438 000, 434 000 — flat, the call is free |
| `time/get-time-frames` | steps of one frame, 0.0219–0.0227 s | 1 ms steps | 1 ms steps |
| `events/queue-limit`, 100 link messages to itself | 64 arrive (0–63) | 64 arrive | all 100 arrive |
| `events/timer-no-stack`, 0.1 s timer over a 2 s sleep | runs once on waking, then every 0.09–0.11 s | once, then every 0.1 s | once, then every 0.5 s (`MinTimerInterval`) |
| `events/state-change` | queued messages dropped, timer kept, listen dropped | the same | the same |
| `events/state-self`: `state default` in `default` | runs neither `state_exit` nor `state_entry` | the same | the same |
| `events/state-self`: `state` in a function | the caller carries on; the change comes when the handler ends | the handler ends at the `state` | the same as YEngine |
| `events/detected-cleared`: `llDetected*` outside the touch | `NULL_KEY`, the name `NULL_KEY`'s text, face 0 | key and name empty, face −1 | the same as YEngine |
| — the touch itself | `llDetectedType` 3 (`AGENT \| ACTIVE`) | 1 (`AGENT`) | 1 |
| `time/sleep-while-stopped` | the sleep counts on while stopped: restarted after it would have ended, wakes at once; before, wakes at 5 s | the same | stopping ends the sleeping event: it never wakes |
| `errors/runtime-errors`: the message | two from the prim, heard by a script 10 m away and not by one 50 m away: `Object [script:<name>] Script run-time error`, then `Math Error` (integer and float division, modulo) or `Stack-Heap Collision` | one to the owner, which no script hears: `YEngine: Division by Zero (script: … primID: … at: <…>) Script must be Reset to re-enable.` | one to the owner, which no script hears: `Integer division by Zero(script: … at <…>)` |
| — a library function's error | `Could not find script 'Nope'.`, heard at 10 m, not at 50 m | `llGetScriptState: Can't find script 'Nope'`, heard at 50 m | the same |
| — the faulted script | stopped: `llGetScriptState` 0, a link message goes nowhere, and `llSetScriptState(…, TRUE)` does not start it again | reported running, yet answers nothing, restarted or not | runs on: answers in the state it faulted in, globals intact |
| — unbounded recursion | `Stack-Heap Collision` | a `StackOverflowException` the engine catches (logged; no message) | the simulator process aborts — `skip-on` |
| `avatar/*`, 2026-10-24: permissions, sitting, controls, camera and animations | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#animations-sitting-controls-and-camera) | | |
| `comms/*`, 2026-10-24: listens, object chat, dialogs, text boxes, instant messages, the owner elsewhere, link messages; 2027-01-01: places a script points at | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#chat-listens-dialogs-and-link-messages) | | |
| `data/*`, 2026-10-26: what `llList2Json`, `llJson2List`, `llJsonGetValue`, `llJsonValueType` and `llJsonSetValue` make of lists and JSON, how the string functions treat a sentinel, the linkset data store and the `linkset_data` event | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#lljson-and-the-linkset-data-store) | | |
| `detection/*`, 2026-10-25: sensors, raycasts, where a touch landed | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#sensors-raycasts-and-touches) | | |
| `events/*`, 2026-10-25: the order across types, merging, collisions, attaching and re-rezzing, what else a state change keeps | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#events) | | |
| `experience/*`, 2026-10-25: the experience functions and the key-value store from a script in no experience, teleporting an agent, a temporary attachment | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#experiences-and-the-key-value-store) | | |
| `http/*`, 2026-10-25: what arrives at an in-world URL, what `llHTTPRequest` accepts, what comes back, URLs and the throttle | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#outbound-http-and-in-world-urls) | | |
| `land/*`, 2026-10-26: `llGetEnv`, parcel details, flags, prim counts and owners, region flags and data, `llEdgeOfWorld`, the ground and weather, the day cycle, and Second Life's environment, sim stats and navmesh calls | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#parcel-region-estate-and-environment-queries) | | |
| `memory/*`, 2026-10-26: the memory functions, what values cost, `llSetMemoryLimit`, running out by recursion and by allocation, Mono against LSO, `OBJECT_SCRIPT_MEMORY` and the region's active-script count; and on 2026-10-30 `memory/sizes`, the exact bytes each kind of value costs in a list, a global, a local, an argument and a call frame | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#memory-and-limits) | | |
| `money/*`, 2026-10-26: the pay buttons after `llSetPayPrice`, what the `money` event hears of a payment and which payments a grid takes, `llGiveMoney`, `llTransferLindenDollars` and `transaction_result`, `PERMISSION_DEBIT` from a non-owner, and when a grant lapses | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#script-permissions-money-and-payment) | | |
| `ossl/*`, 2026-10-26: which OSSL functions an ordinary owner's script may call on OpenSim, by threat level, `Allow_` line or neither, what a denied, failing or deprecated call says, to whom and what it does to the script, and a LightShare and a MOD call; Second Life's compile errors for them | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#ossl) | | |
| `persistence/*`, 2026-10-26: what a running script keeps when its object is taken and rezzed again, and across a restart of its region (OpenSim only): globals, state, permissions, timer, listen, queued events, a sleep in progress, script time, a stopped script beside it, and what runs first | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#persistence) | | |
| `physics/*`, 2026-10-27: the status flags, the physics material and mass, forces, velocities and impulses, position and rotation targets, `llMoveToTarget` and the look-at functions, keyframed motion, the vehicle setters and motors, and pathfinding characters (Second Life only) — their clamps and their errors | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#status-flags-forces-targets-and-vehicles) | | |
| `prim/*`, 2026-10-27: `llSetPos` and `llSetRegionPos` and their limits, rotation and scale clamps, the bounding box, every `PRIM_*` rule read back after a set, how a rule list's order, faces, unknown codes and wrong types are treated, the per-face setters, the object's name and description, `llGetObjectDetails`, linking and the link numbers, which setter raises which `changed` bit, and the sound, particle, texture-animation and media calls' errors | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#reading-and-writing-the-prim) | | |
| `vm/list-identity` and `persistence/lists`, 2026-11-01: whether a list is a value or a shared object — what a library function or an operator that changes the list it is handed does to the other variables holding it, which functions hand back the list they were given, and whether a take and a rez or a restart keeps two variables holding one list | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#a-list-a-value-or-an-object) | | |
| `math/*`, `strings/*`, `vm/call-cost-*`, 2026-10-27: the exact precision of float, vector and rotation arithmetic, the rotation helpers and what they do with rotations that are not unit length, rounding, overflow, `llModPow` and `llFrand`, casts between strings and the other types, the string and list library on text outside ASCII, the newer string and list functions, and what 26 functions cost as their argument grows | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#strings-lists-maths-and-rotations) | | |
| `inventory/*`, 2026-10-27: reading the prim's inventory, its order, names, keys, creators and masks, the script-state calls, `llRemoveInventory`; notecards over the dataserver and their line limits; rezzing and the order of `object_rez` and `on_rez`; giving to a prim and to avatars, and `llRemoteLoadScriptPin`; and Second Life's newer `llGetNotecardLineSync`, `llRezObjectWithParams`, `llDerezObject`, `llGetInventoryDesc` and `llGetInventoryAcquireTime` | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#task-inventory-giving-rezzing-and-notecards) | | |
| `errors/*`, 2026-10-27 (the flood's rate, length, owner-only complaints and how far it repeats 2026-11-05): which arithmetic faults under Mono, LSO and each OpenSim engine, what a fault and a library exception say and to whom, the say range, how Second Life cuts a flood of errors short, what brings a faulted script back, and list and string indices and strides out of range | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#run-time-errors) | | |
| `throttle/*`, 2026-10-28: the forced delay of 31 calls against the documented one, `llEmail` between objects, 300 rezzes, ten seconds of raycasts, floods of chat on channel 0 and on others, and how the HTTP throttle lets go | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#forced-delays-and-throttles) | | |
| `time/*`, 2026-10-28: the timer's floor and what a negative interval does, drift and phase, setting a timer again, the clocks' formats and time zones, how long a sleep really is, and what a stop or a reset does to a script in the middle of one | read in [Grid Behaviour → LSL scripts](../gridspec/lsl.md#time-timers-and-sleep) | | |
| `events/other-avatar`, 2026-10-24: a listener on 7 | hears the owner and the other avatar, `key_is_owner` 1 and 0, the name `llKey2Name`'s | the same | the same |
| — a listener on 8 filtered to the owner | does not hear the other avatar | the same | the same |
| — the other avatar's touch | `llDetectedType` 3 (`AGENT \| ACTIVE`); `llDetectedGroup` 1, the object's group and the avatar's active group both unset | 1 (`AGENT`); `llDetectedGroup` 0 when the avatar's active group was set (the object's group compared with the toucher's active group, as OpenSim's source reads), measured before the runner cleared it | the same as YEngine |
