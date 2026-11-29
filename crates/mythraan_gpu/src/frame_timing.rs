use std::time::{Duration, Instant};

pub(crate) fn begin_drawable_wait<const TIMED: bool, T, E>(
    now: impl FnOnce() -> Instant,
    prepare_submission: impl FnOnce() -> Result<T, E>,
) -> Result<(T, Option<Instant>), E> {
    let start = TIMED.then(now);
    let submission = prepare_submission()?;
    Ok((submission, start))
}

pub(crate) struct DiagnosticTiming {
    pub(crate) gpu_completion: Duration,
    pub(crate) excluded_from_cpu: Duration,
}

pub(crate) fn measure_diagnostic_completion<T, E>(
    context: &mut T,
    submit_start: Instant,
    mut now: impl FnMut() -> Instant,
    wait: impl FnOnce(&mut T) -> Result<(), E>,
    finish: impl FnOnce(&mut T),
) -> Result<DiagnosticTiming, E> {
    let wait_start = now();
    wait(context)?;
    let completed = now();
    finish(context);
    Ok(DiagnosticTiming {
        gpu_completion: completed.duration_since(submit_start),
        excluded_from_cpu: now().duration_since(wait_start),
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use crate::submissions::Submissions;

    use super::*;

    #[test]
    fn drawable_wait_includes_backpressure_from_two_in_flight_submissions() {
        let mut submissions = Submissions::default();
        submissions.record(1, ());
        submissions.record(2, ());

        let start = Instant::now();
        let elapsed = Cell::new(Duration::ZERO);
        let now = || start + elapsed.get();
        let (serial, acquire_start) = begin_drawable_wait::<true, _, ()>(now, || {
            if submissions.full().is_some() {
                elapsed.set(Duration::from_millis(8));
                submissions.finish_oldest();
            }
            Ok(submissions.next().unwrap())
        })
        .unwrap();

        elapsed.set(elapsed.get() + Duration::from_millis(2));
        assert_eq!(serial, 3);
        assert_eq!(
            now().duration_since(acquire_start.unwrap()),
            Duration::from_millis(10)
        );
    }

    #[test]
    fn untimed_frames_do_not_read_the_clock() {
        let prepare = || Ok::<_, ()>(3);
        let never = || panic!("untimed frame read the clock");
        assert_eq!(
            begin_drawable_wait::<false, _, _>(never, prepare),
            Ok((3, None))
        );
    }

    #[test]
    fn diagnostic_completion_ends_at_the_fence_before_retirement() {
        let start = Instant::now();
        let elapsed = Cell::new(Duration::from_millis(3));
        let now = || start + elapsed.get();
        let advance = |ms| elapsed.set(elapsed.get() + Duration::from_millis(ms));
        let timing = measure_diagnostic_completion(
            &mut (),
            start,
            now,
            |()| {
                advance(5);
                Ok::<_, ()>(())
            },
            |()| advance(7),
        )
        .unwrap();

        assert_eq!(timing.gpu_completion, Duration::from_millis(8));
        assert_eq!(timing.excluded_from_cpu, Duration::from_millis(12));
        advance(2);
        let submit_present = now().duration_since(start) - timing.excluded_from_cpu;
        assert_eq!(submit_present, Duration::from_millis(5));
    }

    #[test]
    fn a_failed_diagnostic_wait_does_not_retire_resources() {
        let start = Instant::now();
        let result = measure_diagnostic_completion(
            &mut (),
            start,
            || start,
            |()| Err("fence wait failed"),
            |()| panic!("retired resources after a failed wait"),
        );
        assert!(matches!(result, Err("fence wait failed")));
    }
}
