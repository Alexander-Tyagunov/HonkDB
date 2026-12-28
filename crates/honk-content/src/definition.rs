//! The definition of a type of blocks. The website makes its own types; HonkDB has none.
//!
//! It can say less than JSON Schema on purpose: there are no references and no recursion, so a check of
//! a value reads each part one time.

use std::collections::HashSet;

use honk_core::{ErrorCode, InputError, cut};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value as Json};

use crate::template::Template;
use crate::values;

/// The most bytes of a definition as JSON.
pub const MAX_DEFINITION: usize = 64 << 10;
/// The most settings of a type, with the ones in its lists.
const MAX_SETTINGS: usize = 200;
const MAX_SLOTS: usize = 20;
const MAX_CHOICES: usize = 100;
/// The most shared settings of a type, by their name.
const MAX_USES: usize = 20;
const MAX_NAME: usize = 40;
/// The most lists and groups in each other.
pub(crate) const MAX_LISTS: usize = 4;

fn is_false(value: &bool) -> bool {
    !value
}

/// What a type of blocks has.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Definition {
    /// What the type is for. Agents and editors read it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// The type is the first block of a document, such as a page or a footer. All other types are only
    /// in slots.
    #[serde(default, skip_serializing_if = "is_false")]
    pub document: bool,
    /// The values of a block.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settings: Vec<Setting>,
    /// The names of the shared settings that the type has too, see [`crate::shared`].
    #[serde(default, rename = "use", skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<String>,
    /// The places for other blocks.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<Slot>,
    /// What goes into the head of the page. A document with a head becomes a page of the site; one
    /// without a head is only for use in other documents.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head: Option<Head>,
    /// How the block looks, see [`Template`]. Without one, the website draws the block itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<Json>,
}

/// One value of a block.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    /// The name in JSON and in templates.
    pub name: String,
    /// The type of the value.
    #[serde(rename = "type")]
    pub kind: Kind,
    /// What the value is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// Each block must have a value.
    #[serde(default, skip_serializing_if = "is_false")]
    pub required: bool,
    /// A note for editors. A publish never contains it.
    #[serde(default, skip_serializing_if = "is_false")]
    pub private: bool,
    /// The value of a block that has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<Json>,
    /// The smallest number.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min: Option<Number>,
    /// The largest number, or the most characters of a text, or the most items of a list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<Number>,
    /// The values of a choice.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// For a color: the names of the colors of the website, such as `coral`. The value is one of them, or
    /// a color with its numbers. A template writes the name as `var(--coral)`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub names: Vec<String>,
    /// The settings of each item of a list, or of a group.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub items: Vec<Setting>,
    /// For a document: the types that it can have.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepts: Vec<String>,
    /// The name of the shared settings that it comes from. HonkDB writes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// The type of a setting.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A text without format.
    Text,
    /// Paragraphs, headings and lists with a few marks, see [`crate::rich`].
    Rich,
    /// A number.
    Number,
    /// `true` or `false`.
    Bool,
    /// One of a list of values.
    Choice,
    /// A day.
    Date,
    /// An address for a link.
    Url,
    /// A color such as `#1a2b3c`.
    Color,
    /// A length such as `1.5rem`.
    Length,
    /// The id of a picture or a font of the site.
    Media,
    /// The id of any other file, for the own code of the website.
    File,
    /// The id of another document of the site.
    Document,
    /// A list of objects, each with the same settings.
    List,
    /// One object with its own settings. It has the same rules as a list with exactly one item.
    Group,
    /// Any JSON, for the own code of the website. A template cannot use it.
    Data,
}

impl Kind {
    /// The name in a definition.
    pub fn name(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Rich => "rich",
            Self::Number => "number",
            Self::Bool => "bool",
            Self::Choice => "choice",
            Self::Date => "date",
            Self::Url => "url",
            Self::Color => "color",
            Self::Length => "length",
            Self::Media => "media",
            Self::File => "file",
            Self::Document => "document",
            Self::List => "list",
            Self::Group => "group",
            Self::Data => "data",
        }
    }
}

