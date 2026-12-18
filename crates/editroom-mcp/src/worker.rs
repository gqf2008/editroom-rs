//! The single tool worker: one thread owns the `Editor`, tool calls run one
//! at a time, and a call that waits longer than the busy timeout is turned
//! away without running (the original's busy reply: nothing changed).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::protocol::ToolError;
use crate::util::lock;

/// What the worker thread runs. Implemented by the tool engine and by test
/// doubles.
pub(crate) trait WorkerHandler: Send + 'static {
    /// Runs one tool. `name` was validated against the registry.
    fn call(&mut self, name: &str, args: Value) -> Result<Value, ToolError>;
    /// Runs once when the worker stops (auto-save, flushing).
    fn shutdown(&mut self) {}
    /// A flag the worker sets before asking the worker thread to stop, so a
    /// long in-flight call (an export) can stop early instead of blocking
    /// shutdown. Handlers that never block may ignore it.
    fn cancel_flag(&self) -> Option<Arc<AtomicBool>> {
        None
    }
}

/// The result of submitting a tool call.
pub(crate) enum CallOutcome {
    Done(Result<Value, ToolError>),
    /// The call was still queued at the deadline and was cancelled: it did
    /// not run and nothing changed.
    Busy,
    /// The worker thread is gone.
    Stopped,
}

enum Command {
    Call {
        name: String,
        args: Value,
        slot: Arc<Slot>,
    },
    Shutdown {
        ack: Sender<()>,
    },
}

struct Slot {
    state: Mutex<SlotState>,
    cv: Condvar,
}

enum SlotState {
    Queued,
    Running,
    Done(Option<Result<Value, ToolError>>),
    Cancelled,
}

impl Slot {
    fn new() -> Slot {
        Slot {
            state: Mutex::new(SlotState::Queued),
            cv: Condvar::new(),
        }
    }
}

/// How long `shutdown` waits for the queued shutdown command to be handled
/// (an in-flight export cancels itself when the flag flips).
const SHUTDOWN_ACK_TIMEOUT: Duration = Duration::from_secs(10);
/// How long `shutdown` waits for the worker thread to be joined before it
/// leaves it to exit on its own.
const SHUTDOWN_JOIN_TIMEOUT: Duration = Duration::from_secs(5);

/// Handle to the worker thread. Dropping (or `shutdown`) asks the handler to
/// stop (setting its cancel flag for in-flight exports), waits for the
/// shutdown hook and joins with a bound.
pub(crate) struct Worker {
    tx: Sender<Command>,
    handle: Mutex<Option<JoinHandle<()>>>,
    cancel: Option<Arc<AtomicBool>>,
}

impl Worker {
    /// Spawns the single worker thread owning `handler`. A handler panic is
    /// caught and turned into a tool error so the worker stays alive.
    pub(crate) fn spawn<H: WorkerHandler>(mut handler: H) -> std::io::Result<Worker> {
        let cancel = handler.cancel_flag();
        let (tx, rx) = mpsc::channel::<Command>();
        let handle = thread::Builder::new()
            .name("editroom-mcp-worker".to_owned())
            .spawn(move || {
                while let Ok(command) = rx.recv() {
                    match command {
                        Command::Call { name, args, slot } => {
                            {
                                let mut state = lock(&slot.state);
                                if matches!(*state, SlotState::Cancelled) {
                                    // Already answered as busy: the call must not run.
                                    continue;
                                }
                                *state = SlotState::Running;
                            }
                            let outcome = match catch_unwind(AssertUnwindSafe(|| {
                                handler.call(&name, args)
                            })) {
                                Ok(result) => result,
                                Err(_) => {
                                    eprintln!(
                                        "editroom-mcp: the tool handler panicked while running {name}"
                                    );
                                    Err(ToolError::new(format!(
                                        "internal error: the handler for {name} panicked; the project may be unchanged"
                                    )))
                                }
                            };
                            {
                                let mut state = lock(&slot.state);
                                *state = SlotState::Done(Some(outcome));
                            }
                            slot.cv.notify_all();
                        }
                        Command::Shutdown { ack } => {
                            let _ = catch_unwind(AssertUnwindSafe(|| handler.shutdown()));
                            let _ = ack.send(());
                            break;
                        }
                    }
                }
            })?;
        Ok(Worker {
            tx,
            handle: Mutex::new(Some(handle)),
            cancel,
        })
    }

