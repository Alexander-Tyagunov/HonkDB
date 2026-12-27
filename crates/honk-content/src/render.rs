//! Makes the HTML of a page from published documents.
//!
//! It uses its own stack, so a deep tree cannot use up the stack of the program. The limits for the
//! work are in [`crate::template`].

use std::collections::{BTreeMap, BTreeSet};
use std::slice;
use std::sync::Arc;

use honk_core::{InputError, cut};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

use crate::atoms::{escape, url};
use crate::definition::{BlockType, Kind, Setting, wrong};
use crate::path::{MAX_PATH, MEDIA, address};
use crate::rich;
use crate::template::{Attribute, EMPTY_TAGS, Element, Name, Node, Part};
use crate::values::references;

/// The most bytes of one page.
pub const MAX_PAGE: usize = 4 << 20;
/// The most blocks of a page, with the ones of the documents that it uses.
pub const MAX_BLOCKS: usize = 10_000;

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
    ) -> Result<Self, InputError> {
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

    fn kind(&self, block: usize) -> &BlockType {
        // `new` made sure of the key.
        &self.types[&self.blocks[block].kind]
    }

    /// The most bytes of its HTML, without the documents that it shows. The path of another document can
    /// change later, so this counts the longest one for each link.
    pub(crate) fn own_size(&self) -> Result<usize, InputError> {
        // The address of the site stands in the head two times.
        const MAX_ORIGIN: usize = 2 * 300;
        let paths = self.names().into_iter().map(|id| (id, "x".repeat(MAX_PATH))).collect();
        let site = Site { documents: &BTreeMap::new(), paths: &paths, origin: None };
        let mut html = String::new();
        if self.root().definition.head.is_some() {
            return Ok(site.page_of(0, self, false)?.html.len() + MAX_ORIGIN + 2 * MAX_PATH);
        }
        site.write(self, &mut html, false)?;
        Ok(html.len())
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

    /// The documents that this one shows, each as often as it does. The work is the one of a page, but
    /// without the documents themselves.
    pub fn uses(&self) -> Vec<u64> {
        let mut found = Vec::new();
        for (i, block) in self.blocks.iter().enumerate() {
            let kind = self.kind(i);
            if let Some(template) = &kind.template {
                let scope = Scope { document: self, block: i, item: None };
                find_uses(&template.nodes, scope, &mut found);
            }
            debug_assert_eq!(block.kind, kind.name);
        }
        found
    }
}

/// The levels here are the ones of a template, which has a limit.
fn find_uses(nodes: &[Node], scope: Scope<'_>, found: &mut Vec<u64>) {
    for node in nodes {
        match node {
            Node::Document(name) => {
                let id = scope.find(name).and_then(|(_, value)| value.as_u64());
                found.extend(id);
            }
            Node::Element(element) => find_uses(&element.children, scope, found),
            Node::If { name, is, then, otherwise } => {
                let side = if scope.holds(name, is.as_ref()) { then } else { otherwise };
                find_uses(side, scope, found);
            }
            Node::Each { name, children } => {
                for item in scope.items(name) {
                    find_uses(children, Scope { item: Some(item), ..scope }, found);
                }
            }
            Node::Text(_) | Node::Value(_) | Node::Slot(_) | Node::EachBlock { .. } => {}
        }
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
        let (settings, values) = if name.of_item {
            self.item?
        } else {
            let settings = &self.document.kind(self.block).definition.settings;
            (settings.as_slice(), &self.document.blocks[self.block].settings)
        };
        let setting = settings.iter().find(|setting| setting.name == name.name)?;
        Some((setting, values.get(&name.name)?))
    }

    fn holds(&self, name: &Name, is: Option<&Json>) -> bool {
        let value = self.find(name).map(|(_, value)| value);
        match (is, value) {
            (Some(is), value) => value.unwrap_or(&Json::Null) == is,
            (None, None | Some(Json::Null | Json::Bool(false))) => false,
            (None, Some(Json::String(text))) => !text.is_empty(),
            (None, Some(Json::Array(list))) => !list.is_empty(),
            (None, Some(_)) => true,
        }
    }

    fn items(&self, name: &Name) -> impl DoubleEndedIterator<Item = Item<'a>> + use<'a> {
        let found = self.find(name);
        let list = found.and_then(|(_, value)| value.as_array()).map_or(&[][..], Vec::as_slice);
        let settings = found.map_or(&[][..], |(setting, _)| setting.items.as_slice());
        list.iter().filter_map(Json::as_object).map(move |item| (settings, item))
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
    /// The nodes of templates that it visited.
    pub visits: u64,
}

impl Site<'_> {
    /// Makes the page of a document with a head.
    pub fn page(&self, id: u64) -> Result<Page, InputError> {
        self.page_of(id, self.document(id)?, true)
    }

    fn page_of(&self, id: u64, document: &Document, is_complete: bool) -> Result<Page, InputError> {
        let Some(head) = &document.root().definition.head else {
            return Err(wrong("a document without a head is no page"));
        };
        let scope = Scope { document, block: 0, item: None };
        let text = |name: &String| {
            let name = Name { of_item: false, name: name.clone() };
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
                let name = Name { of_item: false, name: name.clone() };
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
        let visits = self.write(document, &mut out, is_complete)?;
        out.push_str("\n</body>\n</html>\n");
        Ok(Page { html: out, visits })
    }

    /// Makes only the part of a document, without a head.
    pub fn part(&self, id: u64) -> Result<Page, InputError> {
        let mut html = String::new();
        let visits = self.write(self.document(id)?, &mut html, true)?;
        Ok(Page { html, visits })
    }

    fn document(&self, id: u64) -> Result<&Document, InputError> {
        let document = self.documents.get(&id).map(Arc::as_ref);
        document.ok_or_else(|| wrong(format!("document {id} is not in this version")))
    }

    /// Without `is_complete`, it leaves out the other documents.
    fn write(
        &self,
        document: &Document,
        out: &mut String,
        is_complete: bool,
    ) -> Result<u64, InputError> {
        let (mut visits, mut blocks) = (0_u64, 0_usize);
        let mut stack = Vec::new();
        let mut enter = |document, block, stack: &mut Vec<_>| -> Result<(), InputError> {
            blocks += 1;
            if blocks > MAX_BLOCKS {
                return Err(too_many());
            }
            stack.push(start(document, block)?);
            Ok(())
        };
        enter(document, 0, &mut stack)?;
        while let Some(frame) = stack.last_mut() {
            let scope = frame.scope;
            let Some(node) = frame.nodes.next() else {
                if let Some(tag) = frame.end {
                    *out += &format!("</{tag}>");
                }
                stack.pop();
                continue;
            };
            visits += 1;
            if out.len() > MAX_PAGE {
                return Err(too_large());
            }
            match node {
                Node::Text(text) => escape(text, out),
                Node::Value(name) => self.value(scope, name, out),
                Node::Element(element) => {
                    self.open(element, scope, out);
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
                    for item in scope.items(name).rev() {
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
                    if let Some(id) = id.filter(|_| is_complete) {
                        enter(self.document(id)?, 0, &mut stack)?;
                    }
                }
            }
        }
        Ok(visits)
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

    fn open(&self, element: &Element, scope: Scope<'_>, out: &mut String) {
        out.push('<');
        out.push_str(element.tag);
        if element.tag == "button" {
            // Without a type, a button sends the form around it.
            out.push_str(" type=\"button\"");
        }
        if element.anchor {
            *out += &format!(" id=\"b{}\"", scope.document.blocks[scope.block].id);
        }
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
                        let found = match part {
                            Part::Text(fixed) => {
                                text.push_str(fixed);
                                true
                            }
                            Part::Value(value) => plain_text(scope.find(value), &mut text),
                        };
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
                        _ => None,
                    });
                    if let Some(link) = link {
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
                        write("alt", &picture.alt);
                    }
                }
            }
        }
        let mut style = String::new();
        for (name, value) in &element.style {
            let Some((setting, value)) = scope.find(value) else { continue };
            let value = match (setting.kind, value) {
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
    }
}

fn start(document: &Document, block: usize) -> Result<Frame<'_>, InputError> {
    let kind = document.kind(block);
    let Some(template) = &kind.template else {
        let error = format!("the type '{}' has no template", cut(&kind.name));
        return Err(wrong(error).hint("a page needs one for each type that it uses"));
    };
    let scope = Scope { document, block, item: None };
    Ok(Frame { nodes: template.nodes.iter(), scope, end: None })
}

pub(crate) fn too_large() -> InputError {
    let error = format!("the page has more than {} MB", MAX_PAGE >> 20);
    wrong(error).hint("divide it into several pages")
}

pub(crate) fn too_many() -> InputError {
    let error = format!("a page has at most {MAX_BLOCKS} blocks, with the documents that it uses");
    wrong(error).hint("divide it into several pages")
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
