//! E-10: scene control (ABI imports `scene_load`, `scene_save`, `scene_spawn`, `scene_current`;
//! see `docs/abi.md`, "Scenes"). A path is a scene file in the game (`levels/2.scene`, mods on
//! top) or `storage:<key>` for a scene saved with [`save`]. On native (unit tests) the calls go
//! to [`super::test_host`] (`assets`, `storage`, `scene_calls`, `scene_current`).

/// Why a scene call was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneError {
    /// No such file or storage key (-1).
    NotFound,
    /// The path breaks the rules (-3). [`save`] only takes `storage:<key>`.
    InvalidPath,
    /// The file is not a scene (-5).
    NotAScene,
    /// The host cannot do it (-6), for example a storage failure.
    Unavailable,
}

fn result(code: i32) -> Result<(), SceneError> {
    match code {
        0.. => Ok(()),
        -1 => Err(SceneError::NotFound),
        -3 => Err(SceneError::InvalidPath),
        -5 => Err(SceneError::NotAScene),
        _ => Err(SceneError::Unavailable),
    }
}

/// Replaces the scene at the end of this frame (after every system and the UI). The file is
/// read and checked now; the last `load` of a frame wins.
pub fn load(path: &str) -> Result<(), SceneError> {
    #[cfg(target_arch = "wasm32")]
    let code =
        unsafe { super::host::ymer_scene_load(path.as_ptr() as usize as u32, path.len() as u32) };
    #[cfg(not(target_arch = "wasm32"))]
    let code = super::test_host::scene_call("load", path, 0) as i32;
    result(code)
}

/// Saves the world as a scene to `storage:<key>` at the end of this frame (before a [`load`]
/// of the same frame).
pub fn save(path: &str) -> Result<(), SceneError> {
    #[cfg(target_arch = "wasm32")]
    let code =
        unsafe { super::host::ymer_scene_save(path.as_ptr() as usize as u32, path.len() as u32) };
    #[cfg(not(target_arch = "wasm32"))]
    let code = super::test_host::scene_call("save", path, 0) as i32;
    result(code)
}

/// Instantiates the scene (a prefab) under `parent` (0 = none) right after this system. Returns
/// the entity id its first root gets; it is valid from the next system on. `None` when the path
/// is invalid or missing, the file is not a scene, the scene is empty or `parent` was never an
/// entity.
pub fn spawn(path: &str, parent: u32) -> Option<u32> {
    #[cfg(target_arch = "wasm32")]
    let id = unsafe {
        super::host::ymer_scene_spawn(path.as_ptr() as usize as u32, path.len() as u32, parent)
    };
    #[cfg(not(target_arch = "wasm32"))]
    let id = super::test_host::scene_call("spawn", path, parent);
    (id != 0).then_some(id)
}

/// The loaded scene's path: the start scene, then the path of the last [`load`] that worked.
pub fn current() -> String {
    let bytes = super::assets::fetch(|out| {
        #[cfg(target_arch = "wasm32")]
        return unsafe {
            super::host::ymer_scene_current(out.as_mut_ptr() as usize as u32, out.len() as u32)
        };
        #[cfg(not(target_arch = "wasm32"))]
        super::test_host::with(|h| {
            let v = h.scene_current.as_bytes();
            if out.is_empty() {
                v.len() as i32
            } else if v.len() > out.len() {
                -2
            } else {
                out[..v.len()].copy_from_slice(v);
                v.len() as i32
            }
        })
    });
    bytes
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_default()
}
