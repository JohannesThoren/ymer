//! Interaktion: pekare och tangenter in, ändringar ut.
//!
//! Tillståndet hålls skilt från dokumentet, men *värdena* gör det inte.
//! Att bocka i en kryssruta ändrar noden, för det är noden som editorn
//! redigerar och spelkoden läser. Vad som råkar vara hovrat eller
//! fokuserat just den här sekunden hör däremot hemma här, och ska varken
//! sparas till fil eller synas i inspectorn.

use crate::edit::{self, Edit};
use crate::geom::{Rect, Vec2};
use crate::layout::LaidOut;
use crate::node::{Document, Kind, Node, clear_group};
use crate::text::{MonospaceMetrics, TextMeasure};

/// Vad som hänt med pekaren sedan förra framen.
#[derive(Debug, Clone, Copy, Default)]
pub struct Pointer {
    pub position: Vec2,
    /// Knappen hålls nere.
    pub down: bool,
    /// Knappen trycktes ned den här framen.
    pub pressed: bool,
    /// Knappen släpptes den här framen.
    pub released: bool,
    /// Det här nedtrycket är det andra i ett dubbelklick.
    ///
    /// Biblioteket har ingen klocka och ska inte skaffa sig en; den som
    /// bäddar in vet redan vad systemet räknar som ett dubbelklick.
    pub double: bool,
    /// Hjulets rörelse den här framen, i pixlar. Positiv y rullar nedåt i
    /// innehållet, som i alla andra gränssnitt.
    pub scroll: Vec2,
}

/// Tangenter som betyder något för ett textfält.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Backspace,
    Delete,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Enter,
    Tab,
    Escape,
    /// Markera allt i fältet: Ctrl+A, eller Cmd+A på en Mac. Den som bäddar
    /// in översätter kombinationen; biblioteket ser inga modifierare utom skift.
    SelectAll,
}

/// Allt gränssnittet får veta om en frame.
///
/// Texten kommer färdigtolkad från fönstersystemet – den som bäddar in
/// skickar in de tecken som faktiskt skrevs, inte råa tangentkoder.
/// Annars hade biblioteket behövt känna till tangentbordslayouter, och
/// en svensk å hade blivit fel.
#[derive(Debug, Clone, Default)]
pub struct Input {
    pub pointer: Pointer,
    /// Tecken som skrevs den här framen.
    pub text: String,
    /// Redigeringstangenter som trycktes ned.
    pub keys: Vec<Key>,
    /// Skift hålls nere: pilar, Home och End utökar markeringen i stället
    /// för att häva den.
    pub shift: bool,
}

impl Input {
    pub fn from_pointer(pointer: Pointer) -> Self {
        Self {
            pointer,
            ..Default::default()
        }
    }

    /// Trycktes tangenten den här framen?
    pub fn pressed_key(&self, key: Key) -> bool {
        self.keys.contains(&key)
    }
}

/// Interaktionsläget mellan frames.
#[derive(Debug, Clone, Default)]
pub struct State {
    pub hovered: Option<String>,
    pub pointer_down: bool,
    /// Noden som trycktes ned. Ett klick räknas först när pekaren
    /// släpps över *samma* nod – drar man ut och släpper händer inget,
    /// vilket är vad alla gränssnitt gör och vad folk förväntar sig.
    pressed: Option<String>,
    /// Noden som dras just nu, till exempel ett reglage. Den behåller
    /// pekaren även när den glider utanför sin egen rektangel; annars
    /// hade reglaget släppt så fort man drog lite för långt.
    active: Option<String>,
    /// Fältet som tar emot tangenter.
    pub focused: Option<String>,
    /// Öppen dropdown, om någon.
    pub open: Option<String>,
    /// Markörens plats i det fokuserade fältet, räknat i tecken.
    pub caret: usize,
    /// Markeringens andra ände, och fältet den gäller. Id:t följer med så att
    /// en markering aldrig följer fokus till ett annat fält – inte ens när den
    /// som bäddar in flyttar fokus själv. Se [`State::selection`].
    anchor: Option<(String, usize)>,
    /// Hur långt det fokuserade fältets text rullats för att markören ska
    /// synas: x i ett enradigt fält, x och y i en textruta.
    scroll: Option<(String, Vec2)>,
    /// Pekarens läge när dragningen började, och hur långt den flyttat
    /// sig. Ett sifferfält skiljer på att dras och att klickas, och
    /// skillnaden är just den här sträckan.
    drag_origin: Vec2,
    drag_distance: f32,
    /// Nedtrycket som pågår var det andra i ett dubbelklick. Släppet är
    /// det som räknas som klick, så flaggan måste överleva dit.
    pressed_double: bool,
    /// Pekarens senaste läge, så att ritaren kan hovra rader i en öppen
    /// dropdown utan att få pekaren skickad till sig separat.
    pointer_position: Vec2,
}

