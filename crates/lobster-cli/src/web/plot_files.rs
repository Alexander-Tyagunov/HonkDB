//! The files of a chart. A request makes only the one that a person saves.

use std::fmt::{self, Write};
use std::hash::{DefaultHasher, Hasher};

use hyper::StatusCode;
use lobster_core::{InputError, Zone};
use lobster_plot::{Numbers, Shape};
use serde::Deserialize;
use serde_json::{Value as Json, json};

use super::plot_form as form;
use super::route::{Reply, Step};

/// The size of an SVG file. A program can show it larger without a loss.
const SVG: (u32, u32) = (960, 540);

/// A file that the server makes. The page paints a PNG file itself.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FileKind {
    Svg,
    Html,
    /// The rounded numbers as CSV.
    Shown,
    /// The exact numbers as CSV.
    Exact,
}

/// A chart that a person exports.
pub struct Chart {
    pub shape: Shape,
    pub zone: Zone,
    /// The page shows it as a view in 3D. It has no drawing without its angle.
    pub is_solid: bool,
}

impl Chart {
    /// Without `file`, what the window shows before the export. `state` is the one of that answer, so
    /// that a file never has other numbers than those that the person saw.
    pub fn answer(&self, file: Option<FileKind>, state: Option<&str>) -> Step<Json> {
        let now = self.state();
        let Some(file) = file else { return Ok(self.about(&now)) };
        if state.is_some_and(|state| state != now) {
            let message = "The numbers changed after you opened this window. Look at the new ones, then save.";
            let error = json!({ "error": { "message": message, "code": "plot_changed" } });
            return Err(Reply {
                body: error.to_string().into(),
                ..Reply::error(StatusCode::CONFLICT, "")
            });
        }
        let text = self.file(file).map_err(|error| refused(&error))?;
        Ok(json!({ "file": text }))
    }

    /// What the window shows, and the file with the same numbers. So a person can save what they see
    /// also when the data changes all the time.
    pub fn renewed(&self, file: FileKind) -> Step<Json> {
        let text = self.file(file).map_err(|error| refused(&error))?;
        let mut answer = self.about(&self.state());
        answer["file"] = text.into();
        Ok(answer)
    }

    fn about(&self, state: &str) -> Json {
        let shape = &self.shape;
        let columns = shape.table(Numbers::Shown).columns;
        let name = |end: &str| lobster_plot::file_name(&shape.title, end);
        let (embed, picture) = if self.is_solid {
            (lobster_plot::solid_embed_code(shape), Json::Null)
        } else {
            let size = (f64::from(SVG.0), f64::from(SVG.1));
            (lobster_plot::embed_code(shape), form::drawing(shape, size, true))
        };
        json!({
            "title": shape.title,
            // The names of all fields in the files, for the person to read before the export.
            "fields": columns.iter().map(|column| column.name.as_str()).collect::<Json>(),
            "names": { "png": name("png"), "svg": name("svg"), "html": name("html"), "csv": name("csv") },
            // The page shows it before the export, and paints the PNG file from it.
            "picture": picture,
            "embed": embed,
            "note": Numbers::Exact.note(),
            "warning": shape.warning(),
            "state": state,
        })
    }

    fn file(&self, kind: FileKind) -> Result<String, InputError> {
        let (shape, today) = (&self.shape, self.zone.today());
        match kind {
            FileKind::Svg => lobster_plot::svg(shape, SVG.0, SVG.1),
            FileKind::Html if self.is_solid => lobster_plot::solid_page(shape, today),
            FileKind::Html => lobster_plot::page(shape, today),
            FileKind::Shown => shape.table(Numbers::Shown).csv(),
            FileKind::Exact => shape.table(Numbers::Exact).csv(),
        }
    }

    /// A short text that is another one when the chart is another one.
    fn state(&self) -> String {
        let mut hash = Hash(DefaultHasher::new());
        // This writer has no errors.
        let _ = write!(hash, "{:?}", self.shape);
        format!("{:016x}", hash.0.finish())
    }
}

struct Hash(DefaultHasher);

impl Write for Hash {
    fn write_str(&mut self, part: &str) -> fmt::Result {
        self.0.write(part.as_bytes());
        Ok(())
    }
}

/// The settings or the source do not fit the data of the person, or the answer would be too large.
pub fn refused(error: &InputError) -> Reply {
    let status = StatusCode::UNPROCESSABLE_ENTITY;
    let mut body = json!({ "error": form::refusal(error) });
    body["error"]["code"] = "plot_refused".into();
    Reply { body: body.to_string().into(), ..Reply::error(status, "") }
}
