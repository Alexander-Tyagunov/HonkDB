//! The template of a type: how a block becomes HTML, as data.
//!
//! A template is a list of nodes:
//!
//! | Node | What it makes |
//! |---|---|
//! | `"text"` | this text |
//! | `{"value": "title"}` | the value of a setting; `link.url` is one in a group |
//! | `{"tag": "h2", "class": "big", "attributes": {}, "style": {}, "anchor": true, "children": []}` | an element |
//! | `{"if": "title", "is": "x", "then": [], "else": []}` | one of two lists of nodes |
//! | `{"each": "links", "children": []}` | the nodes for each item of a list; `item.url` is a value of the item |
//! | `{"each_block": "tabs", "children": []}` | the nodes for each block in a slot; `item.title` is its value |
//! | `{"slot": "main"}` | the blocks in a slot |
//! | `{"document": "footer"}` | another document, from a document setting |
//!
//! The names of elements and attributes are fixed here, and all values are escaped. So a value can
//! never make an element, an attribute or a script.
//!
//! **The work is limited.** The rules of this module make sure of three things: a slot is written at
//! most one time, `each` inside another `each` goes only over a list of the current item, and
//! `each_block` is not inside an `each`. Each node then has one innermost loop, and it is visited at
//! most one time for each item (or block) of this loop, because an item has only one item around it.
//! With T nodes in the template, a block costs at most `T * (1 + items + children)` visits, where
//! `items` counts the items of all levels. T is at most [`MAX_NODES`], so this can still be large, and
//! a page has its own limit, see [`crate::cost`].

use std::collections::HashMap;

use honk_core::{InputError, cut};
use serde_json::{Map, Value as Json};

use crate::atoms;
use crate::definition::{Definition, Kind, MAX_LISTS, Setting, check_name, find, wrong};

/// The most nodes of a template. Each attribute and each part of its value is one too.
pub const MAX_NODES: usize = 2000;
const MAX_LEVELS: usize = 32;

/// The permitted elements. The parser of a browser reads the content of all of them as normal HTML.
/// Elements such as `script`, `style`, `title`, `textarea`, `noscript`, `svg` and `template` have other
/// rules, so they are not here.
const TAGS: [&str; 68] = [
    "a",
    "abbr",
    "address",
    "article",
    "aside",
    "b",
    "blockquote",
    "br",
    "button",
    "caption",
    "cite",
    "code",
    "dd",
    "del",
    "details",
    "dfn",
    "div",
    "dl",
    "dt",
    "em",
    "figcaption",
    "figure",
    "footer",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "header",
    "hgroup",
    "hr",
    "i",
    "img",
    "ins",
    "kbd",
    "li",
    "main",
    "mark",
    "menu",
    "nav",
    "ol",
    "p",
    "pre",
    "q",
    "s",
    "samp",
    "search",
    "section",
    "small",
    "span",
    "strong",
    "sub",
    "summary",
    "sup",
    "table",
    "tbody",
    "td",
    "tfoot",
    "th",
    "thead",
    "time",
    "tr",
    "u",
    "ul",
    "var",
    "wbr",
    "bdi",
];
/// The elements without content.
pub(crate) const EMPTY_TAGS: [&str; 4] = ["br", "hr", "img", "wbr"];
/// Attributes whose value is fixed in the template, with the elements that have them.
const FIXED: [(&str, &[&str]); 11] = [
    ("role", &[]),
    ("lang", &[]),
    ("dir", &[]),
    ("tabindex", &[]),
    ("hidden", &[]),
    ("loading", &["img"]),
    ("decoding", &["img"]),
    ("scope", &["th"]),
    ("colspan", &["td", "th"]),
    ("rowspan", &["td", "th"]),
    ("open", &["details"]),
];

/// A checked template.
#[derive(Clone, Debug)]
pub struct Template {
    pub(crate) nodes: Vec<Node>,
    /// The number of nodes, T in the limit for the work.
    pub(crate) size: usize,
}

#[derive(Clone, Debug)]
pub(crate) enum Node {
    Text(String),
    Value(Name),
    Element(Element),
    If { name: Name, is: Option<Json>, then: Vec<Self>, otherwise: Vec<Self> },
    Each { name: Name, children: Vec<Self> },
    EachBlock { slot: String, children: Vec<Self> },
    Slot(String),
    Document(Name),
}

