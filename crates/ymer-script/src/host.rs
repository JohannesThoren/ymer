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
    /// E-11: öppna en WebSocket mot `url` (redan kontrollerad med [`url_scheme`]); handtaget,
    /// eller 0 om schemat inte är tillåtet eller alla handtag används. Standard: inget nät.
    fn net_connect(&mut self, _url: &str) -> u32 {
        0
    }
    /// E-11: [`NET_CONNECTING`], [`NET_OPEN`], [`NET_CLOSED`] eller [`NET_ERROR`]. Ett okänt
    /// handtag är stängt.
    fn net_state(&mut self, _handle: u32) -> u32 {
        NET_CLOSED
    }
    /// E-11: köa en binär ram (redan högst [`MAX_NET_FRAME_BYTES`]). 0 köad, annars en
    /// negativ kod ur `docs/abi.md` (-3 okänt handtag, -5 kön full, -6 inte öppen).
    fn net_send(&mut self, _handle: u32, _frame: &[u8]) -> i32 {
        NET_UNKNOWN
    }
    /// E-11: längden på nästa mottagna ram utan att ta den; `Ok(None)` om ingen väntar,
    /// `Err(-3)` för ett okänt handtag.
    fn net_peek(&mut self, _handle: u32) -> Result<Option<usize>, i32> {
        Err(NET_UNKNOWN)
    }
    /// E-11: ta nästa mottagna ram (efter [`HostApi::net_peek`]).
    fn net_pop(&mut self, _handle: u32) -> Option<Vec<u8>> {
        None
    }
    /// E-11: stäng och släpp handtaget. Ett okänt handtag gör ingenting.
    fn net_close(&mut self, _handle: u32) {}
    /// E-12: starta en HTTP-förfrågan (redan kontrollerad); id:t, eller 0 om schemat inte är
    /// tillåtet eller för många förfrågningar pågår. Standard: inget nät.
    fn http_start(&mut self, _call: HttpCall) -> u32 {
        0
    }
    /// E-12: storleken på svarsbloben (`u32` status och kroppen) utan att ta den; `Ok(None)`
    /// medan förfrågan pågår, `Err(-3)` okänt id, `Err(-7)` förfrågan misslyckades (id:t släpps).
    fn http_peek(&mut self, _id: u32) -> Result<Option<usize>, i32> {
        Err(NET_UNKNOWN)
    }
    /// E-12: ta svarsbloben och släpp id:t (efter [`HostApi::http_peek`]).
    fn http_take(&mut self, _id: u32) -> Option<Vec<u8>> {
        None
    }
    /// E-12: glöm förfrågan; svaret kastas när det kommer. Ett okänt id gör ingenting.
    fn http_cancel(&mut self, _id: u32) {}
    /// E-15: antalet kolliderare som en kollisionsfråga går igenom (bränsle per fråga).
    fn collider_count(&self) -> usize {
        0
    }
    /// E-15: entitets-id:n (stigande) för kolliderare vars låda i x/y överlappar lådan med
    /// mitten `center` och halva storleken `half` (redan ändliga, `half` >= 0). Att bara
    /// nudda räknas inte. Standard: inga kolliderare.
    fn overlap_aabb(&self, _center: [f32; 2], _half: [f32; 2]) -> Vec<u32> {
        Vec::new()
    }
    /// E-15: närmaste kolliderare som strålen från `origin` i riktningen `dir` (enhetsvektor)
    /// träffar inom `max` (>= 0). Lådor som innehåller `origin` hoppas över.
    fn raycast(&self, _origin: [f32; 2], _dir: [f32; 2], _max: f32) -> Option<RayHit> {
        None
    }
    /// E-15: flytta lådan (`center`, `half`) med `delta` mot statisk geometri, x först och
    /// sedan y, som motorns fysik; nya mitten och kontaktbitarna ([`CONTACT_LEFT`] ...).
    /// Standard: inget i vägen.
    fn move_aabb(&self, center: [f32; 2], _half: [f32; 2], delta: [f32; 2]) -> ([f32; 2], u32) {
        ([center[0] + delta[0], center[1] + delta[1]], 0)
    }
    /// E-17: alla mods som runnern hittade, som JSON-lista sorterad efter id (se
    /// `docs/abi.md`, "Mods"). Standard: inga mods (`[]`).
    fn mods_list(&self) -> String {
        "[]".to_string()
    }
    /// E-17: antalet aktiva mods och SHA-256 över dem i id-ordning. Standard: inga mods och
    /// [`EMPTY_MODS_DIGEST`].
    fn mods_digest(&self) -> (u32, [u8; 32]) {
        (0, EMPTY_MODS_DIGEST)
    }
    /// E-17: slå på eller av modet `id` från nästa laddning (id:t är redan kontrollerat med
    /// [`valid_mod_id`]). 0 sparat, -1 okänt id, -6 valet kan inte sparas (standard).
    fn mods_set_enabled(&mut self, _id: &str, _on: bool) -> i32 {
        -6
    }
    /// E-20: spela ljudfilen `name` (en tillgångssökväg, redan kontrollerad) på `channel`
    /// (0 till `AUDIO_CHANNELS - 1`) och ersätt det som spelas där. `volume_pct` är 0 till 100.
    /// Utan retur: anropet får inte påverka modulens körning, så omspelningar förblir lika.
    fn audio_play(&mut self, _channel: u32, _name: &str, _volume_pct: u32, _looping: bool) {}
    /// E-20: tysta `channel` (redan kontrollerad).
    fn audio_stop(&mut self, _channel: u32) {}
}

