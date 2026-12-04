//! Debugkonsolen som ett lager i `DocHost`, byggd på `ymer-ui` (ingen egui).

use bevy_ecs::prelude::*;
use ymer_core::{ConsoleLog, Input, LogLevel};
use ymer_runtime::console::ConsoleLayer;
use ymer_runtime::doc_host::*;
use ymer_ui::prelude::*;

struct Nothing;
impl DocumentView for Nothing {
    fn document(&mut self, _: &mut World) -> Option<Document> {
        None
    }
    fn handle(&mut self, _: &mut World, _: &Events) {}
}

fn world() -> World {
    let mut w = World::new();
    w.insert_resource(Input::default());
    w.insert_resource(ConsoleLog::default());
    w
}

fn step(host: &mut DocHost, w: &mut World) {
    host.update_with(w, (800, 600), 1.0, &MonospaceMetrics::default());
    w.resource_mut::<Input>().end_frame();
}

/// Trycker och släpper en tangent, en frame vardera.
fn tap(host: &mut DocHost, w: &mut World, name: &str, text: Option<&str>) {
    apply_key_event(&mut w.resource_mut::<Input>(), name, true, false, text);
    step(host, w);
    apply_key_event(&mut w.resource_mut::<Input>(), name, false, false, None);
    step(host, w);
}

fn log_messages(w: &World) -> Vec<String> {
    w.resource::<ConsoleLog>()
        .entries()
        .map(|e| e.message.clone())
        .collect()
}

fn host() -> DocHost {
    DocHost::new(vec![], Box::new(Nothing)).with_console(ConsoleLayer::new(None))
}

#[test]
fn backquote_opens_and_closes_the_console_and_the_key_itself_is_not_typed() {
    let mut host = host();
    let mut w = world();
    host.prepare_world(&mut w);
    step(&mut host, &mut w);
    assert!(
        !w.resource::<DocumentFocus>().keyboard_captured,
        "stängd från start"
    );

    // Backtick (eller § på svensk layout) är samma fysiska tangent.
    tap(&mut host, &mut w, "Backquote", Some("`"));
    assert!(
        w.resource::<DocumentFocus>().keyboard_captured,
        "öppen: tangentbordet är taget"
    );
    assert!(
        w.resource::<DocumentFocus>().pointer_over,
        "panelen skymmer spelet"
    );

    tap(&mut host, &mut w, "KeyA", Some("a"));
    tap(&mut host, &mut w, "Enter", Some("\r"));
    assert!(
        log_messages(&w).contains(&"> a".to_string()),
        "{:?}",
        log_messages(&w)
    );

    tap(&mut host, &mut w, "Backquote", Some("§"));
    assert!(
        !w.resource::<DocumentFocus>().keyboard_captured,
        "stängd igen"
    );
}

#[test]
fn a_command_is_echoed_and_without_scripting_gives_an_error() {
    let mut host = host();
    let mut w = world();
    host.prepare_world(&mut w);
    tap(&mut host, &mut w, "Backquote", Some("`"));
    w.resource_mut::<Input>().push_text("hello");
    step(&mut host, &mut w);
    tap(&mut host, &mut w, "Enter", None);
    let msgs = log_messages(&w);
    assert!(msgs.contains(&"> hello".to_string()), "{msgs:?}");
    assert!(
        msgs.iter().any(|m| m.contains("ingen scripting")),
        "{msgs:?}"
    );
    let last_level = w.resource::<ConsoleLog>().entries().last().unwrap().level;
    assert_eq!(last_level, LogLevel::Error);
}

#[test]
fn arrow_up_recalls_the_previous_command() {
    let mut host = host();
    let mut w = world();
    host.prepare_world(&mut w);
    tap(&mut host, &mut w, "Backquote", Some("`"));
    w.resource_mut::<Input>().push_text("först");
    step(&mut host, &mut w);
    tap(&mut host, &mut w, "Enter", None);
    tap(&mut host, &mut w, "ArrowUp", None);
    // Enter igen kör samma kommando: historiken fyllde fältet.
    tap(&mut host, &mut w, "Enter", None);
    let echoes = log_messages(&w).iter().filter(|m| *m == "> först").count();
    assert_eq!(echoes, 2, "{:?}", log_messages(&w));
}

#[test]
fn log_lines_are_shown_in_the_console_document() {
    let mut layer = ConsoleLayer::new(None);
    let mut w = world();
    w.resource_mut::<ConsoleLog>()
        .push(LogLevel::Warn, "något hände", "skript");
    layer.set_open(true);
    let node = layer.node(&w).expect("öppen konsol ger en panel");
    let doc = Document::new(node);
    assert!(doc.find("console.input").is_some());
    let mut texts = Vec::new();
    fn walk(n: &Node, out: &mut Vec<String>) {
        if let Some(t) = n.kind.text() {
            out.push(t.to_string());
        }
        for c in &n.children {
            walk(c, out);
        }
    }
    walk(&doc.root, &mut texts);
    assert!(texts.iter().any(|t| t.contains("något hände")), "{texts:?}");
    layer.set_open(false);
    assert!(layer.node(&w).is_none());
}