/// Vad som hände i gränssnittet den här framen.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Events {
    /// Id:n på knappar som klickades.
    pub clicked: Vec<String>,
    /// Id:n vars värde ändrades: kryssrutor, reglage, fält, dropdowns.
    pub changed: Vec<String>,
    /// Fält där Enter trycktes.
    pub submitted: Vec<String>,
    /// Noden under pekaren, om någon.
    pub hovered: Option<String>,
    /// Pekaren är över gränssnittet. Spelet bakom ska då inte reagera –
    /// samma problem som `DocumentFocus` löser för spelet.
    pub pointer_over_ui: bool,
    /// Id:n som dubbelklickades. En dubbelklickad nod rapporteras även
    /// som klickad, så den som bara bryr sig om klick slipper veta.
    pub double_clicked: Vec<String>,
    /// Hjulet togs av en rullbar yta. Spelet – eller editorns kamera –
    /// ska då inte också zooma.
    pub scroll_consumed: bool,
    /// Ett fält har tangentbordsfokus. Spelet ska då inte tolka WASD som
    /// rörelse medan någon skriver sitt namn.
    pub keyboard_captured: bool,
    /// Nya texter för textfält (`TextInput`, `TextArea`) som ändrades: `(id, text)`. Dokumentet
    /// byggs om varje frame, så den som äger texten läser den här i stället för ur noden.
    pub texts: Vec<(String, String)>,
    /// Nytt värde för varje nod i `changed`: kryssrutor, reglage, nummerfält, dropdowns och
    /// textfält. Samma skäl som `texts` – dokumentet byggs om, så värdet måste följa med.
    pub values: Vec<(String, crate::node::NodeValue)>,
}

impl Events {
    /// Dubbelklickades noden den här framen?
    pub fn was_double_clicked(&self, id: &str) -> bool {
        self.double_clicked.iter().any(|other| other == id)
    }

    pub fn was_clicked(&self, id: &str) -> bool {
        self.clicked.iter().any(|clicked| clicked == id)
    }

    /// Det nya värdet för `id` om det ändrades den här framen.
    pub fn value(&self, id: &str) -> Option<&crate::node::NodeValue> {
        self.values
            .iter()
            .find_map(|(other, value)| (other == id).then_some(value))
    }

    pub fn was_changed(&self, id: &str) -> bool {
        self.changed.iter().any(|changed| changed == id)
    }

    pub fn was_submitted(&self, id: &str) -> bool {
        self.submitted.iter().any(|submitted| submitted == id)
    }
}

impl State {
    pub fn pointer_position(&self) -> Vec2 {
        self.pointer_position
    }

