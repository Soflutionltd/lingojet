//! `lingojet translate` and `lingojet models`: translate text on this machine,
//! and manage the downloaded models. Made for scripts and plugins (a
//! Lightroom plugin through `LrTasks.execute`, a shell pipeline...).

use std::io::{IsTerminal, Read, Write};
use std::path::PathBuf;

use lingojet::cache::Cache;
use lingojet::fetch::NetworkFetch;
use lingojet::loader::{ensure_route_files, load_translation};
use lingojet::remote::{fetch_records, pairs};

pub const TRANSLATE_USAGE: &str = "\
Usage:
  lingojet translate --from <lang> --to <lang> [options] [text...]

Translates the text given, or else what comes on standard input, line by
line (empty lines kept), and writes the translation on standard output.

Options:
  --from <lang>     The language of the text (en, fr, de...)
  --to <lang>       The language to translate it into
  --html            The input is HTML: tags, links and attributes are kept
  --threads <n>     CPU cores to use [default: all]
  --cache <dir>     Where models are kept [default: the user cache folder]";

pub const MODELS_USAGE: &str = "\
Usage:
  lingojet models list [--cache <dir>]           The downloaded models
  lingojet models available                      The pairs that can be downloaded
  lingojet models add <from> <to> [--cache <dir>]  Download a pair (both models
                                                 of a pair without English)
  lingojet models remove <name> [--cache <dir>]  Delete a downloaded model (en-fr)";

/// The cache folder: `--cache`, or the user cache folder.
fn cache_from(cache: Option<String>) -> Cache {
    let cache = cache.map_or_else(Cache::locate, |dir| Cache::with_root(PathBuf::from(dir)));
    cache.with_progress(std::io::stderr().is_terminal())
}

pub fn translate(args: &[String]) -> Result<(), String> {
    let mut rest = args.iter();
    let (mut from, mut to, mut cache) = (None, None, None);
    let (mut html, mut threads) = (false, 0usize);
    let mut words: Vec<String> = Vec::new();
    while let Some(arg) = rest.next() {
        // After `--`, everything is text, even what starts with `--`.
        if arg == "--" {
            words.extend(rest.by_ref().cloned());
            break;
        }
        let mut value = |name: &str| {
            rest.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--from" => from = Some(value("--from")?),
            "--to" => to = Some(value("--to")?),
            "--cache" => cache = Some(value("--cache")?),
            "--html" => html = true,
            "--threads" => {
                threads = value("--threads")?
                    .parse()
                    .map_err(|_| "--threads needs a number".to_string())?
            }
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag:?}")),
            word => words.push(word.to_string()),
        }
    }
    let from = from.ok_or("--from is missing")?;
    let to = to.ok_or("--to is missing")?;
    let input = if words.is_empty() {
        let mut input = String::new();
        std::io::stdin()
            .read_to_string(&mut input)
            .map_err(|error| format!("standard input: {error}"))?;
        input
    } else {
        words.join(" ")
    };
    let translation = load_translation(&NetworkFetch::new(), &cache_from(cache), &from, &to)?;
    let translation = crate::with_threads(translation, threads);
    let output = if html {
        lingojet::html::translate_html(&translation, input.trim_end(), &to)?
    } else {
        // Line by line, all lines together (faster), empty lines kept as they are.
        let lines: Vec<&str> = input.lines().collect();
        let filled: Vec<&str> = lines
            .iter()
            .copied()
            .filter(|line| !line.trim().is_empty())
            .collect();
        let mut translated = translation.translate_texts(&filled).into_iter();
        lines
            .iter()
            .map(|line| {
                if line.trim().is_empty() {
                    String::new()
                } else {
                    translated.next().unwrap_or_default()
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let mut stdout = std::io::stdout().lock();
    writeln!(stdout, "{output}").map_err(|error| format!("standard output: {error}"))
}

pub fn models(args: &[String]) -> Result<(), String> {
    let mut cache = None;
    let mut words: Vec<&str> = Vec::new();
    let mut rest = args.iter();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--cache" => cache = Some(rest.next().cloned().ok_or("--cache needs a value")?),
            flag if flag.starts_with("--") => return Err(format!("unknown option {flag:?}")),
            word => words.push(word),
        }
    }
    let cache = cache_from(cache);
    let mut stdout = std::io::stdout().lock();
    let mut say = |line: String| {
        writeln!(stdout, "{line}").map_err(|error| format!("standard output: {error}"))
    };
    match words.as_slice() {
        ["list"] => {
            if !cache.root().exists() {
                return Ok(());
            }
            for pair in cache.list_cached()? {
                say(format!(
                    "{}\t{:.1} MB",
                    pair.name,
                    pair.bytes as f64 / 1_000_000.0
                ))?;
            }
            Ok(())
        }
        ["available"] => {
            for (from, to) in pairs(&fetch_records(&NetworkFetch::new())?) {
                say(format!("{from}-{to}"))?;
            }
            Ok(())
        }
        ["add", from, to] => {
            let (_, files) = ensure_route_files(&NetworkFetch::new(), &cache, from, to)?;
            for file in files {
                let dir = file
                    .model
                    .parent()
                    .map(|dir| dir.display().to_string())
                    .unwrap_or_default();
                say(format!("ready: {dir}"))?;
            }
            Ok(())
        }
        ["remove", name] => match cache.remove_pair(name)? {
            true => say(format!("removed {name}")),
            false => Err(format!("{name} is not downloaded")),
        },
        _ => Err(format!("unexpected arguments {words:?}\n\n{MODELS_USAGE}")),
    }
}
