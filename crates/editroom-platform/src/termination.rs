//! Runtime hook for AppKit's `applicationShouldTerminate:` on macOS.
//!
//! GPUI 0.3.0's macOS app delegate (`GPUIApplicationDelegate`, an
//! `NSResponder` subclass built with `ClassBuilder` in
//! `gpui_platform_macos-0.3.0/src/platform.rs:60-161` and installed with
//! `setDelegate:` at `platform.rs:556`) implements
//! `applicationWillFinishLaunching:`, `applicationDidFinishLaunching:`,
//! `applicationShouldHandleReopen:hasVisibleWindows:`,
//! `applicationWillTerminate:`, `applicationDockMenu:`, `application:openURLs:`
//! and the menu selectors, but **not** `applicationShouldTerminate:`. Without
//! that method AppKit terminates at once, so Dock Quit, logout/shutdown,
//! another process's `NSRunningApplication.terminate()` and `NSApp terminate:`
//! skip the app's unsaved-changes panel.
//!
//! The hook adds the missing method to the *actual class* of the running
//! delegate at runtime (`object_getClass` + `class_addMethod`), leaving
//! GPUI's delegate object, its ivars and every other delegate method
//! untouched (so the Dock menu, open URLs, reopen and menu handling keep
//! working). Installing is idempotent and main-thread only. If the delegate
//! class already implements the selector (a future upstream GPUI fix or
//! another hook) it is left alone.
//!
//! Decisions come from a handler the app registers (main thread): it returns
//! [`TerminationDecision::Allow`] (AppKit terminates now), `Defer` (AppKit
//! must wait; the app calls [`reply_macos_termination`] exactly once later)
//! or `Cancel`. The bookkeeping ([`TerminationState`]) is pure and unit
//! tested on every platform.

use std::cell::RefCell;
use std::rc::Rc;

/// What the app wants AppKit to do for an `applicationShouldTerminate:` call.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminationDecision {
    /// No unsaved work: let AppKit terminate now (`NSTerminateNow`).
    Allow,
    /// Unsaved work needs the user's answer: return `NSTerminateLater` and
    /// call [`reply_macos_termination`] once the panel resolves.
    Defer,
    /// Refuse this request now (`NSTerminateCancel`): the app keeps running
    /// and nothing is owed to AppKit.
    Cancel,
}

/// Result of [`install_macos_termination_hook`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TerminationHook {
    /// The method was added to the running app delegate's class.
    Installed,
    /// Already installed earlier in this process; the existing hook and its
    /// handler stay in place.
    AlreadyInstalled,
    /// The delegate class already implements `applicationShouldTerminate:`
    /// (upstream GPUI or another hook); left untouched.
    UpstreamPresent,
    /// Not installed: no NSApplication delegate, not the main thread, or not
    /// macOS.
    Unavailable,
}

/// How AppKit's `applicationShouldTerminate:` call is answered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TerminationReply {
    Now,
    Cancel,
    Later,
}

/// What the trampoline should do next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TerminationStart {
    /// Answer `NSTerminateNow` without invoking the handler.
    AllowNow,
    /// Refuse this call with `NSTerminateCancel` (another request is
    /// pending, or the handler is being invoked right now).
    Busy,
    /// Ask the registered handler for a decision.
    AskHandler,
}

/// Pure bookkeeping for the hook: whether a self-initiated (already approved)
/// quit is on its way, whether an `NSTerminateLater` reply is owed, and
/// whether the handler is being invoked right now. `asking` makes a re-entrant
/// `applicationShouldTerminate:` safe: it is refused instead of calling the
/// handler again or overwriting the pending state.
#[derive(Default, Debug)]
struct TerminationState {
    self_quit: bool,
    pending: bool,
    asking: bool,
}

impl TerminationState {
    /// The app's own approved exit (`quit_app` → `NSApp terminate:`) must not
    /// ask the user a second time.
    fn note_self_quit(&mut self) {
        self.self_quit = true;
    }

