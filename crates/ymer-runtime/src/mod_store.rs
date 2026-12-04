//! Lagring av modpaket för plattformar utan mods-mapp (webben): spelaren lägger till `.pak`-filer
//! i launchern och de sparas här tills nästa besök. Egenskapen är ren data – IndexedDB-varianten
//! på wasm32 bor i `web_mods`.

/// Största `.pak` som tas emot. Större filer är nästan säkert fel fil, och hela filen ligger
/// flera gånger i minnet.
pub const MAX_PAK_BYTES: usize = 64 * 1024 * 1024;

/// Ett nyckel-värde-lager för paketbytes, nycklat på filnamnet.
pub trait ModStore {
    /// Sparar paketet; samma namn ersätter det gamla.
    fn put(&mut self, name: &str, bytes: Vec<u8>) -> Result<(), String>;
    fn remove(&mut self, name: &str) -> Result<(), String>;
    /// Fyller lagrets minne med paket som redan ligger sparade (efter en omladdning), utan att
    /// skriva dem igen. Utan detta kan Spela inte se dem.
    fn restore(&mut self, files: Vec<(String, Vec<u8>)>);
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

    fn restore(&mut self, files: Vec<(String, Vec<u8>)>) {
        for (name, bytes) in files {
            let _ = self.put(&name, bytes);
        }
    }

    fn all(&self) -> Vec<(String, Vec<u8>)> {
        self.items.clone()
    }
}

/// Något som hände i webbläsaren medan spelet kör (filväljare, IndexedDB). Skickas via en
/// inkorg som appen tömmer varje frame; typen är inte wasm-gated så att logiken kan testas
/// på native.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WebModEvent {
    /// Sparade paket lästes upp ur lagret vid start.
    Restored(Vec<(String, Vec<u8>)>),
    /// Spelaren valde filer i filväljaren.
    Picked(Vec<(String, Vec<u8>)>),
    /// Att spara eller ta bort i lagret misslyckades.
    StoreFailed(String),
    /// En fil avvisades innan den lästes (t.ex. för stor); texten visas för spelaren.
    Rejected(String),
    /// Det finns inget varaktigt lager (t.ex. privat läge); mods minns inte till nästa gång.
    Unavailable(String),
}

use bevy_ecs::prelude::World;

use crate::launcher::LauncherState;

/// Tar emot webbhändelser: uppdaterar launcherns lista och skriver nya paket till lagret. Ett
/// lagerfel ger en notis men tar inte bort modden ur listan – den fungerar den här sessionen.
pub fn apply_web_events(world: &mut World, store: &mut dyn ModStore, events: Vec<WebModEvent>) {
    for event in events {
        let Some(mut state) = world.get_resource_mut::<LauncherState>() else {
            return;
        };
        if let WebModEvent::Restored(files) = &event {
            store.restore(files.clone());
        }
        let to_store = state.apply_web_event(event);
        for (name, bytes) in to_store {
            if let Err(error) = store.put(&name, bytes) {
                state.apply_web_event(WebModEvent::StoreFailed(error));
            }
        }
    }
}

/// Tar bort ett paket ur lagret (listan och sparade val rensas redan av launchern).
pub fn apply_remove_request(world: &mut World, store: &mut dyn ModStore, id: &str) {
    if let Err(error) = store.remove(id)
        && let Some(mut state) = world.get_resource_mut::<LauncherState>()
    {
        state.apply_web_event(WebModEvent::StoreFailed(error));
    }
}

/// Lagrets paket, utlagda i världen när spelaren trycker Spela så att spelets setup kan läsa
/// dem utan att känna till lagret.
#[derive(bevy_ecs::prelude::Resource, Debug, Clone, Default, PartialEq, Eq)]
pub struct StoredMods(pub Vec<(String, Vec<u8>)>);

pub fn stage_stored_mods(world: &mut World, store: &dyn ModStore) {
    world.insert_resource(StoredMods(store.all()));
}