    /// Det markerade spannet i det fokuserade fältet, `(början, slut)` i
    /// tecken, eller `None` när inget är markerat.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let (id, anchor) = self.anchor.as_ref()?;
        if self.focused.as_deref() != Some(id.as_str()) {
            return None;
        }
        edit::selection(Some(*anchor), self.caret)
    }

    /// Hur långt fältets text har rullats för att markören ska synas. Noll
    /// för alla fält utom det fokuserade.
    pub fn text_scroll(&self, id: &str) -> Vec2 {
        match &self.scroll {
            Some((owner, scroll)) if owner == id && self.focused.as_deref() == Some(id) => *scroll,
            _ => Vec2::ZERO,
        }
    }

    /// Markeringens andra ände i fältet `id`, om den hör dit.
    fn anchor_in(&self, id: &str) -> Option<usize> {
        match &self.anchor {
            Some((owner, anchor)) if owner == id => Some(*anchor),
            _ => None,
        }
    }

    /// Kortform när bara pekaren är intressant.
    pub fn update(
        &mut self,
        document: &mut Document,
        laid_out: &LaidOut,
        pointer: Pointer,
    ) -> Events {
        self.update_with(document, laid_out, &Input::from_pointer(pointer))
    }

    /// Matar in en frames indata och returnerar vad som hände.
    ///
    /// Dokumentet tas som `&mut` eftersom interaktion *är* en ändring av
    /// det: en ibockad ruta är ett nytt värde på noden, inte ett
    /// sidotillstånd som någon annan måste kopiera tillbaka.
    ///
    /// Mäter text som monospace. Ett klick i ett textfält hamnar då fel med
    /// ett proportionellt typsnitt – använd [`State::update_measured`] med
    /// samma mätning som layouten fick.
    pub fn update_with(
        &mut self,
        document: &mut Document,
        laid_out: &LaidOut,
        input: &Input,
    ) -> Events {
        self.update_measured(document, laid_out, input, &MonospaceMetrics::default())
    }

    /// Som [`State::update_with`], med den mätning layouten använde.
    ///
    /// Behövs för det som beror på var tecknen står: markören hamnar vid
    /// tecknet man klickade på, och pil upp och ned håller samma x.
    pub fn update_measured(
        &mut self,
        document: &mut Document,
        laid_out: &LaidOut,
        input: &Input,
        text: &dyn TextMeasure,
    ) -> Events {
        // En markering i ett fält som tappat fokus är borta, även om fokus
        // flyttades utifrån.
        if self.anchor.as_ref().map(|(id, _)| id) != self.focused.as_ref() {
            self.anchor = None;
        }
        let pointer = input.pointer;
        // Vad pekaren står på, och skilt från det: vad som går att
        // rapportera. En namnlös panel skymmer spelet utan att kunna
        // hovras eller klickas.
        let over = probe(document, laid_out, pointer.position);
        let hit = over.clone().filter(|id| !id.is_empty());

        let mut events = Events {
            hovered: hit.clone(),
            pointer_over_ui: over.is_some() || self.open.is_some(),
            ..Default::default()
        };

        self.hovered = hit.clone();
        self.pointer_down = pointer.down;
        self.pointer_position = pointer.position;

        // Hjulet först, och skilt från klick: man ska kunna rulla en lista
        // utan att markeringen i den ändras.
        if pointer.scroll != Vec2::ZERO
            && let Some(id) = scroll_target(document, laid_out, pointer.position)
        {
            self.scroll_by(document, laid_out, &id, pointer.scroll);
            events.scroll_consumed = true;
            events.pointer_over_ui = true;
        }

        // --- öppen dropdown tar pekaren först ---------------------------
        if let Some(open_id) = self.open.clone() {
            if pointer.pressed {
                match self.dropdown_option_at(document, laid_out, &open_id, pointer.position) {
                    Some(index) => {
                        if let Some(Kind::Dropdown { selected, .. }) =
                            document.find_mut(&open_id).map(|n| &mut n.kind)
                            && *selected != Some(index)
                        {
                            *selected = Some(index);
                            events.changed.push(open_id.clone());
                            // Returnerar nedan, förbi slutloopen som annars fyller `values`.
                            events.values.push((
                                open_id.clone(),
                                crate::node::NodeValue::Index(Some(index)),
                            ));
                        }
                        self.open = None;
                        return events;
                    }
                    None => {
                        // Klick utanför listan stänger den, utan att
                        // också räknas som ett klick på det som låg där.
                        self.open = None;
                        return events;
                    }
                }
            }
            events.pointer_over_ui = true;
        }

        // --- dragning ---------------------------------------------------
        if let Some(active) = self.active.clone() {
            if pointer.down {
                let delta = pointer.position - self.drag_origin;
                self.drag_distance += delta.x.abs() + delta.y.abs();
                if self.drag(document, laid_out, &active, pointer.position, delta, text) {
                    events.changed.push(active);
                }
                self.drag_origin = pointer.position;
                events.pointer_over_ui = true;
                events.keyboard_captured = self.focused.is_some();
                self.keep_caret_visible(document, laid_out, text);
                return events;
            }
            self.active = None;
        }

        // --- nedtryck ---------------------------------------------------
        if pointer.pressed {
            self.pressed = hit.clone();
            self.pressed_double = pointer.double;

            // Ett halvskrivet tal skrivs in när man klickar någon
            // annanstans. Att slänga det hade varit det vanligaste sättet
            // att tappa en inmatning.
            if let Some(previous) = self.focused.clone()
                && hit.as_deref() != Some(previous.as_str())
                && self.commit_number(document, &previous, &mut events)
            {
                // `commit_number` lade redan till händelsen.
            }

            // Fokus flyttas dit man tryckte, eller släpps.
            self.focused = hit.as_ref().and_then(|id| {
                document
                    .find(id)
                    .filter(|node| takes_keyboard(&node.kind))
                    .map(|_| id.clone())
            });
            // Markören hamnar där man tryckte. Ett dubbelklick markerar
            // ordet; annars börjar en markering som en dragning kan dra ut.
            if let Some(focused) = self.focused.clone() {
                let index = self.index_at(document, laid_out, &focused, pointer.position, text);
                if pointer.double {
                    let (start, end) = self.word_at(document, &focused, index);
                    self.anchor = Some((focused.clone(), start));
                    self.caret = end;
                } else {
                    self.anchor = Some((focused.clone(), index));
                    self.caret = index;
                    self.active = Some(focused);
                    self.drag_origin = pointer.position;
                    self.drag_distance = 0.0;
                }
            }

            if let Some(id) = hit.clone()
                && matches!(
                    document.find(&id).map(|n| &n.kind),
                    Some(Kind::Slider { .. } | Kind::NumberField { .. } | Kind::Divider { .. })
                )
            {
                self.active = Some(id.clone());
                self.drag_origin = pointer.position;
                self.drag_distance = 0.0;
                // Reglaget hoppar dit man tryckte; sifferfältet och
                // avdelaren rör sig bara av själva dragningen, annars
                // hade ett klick slängt värdet någon helt annanstans.
                if matches!(
                    document.find(&id).map(|n| &n.kind),
                    Some(Kind::Slider { .. })
                ) && self.drag_slider(document, laid_out, &id, pointer.position)
                {
                    events.changed.push(id);
                }
            }
        }

        // --- släpp: klick och växlingar ----------------------------------
        if pointer.released {
            let pressed = self.pressed.take();
            if let (Some(pressed), Some(over)) = (pressed, hit.clone())
                && pressed == over
                && !pressed.is_empty()
            {
                if self.pressed_double {
                    events.double_clicked.push(pressed.clone());
                }
                self.activate(document, &pressed, &mut events);
                if matches!(
                    document.find(&pressed).map(|n| &n.kind),
                    Some(Kind::NumberField { .. })
                ) {
                    self.maybe_edit_number(document, &pressed);
                }
            }
        }

        // --- tangenter ---------------------------------------------------
        if let Some(focused) = self.focused.clone() {
            events.keyboard_captured = true;
            if self.type_into(document, &focused, input, &mut events, text) {
                events.changed.push(focused);
            }
        }
        self.keep_caret_visible(document, laid_out, text);

        for id in &events.changed {
            if let Some(value) = document.find(id).and_then(|node| node.value()) {
                events.values.push((id.clone(), value));
            }
            if let Some(node) = document.find(id)
                && matches!(node.kind, Kind::TextInput { .. } | Kind::TextArea { .. })
                && let Some(text) = node.kind.text()
            {
                events.texts.push((id.clone(), text.to_string()));
            }
        }

        events
    }

    /// Ett fullbordat klick på en nod: knapp, kryssruta, radio, dropdown.
    fn activate(&mut self, document: &mut Document, id: &str, events: &mut Events) {
        let Some(node) = document.find_mut(id) else {
            return;
        };

        match &mut node.kind {
            Kind::Button { .. } => events.clicked.push(id.to_string()),
            Kind::Checkbox { checked, .. } => {
                *checked = !*checked;
                events.changed.push(id.to_string());
            }
            Kind::Radio { checked, group, .. } => {
                if *checked {
                    // Att klicka på en redan vald radioknapp gör inget.
                    return;
                }
                let group = group.clone();
                *checked = true;
                // Resten av gruppen släcks. Det är radioknappens hela
                // innebörd, och den kan inte uttryckas i en ensam nod.
                clear_group(&mut document.root, &group, id);
                events.changed.push(id.to_string());
            }
            Kind::Dropdown { .. } => {
                self.open = Some(id.to_string());
            }
            Kind::Collapsible { open, .. } => {
                *open = !*open;
                events.changed.push(id.to_string());
            }
            _ => {}
        }
    }

    /// Ett klick på ett sifferfält som inte blev en dragning öppnar det
    /// för skrivning. Gränsen är ett par pixlar: en darrig hand ska inte
    /// betyda att man menade att dra.
    fn maybe_edit_number(&mut self, document: &mut Document, id: &str) {
        if self.drag_distance > 3.0 {
            return;
        }
        let Some(Kind::NumberField {
            value,
            step,
            editing,
            ..
        }) = document.find_mut(id).map(|n| &mut n.kind)
        else {
            return;
        };
        let text = crate::draw::format_number(*value, *step);
        self.caret = text.chars().count();
        *editing = Some(text);
        self.focused = Some(id.to_string());
        // Hela utkastet markeras, så att första tecknet ersätter det: ett
        // fält där man klickar och skriver 7 ska bli 7, inte 1.507.
        self.anchor = Some((id.to_string(), 0));
    }

    /// Rullar en yta, klamrat till vad innehållet räcker till.
    ///
    /// Utan klampningen kan man rulla en kort lista långt ut i tomrummet
    /// och sedan behöva rulla tillbaka lika långt – innehållet ser ut att
    /// ha försvunnit.
    fn scroll_by(&self, document: &mut Document, laid_out: &LaidOut, id: &str, delta: Vec2) {
        let Some(placed) = laid_out.placed(id) else {
            return;
        };
        let max = Vec2::new(
            (placed.content.x - placed.inner.width).max(0.0),
            (placed.content.y - placed.inner.height).max(0.0),
        );
        let Some(Kind::Scroll { offset }) = document.find_mut(id).map(|n| &mut n.kind) else {
            return;
        };
        offset.x = (offset.x + delta.x).clamp(0.0, max.x);
        offset.y = (offset.y + delta.y).clamp(0.0, max.y);
    }

    /// Fördelar en dragning på den sort noden är.
    fn drag(
        &mut self,
        document: &mut Document,
        laid_out: &LaidOut,
        id: &str,
        position: Vec2,
        delta: Vec2,
        text: &dyn TextMeasure,
    ) -> bool {
        match document.find(id).map(|n| &n.kind) {
            // Markeringen dras ut från nedtrycket. Inte efter ett dubbelklick:
            // då är ordet redan markerat, och en darrig hand ska inte häva det.
            Some(Kind::TextInput { .. } | Kind::TextArea { .. }) => {
                if !self.pressed_double {
                    self.caret = self.index_at(document, laid_out, id, position, text);
                }
                false
            }
            Some(Kind::Slider { .. }) => self.drag_slider(document, laid_out, id, position),
            Some(Kind::NumberField { .. }) => {
                // Bara i sidled. Ett fält som ändrades av lodrät rörelse
                // hade varit omöjligt att träffa exakt.
                drag_number(document, id, delta.x as f64)
            }
            Some(Kind::Divider {
                vertical, from_end, ..
            }) => {
                let along = if *vertical { delta.x } else { delta.y };
                drag_divider(document, id, if *from_end { -along } else { along })
            }
            _ => false,
        }
    }

    /// Sätter reglagets värde efter pekarens x-läge.
    fn drag_slider(
        &self,
        document: &mut Document,
        laid_out: &LaidOut,
        id: &str,
        position: Vec2,
    ) -> bool {
        let Some(rect) = laid_out.rect(id) else {
            return false;
        };
        let Some(Kind::Slider {
            value,
            min,
            max,
            step,
        }) = document.find_mut(id).map(|n| &mut n.kind)
        else {
            return false;
        };

        // Greppet är brett, så det åkbara spannet är smalare än spåret.
        let track = (rect.width - crate::metrics::HANDLE).max(1.0);
        let t = ((position.x - rect.x - crate::metrics::HANDLE * 0.5) / track).clamp(0.0, 1.0);
        let mut new = *min + (*max - *min) * t;
        if *step > 0.0 {
            new = (new / *step).round() * *step;
        }
        let new = new.clamp(min.min(*max), max.max(*min));

        if (new - *value).abs() > f32::EPSILON {
            *value = new;
            true
        } else {
            false
        }
    }

    /// Samma som `type_into`, men mot sifferfältets utkasttext.
    ///
    /// Talet skrivs inte om tecken för tecken: `-` och `1.` är inte tal,
    /// och ett fält som vägrade dem gick inte att skriva i. Utkastet
    /// tolkas i stället när man trycker Enter eller lämnar fältet.
    fn type_into_number(
        &mut self,
        document: &mut Document,
        id: &str,
        input: &Input,
        events: &mut Events,
        text: &dyn TextMeasure,
    ) -> bool {
        let anchor = self.anchor_in(id);
        let Some(node) = document.find_mut(id) else {
            return false;
        };
        let size = node.style.font_size;
        let Kind::NumberField {
            value,
            step,
            editing,
            ..
        } = &mut node.kind
        else {
            return false;
        };

        let mut edit = Edit {
            chars: editing
                .clone()
                .unwrap_or_else(|| crate::draw::format_number(*value, *step))
                .chars()
                .collect(),
            caret: self.caret,
            anchor,
            multiline: false,
            measure: text,
            size,
        };
        let out = edit.apply(input);
        self.caret = edit.caret;
        self.anchor = edit.anchor.map(|a| (id.to_string(), a));
        let draft: String = edit.chars.into_iter().collect();

        if out.escape {
            *editing = None;
            self.focused = None;
            return false;
        }
        *editing = Some(draft);
        if out.enter || out.tab {
            self.focused = None;
            return self.commit_number(document, id, events);
        }
        false
    }

    /// Tolkar utkastet och skriver det som tal.
    ///
    /// Otolkbar text slängs och fältet visar det gamla värdet igen. Att
    /// nolla det i stället hade förvandlat ett tryckfel till förlorad
    /// data.
    fn commit_number(&mut self, document: &mut Document, id: &str, events: &mut Events) -> bool {
        let Some(Kind::NumberField {
            value,
            min,
            max,
            editing,
            ..
        }) = document.find_mut(id).map(|n| &mut n.kind)
        else {
            return false;
        };
        let Some(draft) = editing.take() else {
            return false;
        };
        let Ok(parsed) = draft.trim().replace(',', ".").parse::<f64>() else {
            return false;
        };
        let new = parsed.clamp(*min, *max);
        if (new - *value).abs() <= f64::EPSILON {
            return false;
        }
        *value = new;
        events.changed.push(id.to_string());
        true
    }

    /// Skriver in tecken och hanterar redigeringstangenter.
    fn type_into(
        &mut self,
        document: &mut Document,
        id: &str,
        input: &Input,
        events: &mut Events,
        measure: &dyn TextMeasure,
    ) -> bool {
        if matches!(
            document.find(id).map(|n| &n.kind),
            Some(Kind::NumberField { .. })
        ) {
            return self.type_into_number(document, id, input, events, measure);
        }

        let anchor = self.anchor_in(id);
        let Some(node) = document.find_mut(id) else {
            return false;
        };
        let size = node.style.font_size;
        let multiline = matches!(node.kind, Kind::TextArea { .. });
        let text = match &mut node.kind {
            Kind::TextInput { text, .. } | Kind::TextArea { text, .. } => text,
            _ => return false,
        };

        let mut edit = Edit {
            chars: text.chars().collect(),
            caret: self.caret,
            anchor,
            multiline,
            measure,
            size,
        };
        let out = edit.apply(input);
        self.caret = edit.caret;
        self.anchor = edit.anchor.map(|a| (id.to_string(), a));
        if out.enter {
            events.submitted.push(id.to_string());
        }
        if out.escape {
            self.focused = None;
        }
        if out.changed {
            *text = edit.chars.into_iter().collect();
        }
        out.changed
    }

    /// Texten i fältet `id` som den mäts och ritas (stjärnor i ett
    /// lösenordsfält), och om den har flera rader. `None` om fältet inte
    /// redigeras.
    fn edited_text(document: &Document, id: &str) -> Option<(Vec<char>, bool, f32)> {
        let node = document.find(id)?;
        let size = node.style.font_size;
        match &node.kind {
            Kind::TextInput { text, secret, .. } => {
                let shown = if *secret {
                    crate::draw::stars(text)
                } else {
                    text.clone()
                };
                Some((shown.chars().collect(), false, size))
            }
            Kind::TextArea { text, .. } => Some((text.chars().collect(), true, size)),
            Kind::NumberField {
                editing: Some(draft),
                ..
            } => Some((draft.chars().collect(), false, size)),
            _ => None,
        }
    }

    /// Var fältets text börjar på skärmen, och raderna är höga: samma
    /// regel som ritaren följer. En rad centreras i höjdled, en textruta
    /// börjar i utfyllnadens överkant. Rullningen är inräknad.
    fn text_origin(
        &self,
        document: &Document,
        laid_out: &LaidOut,
        id: &str,
        measure: &dyn TextMeasure,
    ) -> Option<(Vec2, f32)> {
        let node = document.find(id)?;
        let rect = laid_out.rect(id)?;
        let inner = rect.shrink(node.style.padding);
        let line = measure.measure("M", node.style.font_size).y;
        let multiline = matches!(node.kind, Kind::TextArea { .. });
        let scroll = self.text_scroll(id);
        let top = if multiline {
            inner.y
        } else {
            crate::draw::line_top(inner, line)
        };
        Some((Vec2::new(inner.x - scroll.x, top - scroll.y), line))
    }

    /// Platsen i fältets text närmast punkten.
    fn index_at(
        &self,
        document: &Document,
        laid_out: &LaidOut,
        id: &str,
        point: Vec2,
        measure: &dyn TextMeasure,
    ) -> usize {
        let (Some((chars, multiline, size)), Some((origin, line))) = (
            Self::edited_text(document, id),
            self.text_origin(document, laid_out, id, measure),
        ) else {
            return 0;
        };
        edit::index_at(&chars, multiline, point - origin, line, measure, size)
    }

    /// Ordet kring platsen. I ett lösenordsfält allt: ordgränser hade
    /// avslöjat var mellanslagen står.
    fn word_at(&self, document: &Document, id: &str, index: usize) -> (usize, usize) {
        let secret = matches!(
            document.find(id).map(|n| &n.kind),
            Some(Kind::TextInput { secret: true, .. })
        );
        match Self::edited_text(document, id) {
            Some((chars, ..)) if secret => (0, chars.len()),
            Some((chars, ..)) => edit::word_at(&chars, index),
            None => (index, index),
        }
    }

    /// Rullar det fokuserade fältets text så att markören syns, och inte
    /// längre än texten räcker. Utan fokus rullas inget.
    fn keep_caret_visible(
        &mut self,
        document: &Document,
        laid_out: &LaidOut,
        measure: &dyn TextMeasure,
    ) {
        let Some(id) = self.focused.clone() else {
            self.scroll = None;
            return;
        };
        let (Some((chars, multiline, size)), Some(node), Some(rect)) = (
            Self::edited_text(document, &id),
            document.find(&id),
            laid_out.rect(&id),
        ) else {
            self.scroll = None;
            return;
        };
        let inner = rect.shrink(node.style.padding);
        let line = measure.measure("M", size).y;
        let (row, x) = edit::position(&chars, self.caret, measure, size);
        let content = measure.measure(&chars.iter().collect::<String>(), size);
        let mut scroll = self.text_scroll(&id);

        let room = (inner.width - crate::metrics::CARET).max(0.0);
        if x - scroll.x > room {
            scroll.x = x - room;
        }
        if x < scroll.x {
            scroll.x = x;
        }
        scroll.x = scroll.x.clamp(0.0, (content.x - room).max(0.0));

        if multiline {
            let y = row as f32 * line;
            if y + line - scroll.y > inner.height {
                scroll.y = y + line - inner.height;
            }
            if y < scroll.y {
                scroll.y = y;
            }
            scroll.y = scroll.y.clamp(0.0, (content.y - inner.height).max(0.0));
        } else {
            scroll.y = 0.0;
        }
        self.scroll = Some((id, scroll));
    }

    /// Vilket alternativ i en öppen dropdown pekaren är över.
    fn dropdown_option_at(
        &self,
        document: &Document,
        laid_out: &LaidOut,
        id: &str,
        position: Vec2,
    ) -> Option<usize> {
        let rect = laid_out.rect(id)?;
        let node = document.find(id)?;
        let Kind::Dropdown { options, .. } = &node.kind else {
            return None;
        };
        let row = rect.height.max(1.0);
        for index in 0..options.len() {
            let option = Rect::new(rect.x, rect.bottom() + row * index as f32, rect.width, row);
            if option.contains(position) {
                return Some(index);
            }
        }
        None
    }
}

