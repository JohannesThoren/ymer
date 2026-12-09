//! E-18: startargument till spelet. På kommandoraden `--nyckel värde` (eller `--nyckel=värde`),
//! på webben sidans `?nyckel=värde`. Modulen läser dem med importen `launch_arg` (se
//! `docs/abi.md`, "Launch arguments"). Nycklarna följer `ymer_script::valid_launch_key`.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::PathBuf;

use anyhow::{Result, bail};

/// Spelets startargument: nyckel till värde (tomt för en flagga utan värde).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LaunchArgs(BTreeMap<String, String>);

impl LaunchArgs {
    /// Sätter `key` (ersätter ett tidigare värde). En ogiltig nyckel är ett fel.
    pub fn set(&mut self, key: &str, value: impl Into<String>) -> Result<()> {
        if !valid_key(key) {
            bail!(
                "invalid launch argument key {key:?}: 1 to 64 bytes of A-Z a-z 0-9 _ - ., \
                 not starting with - or ."
            );
        }
        self.0.insert(key.to_string(), value.into());
        Ok(())
    }

    /// Värdet för `key`; `Some("")` för en flagga utan värde.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.0.get(key).map(String::as_str)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Alla argument i nyckelordning.
    pub fn iter(&self) -> impl Iterator<Item = (&str, &str)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// Webbadressens frågedel (`?a=1&b=x%20y&flagga`, med eller utan `?`). `+` är mellanslag,
    /// `%XX` avkodas som UTF-8 (ogiltig UTF-8 ersätts). Par med ogiltig nyckel hoppas över;
    /// samma nyckel två gånger: den sista gäller.
    pub fn from_query(query: &str) -> LaunchArgs {
        let mut args = LaunchArgs::default();
        let query = query.strip_prefix('?').unwrap_or(query);
        for pair in query.split('&').filter(|p| !p.is_empty()) {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            let _ = args.set(&percent_decode(key), percent_decode(value));
        }
        args
    }
}

fn valid_key(key: &str) -> bool {
    #[cfg(not(target_arch = "wasm32"))]
    return ymer_script::valid_launch_key(key);
    // Samma regel som `ymer_script::valid_launch_key` (ymer-script finns inte på wasm32).
    #[cfg(target_arch = "wasm32")]
    return !key.is_empty()
        && key.len() <= 64
        && !key.starts_with(['-', '.'])
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'));
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let hex = s
                    .get(i + 1..i + 3)
                    .and_then(|h| u8::from_str_radix(h, 16).ok());
                match hex {
                    Some(b) => {
                        out.push(b);
                        i += 2;
                    }
                    None => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Runnerns kommandorad, tolkad.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RunnerArgs {
    /// Spelpaketet (`.pak` eller en mapp); `None` ger `game.pak` bredvid runnern.
    pub path: Option<PathBuf>,
    /// `--no-mods`.
    pub no_mods: bool,
    /// `-h` eller `--help`.
    pub help: bool,
    /// Allt annat på formen `--nyckel värde` eller `--nyckel=värde`: spelets argument.
    pub launch: LaunchArgs,
}

/// Runnerns egna flaggor; de blir aldrig spelargument.
const RUNNER_FLAGS: &[&str] = &["no-mods", "help"];

/// Tolkar runnerns argument (utan programnamnet):
///
/// - `-h`, `--help`, `--no-mods`: runnerns egna.
/// - `--nyckel=värde`, eller `--nyckel värde` där nästa argument inte börjar med `--`; annars
///   (sist, eller före ett annat `--`) är det en flagga med tomt värde. Sista värdet gäller.
/// - ett argument utan `-` först: spelpaketet (högst ett).
///
/// En flagga utan värde före sökvägen tar sökvägen som värde: skriv då `--flagga=` eller
/// sökvägen först.
pub fn parse_runner_args(args: impl IntoIterator<Item = OsString>) -> Result<RunnerArgs> {
    let mut out = RunnerArgs::default();
    let mut args = args.into_iter().peekable();
    while let Some(arg) = args.next() {
        let text = arg.to_str();
        match text {
            Some("-h") | Some("--help") => out.help = true,
            Some("--no-mods") => out.no_mods = true,
            Some(t) if t.starts_with("--") => {
                let body = &t[2..];
                let (key, value) = match body.split_once('=') {
                    Some((k, v)) => (k.to_string(), v.to_string()),
                    None => {
                        let takes_next = args
                            .peek()
                            .is_some_and(|next| !next.to_string_lossy().starts_with("--"));
                        let value = if takes_next {
                            let next = args.next().unwrap_or_default();
                            match next.into_string() {
                                Ok(v) => v,
                                Err(v) => bail!(
                                    "the value of --{body} is not UTF-8: {}",
                                    v.to_string_lossy()
                                ),
                            }
                        } else {
                            String::new()
                        };
                        (body.to_string(), value)
                    }
                };
                if RUNNER_FLAGS.contains(&key.as_str()) {
                    bail!("--{key} takes no value");
                }
                out.launch.set(&key, value)?;
            }
            Some(t) if t.starts_with('-') => bail!("unknown option {t}"),
            _ => {
                if out.path.is_some() {
                    bail!("too many arguments: {}", arg.to_string_lossy());
                }
                out.path = Some(PathBuf::from(arg));
            }
        }
    }
    Ok(out)
}
