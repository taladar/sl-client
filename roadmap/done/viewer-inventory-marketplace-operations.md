---
id: viewer-inventory-marketplace-operations
title: Inventory marketplace operations
topic: viewer
status: done
blocked_by: [protocol-slm-directdelivery]
origin: reference-viewer parity notes on viewer-inventory-folder-tree (2026-07)
---

Context: [context/viewer.md](../context/viewer.md).

The **marketplace** operations the reference viewer exposes from inventory,
beyond the plain folder tree ([[viewer-inventory-folder-tree]], done) — the
**UI / validation half**, on top of the SLM transport
([[protocol-slm-directdelivery]], which owns the new `sl-marketplace`
crate and the DirectDelivery commands):

- a listings model keyed by listing folder (id, listed state,
  `edit_url`, version folder, count on hand) fed from the SLM events;
- the marketplace context-menu block gated to the Listings subtree
  (create listing, associate, activate / deactivate, edit on the web
  via `edit_url`);
- the client-side structure logic — nesting-depth validation, stock
  counting (`compute_stock_count`), unique-version-folder pickup, drag
  validation into the subtree — pure and unit-testable offline;
- listing-folder row decorations ("(active)" / "(unassociated)", stock
  counts) and the **Received Items** fresh-count badge (the inbox
  itself is an ordinary folder the grid fills; no protocol needed —
  the badge and decorations are doable ahead of the transport).

The special folder types are already resolved
(`FolderType::{Inbox, Outbox, MarketplaceListings, MarketplaceStock,
MarketplaceVersion}`); moving items in / out already works through the
normal move / drag paths.

Reference (Firestorm, read-only): `llmarketplacefunctions`,
`llpanelmarketplaceinbox`, `llmarketplacenotifications`.

## Parity-audit addendum (2026-08-19)

Parity-audit extension: Received-Items (inbox) folder visibility
toggles — show the inbox folder in the regular inventory tree
(`FSShowInboxFolder`) and always show the inbox button/panel even when
empty (`FSAlwaysShowInboxButton`).

## From gridspec-marketplace (2026-10-19)

Second Life grants `DirectDelivery` to a storeless avatar and answers its
every route `404 Not found` (`text/plain`), which the client reads as "not a
merchant" and, for the listings, as an SLM error; OpenSim grants none
(`book/src/gridspec/economy.md` § Marketplace). The fake grid's Second Life
flavour serves exactly that answer, so the storeless path (the reference's
"not a merchant" listings window) can be e2e-tested offline. A merchant's
answers are unmeasured.

## Done (2026-12-26)

The new `sl-viewer-inventory/src/marketplace/` is the reference's
`LLMarketplaceData` and the marketplace half of `llinventorybridge.cpp` /
`llinventoryfunctions.cpp`, inside the main inventory window:

- `data`: the merchant probe (sent once the region grants `DirectDelivery`),
  the listings by listing folder (id, listed state, version folder, edit page,
  count on hand) with the reverse version-folder index, which listings wait
  for the service, and every reply folded in. An update the service did not
  take raises `AlertMerchantListingNotUpdated` with the edit page; a failure
  raises `MerchantUnprocessableEntity` or `MerchantTransactionFailed` (the
  merchant probe's failure is silent).
- `tree`: a snapshot of the listings with the structure rules: depth, stock
  count (`compute_stock_count`), the unique version folder, what may be sold
  (links, no-transfer, worn, Library, calling cards, mixed stock) and the
  item, stock-item, folder-count and depth limits of
  `can_move_item_to_marketplace` / `can_move_folder_to_marketplace`.
- `validate`: `validate_marketplacelistings`, the report and, when fixing,
  the plan (version and stock folders created, items moved, emptied folders
  trashed, stock folders split).
- `moving`: `move_item_to_marketplacelistings` /
  `move_folder_to_marketplacelistings` as plans.
- `ops`: the plan carried out in order, the steps after a folder creation
  held until the grid names the folder it made (AIS3 mints its own id). A
  creation unanswered for 30 s gives the plan up and says so
  (`ViewerRequestNoReply`).
- `inbox`: Received Items (see below).

A merchant without a Marketplace Listings folder gets one made. Its subtree is
kept fetched, and the listings are kept consistent with their folders
(`update_marketplace_category`): a listing folder moved out is archived, a
version folder moved out is unset, a listed listing whose version folder
emptied is unlisted (`AlertMerchantVersionFolderEmpty`), and a changed stock
count is sent. A server `SLM_UPDATE_FOLDER` alert is the marketplace's (the
notices host leaves it): a deleted listing is forgotten, any other is read
again.

