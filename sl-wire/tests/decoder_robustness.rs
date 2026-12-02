//! The decoder fuzz targets, replayed on the stable toolchain.
//!
//! `fuzz/` holds libFuzzer targets for the decoders that read unauthenticated
//! network bytes — the three LLSD forms, the notecard asset and a raw LLUDP
//! datagram. libFuzzer needs nightly, so it is run by hand; this test keeps
//! what it has established checked on every build. It judges each input by
//! the same rules, `#[path]`-including the targets' own `checks.rs`, over:
//!
//! - the committed seeds (`fuzz/seeds/<target>/`);
//! - every reproducer a fuzz run has found (`fuzz/regressions/<target>/`);
//! - a few thousand deterministic mutations of the seeds — bit flips, byte
//!   overwrites, insertions, deletions, truncations and spliced repeats.
//!
//! And it adds the one invariant libFuzzer's limits only approximate: the
//! bytes a decode allocates are bounded by a fixed multiple of its input. A
//! decoder that trusts a length or count field to size a buffer fails this at
//! once, however little memory the machine is short of.
//!
//! There is deliberately a single `#[test]`: allocation is counted by a global
//! allocator, so a second test running on another thread of the same process
//! would be counted too. (nextest runs each test in its own process anyway.)

/// The invariants, shared verbatim with the libFuzzer targets.
#[path = "../../fuzz/src/checks.rs"]
pub mod checks;

#[cfg(test)]
mod test {
    use std::alloc::System;
    use std::path::{Path, PathBuf};

    use stats_alloc::{INSTRUMENTED_SYSTEM, Region, StatsAlloc};

    use crate::checks::Target;

    /// Counts every allocation the test makes.
    #[global_allocator]
    static GLOBAL: &StatsAlloc<System> = &INSTRUMENTED_SYSTEM;

    /// Bytes any decode may allocate however short its input: room for the
    /// fixed-size tables and small buffers a parser starts with, and for a
    /// zero-tailed datagram field's zero fill (at most a 64 KiB variable).
    const ALLOCATION_ALLOWANCE: usize = 1024 * 1024;

    /// Bytes a decode may allocate per input byte, on top of the allowance.
    /// The largest legitimate expansion is a zero-coded datagram — two bytes
    /// unpack to 255 — which the datagram check then copies into the decoded
    /// fields, encodes, decodes and encodes again.
    const ALLOCATION_PER_INPUT_BYTE: usize = 1024;

    /// Mutations derived from each seed.
    const MUTATIONS_PER_SEED: usize = 400;

    /// A small xorshift generator: deterministic, so a failure reproduces,
    /// and dependency-free.
    #[derive(Debug)]
    struct Rng(u64);

    impl Rng {
        /// The next 64 random bits.
        const fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13_u8;
            self.0 ^= self.0 >> 7_u8;
            self.0 ^= self.0 << 17_u8;
            self.0
        }

        /// A value in `0..bound` (`0` when `bound` is `0`).
        fn below(&mut self, bound: usize) -> usize {
            let bound = u64::try_from(bound).unwrap_or(u64::MAX);
            usize::try_from(self.next().checked_rem(bound).unwrap_or(0)).unwrap_or(0)
        }

        /// A random byte.
        fn byte(&mut self) -> u8 {
            u8::try_from(self.next() & 0xff).unwrap_or(0)
        }
    }

    /// Applies one to three random edits to a copy of `seed`.
    fn mutate(seed: &[u8], rng: &mut Rng) -> Vec<u8> {
        let mut data = seed.to_vec();
        for _ in 0..=rng.below(3) {
            let at = rng.below(data.len().saturating_add(1));
            match rng.below(6) {
                0 => {
                    if let Some(byte) = data.get_mut(at) {
                        *byte ^= 1_u8 << rng.below(8);
                    }
                }
                1 => {
                    let value = rng.byte();
                    if let Some(byte) = data.get_mut(at) {
                        *byte = value;
                    }
                }
                2 => data.insert(at, rng.byte()),
                3 => {
                    if at < data.len() {
                        data.remove(at);
                    }
                }
                4 => data.truncate(at),
                _ => {
                    let len = rng.below(16).min(data.len().saturating_sub(at));
                    let chunk = data.get(at..at.saturating_add(len)).unwrap_or(&[]).to_vec();
                    for _ in 0..rng.below(8) {
                        data.splice(at..at, chunk.iter().copied());
                    }
                }
            }
        }
        data
    }

    /// The files in `dir`, sorted by name; none when it does not exist.
    fn inputs_in(dir: &Path) -> Result<Vec<(PathBuf, Vec<u8>)>, std::io::Error> {
        if !dir.is_dir() {
            return Ok(Vec::new());
        }
        let mut paths = fs_err::read_dir(dir)?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()?;
        paths.sort();
        paths
            .into_iter()
            .filter(|path| path.is_file())
            .map(|path| fs_err::read(&path).map(|data| (path, data)))
            .collect()
    }

    /// Runs one input through `target` and checks the allocation bound.
    fn check_one(target: Target, origin: &str, data: &[u8]) -> Result<(), String> {
        let region = Region::new(GLOBAL);
        let verdict = target.check(data);
        let stats = region.change();
        verdict
            .map_err(|violation| format!("{} ({origin}, {data:?}): {violation}", target.name()))?;
        let grown = usize::try_from(stats.bytes_reallocated).unwrap_or(0);
        let allocated = stats.bytes_allocated.saturating_add(grown);
        let bound = data
            .len()
            .saturating_mul(ALLOCATION_PER_INPUT_BYTE)
            .saturating_add(ALLOCATION_ALLOWANCE);
        if allocated > bound {
            return Err(format!(
                "{} ({origin}, {} input bytes): allocated {allocated} bytes, over the bound of {bound}",
                target.name(),
                data.len()
            ));
        }
        Ok(())
    }

    #[test]
    fn decoders_survive_seeds_regressions_and_mutations() -> Result<(), Box<dyn std::error::Error>>
    {
        let fuzz_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fuzz");
        let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
        for target in Target::ALL {
            let seeds = inputs_in(&fuzz_dir.join("seeds").join(target.name()))?;
            assert!(!seeds.is_empty(), "{} has no seeds", target.name());
            let regressions = inputs_in(&fuzz_dir.join("regressions").join(target.name()))?;
            for (path, data) in seeds.iter().chain(&regressions) {
                check_one(target, &path.display().to_string(), data)?;
            }
            for (path, seed) in &seeds {
                for round in 0..MUTATIONS_PER_SEED {
                    let mutated = mutate(seed, &mut rng);
                    let origin = format!("mutation {round} of {}", path.display());
                    check_one(target, &origin, &mutated)?;
                }
            }
        }
        Ok(())
    }
}
