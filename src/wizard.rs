//! Le parcours : la bienvenue, l'assistant de calibration en quatre temps, le passage aux photos, et les phrases qui disent où l'on en est.

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use slint::{ComponentHandle, Model};

use crate::engine::{APPLY_PRESET, PATCHES};
use crate::{App, MainWindow, Ui, french};

/// Les cinq temps, puis l'état : ce qu'on voit en revenant calibrer sans être forcé de tout refaire.
pub const NAME: i32 = 0;
pub const MIRE: i32 = 1;
pub const EDGES: i32 = 2;
pub const COLOURS: i32 = 3;
pub const CHECK: i32 = 4;
pub const RECAP: i32 = 5;

/// Les sous-étapes du temps des couleurs : luminosité, clairs, moyens, foncés, noir.
pub const PARTS: usize = 5;
const NOIR: i32 = 4;
/// Le palier du noir, et le centre de chaque zone de gris, à 15, 50 et 85 %.
const BLACK: usize = 20;
const ZONE_CENTRES: [usize; 3] = [3, 10, 17];
/// Les cases que chaque zone déplace le plus d'après `ZONE_REACH` : celles que la consigne nomme.
const ZONE_CASES: [&str; 3] = ["5 à 25", "35 à 65", "75 à 95"];
/// Où chaque zone s'éteint : le blanc et le noir ne bougent pas avec elle.
const ZONE_REACH: [(f64, f64, f64); 3] = [(0.0, 15.0, 50.0), (15.0, 50.0, 85.0), (50.0, 85.0, 100.0)];
/// Bords : la règle va de −4 à +4 mm, et la feuille réelle reste proche de la feuille théorique.
const RULER_REACH: f64 = 4.0;
const SHEET_GAP: f64 = 2.0;
const EDGE_NAMES: [&str; 4] = ["Gauche", "Droite", "Haut", "Bas"];

/// La phrase unique du réglage type, et celle d'un calibrage où rien n'a été touché.
const STARTER_LINE: &str = "Un réglage type, mesuré sur une CP1300 : ça rapproche, sans garantir.";
const SAME_LINE: &str = "Couleurs : tu n'as rien changé, elles partent telles quelles.";

/// Le poids d'une zone sur un palier : un triangle, pour que les voisins suivent.
fn zone_weight(zone: usize, patch: usize) -> f64 {
    let (start, top, end) = ZONE_REACH[zone];
    let percent = patch as f64 * 5.0;
    if percent <= start || percent >= end {
        0.0
    } else if percent <= top {
        (percent - start) / (top - start)
    } else {
        (end - percent) / (end - top)
    }
}

/// Une liste de côtés, en français : « Droite et Bas ».
fn side_list(names: &[&str]) -> String {
    match names {
        [] => String::new(),
        [one] => one.to_string(),
        [head @ .., last] => format!("{} et {last}", head.join(", ")),
    }
}

impl App {
    /// Va à un temps de l'assistant. La vue suit seule : on règle contre l'imprimante nue, on vérifie le calibré.
    pub fn go_wizard(&mut self, at: i32) {
        self.enter_wizard();
        // Seul un calibrage à soi se règle : sinon on en crée un, et ça commence par son nom.
        if at < RECAP && !self.settings.active_preset().is_own() {
            return self.start_new();
        }
        self.keep_name_unique();
        self.calibrating = true;
        self.welcome = false;
        self.wizard = at;
        self.view = if at == CHECK || at == RECAP { 1 } else { 0 };
        self.verified = false;
        self.finished = false;
        self.wizard_note.clear();
        self.pending_note.clear();
        if at == COLOURS {
            self.set_colour_part(self.colour_part);
        }
        self.settle_name();
        self.show();
    }

    /// En venant d'Imprimer, l'assistant règle le calibrage de l'image affichée ; le commun est gardé pour le retour.
    fn enter_wizard(&mut self) {
        if !self.calibrating && self.print_preset.is_none() {
            let shown = self.shown_settings();
            self.print_preset = Some(self.settings.active_preset().name.clone());
            self.settings.active = shown.active;
            self.settings.reference = shown.reference;
        }
    }

