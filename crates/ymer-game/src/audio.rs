//! E-20: ljud. Modulen ber om ljud med `audio_play` och `audio_stop` (se `docs/abi.md`); här finns
//! det plattformsoberoende: kommandokön, WAV-avkodning och en mixer som fyller en mono
//! 16-bitarsbuffert. Plattformen (cpal på skrivbordet, ndsp på 3DS) hämtar buffertar ur
//! [`Mixer::mix`] och skickar dem till ljudkortet.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub use ymer_script::AUDIO_CHANNELS;

/// Det modulen bett om sedan förra bildrutan, i den ordning anropen kom.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AudioCommand {
    Play {
        channel: u32,
        name: String,
        volume_pct: u32,
        looping: bool,
    },
    Stop {
        channel: u32,
    },
}

/// Ett avkodat ljud: mono, 16 bitar.
#[derive(Clone, Debug)]
pub struct Wav {
    pub rate: u32,
    pub samples: Arc<[i16]>,
}

const IMA_STEPS: [i32; 89] = [
    7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31, 34, 37, 41, 45, 50, 55, 60, 66,
    73, 80, 88, 97, 107, 118, 130, 143, 157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449,
    494, 544, 598, 658, 724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272,
    2499, 2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630, 9493,
    10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086, 29794, 32767,
];
const IMA_INDEX: [i32; 8] = [-1, -1, -1, -1, 2, 4, 6, 8];

/// Mono IMA ADPCM i block (`adpcm_ima_wav`): 4 byte huvud (sampling, stegindex) och sedan två
/// 4-bitarskoder per byte, den låga först. Ett fyra gånger mindre alternativ till 16-bitars PCM.
fn decode_ima(data: &[u8], block_align: usize) -> Vec<i16> {
    let mut out = Vec::with_capacity(data.len() * 2);
    for block in data.chunks(block_align.max(5)) {
        if block.len() < 4 {
            break;
        }
        let mut pred = i32::from(i16::from_le_bytes([block[0], block[1]]));
        let mut index = i32::from(block[2]).clamp(0, 88);
        out.push(pred as i16);
        for byte in &block[4..] {
            for code in [byte & 15, byte >> 4] {
                let step = IMA_STEPS[index as usize];
                // Samma avrundning som ffmpegs och Microsofts avkodare.
                let diff = ((2 * i32::from(code & 7) + 1) * step) >> 3;
                pred = (if code & 8 != 0 {
                    pred - diff
                } else {
                    pred + diff
                })
                .clamp(-32768, 32767);
                index = (index + IMA_INDEX[usize::from(code & 7)]).clamp(0, 88);
                out.push(pred as i16);
            }
        }
    }
    out
}

/// Läser en WAV: 16-bitars PCM (mono eller stereo; stereo blandas ner till mono) eller mono
/// IMA ADPCM.
pub fn decode_wav(bytes: &[u8]) -> Result<Wav, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("ingen WAV-fil".into());
    }
    let (mut rate, mut channels, mut ok_format) = (0u32, 0u16, false);
    let (mut adpcm, mut block_align) = (false, 0usize);
    let mut fact = None;
    let mut pos = 12;
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = pos + 8;
        let Some(end) = body.checked_add(len).filter(|e| *e <= bytes.len()) else {
            return Err("chunk pekar utanför filen".into());
        };
        if id == b"fmt " {
            if len < 16 {
                return Err("för kort fmt-chunk".into());
            }
            let f = &bytes[body..end];
            let format = u16::from_le_bytes([f[0], f[1]]);
            channels = u16::from_le_bytes([f[2], f[3]]);
            rate = u32::from_le_bytes([f[4], f[5], f[6], f[7]]);
            let bits = u16::from_le_bytes([f[14], f[15]]);
            block_align = usize::from(u16::from_le_bytes([f[12], f[13]]));
            adpcm = format == 0x11 && bits == 4 && channels == 1;
            ok_format = adpcm || (format == 1 && bits == 16 && (channels == 1 || channels == 2));
        } else if id == b"fact" && len >= 4 {
            fact = Some(u32::from_le_bytes([
                bytes[body],
                bytes[body + 1],
                bytes[body + 2],
                bytes[body + 3],
            ]) as usize);
        } else if id == b"data" {
            if !ok_format || rate == 0 {
                return Err(
                    "bara 16-bitars PCM (mono eller stereo) och mono IMA ADPCM stöds".into(),
                );
            }
            let raw: Vec<i16> = if adpcm {
                let mut all = decode_ima(&bytes[body..end], block_align);
                if let Some(n) = fact {
                    all.truncate(n);
                }
                all
            } else {
                bytes[body..end]
                    .chunks_exact(2)
                    .map(|c| i16::from_le_bytes([c[0], c[1]]))
                    .collect()
            };
            let samples: Vec<i16> = if channels == 2 {
                raw.chunks_exact(2)
                    .map(|p| ((i32::from(p[0]) + i32::from(p[1])) / 2) as i16)
                    .collect()
            } else {
                raw
            };
            return Ok(Wav {
                rate,
                samples: samples.into(),
            });
        }
        pos = end + (len & 1);
    }
    Err("saknar data-chunk".into())
}

