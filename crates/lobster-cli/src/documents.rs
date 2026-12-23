//! Each `lobster` command in the documents has a command, arguments and options that exist.

use std::path::Path;
use std::{fs, iter};

use clap::{CommandFactory, Parser};

use crate::Args;

/// The words of a shell line. `None` stands for the end of a command.
fn words(line: &str) -> Vec<Option<String>> {
    let (mut words, mut word, mut quote) = (Vec::new(), String::new(), None);
    for c in line.chars().chain(iter::once(' ')) {
        match (c, quote) {
            (_, Some(open)) if c == open => quote = None,
            (_, Some('\'')) => word.push(c),
            ('\'' | '"', None) => quote = Some(c),
            // A command in $( ) inside of a text is a command too.
            ('(', _) if word.ends_with('$') => (word, quote) = (String::new(), None),
            (' ' | '|' | '&' | ';' | ')' | '>', None) => {
                if !word.is_empty() {
                    words.push(Some(std::mem::take(&mut word)));
                }
                if c != ' ' {
                    words.push(None);
                }
            }
            _ => word.push(c),
        }
    }
    words
}

#[test]
fn the_commands_in_the_documents_exist() {
    let known = Args::command();
    let is_command = |name: &str| {
        known
            .get_subcommands()
            .any(|c| c.get_name() == name || c.get_all_aliases().any(|a| a == name))
    };
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let files = fs::read_dir(root.join("docs")).unwrap().map(|file| file.unwrap().path());
    let mut count = 0;
    for path in files.chain([root.join("README.md")]) {
        let Ok(text) = fs::read_to_string(&path) else { continue };
        for line in text.lines() {
            // The guides also have resources of the cloud with the name "lobster".
            let words = words(line);
            for i in 1..words.len() {
                let (Some(program), Some(command)) = (&words[i - 1], &words[i]) else { continue };
                let is_ours = ["lobster", "lobsterdb", "--"].contains(&program.as_str());
                if !is_ours || !is_command(command) {
                    continue;
                }
                let arguments = words[i..].iter().map_while(Clone::clone);
                let result =
                    Args::try_parse_from(iter::once("lobster".to_owned()).chain(arguments));
                if let Err(error) = result {
                    panic!("{}: {line}\n{error}", path.display());
                }
                count += 1;
            }
        }
    }
    assert!(count >= 20, "only {count} commands");
}
