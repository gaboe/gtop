//! Pure process detail helpers: the kill check, path and argument text, and
//! the copyable detail sections.

use crate::model::ProcessKey;
use gtop_core::ProcessInfo;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum KillState {
    Ready,
    Confirming,
    Sending,
}

pub fn kill_completed(key: ProcessKey, processes: &[ProcessInfo]) -> bool {
    !processes
        .iter()
        .any(|process| ProcessKey::from(process) == key && process.status != "Zombie")
}

pub fn path_parts(path: &str) -> (&str, &str) {
    let path_without_trailing_slashes = path.trim_end_matches('/');
    let Some(separator) = path_without_trailing_slashes.rfind('/') else {
        return ("", path);
    };
    let filename = &path[separator + 1..];
    let directory = &path[..separator + 1];
    (directory, filename)
}

pub fn detail_arguments<'a>(argv: &'a [String], executable: &str) -> &'a [String] {
    let executable_name = executable_name(executable);
    if argv.first().is_some_and(|first| {
        first == executable || (!executable_name.is_empty() && first == executable_name)
    }) {
        &argv[1..]
    } else {
        argv
    }
}

pub fn executable_name(executable: &str) -> &str {
    path_parts(executable).1.trim_end_matches('/')
}

pub fn is_flag_argument(argument: &str) -> bool {
    argument.starts_with('-')
}

pub fn shell_arguments(arguments: &[String]) -> String {
    arguments
        .iter()
        .map(|argument| {
            if !argument.is_empty()
                && argument
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"_./:=,+-%@".contains(&byte))
            {
                argument.clone()
            } else {
                format!("'{}'", argument.replace('\'', "'\\''"))
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn command_is_duplicate(executable: &str, argv: &[String], command: &str) -> bool {
    let arguments = detail_arguments(argv, executable);
    let argv_starts_with_executable = argv.first().is_some_and(|first| {
        let executable_name = executable_name(executable);
        first == executable || (!executable_name.is_empty() && first == executable_name)
    });
    let executable_and_arguments = std::iter::once(executable)
        .chain(arguments.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join(" ");
    command == executable_and_arguments
        || (argv_starts_with_executable && command == argv.join(" "))
}

#[derive(Clone, Copy)]
pub enum DetailTextSection {
    Executable,
    Arguments,
    Command,
    Environment,
}

impl DetailTextSection {
    pub fn index(self) -> usize {
        match self {
            Self::Executable => 0,
            Self::Arguments => 1,
            Self::Command => 2,
            Self::Environment => 3,
        }
    }
}

#[cfg(test)]
mod pure_tests {
    use super::*;
    #[test]
    fn argument_rows_skip_only_an_executable_argv_zero() {
        let argv = vec![
            "/usr/local/bin/worker".to_string(),
            "--jobs".to_string(),
            "4".to_string(),
        ];
        assert_eq!(
            detail_arguments(&argv, "/usr/local/bin/worker"),
            &["--jobs", "4"]
        );
        assert!(is_flag_argument(&argv[1]));
        assert!(!is_flag_argument(&argv[2]));

        let argv = vec!["worker".to_string(), "--quiet".to_string()];
        assert_eq!(
            detail_arguments(&argv, "/usr/local/bin/worker"),
            &["--quiet"]
        );

        let argv = vec!["bin".to_string(), "--quiet".to_string()];
        assert_eq!(detail_arguments(&argv, "/usr/local/bin/"), &["--quiet"]);

        let argv = vec!["launch-wrapper".to_string(), "--quiet".to_string()];
        assert_eq!(
            detail_arguments(&argv, "/usr/local/bin/worker"),
            &["launch-wrapper", "--quiet"]
        );
        assert!(detail_arguments(&[], "/usr/local/bin/worker").is_empty());
    }

    #[test]
    fn arguments_copy_as_shell_safe_words() {
        let arguments = vec![
            "--color=always".to_string(),
            "two words".to_string(),
            "it's safe".to_string(),
            String::new(),
        ];
        assert_eq!(
            shell_arguments(&arguments),
            "--color=always 'two words' 'it'\\''s safe' ''"
        );
        assert_eq!(shell_arguments(&[]), "");
    }

    #[test]
    fn command_visibility_collapses_duplicate_process_strings() {
        let argv = vec!["worker".to_string(), "--jobs".to_string(), "4".to_string()];
        assert!(command_is_duplicate(
            "/usr/bin/worker",
            &argv,
            "worker --jobs 4"
        ));
        assert!(command_is_duplicate(
            "/usr/bin/worker",
            &argv,
            "/usr/bin/worker --jobs 4"
        ));
        assert!(!command_is_duplicate(
            "/usr/bin/worker",
            &argv,
            "renamed-process --jobs 4"
        ));
        let renamed_argv = vec![
            "renamed-process".to_string(),
            "--jobs".to_string(),
            "4".to_string(),
        ];
        assert!(!command_is_duplicate(
            "/usr/bin/worker",
            &renamed_argv,
            "renamed-process --jobs 4"
        ));
    }

    #[test]
    fn path_parts_preserve_all_source_text() {
        for path in ["/opt/a very long directory/bin/worker", "/usr/local/", "/"] {
            let (directory, filename) = path_parts(path);
            assert_eq!(format!("{directory}{filename}"), path);
        }
    }

    #[test]
    fn kill_completion_accepts_exit_zombie_and_reused_pid() {
        let mut snapshot = crate::test_data::snapshot();
        let key = ProcessKey::from(&snapshot.processes[0]);
        assert!(!kill_completed(key, &snapshot.processes));
        std::sync::Arc::make_mut(&mut snapshot.processes)[0].status = "Zombie".into();
        assert!(kill_completed(key, &snapshot.processes));
        std::sync::Arc::make_mut(&mut snapshot.processes)[0].status = "Running".into();
        std::sync::Arc::make_mut(&mut snapshot.processes)[0].start_time += 1;
        assert!(kill_completed(key, &snapshot.processes));
        std::sync::Arc::make_mut(&mut snapshot.processes).clear();
        assert!(kill_completed(key, &snapshot.processes));
    }
}
