//! The `export` command.

use std::fs::{self, OpenOptions};
use std::io::BufWriter;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use honk_core::Params;
use honk_import::{Export, FileKind, Step};

use crate::remote::{self, RemoteArgs, Task};
use crate::term;

/// Write a collection, or the result of a query, as an Excel, CSV or JSON file
#[derive(clap::Args)]
pub struct Args {
    /// The file, or the address of a server: saved:NAME, <ssh://HOST> or <http://127.0.0.1:7600>
    pub db: PathBuf,
    /// The name of a collection, or a query in HonkQuery such as 'orders | where status = "paid"'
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
    #[command(flatten)]
    remote: RemoteArgs,
}

pub fn run(args: &Args) -> Result<()> {
    let kind = match (args.format, &args.output) {
        (Some(kind), _) => kind,
        (None, Some(path)) => FileKind::of(path).unwrap_or(FileKind::JsonLines),
        (None, None) => FileKind::JsonLines,
    };
    let steps: Vec<Step> =
        args.step.iter().map(|step| Step::read(step)).collect::<Result<_, _>>()?;
    if args.output.is_none() && kind == FileKind::Excel {
        bail!("an Excel file needs a name, use --output FILE.xlsx");
    }
    if let Some(place) = args.remote.place(&args.db)? {
        let (query, output) = (args.query.as_str(), args.output.as_deref());
        let export = remote::Export { query, kind, steps: &steps, output, create };
        return remote::run(place, Task::Export(export)).map(drop);
    }
    let db = crate::open(&args.db)?;
    let export =
        Export { query: args.query.clone(), params: Params::default(), zone: None, steps, kind };
    let snapshot = db.read()?;
    let Some(path) = &args.output else {
        export.run(&snapshot, BufWriter::new(term::data()), |_| true)?;
        return Ok(());
    };
    // A wrong query must not leave an empty file.
    export.preview(&snapshot, 1)?;
    let file = create(path)?;
    let result = export.run(&snapshot, BufWriter::new(file), |_| true);
    if result.is_err() {
        // This command made the file, and a part of the data looks like all of it.
        let _ = fs::remove_file(path);
    }
    result?;
    Ok(())
}

/// Other users of the computer must not read the data.
fn create(path: &Path) -> Result<fs::File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path).with_context(|| format!("cannot create {}", path.display()))
}