/// A place for blocks in a block.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Slot {
    /// The name of the place.
    pub name: String,
    /// What the place is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub help: Option<String>,
    /// The types that can be here. An empty list permits all types that are not for a document.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub accepts: Vec<String>,
    /// The most blocks in this place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max: Option<u32>,
}

/// The settings that go into the head of a page.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Head {
    /// The name of the text setting with the title of the page.
    pub title: String,
    /// The name of the text setting with a short description, for search engines.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// The name of the media setting with the picture that other sites show for a link.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// The language of the page, such as `en`.
    pub lang: String,
    /// The addresses of the style files of the website, such as `/site.css`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub styles: Vec<String>,
    /// The addresses of the script files of the website, such as `/site.js`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub scripts: Vec<String>,
}

pub(crate) fn wrong(message: impl Into<String>) -> InputError {
    InputError::new(message).code(ErrorCode::InvalidValue)
}

/// Refuses a name that is not simple: `a-z`, `0-9` and `_`, with a letter first.
pub(crate) fn check_name(what: &str, name: &str) -> Result<(), InputError> {
    let is_good = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_';
    let has_letter = name.starts_with(|c: char| c.is_ascii_lowercase());
    if name.len() > MAX_NAME || !has_letter || !name.bytes().all(is_good) {
        let hint = format!("use a-z, 0-9 and _, a letter first, and at most {MAX_NAME} characters");
        return Err(wrong(format!("'{}' is not a valid name for a {what}", cut(name))).hint(hint));
    }
    Ok(())
}

fn check_different<'a>(
    what: &str,
    names: impl Iterator<Item = &'a String>,
) -> Result<(), InputError> {
    let mut seen = HashSet::new();
    for name in names {
        if !seen.insert(name) {
            return Err(wrong(format!("the {what} '{}' is there twice", cut(name))));
        }
    }
    Ok(())
}

/// A checked type, ready for use.
#[derive(Clone, Debug)]
pub struct BlockType {
    /// The name of the type.
    pub name: String,
    /// Its definition.
    pub definition: Definition,
    /// The checked template.
    pub template: Option<Template>,
}

impl BlockType {
    /// Reads and checks a definition.
    pub fn new(name: &str, json: &Json) -> Result<Self, InputError> {
        Self::of(name, Self::read(name, json)?)
    }

    /// Reads a definition before its check.
    pub(crate) fn read(name: &str, json: &Json) -> Result<Definition, InputError> {
        check_name("type", name)?;
        let context = |error: InputError| error.context(format_args!("type '{name}'"));
        if json.to_string().len() > MAX_DEFINITION {
            let error = format!("a definition has at most {} KB", MAX_DEFINITION >> 10);
            return Err(context(wrong(error)));
        }
        Definition::deserialize(json)
            .map_err(|error| context(wrong(cut(&error.to_string()).into_owned())))
    }

    /// Checks a definition.
    pub(crate) fn of(name: &str, definition: Definition) -> Result<Self, InputError> {
        let context = |error: InputError| error.context(format_args!("type '{name}'"));
        definition.check().map_err(context)?;
        let template = definition.template.as_ref();
        let template = template.map(|json| Template::new(json, &definition)).transpose();
        let template = template.map_err(context)?;
        Ok(Self { name: name.to_owned(), definition, template })
    }

    /// The slot with this name.
    pub fn slot(&self, name: &str) -> Result<&Slot, InputError> {
        self.definition.slots.iter().find(|slot| slot.name == name).ok_or_else(|| {
            let known = self.definition.slots.iter().map(|slot| slot.name.as_str());
            InputError::unknown(&format!("slot in {}", self.name), name, known)
        })
    }
}

impl Definition {
    fn check(&self) -> Result<(), InputError> {
        let mut count = 0;
        if self.uses.len() > MAX_USES {
            return Err(wrong(format!("a type uses at most {MAX_USES} shared settings")));
        }
        check_different("name in use", self.uses.iter())?;
        check_settings(&self.settings, 0, &mut count)?;
        if self.slots.len() > MAX_SLOTS {
            return Err(wrong(format!("a type has at most {MAX_SLOTS} slots")));
        }
        check_different("slot", self.slots.iter().map(|slot| &slot.name))?;
        for slot in &self.slots {
            check_name("slot", &slot.name)?;
            check_different("type", slot.accepts.iter())?;
            slot.accepts.iter().try_for_each(|name| check_name("type", name))?;
        }
        match &self.head {
            Some(_) if !self.document => {
                Err(wrong("only a type with \"document\": true can have a head"))
            }
            Some(_) if self.template.is_none() => {
                Err(wrong("a head needs a template")
                    .hint("without one, the website draws the page"))
            }
            Some(head) => self.check_head(head),
            None => Ok(()),
        }
    }