    /// Au retour : à toutes les images, ce calibrage devient le commun ; sinon il va à l'image sélectionnée, et le commun revient.
    fn leave_wizard(&mut self) {
        let Some(before) = self.print_preset.take() else { return };
        if self.settings.apply_all[APPLY_PRESET] {
            return;
        }
        let chosen = self.settings.active_preset().name.clone();
        let index = self.settings.presets.iter().position(|p| p.name == before);
        if let (Some(path), Some(index)) = (self.photos.get(self.selected).cloned(), index) {
            self.customs.entry(path).or_default().preset = (chosen != before).then_some(chosen);
            self.settings.active = index;
            if !self.settings.presets[index].locked {
                self.settings.reference = index;
            }
        }
    }

    /// Un calibrage neuf, parti de zéro, et l'assistant à sa première étape. `new_from` permet d'y renoncer tant qu'il est intact.
    pub fn start_new(&mut self) {
        self.enter_wizard();
        let from = self.settings.active;
        // Déjà un calibrage neuf intact : pas d'autre « Mon imprimante » pour autant.
        if self.new_from.is_none() || !self.settings.active_preset().is_pristine() {
            self.start_own();
            self.new_from = Some(from);
        }
        self.parts_touched = [false; PARTS];
        self.colour_part = 0;
        self.check_passed = false;
        self.dirty = true;
        self.go_wizard(NAME);
    }

    /// « Retour » depuis le nom d'un calibrage neuf et intact : il n'a jamais existé.
    fn abandon_new(&mut self) {
        let Some(from) = self.new_from.take() else { return };
        if self.settings.active_preset().is_pristine() {
            let index = self.settings.active;
            self.settings.presets.remove(index);
            self.settings.active = from.min(self.settings.presets.len() - 1);
            self.settings = std::mem::take(&mut self.settings).normalised();
            self.dirty = true;
        }
    }

    /// Un autre calibrage porte-t-il déjà ce nom ? Il distingue les mires imprimées : deux fois le même ne les distinguerait plus.
    fn name_taken(&self, name: &str) -> bool {
        let index = self.settings.active;
        self.settings.presets.iter().enumerate().any(|(i, p)| i != index && p.name.trim().eq_ignore_ascii_case(name.trim()))
    }

    /// On quitte un nom encore modifiable sans passer par « Suivant » : un doublon reçoit un numéro.
    pub fn keep_name_unique(&mut self) {
        if self.new_from.is_none() {
            return;
        }
        let name = self.settings.active_preset().name.clone();
        if self.name_taken(&name) {
            let free = (2..).map(|n| format!("{} {n}", name.trim())).find(|candidate| !self.name_taken(candidate)).expect("un nom libre");
            let index = self.settings.active;
            self.settings.presets[index].name = free;
            self.dirty = true;
        }
    }

    /// Le nom tapé perd ses espaces de fin quand on quitte le champ, ou l'écran.
    pub fn settle_name(&mut self) {
        let index = self.settings.active;
        let trimmed = self.settings.presets[index].name.trim().to_string();
        if self.settings.presets[index].name != trimmed {
            self.settings.presets[index].name = trimmed;
            self.dirty = true;
        }
    }

    /// La zone de gris d'une sous-étape, s'il y en a une.
    fn zone(&self) -> Option<usize> {
        (1..NOIR).contains(&self.colour_part).then(|| self.colour_part as usize - 1)
    }

    /// Chaque sous-étape règle sa zone, le noir son palier. La grille gris par gris se replie à chaque changement.
    pub fn set_colour_part(&mut self, part: i32) {
        self.colour_part = part;
        self.fine = false;
        self.settle_anchor();
    }

    fn settle_anchor(&mut self) {
        if self.fine {
            return;
        }
        let patch = match self.zone() {
            Some(zone) => ZONE_CENTRES[zone],
            None => BLACK,
        };
        self.picked = BTreeSet::from([patch]);
        self.anchor = patch;
    }

