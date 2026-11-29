use std::{ffi::OsStr, time::Duration};

pub(super) fn requested(mut args: impl Iterator<Item = impl AsRef<OsStr>>) -> bool {
    args.next()
        .is_some_and(|arg| arg.as_ref() == "--ignored" || arg.as_ref() == "--include-ignored")
}

pub(super) fn check_report(log: &str, csv: &str) -> Result<(), String> {
    let report = log
        .lines()
        .find(|line| line.starts_with("benchmark seconds="))
        .expect(log);
    let field = |key| {
        report
            .split_ascii_whitespace()
            .filter_map(|item| item.split_once('='))
            .find_map(|(name, value)| (name == key).then_some(value))
    };
    let mut rows = csv.lines();
    let columns: Vec<_> = rows.next().unwrap().split(',').collect();
    let column = |name| columns.iter().position(|&key| key == name).unwrap();
    let read_ns = |row: &[&str], key| row[column(key)].parse::<u64>().unwrap();

    let rows: Vec<Vec<_>> = rows.map(|line| line.split(',').collect()).collect();
    assert_eq!(
        field("frames").unwrap().parse::<usize>().unwrap(),
        rows.len()
    );
    let cpu: Vec<_> = rows.iter().map(|row| read_ns(row, "cpu_ns")).collect();
    let intervals: Vec<_> = rows
        .windows(2)
        .map(|pair| read_ns(&pair[1], "elapsed_ns") - read_ns(&pair[0], "elapsed_ns"))
        .collect();
    let mut errors = Vec::new();
    for (key, samples) in [("cpu_max_ms", &cpu), ("interval_max_ms", &intervals)] {
        let expected = format!(
            "{:.4}",
            Duration::from_nanos(*samples.iter().max().unwrap()).as_secs_f64() * 1_000.0
        );
        if field(key) != Some(expected.as_str()) {
            errors.push(format!("{key}: expected {expected}, got {:?}", field(key)));
        }
    }
    let reloads: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| !row[column("shader_reload_status")].is_empty())
        .collect();
    if let [(index, row)] = reloads.as_slice() {
        let duration = read_ns(row, "shader_reload_ns");
        assert_eq!(row[column("shader_reload_status")], "ok");
        assert!(
            duration >= 30_000_000,
            "shader pause only took {duration} ns"
        );
        assert!(*index > 0);
        assert!(cpu[*index] >= duration && intervals[*index - 1] >= duration);
        eprintln!(
            "observed reload pause of {:.3} ms",
            duration as f64 / 1_000_000.0
        );
    } else {
        errors.push(format!("expected one reload row, got {}", reloads.len()));
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(format!("{}\n{report}", errors.join("\n")))
    }
}
