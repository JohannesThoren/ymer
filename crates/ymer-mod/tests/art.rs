use ymer_mod::{ModPack, load_art};

fn png(w: u32, h: u32, rgb: bool, fill: [u8; 4]) -> Vec<u8> {
    use image::{ImageEncoder, codecs::png::PngEncoder};
    let px: Vec<u8> = (0..w * h)
        .flat_map(|_| {
            if rgb {
                fill[..3].to_vec()
            } else {
                fill.to_vec()
            }
        })
        .collect();
    let mut out = Vec::new();
    let color = if rgb {
        image::ExtendedColorType::Rgb8
    } else {
        image::ExtendedColorType::Rgba8
    };
    PngEncoder::new(&mut out)
        .write_image(&px, w, h, color)
        .unwrap();
    out
}

fn pack(id: &str, files: Vec<(&str, Vec<u8>)>) -> ModPack {
    let mut all = vec![(
        "mod.json".to_string(),
        format!(r#"{{"id":"{id}","version":"1","api":1,"name":"{id}"}}"#).into_bytes(),
    )];
    all.extend(files.into_iter().map(|(n, c)| (n.to_string(), c)));
    ModPack::from_files(all).unwrap()
}

#[test]
fn a_png_under_art_becomes_a_named_rgba_image() {
    let p = pack(
        "a",
        vec![("art/floor.png", png(16, 16, false, [1, 2, 3, 255]))],
    );
    let imgs = load_art(&[&p], 16).unwrap();
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].name, "floor");
    assert_eq!((imgs[0].width, imgs[0].height), (16, 16));
    assert_eq!(&imgs[0].rgba[..4], &[1, 2, 3, 255]);
    assert_eq!(imgs[0].rgba.len(), 16 * 16 * 4);
}

#[test]
fn subfolders_become_part_of_the_name_and_other_files_are_ignored() {
    let p = pack(
        "a",
        vec![
            ("art/ui/panel.png", png(32, 16, false, [9, 9, 9, 255])),
            ("art/notes.txt", b"hej".to_vec()),
            ("sprites/x.png", png(16, 16, false, [0, 0, 0, 255])),
        ],
    );
    let imgs = load_art(&[&p], 16).unwrap();
    assert_eq!(imgs.len(), 1);
    assert_eq!(imgs[0].name, "ui/panel");
    assert_eq!(imgs[0].width / 16, 2, "två rutor bred");
}

#[test]
fn rgb_png_gets_an_opaque_alpha() {
    let p = pack("a", vec![("art/x.png", png(16, 16, true, [5, 6, 7, 0]))]);
    let imgs = load_art(&[&p], 16).unwrap();
    assert_eq!(&imgs[0].rgba[..4], &[5, 6, 7, 255]);
}

#[test]
fn a_later_pack_replaces_an_earlier_image_with_the_same_name_in_place() {
    let a = pack(
        "a",
        vec![
            ("art/floor.png", png(16, 16, false, [1, 1, 1, 255])),
            ("art/wall.png", png(16, 16, false, [2, 2, 2, 255])),
        ],
    );
    let b = pack(
        "b",
        vec![
            ("art/floor.png", png(16, 16, false, [9, 9, 9, 255])),
            ("art/extra.png", png(16, 16, false, [3, 3, 3, 255])),
        ],
    );
    let imgs = load_art(&[&a, &b], 16).unwrap();
    let names: Vec<&str> = imgs.iter().map(|i| i.name.as_str()).collect();
    assert_eq!(names, ["floor", "wall", "extra"]);
    assert_eq!(imgs[0].rgba[0], 9, "b:s golv vann");
}

#[test]
fn a_pack_without_art_gives_nothing() {
    let p = pack("a", vec![]);
    assert!(load_art(&[&p], 16).unwrap().is_empty());
}

fn err(files: Vec<(&str, Vec<u8>)>) -> String {
    load_art(&[&pack("zoo", files)], 16).unwrap_err().0
}

#[test]
fn bad_names_are_rejected_with_the_file_and_pack() {
    let ok = || png(16, 16, false, [0, 0, 0, 255]);
    for bad in ["art/Floor.png", "art/a b.png", "art/.png", "art/ö.png"] {
        let e = err(vec![(bad, ok())]);
        assert!(
            e.contains(bad) && e.contains("zoo") && e.contains("namn"),
            "{bad}: {e}"
        );
    }
}

#[test]
fn sizes_must_be_whole_cells_and_not_huge() {
    let e = err(vec![("art/a.png", png(20, 16, false, [0, 0, 0, 255]))]);
    assert!(e.contains("art/a.png") && e.contains("16"), "{e}");
    let e = err(vec![("art/a.png", png(1040, 16, false, [0, 0, 0, 255]))]);
    assert!(e.contains("art/a.png") && e.contains("1024"), "{e}");
}

#[test]
fn a_broken_png_is_rejected() {
    let e = err(vec![("art/a.png", b"inte en png".to_vec())]);
    assert!(e.contains("art/a.png") && e.contains("zoo"), "{e}");
}
