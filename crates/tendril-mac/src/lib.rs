//! Tells the person's keys and mouse from Tendril's own on macOS.
//!
//! Every input event says which process posted it, and carries a number its poster may set. Keys
//! and mice themselves have process 0. Tendril marks what it posts with [`OURS`], and types text
//! through System Events, so what is left came from the person: their own hands, a remote screen,
//! or a program that turns their keys into others.

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The mark on events Tendril posts, in the event's user data field.
pub const OURS: i64 = 0x7e4d_7213;

/// The process that types text for Tendril.
const TYPIST: &str = "System Events";

/// How long ago the last input arrived, whoever sent it.
#[must_use]
pub fn since_last_input() -> Option<Duration> {
    imp::since_last_input()
}

/// Whether macOS lets this process take pictures of the screen. Asking takes none and shows nothing.
///
/// macOS answers a process once: after a "no" it takes a new process to hear of a change.
#[must_use]
pub fn may_record_screen() -> bool {
    imp::may_record_screen()
}

/// Watches for input that Tendril did not send, until dropped.
pub struct Watch {
    last: Arc<Mutex<Option<Instant>>>,
    _tap: imp::Tap,
}

impl Watch {
    /// `None` when macOS does not allow it: that takes Accessibility, as sending input does.
    #[must_use]
    pub fn start() -> Option<Self> {
        let last = Arc::new(Mutex::new(None));
        let tap = imp::Tap::start(Arc::clone(&last))?;
        Some(Self { last, _tap: tap })
    }

    /// When the person last pressed a key or button, moved the mouse or scrolled.
    #[must_use]
    pub fn last_touch(&self) -> Option<Instant> {
        self.last.lock().ok().and_then(|last| *last)
    }
}

