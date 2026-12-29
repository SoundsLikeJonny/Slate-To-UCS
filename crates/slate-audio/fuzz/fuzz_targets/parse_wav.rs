//! libFuzzer entry point for the RIFF/WAVE, BWF and RF64 chunk walker.
//!
//! `slate_audio::parse` sniffs the container magic and walks the same chunk loop for
//! both, so one target covers WAV and RF64 instead of splitting the corpus in two.

#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let _ = slate_audio::parse(data);
});
