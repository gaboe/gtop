//! The COMMAND cell's text as `crates/gtop-model/src/command_display.rs` made it at
//! 42a36e2 (`git show 42a36e2:crates/gtop-model/src/command_display.rs`, the code
//! above its tests, copied as it was), for the cost test to run on the path of
//! 42a36e2: the row made it for each row in view, from the `HOME` it read.

/// A command line, split for the table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandDisplay {
    /// The program's file name. A bundle keeps its suffix, as `System Settings.app`.
    pub program: String,
    /// Where the program lives: its outer app, or its folder.
    pub origin: Option<String>,
    /// The arguments, with the home folder as `~`, long paths and ids shortened.
    pub args: String,
}

/// Paths longer than this many characters are shortened.
const SHORT_PATH: usize = 32;

/// Folders of system programs. A program there names no origin.
const SYSTEM_DIRS: [&str; 6] = [
    "/usr/",
    "/System/",
    "/Library/",
    "/sbin/",
    "/bin/",
    "/Applications/",
];

impl CommandDisplay {
    /// Splits one process. Some processes have no argv: then the words of the
    /// command line stand in for it.
    pub fn new(argv: &[String], command: &str, home: &str) -> Self {
        let words: Vec<String>;
        let argv = if argv.is_empty() {
            words = command.split_whitespace().map(str::to_owned).collect();
            words.as_slice()
        } else {
            argv
        };
        let Some((path, arguments)) = argv.split_first() else {
            return Self::default();
        };
        let (program, origin) = program_and_origin(path, home);
        let args = arguments
            .iter()
            .map(|argument| argument_text(argument, home))
            .collect::<Vec<_>>()
            .join(" ");
        Self {
            program,
            origin,
            args,
        }
    }

    /// The text after the program: the origin, then the arguments.
    pub fn rest(&self) -> String {
        let mut rest = String::new();
        if let Some(origin) = &self.origin {
            rest.push_str(" · ");
            rest.push_str(origin);
        }
        if !self.args.is_empty() {
            rest.push_str("  ");
            rest.push_str(&self.args);
        }
        rest
    }

    /// The whole cell text on one line.
    pub fn plain(&self) -> String {
        format!("{}{}", self.program, self.rest())
    }
}

fn is_bundle(part: &str) -> bool {
    [".app", ".appex", ".xpc"]
        .iter()
        .any(|suffix| part.ends_with(suffix))
}

/// The program's name, and where it lives. A program inside a bundle is named
/// by the bundle, and its origin is the outer `.app` when there is one.
fn program_and_origin(path: &str, home: &str) -> (String, Option<String>) {
    let parts: Vec<&str> = path.split('/').collect();
    let bundle = (0..parts.len().saturating_sub(1))
        .rev()
        .find(|&i| is_bundle(parts[i]) && parts[i + 1] == "Contents");
    if let Some(i) = bundle {
        let origin = parts[..i]
            .iter()
            .find_map(|part| part.strip_suffix(".app"))
            .map(str::to_owned);
        return (parts[i].to_owned(), origin);
    }
    match path.rfind('/') {
        Some(slash) => (
            path[slash + 1..].to_owned(),
            origin_of_folder(&path[..slash], home),
        ),
        None => (path.to_owned(), None),
    }
}

fn origin_of_folder(folder: &str, home: &str) -> Option<String> {
    if folder.is_empty() || SYSTEM_DIRS.iter().any(|dir| folder.starts_with(dir)) {
        return None;
    }
    let Some(inside) = under_home(folder, home) else {
        return Some(shorten_path(folder));
    };
    let parts: Vec<&str> = inside.split('/').filter(|part| !part.is_empty()).collect();
    match parts.as_slice() {
        [".cargo", "targets", build, ..] => Some(format!("~/.cargo/targets/{build}")),
        _ => Some(shorten_path(&format!("~{inside}"))),
    }
}

/// The part of `path` below `home`, starting with its slash, or None when the
/// path is not under the home folder.
fn under_home<'a>(path: &'a str, home: &str) -> Option<&'a str> {
    if home.is_empty() {
        return None;
    }
    let rest = path.strip_prefix(home)?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
}

/// One argument as the table shows it.
fn argument_text(argument: &str, home: &str) -> String {
    if is_uuid(argument) || is_hex_run(argument) {
        return format!("{}…", &argument[..8]);
    }
    let text = match under_home(argument, home) {
        Some(inside) => format!("~{inside}"),
        None => argument.to_owned(),
    };
    if text.starts_with('/') || text.starts_with("~/") {
        shorten_path(&text)
    } else {
        text
    }
}

fn is_uuid(text: &str) -> bool {
    text.len() == 36
        && text.bytes().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn is_hex_run(text: &str) -> bool {
    text.len() >= 16 && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/// A long path keeps its first four parts and its last two: `~/.local/share/baku/…/0.7.2/bin`.
fn shorten_path(path: &str) -> String {
    let parts: Vec<&str> = path.split('/').collect();
    if path.chars().count() <= SHORT_PATH || parts.len() <= 6 {
        return path.to_owned();
    }
    format!(
        "{}/…/{}",
        parts[..4].join("/"),
        parts[parts.len() - 2..].join("/")
    )
}
