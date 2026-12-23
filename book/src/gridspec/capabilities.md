# Capabilities

Which capabilities each grid's seed grants. A region's seed answers a list of
names with the subset it grants, and that subset decides which protocol path a
viewer takes for almost everything: an HTTP capability where the grid offers
one, a UDP message or nothing where it does not. How the seed works is in
[Capabilities](../comms/caps.md).

Measured on 2026-10-04 by the conformance case `seed-capabilities`: one login
with the client's own list (`REQUESTED_CAPABILITIES`, then 67 names), then a
relogin asking for that list together with the reference viewer's
(Firestorm's `LLViewerRegionImpl::buildCapabilityNames`, 116 names). The case
holds each live grid to exactly the refused set below, and each fake flavour
to refusing at least that set. Each capability adopted since is granted by
both grids and re-measured on adoption: with `ParcelPropertiesUpdate`
(2026-10-05) the list is 68 names, aditi grants 66 and OpenSim 35, and the
refused sets are unchanged. `InterestList` (2026-10-09) is the first adopted
capability OpenSim does not grant: the list is 69 names, aditi grants 67, and
OpenSim's refused set is one longer. The four a prim's contents are read and
saved through (2026-10-12) make it 73: aditi grants all four, and OpenSim
`UpdateGestureTaskInventory` alone, refusing `RequestTaskInventory`,
`GetMetadata` and `UpdateMaterialTaskInventory`. `AvatarRenderInfo`
(2026-10-21) is asked for so that Second Life grants it — it is granted only
to a seed request that names it, which ours did not, so a census of it found
it missing on aditi until then — and OpenSim refuses it ([Avatars § Render
info](avatars.md#render-info)). `UpdateAgentInformation` (2026-12-05) is
granted by both ([The maturity preference](#the-maturity-preference)).

## The client's own list

| | Second Life (aditi) | OpenSim (local, stock) | fake grid |
| --- | --- | --- | --- |
| granted | 65 of 67 | 34 of 67 | `FakeSl` 60, `FakeOpensim` 33 |
| refused | `ObjectAnimation`, `UploadBakedTexture` | 33: see below | each flavour refuses its grid's set (`ImitatedGrid::withheld_capabilities`), plus what it does not implement |

What OpenSim refuses, grouped by what a viewer loses:

| area | refused on OpenSim | what a viewer does instead |
| --- | --- | --- |
| inventory | `InventoryAPIv3`, `LibraryAPIv3`, `FetchLib2`, `FetchLibDescendents2` | `FetchInventoryDescendents2` / `FetchInventory2` for the agent's tree and its background crawl, UDP `FetchInventoryDescendents` for the Library; a Library item cannot be fetched by id (the UDP `FetchInventory` goes unanswered) |
| experiences | `AgentExperiences`, `ExperiencePreferences`, `ExperienceQuery`, `FindExperienceByName`, `GetAdminExperiences`, `GetCreatorExperiences`, `GetExperienceInfo`, `GetExperiences`, `GroupExperiences`, `IsExperienceAdmin`, `IsExperienceContributor`, `RegionExperiences`, `UpdateExperience` | nothing: stock OpenSim has no experiences; the client reports each request it cannot send, and the viewer says experiences are not available here (since 2026-11-13, below) |
| voice | `ProvisionVoiceAccountRequest`, `ParcelVoiceInfoRequest`, `VoiceSignalingRequest` | nothing: a stock region loads no voice module (each request reported, as above) |
| groups and chat | `AcceptGroupInvite`, `DeclineGroupInvite`, `ChatSessionRequest` | the UDP `ImprovedInstantMessage` forms; a session's server-side history is not available |
| messages | `ReadOfflineMsgs` | the UDP `RetrieveInstantMessages` (the client falls back itself since 2026-10-04) |
| account | `UserInfo` | the UDP `UserInfoRequest` / `UpdateUserInfo` |
| profiles | `AgentProfile`, `UploadAgentProfileImage`, `SetDisplayName`, `SearchStatRequest` | the UDP profile, interests and notes messages and the generic picks, notes and classifieds requests; a profile image is picked from inventory; there are no display names to set and no click counts (since 2026-10-15, [Profiles](profiles.md)) |
| search | `ProductInfoRequest` | nothing: OpenSim answers no land search, so there is no land type to name (since 2026-10-16, [Search](search.md#land-products)) |
| appearance | `UpdateAvatarAppearance`, `IncrementCOFVersion` | the viewer bakes and uploads (`UploadBakedTexture`, which OpenSim grants) |
| materials | `ModifyMaterialParams`, `UpdateMaterialAgentInventory`, `UpdateMaterialTaskInventory` | no PBR overrides or material saving; the client logs an edit it cannot send (since 2026-10-04) and the viewer greys its PBR tab (since 2026-10-12, [Materials](materials.md)) |
| avatars | `AvatarRenderInfo` | nothing: OpenSim takes no complexity reports and states none (since 2026-10-21, [Avatars](avatars.md#render-info)) |
| objects | `InterestList` | nothing: OpenSim sends a region's objects whichever way the camera looks (since 2026-10-09) |
| contents | `RequestTaskInventory`, `GetMetadata` | the UDP `RequestTaskInventory` and the listing's `Xfer`; no script is under an experience (since 2026-10-12, [Building](building.md#contents)) |
| uploads | `InventoryThumbnailUpload`, `SendPostcard` | nothing: no thumbnails, and OpenSim ignores the UDP `SendPostcard` too (the commands fail at once, since 2026-10-13, [Assets](assets.md#uploads)) |
| other | `DirectDelivery`, `SendUserReport`, `SendUserReportWithScreenshot`, `ObjectAnimation` | marketplace delivery reports its absence; a report goes over the UDP `UserReport`, without a screenshot (since 2026-10-04); `ObjectAnimation` is only named to opt in to the UDP stream |

How each runtime handles each refused capability was audited on 2026-10-04,
both runtimes alike. The three gaps it found — the report and offline-message
fallbacks and the dropped material edit — are fixed and tested against the
OpenSim-flavoured fake grid (`client_end_to_end`) or live OpenSim
(`offline-msg-fetch`).

The commands it found with no fallback at all — every experience request, the
three voice requests and the explicit `Ais3*` commands — are no longer dropped
without a word (2026-11-13). Each runtime logs one it cannot send and reports
it as `Diagnostic::ExpectedReplyMissing` naming the capability, straight from
the command loop rather than through the caps channel (which is bounded in
`sl-client-tokio`, drained by that same loop, and in `sl-client-bevy` absent
before the region's capabilities arrive). `sl-client-bevy` also reports an
upload or a marketplace request made before then, where it used to skip both.
The viewer reads the region's grants (`SlGrantedCapabilities`) before it would
wait: the Experiences floater and an experience profile raise
`ViewerExperiencesUnavailable` instead of asking, an experience search says
"not available" instead of "Searching…", and Region / Estate's Experiences tab
shows a note in place of its lists — the reference removes that tab.

`ObjectAnimation` is refused by both grids: it is a name our list carries that
neither grid offers.

## What only the reference viewer asks for

Of the 51 names Firestorm requested that our list did not on 2026-10-04,
**aditi grants 48** — among them `AgentProfile`, `SetDisplayName`,
`HomeLocation`, `ParcelPropertiesUpdate`, `DispatchRegionInfo`, `EstateAccess`,
`EnvironmentSettings`, `RequestTaskInventory`, `ViewerBenefits`,
`InterestList`, `GroupAPIv1`, `UpdateAgentInformation`, `UpdateAgentLanguage`,
`UpdateGestureTaskInventory`, `UpdateMaterialTaskInventory`,
`UploadAgentProfileImage`, `ViewerStats`, `AcceptFriendship` and
`DeclineFriendship` — and refuses `DispatchOpenRegionSettings`,
`EstateChangeInfo` and `ViewerStartAuction`. **OpenSim grants 12** of them:
`EnvironmentSettings`, `EstateAccess`, `HomeLocation`, `MapLayer`,
`MeshUploadFlag`, `ParcelPropertiesUpdate`, `ServerReleaseNotes`,
`SimConsoleAsync`, `UntrustedSimulatorMessage`, `UpdateAgentInformation`,
`UpdateAgentLanguage` and `UpdateGestureTaskInventory`.

What each of them does, its request and response shapes, whether it is current
or deprecated, and which roadmap task adopts it are in the
[Capability Reference](../comms/caps-reference.md). Neither grid granted a name
nobody asked for.

## Neighbour regions

| | Second Life | OpenSim | fake grid |
| --- | --- | --- | --- |
| a child region's grant | not measured: the test avatar's start region (Mauve) has no neighbours | identical to the root region's, on all three neighbours | identical to the root's |

## The maturity preference

The reference viewer sets the maturity preference over
`UpdateAgentInformation` (`LLAgent::sendMaturityPreferenceToServer`), POSTing
`{access_prefs:{max}}` and reading back `access_prefs.max` alone. Our client
used to send the same body to `AgentPreferences`. Measured on 2026-12-05 by the
conformance case `maturity-preference`, which POSTs both capabilities raw and
reads each write back through the other:

| | Second Life (aditi) | OpenSim (local, stock) | fake grid |
| --- | --- | --- | --- |
| `UpdateAgentInformation` granted | yes | yes | yes, both flavours |
| a write over it | stored, and answered with the **full** stored set, the `AgentPreferences` answer's shape | the same | the same |
| that write read back over `AgentPreferences` | the new preference | the same | the same |
| a write over `AgentPreferences` | stored, the full set in answer | the same | the same |
| a POST to it that sets nothing | refused, `400` "Bad Request: InvalidArguments", as `AgentPreferences` refuses one | the stored set echoed, as `AgentPreferences` echoes it | as the grid it imitates |
| media type of an answer | `application/llsd+xml`; the refusal `text/plain` | `text/html;charset=UTF-8` for every answer, the HTTP server's default | as the grid it imitates |

So on both grids the two names reach one handler. OpenSim registers
`UpdateAgentInformation` twice, in `BunchOfCaps` (a stub answering
`{access_prefs:{max:"A"}}` whatever was asked, storing nothing) and in
`AgentPreferencesModule`. On the stock local region the module's handler is the
one that answers: the writes are stored and the answers carry the full set. The
fake grid serves both names with its `AgentPreferences` handler, and
`PreferencesStyle` gives each flavour its grid's answer to an empty POST and its
media types.

Our client sends `Command::SetMaturityPreference` to `UpdateAgentInformation`
where the region grants it and to `AgentPreferences` where it does not
(`sl_proto::maturity_preference_post`). The answer comes back as
`Event::AgentPreferences`, the full stored set as from `AgentPreferences`. A
reply naming only the preference, as `BunchOfCaps`'s stub sends, changes only
that field of the set the session holds. The viewer's Preferences > General
maturity control uses this command.

## The simulator's release notes

The reference viewer's About floater asks `ServerReleaseNotes` for the page of
the simulator's release notes (`LLFloaterAbout::fetchServerReleaseNotesCoro`).
It sends a GET with redirects off and shows the answer's `Location:` header,
because a browser outside the viewer cannot open the capability URL itself.
Measured on 2026-12-23 by the conformance case `server-release-notes`, which
sends that GET raw and then asks through our client:

| | Second Life (aditi) | OpenSim (local, stock) | fake grid |
| --- | --- | --- | --- |
| granted | yes | yes | yes, both flavours |
| status | `301 Moved Permanently` | `302 Found` | as the grid it imitates |
| media type | none | `text/html;charset=UTF-8` | as the grid it imitates |
| body | empty | empty | empty |
| `Location:` | `https://releasenotes.secondlife.com/simulator/2026-11-24.45447161591.html` | `http://opensimulator.org/wiki/0.9.2.1_Release` | Second Life's form or OpenSim's default |
| the page is named by | the release, the last word of the simulator's version | the `[ServerReleaseNotes] ServerReleaseNotesURL` setting, whose default is the page above | as the grid it imitates |

OpenSim's `ServerReleaseNotesModule` grants the capability only when
`Cap_ServerReleaseNotes` is `localhost` and the URL setting is an absolute URL.
The fake grid serves it with `ReleaseNotesStyle`. For Second Life the page is
built from the region's own version, which on the fake grid is its own name and
version.

Our client sends `Command::RequestServerReleaseNotes` where the region grants
the capability. Both runtimes send the GET with redirects off and give the
session the status and the `Location:` header
(`sl_proto::server_release_notes_answer`), or the reason when no attempt got an
answer (`server_release_notes_failure`). The answer comes back as
`Event::ServerReleaseNotes`: a `Page`, `NoPage` with the status, or
`Unanswered` with the reason. The About floater asks once per region while it
is open, as the reference asks each time it opens. It adds a "Simulator release
notes" line to the support block and a Release Notes button that opens the page.
