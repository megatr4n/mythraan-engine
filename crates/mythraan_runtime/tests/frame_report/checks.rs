use std::{ffi::OsStr, time::Duration};

pub(super) fn requested(mut args: impl Iterator<Item = impl AsRef<OsStr>>) -> bool {
    args.any(|arg| arg.as_ref() == "--ignored" || arg.as_ref() == "--include-ignored")
}

fn field<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split_ascii_whitespace()
        .filter_map(|item| item.split_once('='))
        .find_map(|(name, value)| (name == key).then_some(value))
}

fn check_duration(line: &str, key: &str, ns: u64, errors: &mut Vec<String>) {
    let expected = Duration::from_nanos(ns).as_secs_f64() * 1_000.0;
    let raw = field(line, key);
    let actual = raw.and_then(|value| value.parse::<f64>().ok());
    // The log prints four decimal places in milliseconds. Allow half a unit
    // in the last place, plus a margin for floating-point conversion.
    const TOLERANCE_MS: f64 = 0.000_050_001;
    if !actual.is_some_and(|value| (value - expected).abs() <= TOLERANCE_MS) {
        errors.push(format!(
            "{key}: expected {expected:.4} ms from CSV, got {raw:?}"
        ));
    }
}

pub(super) fn check_report(log: &str, csv: &str) -> Result<(), String> {
    let report = log
        .lines()
        .find(|line| line.starts_with("benchmark seconds="))
        .expect(log);
    let mut rows = csv.lines();
    let columns: Vec<_> = rows.next().unwrap().split(',').collect();
    let column = |name| columns.iter().position(|&key| key == name).unwrap();
    let read_ns = |row: &[&str], key| row[column(key)].parse::<u64>().unwrap();

    let rows: Vec<Vec<_>> = rows.map(|line| line.split(',').collect()).collect();
    assert_eq!(
        field(report, "frames").unwrap().parse::<usize>().unwrap(),
        rows.len()
    );
    let cpu: Vec<_> = rows.iter().map(|row| read_ns(row, "cpu_ns")).collect();
    let intervals: Vec<_> = rows
        .windows(2)
        .map(|pair| read_ns(&pair[1], "elapsed_ns") - read_ns(&pair[0], "elapsed_ns"))
        .collect();
    let mut errors = Vec::new();
    for (key, samples) in [("cpu_max_ms", &cpu), ("interval_max_ms", &intervals)] {
        check_duration(report, key, *samples.iter().max().unwrap(), &mut errors);
    }
    let reloads: Vec<_> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| !row[column("shader_reload_status")].is_empty())
        .collect();
    if let [(index, row)] = reloads.as_slice() {
        let duration = read_ns(row, "shader_reload_ns");
        let status = row[column("shader_reload_status")];
        assert_eq!(status, "ok");
        let mut reload_log = log
            .lines()
            .filter(|line| line.starts_with("shader_reload_ms="));
        let line = reload_log.next().expect("missing reload in runtime log");
        assert!(
            reload_log.next().is_none(),
            "unexpected extra reload in runtime log"
        );
        assert_eq!(field(line, "status"), Some(status));
        check_duration(line, "shader_reload_ms", duration, &mut errors);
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
