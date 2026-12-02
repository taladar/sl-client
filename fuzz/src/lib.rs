//! The decoder fuzz targets' shared invariants; see [`checks`].

pub mod checks;

pub use checks::Target;

/// Runs `data` through `target`, panicking on a violated invariant so
/// libFuzzer records the input as a crash.
pub fn fuzz(target: Target, data: &[u8]) {
    if let Err(violation) = target.check(data) {
        panic!("{}: {violation}", target.name());
    }
}
