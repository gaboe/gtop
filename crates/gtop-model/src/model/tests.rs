use super::*;

fn process(pid: u32, name: &str, cpu: f32, ports: Vec<u16>) -> ProcessInfo {
    ProcessInfo {
        pid,
        ppid: 0,
        name: name.into(),
        cpu_usage: cpu,
        cpu_sample_seconds: Some(3.),
        gpu_usage: None,
        memory_usage: 0,
        memory_footprint: None,
        status: "Running".into(),
        user: "501".into(),
        executable: format!("/bin/{name}"),
        argv: vec![format!("/bin/{name}")],
        command: format!("/bin/{name} --server"),
        threads: None,
        environ: vec![],
        root: "/".into(),
        virtual_memory: 0,
        start_time: 10,
        run_time: 60,
        disk_usage: (0, 0),
        disk_sample_seconds: None,
        session_id: None,
        ports,
    }
}

#[test]
fn byte_labels_use_decimal_units() {
    assert_eq!(bytes(1_000_000), "1.0 MB");
    assert_eq!(bytes(1_000_000_000), "1.0 GB");
    assert_eq!(bytes(16_000_000_000), "16.0 GB");
}

#[test]
fn age_labels_use_compact_duration_units() {
    for (seconds, expected) in [
        (0, "0s"),
        (45, "45s"),
        (59, "59s"),
        (60, "1m"),
        (720, "12m"),
        (3599, "59m"),
        (3600, "1h 00m"),
        (11040, "3h 04m"),
        (86399, "23h 59m"),
        (86400, "1d 00h"),
        (439200, "5d 02h"),
    ] {
        let mut process = process(1, "age", 0., vec![]);
        process.run_time = seconds;
        assert_eq!(
            ProcessColumn::Age.text(
                &process,
                1,
                crate::palette::CpuScale::Mac,
                MemoryMetric::Resident
            ),
            expected
        );
    }
}

#[test]
fn cpu_column_and_formatter_follow_the_selected_scale() {
    let process = process(1, "builder", 350., vec![]);
    assert_eq!(
        ProcessColumn::Cpu.text(
            &process,
            14,
            crate::palette::CpuScale::Mac,
            MemoryMetric::Resident
        ),
        "25.0"
    );
    assert_eq!(
        ProcessColumn::Cpu.text(
            &process,
            14,
            crate::palette::CpuScale::Core,
            MemoryMetric::Resident
        ),
        "350.0"
    );
    assert_eq!(
        format_cpu_share(2.5, 14, crate::palette::CpuScale::Mac),
        "0.18"
    );
    assert_eq!(
        format_cpu_share(2.5, 14, crate::palette::CpuScale::Core),
        "2.50"
    );
    assert_eq!(
        format_cpu_share(350., 0, crate::palette::CpuScale::Mac),
        "350.0"
    );
    assert_eq!(
        format_cpu_share(9.996, 1, crate::palette::CpuScale::Mac),
        "10.0"
    );
}

#[test]
fn history_peak_without_snapshot_uses_available_cpu_count() {
    let expected = format_cpu_share(
        350.,
        std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1),
        crate::palette::CpuScale::Mac,
    );
    assert_eq!(
        logical_cpu_count(None),
        std::thread::available_parallelism()
            .map(|count| count.get())
            .unwrap_or(1)
    );
    assert_eq!(
        format_cpu_share(350., logical_cpu_count(None), crate::palette::CpuScale::Mac),
        expected
    );
}

#[test]
fn command_sort_orders_by_the_program_name_the_cell_shows() {
    let with_argv = |pid: u32, argv: &[&str]| {
        let mut process = process(pid, "p", 0., vec![]);
        process.argv = argv.iter().map(|word| (*word).to_owned()).collect();
        process.command = process.argv.join(" ");
        process
    };
    let processes = vec![
        with_argv(1, &["/opt/homebrew/bin/zsh"]),
        with_argv(2, &["/usr/bin/awk", "-f"]),
        with_argv(3, &["/Applications/Outer.app/Contents/MacOS/Worker"]),
        with_argv(4, &["/bin/cat"]),
    ];
    let order = process_order(
        &processes,
        &Search::default(),
        ProcessColumn::Command,
        false,
        MemoryMetric::Resident,
    );
    assert_eq!(
        order
            .iter()
            .map(|&index| processes[index].pid)
            .collect::<Vec<_>>(),
        [2, 4, 3, 1],
        "awk, cat, Worker.app, zsh"
    );
}

#[test]
fn command_sort_breaks_a_tie_by_the_text_the_cell_shows_not_the_hidden_path() {
    let with_argv = |pid: u32, argv: &[&str]| {
        let mut process = process(pid, "p", 0., vec![]);
        process.argv = argv.iter().map(|word| (*word).to_owned()).collect();
        process.command = process.argv.join(" ");
        process
    };
    // Both cells read `tool -a` and `tool -z`: the folders they run from are not shown.
    // The raw command lines would put `-z` (in /bin) first.
    let processes = vec![
        with_argv(1, &["/usr/bin/tool", "-a"]),
        with_argv(2, &["/bin/tool", "-z"]),
    ];
    let order = process_order(
        &processes,
        &Search::default(),
        ProcessColumn::Command,
        false,
        MemoryMetric::Resident,
    );
    assert_eq!(
        order
            .iter()
            .map(|&index| processes[index].pid)
            .collect::<Vec<_>>(),
        [1, 2]
    );
}