fn takes_keyboard(kind: &Kind) -> bool {
    // Sifferfältet tar tangenter först när någon klickat i det – fokus
    // sätts av `maybe_edit_number`, inte av nedtrycket. Annars hade en
    // dragning stulit tangentbordet från spelet.
    matches!(kind, Kind::TextInput { .. } | Kind::TextArea { .. })
}

/// Noden under en punkt: den översta träffbara, eller `None`.
///
/// Ritordningen är föräldrar före barn, så den sist besökta träffen är
/// den som ligger överst – samma regel som den som ritar följer.
pub fn hit_test(document: &Document, laid_out: &LaidOut, point: Vec2) -> Option<String> {
    probe(document, laid_out, point).filter(|id| !id.is_empty())
}

/// Som [`hit_test`], men svarar även för noder utan id.
///
/// En namnlös panel med bakgrund kan inte rapporteras – det finns inget
/// att rapportera den som – men den är ogenomskinlig och *tar* pekaren.
/// Annars går ett klick på en panel rakt igenom till spelet bakom, och
/// felet märks först när någon klickar i tomrummet i ett gränssnitt och
/// råkar skjuta.
fn probe(document: &Document, laid_out: &LaidOut, point: Vec2) -> Option<String> {
    let mut index = 0usize;
    let mut best: Option<(usize, String)> = None;
    visit(&document.root, laid_out, point, &mut index, &mut best);
    best.map(|(_, id)| id)
}

