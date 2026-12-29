//! The name and the color that a person gives to a database, to tell their databases apart.
//!
//! They are only in this app. The server and the file of the database do not get them. They have a file of their own
//! next to the list of the databases, because HonkDB 0.4.0 refuses a list with a field that it does not know.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use eframe::egui::{
    Align2, Color32, FontId, Role, Sense, Stroke, StrokeKind, TextEdit, Ui, WidgetInfo, vec2,
};
use egui_phosphor::regular as icon;
use serde::{Deserialize, Serialize};

use crate::cited::plain_line;
use crate::connect::is_token;
use crate::known::{Key, Known, MOST, lock, read_text, write};
use crate::theme::{Palette, icons, note, palette};
use crate::ui::focus_ring;

/// The most characters of a name.
const LONGEST_NAME: usize = 60;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Tint {
    Red,
    Amber,
    Green,
    Blue,
    Violet,
    Pink,
}

impl Tint {
    const ALL: [Self; 6] =
        [Self::Red, Self::Amber, Self::Green, Self::Blue, Self::Violet, Self::Pink];

    /// The word for a person who cannot see the color.
    pub fn name(self) -> &'static str {
        match self {
            Self::Red => "Red",
            Self::Amber => "Amber",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Violet => "Violet",
            Self::Pink => "Pink",
        }
    }

    pub fn color(self, p: &Palette) -> Color32 {
        // The order of the groups of a chart.
        let [blue, amber, green, red, violet, pink, ..] = p.series;
        match self {
            Self::Red => red,
            Self::Amber => amber,
            Self::Green => green,
            Self::Blue => blue,
            Self::Violet => violet,
            Self::Pink => pink,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Label {
    /// Empty when the person gave none.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub color: Option<Tint>,
}

impl Label {
    pub fn is_empty(&self) -> bool {
        self.name.is_empty() && self.color.is_none()
    }

    /// Without spaces around the name. A character that nobody can see becomes a code.
    pub fn cleaned(&self) -> Self {
        let name = plain_line(&self.name);
        let name: String = name.trim().chars().take(LONGEST_NAME).collect();
        // The cut can leave a space at the end.
        Self { name: name.trim_end().to_owned(), color: self.color }
    }

    /// The file with the labels must have no secret, so a token in the wrong field stops here.
    pub fn check(&self) -> Result<(), &'static str> {
        if is_token(&self.name) {
            return Err(
                "The name is a token. Write another name, because the names are in a file.",
            );
        }
        Ok(())
    }

    fn is_good(&self) -> bool {
        *self == self.cleaned()
    }

    /// The two questions. Returns `true` when the person pressed Enter in the name.
    pub fn edit(&mut self, ui: &mut Ui, width: f32, takes_focus: bool) -> bool {
        let p = palette(ui);
        let text = |text: &str| eframe::egui::RichText::new(text).color(p.muted);
        let label = ui.label(text("Name, optional. Only this app shows it"));
        let input = TextEdit::singleline(&mut self.name)
            .char_limit(LONGEST_NAME)
            .hint_text("my website")
            .desired_width(width);
        let field = ui.add(input).labelled_by(label.id);
        if takes_focus {
            field.request_focus();
        }
        let enter = field.lost_focus() && ui.input(|i| i.key_pressed(eframe::egui::Key::Enter));
        ui.add_space(4.0);
        ui.label(text("Color"));
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for choice in std::iter::once(None).chain(Tint::ALL.map(Some)) {
                if swatch(ui, choice, self.color == choice) {
                    self.color = choice;
                }
            }
            ui.add_space(6.0);
            ui.label(note(self.color.map_or("No color", Tint::name), p));
        });
        enter
    }
}

/// One color to select. A check is on the selected one.
fn swatch(ui: &mut Ui, tint: Option<Tint>, is_selected: bool) -> bool {
    let p = palette(ui);
    let name = tint.map_or("No color", Tint::name);
    let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
    response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, is_selected, name));
    let painter = ui.painter();
    let (at, radius) = (rect.center(), if response.hovered() { 11.0 } else { 10.0 });
    let ink = match tint {
        Some(tint) => {
            painter.circle_filled(at, radius, tint.color(p));
            p.base
        }
        None => {
            painter.circle_stroke(at, radius - 0.5, Stroke::new(1.0, p.muted));
            p.ink
        }
    };
    if is_selected {
        painter.text(at, Align2::CENTER_CENTER, icon::CHECK, FontId::new(13.0, icons()), ink);
        let ring = Stroke::new(1.5, p.ink);
        painter.rect_stroke(rect, 14.0, ring, StrokeKind::Inside);
    }
    if response.has_focus() {
        focus_ring(painter, rect, 14.into(), p);
    }
    let is_clicked = response.clicked();
    response.on_hover_text(name);
    is_clicked
}

pub type All = HashMap<Key, Label>;