    /// Ce que chaque palier prend d'un mouvement de curseur.
    pub fn tune_weights(&self) -> [f64; PATCHES] {
        let mut weights = [0.0; PATCHES];
        for (patch, weight) in weights.iter_mut().enumerate() {
            *weight = if let (Some(zone), false) = (self.zone(), self.fine) {
                zone_weight(zone, patch)
            } else if self.picked.contains(&patch) {
                1.0
            } else {
                0.0
            };
        }
        weights
    }

    /// Les champs repartent de ce qui est enregistré, s'ils viennent de l'utilisateur ; sinon vides, jamais les chiffres d'une autre imprimante.
    pub fn load_readings(&mut self) {
        if self.settings.edges_measured {
            self.reading_text = self.settings.readings.map(|v| french(v, 2, true));
        }
        self.assess_readings();
    }

    /// Juge les quatre bords tels que tapés. Le décalage ne s'applique que s'ils sont complets et cohérents.
    pub fn assess_readings(&mut self) {
        self.reading_bad = true;
        let refused = "Le décalage n'est pas appliqué.";
        let mut values = [0.0; 4];
        let mut missing = Vec::new();
        for (i, text) in self.reading_text.iter().enumerate() {
            let text = text.trim();
            let name = EDGE_NAMES[i];
            if text.is_empty() || ["-", "−", "+", ",", "."].contains(&text) {
                missing.push(name);
                continue;
            }
            let Ok(value) = text.replace(',', ".").replace('−', "-").parse::<f64>() else {
                self.reading_result = format!("Vérifie « {name} » : ce n'est pas un nombre. {refused}");
                return;
            };
            if value.abs() > RULER_REACH {
                self.reading_result = format!("Vérifie « {name} » : {} mm, c'est hors de la règle, qui va de −4 à +4. {refused}", french(value, 2, true));
                return;
            }
            values[i] = value;
        }
        if missing.len() == EDGE_NAMES.len() {
            self.reading_bad = false;
            self.reading_result = "Si tu passes sans mesurer, on garde les réglages de bords actuels.".to_string();
            return;
        }
        if !missing.is_empty() {
            self.reading_bad = false;
            self.reading_result = format!("Encore à lire : {}.", side_list(&missing));
            return;
        }
        // Le papier a une taille : deux côtés opposés ne peuvent pas s'écarter ensemble de la feuille théorique.
        for (a, b) in [(0, 1), (2, 3)] {
            if (values[a] + values[b]).abs() > SHEET_GAP {
                let doubtful = if values[a].abs() >= values[b].abs() { a } else { b };
                self.reading_result = format!("« {} » et « {} » ne vont pas ensemble : leur somme devrait rester près de 0. Vérifie surtout « {} ». {refused}", EDGE_NAMES[a], EDGE_NAMES[b], EDGE_NAMES[doubtful]);
                return;
            }
        }
        self.reading_bad = false;
        self.settings.readings = values;
        self.settings.edges_measured = true;
        self.apply_readings();
        let (x, y) = (self.settings.offset_x, self.settings.offset_y);
        self.reading_result = if x == 0.0 && y == 0.0 {
            "Tes 4 mesures sont cohérentes. Ton imprimante est bien centrée : rien à recaler ; la vérification le confirmera.".to_string()
        } else {
            format!("Tes 4 mesures sont cohérentes. Ton imprimante décale de {} mm en largeur et {} mm en hauteur. Tes tirages seront recalés ; la vérification le confirmera.", french(x, 2, true), french(y, 2, true))
        };
    }

    fn show(&mut self) {
        if let Some(w) = self.ui() {
            let ui = w.global::<Ui>();
            ui.set_home(self.welcome);
            ui.set_print_done(false);
        }
        self.refresh();
    }

    /// La fin de l'assistant : l'utilisateur repart toujours avec son calibrage.
    fn finish(&mut self) {
        self.check_passed = self.verified;
        self.new_from = None;
        self.go_wizard(RECAP);
        self.finished = true;
        if !self.settings.active_preset().is_own() {
            self.editable();
        }
        self.settings.onboarded = true;
        self.dirty = true;
        self.refresh();
    }

