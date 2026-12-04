//! Lagring av modpaket för plattformar utan mods-mapp (webben): spelaren lägger till `.pak`-filer
//! i launchern och de sparas här tills nästa besök. Egenskapen är ren data – IndexedDB-varianten
//! på wasm32 bor i `web_mods`.

/// Ett nyckel-värde-lager för paketbytes, nycklat på filnamnet.
pub trait ModStore {
    /// Sparar paketet; samma namn ersätter det gamla.
    fn put(&mut self, name: &str, bytes: Vec<u8>) -> Result<(), String>;
    fn remove(&mut self, name: &str) -> Result<(), String>;
    /// Alla sparade paket i den ordning de lades till.
    fn all(&self) -> Vec<(String, Vec<u8>)>;
}

/// Lager i minnet – för test och som reserv när inget varaktigt lager finns.
#[derive(Debug, Default, Clone)]
pub struct MemoryStore {
    items: Vec<(String, Vec<u8>)>,
}

impl ModStore for MemoryStore {
    fn put(&mut self, name: &str, bytes: Vec<u8>) -> Result<(), String> {
        match self.items.iter_mut().find(|(n, _)| n == name) {
            Some(slot) => slot.1 = bytes,
            None => self.items.push((name.to_string(), bytes)),
        }
        Ok(())
    }

    fn remove(&mut self, name: &str) -> Result<(), String> {
        self.items.retain(|(n, _)| n != name);
        Ok(())
    }

    fn all(&self) -> Vec<(String, Vec<u8>)> {
        self.items.clone()
    }
}
