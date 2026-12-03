//! TypeScript till JavaScript för skript och mods (oxc). Bygger för både native och wasm32,
//! och beror inte på någon skriptmotor.

use std::path::Path;

use anyhow::{Result, anyhow};
use oxc::allocator::Allocator;
use oxc::codegen::Codegen;
use oxc::parser::Parser;
use oxc::semantic::SemanticBuilder;
use oxc::span::SourceType;
use oxc::transformer::{TransformOptions, Transformer};

/// Strippar TypeScript-typer och ger körbar JavaScript.
///
/// Det här är hela "kompilatorn": typerna raderas, semantiken är oförändrad.
/// Ingen typkontroll sker – den hör hemma i editorn, inte i körningen.
pub fn typescript_to_javascript(source: &str, name: &str) -> Result<String> {
    Ok(strip_exports(&compile_typescript(source, name)?))
}

/// Som `typescript_to_javascript`, men ger också namnen på det skriptet exporterar
/// (`(lokalt namn, exporterat namn)`). Används av `ModHost`, som lägger varje skript i
/// en egen scope och bara släpper ut det som exporterats.
pub fn typescript_module(
    source: &str,
    name: &str,
) -> Result<(String, Vec<(String, String)>)> {
    let code = compile_typescript(source, name)?;
    let exports = exported_names(&code);
    Ok((strip_exports(&code), exports))
}

fn is_ident(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '$')
}

/// Hittar `export function f`, `export const x`, `export class C` och `export { a, b as c }`
/// i kod från oxc (en sats per rad, `export` först på raden).
fn exported_names(code: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in code.lines() {
        let Some(rest) = line.trim_start().strip_prefix("export") else {
            continue;
        };
        let rest = rest.trim_start();
        if let Some(inner) = rest.strip_prefix('{') {
            let inner = inner.split('}').next().unwrap_or("");
            for part in inner.split(',') {
                let mut words = part.split_whitespace();
                let (Some(local), second, third) = (words.next(), words.next(), words.next())
                else {
                    continue;
                };
                let exported = if second == Some("as") {
                    third.unwrap_or(local)
                } else {
                    local
                };
                if is_ident(local) && is_ident(exported) {
                    out.push((local.to_string(), exported.to_string()));
                }
            }
            continue;
        }
        let rest = rest.strip_prefix("async ").unwrap_or(rest).trim_start();
        for kw in ["function*", "function", "const", "let", "var", "class"] {
            if let Some(after) = rest.strip_prefix(kw) {
                let name: String = after
                    .trim_start()
                    .chars()
                    .take_while(|c| c.is_alphanumeric() || *c == '_' || *c == '$')
                    .collect();
                if is_ident(&name) {
                    out.push((name.clone(), name));
                }
                break;
            }
        }
    }
    out
}

fn compile_typescript(source: &str, name: &str) -> Result<String> {
    let allocator = Allocator::default();
    let source_type = SourceType::ts();

    let parsed = Parser::new(&allocator, source, source_type).parse();
    if let Some(first) = parsed.diagnostics.first() {
        return Err(anyhow!("{name}: syntaxfel: {first}"));
    }

    let mut program = parsed.program;
    let scoping = SemanticBuilder::new()
        .build(&program)
        .semantic
        .into_scoping();

    let options = TransformOptions::default();
    Transformer::new(&allocator, Path::new(name), &options)
        .build_with_scoping(scoping, &mut program);

    Ok(Codegen::new().build(&program).code)
}

/// Skripten är ES-moduler för editorns skull – varje fil får då egen scope,
/// så två skript kan använda samma variabelnamn. QuickJS evaluerar dem som
/// script, så nyckelordet `export` tas bort här. Ingen funktionalitet går
/// förlorad: varje skript kör i en egen instans och `update` blir global.
fn strip_exports(code: &str) -> String {
    code.lines()
        .filter_map(|line| {
            let trimmed = line.trim_start();
            if trimmed.starts_with("export{") || trimmed.starts_with("export {") {
                // Ren re-export-sats utan innehåll.
                return None;
            }
            match trimmed.strip_prefix("export ") {
                Some(rest) => {
                    let indent = &line[..line.len() - trimmed.len()];
                    Some(format!("{indent}{rest}"))
                }
                None => Some(line.to_string()),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}
