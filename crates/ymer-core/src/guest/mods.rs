//! E-17: mods for modules (ABI imports `mods_list`, `mods_digest`, `mods_set_enabled`; see
//! `docs/abi.md`, "Mods"). A game can show the player's mods, compare the set of active mods
//! with another player before a network game, and turn mods on or off for the next start.
//! On native (unit tests) the calls go to [`super::test_host`] (`mods`, `mods_digest`).

/// One mod the runner found, active or not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModEntry {
    pub id: String,
    pub version: String,
    /// SHA-256 of the mod's files (`ModPack::digest` on the host).
    pub digest: [u8; 32],
    /// Loaded in this run.
    pub active: bool,
    /// Will be loaded at the next start (the last [`set_enabled`]).
    pub enabled: bool,
}

/// Why [`set_enabled`] was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ModsError {
    /// No mod with that id (-1).
    NotFound,
    /// The id breaks the rules: 1 to 64 bytes of `a-z 0-9 _ -` (-3).
    InvalidId,
    /// The host cannot store the choice, or the caller is a mod module (-6).
    Unavailable,
}

/// Every mod the runner found, sorted by id. Empty without mods (or if the answer cannot be
/// read).
pub fn list() -> Vec<ModEntry> {
    parse_list(&list_json()).unwrap_or_default()
}

/// The host's answer to `mods_list` as it came (a JSON list).
pub fn list_json() -> String {
    let bytes = super::assets::fetch(|out| {
        #[cfg(target_arch = "wasm32")]
        return unsafe {
            super::host::ymer_mods_list(out.as_mut_ptr() as usize as u32, out.len() as u32)
        };
        #[cfg(not(target_arch = "wasm32"))]
        super::test_host::mods_list(out)
    });
    bytes
        .and_then(|b| String::from_utf8(b).ok())
        .unwrap_or_else(|| "[]".into())
}

/// The number of active mods and SHA-256 over them in id order (the same on every machine
/// with the same mods, whatever order the file system lists them in). Compare it before a
/// network game.
pub fn digest() -> (u32, [u8; 32]) {
    let mut out = [0u8; 32];
    #[cfg(target_arch = "wasm32")]
    let count = unsafe { super::host::ymer_mods_digest(out.as_mut_ptr() as usize as u32) };
    #[cfg(not(target_arch = "wasm32"))]
    let count = super::test_host::mods_digest(&mut out);
    (count, out)
}

/// Turns the mod `id` on or off from the next start. The runner stores the choice; the
/// running game is unchanged (`active` stays, `enabled` changes).
pub fn set_enabled(id: &str, on: bool) -> Result<(), ModsError> {
    #[cfg(target_arch = "wasm32")]
    let code = unsafe {
        super::host::ymer_mods_set_enabled(
            id.as_ptr() as usize as u32,
            id.len() as u32,
            u32::from(on),
        )
    };
    #[cfg(not(target_arch = "wasm32"))]
    let code = super::test_host::mods_set_enabled(id, on);
    match code {
        0.. => Ok(()),
        -1 => Err(ModsError::NotFound),
        -3 => Err(ModsError::InvalidId),
        _ => Err(ModsError::Unavailable),
    }
}

// ------------------------------------------------------------------ JSON

/// Reads the `mods_list` JSON: a list of objects with `id`, `version`, `digest` (64 hex
/// digits), `active` and `enabled`, in any key order; other keys are ignored. `None` if
/// anything is missing or of the wrong type.
pub fn parse_list(json: &str) -> Option<Vec<ModEntry>> {
    let mut p = Parser {
        s: json.as_bytes(),
        i: 0,
    };
    let mut out = Vec::new();
    p.expect(b'[')?;
    if !p.eat(b']') {
        loop {
            out.push(p.entry()?);
            if p.eat(b']') {
                break;
            }
            p.expect(b',')?;
        }
    }
    p.ws();
    (p.i == p.s.len()).then_some(out)
}

enum Json {
    Str(String),
    Bool(bool),
    Other,
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn ws(&mut self) {
        while self.s.get(self.i).is_some_and(|b| b.is_ascii_whitespace()) {
            self.i += 1;
        }
    }

