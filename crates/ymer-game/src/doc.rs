//! Gränssnittet mellan spelets UI och den som ritar det: [`DocumentView`] (vad spelet ger varje
//! bildruta) och [`DocumentFocus`] (om pekaren eller tangentbordet är upptaget av UI:t).
//! Fönstrets värd (`ymer_runtime::doc_host::DocHost`) använder dem; de behövs också utan fönster.

use bevy_ecs::prelude::*;
use ymer_ui::prelude::*;

/// Vad spelet implementerar.
pub trait DocumentView {
    /// Dokumentet att visa den här framen, eller `None` när inget gränssnitt är uppe.
    fn document(&mut self, world: &mut World) -> Option<Document>;
    /// Klick och andra händelser från dokumentet som `document` just gav.
    fn handle(&mut self, world: &mut World, events: &Events);
    /// Vyns storlek i logiska punkter, innan `document` anropas den här framen. Vyer som
    /// bygger sitt träd efter fönstrets storlek (spelmodulens UI) läser den; standard gör inget.
    fn viewport(&mut self, _viewport: Rect) {}
}

/// Ligger i världen medan en [`DocumentView`] används.
#[derive(Resource, Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DocumentFocus {
    /// Pekaren är över gränssnittet – spelet ska ignorera musklick.
    pub pointer_over: bool,
    /// Ett textfält har tangentbordsfokus: spelet ska inte tolka tangenter som rörelse.
    pub keyboard_captured: bool,
}
