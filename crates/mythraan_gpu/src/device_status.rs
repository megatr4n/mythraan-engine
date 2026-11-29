use std::sync::{
    Mutex, PoisonError,
    atomic::{AtomicBool, Ordering},
};

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum DeviceStatusError {
    Lost,
    Backend(String),
}

#[derive(Default)]
pub(crate) struct DeviceStatus {
    lost: AtomicBool,
    backend_error: Mutex<Option<String>>,
}

impl DeviceStatus {
    pub(crate) fn mark_lost(&self) {
        self.lost.store(true, Ordering::Release);
    }

    pub(crate) fn destroy(&self, destroy_backend: impl FnOnce()) {
        if !self.lost.swap(true, Ordering::AcqRel) {
            destroy_backend();
        }
    }

    pub(crate) fn is_lost(&self) -> bool {
        self.lost.load(Ordering::Acquire)
    }

    pub(crate) fn report_backend_error(&self, error: impl FnOnce() -> String) {
        let mut slot = self
            .backend_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if slot.is_none() {
            *slot = Some(error());
        }
    }

    pub(crate) fn check(&self) -> Result<(), DeviceStatusError> {
        if self.is_lost() {
            return Err(DeviceStatusError::Lost);
        }
        let mut slot = self
            .backend_error
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.is_lost() {
            return Err(DeviceStatusError::Lost);
        }
        match slot.take() {
            Some(error) => Err(DeviceStatusError::Backend(error)),
            None => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deliberate_destroy_latches_loss_before_calling_the_backend() {
        let status = DeviceStatus::default();
        let mut called = false;
        status.destroy(|| {
            assert_eq!(status.check(), Err(DeviceStatusError::Lost));
            called = true;
        });
        assert!(called);
        status.destroy(|| panic!("destroy must be idempotent"));
        assert_eq!(status.check(), Err(DeviceStatusError::Lost));
    }

    #[test]
    fn callback_latches_loss_across_threads_for_all_later_checks() {
        let status = DeviceStatus::default();
        assert_eq!(status.check(), Ok(()));
        std::thread::scope(|scope| {
            scope.spawn(|| status.mark_lost()).join().unwrap();
        });
        assert_eq!(status.check(), Err(DeviceStatusError::Lost));
        assert_eq!(status.check(), Err(DeviceStatusError::Lost));
    }

    #[test]
    fn loss_takes_priority_over_a_pending_backend_error() {
        let status = DeviceStatus::default();
        status.report_backend_error(|| "validation".into());
        status.mark_lost();
        assert_eq!(status.check(), Err(DeviceStatusError::Lost));
    }

    #[test]
    fn entry_check_reports_the_first_backend_error_once() {
        let status = DeviceStatus::default();
        status.report_backend_error(|| "first".into());
        status.report_backend_error(|| "second".into());
        assert_eq!(
            status.check(),
            Err(DeviceStatusError::Backend("first".into()))
        );
        assert_eq!(status.check(), Ok(()));
    }
}
