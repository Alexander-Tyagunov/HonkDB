//! Help: the documents of this version. An agent gets the same sections with the same addresses, so a
//! person can open what an agent cites. The text is in the program: it needs no network.

use std::collections::HashSet;

use eframe::egui::{
    Align, CursorIcon, Key, Label, Margin, Response, RichText, ScrollArea, Sense, TextEdit, Ui,
    WidgetInfo, accesskit::Role, vec2,
};
use egui_phosphor::regular as icon;
use honk_core::Catalog;
use honk_docs::{DOCS, Found, Page, Section};

use crate::app::Action;
use crate::cited::{Citation, NO_RECORD};
use crate::markdown::{self, Block, Click};
use crate::theme::{note, palette, title};
use crate::ui::{caption, heading, icon_button};
use crate::workspace::View;

/// The page for a person who comes without a question.
const FIRST: &str = "start";
/// The most sections that a search shows.
const MOST: usize = 20;
/// The most characters of a search. A pasted citation is shorter.
const LONGEST: usize = 600;

pub struct Help {
    text: String,
    /// The text of the last search, and what it found.
    searched: String,
    found: Vec<Found>,
    page: &'static Page,
    /// The sections of the page, ready to show.
    sections: Vec<Part>,
    /// The section to which the page goes in the next frame.
    target: Option<&'static str>,
    /// The section that a person opened last.
    here: &'static str,
}

type Part = (&'static Section, Vec<Block>);

/// A heading of the open page.
struct Name<'a> {
    name: &'a str,
    /// 0 for the name of the page.
    level: usize,
    part: Option<&'a Part>,
}

/// The section for a view.
pub fn section_for(view: View) -> &'static str {
    match view {
        View::Query => "query-guide",
        View::Import => "import",
        View::History => "server#history-and-undo",
        View::LiveViews => "live-views",
        View::Knowledge => "memory#see-and-correct-the-notes-in-the-desktop-app",
        View::Records | View::Charts | View::Plot | View::Help => FIRST,
    }
}

impl Default for Help {
    fn default() -> Self {
        let mut help = Self {
            text: String::new(),
            searched: String::new(),
            found: Vec::new(),
            page: &DOCS.pages[0],
            sections: Vec::new(),
            target: None,
            here: "",
        };
        help.open(FIRST);
        help
    }
}

impl Help {
    /// Shows the page of a section, and goes to the section. An unknown address changes nothing.
    pub fn open(&mut self, address: &str) {
        let Some(section) = DOCS.find(address) else { return };
        let Some(page) = DOCS.page(&section.page) else { return };
        if self.page.page != page.page || self.sections.is_empty() {
            self.page = page;
            let sections = DOCS.sections_of(&page.page);
            self.sections = sections.map(|it| (it, markdown::parse(&it.text))).collect();
        }
        self.here = &section.address;
        self.target = Some(&section.address);
    }

