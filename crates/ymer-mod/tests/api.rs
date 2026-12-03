use ymer_mod::{Limits, ScriptError, ScriptHost};

#[test]
fn error_messages_are_swedish_and_distinct() {
    let all = [
        ScriptError::Load("x".into()),
        ScriptError::NoSuchFunction("f".into()),
        ScriptError::Runtime("boom".into()),
        ScriptError::Timeout,
        ScriptError::OutOfMemory,
        ScriptError::InvalidJson("y".into()),
    ];
    let texts: Vec<String> = all.iter().map(|e| e.to_string()).collect();
    assert!(texts.iter().all(|t| !t.is_empty()));
    let mut unique = texts.clone();
    unique.sort();
    unique.dedup();
    assert_eq!(
        unique.len(),
        texts.len(),
        "varje fel har egen text: {texts:?}"
    );
    assert!(texts[1].contains('f') && texts[2].contains("boom"));
}

#[test]
fn limits_default_values() {
    let l = Limits::default();
    assert_eq!(l.fuel, 50_000_000);
    assert_eq!(l.memory_bytes, 32 * 1024 * 1024);
}

struct Echo;
impl ScriptHost for Echo {
    fn load(&mut self, _name: &str, _source: &str) -> Result<(), ScriptError> {
        Ok(())
    }
    fn call(&mut self, function: &str, args_json: &str) -> Result<String, ScriptError> {
        match function {
            "echo" => Ok(args_json.to_string()),
            other => Err(ScriptError::NoSuchFunction(other.to_string())),
        }
    }
}

#[test]
fn a_fake_host_can_be_used_through_the_trait() {
    let mut boxed: Box<dyn ScriptHost> = Box::new(Echo);
    boxed.load("x.ts", "").unwrap();
    assert_eq!(boxed.call("echo", "{\"a\":1}").unwrap(), "{\"a\":1}");
    assert_eq!(
        boxed.call("nej", "null"),
        Err(ScriptError::NoSuchFunction("nej".into()))
    );
}
