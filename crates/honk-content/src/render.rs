//! Makes the HTML of a page from published documents.
//!
//! It uses its own stack, so a deep tree cannot use up the stack of the program. The limits for the
//! work are in [`crate::template`].

use std::collections::{BTreeMap, BTreeSet};
use std::slice;
use std::sync::Arc;

use honk_core::{InputError, Result, cut};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

use crate::atoms::{escape, url};
use crate::cost::{Cost, MAX_PAGE, MAX_VISITS, memory_of};
use crate::definition::{BlockType, Kind, Setting, wrong};
use crate::path::{MAX_PATH, MEDIA, address};
use crate::rich;
use crate::template::{Attribute, EMPTY_TAGS, Element, Name, Node, Part};
use crate::values::references;

/// Fails when nobody waits for the page any more, or when its time is over.
pub(crate) type Look<'a> = dyn Fn() -> Result<()> + 'a;
/// The steps between two looks at the clock.
const STEPS: usize = 4096;

/// A picture as a page uses it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Picture {
    /// The SHA-256 of the file, which is also its name on the site.
    pub sha256: String,
    /// The ending of the file, from its content.
    pub ending: String,
    /// The width in pixels.
    pub width: u32,
    /// The height in pixels.
    pub height: u32,
    /// The text for a person who cannot see it.
    pub alt: String,
}

impl Picture {
    /// The place of the file on the site.
    pub fn file(&self) -> String {
        format!("{MEDIA}/{}.{}", self.sha256, self.ending)
    }

    pub(crate) fn memory(&self) -> usize {
        300 + self.alt.len()
    }
}

/// A block of a published document. The first one is the document itself, and each parent is before
/// its children.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PublicBlock {
    /// The id of the block.
    pub id: u64,
    /// The name of its type.
    #[serde(rename = "type")]
    pub kind: String,
    /// The id of the block around it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<u64>,
    /// The slot of the parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
    /// The values, with the defaults.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub settings: Map<String, Json>,
}

/// A published document, ready for a page.
#[derive(Clone, Debug)]
pub struct Document {
    types: BTreeMap<String, Arc<BlockType>>,
    blocks: Vec<PublicBlock>,
    media: BTreeMap<u64, Picture>,
    /// For each block: its children in their order, as positions.
    children: Vec<Vec<usize>>,
}

impl Document {
    /// Puts the parts together. Each block needs its type, and a parent before it.
    pub fn new(
        types: BTreeMap<String, Arc<BlockType>>,
        blocks: Vec<PublicBlock>,
        media: BTreeMap<u64, Picture>,
    ) -> std::result::Result<Self, InputError> {
        let damaged = || wrong("a published document is damaged");
        let mut places = BTreeMap::new();
        let mut children = vec![Vec::new(); blocks.len()];
        for (i, block) in blocks.iter().enumerate() {
            if !types.contains_key(&block.kind) || block.parent.is_none() != (i == 0) {
                return Err(damaged());
            }
            if let Some(parent) = block.parent {
                let parent: usize = *places.get(&parent).ok_or_else(damaged)?;
                children[parent].push(i);
            }
            if places.insert(block.id, i).is_some() {
                return Err(damaged());
            }
        }
        if blocks.is_empty() {
            return Err(damaged());
        }
        Ok(Self { types, blocks, media, children })
    }

    /// The type of the document.
    pub fn root(&self) -> &BlockType {
        self.kind(0)
    }

    /// The blocks.
    pub fn blocks(&self) -> &[PublicBlock] {
        &self.blocks
    }

    /// The pictures, by the id in the values.
    pub fn media(&self) -> &BTreeMap<u64, Picture> {
        &self.media
    }

    /// The memory for its values and its pictures.
    pub(crate) fn values(&self) -> usize {
        let blocks = self.blocks.iter().map(|block| memory_of(&block.settings));
        blocks.sum::<usize>() + self.media.values().map(Picture::memory).sum::<usize>()
    }

    fn kind(&self, block: usize) -> &BlockType {
        // `new` made sure of the key.
        &self.types[&self.blocks[block].kind]
    }

