//! The `lingojet` command (feature `cli`).

use std::path::PathBuf;
use std::process::ExitCode;

use lingojet::cache::Cache;
use lingojet::engine::Translation;
use lingojet::fetch::NetworkFetch;
use lingojet::loader::load_translation;
use lingojet::site::{translate_site, SiteOptions};

const USAGE: &str = "\
Translate a built website into other languages, on this machine.

Usage:
  lingojet site <dir> --from <lang> --to <lang,lang,...> [options]

Writes <dir>/<lang>/ for each language, with the same pages translated.

Options:
  --from <lang>       The language the site is written in (fr, en, de...)
  --to <langs>        The languages to translate it into, comma-separated
  --site-url <url>    The address of the site (https://example.com): adds the
                      links between languages search engines read (hreflang)
  --base <path>       The path the site is served under, if not the root (/docs)
  --memory <dir>      The translation memory and corrections [default: .lingojet]
  --threads <n>       CPU cores to use [default: all]
  -h, --help          Show this help
  -V, --version       Show the version

Models are downloaded once, from Mozilla, into the user cache folder.";

struct Args {
    dir: PathBuf,
    from: String,
    to: Vec<String>,
    site_url: Option<String>,
    base: String,
    memory: PathBuf,
    threads: usize,
}

fn parse(args: &[String]) -> Result<Args, String> {
    let mut rest = args.iter();
    match rest.next().map(String::as_str) {
        Some("site") => {}
        Some(other) => return Err(format!("unknown command {other:?}")),
        None => return Err("no command".to_string()),
    }
    let mut dir = None;
    let mut from = None;
    let mut to = None;
    let mut site_url = None;
    let mut base = "/".to_string();
    let mut memory = PathBuf::from(".lingojet");
    let mut threads = 0;
    while let Some(arg) = rest.next() {
        let mut value = |name: &str| {
            rest.next()
                .cloned()
                .ok_or_else(|| format!("{name} needs a value"))
        };
        match arg.as_str() {
            "--from" => from = Some(value("--from")?),
            "--to" => {
                to = Some(
                    value("--to")?
                        .split(',')
                        .map(str::trim)
                        .filter(|lang| !lang.is_empty())
                        .map(str::to_string)
                        .collect::<Vec<_>>(),
                )
            }
            "--site-url" => site_url = Some(value("--site-url")?),
            "--base" => base = value("--base")?,
            "--memory" => memory = PathBuf::from(value("--memory")?),
            "--threads" => {
                threads = value("--threads")?
                    .parse()
                    .map_err(|_| "--threads needs a number".to_string())?
            }
            flag if flag.starts_with('-') => return Err(format!("unknown option {flag:?}")),
            path if dir.is_none() => dir = Some(PathBuf::from(path)),
            extra => return Err(format!("unexpected argument {extra:?}")),
        }
    }
    Ok(Args {
        dir: dir.ok_or("the folder of the site is missing")?,
        from: from.ok_or("--from is missing")?,
        to: to.ok_or("--to is missing")?,
        site_url,
        base,
        memory,
        threads,
    })
}

fn with_threads(translation: Translation, threads: usize) -> Translation {
    match translation {
        Translation::Direct(engine) => Translation::Direct(engine.with_threads(threads)),
        Translation::Pivot {
            pivot,
            first,
            second,
        } => Translation::Pivot {
            pivot,
            first: first.with_threads(threads),
            second: second.with_threads(threads),
        },
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() || args.iter().any(|arg| arg == "-h" || arg == "--help") {
        println!("{USAGE}");
        return if args.is_empty() {
            ExitCode::FAILURE
        } else {
            ExitCode::SUCCESS
        };
    }
    if args.iter().any(|arg| arg == "-V" || arg == "--version") {
        println!("lingojet {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }
    let args = match parse(&args) {
        Ok(args) => args,
        Err(error) => {
            eprintln!("lingojet: {error}\n\n{USAGE}");
            return ExitCode::FAILURE;
        }
    };
    let options = SiteOptions {
        dir: args.dir,
        from: args.from,
        to: args.to,
        site_url: args.site_url,
        base: args.base,
        memory_dir: args.memory,
    };
    let threads = args.threads;
    let fetch = NetworkFetch::new();
    let cache = Cache::locate();
    let load = |from: &str, to: &str| {
        load_translation(&fetch, &cache, from, to)
            .map(|translation| with_threads(translation, threads))
    };
    match translate_site(&options, &load, &|line| eprintln!("{line}")) {
        Ok(_) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("lingojet: {error}");
            ExitCode::FAILURE
        }
    }
}