#[derive(Clone, Debug)]
pub(crate) struct Element {
    pub tag: &'static str,
    /// It gets `id="b12"`, from the id of the block.
    pub anchor: bool,
    pub attributes: Vec<(String, Attribute)>,
    /// The names of CSS variables, and their values.
    pub style: Vec<(String, Name)>,
    pub children: Vec<Node>,
    /// The attributes, their parts and the variables: the share of T without the node itself.
    pub steps: usize,
}

#[derive(Clone, Debug)]
pub(crate) enum Attribute {
    /// Texts and values, one after the other.
    Parts(Vec<Part>),
    /// An address, from a url, a document or a file setting.
    Link(Name),
    /// The address and the size of a picture, from a media setting.
    Picture(Name),
}

#[derive(Clone, Debug)]
pub(crate) enum Part {
    Text(String),
    Value(Name),
}

/// The name of a setting: of the block, or of the current item with `item.` before it. A setting in a
/// group has the names of the groups around it first, as in `link.url`.
#[derive(Clone, Debug)]
pub(crate) struct Name {
    pub of_item: bool,
    pub groups: Vec<String>,
    pub name: String,
}

impl Name {
    fn new(of_item: bool, text: &str) -> Self {
        let mut groups: Vec<String> = text.split('.').map(str::to_owned).collect();
        let name = groups.pop().unwrap_or_default();
        Self { of_item, groups, name }
    }

    /// The setting of a block with this name.
    pub(crate) fn of_block(name: &str) -> Self {
        Self { of_item: false, groups: Vec::new(), name: name.to_owned() }
    }
}

/// What `item.` means at a place of the template.
#[derive(Clone, Copy)]
enum Item<'a> {
    None,
    /// An item of a list with these settings.
    Of(&'a [Setting]),
    /// A block of any type. Its settings are only known when the page is made.
    Block,
}

struct Reader<'a> {
    definition: &'a Definition,
    count: usize,
}

const MARKUP: [Kind; 8] = [
    Kind::Text,
    Kind::Rich,
    Kind::Number,
    Kind::Choice,
    Kind::Date,
    Kind::Url,
    Kind::Color,
    Kind::Length,
];
const PLAIN: [Kind; 5] = [Kind::Text, Kind::Number, Kind::Choice, Kind::Date, Kind::Url];

impl Template {
    /// Reads and checks a template for a type with this definition.
    pub(crate) fn new(json: &Json, definition: &Definition) -> Result<Self, InputError> {
        let mut reader = Reader { definition, count: 0 };
        let context = |error: InputError| error.context("template");
        let nodes = reader.nodes(json, Item::None, 0).map_err(context)?;
        for (slot, uses) in slots(&nodes) {
            if uses > 1 {
                let error = format!("the slot '{slot}' is there more than once");
                return Err(context(wrong(error).hint("each block must be on the page one time")));
            }
        }
        Ok(Self { nodes, size: reader.count })
    }

    /// The number of nodes.
    pub fn size(&self) -> usize {
        self.size
    }
}

/// How often a page can write each slot. Only one side of an `if` counts.
fn slots(nodes: &[Node]) -> HashMap<&str, usize> {
    let mut all: HashMap<&str, usize> = HashMap::new();
    for node in nodes {
        let inner = match node {
            Node::Slot(slot) => HashMap::from([(slot.as_str(), 1)]),
            Node::Element(element) => slots(&element.children),
            Node::If { then, otherwise, .. } => {
                let mut most = slots(then);
                for (slot, uses) in slots(otherwise) {
                    let most = most.entry(slot).or_default();
                    *most = uses.max(*most);
                }
                most
            }
            // A slot cannot be inside these.
            Node::Each { .. } | Node::EachBlock { .. } => continue,
            Node::Text(_) | Node::Value(_) | Node::Document(_) => continue,
        };
        for (slot, uses) in inner {
            *all.entry(slot).or_default() += uses;
        }
    }
    all
}

/// The parts of a node as JSON, with a check that no other part is there.
struct Parts<'a>(&'a Map<String, Json>);

impl<'a> Parts<'a> {
    fn new(object: &'a Map<String, Json>, known: &[&str]) -> Result<Self, InputError> {
        match object.keys().find(|name| !known.contains(&name.as_str())) {
            Some(name) => Err(InputError::unknown("part of a node", name, known.iter().copied())),
            None => Ok(Self(object)),
        }
    }

    fn text(&self, name: &str) -> Result<&'a str, InputError> {
        let text = self.0.get(name).and_then(Json::as_str);
        text.ok_or_else(|| wrong(format!("'{name}' must be a text")))
    }
}

