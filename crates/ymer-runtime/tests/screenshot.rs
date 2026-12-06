use std::path::Path;

use ymer_runtime::screenshot::{bgra_to_rgba, encode_png, path_for};

#[test]
fn bgra_pixels_become_rgba_and_alpha_is_kept() {
    let bgra = vec![10, 20, 30, 255, 1, 2, 3, 128];
    assert_eq!(bgra_to_rgba(bgra), vec![30, 20, 10, 255, 3, 2, 1, 128]);
}

#[test]
fn encoded_png_decodes_back_to_the_same_pixels() {
    let rgba: Vec<u8> = (0..4 * 3 * 4).map(|i| i as u8).collect();
    let png = encode_png(4, 3, &rgba).unwrap();
    assert_eq!(&png[..4], b"\x89PNG");
    let img = image::load_from_memory(&png).unwrap().to_rgba8();
    assert_eq!((img.width(), img.height()), (4, 3));
    assert_eq!(img.into_raw(), rgba);
}

#[test]
fn a_wrong_buffer_size_is_an_error_not_a_panic() {
    assert!(encode_png(4, 3, &[0; 5]).is_err());
}

#[test]
fn paths_carry_the_timestamp_and_never_collide() {
    let dir = Path::new("shots");
    let a = path_for(dir, 1_700_000_000, |_| false);
    assert_eq!(a, dir.join("screenshot-1700000000.png"));
    let taken = a.clone();
    let b = path_for(dir, 1_700_000_000, |p| p == taken);
    assert_eq!(b, dir.join("screenshot-1700000000-2.png"));
    let both = [a.clone(), b.clone()];
    let c = path_for(dir, 1_700_000_000, |p| both.iter().any(|x| x == p));
    assert_eq!(c, dir.join("screenshot-1700000000-3.png"));
}
