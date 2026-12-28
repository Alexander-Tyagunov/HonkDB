//! Makes the public content of a draft.

use std::collections::btree_map::Entry as Place;
use std::collections::{BTreeMap, HashMap};

use honk_core::{File, InputError, Result, Value, sha256_text};
use serde_json::{Value as Json, json};

use crate::cost::{MAX_VALUES, memory_of, too_many_values};
use crate::definition::{Kind, public, wrong};
use crate::draft::{known, name_of, to_text};
use crate::file::{OTHER, read_file};
use crate::render::{Document, Picture, PublicBlock};
use crate::store::{Draft, FILES, PUBLIC_FILES, Source, Types, damaged, missing, number_of};
use crate::values;
use crate::version::{BodyText, Facts, facts, id_of};

/// A document that a publish made from a draft.
pub(crate) struct Made {
    pub sha256: String,
    pub facts: Facts,
    pub document: Document,
    /// The bytes of the files that go out as somebody uploaded them, by their SHA-256.
    others: HashMap<String, u64>,
}

impl Made {
    /// The files that are other ones than in the published document, without the ones of new or changed
    /// blocks: a new file in the same record changes no block.
    pub(crate) fn changed_files(&self, old: &BTreeMap<u64, Picture>) -> Vec<u64> {
        let now = self.document.media().iter();
        now.filter(|(id, file)| old.get(id).is_some_and(|old| old != *file))
            .map(|(id, _)| *id)
            .collect()
    }

    /// The files that go out as somebody uploaded them, except for the ones that the published document
    /// has already. HonkDB did not look into them, so a person should know about them.
    pub(crate) fn others(&self, old: Option<&str>, from: &mut impl Source) -> Result<Vec<Json>> {
        if self.others.is_empty() {
            return Ok(Vec::new());
        }
        let old = old.map(|old| facts(from, old)).transpose()?.unwrap_or_default();
        let media = self.document.media().iter();
        let new = media.filter(|(_, file)| !old.media.contains(&file.sha256));
        let line = |(id, file): (&u64, &Picture)| {
            self.others.get(&file.sha256).map(|bytes| json!({ "media": id, "bytes": bytes }))
        };
        Ok(new.filter_map(line).collect())
    }
}

/// The text of a published document.
pub(crate) fn text_of_body(
    types: &BTreeMap<String, String>,
    document: &Document,
) -> Result<String> {
    to_text(&BodyText { types, media: document.media(), blocks: document.blocks() })
}

/// A file for the site. A picture has no private data any more.
#[derive(Clone)]
pub(crate) struct Ready {
    pub picture: Picture,
    /// The SHA-256 of the file that an editor uploaded.
    pub source: String,
    pub file: File,
}

/// Makes the public content of a draft. It checks all blocks again, because a type can be another
/// one since the write, and a picture can be gone. Each new file goes to [`Source::keep`] at once, so only
/// one of them is in the memory.
pub(crate) fn make(types: &mut Types, from: &mut impl Source, draft: &Draft) -> Result<Made> {
    let blocks = draft.blocks(from)?;
    let (mut kinds, mut names) = (BTreeMap::new(), BTreeMap::new());
    let (mut media, mut others) = (BTreeMap::new(), HashMap::new());
    let mut size = 0;
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        let stored = types.get(from, block.kind)?;
        let settings = &stored.block.definition.settings;
        let context = |error: InputError| error.context(format_args!("block {}", block.id));
        let checked = known(settings, &block.settings);
        values::check(settings, &checked, &mut |_, _| Ok(())).map_err(context)?;
        let settings_out = public(settings, &checked);
        // A default counts for each block, and only the text of the type is short.
        size += memory_of(&settings_out);
        let mut pictures = Vec::new();
        values::references(settings, &settings_out, &mut |kind, id| {
            if matches!(kind, Kind::Media | Kind::File) {
                pictures.push((kind, id));
            }
        });
        for (kind, id) in pictures {
            if let Place::Vacant(place) = media.entry(id) {
                let ready = picture(from, id)
                    .map_err(|error| in_place(error, &format!("block {}", block.id)))?;
                from.keep(&ready)?;
                if ready.picture.ending == OTHER {
                    others.insert(ready.picture.sha256.clone(), ready.file.size());
                }
                size += ready.picture.memory();
                place.insert(ready.picture);
            }
            let is_other = media.get(&id).is_some_and(|picture| picture.ending == OTHER);
            if is_other != (kind == Kind::File) {
                let error = format!("{FILES} {id} does not fit a {} setting", kind.name());
                let hint = "a media setting takes PNG, JPEG, WebP, AVIF and WOFF2, and a file setting \
                            takes all that is no picture and no font";
                return Err(wrong(error)
                    .hint(hint)
                    .context(format_args!("block {}", block.id))
                    .into());
            }
        }
        if size > MAX_VALUES {
            return Err(too_many_values("page").into());
        }
        names.insert(stored.block.name.clone(), stored.sha256.clone());
        out.push(PublicBlock {
            id: block.id,
            kind: stored.block.name.clone(),
            parent: block.parent,
            slot: block.slot,
            settings: settings_out,
        });
        kinds.insert(stored.block.name.clone(), stored.block);
    }
    let document = Document::new(kinds, out, media)?;
    let facts = Facts::of(&document, &names, &|| from.look())?;
    let sha256 = sha256_text(text_of_body(&names, &document)?.as_bytes());
    Ok(Made { sha256, facts, document, others })
}

/// Reads and checks a file for the site.
fn picture(from: &mut impl Source, id: u64) -> Result<Ready> {
    let values = from.record(FILES, id)?;
    let values = values.ok_or_else(|| missing(format!("{FILES} has no record {id}")))?;
    let Some(Value::File(file)) = values.get(1) else {
        return Err(wrong(format!("{FILES} {id} has no file")).into());
    };
    let alt = name_of(values.get(2));
    let source = file.sha256_text();
    // The same file always gives the same public one, so a publish does not read all pictures again.
    // A restore can bring back a public file, which is then its own source.
    let known = from.ids(PUBLIC_FILES, "source", &Value::Str(source.as_str().into()))?;
    let known = match known.first() {
        Some(known) => Some(*known),
        None => id_of(from, PUBLIC_FILES, &source)?,
    };
    if let Some(known) = known {
        let values = from.record(PUBLIC_FILES, known)?.unwrap_or_default();
        let [sha256, _, Value::File(file), ending, width, height] = values.as_slice() else {
            return Err(damaged("a public file").into());
        };
        let size = |value| number_of(value).and_then(|size| u32::try_from(size).ok()).unwrap_or(0);
        let (sha256, ending) = (name_of(Some(sha256)), name_of(Some(ending)));
        let (width, height) = (size(width), size(height));
        let picture = Picture { sha256, ending, width, height, alt };
        return Ok(Ready { picture, source, file: (**file).clone() });
    }
    let public =
        read_file(&from.file(file)?).map_err(|error| in_place(error, &format!("{FILES} {id}")))?;
    let (ending, width, height) = (public.ending.to_owned(), public.width, public.height);
    let name = format!("file.{ending}");
    let file = File::new(&name, Some(public.media_type), public.content)?;
    let picture = Picture { sha256: file.sha256_text(), ending, width, height, alt };
    Ok(Ready { picture, source, file })
}

/// Adds the place of an error of the input.
pub(crate) fn in_place(error: honk_core::Error, place: &str) -> honk_core::Error {
    match error {
        honk_core::Error::Input(error) => error.context(place).into(),
        other => other,
    }
}