#[test]
fn command_sort_orders_by_program_then_whole_arguments_then_origin_in_both_directions() {
    let with_argv = |pid: u32, argv: &[String]| {
        let mut process = process(pid, "p", 0., vec![]);
        process.argv = argv.to_vec();
        process.command = process.argv.join(" ");
        process
    };
    let words = |words: &[&str]| {
        words
            .iter()
            .map(|word| (*word).to_owned())
            .collect::<Vec<_>>()
    };
    // The same first eight bytes of the key, so the strings decide.
    let long = "x".repeat(600);
    let processes = vec![
        with_argv(1, &words(&["/opt/b/tool", "--same", "z"])),
        with_argv(7, &words(&["/opt/a/tool", "--same", "z"])),
        with_argv(3, &words(&["/opt/a/tool", "--same", "a"])),
        // Past the 512 characters the cell shows: the whole arguments still order.
        with_argv(4, &[String::from("/opt/a/tool"), format!("--sbme{long}z")]),
        with_argv(5, &[String::from("/opt/a/tool"), format!("--sbme{long}a")]),
        with_argv(6, &words(&["/opt/a/awk"])),
        // A twin of pid 7, listed after it: the pid breaks the tie, ascending in
        // both directions.
        with_argv(2, &words(&["/opt/a/tool", "--same", "z"])),
    ];
    let order = |descending| {
        process_order(
            &processes,
            &Search::default(),
            ProcessColumn::Command,
            descending,
            MemoryMetric::Resident,
        )
        .iter()
        .map(|&index| processes[index].pid)
        .collect::<Vec<_>>()
    };
    assert_eq!(order(false), [6, 3, 2, 7, 1, 5, 4]);
    assert_eq!(order(true), [4, 5, 1, 2, 7, 3, 6]);
}

#[test]
fn gpu_sort_orders_nan_zero_and_positive_values_in_both_directions() {
    let mut processes = vec![
        process(4, "nan-later", 0., vec![]),
        process(3, "positive", 0., vec![]),
        process(2, "zero", 0., vec![]),
        process(1, "nan-earlier", 0., vec![]),
    ];
    processes[0].gpu_usage = Some(f32::NAN);
    processes[1].gpu_usage = Some(12.5);
    processes[2].gpu_usage = Some(0.);
    processes[3].gpu_usage = Some(f32::NAN);

    let ascending = process_order(
        &processes,
        &Search::default(),
        ProcessColumn::Gpu,
        false,
        MemoryMetric::Resident,
    );
    assert_eq!(
        ascending
            .iter()
            .map(|&index| processes[index].pid)
            .collect::<Vec<_>>(),
        [1, 4, 2, 3]
    );

    let descending = process_order(
        &processes,
        &Search::default(),
        ProcessColumn::Gpu,
        true,
        MemoryMetric::Resident,
    );
    assert_eq!(
        descending
            .iter()
            .map(|&index| processes[index].pid)
            .collect::<Vec<_>>(),
        [3, 2, 1, 4]
    );
}

#[test]
fn detail_uses_the_filtered_row_while_kill_uses_the_shown_detail() {
    let old = ProcessKey {
        pid: 1,
        start_time: 10,
    };
    let found = ProcessKey {
        pid: 2,
        start_time: 20,
    };
    assert_eq!(
        action_target(ProcessAction::Detail, Some(old), None, Some(found)),
        Some(found)
    );
    assert_eq!(
        action_target(ProcessAction::Kill, Some(old), None, Some(found)),
        Some(old)
    );
    assert_eq!(
        action_target(ProcessAction::Detail, Some(old), None, None),
        None
    );
}
#[test]
fn port_terms_follow_parse_rules() {
    for term in [":1", ":65535", "port:443", " PORT:03000 "] {
        assert!(parse_port(term).is_some(), "{term}");
    }
    for term in [
        "3000",
        ":0",
        "port:65536",
        ":000001",
        ":+80",
        ":１２",
        "port: 80",
        "port:",
        "",
    ] {
        assert_eq!(parse_port(term), None, "{term}");
    }
}

#[test]
fn search_matches_any_term_and_only_valid_port_terms_need_collection() {
    let process = process(12345, "Worker", 5., vec![3000]);
    for query in [
        "work",
        "--server",
        "234",
        "absent,worker",
        ":3000",
        "port:3000",
        "^work.*",
    ] {
        assert!(Search::new(query).matches(&process), "{query}");
    }
    assert!(!Search::new(":8080").matches(&process));
    assert!(!Search::new("[").matches(&process));
    assert!(Search::new("name,PORT:3000").needs_ports());
    assert!(!Search::new("3000,port:65536").needs_ports());
}