    fn next(&mut self) {
        match self.wizard {
            NAME => {
                self.settle_name();
                let name = self.settings.active_preset().name.clone();
                if self.new_from.is_some() && self.name_taken(&name) {
                    self.wizard_note = format!("« {name} » existe déjà. Choisis un autre nom : c'est lui qui distingue tes mires.");
                    self.wizard_note_ok = false;
                    self.refresh();
                } else {
                    self.go_wizard(MIRE);
                }
            }
            MIRE => self.go_wizard(EDGES),
            EDGES => {
                self.colour_part = 0;
                self.go_wizard(COLOURS);
            }
            COLOURS if self.colour_part < NOIR => {
                self.set_colour_part(self.colour_part + 1);
                self.refresh();
            }
            COLOURS => self.go_wizard(CHECK),
            CHECK => self.finish(),
            _ => self.go_print(),
        }
    }

    fn back(&mut self) {
        match self.wizard {
            NAME => {
                self.abandon_new();
                if self.settings.onboarded {
                    self.go_print();
                } else {
                    self.print_preset = None;
                    self.calibrating = false;
                    self.welcome = true;
                    self.show();
                }
            }
            // Un calibrage neuf repasse par son nom ; une réédition repart d'où elle vient.
            MIRE if self.new_from.is_some() => self.go_wizard(NAME),
            MIRE | RECAP => self.go_print(),
            EDGES => self.go_wizard(MIRE),
            COLOURS if self.colour_part > 0 => {
                self.set_colour_part(self.colour_part - 1);
                self.refresh();
            }
            COLOURS => self.go_wizard(EDGES),
            // « Ajuster encore » : l'écran imite la première feuille, pas celle qui vient de sortir.
            CHECK if self.verified => {
                self.set_colour_part(0);
                self.go_wizard(COLOURS);
                self.wizard_note = "Reprends ta PREMIÈRE feuille, celle sans correction : c'est elle que l'écran imite, pas celle que tu viens d'imprimer. Tes réglages sont gardés.".into();
                self.wizard_note_ok = false;
                self.refresh();
            }
            _ => self.go_wizard(COLOURS),
        }
    }

    /// Passe à l'étape Imprimer. Y aller, c'est avoir calibré ou passé : la bienvenue ne revient plus.
    pub fn go_print(&mut self) {
        self.keep_name_unique();
        self.leave_wizard();
        self.calibrating = false;
        self.welcome = false;
        self.new_from = None;
        self.view = 1;
        self.finished = false;
        self.wizard_note.clear();
        self.pending_note.clear();
        self.settle_name();
        self.settings.onboarded = true;
        self.dirty = true;
        self.show();
    }

    /// Le décalage suit les lectures : rien à valider, et les réglages fins repartent de là.
    pub fn apply_readings(&mut self) {
        let (x, y) = self.settings.paper_offset();
        let Some(page) = self.page.clone() else { return };
        let (bx, by) = page.bleed_mm();
        self.settings.offset_x = ((x * 20.0).round() / 20.0).clamp(-bx, bx);
        self.settings.offset_y = ((y * 20.0).round() / 20.0).clamp(-by, by);
    }

    /// Une feuille est sortie. L'assistant le dit et passe à la suite ; l'étape Imprimer propose la photo d'après.
    fn printed(&mut self) {
        // Le nom est sur le papier : il ne bouge plus, et ce calibrage n'est plus à abandonner.
        if self.calibrating {
            self.keep_name_unique();
            self.new_from = None;
        }
        if self.calibrating && self.wizard == MIRE {
            self.go_wizard(EDGES);
            self.wizard_note = "Ta mire est sortie.".into();
            self.wizard_note_ok = true;
            self.refresh();
        } else if self.calibrating && self.wizard == CHECK {
            self.verified = true;
            self.refresh();
        } else if !self.calibrating
            && let Some(w) = self.ui()
        {
            w.global::<Ui>().set_print_done(true);
            self.refresh();
        }
    }

