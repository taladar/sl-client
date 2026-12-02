//! A Firestorm-compatible on-disk mesh cache in a dedicated directory.
//!
//! Each mesh is cached as one `<hex>/<uuid>.mesh` file (the subdirectory named
//! by the first character of the id, as the viewer's texture cache does),
//! holding the viewer's 12-byte preamble followed by the cached asset region:
//!
//! - **preamble** (12 bytes, little-endian): `version` (`1`), `header_size`
//!   (bytes of the mesh header), and `flags` (a bitmask of which blocks are
//!   present in the file — the `FLAG_SKIN` / `flag_lod` bits).
//! - **data**: the asset bytes from offset 0, i.e. the header followed by each
//!   fetched block written at its absolute header offset (gaps zero-padded), so
//!   a block at header offset `o` sits at file offset `12 + header_size + o` and
//!   the store can slice it out with the same offset arithmetic it uses for the
//!   network.
//!
//! All multi-byte preamble fields are little-endian. The cache is purged
//! least-recently-written-first when it exceeds its byte or entry ceiling; the
//! LRU order uses each file's modification time, rebuilt by a directory scan
//! when the cache is opened. That file handling is the shared [`FileCache`] of
//! `sl-asset-sched`; this module adds the preamble.

use std::path::PathBuf;

use bytes::Bytes;
pub use sl_asset_sched::CacheLimits;
use sl_asset_sched::{FileCache, get_u32_le as read_u32_le, put_u32_le as write_u32_le};
use sl_proto::Uuid;

/// The preamble format version this cache writes (`CACHE_PREAMBLE_VERSION`).
const PREAMBLE_VERSION: u32 = 1;
/// The 12-byte preamble length (`version`, `header_size`, `flags`).
const PREAMBLE_SIZE: usize = 12;
/// The `flags` bit for the skin block.
pub(crate) const FLAG_SKIN: u32 = 1 << 4_u32;
/// The `flags` bit for the convex physics block.
pub(crate) const FLAG_PHYSICS_CONVEX: u32 = 1 << 5_u32;
/// The `flags` bit for the triangle physics-mesh block.
pub(crate) const FLAG_PHYSICS_MESH: u32 = 1 << 6_u32;
/// The `.mesh` cache file extension.
const MESH_EXTENSION: &str = "mesh";

/// The `flags` bit for geometry LOD `index` (`0..4`).
pub(crate) const fn flag_lod(index: u8) -> u32 {
    match index {
        0 => 1,
        1 => 2,
        2 => 4,
        3 => 8,
        _other => 0,
    }
}

/// An in-memory mesh asset: the contiguous asset region (header + fetched blocks
/// at their absolute offsets, zero-padded), the header length, and a bitmask of
/// which blocks the region contains.
#[derive(Clone, Debug)]
pub struct AssetBytes {
    /// The contiguous asset bytes from offset 0.
    pub(crate) data: Bytes,
    /// The mesh header length in bytes.
    pub(crate) header_size: usize,
    /// The bitmask of blocks present in [`Self::data`].
    pub(crate) flags: u32,
}

impl AssetBytes {
    /// The contiguous asset bytes (header + fetched blocks from offset 0) —
    /// suitable to hand to [`decode_lod`](crate::decode::decode_lod). Exposed so an
    /// offline tool / test can decode a mesh straight from the disk cache
    /// ([`MeshDiskCache::read`]).
    #[must_use]
    pub fn data(&self) -> &[u8] {
        &self.data
    }

    /// A complete mesh asset fetched in one piece, with every block its header
    /// names and `data` covers marked present. `None` if `data` has no valid
    /// mesh header.
    #[must_use]
    pub fn from_whole(data: Bytes) -> Option<Self> {
        let (header, header_size) = crate::decode::parse_header(&data)?;
        let flags = crate::store::all_present_flags_from(Some(header), header_size, data.len());
        Some(Self {
            data,
            header_size,
            flags,
        })
    }

    /// An asset with only the header region fetched (no blocks yet).
    pub(crate) const fn header_only(data: Bytes, header_size: usize) -> Self {
        Self {
            data,
            header_size,
            flags: 0,
        }
    }

    /// The block bytes at absolute range `[start, end)`, if the region covers it.
    pub(crate) fn slice(&self, start: usize, end: usize) -> Option<Bytes> {
        if end > self.data.len() || start > end {
            return None;
        }
        Some(self.data.slice(start..end))
    }

    /// Returns a copy of this asset with `block` written at absolute offset
    /// `start` (growing and zero-padding the region as needed) and `flag` set.
    pub(crate) fn with_block(&self, start: usize, block: &[u8], flag: u32) -> Self {
        let end = start.saturating_add(block.len());
        let mut grown = Vec::with_capacity(self.data.len().max(end));
        grown.extend_from_slice(&self.data);
        if grown.len() < end {
            grown.resize(end, 0);
        }
        if let Some(target) = grown.get_mut(start..end) {
            target.copy_from_slice(block);
        }
        Self {
            data: Bytes::from(grown),
            header_size: self.header_size,
            flags: self.flags | flag,
        }
    }
}

/// A Firestorm-compatible per-UUID on-disk mesh cache in a dedicated directory.
#[derive(Debug)]
pub struct MeshDiskCache(FileCache<Uuid>);