/// Whether an event is the person's, from its poster's mark, process and name.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn is_persons(mark: i64, process: i64, name: impl FnOnce() -> Option<String>) -> bool {
    mark != OURS && (process == 0 || name().as_deref() != Some(TYPIST))
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    pub struct Tap;

    impl Tap {
        pub fn start(_last: Arc<Mutex<Option<Instant>>>) -> Option<Self> {
            None
        }
    }

    pub fn since_last_input() -> Option<Duration> {
        None
    }

    pub fn may_record_screen() -> bool {
        false
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use std::ffi::c_void;
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};

    use super::is_persons;

    type EventRef = *mut c_void;
    type TapCallback = extern "C" fn(*mut c_void, u32, EventRef, *mut c_void) -> EventRef;

    const HID_SYSTEM_STATE: i32 = 1;
    const ANY_INPUT: u32 = u32::MAX;
    const SESSION_TAP: u32 = 1;
    const TAIL: u32 = 1;
    const LISTEN_ONLY: u32 = 1;
    const FILTER: u32 = 0;
    const FIELD_PROCESS: u32 = 41;
    const FIELD_USER_DATA: u32 = 42;
    const TAP_TIMED_OUT: u32 = 0xffff_fffe;

    /// Buttons down, movement and dragging, keys and modifiers down, and scrolling.
    const TOUCHES: [u32; 11] = [1, 3, 5, 6, 7, 10, 12, 22, 25, 27, 29];

    #[link(name = "ApplicationServices", kind = "framework")]
    unsafe extern "C" {
        fn CGEventSourceSecondsSinceLastEventType(state: i32, event_type: u32) -> f64;
        fn CGPreflightListenEventAccess() -> bool;
        fn CGPreflightScreenCaptureAccess() -> bool;
        fn AXIsProcessTrusted() -> bool;
        fn CGEventTapCreate(
            tap: u32,
            place: u32,
            options: u32,
            events: u64,
            callback: TapCallback,
            info: *mut c_void,
        ) -> *mut c_void;
        fn CGEventTapEnable(tap: *mut c_void, enable: bool);
        fn CGEventGetIntegerValueField(event: EventRef, field: u32) -> i64;
    }

    #[link(name = "CoreFoundation", kind = "framework")]
    unsafe extern "C" {
        static kCFRunLoopCommonModes: *const c_void;
        fn CFMachPortCreateRunLoopSource(
            allocator: *const c_void,
            port: *mut c_void,
            order: isize,
        ) -> *mut c_void;
        fn CFRunLoopGetCurrent() -> *mut c_void;
        fn CFRunLoopAddSource(run_loop: *mut c_void, source: *mut c_void, mode: *const c_void);
        fn CFRunLoopRun();
        fn CFRunLoopStop(run_loop: *mut c_void);
        fn CFMachPortInvalidate(port: *mut c_void);
        fn CFRetain(object: *const c_void) -> *const c_void;
        fn CFRelease(object: *const c_void);
    }

    unsafe extern "C" {
        fn proc_name(process: i32, buffer: *mut c_void, size: u32) -> i32;
    }

    pub fn since_last_input() -> Option<Duration> {
        // SAFETY: a plain query without pointers.
        let seconds =
            unsafe { CGEventSourceSecondsSinceLastEventType(HID_SYSTEM_STATE, ANY_INPUT) };
        Duration::try_from_secs_f64(seconds).ok()
    }

    pub fn may_record_screen() -> bool {
        // SAFETY: a plain query without arguments.
        unsafe { CGPreflightScreenCaptureAccess() }
    }

    /// An event tap on a thread of its own.
    pub struct Tap {
        run_loop: RunLoop,
        thread: Option<JoinHandle<()>>,
    }

    struct RunLoop(*mut c_void);

    // SAFETY: Core Foundation lets any thread stop a run loop, and `RunLoop` is used for no more.
    unsafe impl Send for RunLoop {}
    // SAFETY: as above.
    unsafe impl Sync for RunLoop {}

    struct Listener {
        port: *mut c_void,
        last: Arc<Mutex<Option<Instant>>>,
    }

    impl Tap {
        pub fn start(last: Arc<Mutex<Option<Instant>>>) -> Option<Self> {
            let (started, starts) = mpsc::channel();
            let thread = std::thread::spawn(move || listen(last, &started));
            let run_loop = starts.recv_timeout(Duration::from_secs(2)).ok()??;
            Some(Self {
                run_loop,
                thread: Some(thread),
            })
        }
    }

    impl Drop for Tap {
        fn drop(&mut self) {
            // SAFETY: `listen` retained the run loop for this.
            unsafe {
                CFRunLoopStop(self.run_loop.0);
                CFRelease(self.run_loop.0);
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    fn listen(last: Arc<Mutex<Option<Instant>>>, started: &mpsc::Sender<Option<RunLoop>>) {
        // SAFETY: the port, its source and `listener` live until the run loop has stopped and the
        // port is invalid, after which macOS calls `on_event` no more. `on_event` only borrows
        // `listener` and reads the event.
        unsafe {
            // Asking before being allowed would put a prompt on the person's screen.
            let options = if CGPreflightListenEventAccess() {
                LISTEN_ONLY
            } else if AXIsProcessTrusted() {
                FILTER
            } else {
                let _ = started.send(None);
                return;
            };
            let listener = Box::into_raw(Box::new(Listener {
                port: std::ptr::null_mut(),
                last,
            }));
            let events = TOUCHES
                .iter()
                .fold(0_u64, |mask, event| mask | (1 << event));
            let port = CGEventTapCreate(
                SESSION_TAP,
                TAIL,
                options,
                events,
                on_event,
                listener.cast(),
            );
            if port.is_null() {
                drop(Box::from_raw(listener));
                let _ = started.send(None);
                return;
            }
            (*listener).port = port;
            let source = CFMachPortCreateRunLoopSource(std::ptr::null(), port, 0);
            let run_loop = CFRunLoopGetCurrent();
            CFRunLoopAddSource(run_loop, source, kCFRunLoopCommonModes);
            CGEventTapEnable(port, true);
            CFRetain(run_loop);
            let _ = started.send(Some(RunLoop(run_loop)));
            CFRunLoopRun();
            CGEventTapEnable(port, false);
            CFMachPortInvalidate(port);
            CFRelease(source);
            CFRelease(port);
            drop(Box::from_raw(listener));
        }
    }

    extern "C" fn on_event(
        _proxy: *mut c_void,
        event_type: u32,
        event: EventRef,
        info: *mut c_void,
    ) -> EventRef {
        // SAFETY: `info` is the `Listener` given to CGEventTapCreate, which outlives the tap, and macOS passes a valid event for every type in the mask.
        unsafe {
            let listener = &*info.cast::<Listener>();
            if event_type == TAP_TIMED_OUT {
                CGEventTapEnable(listener.port, true);
            } else if TOUCHES.contains(&event_type) {
                let process = CGEventGetIntegerValueField(event, FIELD_PROCESS);
                let mark = CGEventGetIntegerValueField(event, FIELD_USER_DATA);
                if is_persons(mark, process, || name_of(process))
                    && let Ok(mut last) = listener.last.lock()
                {
                    *last = Some(Instant::now());
                }
            }
        }
        event
    }

    fn name_of(process: i64) -> Option<String> {
        let mut buffer = [0_u8; 128];
        // SAFETY: proc_name writes at most the size it is given.
        let length = unsafe {
            proc_name(
                i32::try_from(process).ok()?,
                buffer.as_mut_ptr().cast(),
                128,
            )
        };
        let name = buffer.get(..usize::try_from(length).ok()?)?;
        String::from_utf8(name.to_vec()).ok()
    }
}

#[cfg(test)]
mod tests {
    use super::{OURS, is_persons};

    #[test]
    fn hands_are_the_persons_and_marked_events_are_not() {
        assert!(is_persons(0, 0, || None));
        assert!(!is_persons(OURS, 812, || None));
    }

    #[test]
    fn typing_through_system_events_is_ours_and_other_programs_are_not() {
        assert!(!is_persons(0, 812, || Some("System Events".to_owned())));
        assert!(is_persons(0, 812, || Some("screensharingd".to_owned())));
        assert!(is_persons(0, 812, || None));
    }
}