    /// The page of this document alone, for its cost and for the documents that it shows. The path of
    /// another document can change later, so this counts the longest one for each link.
    pub(crate) fn alone(&self, look: &Look<'_>) -> Result<Page> {
        // The address of the site stands in the head two times.
        const MAX_ORIGIN: usize = 2 * 300;
        let paths = self.names().into_iter().map(|id| (id, "x".repeat(MAX_PATH))).collect();
        let site = Site { documents: &BTreeMap::new(), paths: &paths, origin: None };
        if self.root().definition.head.is_some() {
            let mut page = site.page_of(0, self, false, look)?;
            page.bytes += MAX_ORIGIN + 2 * MAX_PATH;
            return Ok(page);
        }
        site.write(self, String::new(), false, look)
    }

    /// All documents in the values.
    pub(crate) fn names(&self) -> BTreeSet<u64> {
        let mut names = BTreeSet::new();
        for (i, block) in self.blocks.iter().enumerate() {
            references(&self.kind(i).definition.settings, &block.settings, &mut |kind, id| {
                if kind == Kind::Document {
                    names.insert(id);
                }
            });
        }
        names
    }
}

/// The values of an item, with its settings.
type Item<'a> = (&'a [Setting], &'a Map<String, Json>);

#[derive(Clone, Copy)]
struct Scope<'a> {
    document: &'a Document,
    block: usize,
    item: Option<Item<'a>>,
}

impl<'a> Scope<'a> {
    /// The value of a setting that is not empty.
    fn find(&self, name: &Name) -> Option<(&'a Setting, &'a Json)> {
        let (mut settings, mut values) = if name.of_item {
            self.item?
        } else {
            let settings = &self.document.kind(self.block).definition.settings;
            (settings.as_slice(), &self.document.blocks[self.block].settings)
        };
        let find = |settings: &'a [Setting], name: &String| {
            settings.iter().find(|setting| setting.name == *name)
        };
        for group in &name.groups {
            let setting = find(settings, group).filter(|setting| setting.kind == Kind::Group)?;
            (settings, values) = (&setting.items, values.get(group)?.as_object()?);
        }
        Some((find(settings, &name.name)?, values.get(&name.name)?))
    }

    fn holds(&self, name: &Name, is: Option<&Json>) -> bool {
        let value = self.find(name).map(|(_, value)| value);
        match (is, value) {
            (Some(is), value) => value.unwrap_or(&Json::Null) == is,
            (None, None | Some(Json::Null | Json::Bool(false))) => false,
            (None, Some(Json::String(text))) => !text.is_empty(),
            (None, Some(Json::Array(list))) => !list.is_empty(),
            (None, Some(Json::Object(group))) => !group.is_empty(),
            (None, Some(_)) => true,
        }
    }

    /// The settings of a list, and its items.
    fn list(&self, name: &Name) -> (&'a [Setting], &'a [Json]) {
        match self.find(name) {
            Some((setting, Json::Array(list))) => (&setting.items, list),
            _ => (&[], &[]),
        }
    }

    fn in_slot(&self, slot: &'a str) -> impl DoubleEndedIterator<Item = usize> + use<'a> {
        let document = self.document;
        let children = document.children[self.block].iter().copied();
        children.filter(move |child| document.blocks[*child].slot.as_deref() == Some(slot))
    }
}

struct Frame<'a> {
    nodes: slice::Iter<'a, Node>,
    scope: Scope<'a>,
    /// The element that ends after the nodes.
    end: Option<&'static str>,
}

/// The documents that one page needs, and the paths of all documents of the version.
pub struct Site<'a> {
    /// The page, and all documents that it uses, by their id.
    pub documents: &'a BTreeMap<u64, Arc<Document>>,
    /// The path of each document of the version.
    pub paths: &'a BTreeMap<u64, String>,
    /// The address of the site, such as `https://example.com`. Other sites need it for the picture of a
    /// link.
    pub origin: Option<&'a str>,
}

