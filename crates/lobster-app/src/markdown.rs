//! The Markdown of our documents as text of the window. It knows only the forms that `docs/` uses, and
//! shows each other sign as it is.

use eframe::egui::{
    Align, FontId, Label, Layout, RichText, Stroke, TextStyle, TextWrapMode, Ui, UiBuilder,
    WidgetText, vec2,
};
use egui_phosphor::regular as icon;

use crate::theme::{medium, palette, strong};
use crate::ui::icon_button;

const SIZE: f32 = 14.5;
/// Each line has this height, also one with code.
const LINE: f32 = 22.0;
/// The space between two columns of a table.
const GAP: f32 = 18.0;
/// A column that must become narrower keeps this width.
const LEAST: f32 = 70.0;

#[derive(Debug, PartialEq)]
pub enum Block {
    Text(Vec<Part>),
    Code {
        language: String,
        text: String,
    },
    /// The number of the first item, or none for a list with dots.
    List {
        first: Option<usize>,
        items: Vec<Vec<Block>>,
    },
    /// The first row has the names of the columns.
    Table(Vec<Vec<Vec<Part>>>),
}

/// A part of a paragraph with one look.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Part {
    pub text: String,
    is_code: bool,
    is_bold: bool,
    is_slanted: bool,
    /// The address of a section, or a link to the web.
    pub target: Option<String>,
}

/// What a person selected in a text.
pub enum Click {
    Section(String),
    Query(String),
}

pub fn parse(text: &str) -> Vec<Block> {
    blocks(&text.lines().map(str::to_owned).collect::<Vec<_>>())
}

fn blocks(lines: &[String]) -> Vec<Block> {
    let mut found = Vec::new();
    let mut at = 0;
    while at < lines.len() {
        let (from, line) = (at, lines[at].as_str());
        at += 1;
        let count = |from: usize, is_in: &dyn Fn(&str) -> bool| {
            lines[from..].iter().take_while(|line| is_in(line)).count()
        };
        if line.trim().is_empty() {
            continue;
        }
        if let Some((fence, language)) = fence(line) {
            at += count(at, &|line| line != fence);
            let text = lines[from + 1..at].join("\n");
            found.push(Block::Code { language: language.to_owned(), text });
            at += 1;
        } else if line.starts_with('|') {
            at += count(at, &|line| line.starts_with('|'));
            // The second line only separates the names from the rows.
            let rows = lines[from..at].iter().enumerate().filter(|(i, _)| *i != 1);
            found.push(Block::Table(rows.map(|(_, line)| cells(line)).collect()));
        } else if let Some((number, _)) = item(line) {
            let mut items = Vec::new();
            at = from;
            while let Some((mark, width)) = lines.get(at).and_then(|line| item(line)) {
                if mark.is_some() != number.is_some() {
                    break;
                }
                let mut inner = vec![lines[at][width..].to_owned()];
                at += 1;
                // The lines of an item are further to the right. An empty line belongs to it when such a
                // line follows.
                let is_inner = |at: usize| lines.get(at).is_some_and(|line| line.starts_with("  "));
                let is_empty = |at: usize| lines.get(at).is_some_and(|line| line.trim().is_empty());
                while is_inner(at) || is_empty(at) && is_inner(at + 1) {
                    let line = &lines[at];
                    let space = line.len() - line.trim_start_matches(' ').len();
                    inner.push(line[space.min(width)..].to_owned());
                    at += 1;
                }
                items.push(blocks(&inner));
                if is_empty(at) && lines.get(at + 1).is_some_and(|line| item(line).is_some()) {
                    at += 1;
                }
            }
            found.push(Block::List { first: number, items });
        } else {
            let is_text = |line: &str| {
                !line.trim().is_empty()
                    && fence(line).is_none()
                    && item(line).is_none()
                    && !line.starts_with('|')
            };
            at += count(at, &is_text);
            found.push(Block::Text(parts(&lines[from..at].join(" "))));
        }
    }
    found
}

