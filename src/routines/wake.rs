//! The Mac woke from sleep (`NSWorkspaceDidWakeNotification`): the routines' timer looks at
//! once, so a slot slept through is caught up on wake, not up to a minute later. Main thread
//! only; it needs a window server, so it's checked by hand (a log line on each wake).

use objc2::rc::Retained;
use objc2::{AllocAnyThread, DefinedClass, define_class, msg_send, sel};
use objc2_app_kit::{NSWorkspace, NSWorkspaceDidWakeNotification};
use objc2_foundation::{NSNotification, NSObject, NSObjectProtocol};

struct Ivars {
    on_wake: Box<dyn Fn() + Send + Sync>,
}

define_class!(
    // SAFETY: NSObject has no subclassing requirements, and `Observer` doesn't implement Drop.
    #[unsafe(super(NSObject))]
    #[name = "AilfredWakeObserver"]
    #[ivars = Ivars]
    struct Observer;

    unsafe impl NSObjectProtocol for Observer {}

    impl Observer {
        #[unsafe(method(didWake:))]
        fn did_wake(&self, _: &NSNotification) {
            // Never a panic into AppKit.
            let _ = std::io::Write::write_all(&mut std::io::stderr(), b"Ailfred: the Mac woke; the routines look again\n");
            (self.ivars().on_wake)();
        }
    }
);

/// Calls `on_wake` each time the Mac wakes from sleep, for as long as the app runs.
pub fn observe(on_wake: impl Fn() + Send + Sync + 'static) {
    let observer: Retained<Observer> = {
        let this = Observer::alloc().set_ivars(Ivars { on_wake: Box::new(on_wake) });
        // SAFETY: NSObject's plain initializer.
        unsafe { msg_send![super(this), init] }
    };
    let center = NSWorkspace::sharedWorkspace().notificationCenter();
    // SAFETY: the observer answers `didWake:` with one NSNotification argument, and it is kept
    // alive (leaked below) for as long as the center may call it.
    unsafe { center.addObserver_selector_name_object(&observer, sel!(didWake:), Some(NSWorkspaceDidWakeNotification), None) };
    std::mem::forget(observer);
}