    /// The headings of the page. One that has only other headings below it is not a section.
    fn names(&self) -> impl Iterator<Item = Name<'_>> {
        let mut above = Vec::new();
        self.sections.iter().flat_map(move |part| {
            let names: Vec<&str> = part.0.title.split(" > ").collect();
            let last = names.len() - 1;
            let is_new = |(i, name): &(usize, &&str)| *i == last || above.get(*i) != Some(*name);
            let new = names.iter().enumerate().filter(is_new);
            let new = new.map(|(level, name)| Name {
                name,
                level,
                part: (level == last).then_some(part),
            });
            let new: Vec<_> = new.collect();
            above = names;
            new
        })
    }

    #[cfg(test)]
    pub fn here(&self) -> &str {
        self.here
    }

    pub fn show(&mut self, ui: &mut Ui, catalog: &Catalog) -> Option<Action> {
        heading(ui, "Help");
        ui.add_space(8.0);
        let mut action = None;
        let height = ui.available_height();
        ui.horizontal_top(|ui| {
            let side = (ui.available_width() * 0.3).clamp(170.0, 270.0);
            ui.allocate_ui(vec2(side, height), |ui| {
                ui.set_width(side);
                ui.vertical(|ui| action = self.show_side(ui, catalog));
            });
            ui.add_space(14.0);
            ui.vertical(|ui| {
                let clicked = self.show_page(ui, catalog);
                action = action.take().or(clicked);
            });
        });
        action
    }

    fn show_side(&mut self, ui: &mut Ui, catalog: &Catalog) -> Option<Action> {
        let input = TextEdit::singleline(&mut self.text)
            .hint_text("Search, or paste a citation")
            .char_limit(LONGEST)
            .margin(Margin::symmetric(10, 8))
            .desired_width(f32::INFINITY);
        let input = ui.add(input);
        input.widget_info(|| {
            let mut info = WidgetInfo::text_edit(true, "", &self.text, "");
            info.label = Some("Search the help".into());
            info
        });
        ui.add_space(6.0);
        let is_enter = input.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
        if Citation::is_in(&self.text) {
            let Some(citation) = Citation::find(&self.text, catalog) else {
                ui.label(NO_RECORD);
                return None;
            };
            caption(ui, "The record of this citation");
            let name = format!("{} {}", citation.collection, citation.id);
            if !ui.link(RichText::new(name).color(palette(ui).live)).clicked() && !is_enter {
                return None;
            }
            self.text.clear();
            return Some(Action::Cited(citation));
        }
        let mut wanted = None;
        if self.text.trim().is_empty() {
            let list = ScrollArea::vertical().id_salt("help pages").auto_shrink([false, false]);
            list.show(ui, |ui| wanted = self.show_pages(ui));
        } else {
            if self.searched != self.text {
                self.searched.clone_from(&self.text);
                self.found = DOCS.search(&self.text, MOST);
            }
            let cited = DOCS.cited(&self.text);
            let list = ScrollArea::vertical().id_salt("help found").auto_shrink([false, false]);
            list.show(ui, |ui| {
                let p = palette(ui);
                if let Some(section) = cited {
                    caption(ui, "The section of this citation");
                    if ui.link(RichText::new(&section.title).color(p.live)).clicked() {
                        wanted = Some(section.address.as_str());
                    }
                    ui.add_space(10.0);
                } else if self.found.is_empty() {
                    ui.label("No section has these words.");
                }
                for found in &self.found {
                    if cited.is_some_and(|it| it.address == found.section.address) {
                        continue;
                    }
                    if ui.link(RichText::new(&found.section.title).color(p.live)).clicked() {
                        wanted = Some(found.section.address.as_str());
                    }
                    ui.label(note(plain(&found.text), p));
                    ui.add_space(8.0);
                }
            });
            if is_enter {
                let first = cited.or_else(|| self.found.first().map(|found| found.section));
                wanted = first.map(|section| section.address.as_str());
            }
        }
        if let Some(address) = wanted {
            self.open(address);
            self.text.clear();
        }
        None
    }

    fn show_pages(&self, ui: &mut Ui) -> Option<&'static str> {
        let p = palette(ui);
        let mut wanted = None;
        ui.spacing_mut().item_spacing.y = 3.0;
        ui.spacing_mut().interact_size.y = 24.0;
        ui.spacing_mut().button_padding.y = 3.0;
        let mut part = "";
        for page in &DOCS.pages {
            if page.part != part {
                part = &page.part;
                ui.add_space(8.0);
                caption(ui, part);
            }
            let is_open = page.page == self.page.page;
            if ui.selectable_label(is_open, &page.title).clicked() {
                wanted = Some(page.page.as_str());
            }
            if !is_open {
                continue;
            }
            for Name { name, level, part } in self.names().filter(|it| it.level > 0) {
                ui.horizontal(|ui| {
                    ui.add_space(12.0 * level as f32);
                    let Some((section, _)) = part else {
                        ui.label(note(name, p));
                        return;
                    };
                    let ink = if section.address == self.here { p.ink } else { p.muted };
                    let text = RichText::new(name).size(12.5).color(ink);
                    let link = ui.add(Label::new(text).wrap().sense(Sense::click()));
                    if link.on_hover_cursor(CursorIcon::PointingHand).clicked() {
                        wanted = Some(section.address.as_str());
                    }
                });
            }
        }
        wanted
    }

    fn show_page(&mut self, ui: &mut Ui, catalog: &Catalog) -> Option<Action> {
        let names: HashSet<&str> = catalog.collections.iter().map(|it| it.name.as_str()).collect();
        let is_collection = |name: &str| names.contains(name);
        let mut click = None;
        let mut target = self.target.take();
        // Each page starts at its top.
        let page = ScrollArea::vertical().id_salt(("help page", &self.page.page));
        page.auto_shrink([false, false]).show(ui, |ui| {
            ui.set_max_width(ui.available_width().min(760.0));
            ui.spacing_mut().item_spacing.y = 10.0;
            for Name { name, level, part } in self.names() {
                let place = show_name(ui, name, level, part.map(|(section, _)| *section));
                let Some((section, blocks)) = part else { continue };
                if target.is_some_and(|it| it == section.address) {
                    target = None;
                    place.scroll_to_me(Some(Align::TOP));
                }
                markdown::show(ui, blocks, &is_collection, &mut click);
            }
            // The last section can also come to the top.
            ui.add_space(ui.clip_rect().height() * 0.6);
        });
        match click? {
            Click::Section(address) => {
                self.open(&address);
                None
            }
            Click::Query(query) => Some(Action::Query(query)),
        }
    }
}

/// A heading of the page. One of a section has a button for its citation.
fn show_name(ui: &mut Ui, name: &str, level: usize, section: Option<&Section>) -> Response {
    ui.add_space([0.0, 16.0, 8.0][level.min(2)]);
    let row = ui.horizontal(|ui| {
        let label = ui.label(title(name, [24.0, 19.0, 15.5][level.min(2)]));
        ui.ctx().accesskit_node_builder(label.id, |node| node.set_role(Role::Heading));
        let Some(section) = section else { return };
        let hint = format!("Copy the citation of {}", section.address);
        if icon_button(ui, icon::HASH, &hint).clicked() {
            ui.ctx().copy_text(DOCS.citation(&section.title, &section.address));
        }
    });
    row.response
}

/// The lines of a search without the signs of Markdown.
fn plain(text: &str) -> String {
    let text = text.replace(['`', '*', '|'], " ").replace("---", " ");
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ")
}