    /// Toutes les phrases de l'état : c'est ici qu'on sait dire ce qui se passe, en mots.
    pub fn set_words(&self) {
        let Some(window) = self.ui() else { return };
        let ui = window.global::<Ui>();
        let shown = self.shown_settings();
        let s = &shown;
        let active = s.active_preset();
        let own = active.is_own();

        ui.set_onboarded(s.onboarded);
        ui.set_name_fixed(self.new_from.is_none());
        ui.set_wizard(self.wizard);
        ui.set_colour_part(self.colour_part);
        ui.set_part_mask(self.parts_touched.iter().enumerate().map(|(i, on)| (*on as i32) << i).sum());
        ui.set_zone_cases(self.zone().map_or("", |zone| ZONE_CASES[zone]).into());
        ui.set_verified(self.verified);
        ui.set_finished(self.finished);
        ui.set_wizard_note(self.wizard_note.as_str().into());
        ui.set_wizard_note_ok(self.wizard_note_ok);
        ui.set_printer_skipped(self.printer_skipped);
        ui.set_calibrated(own);
        ui.set_edges_measured(s.edges_measured);
        ui.set_reading_result(self.reading_result.as_str().into());
        ui.set_reading_bad(self.reading_bad);
        ui.set_preset_event(self.preset_event.as_str().into());

        let raw = active.locked;
        ui.set_preset_note(
            if active.locked {
                "L'image part telle quelle, sans calibrage. Choisis un calibrage pour voir la différence.".to_string()
            } else if active.starter {
                STARTER_LINE.to_string()
            } else {
                "Ton calibrage, réglé sur ton imprimante.".to_string()
            }
            .into(),
        );

        // Ce que l'assistant montre, dit au-dessus de l'aperçu : il fixe seul la vue.
        let working = self.working();
        let view_line = match (self.calibrating, self.wizard) {
            (false, _) => "",
            (_, NAME | MIRE) => "La mire que tu vas imprimer.",
            (_, EDGES) if s.edges_measured => "La mire. Le filet suit tes mesures : c'est le bord de ton papier.",
            (_, EDGES) => "La mire, telle que tu l'as imprimée.",
            (_, COLOURS) if working.is_pristine() => "La mire, neutre. Règle-la pour qu'elle ressemble à ta première feuille.",
            (_, COLOURS) => "L'écran imite ta première feuille, avec tes réglages.",
            (_, CHECK) => "Ce que ta feuille doit montrer : des gris neutres, l'image recalée.",
            _ if own => "La mire, telle qu'elle doit sortir avec tes réglages.",
            _ => "La mire que tu vas imprimer.",
        };
        ui.set_view_line(view_line.into());
        ui.set_check_line(if s.edges_measured { "Toutes les règles devraient maintenant indiquer environ 0." } else { "Tu n'as pas mesuré les bords : les règles peuvent indiquer autre chose que 0." }.into());

        // La touche dit ce qui part : le réglage type n'est pas un calibrage de cette imprimante.
        ui.set_print_label(if raw { "Imprimer non calibré" } else if active.starter { "Imprimer avec le réglage type" } else { "Imprimer calibré" }.into());

        // Le décalage réel, après arrondi et limite du fond perdu : c'est lui qui part sur la feuille.
        let (x, y) = (s.offset_x, s.offset_y);
        let moved = format!("{} mm en largeur et {} mm en hauteur", french(x, 2, true), french(y, 2, true));
        ui.set_recap_title(if self.finished { "C'est enregistré".to_string() } else if own { format!("« {} »", active.name) } else { "Pas encore calibré".to_string() }.into());
        ui.set_recap_edges(
            if s.edges_measured {
                format!("Bords : ton imprimante décale de {moved}, tes tirages sont recalés.")
            } else if x == 0.0 && y == 0.0 {
                "Bords : pas mesurés, aucun décalage appliqué.".to_string()
            } else {
                format!("Bords : pas mesurés, on garde le décalage de {moved}.")
            }
            .into(),
        );
        ui.set_recap_colours(
            if active.locked {
                "Couleurs : aucune correction avec « Non calibré ».".to_string()
            } else if active.starter {
                STARTER_LINE.to_string()
            } else if active.is_pristine() && !active.factory {
                SAME_LINE.to_string()
            } else if active.is_pristine() {
                format!("Couleurs : celles du réglage type, sans retouche, sous « {} ».", active.name)
            } else {
                format!("Couleurs : tes réglages, enregistrés sous « {} ».", active.name)
            }
            .into(),
        );
        ui.set_recap_check(if self.finished && !self.check_passed { "Pas de vérification faite : rien ne confirme encore que tes tirages ressemblent à l'écran. Tu pourras la faire depuis Calibrer." } else { "" }.into());
        ui.set_recap_next(
            if own {
                format!("Ensuite, passe à tes photos : elles sortiront avec « {} ».", active.name)
            } else {
                "Environ 5 minutes et 2 feuilles, pour que tes tirages ressemblent à tes photos.".to_string()
            }
            .into(),
        );

        // Ce qui va sortir, dit avant le clic.
        let names = self.strip_names();
        let name = names.get(self.selected).map_or("", |n| n.rsplit_once('.').map_or(n.as_str(), |(stem, _)| stem));
        // Un nom très long ne décale pas le panneau.
        let name = if name.chars().count() > 28 { format!("{}…", name.chars().take(27).collect::<String>()) } else { name.to_string() };
        let how = if raw {
            "sans calibrage".to_string()
        } else if active.starter {
            "avec le réglage type".to_string()
        } else {
            format!("calibré avec « {} »", active.name)
        };
        let which = if names.len() > 1 { format!(" La touche bleue n'imprime que celle-ci, la {} sur {}.", self.selected + 1, names.len()) } else { String::new() };
        ui.set_print_summary(format!("{name}, {how}. Feuille Postcard : une feuille, environ une minute.{which}").into());
        ui.set_has_next_photo(self.selected + 1 < self.photos.len());
        ui.set_batch_label(format!("Imprimer les {} photos", names.len()).into());

        ui.set_pending(self.pending_note.as_str().into());
    }
}

