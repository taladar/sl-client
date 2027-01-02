---
id: viewer-teleport-offer-maturity-prompt
title: Ask before accepting a teleport offer rated above the maturity preference
topic: viewer
status: done
origin: gridspec-teleport-lures (2026-10-07)
refs: [gridspec-teleport-lures, viewer-region-entry-maturity-gate,
  viewer-dialog-offers-invites]
---

Context: [context/viewer.md](../context/viewer.md).

A Second Life teleport offer states its destination's rating
(`InstantMessage::lure_destination`, measured in
`book/src/gridspec/teleport.md`, *Offers and requests*), and the offer card
shows it. Pressing Teleport on an offer rated above the user's preference
sends the acceptance regardless, and the grid refuses it: a `TeleportFailed`
with the alert `RegionTPAccessBlocked`. Since
[[viewer-region-entry-maturity-gate]] the viewer then offers to change the
preference (`TeleportEntryAccessBlocked_Change`), but it cannot take the offer
again: the user learns after the fact and needs a new offer.

The reference viewer decides before the button exists
(`llimprocessing.cpp`, `IM_LURE_USER`):

- the rating is within the preference: the ordinary `TeleportOffered` card;
- the rating is above the preference and the account may raise it:
  `TeleportOffered_MaturityExceeded`, whose accept button changes the
  preference to the offer's rating and then accepts the lure
  (`mature_lure_callback`);
- the account may not see that rating at all (a teen account and Moderate, an
  unverified one and Adult): `TeleportOffered_MaturityBlocked`, which has no
  accept button, and the viewer declines the lure and sends the offerer the
  `TeleportMaturityExceeded` line itself.

Audit 2026-10-15: the catalogue (`sl-viewer-notifications`,
`catalogue/teleport.rs`) carries only the `_SLUrl` forms of the three
(`TeleportOffered_SLUrl`, `…_MaturityExceeded_SLUrl`,
`…_MaturityBlocked_SLUrl`); the offer card itself is raised as
`TeleportOffered` by `sl-viewer-people/src/offers_invites.rs`, and nothing
raises either maturity variant. Port the two plain maturity templates (or
reuse the `_SLUrl` ones) as part of this task.

Wanted:

- The card chosen by the offer's rating against the stored preference and the
  account's ceiling, as the reference chooses it. An offer that states no
  rating (every OpenSim offer) gets the ordinary card.
- The change-and-continue button setting the preference through the existing
  maturity conversation of `sl-viewer-preferences` and accepting the lure
  once the grid has echoed it — a lure sent ahead of the echo is refused, and
  the refusal may spend the lure (not measured).
- The blocked card's automatic decline and its line to the offerer.
- An `e2e` case on the Second Life fake flavour: an agent set to General, an
  offer rated Moderate, the change accepted, the teleport carried out.

[[viewer-region-entry-maturity-gate]] left the pieces: another part of the
viewer changes the preference with `SetMaturityPreference` and hears from
`MaturityPreferenceSettled` what the grid then has
(`sl-viewer-world-api/src/content_rating.rs`). The Second Life fake flavour
states an account's own ceiling (`AccountConfig::maturity_ceiling`), so the
blocked card can be provoked there.

Done 2027-01-02 (`sl-viewer-people/src/offers_invites.rs`):

- The offer is judged by `LureAccess` when its card is raised, so one held back
  under Do Not Disturb is judged by the preference of that moment. One that
  states no rating keeps the ordinary card.
- Change and Continue asks for the preference with `SetMaturityPreference` and
  accepts the lure on `MaturityPreferenceSettled`. Where the grid keeps the old
  preference the lure is declined, and the preferences report the failure. A
  preference raised while the card was open is not lowered.
- An offer the account may not take is declined at once, also under Do Not
  Disturb; its offerer is sent the reference's line and the user sees the tip.
- RLV's `@accepttp` takes only an offer the preference admits; for any other the
  user is asked, or told, as in the reference.
- Measured on aditi with `teleport-lure-rated`, extended for it: a refusal
  **spends** the lure, and an offer made under the old preference is good as
  soon as the grid has confirmed the new one. The Second Life fake flavour did
  both already.
- End-to-end tests (`tests/e2e/windows.rs`) on the Second Life fake flavour: an
  offer above the preference taken through the change, and one closed to the
  account declined with a word to its offerer.

Templates: the blocked notice is a new catalogue entry without the `_SLUrl`
form's location. The exceeded card is the offer card itself under the
reference's name, as the ordinary offer's is, so it has no catalogue entry.

Differences from the reference: it sends the preference and the acceptance
together, where this waits for the grid; and its line to the offerer goes out
under the lure's id, here under the conversation's. The viewer itself was not
run on aditi for this.
