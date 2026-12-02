//! The `lingojet` command (feature `cli`).

use std::io::Read;
use std::path::PathBuf;
use std::process::ExitCode;

use lingojet::cache::Cache;
use lingojet::crawl::{crawl, decode, origin_of, Fetched};
use lingojet::engine::Translation;
use lingojet::fetch::NetworkFetch;
use lingojet::loader::load_translation;
use lingojet::site::{translate_site, Remote, SiteOptions};

mod text;

const USAGE: &str = "\
Translate websites and text into other languages, on this machine.

Usage:
  lingojet translate --from <lang> --to <lang> [text...]   (lingojet translate --help)
  lingojet models list|available|add|remove                (lingojet models --help)
  lingojet site <dir> --from <lang> --to <lang,lang,...> [options]
  lingojet site <url> --from <lang> --to <lang,lang,...> --out <dir> [options]

A built site (a folder): writes <dir>/<lang>/ for each language, with the
same pages translated.

A live site (an address, whatever made it: WordPress, another CMS, a site
built with AI): reads its pages (from its home page, its sitemap and its
links, never what robots.txt keeps robots out of), then writes <out>/<lang>/
for each language, a copy ready to be served at its own address (--target):
links lead to the translated pages, images and styles stay on the site.

Options:
  --from <lang>       The language the site is written in (fr, en, de...)
  --to <langs>        The languages to translate it into, comma-separated
  --site-url <url>    The address of the site (https://example.com): adds the
                      links between languages search engines read (hreflang)
  --base <path>       The path the site is served under, if not the root (/docs)
  --memory <dir>      The translation memory and corrections [default: .lingojet]
  --threads <n>       CPU cores to use [default: all]
  --out <dir>         Live site: where the copies go [default: lingojet-site]
  --target <url>      Live site: the address of a copy, {lang} for its language
                      [default: https://{lang}.<the site's host>]
  --max-pages <n>     Live site: pages read at most [default: 2000]
  --no-switch         No language switch: by default, the translated pages
                      show one (and so do the originals, with --site-url),
                      and a visitor whose browser asks for a language the
                      site has goes to it, once
  --switch-style <s>  The switch shows names (default), flags, or both
  --switch-flags <f>  The country of a flag, where the default does not
                      suit: en:us,pt:br
  -h, --help          Show this help
  -V, --version       Show the version

Models are downloaded once, from Lingojet's mirror of Mozilla's models,
into the user cache folder (Mozilla's servers when the mirror is down).";

struct Args {
    /// A folder, or a live site's address.
    dir: String,
    out: PathBuf,
    target: Option<String>,
    max_pages: usize,
    switch: bool,
    switch_style: String,
    switch_flags: String,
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
    let mut out = PathBuf::from("lingojet-site");
    let mut target = None;
    let mut max_pages = 2000;
    let mut switch = true;
    let mut switch_style = "names".to_string();
    let mut switch_flags = String::new();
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
            "--out" => out = PathBuf::from(value("--out")?),
            "--no-switch" => switch = false,
            "--switch-style" => switch_style = value("--switch-style")?,
            "--switch-flags" => switch_flags = value("--switch-flags")?,
            "--target" => target = Some(value("--target")?),
            "--max-pages" => {
                max_pages = value("--max-pages")?
                    .parse()
                    .map_err(|_| "--max-pages needs a number".to_string())?
            }
            flag if flag.starts_with('-') => return Err(format!("unknown option {flag:?}")),
            path if dir.is_none() => dir = Some(path.to_string()),
            extra => return Err(format!("unexpected argument {extra:?}")),
        }
    }
    Ok(Args {
        dir: dir.ok_or("the folder or address of the site is missing")?,
        out,
        target,
        max_pages,
        switch,
        switch_style,
        switch_flags,
        from: from.ok_or("--from is missing")?,
        to: to.ok_or("--to is missing")?,
        site_url,
        base,
        memory,
        threads,
    })
}

/// The largest page read, in bytes.
const MAX_PAGE_BYTES: u64 = 20 * 1024 * 1024;

/// Where the pages of a live site are kept between runs: in the memory
/// folder, under its host (anything but letters, digits, `.` and `-` as `_`).
fn source_dir(memory: &std::path::Path, origin: &str) -> PathBuf {
    let host: String = origin
        .split("://")
        .nth(1)
        .unwrap_or(origin)
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    let host = if host.starts_with('.') {
        format!("_{host}")
    } else {
        host
    };
    memory.join("source").join(host)
}

/// Fetch an address: `None` for a missing page (4xx), an error otherwise.
fn get(agent: &ureq::Agent, url: &str) -> Result<Option<Fetched>, String> {
    match agent.get(url).call() {
        Ok(response) => {
            let final_url = response.get_url().to_string();
            let content_type = response.content_type().to_string();
            if !content_type.contains("html")
                && !content_type.contains("xml")
                && !content_type.contains("text/plain")
            {
                return Ok(None);
            }
            let charset = response.header("content-type").unwrap_or("").to_string();
            let mut bytes = Vec::new();
            response
                .into_reader()
                .take(MAX_PAGE_BYTES + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| format!("{url}: {error}"))?;
            if bytes.len() as u64 > MAX_PAGE_BYTES {
                return Err(format!(
                    "{url}: larger than {} MB",
                    MAX_PAGE_BYTES / 1024 / 1024
                ));
            }
            Ok(Some(Fetched {
                url: final_url,
                content_type,
                body: decode(&bytes, &charset),
            }))
        }
        Err(ureq::Error::Status(code, _)) if (400..500).contains(&code) => Ok(None),
        Err(error) => Err(format!("{url}: {error}")),
    }
}

/// Read the live site at `args.dir` into the memory folder: the site, and
/// the folder its pages are in.
fn read_live_site(args: &Args, origin: &str) -> Result<(Remote, PathBuf), String> {
    let agent = ureq::AgentBuilder::new()
        .user_agent(concat!(
            "lingojet/",
            env!("CARGO_PKG_VERSION"),
            " (+https://github.com/Soflutionltd/lingojet)"
        ))
        .timeout(std::time::Duration::from_secs(30))
        .build();
    let host = origin.split("://").nth(1).unwrap_or(origin);
    let target = args
        .target
        .clone()
        .unwrap_or_else(|| format!("https://{{lang}}.{host}"));
    if !target.contains("{lang}") {
        return Err(format!("--target must hold {{lang}}: {target:?}"));
    }
    eprintln!("reading {}", args.dir);
    // Kept under the address asked for, even when the site moves to another.
    let dir = source_dir(&args.memory, origin);
    let crawled = crawl(
        &args.dir,
        args.max_pages,
        &dir,
        &|url| get(&agent, url),
        &|line| eprintln!("{line}"),
    )?;
    Ok((
        Remote {
            origin: crawled.origin,
            target,
            pages: crawled.pages,
            aliases: crawled.aliases,
            former: crawled.former,
            out: args.out.clone(),
        },
        dir,
    ))
}

pub(crate) fn with_threads(translation: Translation, threads: usize) -> Translation {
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
    let command = args.first().map(String::as_str);
    if let Some((run, usage)) = match command {
        Some("translate") => Some((
            text::translate as fn(&[String]) -> Result<(), String>,
            text::TRANSLATE_USAGE,
        )),
        Some("models") => Some((
            text::models as fn(&[String]) -> Result<(), String>,
            text::MODELS_USAGE,
        )),
        _ => None,
    } {
        let rest = &args[1..];
        if rest.iter().any(|arg| arg == "-h" || arg == "--help") {
            println!("{usage}");
            return ExitCode::SUCCESS;
        }
        return match run(rest) {
            Ok(()) => ExitCode::SUCCESS,
            Err(error) => {
                eprintln!("lingojet: {error}");
                ExitCode::FAILURE
            }
        };
    }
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
    let remote = match origin_of(&args.dir) {
        Some(origin) => match read_live_site(&args, &origin) {
            Ok(remote) => Some(remote),
            Err(error) => {
                eprintln!("lingojet: {error}");
                return ExitCode::FAILURE;
            }
        },
        None => None,
    };
    let (remote, dir) = match remote {
        Some((remote, dir)) => (Some(remote), dir),
        None => (None, PathBuf::from(&args.dir)),
    };
    let options = SiteOptions {
        dir,
        from: args.from,
        to: args.to,
        site_url: args.site_url,
        base: args.base,
        memory_dir: args.memory,
        remote,
        switch: args.switch,
        switch_style: args.switch_style,
        switch_flags: args.switch_flags,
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