/// The file with the labels. Without a path, the app keeps none.
pub struct Labels(pub Option<PathBuf>);

#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Content {
    labels: Vec<Labelled>,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Labelled {
    database: Known,
    label: Label,
}

impl Labels {
    /// A list of `n` labels takes `n` steps: each database has one key, also when two paths lead to one file.
    pub fn read(&self) -> Result<All, String> {
        let content = self.content()?;
        Ok(content.labels.into_iter().map(|one| (one.database.key(), one.label)).collect())
    }

    fn content(&self) -> Result<Content, String> {
        let Some(path) = &self.0 else { return Ok(Content::default()) };
        let read = || {
            let Some(text) = read_text(path)? else { return Ok(Content::default()) };
            let content: Content =
                serde_json::from_str(&text).map_err(|error| error.to_string())?;
            let is_good = |one: &Labelled| one.database.is_possible() && one.label.is_good();
            if content.labels.len() > MOST || !content.labels.iter().all(is_good) {
                return Err("it has a label that is not possible".to_owned());
            }
            Ok(content)
        };
        read().map_err(|error| {
            format!(
                "The app cannot read the names and colors of your databases: {error}. The databases are not \
                 damaged. Delete {} to name them again.",
                path.display()
            )
        })
    }

    /// Saves the label of one database. An empty one goes away.
    ///
    /// `listed` reads the list of the databases. The labels of databases that are not in it go away too, because an
    /// app of version 0.4.0 removes a database only from the list. A label comes after its database is in the list,
    /// so another window can lose none when `listed` runs after the read of the labels.
    pub fn save(
        &self,
        known: &Known,
        label: &Label,
        listed: impl FnOnce() -> Result<Vec<Known>, String>,
    ) -> Result<(), String> {
        let Some(path) = &self.0 else { return Ok(()) };
        let failed = |error| format!("The app cannot save the name and the color: {error}.");
        // From the read to the rename, no other window can change the labels.
        let _lock = lock(path).map_err(failed)?;
        let mut labels = self.content()?.labels;
        // A list that nobody can read says nothing about what is in it.
        let kept = listed().ok().map(|all| all.iter().map(Known::key).collect::<HashSet<_>>());
        let own = known.key();
        labels.retain(|one| {
            let key = one.database.key();
            key != own && kept.as_ref().is_none_or(|kept| kept.contains(&key))
        });
        if !label.is_empty() {
            labels.push(Labelled { database: known.plain(), label: label.clone() });
        }
        if labels.len() > MOST {
            return Err(failed(format!("there is room for {MOST}")));
        }
        let text = serde_json::to_vec_pretty(&Content { labels });
        text.map_err(|error| error.to_string()).and_then(|text| write(path, &text)).map_err(failed)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use std::fs;
    use std::path::Path;

    use super::*;
    use crate::cloud::Place;
    use crate::known::List;
    use crate::test_dir::TestDir;

    fn cloud(host: &str) -> Known {
        Known::Cloud(Place { host: host.into(), port: 7600, cert: None, login: None, net: None })
    }

    fn label(name: &str) -> Label {
        Label { name: name.into(), color: Some(Tint::Green) }
    }

    /// Random changes next to a slow and exact model: a list of pairs, compared with `is_same`.
    #[test]
    fn labels_are_as_in_a_model() {
        let dir = TestDir::new("app-label-model");
        let list = List::at(dir.join("app/databases.json"));
        let mut all: Vec<Known> = ["a.example", "b.example", "anna@a.example"].map(cloud).to_vec();
        for name in ["one", "two"] {
            fs::write(dir.join(name), "").unwrap();
            all.push(Known::File(dir.join(name)));
        }
        #[cfg(unix)]
        {
            // Two paths to one file.
            std::os::unix::fs::symlink(dir.join("one"), dir.join("link")).unwrap();
            all.push(Known::File(dir.join("link")));
        }
        for (a, b) in all.iter().flat_map(|a| all.iter().map(move |b| (a, b))) {
            assert_eq!(a.is_same(b), a.key() == b.key());
        }
        let mut listed: Vec<Known> = Vec::new();
        let mut model: Vec<(Known, Label)> = Vec::new();
        let mut random = 0x9E37_79B9_7F4A_7C15_u64;
        for step in 0..400 {
            random ^= random << 13;
            random ^= random >> 7;
            random ^= random << 17;
            let known = &all[(random >> 8) as usize % all.len()];
            match (random >> 32) % 4 {
                0 => {
                    list.add(known).unwrap();
                    listed.retain(|one| !one.is_same(known));
                    listed.push(known.clone());
                }
                // What an app of version 0.4.0 does: the label stays until the next change of a label.
                1 => {
                    list.remove(known).unwrap();
                    listed.retain(|one| !one.is_same(known));
                }
                kind => {
                    let new = if kind == 2 { label(&step.to_string()) } else { Label::default() };
                    list.labels().save(known, &new, || list.read()).unwrap();
                    model.retain(|(one, _)| {
                        !one.is_same(known) && listed.iter().any(|it| it.is_same(one))
                    });
                    if !new.is_empty() {
                        model.push((known.clone(), new));
                    }
                }
            }
            let labels = list.labels().read().unwrap();
            assert_eq!(labels.len(), model.len(), "step {step}");
            for known in &all {
                let expected = model.iter().find(|(one, _)| one.is_same(known));
                assert_eq!(labels.get(&known.key()), expected.map(|(_, label)| label), "{step}");
            }
        }
    }

    #[test]
    fn two_windows_lose_no_label() {
        let dir = TestDir::new("app-label-many");
        let path = dir.join("app/databases.json");
        let known = |thread: usize, i: usize| cloud(&format!("{thread}-{i}.example"));
        // The lock has no queue, so a slow disk can refuse a change. It did nothing then.
        let until_done = |change: &dyn Fn() -> Result<(), String>| {
            (0..30).find(|_| change().is_ok()).expect("a change is never done");
        };
        std::thread::scope(|scope| {
            for thread in 0..4 {
                let (list, known) = (List::at(path.clone()), &known);
                scope.spawn(move || {
                    for i in 0..12 {
                        let (known, label) = (known(thread, i), label(&format!("{thread} {i}")));
                        until_done(&|| list.add(&known));
                        until_done(&|| list.labels().save(&known, &label, || list.read()));
                    }
                });
            }
        });
        let labels = List::at(path).labels().read().unwrap();
        assert_eq!(labels.len(), 48);
        for (thread, i) in (0..4).flat_map(|thread| (0..12).map(move |i| (thread, i))) {
            assert_eq!(labels[&known(thread, i).key()].name, format!("{thread} {i}"));
        }
    }

    /// The list of 0.4.0 refuses each field that it does not know, so a label must leave the list as it is.
    #[test]
    fn a_label_does_not_change_the_list() {
        let dir = TestDir::new("app-label-apart");
        let path = dir.join("databases.json");
        // As 0.4.0 writes it.
        let old = r#"{
  "databases": [
    {
      "cloud": {
        "host": "anna@db.example.com",
        "port": 7600,
        "cert": null,
        "login": null
      }
    }
  ]
}"#;
        fs::write(&path, old).unwrap();
        let list = List::at(path.clone());
        let known = list.read().unwrap().remove(0);
        assert!(list.labels().read().unwrap().is_empty());
        list.labels().save(&known, &label("my website"), || list.read()).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), old);
        assert_eq!(list.labels().read().unwrap()[&known.key()], label("my website"));
        list.add(&known).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), old);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let rights = fs::metadata(dir.join("labels.json")).unwrap().permissions();
            assert_eq!(rights.mode() & 0o777, 0o600);
        }
    }

    #[test]
    fn damaged_labels_are_an_error_and_stay() {
        let dir = TestDir::new("app-label-bad");
        let list = List::at(dir.join("databases.json"));
        let path = dir.join("labels.json");
        let place = r#"{"cloud":{"host":"a.example","port":7600,"cert":null,"login":null}}"#;
        let long = "x".repeat(LONGEST_NAME + 1);
        for bad in [
            "{".to_owned(),
            format!(r#"{{"labels":[{{"database":{place},"label":{{"name":"{long}"}}}}]}}"#),
            format!(r#"{{"labels":[{{"database":{place},"label":{{"name":"a\u202eb"}}}}]}}"#),
            format!(r#"{{"labels":[{{"database":{place},"label":{{"color":"beige"}}}}]}}"#),
            format!(r#"{{"labels":[{{"database":{place},"label":{{"token":"t"}}}}]}}"#),
            r#"{"labels":[{"database":{"file":"shop.honk"},"label":{"name":"a"}}]}"#.to_owned(),
        ] {
            fs::write(&path, &bad).unwrap();
            assert!(list.labels().read().is_err_and(|error| error.contains("Delete")), "{bad}");
            assert!(list.labels().save(&cloud("a.example"), &label("a"), || list.read()).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), bad);
        }
    }

    #[test]
    fn a_name_has_no_hidden_character() {
        let name = |name: &str| Label { name: name.into(), color: None }.cleaned().name;
        assert_eq!(name("  my website "), "my website");
        assert_eq!(name("a\u{202e}b\nc"), "a\\u{202e}b c");
        for text in ["\u{202e}".repeat(80), " x ".repeat(80), "é".repeat(80)] {
            let once = Label { name: text, color: None }.cleaned();
            assert!(once.is_good() && once.name.chars().count() <= LONGEST_NAME);
        }
    }

    #[test]
    fn without_a_list_there_is_no_file() {
        let list = List::default();
        list.labels().save(&cloud("a.example"), &label("a"), || list.read()).unwrap();
        assert!(list.labels().read().unwrap().is_empty());
        assert!(!Path::new("labels.json").exists());
    }
}