/// The result of a page.
#[derive(Debug)]
pub struct Page {
    /// The complete page.
    pub html: String,
    /// The steps: nodes of templates, and items and blocks that it went through.
    pub visits: usize,
    /// The bytes of the HTML, or more when it depends on the paths of others.
    pub(crate) bytes: usize,
    /// The documents that it shows, each as often as it does.
    pub shows: Vec<u64>,
}

impl Site<'_> {
    /// Makes the page of a document with a head.
    pub fn page(&self, id: u64) -> Result<Page> {
        self.page_with(id, &|| Ok(()))
    }

    pub(crate) fn page_with(&self, id: u64, look: &Look<'_>) -> Result<Page> {
        self.page_of(id, self.document(id)?, true, look)
    }

    fn page_of(
        &self,
        id: u64,
        document: &Document,
        is_complete: bool,
        look: &Look<'_>,
    ) -> Result<Page> {
        let Some(head) = &document.root().definition.head else {
            return Err(wrong("a document without a head is no page").into());
        };
        let scope = Scope { document, block: 0, item: None };
        let text = |name: &String| {
            let name = Name::of_block(name);
            scope.find(&name).and_then(|(_, value)| value.as_str())
        };
        let mut out = String::from("<!doctype html>\n<html lang=\"");
        escape(&head.lang, &mut out);
        out.push_str(
            "\">\n<head>\n<meta charset=\"utf-8\">\n\
             <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>",
        );
        let title = text(&head.title).unwrap_or_default();
        // In a title, a browser reads `&lt;` as in a normal text, and no element can begin.
        escape(title, &mut out);
        out.push_str("</title>\n");
        let mut tag = |start: &str, value: &str, end: &str| {
            out.push_str(start);
            escape(value, &mut out);
            out.push_str(end);
        };
        tag("<meta property=\"og:title\" content=\"", title, "\">\n");
        if let Some(text) = head.description.as_ref().and_then(text) {
            tag("<meta name=\"description\" content=\"", text, "\">\n");
            tag("<meta property=\"og:description\" content=\"", text, "\">\n");
        }
        if let (Some(origin), Some(path)) = (self.origin, self.paths.get(&id)) {
            tag("<link rel=\"canonical\" href=\"", &format!("{origin}{}", address(path)), "\">\n");
            let picture = head.image.as_ref().and_then(|name| {
                let name = Name::of_block(name);
                document.media.get(&scope.find(&name)?.1.as_u64()?)
            });
            if let Some(picture) = picture {
                let file = format!("{origin}/{}", picture.file());
                tag("<meta property=\"og:image\" content=\"", &file, "\">\n");
            }
        }
        for file in &head.styles {
            tag("<link rel=\"stylesheet\" href=\"", file, "\">\n");
        }
        for file in &head.scripts {
            tag("<script src=\"", file, "\" defer></script>\n");
        }
        out.push_str("</head>\n<body>\n");
        let mut page = self.write(document, out, is_complete, look)?;
        page.html.push_str("\n</body>\n</html>\n");
        page.bytes = page.html.len();
        Ok(page)
    }

    /// Makes only the part of a document, without a head.
    pub fn part(&self, id: u64) -> Result<Page> {
        self.part_with(id, &|| Ok(()))
    }

    pub(crate) fn part_with(&self, id: u64, look: &Look<'_>) -> Result<Page> {
        self.write(self.document(id)?, String::new(), true, look)
    }

    fn document(&self, id: u64) -> std::result::Result<&Document, InputError> {
        let document = self.documents.get(&id).map(Arc::as_ref);
        document.ok_or_else(|| wrong(format!("document {id} is not in this version")))
    }

    /// Adds the HTML of the blocks to `html`. Without `is_complete`, it leaves out the other documents.
    ///
    /// All loops here count their steps, also the ones that write nothing. One step reads at most one
    /// value for each part of an attribute, and adds at most [`MAX_PAGE`] bytes and one value.
    fn write(
        &self,
        document: &Document,
        html: String,
        is_complete: bool,
        look: &Look<'_>,
    ) -> Result<Page> {
        let (mut page, mut next_look) = (Page { html, visits: 0, bytes: 0, shows: Vec::new() }, 0);
        let mut blocks = 0;
        let mut stack = Vec::new();
        let mut enter = |document, block, stack: &mut Vec<_>| -> Result<()> {
            blocks += 1;
            Cost { blocks, ..Cost::default() }.check()?;
            stack.push(start(document, block)?);
            Ok(())
        };
        enter(document, 0, &mut stack)?;
        while let Some(frame) = stack.last_mut() {
            let scope = frame.scope;
            let Some(node) = frame.nodes.next() else {
                if let Some(tag) = frame.end {
                    page.html += &format!("</{tag}>");
                }
                stack.pop();
                continue;
            };
            page.visits += steps(node, scope);
            if page.visits > MAX_VISITS || page.html.len() > MAX_PAGE {
                let bytes = page.html.len();
                Cost { bytes, visits: page.visits, ..Cost::default() }.check()?;
            }
            if page.visits >= next_look {
                look()?;
                next_look = page.visits + STEPS;
            }
            let out = &mut page.html;
            match node {
                Node::Text(text) => escape(text, out),
                Node::Value(name) => self.value(scope, name, out),
                Node::Element(element) => {
                    self.open(element, scope, out)?;
                    if !EMPTY_TAGS.contains(&element.tag) {
                        let nodes = element.children.iter();
                        stack.push(Frame { nodes, scope, end: Some(element.tag) });
                    }
                }
                Node::If { name, is, then, otherwise } => {
                    let side = if scope.holds(name, is.as_ref()) { then } else { otherwise };
                    stack.push(Frame { nodes: side.iter(), scope, end: None });
                }
                Node::Each { name, children } => {
                    let (settings, list) = scope.list(name);
                    for item in list.iter().filter_map(Json::as_object).rev() {
                        let item = (settings, item);
                        let scope = Scope { item: Some(item), ..scope };
                        stack.push(Frame { nodes: children.iter(), scope, end: None });
                    }
                }
                Node::EachBlock { slot, children } => {
                    for child in scope.in_slot(slot).rev() {
                        let settings = &scope.document.kind(child).definition.settings;
                        let item = (settings.as_slice(), &scope.document.blocks[child].settings);
                        let scope = Scope { item: Some(item), ..scope };
                        stack.push(Frame { nodes: children.iter(), scope, end: None });
                    }
                }
                Node::Slot(slot) => {
                    for child in scope.in_slot(slot).rev() {
                        enter(scope.document, child, &mut stack)?;
                    }
                }
                Node::Document(name) => {
                    let id = scope.find(name).and_then(|(_, value)| value.as_u64());
                    let Some(id) = id else { continue };
                    // Each of them has a block, so the list has the same limit.
                    Cost { blocks: page.shows.len() + 1, ..Cost::default() }.check()?;
                    page.shows.push(id);
                    if is_complete {
                        enter(self.document(id)?, 0, &mut stack)?;
                    }
                }
            }
        }
        page.bytes = page.html.len();
        Ok(page)
    }

    fn address(&self, id: u64) -> Option<String> {
        self.paths.get(&id).map(|path| address(path))
    }

    fn value(&self, scope: Scope<'_>, name: &Name, out: &mut String) {
        match scope.find(name) {
            Some((setting, value)) if setting.kind == Kind::Rich => {
                rich::render(value, &|id| self.address(id), out);
            }
            found => plain(found, out),
        }
    }

    fn open(&self, element: &Element, scope: Scope<'_>, out: &mut String) -> Result<()> {
        out.push('<');
        out.push_str(element.tag);
        if element.tag == "button" {
            // Without a type, a button sends the form around it.
            out.push_str(" type=\"button\"");
        }
        if element.anchor {
            *out += &format!(" id=\"b{}\"", scope.document.blocks[scope.block].id);
        }
        // An element can have many attributes, and each of them a long value.
        let mut bytes = out.len();
        let mut check = |more: usize| {
            bytes += more;
            Cost { bytes, ..Cost::default() }.check()
        };
        let mut write = |name: &str, value: &str| {
            *out += &format!(" {name}=\"");
            escape(value, out);
            out.push('"');
        };
        for (name, attribute) in &element.attributes {
            match attribute {
                Attribute::Parts(parts) => {
                    let mut text = String::new();
                    let mut is_empty = true;
                    for part in parts {
                        let before = text.len();
                        let found = match part {
                            Part::Text(fixed) => {
                                text.push_str(fixed);
                                true
                            }
                            Part::Value(value) => plain_text(scope.find(value), &mut text),
                        };
                        check(text.len() - before)?;
                        is_empty &= !found;
                    }
                    // A picture without a text gets an empty one, so a screen reader is silent.
                    if !is_empty || name == "alt" {
                        write(name, &text);
                    }
                }
                Attribute::Link(value) => {
                    let link = scope.find(value).and_then(|(setting, value)| match setting.kind {
                        Kind::Url => value.as_str().and_then(url),
                        Kind::Document => self.address(value.as_u64()?),
                        Kind::File => {
                            let file = scope.document.media.get(&value.as_u64()?)?;
                            Some(format!("/{}", file.file()))
                        }
                        _ => None,
                    });
                    if let Some(link) = link {
                        check(link.len())?;
                        write(name, &link);
                    }
                }
                Attribute::Picture(value) => {
                    let found =
                        scope.find(value).filter(|(setting, _)| setting.kind == Kind::Media);
                    let id = found.and_then(|(_, value)| value.as_u64());
                    let Some(picture) = id.and_then(|id| scope.document.media.get(&id)) else {
                        continue;
                    };
                    write(name, &format!("/{}", picture.file()));
                    write("width", &picture.width.to_string());
                    write("height", &picture.height.to_string());
                    let has_alt = element.attributes.iter().any(|(name, _)| name == "alt");
                    if !has_alt {
                        check(picture.alt.len())?;
                        write("alt", &picture.alt);
                    }
                }
            }
        }
        let mut style = String::new();
        for (name, value) in &element.style {
            let Some((setting, value)) = scope.find(value) else { continue };
            let value = match (setting.kind, value) {
                (Kind::Color, Json::String(name)) if setting.names.contains(name) => {
                    Some(format!("var(--{name})"))
                }
                (Kind::Color, Json::String(text)) => crate::atoms::color(text),
                (Kind::Length, Json::String(text)) => crate::atoms::length(text),
                (Kind::Number, Json::Number(number)) => Some(number.to_string()),
                _ => None,
            };
            if let Some(value) = value {
                style += &format!("{name}:{value};");
            }
        }
        if !style.is_empty() {
            write("style", &style);
        }
        out.push('>');
        if element.tag == "pre" {
            // A browser drops the first line end in a pre, so the text keeps its own.
            out.push('\n');
        }
        Ok(())
    }
}

