//! The `export` command.

use std::fs::{self, OpenOptions};
use std::io::{self, BufWriter};
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use lobster_import::{Export, FileKind, Step};

use crate::term;

/// Write a collection, or the result of a query, as an Excel, CSV or JSON file
#[derive(clap::Args)]
pub struct Args {
    db: PathBuf,
    /// The name of a collection, or a query such as 'orders | where status = "paid"'
    query: String,
    /// Write to this file, which must not exist, and not to the standard output
    #[arg(short, long)]
    output: Option<PathBuf>,
    /// The kind of file: xlsx, csv, json or jsonl. The default is the end of the file name, or jsonl
    #[arg(short, long)]
    format: Option<FileKind>,
    /// Change the data first, for example --step 'drop notes'. The database does not change
    #[arg(long)]
    step: Vec<String>,
}

pub fn run(args: &Args) -> Result<()> {
    let db = crate::open(&args.db)?;
    let kind = match (args.format, &args.output) {
        (Some(kind), _) => kind,
        (None, Some(path)) => FileKind::of(path).unwrap_or(FileKind::JsonLines),
        (None, None) => FileKind::JsonLines,
    };
    let steps: Vec<Step> =
        args.step.iter().map(|step| Step::read(step)).collect::<Result<_, _>>()?;
    let export = Export { query: args.query.clone(), steps, kind };
    let snapshot = db.read()?;
    let Some(path) = &args.output else {
        if kind == FileKind::Excel {
            bail!("an Excel file needs a name, use --output FILE.xlsx");
        }
        export.run(&snapshot, BufWriter::new(term::data()), |_| true)?;
        return Ok(());
    };
    // A wrong query must not leave an empty file.
    export.preview(&snapshot, 1)?;
    let file = create(path).with_context(|| format!("cannot create {}", path.display()))?;
    let result = export.run(&snapshot, BufWriter::new(file), |_| true);
    if result.is_err() {
        // This command made the file, and a part of the data looks like all of it.
        let _ = fs::remove_file(path);
    }
    result?;
    Ok(())
}

/// Other users of the computer must not read the data.
fn create(path: &Path) -> io::Result<fs::File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}