/// Den innersta rullbara ytan under punkten.
///
/// Innersta, inte yttersta: en lista inuti en panel som också rullar ska
/// ta hjulet själv, precis som i varje annat gränssnitt.
fn scroll_target(document: &Document, laid_out: &LaidOut, point: Vec2) -> Option<String> {
    let mut index = 0usize;
    let mut best: Option<(usize, String)> = None;
    find_scroll(&document.root, laid_out, point, &mut index, &mut best);
    best.map(|(_, id)| id)
}

fn find_scroll(
    node: &Node,
    laid_out: &LaidOut,
    point: Vec2,
    index: &mut usize,
    best: &mut Option<(usize, String)>,
) {
    if !node.style.visible {
        return;
    }
    let Some(placed) = laid_out.nodes.get(*index) else {
        return;
    };
    let (rect, clip, depth) = (placed.rect, placed.clip, placed.depth);
    *index += 1;

    if matches!(node.kind, Kind::Scroll { .. })
        && !node.id.is_empty()
        && rect.intersect(clip).contains(point)
        && best.as_ref().is_none_or(|(d, _)| depth >= *d)
    {
        *best = Some((depth, node.id.clone()));
    }

    for child in &node.children {
        find_scroll(child, laid_out, point, index, best);
    }
}

/// Flyttar ett sifferfält `pixels` steg. Returnerar sant om det ändrades.
fn drag_number(document: &mut Document, id: &str, pixels: f64) -> bool {
    let Some(Kind::NumberField {
        value,
        step,
        min,
        max,
        editing,
    }) = document.find_mut(id).map(|n| &mut n.kind)
    else {
        return false;
    };
    let new = (*value + pixels * *step).clamp(*min, *max);
    if (new - *value).abs() <= f64::EPSILON {
        return false;
    }
    *value = new;
    // Dragningen vinner över en påbörjad inskrivning.
    *editing = None;
    true
}

