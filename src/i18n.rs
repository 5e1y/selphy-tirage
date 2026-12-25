//! La langue de l'app. Le français est celle des sources ; l'anglais et le japonais se cherchent dans les catalogues gettext de `lang/`,
//! que Slint lit pour ses `@tr()` et que ce module lit pour les textes que le code Rust écrit.

use std::collections::HashMap;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicU8, Ordering};

pub const FR: u8 = 0;
pub const EN: u8 = 1;
pub const JA: u8 = 2;

static CURRENT: AtomicU8 = AtomicU8::new(FR);
static ENGLISH: OnceLock<HashMap<String, String>> = OnceLock::new();
static JAPANESE: OnceLock<HashMap<String, String>> = OnceLock::new();

const ENGLISH_PO: [&str; 2] = [include_str!("../lang/en/LC_MESSAGES/selphy-tirage.po"), include_str!("../lang/en/LC_MESSAGES/rust.po")];
const JAPANESE_PO: [&str; 2] = [include_str!("../lang/ja/LC_MESSAGES/selphy-tirage.po"), include_str!("../lang/ja/LC_MESSAGES/rust.po")];

/// La langue de l'app.
pub fn current() -> u8 {
    CURRENT.load(Ordering::Relaxed)
}

/// Le rang d'un choix de l'interface, dans l'ordre FR, EN, JA.
pub fn from_index(index: i32) -> u8 {
    match index {
        1 => EN,
        2 => JA,
        _ => FR,
    }
}

/// « fr », « en », « ja » ou rien (le système) devient une langue : celle du système si l'app la parle, l'anglais pour tout le reste.
pub fn resolve(saved: &str) -> u8 {
    match saved.trim().to_lowercase().as_str() {
        "fr" => FR,
        "en" => EN,
        "ja" => JA,
        _ => {
            let system = sys_locale::get_locale().unwrap_or_default().to_lowercase();
            if system.starts_with("fr") { FR } else if system.starts_with("ja") { JA } else { EN }
        }
    }
}

/// Le nom qu'on garde dans les réglages.
pub fn code(language: u8) -> &'static str {
    match language {
        EN => "en",
        JA => "ja",
        _ => "fr",
    }
}

/// Choisit la langue du code Rust et celle de l'interface Slint, qui se redessine seule.
pub fn apply(language: u8) {
    CURRENT.store(language, Ordering::Relaxed);
    // « » est la langue des sources, le français ; les autres sont des catalogues.
    let _ = slint::select_bundled_translation(if language == FR { "" } else { code(language) });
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

fn read(catalogues: &[&str]) -> HashMap<String, String> {
    let mut table = HashMap::new();
    for po in catalogues {
        parse(po, &mut table);
    }
    table
}

/// Le catalogue de la langue du moment ; le français n'en a pas besoin.
fn table() -> Option<&'static HashMap<String, String>> {
    match current() {
        EN => Some(ENGLISH.get_or_init(|| read(&ENGLISH_PO))),
        JA => Some(JAPANESE.get_or_init(|| read(&JAPANESE_PO))),
        _ => None,
    }
}

/// Un texte de l'interface dans la langue de l'app : le français tel qu'il est écrit, ou sa traduction s'il en a une.
pub fn tr(french: &str) -> String {
    table().and_then(|table| table.get(french)).cloned().unwrap_or_else(|| french.to_string())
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

/// Un nombre dans les habitudes de la langue : « 0,5 » en français, « 0.5 » en anglais et en japonais.
pub fn decimal(text: &str) -> String {
    if current() == FR { text.to_string() } else { text.replace(',', ".") }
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

    /// Chaque texte anglais a son japonais, avec autant de valeurs à placer.
    #[test]
    fn japanese_covers_every_english_entry() {
        for (english, japanese) in ENGLISH_PO.iter().zip(JAPANESE_PO) {
            let (english, japanese) = (read(&[english]), read(&[japanese]));
            for french in english.keys() {
                let text = japanese.get(french).unwrap_or_else(|| panic!("sans japonais : {french}"));
                assert_eq!(text.matches("{}").count(), french.matches("{}").count(), "{french}");
            }
        }
    }

    #[test]
    fn places_values_in_order_even_when_one_holds_braces() {
        assert_eq!(trf("« {} » est supprimé, tu es sur « {} ».", &[&"a{}b", &"Non calibré"]), "« a{}b » est supprimé, tu es sur « Non calibré ».");
    }
}