pub fn wire(window: &MainWindow, app: &Rc<RefCell<App>>) {
    let ui = window.global::<Ui>();

    let a = app.clone();
    ui.on_set_step(move |step| {
        let mut app = a.borrow_mut();
        if step == 0 { app.go_wizard(RECAP) } else { app.go_print() }
    });
    let a = app.clone();
    ui.on_set_wizard(move |at| a.borrow_mut().go_wizard(at));
    // Différés : la touche cliquée peut disparaître avec son panneau.
    let a = app.clone();
    ui.on_new_preset(move || {
        let a = a.clone();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || a.borrow_mut().start_new());
    });
    let a = app.clone();
    ui.on_edit_preset(move || {
        let a = a.clone();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || {
            let mut app = a.borrow_mut();
            app.new_from = None;
            app.go_wizard(MIRE);
        });
    });
    let a = app.clone();
    ui.on_wizard_next(move || a.borrow_mut().next());
    let a = app.clone();
    ui.on_wizard_back(move || a.borrow_mut().back());
    let a = app.clone();
    ui.on_set_part(move |part| {
        let mut app = a.borrow_mut();
        app.set_colour_part(part);
        app.refresh();
    });
    let a = app.clone();
    ui.on_set_fine(move |fine| {
        let mut app = a.borrow_mut();
        app.fine = fine;
        app.settle_anchor();
        app.refresh();
    });
    let a = app.clone();
    ui.on_skip_printer(move || {
        let mut app = a.borrow_mut();
        app.printer_skipped = true;
        app.refresh();
    });
    let a = app.clone();
    ui.on_print_finished(move || {
        // Le bouton qui a lancé le tirage peut disparaître avec l'écran : on ne le détruit pas sous lui.
        let a = a.clone();
        slint::Timer::single_shot(std::time::Duration::ZERO, move || a.borrow_mut().printed());
    });
    let a = app.clone();
    ui.on_next_photo(move || {
        let mut app = a.borrow_mut();
        if app.selected + 1 < app.strip.row_count() {
            app.selected += 1;
            app.clear_done();
            app.refresh();
        }
    });
}
