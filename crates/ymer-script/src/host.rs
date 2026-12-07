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
}

/// Värden en modul får innan någon har satt en egen.
pub(crate) struct NoHost;

impl HostApi for NoHost {}