    fn begin(&mut self, has_handler: bool) -> TerminationStart {
        if self.self_quit {
            self.self_quit = false;
            return TerminationStart::AllowNow;
        }
        if self.pending || self.asking {
            return TerminationStart::Busy;
        }
        if !has_handler {
            return TerminationStart::AllowNow;
        }
        self.asking = true;
        TerminationStart::AskHandler
    }

    fn decided(&mut self, decision: TerminationDecision) -> TerminationReply {
        self.asking = false;
        match decision {
            TerminationDecision::Allow => TerminationReply::Now,
            TerminationDecision::Defer => {
                self.pending = true;
                TerminationReply::Later
            }
            TerminationDecision::Cancel => TerminationReply::Cancel,
        }
    }

    /// Answers a deferred request; `true` when one was pending and is now
    /// answered, `false` when there was nothing to answer (so repeating a
    /// reply never talks to AppKit twice).
    fn reply(&mut self) -> bool {
        std::mem::take(&mut self.pending)
    }

    #[cfg(test)]
    fn is_pending(&self) -> bool {
        self.pending
    }
}

/// Calls the app handler with a panic guard: a panicking handler cancels the
/// termination request (the app stays running, nothing is owed to AppKit)
/// instead of unwinding through Objective-C.
fn run_handler(handler: &dyn Fn() -> TerminationDecision) -> TerminationDecision {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(handler)) {
        Ok(decision) => decision,
        Err(_) => {
            eprintln!(
                "editroom-platform: applicationShouldTerminate: handler panicked; cancelling this termination request"
            );
            TerminationDecision::Cancel
        }
    }
}

struct HookState {
    state: TerminationState,
    handler: Option<Rc<dyn Fn() -> TerminationDecision>>,
    installed: bool,
}

thread_local! {
    // Main-thread only: the hook is installed on the NSApplication delegate
    // and AppKit calls it on the main thread; the reply / self-quit entry
    // points are main-thread APIs too.
    static HOOK: RefCell<HookState> = RefCell::new(HookState {
        state: TerminationState::default(),
        handler: None,
        installed: false,
    });
}

/// Installs the `applicationShouldTerminate:` hook on the running macOS app
/// delegate's class (see the module docs).
///
/// Call once on the main thread after the `NSApplication` delegate exists
/// (inside GPUI's startup closure works: `Platform::run` sets the delegate
/// before `[NSApp run]` calls `applicationDidFinishLaunching:`). Idempotent:
/// a second call returns [`TerminationHook::AlreadyInstalled`] and keeps the
/// first handler. On non-macOS targets this is a no-op returning
/// [`TerminationHook::Unavailable`].
pub fn install_macos_termination_hook(
    handler: Box<dyn Fn() -> TerminationDecision>,
) -> TerminationHook {
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2::runtime::{AnyClass, AnyObject, Imp, Sel};
        use objc2::{msg_send, sel};
        use objc2_app_kit::NSApplication;

        if HOOK.with(|hook| hook.borrow().installed) {
            return TerminationHook::AlreadyInstalled;
        }
        let Some(mtm) = MainThreadMarker::new() else {
            return TerminationHook::Unavailable;
        };
        let app = NSApplication::sharedApplication(mtm);
        // Raw `delegate` so no NSApplicationDelegate protocol feature is
        // needed; GPUI set it with `-[NSApplication setDelegate:]`.
        let delegate: *mut AnyObject = unsafe { msg_send![&*app, delegate] };
        if delegate.is_null() {
            return TerminationHook::Unavailable;
        }
        // The object's *actual* class (`object_getClass`, i.e. `AnyObject::class`),
        // not the static type: GPUI's GPUIApplicationDelegate.
        let class: &AnyClass = unsafe { &*delegate }.class();
        // `instance_method` walks the superclass chain; NSResponder and
        // NSObject do not implement the selector, so a hit is a real
        // implementation we must not clobber.
        if class
            .instance_method(sel!(applicationShouldTerminate:))
            .is_some()
        {
            return TerminationHook::UpstreamPresent;
        }
        // NSApplicationTerminateReply (NSUInteger) -> 'Q' on 64-bit,
        // self '@', _cmd ':', sender NSApplication* '@'.
        const ENCODING: &std::ffi::CStr = c"Q@:@";
        let implementation: Imp = unsafe {
            std::mem::transmute::<
                extern "C-unwind" fn(*mut AnyObject, Sel, *mut AnyObject) -> usize,
                Imp,
            >(application_should_terminate)
        };
        let added = unsafe {
            objc2::ffi::class_addMethod(
                class as *const AnyClass as *mut AnyClass,
                sel!(applicationShouldTerminate:),
                implementation,
                ENCODING.as_ptr(),
            )
        };
        if !added.as_bool() {
            // The runtime refused (e.g. the class changed under us): never
            // replace an implementation we did not install.
            return TerminationHook::UpstreamPresent;
        }
        HOOK.with(|hook| {
            let mut hook = hook.borrow_mut();
            hook.handler = Some(Rc::from(handler));
            hook.installed = true;
        });
        TerminationHook::Installed
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = handler;
        TerminationHook::Unavailable
    }
}

