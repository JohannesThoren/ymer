//! Värdens svar på ABI v2-importerna (tid, slump, indata). Egenskapen känner inte till
//! motorns typer: `ymer-runtime` implementerar den över sina `Time`- och `Input`-resurser.
//! Tangent- och knappkoderna är de som står i `docs/abi.md`.

/// Varför en lagringsoperation misslyckades. Koden är det som modulen får tillbaka från
/// importen (se `docs/abi.md`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StorageFault {
    /// Nyckeln är tom, för lång eller innehåller tecken som inte är tillåtna.
    InvalidKey,
    /// Värdet är större än gränsen per värde.
    ValueTooLarge,
    /// Spelets samlade lagring skulle bli större än gränsen.
    QuotaExceeded,
    /// Lagringen svarade inte (diskfel, eller ingen lagring finns).
    Io,
}

impl StorageFault {
    /// ABI-koden (negativ) som importerna returnerar.
    pub fn code(self) -> i32 {
        match self {
            StorageFault::InvalidKey => -3,
            StorageFault::ValueTooLarge => -4,
            StorageFault::QuotaExceeded => -5,
            StorageFault::Io => -6,
        }
    }
}

/// Allt en modul kan fråga värden om. Standardimplementationerna är neutrala (noll,
/// falskt), så en värd bara behöver implementera det den kan svara på.
pub trait HostApi: Send {
    /// Sekunder sedan spelet startade.
    fn time_seconds(&self) -> f64 {
        0.0
    }
    /// Sekunder sedan förra bildrutan.
    fn delta_seconds(&self) -> f32 {
        0.0
    }
    /// Nästa tal ur värdens deterministiska slumpgenerator.
    fn random_u32(&mut self) -> u32 {
        0
    }
    /// Hålls tangenten med den här koden nere?
    fn key_down(&self, _code: u32) -> bool {
        false
    }
    /// Trycktes tangenten ned den här bildrutan?
    fn key_pressed(&self, _code: u32) -> bool {
        false
    }
    /// Muspekarens läge i fönsterpixlar.
    fn mouse_position(&self) -> [f32; 2] {
        [0.0, 0.0]
    }
    /// Hålls musknappen nere? 0 vänster, 1 höger, 2 mitten, 3 bakåt, 4 framåt.
    fn mouse_down(&self, _button: u32) -> bool {
        false
    }
    /// E-14: trycktes musknappen ned den här bildrutan? Samma koder som `mouse_down`.
    fn mouse_pressed(&self, _button: u32) -> bool {
        false
    }
    /// E-14: mushjulet sedan förra bildrutan, `[x, y]` i rader (ett hack = 1); positivt y är
    /// hjulet uppåt (bort från användaren), positivt x åt höger.
    fn mouse_wheel(&self) -> [f32; 2] {
        [0.0, 0.0]
    }
    /// E-14: är pekaren över en UI-nod som tar klick (modulens UI eller motorns)?
    fn ui_has_pointer(&self) -> bool {
        false
    }
    /// E-14: punkten i världen under fönsterpixeln `(x, y)` genom den aktiva kameran, där
    /// linjen genom pixeln möter planet z = 0. `None` utan kamera eller fönsterstorlek.
    fn screen_to_world(&self, _x: f32, _y: f32) -> Option<[f32; 3]> {
        None
    }
    /// E-13: tecknen som skrevs sedan förra bildrutan (UTF-8, tolkade av fönstersystemet).
    fn text_input(&self) -> String {
        String::new()
    }
    /// E-10: byt till scenen `path` i slutet av bildrutan. 0 köad, -1 saknas, -5 ingen scen,
    /// -6 värden kan inte byta scen (standard). Sökvägen är redan kontrollerad.
    fn scene_load(&mut self, _path: &ScenePath) -> i32 {
        -6
    }
    /// E-10: spara världen som scen till `path` i slutet av bildrutan. 0 köad, -6 kan inte.
    fn scene_save(&mut self, _path: &ScenePath) -> i32 {
        -6
    }
    /// E-10: instansiera scenen `path` under entiteten `parent` (0 = ingen); id:t som scenens
    /// första rot får, eller 0 vid fel (standard).
    fn scene_spawn(&mut self, _path: &ScenePath, _parent: u32) -> u32 {
        0
    }
    /// E-10: namnet (sökvägen) på den laddade scenen; tomt om värden inte vet.
    fn scene_current(&self) -> String {
        String::new()
    }
    /// Läser värdet under `key`; `Ok(None)` om det saknas. Standard: ingen lagring finns.
    fn storage_read(&self, _key: &str) -> Result<Option<Vec<u8>>, StorageFault> {
        Err(StorageFault::Io)
    }
    /// Skriver (ersätter) värdet under `key`.
    fn storage_write(&mut self, _key: &str, _value: &[u8]) -> Result<(), StorageFault> {
        Err(StorageFault::Io)
    }
    /// Tar bort `key`; `Ok(true)` om den fanns.
    fn storage_remove(&mut self, _key: &str) -> Result<bool, StorageFault> {
        Err(StorageFault::Io)
    }
    /// E-1: ett stabilt handtag för texturen `name` (en fil i spelet, mods ovanpå); 0 är den
    /// vita rutan och svaret när filen saknas. Namnet är redan kontrollerat med
    /// [`valid_asset_path`]. Standard: alltid 0.
    fn texture_id(&mut self, _name: &str) -> u32 {
        0
    }
    /// E-2: filen `path` ur spelets filer (mods ovanpå); `None` om den saknas. Sökvägen är
    /// redan kontrollerad med [`valid_asset_path`]. Standard: inga filer.
    fn asset_read(&self, _path: &str) -> Option<Vec<u8>> {
        None
    }
    /// Finns filen `path`?
    fn asset_exists(&self, _path: &str) -> bool {
        false
    }
    /// Alla filer vars sökväg börjar med `prefix` (en strängprefix, tom = alla). Ordningen
    /// spelar ingen roll; importen sorterar och tar bort dubbletter.
    fn asset_list(&self, _prefix: &str) -> Vec<String> {
        Vec::new()
    }
    /// E-18: startargumentet `key` (kommandoradens `--key värde`); `Some("")` för en flagga
    /// utan värde. Nyckeln är redan kontrollerad med [`valid_launch_key`]. Standard: inga.
    fn launch_arg(&self, _key: &str) -> Option<String> {
        None
    }
    /// E-18: väggklockan i hela sekunder sedan 1970-01-01 UTC. Standard: 0.
    fn unix_seconds(&self) -> u64 {
        0
    }
    /// E-18: [`PLATFORM_NATIVE`], [`PLATFORM_WEB`] eller [`PLATFORM_UNKNOWN`] (standard).
    fn platform(&self) -> u32 {
        PLATFORM_UNKNOWN
    }
}