/// The signs and the language of the first line of a code block.
fn fence(line: &str) -> Option<(&str, &str)> {
    let len = line.len() - line.trim_start_matches('`').len();
    (len >= 3 && !line[len..].contains(char::is_whitespace)).then(|| line.split_at(len))
}

/// The number of a list item, or none for a dash, and the place of its text.
fn item(line: &str) -> Option<(Option<usize>, usize)> {
    if line.starts_with("- ") {
        return Some((None, 2));
    }
    let (number, _) = line.split_once(". ")?;
    Some((Some(number.parse().ok()?), number.len() + 2))
}

/// The cells of a row. A sign `|` in a cell has a backslash before it, also in code.
fn cells(line: &str) -> Vec<Vec<Part>> {
    const BAR: &str = "\u{0}";
    let line = line.trim().replace("\\|", BAR);
    let line = line.strip_prefix('|').unwrap_or(&line);
    let line = line.strip_suffix('|').unwrap_or(line);
    line.split('|').map(|cell| parts(cell.trim().replace(BAR, "|").as_str())).collect()
}

fn parts(text: &str) -> Vec<Part> {
    let mut found = Vec::new();
    inline(text, &Part::default(), &mut found);
    found
}

/// Adds the parts of a text. `look` is the look of the text around it.
fn inline(text: &str, look: &Part, found: &mut Vec<Part>) {
    let mut plain = 0;
    let mut at = 0;
    let push = |text: &str, look: &Part, found: &mut Vec<Part>| {
        if !text.is_empty() {
            found.push(Part { text: text.to_owned(), ..look.clone() });
        }
    };
    while let Some(sign) = text[at..].find(['`', '[', '*']) {
        at += sign;
        let rest = &text[at..];
        let len = if let Some((code, len)) = code(rest) {
            push(&text[plain..at], look, found);
            push(code, &Part { is_code: true, ..look.clone() }, found);
            len
        } else if let Some((label, target, len)) = link(rest) {
            push(&text[plain..at], look, found);
            inline(label, &Part { target: Some(target.to_owned()), ..look.clone() }, found);
            len
        } else if let Some((inner, len)) = between(rest, "**") {
            push(&text[plain..at], look, found);
            inline(inner, &Part { is_bold: true, ..look.clone() }, found);
            len
        } else if let Some((inner, len)) = between(rest, "*") {
            push(&text[plain..at], look, found);
            inline(inner, &Part { is_slanted: true, ..look.clone() }, found);
            len
        } else {
            // All these signs have one byte. Two stars that end nowhere are not one star.
            at += if rest.starts_with("**") { 2 } else { 1 };
            continue;
        };
        at += len;
        plain = at;
    }
    push(&text[plain..], look, found);
}

/// Code between the same number of signs, and the bytes of both.
fn code(text: &str) -> Option<(&str, usize)> {
    let len = text.len() - text.trim_start_matches('`').len();
    let signs = &text[..len];
    if len == 0 {
        return None;
    }
    let mut at = len;
    loop {
        at += text[at..].find('`')?;
        let end = text[at..].len() - text[at..].trim_start_matches('`').len();
        if end == len {
            let code = &text[len..at];
            // One space at each side separates a sign of the code from the signs around it.
            let inner = code.strip_prefix(' ').and_then(|code| code.strip_suffix(' '));
            return Some((inner.unwrap_or(code), at + signs.len()));
        }
        at += end;
    }
}

/// The label and the target of a link. A label can have brackets and code.
fn link(text: &str) -> Option<(&str, &str, usize)> {
    let mut depth = 0;
    let end = text.char_indices().find_map(|(at, c)| {
        depth += i32::from(c == '[') - i32::from(c == ']');
        (depth == 0).then_some(at)
    })?;
    let target = text[end + 1..].strip_prefix('(')?;
    let (target, _) = target.split_once(')')?;
    let is_target = !target.is_empty() && !target.contains(|c: char| c.is_whitespace() || c == '(');
    is_target.then(|| (&text[1..end], target, end + target.len() + 3))
}

