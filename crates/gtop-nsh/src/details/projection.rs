use super::*;
use crate::{palette_panel::format_hex, tsx};

#[derive(Debug, Clone, PartialEq, Props)]
pub struct DetailChildren {
    /// The content drawn by the process details screen.
    #[prop(lazy)]
    pub children: Prop<Children>,
}

/// The panel chrome and the native resize band.
#[component]
pub fn DetailsFrame(props: DetailChildren) -> impl IntoElement {
    panel::frame(&tsx::details_state(), props.children)
}

/// One scroll view and one text selection for the entire body.
#[component]
pub fn DetailsBody(props: DetailChildren) -> impl IntoElement {
    let details = tsx::details_state();
    let tokens = details.model.tokens;
    let selection = details.selection;
    cleanup(move || selection.set(String::new()));
    scroll()
        .test_id("detail-body")
        .element_ref(&details.body)
        .flex_1()
        .min_h(px(0.0))
        .selectable(true)
        .select_none()
        .selection_color(move || Hsla::from(rgb(tokens.get().selection)))
        .on_text_selection_change(move |event: &TextSelectionEvent| {
            selection.set(event.text.clone());
        })
        .child(props.children)
}

/// The live CPU well.
#[component]
pub fn DetailsCpu() -> impl IntoElement {
    let details = tsx::details_state();
    if let Some(key) = details.key.get_untracked() {
        cpu_section(&details, key).into_element()
    } else {
        view().hidden().into_element()
    }
}

/// The process analysis and its history graphs.
#[component]
pub fn DetailsAnalysis() -> impl IntoElement {
    analysis_section(&tsx::details_state())
}

/// The live readings of the process.
#[component]
pub fn DetailsReadouts() -> impl IntoElement {
    readouts_section(&tsx::details_state())
}

/// The on-demand environment of the process.
#[component]
pub fn DetailsEnvironment() -> impl IntoElement {
    environment_section(&tsx::details_state())
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DetailArgument {
    pub text: String,
    pub flag: bool,
}

#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct DetailsView {
    pub key: String,
    pub title: String,
    pub identity: String,
    pub exit_line: Option<String>,
    pub exited: bool,
    pub directory: String,
    pub file: String,
    pub arguments: Vec<DetailArgument>,
    pub command: Option<String>,
    pub silk: String,
    pub silk_dim: String,
    pub led: String,
    pub on_led: String,
    pub hot: String,
    pub cmd: String,
    pub rule: String,
    pub rule_hi: String,
    pub plate2: String,
    pub well: String,
}

/// The kill that waits for its answer.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub struct KillView {
    /// With `start_time`, names the process for the answer.
    pub pid: u32,
    pub start_time: f64,
    pub message: String,
    /// Not 0 for a question a button opened: it takes the keyboard focus once.
    pub focus: u32,
    /// Behind the strip.
    pub surface: String,
    /// The answer that destroys, and its text.
    pub hot: String,
    pub on_led: String,
    /// Under the other answer while the pointer is on it.
    pub plate2: String,
}

/// The question of `details`, `None` while no kill waits.
pub(crate) fn question(details: &Details) -> Option<KillView> {
    if !details.confirming_kill_tracked() {
        return None;
    }
    let tokens = details.model.tokens.get();
    details.known.with_untracked(|known| {
        let known = known.as_ref()?;
        Some(KillView {
            pid: known.key.pid,
            start_time: known.key.start_time as f64,
            message: format!(
                "Kill {} · PID {} · started {}?",
                known.process.name,
                known.key.pid,
                timestamp(known.key.start_time, "%Y-%m-%d %H:%M:%S")
            ),
            focus: details.kill_focus.get(),
            surface: format_hex(tokens.confirmation_surface),
            hot: format_hex(tokens.base.hot),
            on_led: format_hex(tokens.on_led),
            plate2: format_hex(tokens.plate2),
        })
    })
}

#[derive(Clone, PartialEq)]
pub(crate) struct CommandText {
    key: String,
    executable: String,
    directory: String,
    file: String,
    arguments: Vec<DetailArgument>,
    shell: String,
    command: Option<String>,
}

