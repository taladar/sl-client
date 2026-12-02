# Textures & the Asset Pipeline

Second Life textures are JPEG-2000 (`.j2c`) codestreams, fetched over the
`GetTexture` [capability](../comms/caps.md). At the lowest level a client issues
`Command::FetchTexture` and receives the raw codestream as
`Event::TextureReceived` — no decoding, no caching, and the caller must manage
level of detail itself.

The **`sl-texture`** crate adds a higher-level pipeline on top of that: it
fetches, **decodes** (via OpenJPEG through the `jpeg2k` crate), and **caches**
textures in memory and on disk, so a texture is never fetched or decoded twice
while it is still referenced. Decoded pixels are canonical 8-bit RGBA, chosen so
they drop straight into a GPU texture.

## Level of detail

A texture's level of detail is a **discard level**: `0` is full resolution and
each higher level halves both dimensions, up to `5`. The `DiscardLevel` newtype
(in `sl-proto`, beside the [`j2c`](../comms/xfer.md) header parser) makes
out-of-range levels unrepresentable and orders so that a *smaller* discard level
is *finer* — "at least as fine as" is `<=`.

A JPEG-2000 codestream is progressive by resolution: a *prefix* of its bytes is
itself a valid, lower-resolution image. So a coarse level only needs the leading
bytes, fetched with an HTTP `Range` request, and OpenJPEG decodes directly to a
target level via its resolution-reduction factor.

## The store

`TextureStore::get(id, target).await` returns an `Arc<TextureEntry>` decoded to
**at least** the requested resolution, fetching and decoding only what is
missing. The store keeps only **weak** references to its entries, so a texture
becomes collectible as soon as the last external `Arc` drops — garbage
collection follows pointer counts, and a periodic `sweep()` prunes dead entries.

Requests for the same texture share work: a per-entry lock makes fetch and
decode **single-flight**, and an in-memory plus on-disk cache means a texture
held in memory (or present on disk) is never re-fetched. Decoding runs on a
`rayon` pool, off the caller's thread, bounded by a CPU-count semaphore. The
codestream and decoded pixels are shared as `bytes::Bytes` / `Arc`, so the data
is not copied as it moves between the fetch, the cache, and consumers.

## Upgrading and downgrading level of detail

One `TextureEntry` represents a texture across *all* levels of detail; its
decoded image is swapped in place, never duplicated per level. `set_lod`:

- **upgrades** to a finer level by fetching more of the codestream and
  re-decoding, and
- **downgrades** to a coarser level by **box-filter downsampling the existing
  RGBA8 pixels** — no re-decode, and independent of whether the codestream is
  still resident. This is how in-memory detail is *lowered* to reclaim memory
  (a `1024²` RGBA image is 4 MiB).

Because a downgrade frees the finer pixel buffer, it must not run while those
pixels are mapped to the GPU. A consumer takes a **lease**
(`entry.lease().await`) while it reads or uploads the pixels; a downgrade takes
the exclusive side of the same lock, so it waits until every lease is released
before swapping in the coarser image and freeing the old one.

## Progress, priority, and cancellation

For a viewer-style workload — many textures requested at once, then the agent
moves — the store offers a scheduling layer. `request(id, target, priority)`
returns a `TextureRequest` handle that is observable, cancellable, and
re-prioritizable:

- **Priority** is an abstract value; how a caller derives it (on-screen size,
  distance, ...) is left to the caller. A texture wanted by several distinct
  on-screen uses is *boosted*: the effective priority is the maximum requester
  priority plus a diminishing popularity term (`floor(log2(count))` scaled), so
  a texture many objects need outranks one few need at the same base priority,
  while urgency stays dominant.
- **Progress** is observable as `TextureProgress`: `Queued`, `ReadingDisk` vs
  `Downloading` (disk cache and network are distinguished), `Decoding`,
  `Ready(level)`, `Failed`, or `Cancelled` — polled or awaited via `changed()`.
- **Cancellation** is interest-counted: dropping the last handle for a texture
  withdraws the request and removes still-queued work, so a moved agent's
  now-irrelevant textures never start. Cancelling one requester never starves
  another that still wants the same texture.

A keyed priority queue admits the highest-priority queued request first when
work is bounded; a request cancelled while queued is removed before it runs.

## The on-disk cache

