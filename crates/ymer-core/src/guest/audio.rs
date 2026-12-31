//! E-20: sound (ABI imports `audio_play`, `audio_stop`; see `docs/abi.md`, "Audio"). A sound is a
//! 16-bit PCM WAV file in the game's files (`audio/theme.wav`). Calls have no result, so they
//! never change what a replay does. A bad path, a channel of [`CHANNELS`] or more, or a missing
//! file is ignored. On native (unit tests) the calls are noted in
//! [`super::test_host`] (`audio_calls`).

/// Channels a module can pick from (0 to 15). Playing on a busy channel replaces its sound.
pub const CHANNELS: u32 = 16;

/// Plays `path` on `channel` at `volume_pct` (0 to 100, more is clipped). With `looping` the sound
/// repeats until [`stop`]. Playing the same looping sound again on the same channel only changes
/// the volume, so music can be asked for every time a room loads.
pub fn play(channel: u32, path: &str, volume_pct: u32, looping: bool) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        super::host::ymer_audio_play(
            channel,
            path.as_ptr() as usize as u32,
            path.len() as u32,
            volume_pct,
            u32::from(looping),
        );
    }
    #[cfg(not(target_arch = "wasm32"))]
    super::test_host::set(|h| {
        h.audio_calls
            .push(format!("play {channel} {path} {volume_pct} {looping}"));
    });
}

/// Silences `channel`.
pub fn stop(channel: u32) {
    #[cfg(target_arch = "wasm32")]
    unsafe {
        super::host::ymer_audio_stop(channel);
    }
    #[cfg(not(target_arch = "wasm32"))]
    super::test_host::set(|h| h.audio_calls.push(format!("stop {channel}")));
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
    use super::super::test_host;

    #[test]
    fn calls_are_noted_in_order() {
        test_host::reset();
        super::play(0, "audio/theme.wav", 70, true);
        super::stop(0);
        let calls = {
            let mut v = Vec::new();
            test_host::set(|h| v = h.audio_calls.clone());
            v
        };
        assert_eq!(calls, ["play 0 audio/theme.wav 70 true", "stop 0"]);
    }
}