fn key_text(key: ProcessKey) -> String {
    format!("{}:{}", key.pid, key.start_time)
}

fn shown_key(details: &Details) -> Option<ProcessKey> {
    if details.shown.get() {
        details.key.get()
    } else {
        None
    }
}

pub(crate) struct DetailsProjection {
    pub(crate) view: Memo<Option<DetailsView>>,
    pub(crate) commands: Memo<Option<CommandText>>,
}

pub(crate) fn project(details: &Details, probe: Arc<crate::Probe>) -> DetailsProjection {
    let details = details.clone();
    let commands = computed({
        let details = details.clone();
        move || {
            let key = shown_key(&details)?;
            details.known.with_untracked(|known| {
                let process = &known.as_ref()?.process;
                let executable = &process.executable;
                let (directory, file) = path_parts(executable);
                let arguments = detail_arguments(&process.argv, executable);
                Some(CommandText {
                    key: key_text(key),
                    executable: executable.clone(),
                    directory: directory.to_owned(),
                    file: file.to_owned(),
                    arguments: arguments
                        .iter()
                        .map(|text| DetailArgument {
                            text: text.clone(),
                            flag: is_flag_argument(text),
                        })
                        .collect(),
                    shell: shell_arguments(arguments),
                    command: (!command_is_duplicate(executable, &process.argv, &process.command))
                        .then(|| process.command.clone()),
                })
            })
        }
    });
    let view = computed(move || {
        commands.with(|command| {
            let command = command.as_ref()?;
            probe.details_projections.fetch_add(1, Ordering::Relaxed);
            details.known.with(|known| {
                let known = known.as_ref()?;
                let exited = details.exited.get();
                let tokens = details.model.tokens.get();
                Some(DetailsView {
                    key: command.key.clone(),
                    title: known.process.name.to_uppercase(),
                    identity: format!("PID {} · {}", known.process.pid, known.process.user),
                    exit_line: exited.then(|| {
                        format!(
                            "EXITED · last seen {}",
                            timestamp(known.seen_at, "%H:%M:%S")
                        )
                    }),
                    exited,
                    directory: command.directory.clone(),
                    file: command.file.clone(),
                    arguments: command.arguments.clone(),
                    command: command.command.clone(),
                    silk: format_hex(tokens.base.silk),
                    silk_dim: format_hex(tokens.silk_dim),
                    led: format_hex(tokens.base.led),
                    on_led: format_hex(tokens.on_led),
                    hot: format_hex(tokens.base.hot),
                    cmd: format_hex(tokens.cmd),
                    rule: format_hex(tokens.rule),
                    rule_hi: format_hex(tokens.rule_hi),
                    plate2: format_hex(tokens.plate2),
                    well: format_hex(tokens.well),
                })
            })
        })
    });
    DetailsProjection { view, commands }
}

/// Whether `key`, taken by a press, still names the process the panel shows.
fn matches_shown(shown: Option<ProcessKey>, key: &str) -> bool {
    shown.is_some_and(|shown| key_text(shown) == key)
}

/// The values and actions of the selected process panel.
#[module]
pub struct ProcessDetails;

#[module]
impl ProcessDetails {
    /// Reads display values while the panel is open.
    pub fn view(_cx: &mut ModuleCx) -> Memo<Option<DetailsView>> {
        tsx::details_view()
    }

    /// Closes the panel.
    pub fn close(_cx: &mut ModuleCx) {
        tsx::details_state().close();
    }

    /// The kill question; null while none waits.
    pub fn question(_cx: &mut ModuleCx) -> Memo<Option<KillView>> {
        tsx::kill_question()
    }

    /// Answers the question of the process `pid` that started at `start_time`;
    /// nothing when it is not the one on screen, or when that process exited.
    pub fn answer_kill(pid: u32, start_time: f64, yes: bool, _cx: &mut ModuleCx) {
        let details = tsx::details_state();
        let asked = details
            .key
            .get_untracked()
            .is_some_and(|key| key.pid == pid && key.start_time as f64 == start_time);
        if !asked || !details.confirming_kill() || details.exited.get_untracked() {
            return;
        }
        if yes {
            details.confirm_kill();
        } else {
            details.keep_process();
        }
    }