impl MeshDiskCache {
    /// Opens (or creates) a cache in `dir`, rebuilding the LRU index from any
    /// existing `.mesh` files.
    ///
    /// # Errors
    ///
    /// Returns an error if `dir` cannot be created.
    pub fn open(dir: PathBuf, limits: CacheLimits) -> std::io::Result<Self> {
        FileCache::open(dir, MESH_EXTENSION, limits).map(Self)
    }

    /// Returns the cached asset for `id`, or `None` on a miss or any read error
    /// (treated as a miss, so a corrupt file just re-fetches).
    #[must_use]
    pub fn read(&self, id: Uuid) -> Option<AssetBytes> {
        decode_file(&self.0.read(id)?)
    }

    /// Stores `asset` for `id`, stamped with `now_unix` for LRU, then purges if
    /// over a ceiling.
    ///
    /// # Errors
    ///
    /// Returns an error if writing the cache file fails.
    pub fn write(&self, id: Uuid, asset: &AssetBytes, now_unix: u32) -> std::io::Result<()> {
        self.0.write(id, &encode_file(asset), now_unix)
    }
}

/// Serializes an [`AssetBytes`] to its on-disk form (12-byte preamble + data).
fn encode_file(asset: &AssetBytes) -> Vec<u8> {
    let header_size = u32::try_from(asset.header_size).unwrap_or(u32::MAX);
    let mut out = Vec::with_capacity(PREAMBLE_SIZE.saturating_add(asset.data.len()));
    write_u32_le(&mut out, PREAMBLE_VERSION);
    write_u32_le(&mut out, header_size);
    write_u32_le(&mut out, asset.flags);
    out.extend_from_slice(&asset.data);
    out
}

/// Parses an on-disk cache file into an [`AssetBytes`], or `None` if the bytes
/// are too short or carry an unrecognized preamble version.
fn decode_file(bytes: &[u8]) -> Option<AssetBytes> {
    let version = read_u32_le(bytes, 0)?;
    if version != PREAMBLE_VERSION {
        return None;
    }
    let header_size = usize::try_from(read_u32_le(bytes, 4)?).ok()?;
    let flags = read_u32_le(bytes, 8)?;
    let data = bytes.get(PREAMBLE_SIZE..)?;
    Some(AssetBytes {
        data: Bytes::copy_from_slice(data),
        header_size,
        flags,
    })
}

#[cfg(test)]
mod tests {
    use super::{AssetBytes, CacheLimits, MeshDiskCache};
    use bytes::Bytes;
    use pretty_assertions::assert_eq;
    use sl_proto::Uuid;

    /// A boxed error so tests can use `?` instead of disallowed `unwrap`/`expect`.
    type TestError = Box<dyn core::error::Error>;

    #[test]
    fn asset_with_block_pads_and_sets_flag() {
        let base = AssetBytes::header_only(Bytes::from(vec![1_u8, 2, 3, 4]), 4);
        // Write a 2-byte block at offset 6 (a 2-byte gap is zero-padded).
        let grown = base.with_block(6, &[9, 9], super::flag_lod(3));
        assert_eq!(grown.data.as_ref(), &[1, 2, 3, 4, 0, 0, 9, 9]);
        assert_eq!(grown.flags, super::flag_lod(3));
        assert_eq!(grown.slice(6, 8), Some(Bytes::from(vec![9_u8, 9])));
        assert_eq!(grown.slice(6, 99), None);
    }

    #[test]
    fn write_then_read_round_trips() -> Result<(), TestError> {
        let dir = std::env::temp_dir().join(format!("sl-mesh-disk-{}", std::process::id()));
        let _removed = fs_err::remove_dir_all(&dir);
        let cache = MeshDiskCache::open(dir.clone(), CacheLimits::default())?;
        let id = Uuid::from_u128(0xABCD);
        let asset = AssetBytes {
            data: Bytes::from(
                (0..500_u32)
                    .map(|n| u8::try_from(n & 0xFF).unwrap_or(0))
                    .collect::<Vec<_>>(),
            ),
            header_size: 40,
            flags: super::FLAG_SKIN | super::flag_lod(3),
        };
        cache.write(id, &asset, 1_700_000_000)?;
        let got = cache.read(id).ok_or("cache hit")?;
        assert_eq!(got.data, asset.data);
        assert_eq!(got.header_size, 40);
        assert_eq!(got.flags, asset.flags);
        // A fresh cache opened on the same dir reloads the entry (index scan).
        let reopened = MeshDiskCache::open(dir.clone(), CacheLimits::default())?;
        assert!(reopened.read(id).is_some());
        let _removed = fs_err::remove_dir_all(&dir);
        Ok(())
    }

    #[test]
    fn purge_evicts_oldest_over_byte_budget() -> Result<(), TestError> {
        let dir = std::env::temp_dir().join(format!("sl-mesh-disk-purge-{}", std::process::id()));
        let _removed = fs_err::remove_dir_all(&dir);
        let limits = CacheLimits {
            max_entries: 1024,
            max_bytes: 2000,
        };
        let cache = MeshDiskCache::open(dir.clone(), limits)?;
        let old = Uuid::from_u128(0x01);
        let new = Uuid::from_u128(0x02);
        let blob = |byte: u8| AssetBytes {
            data: Bytes::from(vec![byte; 1500]),
            header_size: 10,
            flags: 0,
        };
        cache.write(old, &blob(1), 100)?;
        cache.write(new, &blob(2), 200)?;
        assert!(cache.read(old).is_none(), "oldest should be purged");
        assert!(cache.read(new).is_some(), "newest should remain");
        let _removed = fs_err::remove_dir_all(&dir);
        Ok(())
    }
}
