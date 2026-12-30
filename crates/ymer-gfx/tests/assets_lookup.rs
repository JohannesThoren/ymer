//! Namnuppslaget går genom en hashtabell; det ska ge samma svar som registret alltid gett.

use ymer_core::TextureId;
use ymer_gfx::Assets;

#[test]
fn textures_are_found_by_name_and_unknown_names_are_white() {
    let mut a = Assets::default();
    let names: Vec<String> = (0..200).map(|i| format!("art/20/tile_{i}.png")).collect();
    for (i, n) in names.iter().enumerate() {
        a.register_texture(n.clone(), TextureId(i as u32 + 1));
    }
    for (i, n) in names.iter().enumerate() {
        assert_eq!(a.texture(n), TextureId(i as u32 + 1), "{n}");
    }
    assert_eq!(a.texture(""), TextureId(0));
    assert_eq!(a.texture("art/20/saknas.png"), TextureId(0));
    // Ett namn som registreras igen byter id, som i en BTreeMap.
    a.register_texture(names[3].clone(), TextureId(999));
    assert_eq!(a.texture(&names[3]), TextureId(999));
    assert_eq!(a.texture_names().count(), 200);
}