    /// Asks to kill the process that was showing at the start of the press.
    pub fn request_kill(key: String, _cx: &mut ModuleCx) {
        let details = tsx::details_state();
        if matches_shown(untracked(|| shown_key(&details)), &key) {
            details.request_kill_by_press();
        }
    }

    /// Copies the requested part of the process that was showing at press-down.
    pub fn copy(part: String, key: String, _cx: &mut ModuleCx) {
        let details = tsx::details_state();
        if !matches_shown(untracked(|| shown_key(&details)), &key) {
            return;
        }
        tsx::details_commands().with_untracked(|commands| {
            let Some(commands) = commands.as_ref().filter(|commands| commands.key == key) else {
                return;
            };
            let content = match part.as_str() {
                "executable" => &commands.executable,
                "arguments" => &commands.shell,
                "command" => {
                    let Some(command) = &commands.command else {
                        return;
                    };
                    command
                }
                _ => return,
            };
            drop(set_clipboard_text(content.clone()));
        });
    }
}

#[cfg(test)]
mod tests {
    use std::{sync::Mutex, time::Duration};

    use super::*;

    static ASKED: Mutex<Vec<(&str, bool)>> = Mutex::new(Vec::new());

    #[component]
    fn Host() -> impl IntoElement {
        crate::tsx::AppHost::element(crate::tsx::AppHostProps {
            children: Default::default(),
        })
    }

    #[test]
    fn a_kill_call_asks_only_for_the_process_the_panel_shows() {
        let home = tempfile::tempdir().unwrap();
        let config = crate::AppConfig {
            source: crate::Source::Fixture {
                snapshot: gtop_model::test_data::snapshot,
            },
            support_dir: home.path().to_path_buf(),
            interval: Duration::from_secs(60),
            probe: Default::default(),
        };
        crate::tsx::prepare(config, |model| {
            let snapshot = gtop_model::test_data::snapshot();
            let other = ProcessKey::from(&snapshot.processes[0]);
            let shown = ProcessKey::from(&snapshot.processes[1]);
            let stale = ProcessKey {
                start_time: shown.start_time + 1,
                ..shown
            };
            model.snapshot.set(Some(Arc::new(snapshot)));
            model.selected.set(Some(shown));
            let calls = [("other", other), ("stale", stale), ("shown", shown)];
            let buttons = calls.map(|(name, key)| {
                view()
                    .test_id(name)
                    .w(px(100.0))
                    .h(px(32.0))
                    .child(text(name))
                    .on_press(move || {
                        ProcessDetails::request_kill(key_text(key), &mut ModuleCx::default());
                        let asked = crate::tsx::details_state().confirming_kill();
                        ASKED.lock().unwrap().push((name, asked));
                    })
            });
            Some(view().absolute().flex_row().children(buttons))
        });
        let engine = nsh_engine::EngineConfig {
            viewport: Size::new(px(600.0), px(400.0)),
            ..nsh_engine::EngineConfig::new(nsh_testing::windowed_root::<Host>())
        };
        let mut app = nsh_testing::Headless::start(engine).unwrap();
        app.first_render().unwrap();
        for id in ["id:other", "id:stale", "id:shown"] {
            app.press(id).unwrap();
        }
        assert_eq!(
            *ASKED.lock().unwrap(),
            [("other", false), ("stale", false), ("shown", true)]
        );
    }

    #[test]
    fn a_press_key_names_only_the_process_the_panel_shows() {
        let held = ProcessKey {
            pid: 10,
            start_time: 100,
        };
        let text = key_text(held);
        assert!(matches_shown(Some(held), &text));
        for shown in [
            None,
            Some(ProcessKey { pid: 3, ..held }),
            Some(ProcessKey {
                start_time: 101,
                ..held
            }),
        ] {
            assert!(!matches_shown(shown, &text));
        }
    }
}