/// E-20: antal ljudkanaler en modul kan välja bland.
pub const AUDIO_CHANNELS: u32 = 16;

/// E-15: en träff från `raycast`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RayHit {
    pub entity: u32,
    pub distance: f32,
    pub point: [f32; 2],
    /// Normalen på lådans sida som träffades (en axel, längd 1).
    pub normal: [f32; 2],
}

/// `move_aabb`: stoppad åt -x.
pub const CONTACT_LEFT: u32 = 1;
/// `move_aabb`: stoppad åt +x.
pub const CONTACT_RIGHT: u32 = 2;
/// `move_aabb`: stoppad åt -y (står på något).
pub const CONTACT_DOWN: u32 = 4;
/// `move_aabb`: stoppad åt +y.
pub const CONTACT_UP: u32 = 8;

/// E-17: `mods_digest` när inga mods är aktiva: SHA-256 av ingenting.
pub const EMPTY_MODS_DIGEST: [u8; 32] = [
    0xe3, 0xb0, 0xc4, 0x42, 0x98, 0xfc, 0x1c, 0x14, 0x9a, 0xfb, 0xf4, 0xc8, 0x99, 0x6f, 0xb9, 0x24,
    0x27, 0xae, 0x41, 0xe4, 0x64, 0x9b, 0x93, 0x4c, 0xa4, 0x95, 0x99, 0x1b, 0x78, 0x52, 0xb8, 0x55,
];

/// Längsta mod-id som `mods_set_enabled` tar emot, i bytes.
pub const MAX_MOD_ID_BYTES: usize = 64;

/// E-17: id-regeln för `mods_set_enabled`: 1 till 64 bytes av `a-z 0-9 _ -` (samma tecken som
/// `mod.json` tillåter).
pub fn valid_mod_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= MAX_MOD_ID_BYTES
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'_' | b'-'))
}

/// E-12: en HTTP-förfrågan från modulen, kontrollerad av importen (metod, adress, huvuden
/// sorterade efter namn, kropp).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpCall {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// `net_state`: anslutningen öppnas.
pub const NET_CONNECTING: u32 = 0;
/// `net_state`: öppen.
pub const NET_OPEN: u32 = 1;
/// `net_state`: stängd (även ett okänt handtag).
pub const NET_CLOSED: u32 = 2;
/// `net_state`: fel (anslutningen misslyckades, bröts eller överskred en gräns).
pub const NET_ERROR: u32 = 3;
/// Största ram som `net_send` tar och `net_recv` lämnar ut, i bytes.
pub const MAX_NET_FRAME_BYTES: usize = 64 * 1024;
/// Längsta kö av ramar per handtag och riktning.
pub const MAX_NET_QUEUE_FRAMES: usize = 256;
/// Högsta antal öppna handtag per modul.
pub const MAX_NET_HANDLES: usize = 4;
/// Längsta adress, i bytes.
pub const MAX_URL_BYTES: usize = 2048;
/// Högsta antal HTTP-förfrågningar som pågår samtidigt per modul.
pub const MAX_HTTP_REQUESTS: usize = 4;
/// Största HTTP-kropp som modulen skickar (samma som en ram).
pub const MAX_HTTP_BODY_BYTES: usize = MAX_NET_FRAME_BYTES;
/// Största JSON med huvuden.
pub const MAX_HTTP_HEADERS_BYTES: usize = 16 * 1024;
/// Längsta metod (`GET`, `POST`, ...).
pub const MAX_HTTP_METHOD_BYTES: usize = 16;
/// Största svarskropp; ett större svar är ett misslyckande (-7).
pub const MAX_HTTP_RESPONSE_BYTES: usize = 1024 * 1024;
/// Koden för ett okänt handtag eller id.
pub const NET_UNKNOWN: i32 = -3;

/// Schemat (gemener) i en adress som `scheme://resten`, eller `None` om adressen inte går att
/// använda: längre än [`MAX_URL_BYTES`], utan `://`, utan något efter, med blanksteg eller
/// styrtecken, eller med ett schema som inte är `[a-z][a-z0-9+.-]*`.
pub fn url_scheme(url: &str) -> Option<String> {
    if url.len() > MAX_URL_BYTES || url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return None;
    }
    let (scheme, rest) = url.split_once("://")?;
    let mut chars = scheme.chars();
    let first = chars.next()?;
    if !first.is_ascii_alphabetic()
        || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '.' | '-'))
        || rest.is_empty()
        || rest.starts_with('/')
    {
        return None;
    }
    Some(scheme.to_ascii_lowercase())
}

/// `platform()`: värden har inte sagt vilken plattform den är.
pub const PLATFORM_UNKNOWN: u32 = 0;
/// `platform()`: native (fönster på Windows, macOS eller Linux, eller headless).
pub const PLATFORM_NATIVE: u32 = 1;
/// `platform()`: webbläsaren.
pub const PLATFORM_WEB: u32 = 2;
/// `platform()`: Nintendo 3DS (E-35).
pub const PLATFORM_3DS: u32 = 3;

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