    fn check_head(&self, head: &Head) -> Result<(), InputError> {
        let find = |name: &String, kind: Kind| {
            let setting = find(&self.settings, name)?;
            if setting.kind != kind || setting.private {
                let error = format!("the head needs a {} setting that is not private", kind.name());
                return Err(wrong(error).hint(format!("'{name}' is another one")));
            }
            Ok(())
        };
        find(&head.title, Kind::Text)?;
        head.description.iter().try_for_each(|name| find(name, Kind::Text))?;
        head.image.iter().try_for_each(|name| find(name, Kind::Media))?;
        let is_lang = |c: char| c.is_ascii_alphanumeric() || c == '-';
        if head.lang.is_empty() || head.lang.len() > 20 || !head.lang.chars().all(is_lang) {
            return Err(wrong("lang is not a language").hint("write it as en or pt-BR"));
        }
        for address in head.styles.iter().chain(&head.scripts) {
            // A file of another site could change the page at any time.
            if !address.starts_with('/') || crate::atoms::url(address).is_none() {
                let error = format!("'{}' is not a file of this site", cut(address));
                return Err(wrong(error).hint("write its path, such as /site.css"));
            }
        }
        if head.styles.len() + head.scripts.len() > 20 {
            return Err(wrong("a head has at most 20 files"));
        }
        Ok(())
    }
}

/// Finds a setting by name.
pub(crate) fn find<'a>(settings: &'a [Setting], name: &str) -> Result<&'a Setting, InputError> {
    settings.iter().find(|setting| setting.name == name).ok_or_else(|| {
        InputError::unknown("setting", name, settings.iter().map(|setting| setting.name.as_str()))
    })
}

/// Checks shared settings alone. Together with the ones of a type, they are checked again.
pub(crate) fn check_shared(settings: &[Setting]) -> Result<(), InputError> {
    if settings.is_empty() {
        return Err(wrong("shared settings need at least one setting"));
    }
    if settings.iter().any(|setting| setting.from.is_some()) {
        return Err(wrong("shared settings cannot come from other ones").hint("leave 'from' out"));
    }
    check_settings(settings, 0, &mut 0)
}

fn check_settings(settings: &[Setting], lists: usize, count: &mut usize) -> Result<(), InputError> {
    *count += settings.len();
    if *count > MAX_SETTINGS {
        return Err(wrong(format!("a type has at most {MAX_SETTINGS} settings")));
    }
    check_different("setting", settings.iter().map(|setting| &setting.name))?;
    for setting in settings {
        check_name("setting", &setting.name)?;
        if lists > 0 && setting.from.is_some() {
            return Err(wrong("shared settings cannot be in a list or a group"));
        }
        setting
            .check(lists, count)
            .map_err(|error| error.context(format_args!("setting '{}'", setting.name)))?;
    }
    Ok(())
}