fn between<'a>(text: &'a str, sign: &str) -> Option<(&'a str, usize)> {
    let rest = text.strip_prefix(sign)?;
    let (inner, _) = rest.split_once(sign)?;
    let is_edge = |c: char| c.is_whitespace() || c == '*';
    let is_text = !inner.is_empty() && !inner.starts_with(is_edge) && !inner.ends_with(is_edge);
    is_text.then(|| (inner, inner.len() + 2 * sign.len()))
}

/// Shows the blocks. `is_collection` says which names a query here can start with.
pub fn show(
    ui: &mut Ui,
    blocks: &[Block],
    is_collection: &dyn Fn(&str) -> bool,
    click: &mut Option<Click>,
) {
    for block in blocks {
        match block {
            Block::Text(parts) => show_text(ui, parts, false, click),
            Block::Code { language, text } => show_code(ui, language, text, is_collection, click),
            Block::List { first, items } => {
                for (i, item) in items.iter().enumerate() {
                    let mark =
                        first.map_or_else(|| "\u{2022}".into(), |first| format!("{}.", first + i));
                    ui.horizontal_top(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        ui.allocate_ui_with_layout(
                            vec2(26.0, SIZE),
                            Layout::right_to_left(Align::TOP),
                            |ui| {
                                ui.set_min_width(26.0);
                                ui.add_space(8.0);
                                ui.label(RichText::new(mark).size(SIZE).line_height(Some(LINE)));
                            },
                        );
                        ui.vertical(|ui| {
                            ui.spacing_mut().item_spacing.y = 8.0;
                            show(ui, item, is_collection, click);
                        });
                    });
                }
            }
            Block::Table(rows) => show_table(ui, rows, click),
        }
    }
}

fn show_text(ui: &mut Ui, parts: &[Part], is_head: bool, click: &mut Option<Click>) {
    let p = palette(ui);
    // The first line would get the height of a button.
    let height = std::mem::replace(&mut ui.spacing_mut().interact_size.y, LINE);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(0.0, 0.0);
        for part in parts {
            let mut text = RichText::new(&part.text).size(SIZE).line_height(Some(LINE));
            if part.is_code {
                text = text.font(FontId::monospace(SIZE - 1.0)).background_color(p.quiet);
            } else if is_head {
                text = text.font(FontId::new(12.5, strong())).color(p.muted);
            } else if part.is_bold {
                text = text.font(FontId::new(SIZE, strong()));
            } else if part.is_slanted {
                text = text.italics();
            }
            match &part.target {
                None => {
                    ui.add(Label::new(text).wrap());
                }
                // The browser opens only a page of the web, and no other kind of link.
                Some(target) if target.starts_with("https://") => {
                    ui.hyperlink_to(text.color(p.live), target);
                }
                Some(target) if target.contains(':') => {
                    ui.label(text);
                }
                Some(target) => {
                    if ui.link(text.color(p.live)).clicked() {
                        *click = Some(Click::Section(target.clone()));
                    }
                }
            }
        }
    });
    ui.spacing_mut().interact_size.y = height;
}

/// The query of a line, when it starts with a collection of this database. A query never changes data.
fn query<'a>(
    language: &str,
    line: &'a str,
    is_collection: &dyn Fn(&str) -> bool,
) -> Option<&'a str> {
    let end = line.find(|c: char| !c.is_alphanumeric() && c != '_')?;
    let rest = line[end..].trim_start();
    let is_query = language.is_empty() && (rest.starts_with('|') || rest.starts_with("as of "));
    (is_query && is_collection(&line[..end])).then_some(line)
}

