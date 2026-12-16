//! The COMMAND cell's text: the program name first, then where the program
//! lives, then its shortened arguments. The full command line stays on the row.

use std::borrow::Cow;

/// A command line, split for the table.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandDisplay {
    /// The program's file name. A bundle keeps its suffix, as `System Settings.app`.
    pub program: String,
    /// Where the program lives: its outer app, or its folder.
    pub origin: Option<String>,
    /// The arguments, with the home folder as `~`, long paths and ids shortened.
    pub args: String,
    /// What the COMMAND sort compares, made once with the display: the program in
    /// lower case (the NAME column ignores case too), then the origin, then the
    /// arguments, each ended by a NUL, so one comparison orders the cells.
    pub sort_key: String,
}

/// Paths longer than this many characters are shortened.
const SHORT_PATH: usize = 32;

/// Folders of system programs. A program there names no origin.
const SYSTEM_DIRS: [&str; 6] = [
    "/usr",
    "/System",
    "/Library",
    "/sbin",
    "/bin",
    "/Applications",
];

/// The bundle folders a program can sit in, each with the folder that follows it.
const BUNDLES: [&str; 3] = [".app/Contents/", ".appex/Contents/", ".xpc/Contents/"];

impl CommandDisplay {
    /// Splits one process. Some processes have no argv: then the words of the
    /// command line stand in for it, and with no command either the process
    /// `name` is the program.
    pub fn new(argv: &[String], command: &str, name: &str, home: &str) -> Self {
        let words: Vec<String>;
        let argv = if argv.is_empty() {
            words = command.split_whitespace().map(str::to_owned).collect();
            words.as_slice()
        } else {
            argv
        };
        let Some((path, arguments)) = argv.split_first() else {
            return Self {
                program: name.to_owned(),
                sort_key: sort_key(name, None, ""),
                ..Self::default()
            };
        };
        let (program, origin) = program_and_origin(path, home);
        let args = arguments
            .iter()
            .map(|argument| argument_text(argument, home))
            .collect::<Vec<_>>()
            .join(" ");
        Self {
            sort_key: sort_key(&program, origin.as_deref(), &args),
            program,
            origin,
            args,
        }
    }

    /// How the COMMAND sort orders two cells: the program name, ignoring case,
    /// then the text the cell shows after it (its origin, then its arguments).
    pub fn sort_order(&self, other: &Self) -> std::cmp::Ordering {
        self.sort_key.cmp(&other.sort_key)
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

fn sort_key(program: &str, origin: Option<&str>, args: &str) -> String {
    let mut key: String = program.chars().flat_map(char::to_lowercase).collect();
    key.push('\0');
    key.push_str(origin.unwrap_or(""));
    key.push('\0');
    key.push_str(args);
    key
}

/// The innermost bundle of a program path, by byte ranges of the path.
struct Bundle {
    /// Where the bundle's folder name starts.
    start: usize,
    /// Where its extension ends.
    end: usize,
    /// Where its folder name's extension starts.
    extension: usize,
}

impl Bundle {
    /// The bundle's folder name, `Foo.app`.
    fn name<'a>(&self, path: &'a str) -> &'a str {
        &path[self.start..self.end]
    }

    /// The executable's file name when the path goes on past `Contents/`.
    fn executable<'a>(&self, path: &'a str) -> Option<&'a str> {
        let file = path.rsplit('/').next()?;
        (path.len() > self.end + "/Contents/".len() && !file.is_empty()).then_some(file)
    }

    /// An app is named by its executable (`Worker.app`); an extension or XPC
    /// service by its folder (`Intents.appex`).
    fn program<'a>(&self, path: &'a str) -> Cow<'a, str> {
        let name = self.name(path);
        if &path[self.extension..self.end] != ".app" {
            return Cow::Borrowed(name);
        }
        match self.executable(path) {
            Some(file) if file != &name[..name.len() - ".app".len()] => {
                Cow::Owned(format!("{file}.app"))
            }
            _ => Cow::Borrowed(name),
        }
    }
}

/// The innermost bundle `path` runs from, when it runs from one.
fn bundle_of(path: &str) -> Option<Bundle> {
    BUNDLES
        .iter()
        .filter_map(|suffix| {
            let at = path.rfind(suffix)?;
            Some((at, suffix.len() - "/Contents/".len()))
        })
        .max_by_key(|(at, _)| *at)
        .map(|(extension, length)| {
            let start = path[..extension].rfind('/').map_or(0, |slash| slash + 1);
            Bundle {
                start,
                end: extension + length,
                extension,
            }
        })
}