impl<'a> Reader<'a> {
    fn add(&mut self) -> Result<(), InputError> {
        self.count += 1;
        if self.count > MAX_NODES {
            return Err(wrong(format!("it has more than {MAX_NODES} nodes")));
        }
        Ok(())
    }

    fn nodes(
        &mut self,
        json: &Json,
        item: Item<'a>,
        level: usize,
    ) -> Result<Vec<Node>, InputError> {
        if level > MAX_LEVELS {
            return Err(wrong(format!("it has more than {MAX_LEVELS} levels")));
        }
        let Some(nodes) = json.as_array() else {
            return Err(
                wrong("the nodes must be a list").hint(r#"write it as [{"value": "title"}]"#)
            );
        };
        nodes.iter().map(|node| self.node(node, item, level)).collect()
    }

    /// The nodes in a part that can be left out.
    fn inner(
        &mut self,
        object: &Map<String, Json>,
        part: &str,
        item: Item<'a>,
        level: usize,
    ) -> Result<Vec<Node>, InputError> {
        object.get(part).map_or(Ok(Vec::new()), |json| self.nodes(json, item, level + 1))
    }

    fn node(&mut self, json: &Json, item: Item<'a>, level: usize) -> Result<Node, InputError> {
        self.add()?;
        if let Some(text) = json.as_str() {
            return Ok(Node::Text(text.to_owned()));
        }
        const KINDS: [&str; 7] = ["value", "tag", "if", "each", "each_block", "slot", "document"];
        let object = json.as_object();
        let found = object.and_then(|o| KINDS.into_iter().find(|kind| o.contains_key(*kind)));
        let (Some(object), Some(kind)) = (object, found) else {
            let error = format!("{} is not a node", cut(&json.to_string()));
            return Err(wrong(error).hint(format!(
                "a node is a text, or an object with one of: {}",
                KINDS.join(", ")
            )));
        };
        match kind {
            "value" => {
                let name = Parts::new(object, &["value"])?.text("value")?;
                Ok(Node::Value(self.name(name, item, &MARKUP)?.0))
            }
            "tag" => self.element(object, item, level).map(Node::Element),
            "if" => {
                let parts = Parts::new(object, &["if", "is", "then", "else"])?;
                let (name, _) = self.name(parts.text("if")?, item, &[])?;
                let then = self.inner(object, "then", item, level)?;
                let otherwise = self.inner(object, "else", item, level)?;
                Ok(Node::If { name, is: object.get("is").cloned(), then, otherwise })
            }
            "each" => {
                let name = Parts::new(object, &["each", "children"])?.text("each")?;
                let (name, setting) = self.name(name, item, &[Kind::List])?;
                let is_allowed = match item {
                    Item::None => true,
                    Item::Of(_) => name.of_item,
                    Item::Block => false,
                };
                let Some(list) = setting.filter(|_| is_allowed) else {
                    let hint = "inside another each, use a list of the item, as in item.links";
                    return Err(wrong("this each could make a page very large").hint(hint));
                };
                let children = self.inner(object, "children", Item::Of(&list.items), level)?;
                Ok(Node::Each { name, children })
            }
            "each_block" => {
                let slot = Parts::new(object, &["each_block", "children"])?.text("each_block")?;
                self.outside(item, "each_block")?;
                let slot = self.slot(slot)?;
                Ok(Node::EachBlock {
                    slot,
                    children: self.inner(object, "children", Item::Block, level)?,
                })
            }
            "slot" => {
                let slot = Parts::new(object, &["slot"])?.text("slot")?;
                self.outside(item, "slot")?;
                self.slot(slot).map(Node::Slot)
            }
            _ => {
                let name = Parts::new(object, &["document"])?.text("document")?;
                if matches!(item, Item::Block) {
                    return Err(wrong("a document cannot be inside an each_block"));
                }
                Ok(Node::Document(self.name(name, item, &[Kind::Document])?.0))
            }
        }
    }

    fn outside(&self, item: Item<'a>, what: &str) -> Result<(), InputError> {
        match item {
            Item::None => Ok(()),
            _ => Err(wrong(format!("a {what} cannot be inside an each"))),
        }
    }

    fn slot(&self, name: &str) -> Result<String, InputError> {
        let slots = || self.definition.slots.iter().map(|slot| slot.name.as_str());
        if slots().any(|slot| slot == name) {
            return Ok(name.to_owned());
        }
        Err(InputError::unknown("slot", name, slots()))
    }

    /// Reads the name of a setting that has one of these kinds. An empty list permits all of them. The
    /// setting is `None` when only the page knows it.
    fn name(
        &mut self,
        text: &str,
        item: Item<'a>,
        kinds: &[Kind],
    ) -> Result<(Name, Option<&'a Setting>), InputError> {
        let of_item = text.strip_prefix("item.");
        let name = Name::new(of_item.is_some(), of_item.unwrap_or(text));
        let settings = match (of_item, item) {
            (None, _) => self.definition.settings.as_slice(),
            (Some(_), Item::Of(settings)) => settings,
            (Some(_), Item::Block) => {
                if name.groups.len() > MAX_LISTS {
                    return Err(wrong(format!("'{}' has too many parts", cut(text))));
                }
                name.groups.iter().try_for_each(|name| check_name("setting", name))?;
                check_name("setting", &name.name)?;
                return Ok((name, None));
            }
            (Some(_), Item::None) => {
                return Err(wrong(format!("'{}' is outside an each", cut(text))));
            }
        };
        let shown = |setting: &'a Setting| {
            if setting.private {
                let error = format!("'{}' is private, so no page can show it", cut(text));
                return Err(wrong(error));
            }
            Ok(setting)
        };
        let mut settings = settings;
        for group in &name.groups {
            let setting = shown(find(settings, group)?)?;
            if setting.kind != Kind::Group {
                let error = format!("'{group}' is a {} setting, and no group", setting.kind.name());
                return Err(wrong(error).hint("only a group has settings with a dot before them"));
            }
            settings = &setting.items;
        }
        let setting = shown(find(settings, &name.name)?)?;
        if setting.kind == Kind::Data {
            let error = format!("'{}' is data, which a template cannot use", cut(text));
            return Err(wrong(error).hint("the code of the website can read it from the JSON"));
        }
        if !kinds.is_empty() && !kinds.contains(&setting.kind) {
            let kinds: Vec<_> = kinds.iter().map(|kind| kind.name()).collect();
            let error = format!("'{}' is a {} setting", cut(text), setting.kind.name());
            return Err(wrong(error).hint(format!("this place needs: {}", kinds.join(", "))));
        }
        Ok((name, Some(setting)))
    }