    fn eat(&mut self, b: u8) -> bool {
        self.ws();
        if self.s.get(self.i) == Some(&b) {
            self.i += 1;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, b: u8) -> Option<()> {
        self.eat(b).then_some(())
    }

    fn entry(&mut self) -> Option<ModEntry> {
        let (mut id, mut version, mut digest, mut active, mut enabled) =
            (None, None, None, None, None);
        self.expect(b'{')?;
        if !self.eat(b'}') {
            loop {
                let key = self.string()?;
                self.expect(b':')?;
                let value = self.value()?;
                match (key.as_str(), value) {
                    ("id", Json::Str(s)) => id = Some(s),
                    ("version", Json::Str(s)) => version = Some(s),
                    ("digest", Json::Str(s)) => digest = Some(hex32(&s)?),
                    ("active", Json::Bool(b)) => active = Some(b),
                    ("enabled", Json::Bool(b)) => enabled = Some(b),
                    ("id" | "version" | "digest" | "active" | "enabled", _) => return None,
                    _ => {}
                }
                if self.eat(b'}') {
                    break;
                }
                self.expect(b',')?;
            }
        }
        Some(ModEntry {
            id: id?,
            version: version?,
            digest: digest?,
            active: active?,
            enabled: enabled?,
        })
    }

    fn value(&mut self) -> Option<Json> {
        self.ws();
        match self.s.get(self.i)? {
            b'"' => self.string().map(Json::Str),
            b't' => self.word("true").map(|()| Json::Bool(true)),
            b'f' => self.word("false").map(|()| Json::Bool(false)),
            b'n' => self.word("null").map(|()| Json::Other),
            b'-' | b'0'..=b'9' => {
                while self
                    .s
                    .get(self.i)
                    .is_some_and(|b| b.is_ascii_digit() || b"+-.eE".contains(b))
                {
                    self.i += 1;
                }
                Some(Json::Other)
            }
            _ => None, // the host never nests lists or objects in an entry
        }
    }

    fn word(&mut self, w: &str) -> Option<()> {
        let end = self.i + w.len();
        (self.s.get(self.i..end)? == w.as_bytes()).then(|| self.i = end)
    }

    fn string(&mut self) -> Option<String> {
        self.expect(b'"')?;
        let mut out = String::new();
        loop {
            let start = self.i;
            while !matches!(self.s.get(self.i)?, b'"' | b'\\') {
                self.i += 1;
            }
            out.push_str(std::str::from_utf8(&self.s[start..self.i]).ok()?);
            let b = self.s[self.i];
            self.i += 1;
            if b == b'"' {
                return Some(out);
            }
            let esc = *self.s.get(self.i)?;
            self.i += 1;
            match esc {
                b'"' => out.push('"'),
                b'\\' => out.push('\\'),
                b'/' => out.push('/'),
                b'b' => out.push('\u{8}'),
                b'f' => out.push('\u{c}'),
                b'n' => out.push('\n'),
                b'r' => out.push('\r'),
                b't' => out.push('\t'),
                b'u' => {
                    let mut code = self.hex4()?;
                    if (0xD800..0xDC00).contains(&code) {
                        self.word("\\u")?;
                        let low = self.hex4()?;
                        code = 0x10000 + ((code - 0xD800) << 10) + (low.checked_sub(0xDC00)?);
                    }
                    out.push(char::from_u32(code)?);
                }
                _ => return None,
            }
        }
    }

    fn hex4(&mut self) -> Option<u32> {
        let digits = std::str::from_utf8(self.s.get(self.i..self.i + 4)?).ok()?;
        self.i += 4;
        u32::from_str_radix(digits, 16).ok()
    }
}

fn hex32(s: &str) -> Option<[u8; 32]> {
    if s.len() != 64 || !s.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = [0u8; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(out)
}

/// The JSON the host writes for `entries` (used by the test host).
#[cfg(not(target_arch = "wasm32"))]
pub(crate) fn to_json(entries: &[ModEntry]) -> String {
    let mut o = String::from("[");
    for (i, m) in entries.iter().enumerate() {
        if i > 0 {
            o.push(',');
        }
        o.push_str("{\"id\":");
        super::json_str(&mut o, &m.id);
        o.push_str(",\"version\":");
        super::json_str(&mut o, &m.version);
        let hex: String = m.digest.iter().map(|b| format!("{b:02x}")).collect();
        o.push_str(&format!(
            ",\"digest\":\"{hex}\",\"active\":{},\"enabled\":{}}}",
            m.active, m.enabled
        ));
    }
    o.push(']');
    o
}