impl Setting {
    fn check(&self, lists: usize, count: &mut usize) -> Result<(), InputError> {
        let name = self.kind.name();
        let only = |is_there: bool, what: &str, kinds: &[Kind]| {
            if !is_there || kinds.contains(&self.kind) {
                return Ok(());
            }
            let kinds: Vec<_> = kinds.iter().map(|kind| kind.name()).collect();
            let hint = format!("it is for: {}", kinds.join(", "));
            Err(wrong(format!("a {name} setting has no '{what}'")).hint(hint))
        };
        only(self.min.is_some(), "min", &[Kind::Number])?;
        only(self.max.is_some(), "max", &[Kind::Number, Kind::Text, Kind::List])?;
        only(!self.choices.is_empty(), "choices", &[Kind::Choice])?;
        only(!self.names.is_empty(), "names", &[Kind::Color])?;
        only(!self.items.is_empty(), "items", &[Kind::List, Kind::Group])?;
        only(!self.accepts.is_empty(), "accepts", &[Kind::Document])?;
        if self.kind != Kind::Number && self.max.is_some() && self.most().is_none() {
            return Err(wrong("max must be a whole number of 1 or more"));
        }
        if self.required && self.default.is_some() {
            return Err(wrong(
                "a setting with a default is never empty, so it needs no 'required'",
            ));
        }
        match self.kind {
            Kind::Choice => {
                if self.choices.is_empty() || self.choices.len() > MAX_CHOICES {
                    return Err(wrong(format!("a choice needs 1 to {MAX_CHOICES} choices")));
                }
                check_different("choice", self.choices.iter())?;
                // A choice can be a part of a class, so a space would make two classes.
                let is_good = |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_');
                for choice in &self.choices {
                    if choice.is_empty() || choice.len() > MAX_NAME || !choice.chars().all(is_good)
                    {
                        let error = format!("'{}' is not a valid choice", cut(choice));
                        return Err(wrong(error).hint("use letters, digits, - and _"));
                    }
                }
            }
            Kind::Color => {
                if self.names.len() > MAX_CHOICES {
                    return Err(wrong(format!("a color has at most {MAX_CHOICES} names")));
                }
                check_different("name", self.names.iter())?;
                // The name becomes the one of a variable in the style of a page.
                let is_good = |c: u8| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_')
                };
                for name in &self.names {
                    let has_letter = name.starts_with(|c: char| c.is_ascii_lowercase());
                    if !has_letter || name.len() > MAX_NAME || !name.bytes().all(is_good) {
                        let error = format!("'{}' is not a valid name for a color", cut(name));
                        return Err(wrong(error).hint("use a-z, 0-9, - and _, and a letter first"));
                    }
                }
            }
            Kind::List | Kind::Group => {
                if self.items.is_empty() {
                    return Err(wrong(format!("a {name} needs 'items', its settings")));
                }
                if lists == MAX_LISTS {
                    let error =
                        format!("at most {MAX_LISTS} lists and groups can be in each other");
                    return Err(wrong(error));
                }
                if self.kind == Kind::Group && self.name == "item" {
                    // In a template, `item.url` is a value of the current item.
                    return Err(wrong("a group cannot have the name 'item'"));
                }
                check_settings(&self.items, lists + 1, count)?;
            }
            Kind::Document => {
                self.accepts.iter().try_for_each(|name| check_name("type", name))?;
            }
            _ => {}
        }
        if let Some(default) = &self.default {
            if matches!(self.kind, Kind::Media | Kind::File | Kind::Document) {
                return Err(wrong(format!("a {name} setting cannot have a default")));
            }
            // Only a block can name a file or a document: the list of uses and the rights come from there.
            let mut refuse = |_: &Setting, _: u64| {
                Err(wrong("a default cannot have a file or a document")
                    .hint("give it to each block"))
            };
            values::check_value(self, default, &mut refuse)
                .map_err(|error| error.context("default"))?;
        }
        Ok(())
    }

    /// The most characters or items, when the definition has a valid one.
    pub(crate) fn most(&self) -> Option<usize> {
        let most = self.max.as_ref()?.as_u64().filter(|most| *most > 0)?;
        usize::try_from(most).ok()
    }
}

/// The values that a publish shows: only settings of the type, with the defaults and without the
/// private ones. An old value of a removed setting is not in it.
pub(crate) fn public(settings: &[Setting], values: &Map<String, Json>) -> Map<String, Json> {
    let mut out = Map::new();
    for setting in settings.iter().filter(|setting| !setting.private) {
        let Some(value) = values.get(&setting.name).or(setting.default.as_ref()) else { continue };
        let value = match (setting.kind, value) {
            (Kind::List, Json::Array(items)) => {
                let items = items.iter().filter_map(Json::as_object);
                items.map(|item| Json::Object(public(&setting.items, item))).collect()
            }
            (Kind::Group, Json::Object(group)) => Json::Object(public(&setting.items, group)),
            _ => value.clone(),
        };
        out.insert(setting.name.clone(), value);
    }
    out
}