The folder menu heads with the listing block, shown inside the listings only
and gated as `addMarketplaceContextMenuOptions` gates it: Create listing,
Associate listing, Get (Refresh) listing (with
`MarketplaceListingsLogging`), Check for errors, Edit listing, List, Unlist,
Activate and Deactivate. New Folder is greyed in a version folder at its
folder limit or too deep. Both menus end with Copy / Move to Marketplace
Listings for a merchant's sellable row (`canListOnMarketplace[Now]`), and the
item menu has Edit listing inside a listing. Create listing fixes a listing
that does not check out first (`MerchantForceValidateListing`) or refuses
with its first error (`MerchantListingFailed`); List fixes the version
folder; Activate refuses with `MerchantFolderActivationFailed`; a listing
with no or several version folders says `AlertMerchantListingActivateRequired`
and a split stock folder `AlertMerchantStockFolderSplit`.

Drags and pastes into or out of the listings go through the marketplace, with
the reference's confirmations in its order (`ConfirmMerchantUnlist`,
`…ActiveChange`, `…ClearVersion`, `ConfirmListingCutOrDelete`,
`ConfirmMerchantMoveInventory`, a paste asking only for an active change) and
a refused row named in `MerchantPasteFailed`. A link pasted in is refused.
Delete (menu and key) asks the reference's delete confirmations first.
Copying folders that hold no-copy items asks `ConfirmCopyToMarketplace`, and
Yes moves those items along (`begin_marketplace_copy`). Wearing or attaching
from the listings is refused (`AlertMerchantListingCannotWear`).

The listings' folder rows draw the reference's suffix after the name — the
listing id and `(listed)`, `(active)`, `(out of stock)`, `(stock=N)` /
`(max=N)` (`=updating...` while counted), `(updating...)` — bold while
listed, with the version-folder icon two levels in.

Received Items: `FSShowInboxFolder` (on), `FSAlwaysShowInboxButton`,
`LastInventoryInboxActivity` (per account) and `InventoryInboxToggleState`.
A "Received Items (N)" button under the list counts the entries that arrived
since the folder was last opened, less those selected since. It shows when
the folder is not in the tree or the setting asks for it, and opens the
folder.

Unit tests cover the depths, stock counts and refusals, the protected folder
types, the check and fix of a loose item, a no-copy item and mixed stock, the
moves of an item to the root and a listing and of a folder (moved and
copied), the refused drops, the fetched listings, the update not taken, the
failures, the single probe, the plan executor and its deadline, the move and
delete confirmations, the menu conditions, the labels, the consistency
checks, the fresh count and the bar layout.

Deliberate differences:

- No separate Marketplace Listings floater (its All / Unassociated tabs, the
  not-a-merchant page): the listings are worked in the main inventory, where
  the reference also offers them.
- Associate Listing and the Check for Errors report are viewer-original
  notifications (`MarketplaceAssociateListing` with an id field,
  `MarketplaceValidationReport` with the report as its body) rather than
  floaters.
- An update the service answered with nothing is read again at once, not
  after five seconds.
- A refused drop is said in `MerchantPasteFailed` after the drop, not in a
  drag tooltip, and a drop of several rows asks one confirmation (the first
  row's).
- A copied folder is not followed by a fixing check of where it landed.
- The listings are fetched when the merchant probe answers, not when a
  listings floater opens.
- The suffixes are English, as every other row decoration.
- Received Items reveals the folder in the main tree rather than in a panel
  below it, and a folder in it is new by its newest item's date (folders
  carry none on the wire).
- Rename and Properties inside a listed listing ask no confirmation.

Not checked live (OpenSim grants no `DirectDelivery`; it needs a merchant
account on Second Life).
