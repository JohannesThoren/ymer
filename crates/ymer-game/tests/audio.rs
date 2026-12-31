//! E-20: WAV-avkodning, mixern (kanaler, loop, omsampling) och `AudioPlayer` (kö -> mixer).

use std::cell::Cell;

use ymer_game::audio::{AudioCommand, AudioPlayer, Mixer, decode_wav};

fn wav(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
    let data: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data.len() as u32).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&channels.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2 * u32::from(channels)).to_le_bytes());
    b.extend_from_slice(&(2 * channels).to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&(data.len() as u32).to_le_bytes());
    b.extend_from_slice(&data);
    b
}

fn mix(m: &mut Mixer, n: usize) -> Vec<i16> {
    let mut out = vec![0i16; n];
    m.mix(&mut out);
    out
}

#[test]
fn decode_reads_mono_and_mixes_stereo_down() {
    let mono = decode_wav(&wav(22050, 1, &[100, -200, 300])).unwrap();
    assert_eq!(
        (mono.rate, &mono.samples[..]),
        (22050, &[100, -200, 300][..])
    );
    let stereo = decode_wav(&wav(44100, 2, &[100, 300, -200, 0])).unwrap();
    assert_eq!(
        (stereo.rate, &stereo.samples[..]),
        (44100, &[200, -100][..])
    );
}

#[test]
fn decode_rejects_other_formats_and_garbage() {
    assert!(decode_wav(b"nope").is_err());
    let mut float = wav(22050, 1, &[1, 2]);
    float[20] = 3; // format 3 = flyttal
    assert!(decode_wav(&float).is_err());
    let mut cut = wav(22050, 1, &[1, 2, 3, 4]);
    cut.truncate(cut.len() - 3); // datafältet pekar utanför filen
    assert!(decode_wav(&cut).is_err());
}

#[test]
fn plays_at_source_rate_with_volume_and_ends_silent() {
    let w = decode_wav(&wav(1000, 1, &[1000, 2000, 3000])).unwrap();
    let mut m = Mixer::new(1000);
    m.play(0, "a.wav", &w, 50, false);
    assert_eq!(mix(&mut m, 5), [500, 1000, 1500, 0, 0]);
}

#[test]
fn resamples_linearly_to_the_output_rate() {
    let w = decode_wav(&wav(1000, 1, &[0, 1000, 0])).unwrap();
    let mut m = Mixer::new(2000);
    m.play(0, "a.wav", &w, 100, false);
    assert_eq!(mix(&mut m, 5), [0, 500, 1000, 500, 0]);
}

#[test]
fn looping_wraps_and_stop_silences() {
    let w = decode_wav(&wav(1000, 1, &[10, 20, 30])).unwrap();
    let mut m = Mixer::new(1000);
    m.play(2, "a.wav", &w, 100, true);
    assert_eq!(mix(&mut m, 7), [10, 20, 30, 10, 20, 30, 10]);
    m.stop(2);
    assert_eq!(mix(&mut m, 3), [0, 0, 0]);
}

#[test]
fn channels_add_and_clip_instead_of_wrapping() {
    let loud = decode_wav(&wav(1000, 1, &[30000, 30000])).unwrap();
    let mut m = Mixer::new(1000);
    m.play(0, "a.wav", &loud, 100, false);
    m.play(1, "b.wav", &loud, 100, false);
    assert_eq!(mix(&mut m, 2), [i16::MAX, i16::MAX]);
}

#[test]
fn replaying_the_same_looping_sound_keeps_its_position_but_a_new_one_replaces_it() {
    let a = decode_wav(&wav(1000, 1, &[1, 2, 3, 4])).unwrap();
    let b = decode_wav(&wav(1000, 1, &[9, 9, 9, 9])).unwrap();
    let mut m = Mixer::new(1000);
    m.play(0, "a.wav", &a, 100, true);
    assert_eq!(mix(&mut m, 2), [1, 2]);
    m.play(0, "a.wav", &a, 100, true); // samma ljud: ingen omstart
    assert_eq!(mix(&mut m, 2), [3, 4]);
    m.play(0, "b.wav", &b, 100, true); // annat ljud: ersätter
    assert_eq!(mix(&mut m, 2), [9, 9]);
}

#[test]
fn player_decodes_once_ignores_missing_and_drives_the_mixer() {
    let bytes = wav(1000, 1, &[100, 200]);
    let reads = Cell::new(0);
    let read = |name: &str| {
        reads.set(reads.get() + 1);
        (name == "sfx/a.wav").then(|| bytes.clone())
    };
    let mut p = AudioPlayer::new(1000);
    let play = |channel| AudioCommand::Play {
        channel,
        name: "sfx/a.wav".into(),
        volume_pct: 100,
        looping: false,
    };
    p.apply(
        vec![
            play(0),
            AudioCommand::Play {
                channel: 1,
                name: "sfx/saknas.wav".into(),
                volume_pct: 100,
                looping: false,
            },
            play(2),
            AudioCommand::Stop { channel: 2 },
        ],
        &read,
    );
    assert_eq!(reads.get(), 2, "a.wav lästes en gång, saknas.wav en gång");
    let mut out = [0i16; 3];
    p.mixer().lock().unwrap().mix(&mut out);
    assert_eq!(out, [100, 200, 0]);
    p.apply(vec![play(0)], &read);
    assert_eq!(reads.get(), 2, "avkodningen cachas, även saknade filer");
}
