use std::collections::VecDeque;

/// Maximum number of submissions tracked in flight per device.
///
/// This bounds GPU queueing. When a third submission would be queued,
/// the caller can wait for the oldest to finish, trading throughput for
/// a bound on frame latency.
pub const FRAMES_IN_FLIGHT: usize = 2;

pub(crate) struct Submissions<F> {
    pending: VecDeque<(u64, F)>,
    submitted: u64,
    completed: u64,
}

impl<F> Default for Submissions<F> {
    fn default() -> Self {
        Self {
            pending: VecDeque::with_capacity(FRAMES_IN_FLIGHT),
            submitted: 0,
            completed: 0,
        }
    }
}

impl<F> Submissions<F> {
    pub(crate) fn latest(&self) -> u64 {
        self.submitted
    }

    pub(crate) fn completed(&self) -> u64 {
        self.completed
    }

    pub(crate) fn next(&self) -> Option<u64> {
        self.submitted.checked_add(1)
    }

    pub(crate) fn full(&self) -> Option<&F> {
        self.pending
            .front()
            .filter(|_| self.pending.len() >= FRAMES_IN_FLIGHT)
            .map(|(_, fence)| fence)
    }

    pub(crate) fn record(&mut self, serial: u64, fence: F) {
        self.submitted = serial;
        self.pending.push_back((serial, fence));
    }

    pub(crate) fn finish_oldest(&mut self) -> u64 {
        if let Some((serial, _)) = self.pending.pop_front() {
            self.completed = serial;
        }
        self.completed
    }

    pub(crate) fn finish_all(&mut self) -> u64 {
        self.pending.clear();
        self.completed = self.submitted;
        self.completed
    }
}

#[cfg(test)]
mod tests {
    use super::Submissions;

    #[test]
    fn bounds_in_flight_and_advances_only_after_completion() {
        let mut queue = Submissions::default();
        assert_eq!(queue.next(), Some(1));
        queue.record(1, "first");
        assert_eq!(queue.full(), None);
        queue.record(2, "second");
        assert_eq!(queue.full(), Some(&"first"));
        assert_eq!(queue.finish_oldest(), 1);
        assert_eq!(queue.full(), None);
        queue.record(3, "third");
        assert_eq!(queue.full(), Some(&"second"));
        assert_eq!(queue.finish_all(), 3);
        assert_eq!(queue.finish_oldest(), 3);
        assert_eq!(queue.next(), Some(4));
        assert_eq!(queue.latest(), 3);
        assert_eq!(queue.completed(), 3);
    }
}