    fn element(
        &mut self,
        object: &Map<String, Json>,
        item: Item<'a>,
        level: usize,
    ) -> Result<Element, InputError> {
        let before = self.count;
        const PARTS: [&str; 6] = ["tag", "class", "attributes", "style", "anchor", "children"];
        let parts = Parts::new(object, &PARTS)?;
        let name = parts.text("tag")?;
        let Some(tag) = TAGS.into_iter().find(|tag| *tag == name) else {
            return Err(InputError::unknown("element", name, TAGS));
        };
        let context = |error: InputError| error.context(format_args!("<{tag}>"));
        let mut attributes = Vec::new();
        if let Some(class) = object.get("class") {
            // Only a choice, so a value cannot take the look of another part of the website.
            let kinds = [Kind::Choice, Kind::Number];
            let class = self.parts(class, item, &kinds).map_err(context)?;
            attributes.push(("class".to_owned(), class));
        }
        let own = object.get("attributes").map(|json| {
            json.as_object().ok_or_else(|| context(wrong("attributes must be an object")))
        });
        for (name, value) in own.transpose()?.into_iter().flatten() {
            let attribute = self.attribute(tag, name, value, item);
            let place = |error: InputError| {
                context(error.context(format_args!("attribute '{}'", cut(name))))
            };
            attributes.push((name.clone(), attribute.map_err(place)?));
        }
        let mut style = Vec::new();
        let own = object
            .get("style")
            .map(|json| json.as_object().ok_or_else(|| context(wrong("style must be an object"))));
        for (name, value) in own.transpose()?.into_iter().flatten() {
            self.add()?;
            let is_good = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-';
            let is_name = name.strip_prefix("--").is_some_and(|name| {
                name.starts_with(|c: char| c.is_ascii_lowercase()) && name.bytes().all(is_good)
            });
            let Some(setting) = value.as_str().filter(|_| is_name) else {
                let hint = r#"write it as {"--gap": "gap"}, and use var(--gap) in the style file"#;
                return Err(context(wrong("a style sets variables from settings").hint(hint)));
            };
            let kinds = [Kind::Color, Kind::Length, Kind::Number];
            style.push((name.clone(), self.name(setting, item, &kinds).map_err(context)?.0));
        }
        let anchor = match object.get("anchor") {
            None => false,
            Some(anchor) => {
                anchor.as_bool().ok_or_else(|| context(wrong("anchor is true or false")))?
            }
        };
        if anchor && !matches!(item, Item::None) {
            return Err(context(wrong("an anchor inside an each would be there more than once")));
        }
        let steps = self.count - before;
        let children = self.inner(object, "children", item, level)?;
        if EMPTY_TAGS.contains(&tag) && !children.is_empty() {
            return Err(wrong(format!("<{tag}> has no content")));
        }
        Ok(Element { tag, anchor, attributes, style, children, steps })
    }

