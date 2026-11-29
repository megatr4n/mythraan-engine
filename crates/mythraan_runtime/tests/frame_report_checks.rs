#![forbid(unsafe_code)]

//! GPU-free checks of the native frame report test's validation.

#[path = "frame_report/checks.rs"]
mod checks;

use checks::{check_report, requested};

const LOG: &str = "shader_reload_ms=144.2606 status=ok\n\
                  benchmark seconds=2.0 frames=2 cpu_max_ms=150.0000 interval_max_ms=151.0000";
const CSV: &str = "elapsed_ns,cpu_ns,shader_reload_ns,shader_reload_status\n\
                  10,1,,\n\
                  151000011,150000001,144260590,ok\n";

#[test]
fn accepts_matching_report_rounded_to_four_decimal_places() {
    check_report(LOG, CSV).unwrap();
}

#[test]
fn catches_each_wrong_maximum() {
    for key in ["cpu_max_ms", "interval_max_ms"] {
        let missing = LOG.replace(key, "unrecognized_max_ms");
        assert!(check_report(&missing, CSV).unwrap_err().contains(key));
        let wrong = LOG.replace(&format!("{key}=15"), &format!("{key}=25"));
        assert!(check_report(&wrong, CSV).unwrap_err().contains(key));
    }
}

#[test]
fn rejects_a_reload_duration_that_disagrees_with_the_log() {
    let csv = CSV.replace("144260590", "30000000");
    assert!(
        check_report(LOG, &csv)
            .expect_err("the check accepted a fabricated reload duration")
            .contains("shader_reload_ms")
    );
}

#[test]
fn runs_report_check_when_opt_in_is_after_nocapture() {
    for flag in ["--ignored", "--include-ignored"] {
        assert!(requested([flag, "--nocapture"].into_iter()));
        assert!(
            requested(["--nocapture", flag].into_iter()),
            "the frame report check was silently skipped"
        );
    }
    assert!(!requested(["--nocapture"].into_iter()));
}