/// The program's name, and where it lives. A program inside a bundle is named
/// by the bundle or its executable, and its origin is the app around it.
fn program_and_origin(path: &str, home: &str) -> (String, Option<String>) {
    if let Some(bundle) = bundle_of(path) {
        let program = bundle.program(path).into_owned();
        let outer = path[..bundle.start].find(".app/").map(|end| {
            let name = &path[..end];
            name.rsplit('/').next().unwrap_or(name).to_owned()
        });
        let stem = || {
            let name = bundle.name(path);
            name.strip_suffix(".app").map(str::to_owned)
        };
        let origin = outer.or_else(|| {
            stem().filter(|stem| program.strip_suffix(".app").is_some_and(|p| p != stem))
        });
        return (program, origin);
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
    let in_system = SYSTEM_DIRS.iter().any(|dir| {
        folder
            .strip_prefix(dir)
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    });
    if folder.is_empty() || in_system {
        return None;
    }
    let Some(inside) = under_home(folder, home) else {
        return Some(shorten_origin(folder));
    };
    let parts: Vec<&str> = inside.split('/').filter(|part| !part.is_empty()).collect();
    match parts.as_slice() {
        [".cargo", "targets", build, ..] => Some(format!("~/.cargo/targets/{build}")),
        _ => Some(shorten_origin(&format!("~{inside}"))),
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
        shorten_argument_path(&text)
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

/// A long origin keeps its first four parts and its last two: `~/.local/share/baku/…/0.7.2/bin`.
fn shorten_origin(path: &str) -> String {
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

/// A long path argument keeps its first part and its last two: `/Users/…/src/main.rs`,
/// `~/…/src/main.rs`. A path with nothing to leave out stays whole.
fn shorten_argument_path(path: &str) -> String {
    if path.chars().count() <= SHORT_PATH {
        return path.to_owned();
    }
    let parts: Vec<&str> = path.split('/').collect();
    // An absolute path starts with an empty part; its first part is the next one.
    let first = if parts[0].is_empty() { 2 } else { 1 };
    if parts.len() < first + 3 {
        return path.to_owned();
    }
    let lead = parts[..first].join("/");
    format!("{lead}/…/{}", parts[parts.len() - 2..].join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn split(argv: &[&str], command: &str) -> CommandDisplay {
        let argv: Vec<String> = argv.iter().map(|word| (*word).to_owned()).collect();
        CommandDisplay::new(&argv, command, "fallback", "/Users/u")
    }

    #[test]
    fn a_baku_daemon_names_its_folder_under_home() {
        let shown = split(
            &["/Users/u/.local/share/baku/versions/0.7.2/bin/ba-daemon"],
            "",
        );
        assert_eq!(shown.program, "ba-daemon");
        assert_eq!(
            shown.origin.as_deref(),
            Some("~/.local/share/baku/…/0.7.2/bin")
        );
        assert_eq!(shown.args, "");
    }

    #[test]
    fn a_system_app_keeps_its_bundle_name_and_no_origin() {
        let shown = split(
            &["/System/Applications/System Settings.app/Contents/MacOS/System Settings"],
            "",
        );
        assert_eq!(shown.program, "System Settings.app");
        assert_eq!(shown.origin, None);
    }

    #[test]
    fn a_helper_app_names_its_outer_app_as_origin() {
        let shown = split(
            &["/Applications/OrbStack.app/Contents/Frameworks/OrbStack Helper.app/Contents/MacOS/OrbStack Helper"],
            "",
        );
        assert_eq!(shown.program, "OrbStack Helper.app");
        assert_eq!(shown.origin.as_deref(), Some("OrbStack"));
    }

    #[test]
    fn a_cargo_build_script_names_its_target_folder() {
        let shown = split(
            &["/Users/u/.cargo/targets/gtop-c3fa180d/debug/build/gtop-nsh-668ac479/out/x"],
            "",
        );
        assert_eq!(shown.program, "x");
        assert_eq!(
            shown.origin.as_deref(),
            Some("~/.cargo/targets/gtop-c3fa180d")
        );
    }

    #[test]
    fn a_session_id_is_cut_and_the_words_stay() {
        let shown = split(
            &[
                "claude",
                "--resume",
                "2190b188-3119-4a5e-847d-132ee388692f",
                "Herdr",
            ],
            "",
        );
        assert_eq!(shown.program, "claude");
        assert_eq!(shown.origin, None);
        assert_eq!(shown.args, "--resume 2190b188… Herdr");
    }

    #[test]
    fn a_system_daemon_has_no_origin() {
        let shown = split(&["/usr/libexec/trustd", "--agent"], "");
        assert_eq!(shown.program, "trustd");
        assert_eq!(shown.origin, None);
        assert_eq!(shown.args, "--agent");
    }

    #[test]
    fn an_extension_keeps_its_suffix() {
        let shown = split(
            &["/System/Library/ExtensionKit/Extensions/SiriSetupSettingsIntents.appex/Contents/MacOS/SiriSetupSettingsIntents"],
            "",
        );
        assert_eq!(shown.program, "SiriSetupSettingsIntents.appex");
        assert_eq!(shown.origin, None);
    }

    #[test]
    fn a_process_without_argv_shows_its_command() {
        let shown = split(&[], "kernel_task");
        assert_eq!(shown.program, "kernel_task");
        assert_eq!(shown.origin, None);
        assert_eq!(shown.plain(), "kernel_task");
    }

    #[test]
    fn a_process_with_no_argv_and_no_command_shows_its_name() {
        let shown = split(&[], "");
        assert_eq!(shown.program, "fallback");
        assert_eq!(shown.origin, None);
        assert_eq!(shown.plain(), "fallback");
    }

    #[test]
    fn a_program_directly_in_a_system_folder_has_no_origin() {
        assert_eq!(split(&["/bin/ls", "-l"], "").origin, None);
        assert_eq!(split(&["/sbin/launchd"], "").origin, None);
        assert_eq!(split(&["/usr/bin/awk"], "").origin, None);
        // A folder that only starts with the same letters is not a system folder.
        assert_eq!(
            split(&["/binary/tool"], "").origin.as_deref(),
            Some("/binary")
        );
    }

    #[test]
    fn an_app_with_another_executable_name_shows_the_executable_and_the_app() {
        let shown = split(&["/Applications/Outer.app/Contents/MacOS/Worker"], "");
        assert_eq!(shown.program, "Worker.app");
        assert_eq!(shown.origin.as_deref(), Some("Outer"));
    }

    #[test]
    fn a_long_path_argument_keeps_its_first_part_and_last_two() {
        let shown = split(
            &[
                "tool",
                "/Users/u/work/projects/gtop/crates/gtop-nsh/src/main.rs",
                "/Users/u/work/projects/gtop/crates/gtop-nsh/src",
                "/tmp/abcdefghijklmnopqrstuvwxyz0123456789",
            ],
            "",
        );
        assert_eq!(
            shown.args,
            "~/…/src/main.rs ~/…/gtop-nsh/src /tmp/abcdefghijklmnopqrstuvwxyz0123456789"
        );
        let outside = split(
            &["tool", "/opt/homebrew/Cellar/foo/1.0.0/lib/libfoo.dylib"],
            "",
        );
        assert_eq!(outside.args, "/opt/…/lib/libfoo.dylib");
    }

    #[test]
    fn a_short_path_argument_stays_whole() {
        let shown = split(&["tool", "/Users/u/src/a.rs"], "");
        assert_eq!(shown.args, "~/src/a.rs");
    }

    #[test]
    fn the_sort_orders_by_program_then_by_the_text_the_cell_shows() {
        let shown = |argv: &[&str]| split(argv, "");
        // The program first, ignoring case.
        assert_eq!(
            shown(&["/bin/Zsh"]).sort_order(&shown(&["/usr/bin/awk", "-f"])),
            std::cmp::Ordering::Greater
        );
        // The same program: the origin, then the arguments the cell shows.
        let (a, b) = (shown(&["/opt/a/tool", "-z"]), shown(&["/opt/b/tool", "-a"]));
        assert_eq!(a.sort_order(&b), std::cmp::Ordering::Less);
        let (low, high) = (shown(&["/usr/bin/tool", "-a"]), shown(&["/bin/tool", "-z"]));
        assert_eq!(low.sort_order(&high), std::cmp::Ordering::Less);
    }

    #[test]
    fn the_plain_text_joins_program_origin_and_arguments() {
        let shown = split(&["/opt/homebrew/bin/tool", "--home=/Users/u/src"], "");
        assert_eq!(shown.origin.as_deref(), Some("/opt/homebrew/bin"));
        assert_eq!(
            shown.plain(),
            "tool · /opt/homebrew/bin  --home=/Users/u/src"
        );
    }
}
