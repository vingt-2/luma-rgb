//! Small Win32 helpers: single-instance guard and the message loop that runs while no window is open.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};

    type Handle = *mut c_void;

    #[repr(C)]
    struct Msg {
        hwnd: Handle,
        message: u32,
        wparam: usize,
        lparam: isize,
        time: u32,
        pt: [i32; 2],
        private: u32,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateEventW(attrs: *const c_void, manual: i32, initial: i32, name: *const u16) -> Handle;
        fn SetEvent(event: Handle) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        fn WaitForSingleObject(handle: Handle, millis: u32) -> u32;
        fn GetLastError() -> u32;
        fn GetCurrentThreadId() -> u32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostThreadMessageW(thread: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn AllowSetForegroundWindow(pid: u32) -> i32;
    }

    const ERROR_ALREADY_EXISTS: u32 = 183;
    const INFINITE: u32 = u32::MAX;
    const WAIT_OBJECT_0: u32 = 0;
    const WM_NULL: u32 = 0;
    const ASFW_ANY: u32 = u32::MAX;

    /// Owns the named event that marks this process as the running instance.
    pub struct InstanceGuard {
        event: isize,
    }

    impl InstanceGuard {
        /// Returns `None` if another instance is already running. In that case the other
        /// instance is asked to show its window when `show_existing` is set.
        pub fn acquire(name: &str, show_existing: bool) -> Option<Self> {
            let wide: Vec<u16> = name.encode_utf16().chain(Some(0)).collect();
            unsafe {
                let event = CreateEventW(null(), 0, 0, wide.as_ptr());
                let already_running = GetLastError() == ERROR_ALREADY_EXISTS;
                if !event.is_null() && already_running {
                    if show_existing {
                        AllowSetForegroundWindow(ASFW_ANY);
                        SetEvent(event);
                    }
                    CloseHandle(event);
                    return None;
                }
                Some(Self {
                    event: event as isize,
                })
            }
        }

        /// Calls `on_show` whenever a second launch asks this instance to show itself.
        /// The event stays open for the life of the process.
        pub fn listen(self, on_show: impl Fn() + Send + 'static) {
            if self.event == 0 {
                return;
            }
            let _ = std::thread::Builder::new()
                .name("instance-listener".to_string())
                .spawn(move || {
                    while unsafe { WaitForSingleObject(self.event as Handle, INFINITE) }
                        == WAIT_OBJECT_0
                    {
                        on_show();
                    }
                });
        }
    }

    pub fn current_thread_id() -> u32 {
        unsafe { GetCurrentThreadId() }
    }

    /// Makes `pump_until` on the given thread re-check its condition.
    pub fn wake_thread(thread_id: u32) {
        unsafe {
            PostThreadMessageW(thread_id, WM_NULL, 0, 0);
        }
    }

    /// Dispatches window messages (the tray icon needs them) until `done` returns true.
    /// Blocks without using CPU while there is nothing to do.
    pub fn pump_until(done: impl Fn() -> bool) {
        let mut msg = Msg {
            hwnd: null_mut(),
            message: 0,
            wparam: 0,
            lparam: 0,
            time: 0,
            pt: [0; 2],
            private: 0,
        };
        while !done() {
            unsafe {
                // 0 is WM_QUIT, which only a finished window loop could have left behind.
                match GetMessageW(&mut msg, null_mut(), 0, 0) {
                    -1 => return,
                    0 => continue,
                    _ => {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
    }
}

#[cfg(not(windows))]
mod imp {
    pub struct InstanceGuard;

    impl InstanceGuard {
        pub fn acquire(_name: &str, _show_existing: bool) -> Option<Self> {
            Some(Self)
        }
        pub fn listen(self, _on_show: impl Fn() + Send + 'static) {}
    }

    pub fn current_thread_id() -> u32 {
        0
    }

    pub fn wake_thread(_thread_id: u32) {}

    pub fn pump_until(done: impl Fn() -> bool) {
        while !done() {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

pub use imp::*;
