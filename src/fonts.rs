// Le japonais à l'écran. Inter n'a ni kana ni kanji, et Slint demande au système une police de
// remplacement sans lui dire la langue : hors d'un Mac en japonais, les kanji peuvent alors
// prendre leur forme chinoise. Hiragino passe donc devant, et le choix du système reste derrière.

use slint::fontique_011::{fontique, shared_collection};

const JAPANESE: &str = "Hiragino Sans";

/// À appeler une fois le moteur choisi, avant la première fenêtre.
pub fn prefer_japanese() {
    let mut fonts = shared_collection();
    let Some(family) = fonts.family_id(JAPANESE) else { return };
    for script in [b"Hani", b"Hira", b"Kana"] {
        let key = fontique::FallbackKey::new(fontique::Script::from_bytes(*script), None);
        let system: Vec<_> = fonts.fallback_families(key).filter(|f| *f != family).collect();
        fonts.set_fallbacks(key, std::iter::once(family).chain(system));
    }
}
