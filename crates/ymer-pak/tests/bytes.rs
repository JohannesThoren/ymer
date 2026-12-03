use ymer_core::AssetSource;
use ymer_pak::{PakArchive, PakWriter};

fn sample() -> PakWriter {
    let mut w = PakWriter::new();
    w.add(
        "a/text.json",
        br#"{"hej":"hej hej hej hej hej hej hej hej hej hej"}"#.repeat(20),
    );
    w.add("b.png", vec![1, 2, 3, 4, 5]);
    w
}

/// Byte-offset i indexet för fält `field` (0 = offset, 1 = stored, 2 = original) hos den första posten.
fn field_pos(bytes: &[u8], field: usize) -> usize {
    let index = u64::from_le_bytes(bytes[12..20].try_into().unwrap()) as usize;
    let name_len = u16::from_le_bytes(bytes[index..index + 2].try_into().unwrap()) as usize;
    index + 2 + name_len + field * 8
}

#[test]
fn bytes_round_trip_and_match_the_file_writer() {
    let w = sample();
    let bytes = w.to_bytes().unwrap();
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.pak");
    w.write(&path).unwrap();
    assert_eq!(
        bytes,
        std::fs::read(&path).unwrap(),
        "samma arkiv byte för byte"
    );

    let pak = PakArchive::from_bytes(bytes).unwrap();
    assert_eq!(pak.len(), 2);
    assert_eq!(pak.read("b.png").unwrap(), vec![1, 2, 3, 4, 5]);
    assert!(pak.read_to_string("a/text.json").unwrap().contains("hej"));
    let all = pak.read_all().unwrap();
    assert_eq!(
        all.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>(),
        ["a/text.json", "b.png"]
    );
}

#[test]
fn every_truncation_is_an_error_not_a_panic() {
    let bytes = sample().to_bytes().unwrap();
    for len in 0..bytes.len() {
        assert!(
            PakArchive::from_bytes(bytes[..len].to_vec()).is_err(),
            "len {len}"
        );
    }
}

#[test]
fn bad_magic_and_future_version_are_errors() {
    let mut bytes = sample().to_bytes().unwrap();
    bytes[0] = b'X';
    assert!(PakArchive::from_bytes(bytes.clone()).is_err());
    bytes[0] = b'J';
    bytes[4..8].copy_from_slice(&99u32.to_le_bytes());
    assert!(PakArchive::from_bytes(bytes).is_err());
}

#[test]
fn an_entry_pointing_outside_the_file_is_rejected() {
    let mut bytes = sample().to_bytes().unwrap();
    let pos = field_pos(&bytes, 1);
    bytes[pos..pos + 8].copy_from_slice(&u64::MAX.to_le_bytes());
    assert!(PakArchive::from_bytes(bytes).is_err());
}

#[test]
fn an_absurd_entry_count_is_rejected() {
    let mut bytes = sample().to_bytes().unwrap();
    bytes[8..12].copy_from_slice(&u32::MAX.to_le_bytes());
    assert!(PakArchive::from_bytes(bytes).is_err());
}

#[test]
fn a_lying_original_size_cannot_make_zstd_explode() {
    let mut w = PakWriter::new();
    w.add("z.json", vec![b'a'; 1_000_000]); // komprimeras till några byte
    let mut bytes = w.to_bytes().unwrap();
    let pos = field_pos(&bytes, 2);
    bytes[pos..pos + 8].copy_from_slice(&10u64.to_le_bytes()); // påstår 10 byte
    let pak = PakArchive::from_bytes(bytes).unwrap();
    assert!(pak.read("z.json").is_err());
}

#[test]
fn an_oversized_claimed_original_is_rejected_at_open() {
    let mut w = PakWriter::new();
    w.add("z.json", vec![b'a'; 1000]);
    let mut bytes = w.to_bytes().unwrap();
    let pos = field_pos(&bytes, 2);
    bytes[pos..pos + 8].copy_from_slice(&(u64::MAX / 2).to_le_bytes());
    assert!(PakArchive::from_bytes(bytes).is_err());
}

#[test]
fn a_flipped_byte_is_caught_by_the_checksum() {
    let mut bytes = sample().to_bytes().unwrap();
    let pos = field_pos(&bytes, 0);
    let offset = u64::from_le_bytes(bytes[pos..pos + 8].try_into().unwrap()) as usize;
    // Posterna är sorterade: b.png är andra; ta första postens data och vänd en bit.
    bytes[offset] ^= 0xff;
    let pak = PakArchive::from_bytes(bytes).unwrap();
    assert!(pak.read("a/text.json").is_err());
}