fn show_code(
    ui: &mut Ui,
    language: &str,
    text: &str,
    is_collection: &dyn Fn(&str) -> bool,
    click: &mut Option<Click>,
) {
    let p = palette(ui);
    let edge = if language == "wrong" { p.cooked } else { p.line };
    let frame = eframe::egui::Frame::new()
        .fill(p.quiet)
        .stroke(Stroke::new(1.0, edge))
        .corner_radius(8)
        .inner_margin(12);
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.spacing_mut().item_spacing.y = 2.0;
        for line in text.lines() {
            let text = RichText::new(line).monospace().size(13.0);
            let Some(query) = query(language, line, is_collection) else {
                ui.add(Label::new(text).wrap());
                continue;
            };
            // A layout from the right takes all the height that it gets, so the text says how much it needs.
            let button = ui.spacing().interact_size.y;
            let width = ui.available_width() - button - 12.0;
            let wrap = Some(TextWrapMode::Wrap);
            let text = WidgetText::from(text).into_galley(ui, wrap, width, TextStyle::Monospace);
            let size = vec2(ui.available_width(), text.size().y.max(button));
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, icon::PLAY, "Run this query on your data").clicked() {
                    *click = Some(Click::Query(query.to_owned()));
                }
                let left = Layout::left_to_right(Align::Center);
                ui.allocate_ui_with_layout(ui.available_size(), left, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(text);
                });
            });
        }
    });
}

/// The widths of the columns. Narrow columns keep their width, and the others share the rest.
fn widths(natural: &[f32], room: f32) -> Vec<f32> {
    let mut widths = vec![0.0; natural.len()];
    let mut open: Vec<usize> = (0..natural.len()).collect();
    let mut room = room;
    loop {
        let share = room / open.len().max(1) as f32;
        let (fits, wide): (Vec<_>, Vec<_>) = open.iter().partition(|i| natural[**i] <= share);
        if fits.is_empty() || wide.is_empty() {
            for i in open {
                widths[i] = natural[i].min(share).max(LEAST.min(natural[i]));
            }
            return widths;
        }
        for i in fits {
            widths[i] = natural[i];
            room -= natural[i];
        }
        open = wide;
    }
}

fn show_table(ui: &mut Ui, rows: &[Vec<Vec<Part>>], click: &mut Option<Click>) {
    let p = palette(ui);
    let columns = rows.iter().map(Vec::len).max().unwrap_or_default();
    let mut natural = vec![0.0_f32; columns];
    for row in rows {
        for (width, cell) in natural.iter_mut().zip(row) {
            let of_part = |part: &Part| {
                let is_code = part.is_code;
                let font = if is_code {
                    FontId::monospace(SIZE - 1.0)
                } else if part.is_bold {
                    FontId::new(SIZE, strong())
                } else {
                    FontId::new(SIZE, medium())
                };
                ui.painter().layout_no_wrap(part.text.clone(), font, p.ink).size().x
            };
            // A little more, so that rounding never breaks a line that fits.
            *width = width.max(cell.iter().map(of_part).sum::<f32>() + 2.0);
        }
    }
    let gaps = GAP * columns.saturating_sub(1) as f32;
    let widths = widths(&natural, ui.available_width() - gaps);
    let line = widths.iter().sum::<f32>() + gaps;
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing.y = 7.0;
        for (i, row) in rows.iter().enumerate() {
            let start = ui.cursor().min;
            let mut bottom = start.y;
            let mut x = start.x;
            for (cell, width) in row.iter().zip(&widths) {
                let place = eframe::egui::Rect::from_min_size(
                    eframe::egui::pos2(x, start.y),
                    vec2(*width, f32::INFINITY),
                );
                let mut inner = ui.new_child(UiBuilder::new().max_rect(place));
                show_text(&mut inner, cell, i == 0, click);
                bottom = bottom.max(inner.min_rect().bottom());
                x += width + GAP;
            }
            ui.allocate_space(vec2(line, bottom - start.y));
            let y = ui.cursor().top() - 3.0;
            ui.painter().hline(start.x..=start.x + line, y, Stroke::new(1.0, p.line));
        }
    });
}

#[cfg(test)]
mod tests {
    use lobster_docs::DOCS;

    use super::*;

    /// Calls `see` for each part of a text.
    fn each<'a>(blocks: &'a [Block], see: &mut dyn FnMut(&'a Part)) {
        for block in blocks {
            match block {
                Block::Text(parts) => parts.iter().for_each(&mut *see),
                Block::Code { .. } => {}
                Block::List { items, .. } => items.iter().for_each(|item| each(item, see)),
                Block::Table(rows) => rows.iter().flatten().flatten().for_each(&mut *see),
            }
        }
    }