    /// Submits a tool call and waits up to `wait` for the worker to take it.
    /// Once taken, the call runs to completion.
    pub(crate) fn call(&self, name: &str, args: Value, wait: Duration) -> CallOutcome {
        let slot = Arc::new(Slot::new());
        let command = Command::Call {
            name: name.to_owned(),
            args,
            slot: Arc::clone(&slot),
        };
        if self.tx.send(command).is_err() {
            return CallOutcome::Stopped;
        }
        let deadline = Instant::now() + wait;
        let mut state = lock(&slot.state);
        loop {
            match &*state {
                SlotState::Queued => {
                    let now = Instant::now();
                    if now >= deadline {
                        *state = SlotState::Cancelled;
                        return CallOutcome::Busy;
                    }
                    let result = match slot.cv.wait_timeout(state, deadline - now) {
                        Ok(pair) => pair.0,
                        Err(poisoned) => poisoned.into_inner().0,
                    };
                    state = result;
                }
                SlotState::Running => {
                    state = match slot.cv.wait(state) {
                        Ok(guard) => guard,
                        Err(poisoned) => poisoned.into_inner(),
                    };
                }
                SlotState::Done(result) => {
                    let result = result.clone().unwrap_or_else(|| {
                        Err(ToolError::new("internal error: empty worker result"))
                    });
                    return CallOutcome::Done(result);
                }
                SlotState::Cancelled => return CallOutcome::Busy,
            }
        }
    }

    /// Stops the worker: sets the handler's cancel flag (so an in-flight
    /// export aborts instead of waiting out its timeout), queues the
    /// shutdown command, waits for the shutdown hook and joins the thread
    /// with a bound. Idempotent.
    pub(crate) fn shutdown(&self) {
        let mut guard = lock(&self.handle);
        let Some(handle) = guard.take() else {
            return;
        };
        if let Some(cancel) = &self.cancel {
            cancel.store(true, Ordering::SeqCst);
        }
        let (ack_tx, ack_rx) = mpsc::channel();
        let _ = self.tx.send(Command::Shutdown { ack: ack_tx });
        let _ = ack_rx.recv_timeout(SHUTDOWN_ACK_TIMEOUT);
        // std has no join-with-timeout: wait for the thread on a helper and
        // bound how long shutdown blocks on it.
        let (done_tx, done_rx) = mpsc::channel();
        let waiter = thread::Builder::new()
            .name("editroom-mcp-worker-join".to_owned())
            .spawn(move || {
                let _ = handle.join();
                let _ = done_tx.send(());
            });
        match waiter {
            Ok(waiter) => {
                if done_rx.recv_timeout(SHUTDOWN_JOIN_TIMEOUT).is_ok() {
                    let _ = waiter.join();
                } else {
                    // The helper stays around until the worker exits; the
                    // server does not block on a stuck handler any longer.
                    eprintln!(
                        "editroom-mcp: the worker is still finishing; leaving it to exit on its own"
                    );
                }
            }
            Err(error) => {
                eprintln!("editroom-mcp: could not start the worker join thread: {error}");
            }
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;

    struct SlowCounter {
        calls: Arc<AtomicUsize>,
        shutdowns: Arc<AtomicUsize>,
        delay: Duration,
    }

    impl WorkerHandler for SlowCounter {
        fn call(&mut self, name: &str, args: Value) -> Result<Value, ToolError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            if name == "slow" {
                thread::sleep(self.delay);
            }
            if name == "panic" {
                panic!("intentional worker panic in test");
            }
            Ok(json!({"name": name, "args": args}))
        }

        fn shutdown(&mut self) {
            self.shutdowns.fetch_add(1, Ordering::SeqCst);
        }
    }

    #[test]
    fn calls_are_serial_and_results_come_back() {
        let calls = Arc::new(AtomicUsize::new(0));
        let shutdowns = Arc::new(AtomicUsize::new(0));
        let worker = Worker::spawn(SlowCounter {
            calls: Arc::clone(&calls),
            shutdowns: Arc::clone(&shutdowns),
            delay: Duration::from_millis(1),
        })
        .expect("worker");
        match worker.call("echo", json!({"n": 1}), Duration::from_secs(5)) {
            CallOutcome::Done(Ok(value)) => assert_eq!(value["args"]["n"], json!(1)),
            _ => panic!("expected a completed result"),
        }
        worker.shutdown();
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            shutdowns.load(Ordering::SeqCst),
            1,
            "shutdown hook ran once"
        );
        worker.shutdown();
        assert_eq!(
            shutdowns.load(Ordering::SeqCst),
            1,
            "shutdown is idempotent"
        );
    }