    fn is_file(&mut self, name: &str, item: Item<'a>) -> bool {
        self.name(name, item, &[Kind::File]).is_ok()
    }

    fn attribute(
        &mut self,
        tag: &str,
        name: &str,
        value: &Json,
        item: Item<'a>,
    ) -> Result<Attribute, InputError> {
        self.add()?;
        let setting = value.as_object().map(|object| Parts::new(object, &["value"])?.text("value"));
        let setting = setting.transpose()?;
        let is_word = |start: &str| {
            let is_good = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-';
            name.strip_prefix(start).is_some_and(|name| {
                name.starts_with(|c: char| c.is_ascii_lowercase()) && name.bytes().all(is_good)
            })
        };
        let fixed = |text: &str| Attribute::Parts(vec![Part::Text(text.to_owned())]);
        match name {
            "href" if tag == "a" => match (setting, value.as_str().and_then(atoms::url)) {
                (Some(setting), _) => {
                    let kinds = [Kind::Url, Kind::Document, Kind::File];
                    Ok(Attribute::Link(self.name(setting, item, &kinds)?.0))
                }
                (None, Some(url)) => Ok(fixed(&url)),
                (None, None) => Err(wrong("this is not a valid address")),
            },
            "src" if tag == "img" => {
                let hint = r#"write it as {"value": "picture"}, or as a file of the site such as "/logo.png""#;
                match (setting, value.as_str().filter(|text| text.starts_with('/')).and_then(atoms::url)) {
                    (Some(setting), _) => {
                        Ok(Attribute::Picture(self.name(setting, item, &[Kind::Media])?.0))
                    }
                    (None, Some(url)) => Ok(fixed(&url)),
                    (None, None) => Err(wrong("a picture comes from this site").hint(hint)),
                }
            }
            "alt" if tag == "img" => self.parts(value, item, &PLAIN),
            "datetime" if matches!(tag, "time" | "del" | "ins") => {
                self.parts(value, item, &[Kind::Date])
            }
            "title" => self.parts(value, item, &PLAIN),
            // The address of a file, for a script of the website.
            _ if is_word("data-") && setting.is_some_and(|name| self.is_file(name, item)) => {
                let name = setting.unwrap_or_default();
                Ok(Attribute::Link(self.name(name, item, &[Kind::File])?.0))
            }
            _ if is_word("aria-") || is_word("data-") => self.parts(value, item, &PLAIN),
            _ => match FIXED.iter().find(|(known, _)| *known == name) {
                Some((_, tags)) if tags.is_empty() || tags.contains(&tag) => {
                    let text = value.as_str().ok_or_else(|| wrong("it must be a fixed text"))?;
                    Ok(fixed(text))
                }
                _ => Err(wrong(format!("<{tag}> cannot have it here")).hint(
                    "permitted: class, title, role, lang, dir, tabindex, hidden, aria-..., data-..., \
                     href for a, src and alt for img",
                )),
            },
        }
    }

    /// Reads a text, a value, or a list of both.
    fn parts(
        &mut self,
        json: &Json,
        item: Item<'a>,
        kinds: &[Kind],
    ) -> Result<Attribute, InputError> {
        let list = match json {
            Json::Array(list) => list.as_slice(),
            one => std::slice::from_ref(one),
        };
        let mut parts = Vec::with_capacity(list.len().min(MAX_NODES));
        for part in list {
            self.add()?;
            parts.push(match part {
                Json::String(text) => Part::Text(text.clone()),
                Json::Object(object) => {
                    let name = Parts::new(object, &["value"])?.text("value")?;
                    Part::Value(self.name(name, item, kinds)?.0)
                }
                _ => return Err(wrong(r#"use a text, or a value as in {"value": "title"}"#)),
            });
        }
        Ok(Attribute::Parts(parts))
    }
}