The store's disk cache is **byte-compatible with the Second Life / Firestorm
viewer's texture cache**, in its own dedicated directory: a `texture.entries`
index, a `texture.cache` file of 600-byte codestream heads, and per-texture
`<hex>/<uuid>.texture` body files. It reads and writes that format, so the cache
survives restarts and mirrors what a viewer would write. Entries are purged
least-recently-written first, down to 80% of the byte budget and under the
entry ceiling — the same `LruIndex` the mesh and generic-asset caches purge by,
from `sl-asset-sched`. A texture cache's defaults are `CacheLimits::TEXTURE`
(the viewer's million entries), not `CacheLimits::default()`.

## Using it from the tokio client

`sl-client-tokio` provides `ReqwestTextureFetcher`, a network backend over async
`reqwest` that fetches `GetTexture` byte ranges and whose capability URL the run
loop refreshes on each region change. Build a `TextureStore` over it (with an
optional on-disk cache directory) and drive it with `get` / `request`. The store
surface is re-exported from `sl-client-tokio` (`TextureStore`, `TextureRequest`,
`TextureProgress`, `Priority`, `CacheLimits`, ...).

The `texture-fetch-http` [conformance case](../conformance/overview.md)
exercises this end to end against a live grid: fetch and decode the plywood
texture to RGBA8, confirm a second request is served from cache, and downgrade
then re-upgrade its level of detail.

What each grid's asset capabilities answer as HTTP — which ranges they
honour, what they tell a cache, and what a missing asset gets — is measured
in [Grid Behaviour: Assets](../gridspec/assets.md). The one a fetcher has to
know: neither grid answers `416`, and a range that starts at or past the end
of an asset is answered with the **whole asset**. The store therefore reads
the asset's length from a partial answer's `Content-Range`
(`FetchChunk::total`) and stops there.

## Bevy

`sl-client-bevy` (on Bevy 0.20) bridges the store to Bevy's renderer:
`upload_decoded` turns a decoded RGBA8 texture into a `bevy::image::Image`,
ready to insert into `Assets<Image>` and use as a rendered texture. It is the
viewer's *only* path from pixels to a world texture, so the two decisions that
are easy to get silently wrong are made once: a `TextureUpload` argument says
whether the bytes are a picture or numbers a shader reads verbatim
(`TextureUpload::DATA`, linear — normal maps, noise fields, masks), and every
upload repeats on every axis, because Bevy's default clamp-to-edge smears a
face's edge texel wherever a UV leaves the unit square.

A picture drawn in the world (`TextureUpload::WORLD_COLOR`) is uploaded as
plain `Rgba8Unorm`, not `Rgba8UnormSrgb`, and the material's shader decodes the
sample with `sl_client_bevy::srgb` (`srgb_to_linear`). This follows the
reference viewer, which keeps its textures as `GL_RGBA8` and decodes in the
shader. The order matters wherever the sampler blends texels. Filtering the
encoded bytes turns a black-and-white blend into 128, while an sRGB format
decodes each texel first and gives about 188. A picture whose shader is not ours
and expects a linear sample, such as a UI image, uses `TextureUpload::UI_COLOR`
(`Rgba8UnormSrgb`). A media surface's image is shown both in the UI and on a
face, so it stays sRGB-format, and its face material says so with
`MAP_FLAG_BASE_DECODED`.
`upload_pixels` is the same upload for pixels the viewer generated itself (the
bump-map generator, the placeholder swatches).
`BevyTextureFetcher` is a blocking-HTTP `TextureFetcher` for a Bevy app
with no async runtime — build a `TextureStore` over it and drive `get`/`request`
by `block_on`-ing on a task/thread (the decode still runs off-thread on the
store's `rayon` pool). The store surface is re-exported from `sl-client-bevy`.

## Texture placement, and the flip that goes with it

A face does not simply show its texture: its texture entry carries **repeats**
(`scale_s` / `scale_t`), an **offset** and a **rotation**, which the reference
viewer applies to every texture coordinate in `xform` (`llface.cpp`) — recentre
on `(0.5, 0.5)`, rotate, scale, offset, un-recentre. `texture_uv_transform`
(`sl-client-bevy`) builds the same placement as a Bevy `Affine2`, and the same
maths is in `face_material.wesl` for the GPU texture-animation path.

The catch is which space it acts in. The reference works in Second Life's
**bottom-up** texture space, where row `t = 0` is the bottom of the image,
because it flips the decoded rows on upload. This viewer keeps images
**top-down** and flips the *coordinates* instead: every mesh stores `(s, 1 − t)`
in `ATTRIBUTE_UV_0`. Sampling the same texel therefore needs the placement
conjugated by that flip, `F ∘ xform ∘ F` with `F(u, v) = (u, 1 − v)`, not
`xform` itself. Against `xform` the rotation terms change sign and so does
`offset_t`.

This is easy to get wrong and hard to notice: the identity placement, plain
repeats and `offset_s` are all unaffected, which is nearly all content. Only a
**rotated** or vertically **offset** face shows it — a quarter turn comes out
180° from the reference, which reads as "upside down", and a sprite-sheet
flip-book starts on the bottom row and steps upwards. The catalogue scene's
`placement-identity` / `placement-rotated` / `placement-offset-t` prims wear a
four-quadrant texture for exactly this comparison, since a checker looks the
same whichever way it is turned.

The same placement is what a touch reports as its UV (`llDetectedTouchUV`,
`surface_info_from_hit`), which stays in Second Life's space: the flip applies
on the way in and again on the way out.

---

The store, decode, cache, and scheduler live in the `sl-texture` crate; the
`DiscardLevel` newtype and `j2c` header parsing live in `sl-proto`; the tokio
network backend and re-exports live in `sl-client-tokio`.

See also [Materials](materials.md), which shade surfaces on top of textures, and
[Meshes & the LLMesh Pipeline](meshes.md) — the mesh counterpart of this store,
sharing the same `sl-asset-sched` scheduler.