#[test]
fn sorting_reverses_and_keeps_ties_stable_by_pid() {
    let processes = vec![
        process(20, "b", 2., vec![]),
        process(10, "a", 20., vec![]),
        process(30, "c", 2., vec![]),
    ];
    assert_eq!(
        process_order(
            &processes,
            &Search::default(),
            ProcessColumn::Cpu,
            true,
            MemoryMetric::Resident
        ),
        vec![1, 0, 2]
    );
    assert_eq!(
        process_order(
            &processes,
            &Search::default(),
            ProcessColumn::Cpu,
            false,
            MemoryMetric::Resident
        ),
        vec![0, 2, 1]
    );
    assert_eq!(
        process_order(
            &processes,
            &Search::new("c"),
            ProcessColumn::Cpu,
            true,
            MemoryMetric::Resident
        ),
        vec![2]
    );
}

#[test]
fn age_sort_uses_start_time_and_keeps_pid_ties_in_both_directions() {
    let mut old = process(30, "old", 0., vec![]);
    old.start_time = 5;
    old.run_time = 1;
    let mut same_age = process(20, "same-age", 0., vec![]);
    same_age.start_time = 5;
    same_age.run_time = 10_000;
    let mut recent = process(10, "recent", 0., vec![]);
    recent.start_time = 100;
    recent.run_time = 1_000_000;
    let processes = vec![recent, old, same_age];

    assert_eq!(
        process_order(
            &processes,
            &Search::default(),
            ProcessColumn::Age,
            true,
            MemoryMetric::Resident
        ),
        vec![2, 1, 0]
    );
    assert_eq!(
        process_order(
            &processes,
            &Search::default(),
            ProcessColumn::Age,
            false,
            MemoryMetric::Resident
        ),
        vec![0, 2, 1]
    );
}

#[test]
fn unknown_age_is_unavailable() {
    let mut unknown = process(20, "unknown", 0., vec![]);
    unknown.start_time = 0;
    unknown.run_time = 0;

    assert_eq!(
        ProcessColumn::Age.text(
            &unknown,
            1,
            crate::palette::CpuScale::Mac,
            MemoryMetric::Resident
        ),
        "·"
    );
}

#[test]
fn unknown_age_sorts_after_known_processes_in_both_directions() {
    let mut old = process(30, "old", 0., vec![]);
    old.start_time = 5;
    old.run_time = 999_999;
    let mut unknown_later_pid = process(40, "unknown-later", 0., vec![]);
    unknown_later_pid.start_time = 0;
    unknown_later_pid.run_time = 0;
    let mut recent = process(10, "recent", 0., vec![]);
    recent.start_time = 100;
    let mut unknown_earlier_pid = process(20, "unknown-earlier", 0., vec![]);
    unknown_earlier_pid.start_time = 0;
    unknown_earlier_pid.run_time = 0;
    let processes = vec![unknown_later_pid, recent, unknown_earlier_pid, old];

    assert_eq!(
        process_order(
            &processes,
            &Search::default(),
            ProcessColumn::Age,
            true,
            MemoryMetric::Resident
        ),
        vec![3, 1, 2, 0]
    );
    assert_eq!(
        process_order(
            &processes,
            &Search::default(),
            ProcessColumn::Age,
            false,
            MemoryMetric::Resident
        ),
        vec![1, 3, 2, 0]
    );
}

#[test]
fn column_headers_name_each_live_column() {
    assert_eq!(
        ProcessColumn::ALL.map(ProcessColumn::label),
        ["", "Process", "PID", "User", "CPU %", "Memory", "Age", "GPU %", "Ports", "Command"]
    );
}

#[test]
fn gpu_text_shows_measured_use_and_a_dot_for_idle_or_unknown() {
    let mut gpu = process(1, "gpu", 0., vec![]);
    let text = |process: &ProcessInfo| {
        ProcessColumn::Gpu.text(
            process,
            1,
            crate::palette::CpuScale::Mac,
            MemoryMetric::Resident,
        )
    };
    assert_eq!(text(&gpu), "·");
    gpu.gpu_usage = Some(0.);
    assert_eq!(text(&gpu), "·");
    gpu.gpu_usage = Some(2.5);
    assert_eq!(text(&gpu), "2.5");
}

#[test]
fn byte_labels_stop_at_terabytes() {
    assert_eq!(bytes(999), "999.0 B");
    assert_eq!(bytes(5_000_000_000_000_000), "5000.0 TB");
}

#[test]
fn running_time_lists_hours_below_a_day_and_days_from_one_day() {
    assert_eq!(duration(0), "0h 0m 0s");
    assert_eq!(duration(3661), "1h 1m 1s");
    assert_eq!(duration(86399), "23h 59m 59s");
    assert_eq!(duration(86400), "1d 0h 0m");
    assert_eq!(duration(90061), "1d 1h 1m");
}