/// Flyttar en avdelare `pixels` längs sin axel.
fn drag_divider(document: &mut Document, id: &str, pixels: f32) -> bool {
    let Some(Kind::Divider {
        value, min, max, ..
    }) = document.find_mut(id).map(|n| &mut n.kind)
    else {
        return false;
    };
    let new = (*value + pixels).clamp(*min, *max);
    if (new - *value).abs() <= f32::EPSILON {
        return false;
    }
    *value = new;
    true
}

/// Kan noden träffas av pekaren?
///
/// Allt interaktivt kan. En panel kan bara om den har en bakgrund – utan
/// den är den luft, och en helskärmsrot hade annars svalt varje klick i
/// spelet bakom.
fn hittable(node: &Node) -> bool {
    if !node.style.hit_test {
        return false;
    }
    match node.kind {
        Kind::Button { .. }
        | Kind::Checkbox { .. }
        | Kind::Radio { .. }
        | Kind::Slider { .. }
        | Kind::TextInput { .. }
        | Kind::TextArea { .. }
        | Kind::Dropdown { .. }
        | Kind::Collapsible { .. }
        | Kind::NumberField { .. }
        | Kind::Divider { .. } => true,
        _ => node.style.background.is_some(),
    }
}

fn visit(
    node: &Node,
    laid_out: &LaidOut,
    point: Vec2,
    index: &mut usize,
    best: &mut Option<(usize, String)>,
) {
    if !node.style.visible {
        return;
    }
    let Some(placed) = laid_out.nodes.get(*index) else {
        return;
    };
    let rect = placed.rect;
    let depth = placed.depth;
    *index += 1;

    // Klippet kommer ur layouten, samma värde ritaren använder. Det är
    // avsiktligt: det man ser är det man kan klicka. En rad som rullat ur
    // sin lista ritas inte, och ska då inte heller kunna träffas.
    // En hopfällbar nods träffyta är rubrikraden, som layouten lade i
    // `inner`. Hade hela den utfällda ytan räknats skulle ett klick i
    // tomrummet under innehållet fälla ihop avsnittet igen.
    let own = if matches!(node.kind, Kind::Collapsible { .. }) {
        placed.inner
    } else {
        rect
    };
    let visible_rect = own.intersect(placed.clip);

    if hittable(node) && visible_rect.contains(point) {
        let deeper = best
            .as_ref()
            .is_none_or(|(best_depth, _)| depth >= *best_depth);
        if deeper {
            *best = Some((depth, node.id.clone()));
        }
    }

    for child in &node.children {
        visit(child, laid_out, point, index, best);
    }
}
