//! Fuzz target: `Target::LlsdSerialized` — see `src/checks.rs` for what it checks.
#![no_main]

use libfuzzer_sys::fuzz_target;
use sl_client_fuzz::{Target, fuzz};

fuzz_target!(|data: &[u8]| fuzz(Target::LlsdSerialized, data));
