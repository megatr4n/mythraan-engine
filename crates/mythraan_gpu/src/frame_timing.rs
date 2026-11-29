use std::time::Instant;

pub(crate) fn begin_drawable_wait<const TIMED: bool, T, E>(
    now: impl FnOnce() -> Instant,
    prepare_submission: impl FnOnce() -> Result<T, E>,
) -> Result<(T, Option<Instant>), E> {
    let start = TIMED.then(now);
    let submission = prepare_submission()?;
    Ok((submission, start))
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, time::Duration};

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
}
