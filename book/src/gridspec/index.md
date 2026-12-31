# Grid behaviour

Second Life and OpenSim speak the same protocol and do not behave the same.
This part records, feature by feature, **what each live grid actually
does** — measured on Second Life's beta grid (aditi) and on a local OpenSim
— and what the fake grid does when it imitates each of them.

It is the committed record behind three things:

- `sl-fake-grid`'s `ImitatedGrid` flavours (`sl-fake-grid/src/imitates.rs`):
  every divergence in a chapter here is a row there, and the fake grid's
  conformance runs are held to the measurement;
- the viewer, which has to handle both grids' answers;
- the protocol chapters of the *Content Layer*, which describe the messages
  and link here for how each grid uses them.

## How a chapter reads

Each behaviour gets a table with one column per grid:

| behaviour | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| *what is observed* | *the answer, and how / when it was measured* | *the same* | *what each flavour does* |

A cell that could not be measured says so and why (no estate rights on
aditi, no module on stock OpenSim, …).

Chapters are added by the roadmap's `gridspec-*` tasks; see
`roadmap/context/gridspec.md` for the method.

## The local OpenSim is patched

The OpenSim measured here is OpenSim 0.9.2.1 ("Yeti Dev") under Mono, run as a
standalone over SQLite, with Groups V2 and Offline Message Module V2 on MariaDB.
On 2026-12-31 the local grid moved to 0.9.3.1 (upstream `master`) on .NET 8;
what was measured before that date is 0.9.2.1's behaviour and has not been
measured again. Both carry local fixes that a stock build lacks. Where a fix
changes what a viewer sees, a stock OpenSim shows the fault below, and it is the
grid's fault, not the viewer's:

| fix | on a stock OpenSim |
| --- | --- |
| `OfflineIMRegionModule` subscribes to the transfer module's undelivered-message event once and drops the subscription only when the last region goes (2026-12-09) | after **any region restart**, nothing is kept for an away avatar (no group invitation, notice or IM) until the simulator process restarts; see [Groups](groups.md#an-invitation-kept-for-an-avatar-that-is-away) |
| `SQLiteUserAccountData.GetUsersWhere` is implemented (2026-08-20) | on SQLite, every bulk account lookup finds nobody, so `GetDisplayNames` returns no names and names can read `Unknown UserUPUUI` for up to 30 minutes |
| `SQLiteUserProfilesData` reads and writes user preferences (2026-08-13) | on SQLite, the "only friends and groups know I'm online" and "IM to email" preferences never read or save |
| an `http_listener_address` option binds the HTTP server and REST console to one address (2026-05-28) | nothing a viewer sees |

The offline-message fix is small enough to apply by hand. In
`OpenSim/Addons/OfflineIM/OfflineIMRegionModule.cs`, `RegionLoaded` adds
`UndeliveredMessage` to `OnUndeliveredMessage` only while a flag says it is
not yet added, and `RemoveRegion` removes it only once `m_SceneList` is empty.