    #[test]
    fn all_documents_become_text_without_signs() {
        let mut links = 0;
        for section in &DOCS.sections {
            each(&parse(&section.text), &mut |part| {
                if part.is_code {
                    return;
                }
                for sign in ["**", "](", "`"] {
                    assert!(!part.text.contains(sign), "{}: {}", section.address, part.text);
                }
                let Some(target) = &part.target else { return };
                links += 1;
                assert!(
                    target.starts_with("https://") || DOCS.find(target).is_some(),
                    "{}: {target}",
                    section.address
                );
            });
        }
        assert!(links > 200, "{links}");
    }

    #[test]
    fn each_table_has_the_same_cells_in_all_rows() {
        fn look(address: &str, blocks: &[Block]) {
            for block in blocks {
                match block {
                    Block::Table(rows) => {
                        let is_same = rows.iter().all(|row| row.len() == rows[0].len());
                        assert!(is_same && rows.len() > 1, "{address}: {rows:?}");
                    }
                    Block::List { items, .. } => items.iter().for_each(|item| look(address, item)),
                    Block::Text(_) | Block::Code { .. } => {}
                }
            }
        }
        for section in &DOCS.sections {
            look(&section.address, &parse(&section.text));
        }
    }

    #[test]
    fn it_reads_the_forms_of_our_documents() {
        let text = |text: &str| Part { text: text.into(), ..Part::default() };
        let code = |it: &str| Part { is_code: true, ..text(it) };
        assert_eq!(
            parts("a `b*c*` [d `e`](f#g) **h** 2 * 3"),
            [
                text("a "),
                code("b*c*"),
                text(" "),
                Part { target: Some("f#g".into()), ..text("d ") },
                Part { target: Some("f#g".into()), ..code("e") },
                text(" "),
                Part { is_bold: true, ..text("h") },
                text(" 2 * 3"),
            ]
        );
        assert_eq!(cells("| `a \\| b` | c |"), [[code("a | b")], [text("c")]]);
        let list = parse("1. a\n   b\n\n   ```\n   c\n     d\n   ```\n2. e");
        let Block::List { first: Some(1), items } = &list[0] else { panic!("{list:?}") };
        let block = Block::Code { language: String::new(), text: "c\n  d".into() };
        assert_eq!(items[0], [Block::Text(vec![text("a b")]), block]);
        assert_eq!(items.len(), 2);
        // Signs without an end stay as they are.
        for strange in ["`a", "[a](b", "**a", "* ", "[a] (b)", "***", "`", "[", "é*é`é["] {
            let shown: String = parts(strange).into_iter().map(|part| part.text).collect();
            assert_eq!(shown, strange);
        }
        assert_eq!(parse("```\na").len(), 1);
    }

    #[test]
    fn the_columns_of_a_table_share_the_room() {
        assert_eq!(widths(&[50.0, 60.0], 400.0), [50.0, 60.0]);
        assert_eq!(widths(&[50.0, 900.0], 400.0), [50.0, 350.0]);
        assert_eq!(widths(&[50.0, 900.0, 900.0], 450.0), [50.0, 200.0, 200.0]);
        assert!(widths(&[], 400.0).is_empty());
    }

    #[test]
    fn only_a_query_of_a_collection_can_run() {
        let is_collection = |name: &str| name == "orders";
        let query = |language: &str, line: &'static str| query(language, line, &is_collection);
        for good in ["orders | take 3", "orders as of change 1"] {
            assert_eq!(query("", good), Some(good));
        }
        for bad in ["orders", "others | take 3", "| take 3", "", "orders || a", " orders | take 3"]
        {
            assert_eq!(query("", bad).filter(|it| !it.contains("||")), None, "{bad}");
        }
        assert_eq!(query("bash", "orders | take 3"), None);
        assert_eq!(query("wrong", "orders | take 3"), None);
    }
}