/// The steps for a node, without the ones for the nodes in it. The sum for a block is at most
/// `T * (1 + items + children)`, see [`crate::template`]: an element counts its attributes and their
/// parts as T does, and a loop counts what it goes through.
fn steps(node: &Node, scope: Scope<'_>) -> usize {
    1 + match node {
        Node::Element(element) => element.steps,
        Node::Each { name, .. } => scope.list(name).1.len(),
        // It looks at the blocks of all slots.
        Node::EachBlock { .. } | Node::Slot(_) => scope.document.children[scope.block].len(),
        _ => 0,
    }
}

fn start(document: &Document, block: usize) -> std::result::Result<Frame<'_>, InputError> {
    let kind = document.kind(block);
    let Some(template) = &kind.template else {
        let error = format!("the type '{}' has no template", cut(&kind.name));
        return Err(wrong(error).hint("a page needs one for each type that it uses"));
    };
    let scope = Scope { document, block, item: None };
    Ok(Frame { nodes: template.nodes.iter(), scope, end: None })
}

fn plain(found: Option<(&Setting, &Json)>, out: &mut String) {
    let mut text = String::new();
    plain_text(found, &mut text);
    escape(&text, out);
}

/// Adds the text of a simple value. It is `false` when there is none.
fn plain_text(found: Option<(&Setting, &Json)>, out: &mut String) -> bool {
    match found {
        Some((_, Json::String(text))) => out.push_str(text),
        Some((_, Json::Number(number))) => out.push_str(&number.to_string()),
        _ => return false,
    }
    true
}
