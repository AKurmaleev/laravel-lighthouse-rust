use std::any::Any;
use std::future::Future;
use std::panic::AssertUnwindSafe;

use futures_util::FutureExt;

type PanicPayload = Box<dyn Any + Send>;

struct CombinedFailures {
    body: PanicPayload,
    cleanup: PanicPayload,
}

pub(crate) async fn run_with_cleanup<B, C>(body: B, cleanup: C)
where
    B: Future<Output = ()>,
    C: Future<Output = ()>,
{
    // Poll cleanup after either body outcome; never repoll a failed future.
    let body_outcome = AssertUnwindSafe(body).catch_unwind().await;
    let cleanup_outcome = AssertUnwindSafe(cleanup).catch_unwind().await;
    match (body_outcome, cleanup_outcome) {
        (Ok(()), Ok(())) => (),
        (Err(body), Ok(())) => std::panic::resume_unwind(body),
        (Ok(()), Err(cleanup)) => std::panic::resume_unwind(cleanup),
        (Err(body), Err(cleanup)) => {
            std::panic::resume_unwind(Box::new(CombinedFailures { body, cleanup }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super as baseline;
    use super::{CombinedFailures, PanicPayload};
    use std::cell::Cell;
    use std::future::Future;
    use std::panic::{AssertUnwindSafe, panic_any};
    use std::pin::pin;
    use std::task::{Context, Poll, Waker};

    use futures_util::FutureExt;

    #[derive(Debug, PartialEq, Eq)]
    struct BodyPanic(u32);

    #[derive(Debug, PartialEq, Eq)]
    struct ClosePanic(u32);

    fn poll_immediate<F: Future>(future: F) -> F::Output {
        let mut future = pin!(future);
        let mut context = Context::from_waker(Waker::noop());
        match future.as_mut().poll(&mut context) {
            Poll::Ready(output) => output,
            Poll::Pending => panic!("specimen futures must complete in one poll; no executor is admitted"),
        }
    }

    fn observe(body_panics: bool, close_panics: bool) -> Result<(), PanicPayload> {
        let stage = Cell::new(0);
        let close_attempts = Cell::new(0);
        let close_completed = Cell::new(false);
        // Local Cells are intentionally inspected after capture; mutations are complete writes,
        // no borrow/lock guard survives, and both panic payloads own only plain integer markers.
        let outcome = poll_immediate(
            AssertUnwindSafe(baseline::run_with_cleanup(
                async {
                    assert_eq!(stage.replace(1), 0, "body must run first and once");
                    if body_panics {
                        panic_any(BodyPanic(17));
                    }
                },
                async {
                    assert_eq!(stage.replace(2), 1, "cleanup must run after the body");
                    close_attempts.set(close_attempts.get() + 1);
                    if close_panics {
                        panic_any(ClosePanic(29));
                    }
                    close_completed.set(true);
                },
            ))
            .catch_unwind(),
        );
        assert_eq!(stage.get(), 2, "cleanup must be polled before returning an outcome");
        assert_eq!(close_attempts.get(), 1, "cleanup must be attempted exactly once");
        assert_eq!(close_completed.get(), !close_panics);
        outcome
    }

    #[test]
    fn body_pass_close_pass_returns_unit_after_cleanup() {
        assert!(observe(false, false).is_ok());
    }

    #[test]
    fn body_fail_close_pass_retains_original_body_payload() {
        let panic = observe(true, false).expect_err("body panic must not become success");
        assert_eq!(panic.downcast_ref::<BodyPanic>(), Some(&BodyPanic(17)));
    }

    #[test]
    fn body_pass_close_fail_retains_original_cleanup_payload() {
        let panic = observe(false, true).expect_err("cleanup panic must not become success");
        assert_eq!(panic.downcast_ref::<ClosePanic>(), Some(&ClosePanic(29)));
    }

    #[test]
    fn body_fail_close_fail_retains_both_original_payloads() {
        let panic = observe(true, true).expect_err("dual failure must not become success");
        if let Some(cleanup) = panic.downcast_ref::<ClosePanic>() {
            assert_eq!(cleanup, &ClosePanic(29), "unexpected cleanup-only panic marker");
            panic!("dual-failure regression: cleanup-only panic loses the saved original body payload");
        }
        let failures = panic
            .downcast_ref::<CombinedFailures>()
            .expect("unexpected dual-failure payload: expected CombinedFailures after excluding cleanup-only panic");
        assert_eq!(failures.body.downcast_ref::<BodyPanic>(), Some(&BodyPanic(17)));
        assert_eq!(failures.cleanup.downcast_ref::<ClosePanic>(), Some(&ClosePanic(29)));
    }
}