struct Voice {
    name: String,
    samples: Arc<[i16]>,
    /// Position i källans samplingar.
    pos: f64,
    /// Källsamplingar per utsampling.
    step: f64,
    gain: f32,
    looping: bool,
}

/// Blandar upp till [`AUDIO_CHANNELS`] röster till en mono 16-bitarsström.
pub struct Mixer {
    out_rate: u32,
    voices: Vec<Option<Voice>>,
}

impl Mixer {
    pub fn new(out_rate: u32) -> Self {
        Self {
            out_rate: out_rate.max(1),
            voices: (0..AUDIO_CHANNELS).map(|_| None).collect(),
        }
    }

    /// Spelar `wav` på `channel` och ersätter det som spelas där. Spelas samma loopande ljud
    /// redan på kanalen ändras bara volymen, så ett upprepat anrop startar inte om musiken.
    pub fn play(&mut self, channel: u32, name: &str, wav: &Wav, volume_pct: u32, looping: bool) {
        let Some(slot) = self.voices.get_mut(channel as usize) else {
            return;
        };
        let gain = volume_pct.min(100) as f32 / 100.0;
        if let Some(v) = slot
            .as_mut()
            .filter(|v| looping && v.looping && v.name == name)
        {
            v.gain = gain;
            return;
        }
        if wav.samples.is_empty() {
            *slot = None;
            return;
        }
        *slot = Some(Voice {
            name: name.to_string(),
            samples: Arc::clone(&wav.samples),
            pos: 0.0,
            step: f64::from(wav.rate) / f64::from(self.out_rate),
            gain,
            looping,
        });
    }

    pub fn stop(&mut self, channel: u32) {
        if let Some(slot) = self.voices.get_mut(channel as usize) {
            *slot = None;
        }
    }

    /// Fyller `out` (mono) med nästa samplingar; rösterna som är slut tas bort.
    pub fn mix(&mut self, out: &mut [i16]) {
        for o in out.iter_mut() {
            let mut sum = 0.0f32;
            for slot in &mut self.voices {
                let Some(v) = slot else { continue };
                let len = v.samples.len();
                let i = v.pos as usize;
                let frac = (v.pos - i as f64) as f32;
                let a = f32::from(v.samples[i]);
                let next = if i + 1 < len {
                    v.samples[i + 1]
                } else if v.looping {
                    v.samples[0]
                } else {
                    v.samples[i]
                };
                sum += (a + (f32::from(next) - a) * frac) * v.gain;
                v.pos += v.step;
                if v.pos >= len as f64 {
                    if v.looping {
                        v.pos -= len as f64;
                    } else {
                        *slot = None;
                    }
                }
            }
            *o = sum.round().clamp(f32::from(i16::MIN), f32::from(i16::MAX)) as i16;
        }
    }
}

/// Tar emot modulens kommandon, avkodar och cachar ljudfiler och styr den delade mixern.
pub struct AudioPlayer {
    mixer: Arc<Mutex<Mixer>>,
    /// Avkodade ljud per namn; `None` för filer som saknas eller inte gick att avkoda.
    cache: HashMap<String, Option<Wav>>,
}

impl AudioPlayer {
    pub fn new(out_rate: u32) -> Self {
        Self {
            mixer: Arc::new(Mutex::new(Mixer::new(out_rate))),
            cache: HashMap::new(),
        }
    }

    /// Mixern som ljudkortets återanrop läser ur.
    pub fn mixer(&self) -> &Arc<Mutex<Mixer>> {
        &self.mixer
    }

    /// Kör kommandona i ordning. `read` ger filens bytes ur spelets tillgångar.
    pub fn apply(&mut self, commands: Vec<AudioCommand>, read: &dyn Fn(&str) -> Option<Vec<u8>>) {
        for command in commands {
            match command {
                AudioCommand::Play {
                    channel,
                    name,
                    volume_pct,
                    looping,
                } => {
                    let wav = self
                        .cache
                        .entry(name.clone())
                        .or_insert_with(|| match read(&name).map(|b| decode_wav(&b)) {
                            Some(Ok(w)) => Some(w),
                            Some(Err(err)) => {
                                log::warn!("ljudet {name}: {err}");
                                None
                            }
                            None => {
                                log::warn!("ljudet {name} saknas");
                                None
                            }
                        })
                        .clone();
                    if let Some(wav) = wav {
                        let mut m = self
                            .mixer
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        m.play(channel, &name, &wav, volume_pct, looping);
                    }
                }
                AudioCommand::Stop { channel } => {
                    let mut m = self
                        .mixer
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    m.stop(channel);
                }
            }
        }
    }
}
