//! Makes the public content of a draft.

use std::collections::btree_map::Entry as Place;
use std::collections::{BTreeMap, BTreeSet};

use honk_core::{File, InputError, Result, Value, sha256_text};

use crate::definition::{Kind, public, wrong};
use crate::draft::{known, name_of, to_text};
use crate::file::read_file;
use crate::render::{Document, Picture, PublicBlock};
use crate::store::{Draft, FILES, PUBLIC_FILES, Source, Types, damaged, missing, number_of};
use crate::values;
use crate::version::{Body, Facts};

/// A document that a publish made from a draft.
pub(crate) struct Made {
    pub text: String,
    pub sha256: String,
    pub facts: Facts,
    pub body: Body,
    pub files: Vec<Ready>,
    pub document: Document,
}

/// A picture or a font without its private data.
#[derive(Clone)]
pub(crate) struct Ready {
    pub picture: Picture,
    /// The SHA-256 of the file that an editor uploaded.
    pub source: String,
    pub file: File,
}

/// Makes the public content of a draft. It checks all blocks again, because a type can be another
/// one since the write, and a picture can be gone.
pub(crate) fn make(types: &mut Types, from: &mut impl Source, draft: &Draft) -> Result<Made> {
    let blocks = draft.blocks(from)?;
    let (mut kinds, mut names) = (BTreeMap::new(), BTreeMap::new());
    let (mut media, mut files) = (BTreeMap::new(), Vec::new());
    let mut documents = BTreeSet::new();
    let mut out = Vec::with_capacity(blocks.len());
    for block in blocks {
        let stored = types.get(from, block.kind)?;
        let settings = &stored.block.definition.settings;
        let context = |error: InputError| error.context(format_args!("block {}", block.id));
        let checked = known(settings, &block.settings);
        values::check(settings, &checked, &mut |_, _| Ok(())).map_err(context)?;
        let settings_out = public(settings, &checked);
        let mut pictures = Vec::new();
        values::references(settings, &settings_out, &mut |kind, id| match kind {
            Kind::Media => pictures.push(id),
            _ => {
                documents.insert(id);
            }
        });
        for id in pictures {
            if let Place::Vacant(place) = media.entry(id) {
                let ready = picture(from, id)
                    .map_err(|error| in_place(error, &format!("block {}", block.id)))?;
                place.insert(ready.picture.clone());
                files.push(ready);
            }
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
    let body = Body { types: names, media, blocks: out };
    let document = Document::new(kinds, body.blocks.clone(), body.media.clone())?;
    let root = &document.root().definition;
    let (is_page, has_template) = (root.head.is_some(), root.template.is_some());
    let facts = Facts {
        blocks: body.blocks.len(),
        bytes: if has_template { document.own_size()? } else { 0 },
        shows: if has_template { document.uses() } else { Vec::new() },
        names: documents.into_iter().collect(),
        is_page,
        is_part: has_template && !is_page,
    };
    let text = to_text(&body)?;
    Ok(Made { sha256: sha256_text(text.as_bytes()), text, facts, body, files, document })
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
    if let Some(known) =
        from.ids(PUBLIC_FILES, "source", &Value::Str(source.as_str().into()))?.first()
    {
        let values = from.record(PUBLIC_FILES, *known)?.unwrap_or_default();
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