/// `platform()`: värden har inte sagt vilken plattform den är.
pub const PLATFORM_UNKNOWN: u32 = 0;
/// `platform()`: native (fönster på Windows, macOS eller Linux, eller headless).
pub const PLATFORM_NATIVE: u32 = 1;
/// `platform()`: webbläsaren.
pub const PLATFORM_WEB: u32 = 2;

/// Längsta nyckel som `launch_arg` tar emot, i bytes.
pub const MAX_LAUNCH_KEY_BYTES: usize = 64;

/// Nyckelregeln för `launch_arg` (se `docs/abi.md`): 1 till 64 bytes av `A-Z a-z 0-9 _ - .`,
/// inte först `-` eller `.`. Runnerns `--nyckel` följer samma regel.
pub fn valid_launch_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_LAUNCH_KEY_BYTES
        && !key.starts_with(['-', '.'])
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

/// E-10: var en scen ligger: en fil i spelet (mods ovanpå) eller en nyckel i spelets lagring
/// (`storage:<nyckel>`; `:` får aldrig finnas i en filsökväg, så formen är entydig).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ScenePath {
    Asset(String),
    Storage(String),
}

/// Prefixet för en scen i lagringen.
pub const SCENE_STORAGE_PREFIX: &str = "storage:";

impl ScenePath {
    /// Tolkar en scensökväg: `storage:` följt av en lagringsnyckel (1 till 128 bytes av
    /// `A-Z a-z 0-9 . _ -`, inte först `.`) eller en filsökväg enligt [`valid_asset_path`].
    pub fn parse(path: &str) -> Option<ScenePath> {
        match path.strip_prefix(SCENE_STORAGE_PREFIX) {
            Some(key) => valid_storage_key(key).then(|| ScenePath::Storage(key.to_string())),
            None => valid_asset_path(path, false).then(|| ScenePath::Asset(path.to_string())),
        }
    }

    /// Tillbaka till textformen (`storage:<nyckel>` eller filsökvägen).
    pub fn as_text(&self) -> String {
        match self {
            ScenePath::Asset(p) => p.clone(),
            ScenePath::Storage(k) => format!("{SCENE_STORAGE_PREFIX}{k}"),
        }
    }
}

/// Lagringsnycklarnas regel (se `docs/abi.md`, "Storage"); lagringen själv kontrollerar igen.
pub fn valid_storage_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 128
        && !key.starts_with('.')
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// Längsta sökväg som `asset_*`-importerna tar emot, i bytes.
pub const MAX_ASSET_PATH_BYTES: usize = 256;

/// Sökvägsreglerna för `asset_read`, `asset_exists` och `asset_list` (se `docs/abi.md`):
/// relativ, `/` som separator, 1 till 256 bytes UTF-8, inga tomma delar, inga `.` eller `..`,
/// inga `\`, `:` eller styrtecken. Med `prefix` (för `asset_list`) får den vara tom eller
/// sluta med `/`.
pub fn valid_asset_path(path: &str, prefix: bool) -> bool {
    if path.len() > MAX_ASSET_PATH_BYTES {
        return false;
    }
    let body = if prefix {
        if path.is_empty() {
            return true;
        }
        path.strip_suffix('/').unwrap_or(path)
    } else {
        path
    };
    if body.is_empty()
        || body
            .chars()
            .any(|c| c == '\\' || c == ':' || c.is_control())
    {
        return false;
    }
    body.split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Värden en modul får innan någon har satt en egen.
pub(crate) struct NoHost;

impl HostApi for NoHost {}
