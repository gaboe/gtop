use super::*;
use gtop_model::palette::MemoryMetric;
use gtop_model::{
    model::format_cpu_share,
    test_data::{process, snapshot},
};

#[test]
fn a_press_flips_the_same_column_and_starts_another_descending() {
    let sort = Sort::default();
    assert_eq!((sort.column, sort.descending), (ProcessColumn::Cpu, true));
    let sort = sort.pressed(ProcessColumn::Cpu);
    assert!(!sort.descending);
    let sort = sort.pressed(ProcessColumn::Memory);
    assert_eq!(
        (sort.column, sort.descending),
        (ProcessColumn::Memory, true)
    );
    let sort = sort.pressed(ProcessColumn::Pid);
    assert_eq!((sort.column, sort.descending), (ProcessColumn::Pid, false));
    assert!(!sort.pressed(ProcessColumn::Name).descending);
}

#[test]
fn the_first_ten_rows_are_priority_rows() {
    assert_eq!(row_height(0), 30.0);
    assert_eq!(row_height(TOP_ROWS - 1), 30.0);
    assert_eq!(row_height(TOP_ROWS), 22.0);
    assert_eq!(meter(row_tier(0)), (18, 78.0, 12.0));
    assert_eq!(meter(row_tier(TOP_ROWS)), (14, 69.0, 8.0));
}

#[test]
fn compact_drops_user_and_command() {
    assert_eq!(columns(false).len(), 10);
    let compact = columns(true);
    assert!(!compact.contains(&ProcessColumn::User));
    assert!(!compact.contains(&ProcessColumn::Command));
    assert!(compact.contains(&ProcessColumn::Age));
}

#[test]
fn the_layout_fills_the_viewport_and_drops_hidden_columns() {
    let widths = Widths::default();
    let layout = Layout::new(false, &widths, 1100.0);
    assert_eq!(layout.total(), 1100.0 + 2.0);
    let compact = Layout::new(true, &widths, 700.0);
    assert!(!compact.shows(ProcessColumn::User));
    assert_eq!(compact.width(ProcessColumn::User), 0.0);
    assert_eq!(compact.total(), 702.0);
}

#[test]
fn a_blinking_lamp_needs_a_listed_process_above_the_limit() {
    let mut snapshot = snapshot();
    std::sync::Arc::make_mut(&mut snapshot.processes)[0].cpu_usage = 401.;
    let all: Vec<usize> = (0..snapshot.processes.len()).collect();
    assert!(has_blinking_lamp(&snapshot.processes, &all));
    assert!(!has_blinking_lamp(&snapshot.processes, &[1, 2, 3]));
    std::sync::Arc::make_mut(&mut snapshot.processes)[0].cpu_usage = BLINK_CPU;
    assert!(!has_blinking_lamp(&snapshot.processes, &all));
}

#[test]
fn a_row_reads_its_process_and_marks_a_culprit_in_the_first_four() {
    let hot = process(7, "burn", 250.);
    let data = RowData::new(
        0,
        &hot,
        8,
        CpuScale::Core,
        MemoryMetric::Resident,
        "/Users/fixture",
    );
    assert_eq!(data.key, ProcessKey::from(&hot));
    assert!(data.culprit);
    assert_eq!(data.tier, RowTier::Priority);
    assert_eq!(data.text(ProcessColumn::Name), "burn");
    assert_eq!(
        data.text(ProcessColumn::Cpu),
        format_cpu_share(250., 8, CpuScale::Core)
    );
    assert!(data.label.starts_with("burn PID 7 CPU 250"));
    assert!(
        !RowData::new(
            4,
            &hot,
            8,
            CpuScale::Core,
            MemoryMetric::Resident,
            "/Users/fixture"
        )
        .culprit
    );
    assert_eq!(
        RowData::new(
            TOP_ROWS,
            &hot,
            8,
            CpuScale::Core,
            MemoryMetric::Resident,
            "/Users/fixture"
        )
        .tier,
        RowTier::Remaining
    );
}

#[test]
fn a_command_cell_starts_with_the_program_name() {
    let mut daemon = process(9, "ba-daemon", 1.);
    daemon.argv = vec![
        "/Users/fixture/.local/share/baku/versions/0.7.2/bin/ba-daemon".into(),
        "--serve".into(),
    ];
    daemon.command = daemon.argv.join(" ");
    let data = RowData::new(
        0,
        &daemon,
        8,
        CpuScale::Core,
        MemoryMetric::Resident,
        "/Users/fixture",
    );
    assert_eq!(
        data.command.plain(),
        "ba-daemon · ~/.local/share/baku/…/0.7.2/bin  --serve"
    );
    assert!(data.command.plain().starts_with("ba-daemon"));
    assert!(data.text(ProcessColumn::Command).ends_with("--serve"));
}