    #[test]
    fn a_call_not_taken_in_time_is_busy_and_never_runs() {
        let calls = Arc::new(AtomicUsize::new(0));
        let worker = Worker::spawn(SlowCounter {
            calls: Arc::clone(&calls),
            shutdowns: Arc::new(AtomicUsize::new(0)),
            delay: Duration::from_millis(250),
        })
        .expect("worker");
        // The first call occupies the worker; run it in a scoped thread
        // through a shared reference.
        let busy_result = thread::scope(|scope| {
            let first = scope.spawn(|| worker.call("slow", json!({}), Duration::from_secs(5)));
            thread::sleep(Duration::from_millis(30));
            let second = worker.call("second", json!({}), Duration::from_millis(40));
            let second_was_busy = matches!(second, CallOutcome::Busy);
            let first_outcome = first.join().expect("first call thread");
            let first_was_done = matches!(first_outcome, CallOutcome::Done(Ok(_)));
            (second_was_busy, first_was_done)
        });
        assert_eq!(busy_result, (true, true));
        // Only the slow call ran; the busy one was skipped.
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        worker.shutdown();
    }

    #[test]
    fn a_panicking_handler_becomes_an_error_and_the_worker_survives() {
        let calls = Arc::new(AtomicUsize::new(0));
        let worker = Worker::spawn(SlowCounter {
            calls,
            shutdowns: Arc::new(AtomicUsize::new(0)),
            delay: Duration::from_millis(1),
        })
        .expect("worker");
        match worker.call("panic", json!({}), Duration::from_secs(5)) {
            CallOutcome::Done(Err(error)) => assert!(error.message.contains("panicked")),
            _ => panic!("expected a tool error for the panic"),
        }
        match worker.call("echo", json!({"ok": true}), Duration::from_secs(5)) {
            CallOutcome::Done(Ok(value)) => assert_eq!(value["args"]["ok"], json!(true)),
            _ => panic!("the worker must still answer after a caught panic"),
        }
        worker.shutdown();
    }

    struct Cancellable {
        cancel: Arc<AtomicBool>,
        started: Arc<AtomicBool>,
    }

    impl WorkerHandler for Cancellable {
        fn call(&mut self, _name: &str, _args: Value) -> Result<Value, ToolError> {
            self.started.store(true, Ordering::SeqCst);
            while !self.cancel.load(Ordering::SeqCst) {
                thread::sleep(Duration::from_millis(5));
            }
            Err(ToolError::new("export cancelled"))
        }

        fn cancel_flag(&self) -> Option<Arc<AtomicBool>> {
            Some(Arc::clone(&self.cancel))
        }
    }

    #[test]
    fn shutdown_sets_the_cancel_flag_so_an_inflight_call_stops_quickly() {
        let cancel = Arc::new(AtomicBool::new(false));
        let started = Arc::new(AtomicBool::new(false));
        let worker = Worker::spawn(Cancellable {
            cancel: Arc::clone(&cancel),
            started: Arc::clone(&started),
        })
        .expect("worker");
        let outcome = thread::scope(|scope| {
            let call = scope.spawn(|| worker.call("long", json!({}), Duration::from_secs(5)));
            let wait_until = Instant::now() + Duration::from_secs(5);
            while !started.load(Ordering::SeqCst) {
                assert!(Instant::now() < wait_until, "the call should start");
                thread::sleep(Duration::from_millis(5));
            }
            let started_shutdown = Instant::now();
            worker.shutdown();
            assert!(
                started_shutdown.elapsed() < Duration::from_secs(3),
                "shutdown must not wait out a long in-flight call: {:?}",
                started_shutdown.elapsed()
            );
            call.join().expect("call thread")
        });
        assert!(cancel.load(Ordering::SeqCst), "the cancel flag was set");
        match outcome {
            CallOutcome::Done(Err(error)) => assert!(error.message.contains("cancelled")),
            _ => panic!("expected the cancelled call's error"),
        }
    }

    #[test]
    fn calls_after_shutdown_are_stopped() {
        let worker = Worker::spawn(SlowCounter {
            calls: Arc::new(AtomicUsize::new(0)),
            shutdowns: Arc::new(AtomicUsize::new(0)),
            delay: Duration::from_millis(1),
        })
        .expect("worker");
        worker.shutdown();
        assert!(matches!(
            worker.call("echo", json!({}), Duration::from_secs(1)),
            CallOutcome::Stopped
        ));
    }
}
