//! La langue de l'app. Le français est celle des sources ; l'anglais se cherche dans les catalogues gettext de `lang/en`,
//! que Slint lit pour ses `@tr()` et que ce module lit pour les textes que le code Rust écrit.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

pub const FR: u8 = 0;
pub const EN: u8 = 1;

static CURRENT: AtomicU8 = AtomicU8::new(FR);
static ENGLISH: OnceLock<HashMap<String, String>> = OnceLock::new();

const SLINT_PO: &str = include_str!("../lang/en/LC_MESSAGES/selphy-tirage.po");
const RUST_PO: &str = include_str!("../lang/en/LC_MESSAGES/rust.po");

/// La langue de l'app.
pub fn current() -> u8 {
    CURRENT.load(Ordering::Relaxed)
}

pub fn english() -> bool {
    current() == EN
}

/// « fr », « en » ou rien (le système) devient une langue : le français pour un système en français, l'anglais pour tout le reste.
pub fn resolve(saved: &str) -> u8 {
    match saved.trim().to_lowercase().as_str() {
        "fr" => FR,
        "en" => EN,
        _ => {
            let system = sys_locale::get_locale().unwrap_or_default().to_lowercase();
            if system.starts_with("fr") { FR } else { EN }
        }
    }
}

/// Le nom qu'on garde dans les réglages.
pub fn code(language: u8) -> &'static str {
    if language == EN { "en" } else { "fr" }
}

/// Choisit la langue du code Rust et celle de l'interface Slint, qui se redessine seule.
pub fn apply(language: u8) {
    CURRENT.store(language, Ordering::Relaxed);
    // « » est la langue des sources, le français ; « en » est le catalogue anglais.
    let _ = slint::select_bundled_translation(if language == EN { "en" } else { "" });
}

/// Lit un catalogue gettext : des paires msgid / msgstr, sur une ou plusieurs lignes, sans contexte ni pluriel.
fn parse(po: &str, into: &mut HashMap<String, String>) {
    fn unquote(line: &str) -> String {
        let inner = line.trim().trim_start_matches(|c: char| c.is_ascii_alphabetic() || c == '_' || c == '[' || c == ']' || c.is_ascii_digit()).trim();
        let inner = inner.strip_prefix('"').and_then(|rest| rest.strip_suffix('"')).unwrap_or("");
        let mut out = String::with_capacity(inner.len());
        let mut chars = inner.chars();
        while let Some(c) = chars.next() {
            if c != '\\' {
                out.push(c);
                continue;
            }
            match chars.next() {
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('"') => out.push('"'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => {}
            }
        }
        out
    }
    let (mut id, mut text) = (String::new(), String::new());
    let mut into_text = false;
    let flush = |id: &mut String, text: &mut String, into: &mut HashMap<String, String>| {
        if !id.is_empty() && !text.is_empty() {
            into.insert(std::mem::take(id), std::mem::take(text));
        }
        id.clear();
        text.clear();
    };
    for line in po.lines() {
        let line = line.trim();
        if line.starts_with('#') || line.is_empty() {
            if line.is_empty() {
                flush(&mut id, &mut text, into);
                into_text = false;
            }
            continue;
        }
        if line.starts_with("msgid") {
            flush(&mut id, &mut text, into);
            into_text = false;
            id = unquote(line);
        } else if line.starts_with("msgstr") {
            into_text = true;
            text = unquote(line);
        } else if line.starts_with('"') {
            if into_text { text.push_str(&unquote(line)) } else { id.push_str(&unquote(line)) }
        }
    }
    flush(&mut id, &mut text, into);
}

fn english_table() -> &'static HashMap<String, String> {
    ENGLISH.get_or_init(|| {
        let mut table = HashMap::new();
        parse(SLINT_PO, &mut table);
        parse(RUST_PO, &mut table);
        table
    })
}

/// Un texte de l'interface dans la langue de l'app : le français tel qu'il est écrit, ou son anglais s'il en a un.
pub fn tr(french: &str) -> String {
    if english() {
        if let Some(text) = english_table().get(french) {
            return text.clone();
        }
    }
    french.to_string()
}

/// Le même, dont les `{}` reçoivent les valeurs dans l'ordre : `trf("{} sur {}", &[&1, &5])`.
/// La recherche reprend après chaque valeur posée : un nom qui contient lui-même « {} » ne reçoit pas la suivante.
pub fn trf(french: &str, values: &[&dyn std::fmt::Display]) -> String {
    let mut text = tr(french);
    let mut from = 0;
    for value in values {
        if let Some(at) = text[from..].find("{}").map(|at| from + at) {
            let value = value.to_string();
            text.replace_range(at..at + 2, &value);
            from = at + value.len();
        }
    }
    text
}

/// Un nombre dans les habitudes de la langue : « 0,5 » en français, « 0.5 » en anglais.
pub fn decimal(text: &str) -> String {
    if english() { text.replace(',', ".") } else { text.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_single_and_multi_line_entries() {
        let mut table = HashMap::new();
        parse("msgid \"\"\nmsgstr \"\"\n\"Language: en\\n\"\n\nmsgid \"Bon\"\nmsgstr \"Good\"\n\nmsgid \"a \"\n\"b\"\nmsgstr \"x \"\n\"y \\\"z\\\"\"\n", &mut table);
        assert_eq!(table.get("Bon").map(String::as_str), Some("Good"));
        assert_eq!(table.get("a b").map(String::as_str), Some("x y \"z\""));
    }

    #[test]
    fn places_values_in_order_even_when_one_holds_braces() {
        assert_eq!(trf("« {} » est supprimé, tu es sur « {} ».", &[&"a{}b", &"Non calibré"]), "« a{}b » est supprimé, tu es sur « Non calibré ».");
    }
}
