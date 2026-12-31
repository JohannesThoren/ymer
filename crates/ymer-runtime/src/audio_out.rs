//! E-20: ljudet på skrivbordet. `AudioOutput` hämtar modulens ljudkommandon varje bildruta och
//! styr en [`AudioPlayer`]; med funktionen `audio` hämtar ett cpal-återanrop buffertar ur
//! mixern. Utan funktionen (eller utan ljudkort) tas kommandona ändå emot, så kön inte växer.

use ymer_game::audio::AudioPlayer;
use ymer_game::game_runtime::GameRuntime;

/// Samplingsfrekvensen när inget ljudkort öppnades.
const FALLBACK_RATE: u32 = 44_100;

pub struct AudioOutput {
    player: AudioPlayer,
    #[cfg(feature = "audio")]
    _stream: Option<cpal::Stream>,
}

impl AudioOutput {
    pub fn open() -> Option<Self> {
        #[cfg(feature = "audio")]
        {
            return Some(match device::open() {
                Some((player, stream)) => Self { player, _stream: Some(stream) },
                None => {
                    log::warn!("inget ljudkort kunde öppnas; spelet körs utan ljud");
                    Self { player: AudioPlayer::new(FALLBACK_RATE), _stream: None }
                }
            });
        }
        #[cfg(not(feature = "audio"))]
        Some(Self { player: AudioPlayer::new(FALLBACK_RATE) })
    }

    /// Tar kommandona modulen köat och startar eller stoppar ljuden.
    pub fn pump(&mut self, game: &mut GameRuntime) {
        let commands = game.take_audio();
        if commands.is_empty() {
            return;
        }
        self.player.apply(commands, &|name| game.asset_bytes(name));
    }
}

#[cfg(feature = "audio")]
mod device {
    use std::sync::{Arc, Mutex};

    use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
    use cpal::{FromSample, SampleFormat, SizedSample};
    use ymer_game::audio::{AudioPlayer, Mixer};

    /// Öppnar standardljudkortet och en ström som läser ur spelarens mixer.
    pub fn open() -> Option<(AudioPlayer, cpal::Stream)> {
        let device = cpal::default_host().default_output_device()?;
        let supported = device.default_output_config().ok()?;
        let format = supported.sample_format();
        let config: cpal::StreamConfig = supported.into();
        let player = AudioPlayer::new(config.sample_rate);
        let mixer = Arc::clone(player.mixer());
        let channels = usize::from(config.channels);
        let stream = match format {
            SampleFormat::F32 => build::<f32>(&device, &config, mixer, channels),
            SampleFormat::I16 => build::<i16>(&device, &config, mixer, channels),
            SampleFormat::U16 => build::<u16>(&device, &config, mixer, channels),
            other => {
                log::warn!("ljudkortets format {other} stöds inte");
                return None;
            }
        }?;
        stream.play().ok()?;
        Some((player, stream))
    }

    fn build<T: SizedSample + FromSample<i16> + Send + 'static>(
        device: &cpal::Device,
        config: &cpal::StreamConfig,
        mixer: Arc<Mutex<Mixer>>,
        channels: usize,
    ) -> Option<cpal::Stream> {
        let mut scratch: Vec<i16> = Vec::new();
        device
            .build_output_stream(
                config,
                move |data: &mut [T], _| {
                    let frames = data.len() / channels.max(1);
                    scratch.resize(frames, 0);
                    mixer
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .mix(&mut scratch);
                    for (frame, s) in data.chunks_mut(channels.max(1)).zip(&scratch) {
                        frame.fill(T::from_sample(*s));
                    }
                },
                |err| log::warn!("ljudströmmen: {err}"),
                None,
            )
            .map_err(|err| log::warn!("kunde inte bygga ljudström: {err}"))
            .ok()
    }
}