/// Answers a deferred external termination request (`NSTerminateLater`):
/// `true` lets AppKit finish terminating, `false` cancels the quit and keeps
/// the app running. Returns `false` when no deferred request is pending (a
/// stray or repeated call never talks to AppKit), and off the main thread or
/// on non-macOS targets.
pub fn reply_macos_termination(allow: bool) -> bool {
    #[cfg(target_os = "macos")]
    {
        use objc2::MainThreadMarker;
        use objc2_app_kit::NSApplication;

        let Some(mtm) = MainThreadMarker::new() else {
            return false;
        };
        let pending = HOOK.with(|hook| hook.borrow_mut().state.reply());
        if !pending {
            return false;
        }
        let app = NSApplication::sharedApplication(mtm);
        app.replyToApplicationShouldTerminate(allow);
        true
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = allow;
        false
    }
}

/// Marks the next `applicationShouldTerminate:` as the app's own approved
/// exit (`cx.quit()` → `NSApp terminate:`): the hook answers
/// `NSTerminateNow` instead of asking the unsaved flow again. Consumed once
/// (the first `applicationShouldTerminate:` after this call).
pub fn allow_next_macos_termination() {
    HOOK.with(|hook| hook.borrow_mut().state.note_self_quit());
}

#[cfg(target_os = "macos")]
extern "C-unwind" fn application_should_terminate(
    _this: *mut objc2::runtime::AnyObject,
    _cmd: objc2::runtime::Sel,
    _sender: *mut objc2::runtime::AnyObject,
) -> usize {
    use objc2_app_kit::NSApplicationTerminateReply;

    let has_handler = HOOK.with(|hook| hook.borrow().handler.is_some());
    let start = HOOK.with(|hook| hook.borrow_mut().state.begin(has_handler));
    let decision = match start {
        TerminationStart::AllowNow => return NSApplicationTerminateReply::TerminateNow.0,
        TerminationStart::Busy => {
            eprintln!(
                "editroom-platform: applicationShouldTerminate: a termination request is already pending; cancelling this one"
            );
            return NSApplicationTerminateReply::TerminateCancel.0;
        }
        TerminationStart::AskHandler => {
            // Clone the handler out so the thread-local borrow is not held
            // while the app (GPUI) runs.
            let handler = HOOK.with(|hook| hook.borrow().handler.clone());
            match handler {
                Some(handler) => run_handler(handler.as_ref()),
                None => TerminationDecision::Allow,
            }
        }
    };
    let reply = HOOK.with(|hook| hook.borrow_mut().state.decided(decision));
    match reply {
        TerminationReply::Now => NSApplicationTerminateReply::TerminateNow.0,
        TerminationReply::Cancel => NSApplicationTerminateReply::TerminateCancel.0,
        TerminationReply::Later => NSApplicationTerminateReply::TerminateLater.0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clean_allow_terminates_now_and_owes_nothing() {
        let mut state = TerminationState::default();
        assert_eq!(state.begin(true), TerminationStart::AskHandler);
        assert_eq!(
            state.decided(TerminationDecision::Allow),
            TerminationReply::Now
        );
        assert!(!state.is_pending());
        // A second request asks again (not stuck in "asking").
        assert_eq!(state.begin(true), TerminationStart::AskHandler);
    }

    #[test]
    fn defer_answers_later_and_requires_exactly_one_reply() {
        let mut state = TerminationState::default();
        assert_eq!(state.begin(true), TerminationStart::AskHandler);
        assert_eq!(
            state.decided(TerminationDecision::Defer),
            TerminationReply::Later
        );
        assert!(state.is_pending());
        // While the app owes a reply, another terminate request is refused
        // instead of overwriting the pending state.
        assert_eq!(state.begin(true), TerminationStart::Busy);
        // The reply answers the pending request exactly once.
        assert!(state.reply());
        assert!(!state.is_pending());
        assert!(!state.reply(), "a repeated reply must not reach AppKit");
        // After the reply the hook works again.
        assert_eq!(state.begin(true), TerminationStart::AskHandler);
    }

    #[test]
    fn cancel_answers_now_and_leaves_no_pending_reply() {
        let mut state = TerminationState::default();
        assert_eq!(state.begin(true), TerminationStart::AskHandler);
        assert_eq!(
            state.decided(TerminationDecision::Cancel),
            TerminationReply::Cancel
        );
        assert!(!state.is_pending());
        assert_eq!(
            state.begin(true),
            TerminationStart::AskHandler,
            "not stuck in asking"
        );
    }

    #[test]
    fn no_handler_allows_the_termination() {
        let mut state = TerminationState::default();
        assert_eq!(state.begin(false), TerminationStart::AllowNow);
        assert!(!state.is_pending());
    }

    #[test]
    fn self_quit_allows_once_without_asking_the_handler() {
        let mut state = TerminationState::default();
        state.note_self_quit();
        // The app already asked the user (or had nothing dirty) and called
        // `cx.quit()`: its own NSApp terminate: must pass straight through.
        assert_eq!(state.begin(true), TerminationStart::AllowNow);
        // Only once: a later external terminate asks the handler again.
        assert_eq!(state.begin(true), TerminationStart::AskHandler);
        assert_eq!(
            state.decided(TerminationDecision::Defer),
            TerminationReply::Later
        );
    }

    #[test]
    fn reentrant_should_terminate_while_asking_is_refused() {
        // A handler that triggers another terminate while it runs cannot
        // re-enter the handler or corrupt the state: begin() returns Busy.
        let mut state = TerminationState::default();
        assert_eq!(state.begin(true), TerminationStart::AskHandler);
        assert_eq!(state.begin(true), TerminationStart::Busy);
        // The original call still decides normally.
        assert_eq!(
            state.decided(TerminationDecision::Cancel),
            TerminationReply::Cancel
        );
        assert!(!state.is_pending());
    }

    #[test]
    fn a_panicking_handler_cancels_the_request() {
        let decision = run_handler(&|| panic!("boom in handler"));
        assert_eq!(decision, TerminationDecision::Cancel);
        // A normal handler passes its decision through untouched.
        assert_eq!(
            run_handler(&|| TerminationDecision::Defer),
            TerminationDecision::Defer
        );
        assert_eq!(
            run_handler(&|| TerminationDecision::Allow),
            TerminationDecision::Allow
        );
    }

    #[test]
    fn reply_before_defer_is_ignored() {
        // A stray reply before any Later is a no-op (nothing is owed).
        let mut state = TerminationState::default();
        assert!(!state.reply());
        assert_eq!(state.begin(true), TerminationStart::AskHandler);
    }

    #[cfg(not(target_os = "macos"))]
    #[test]
    fn the_macos_hook_is_a_no_op_off_macos() {
        let hook = install_macos_termination_hook(Box::new(|| TerminationDecision::Defer));
        assert_eq!(hook, TerminationHook::Unavailable);
        assert!(!reply_macos_termination(true));
        assert!(!reply_macos_termination(false));
        allow_next_macos_termination();
    }
}
