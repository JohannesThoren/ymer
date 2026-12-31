//! E-20: ljud på 3DS via DSP:n (ndsp). Samma mixer som på skrivbordet (`ymer_game::audio`) blandar
//! röstena till en mono 16-bitarsström på `RATE` Hz; den skickas till DSP-kanal 0 i en kö av
//! `BUFFERS` korta buffertar (i linjärminne) som fylls på när DSP:n spelat klart dem. Kön är
//! ca 0,7 s, så ett långt varv (upp till ca 0,6 s) ger inget hack i ljudet.
//!
//! Utan DSP-firmware (`sdmc:/3ds/dspfirm.cdc`, dumpas med DSP1) går `Ndsp::new` inte att öppna;
//! då körs spelet utan ljud, och kommandona tas ändå emot så att kön inte växer.

use ctru::linear::LinearAllocator;
use ctru::services::ndsp::wave::{Status, Wave};
use ctru::services::ndsp::{AudioFormat, Channel, Ndsp};
use std::sync::Mutex;

use ymer_game::audio::{AudioPlayer, Mixer};
use ymer_game::game_runtime::GameRuntime;

/// Utsamplingsfrekvens (Hz): samma som ljudfilerna, så mixern inte behöver omsampla.
pub const RATE: u32 = 22_050;
/// Antal buffertar i DSP-kön och samplingar i varje (ca 93 ms).
const BUFFERS: usize = 8;
const SAMPLES: usize = 2048;

type Buffer = Box<[u8], LinearAllocator>;

pub struct Audio<'n> {
    player: AudioPlayer,
    channel: Channel<'n>,
    /// I lådor: libctru håller pekare till vågornas `ndspWaveBuf`, så en våg får aldrig flyttas
    /// efter att den köats.
    #[allow(clippy::vec_box)]
    waves: Vec<Box<Wave<Buffer>>>,
    /// Nästa buffert i kön som ska fyllas (i ordning, så DSP:n spelar dem i ordning).
    next: usize,
    scratch: Vec<i16>,
}

/// Fyller `wave` med nästa samplingar ur mixern och skriver ut dem till minnet DSP:n läser.
fn fill(mixer: &Mutex<Mixer>, scratch: &mut [i16], wave: &mut Wave<Buffer>) {
    mixer
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .mix(scratch);
    if let Ok(bytes) = wave.get_buffer_mut() {
        for (dst, s) in bytes.chunks_exact_mut(2).zip(scratch.iter()) {
            dst.copy_from_slice(&s.to_le_bytes());
        }
        // SAFETY: bytes är en levande bit linjärminne; DSP:n läser ur RAM, inte ur datacachen.
        unsafe {
            let _ = ctru_sys::DSP_FlushDataCache(bytes.as_ptr().cast(), bytes.len() as u32);
        }
    }
}

impl<'n> Audio<'n> {
    /// `None` om DSP-kanalen inte gick att öppna.
    pub fn new(ndsp: &'n Ndsp) -> Option<Self> {
        let mut channel = ndsp.channel(0).ok()?;
        channel.set_format(AudioFormat::PCM16Mono);
        channel.set_sample_rate(RATE as f32);
        let mut audio = Self {
            player: AudioPlayer::new(RATE),
            channel,
            waves: Vec::new(),
            next: 0,
            scratch: vec![0; SAMPLES],
        };
        for _ in 0..BUFFERS {
            let buffer: Buffer = Box::new_in([0u8; SAMPLES * 2], LinearAllocator);
            let mut wave = Box::new(Wave::new(buffer, AudioFormat::PCM16Mono, false));
            fill(audio.player.mixer(), &mut audio.scratch, &mut wave);
            let _ = audio.channel.queue_wave(&mut wave);
            audio.waves.push(wave);
        }
        Some(audio)
    }

    /// Tar modulens ljudkommandon och fyller på kön med de buffertar DSP:n spelat klart.
    pub fn pump(&mut self, game: &mut GameRuntime) {
        let commands = game.take_audio();
        if !commands.is_empty() {
            self.player.apply(commands, &|name| game.asset_bytes(name));
        }
        // Högst hälften av kön per varv, så ett varv med mycket att fylla inte blir långt.
        for _ in 0..BUFFERS / 2 {
            let wave = &mut self.waves[self.next];
            if !matches!(wave.status(), Status::Done) {
                break;
            }
            fill(self.player.mixer(), &mut self.scratch, wave);
            let _ = self.channel.queue_wave(wave);
            self.next = (self.next + 1) % BUFFERS;
        }
    }
}

/// Ljudet utan DSP: tar emot kommandona så att kön i `GameRuntime` inte växer.
pub fn drain(game: &mut GameRuntime) {
    let _ = game.take_audio();
}
