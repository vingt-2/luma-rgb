//! Small Win32 helpers: single-instance guard, tray message loop, and system power/shutdown watcher.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerEvent {
    Suspend,
    Resume,
    Shutdown,
}

#[cfg(windows)]
mod imp {
    use super::PowerEvent;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::mpsc;
    use std::thread;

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

    type WndProc = unsafe extern "system" fn(Handle, u32, usize, isize) -> isize;

    #[repr(C)]
    struct WndClassExW {
        cb_size: u32,
        style: u32,
        lpfn_wnd_proc: WndProc,
        cb_cls_extra: i32,
        cb_wnd_extra: i32,
        h_instance: Handle,
        h_icon: Handle,
        h_cursor: Handle,
        hbr_background: Handle,
        lpsz_menu_name: *const u16,
        lpsz_class_name: *const u16,
        h_icon_sm: Handle,
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn CreateEventW(attrs: *const c_void, manual: i32, initial: i32, name: *const u16) -> Handle;
        fn SetEvent(event: Handle) -> i32;
        fn CloseHandle(handle: Handle) -> i32;
        fn WaitForSingleObject(handle: Handle, millis: u32) -> u32;
        fn GetLastError() -> u32;
        fn GetCurrentThreadId() -> u32;
        fn GetModuleHandleW(name: *const u16) -> Handle;
    }

    #[link(name = "advapi32")]
    extern "system" {
        fn RegOpenKeyExW(
            hkey: isize,
            sub_key: *const u16,
            options: u32,
            sam_desired: u32,
            phk_result: *mut isize,
        ) -> i32;
        fn RegQueryValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: *const u32,
            val_type: *mut u32,
            data: *mut u8,
            data_len: *mut u32,
        ) -> i32;
        fn RegSetValueExW(
            hkey: isize,
            value_name: *const u16,
            reserved: u32,
            val_type: u32,
            data: *const u8,
            cb_data: u32,
        ) -> i32;
        fn RegDeleteValueW(hkey: isize, value_name: *const u16) -> i32;
        fn RegCloseKey(hkey: isize) -> i32;
    }

    #[link(name = "user32")]
    extern "system" {
        fn GetMessageW(msg: *mut Msg, hwnd: Handle, min: u32, max: u32) -> i32;
        fn TranslateMessage(msg: *const Msg) -> i32;
        fn DispatchMessageW(msg: *const Msg) -> isize;
        fn PostThreadMessageW(thread: u32, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn PostMessageW(hwnd: Handle, msg: u32, wparam: usize, lparam: isize) -> i32;
        fn AllowSetForegroundWindow(pid: u32) -> i32;
        fn RegisterClassExW(wc: *const WndClassExW) -> u16;
        fn CreateWindowExW(
            ex_style: u32,
            class_name: *const u16,
            window_name: *const u16,
            style: u32,
            x: i32,
            y: i32,
            width: i32,
            height: i32,
            parent: Handle,
            menu: Handle,
            instance: Handle,
            param: *mut c_void,
        ) -> Handle;
        fn DestroyWindow(hwnd: Handle) -> i32;
        fn DefWindowProcW(hwnd: Handle, msg: u32, wparam: usize, lparam: isize) -> isize;
        fn PostQuitMessage(exit_code: i32);
        fn SetWindowLongPtrW(hwnd: Handle, index: i32, new_long: isize) -> isize;
        fn GetWindowLongPtrW(hwnd: Handle, index: i32) -> isize;
    }

    const ERROR_ALREADY_EXISTS: u32 = 183;
    const INFINITE: u32 = u32::MAX;
    const WAIT_OBJECT_0: u32 = 0;
    const WM_NULL: u32 = 0x0000;
    const WM_DESTROY: u32 = 0x0002;
    const WM_CLOSE: u32 = 0x0010;
    const WM_QUERYENDSESSION: u32 = 0x0011;
    const WM_ENDSESSION: u32 = 0x0016;
    const WM_POWERBROADCAST: u32 = 0x0218;
    const PBT_APMSUSPEND: usize = 0x0004;
    const PBT_APMRESUMESUSPEND: usize = 0x0007;
    const PBT_APMRESUMEAUTOMATIC: usize = 0x0012;
    const ASFW_ANY: u32 = u32::MAX;
    const GWLP_USERDATA: i32 = -21;
    const HKEY_CURRENT_USER: isize = -2147483647; // 0x80000001
    const KEY_QUERY_VALUE: u32 = 0x0001;
    const KEY_SET_VALUE: u32 = 0x0002;
    const REG_SZ: u32 = 1;
    const ERROR_SUCCESS: i32 = 0;
    const ERROR_FILE_NOT_FOUND: i32 = 2;

    const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
    const RUN_VALUE_NAME: &str = "LumaRGB";

    fn to_wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(Some(0)).collect()
    }

    pub fn format_startup_command(exe: &std::path::Path) -> String {
        format!("\"{}\" --minimized", exe.display())
    }

    /// Returns true if `HKCU\...\Run\LumaRGB` is currently configured.
    pub fn is_auto_start_enabled() -> bool {
        let subkey = to_wide(RUN_SUBKEY);
        let name = to_wide(RUN_VALUE_NAME);
        unsafe {
            let mut hkey: isize = 0;
            if RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_QUERY_VALUE,
                &mut hkey,
            ) != ERROR_SUCCESS
            {
                return false;
            }
            let mut val_type: u32 = 0;
            let mut len: u32 = 0;
            let res = RegQueryValueExW(
                hkey,
                name.as_ptr(),
                null(),
                &mut val_type,
                null_mut(),
                &mut len,
            );
            RegCloseKey(hkey);
            res == ERROR_SUCCESS && val_type == REG_SZ && len > 2
        }
    }

    /// Adds or removes `HKCU\...\Run\LumaRGB` so Windows launches LumaRGB minimized at login.
    pub fn set_auto_start(enabled: bool) -> Result<(), String> {
        let cmd = if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Could not resolve executable path: {e}"))?;
            Some(to_wide(&format_startup_command(&exe)))
        } else {
            None
        };
        let subkey = to_wide(RUN_SUBKEY);
        let name = to_wide(RUN_VALUE_NAME);
        unsafe {
            let mut hkey: isize = 0;
            let open_res = RegOpenKeyExW(
                HKEY_CURRENT_USER,
                subkey.as_ptr(),
                0,
                KEY_SET_VALUE,
                &mut hkey,
            );
            if open_res != ERROR_SUCCESS {
                return Err(format!("Could not open Run registry key (error {open_res})"));
            }

            let op_res = if let Some(cmd) = cmd {
                RegSetValueExW(
                    hkey,
                    name.as_ptr(),
                    0,
                    REG_SZ,
                    cmd.as_ptr() as *const u8,
                    (cmd.len() * std::mem::size_of::<u16>()) as u32,
                )
            } else {
                let del = RegDeleteValueW(hkey, name.as_ptr());
                if del == ERROR_FILE_NOT_FOUND {
                    ERROR_SUCCESS
                } else {
                    del
                }
            };

            RegCloseKey(hkey);
            if op_res != ERROR_SUCCESS {
                return Err(format!("Could not update login startup entry (error {op_res})"));
            }
            Ok(())
        }
    }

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
            let _ = thread::Builder::new()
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

    /// Hidden top-level Win32 window on a dedicated thread that receives broadcast
    /// `WM_QUERYENDSESSION`, `WM_ENDSESSION`, and `WM_POWERBROADCAST` events even when
    /// the main GUI window is closed to the system tray.
    pub struct PowerWatcher {
        hwnd: isize,
        thread: Option<thread::JoinHandle<()>>,
    }

    struct PowerCallback {
        func: Box<dyn Fn(PowerEvent) + Send + 'static>,
    }

    unsafe extern "system" fn power_wnd_proc(
        hwnd: Handle,
        msg: u32,
        wparam: usize,
        lparam: isize,
    ) -> isize {
        match msg {
            WM_QUERYENDSESSION => 1,
            WM_ENDSESSION => {
                if wparam != 0 {
                    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const PowerCallback;
                    if !ptr.is_null() {
                        ((*ptr).func)(PowerEvent::Shutdown);
                    }
                }
                0
            }
            WM_POWERBROADCAST => {
                let ev = match wparam {
                    PBT_APMSUSPEND => Some(PowerEvent::Suspend),
                    PBT_APMRESUMEAUTOMATIC | PBT_APMRESUMESUSPEND => Some(PowerEvent::Resume),
                    _ => None,
                };
                if let Some(ev) = ev {
                    let ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const PowerCallback;
                    if !ptr.is_null() {
                        ((*ptr).func)(ev);
                    }
                }
                1
            }
            WM_CLOSE => {
                DestroyWindow(hwnd);
                0
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                0
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }

    impl PowerWatcher {
        pub fn start(on_event: impl Fn(PowerEvent) + Send + 'static) -> Option<Self> {
            let (ready_tx, ready_rx) = mpsc::channel::<isize>();
            let handle = thread::Builder::new()
                .name("power-watcher".to_string())
                .spawn(move || unsafe {
                    let hinstance = GetModuleHandleW(null());
                    let class_name: Vec<u16> =
                        "LumaRgbPowerWatcher".encode_utf16().chain(Some(0)).collect();
                    let wc = WndClassExW {
                        cb_size: std::mem::size_of::<WndClassExW>() as u32,
                        style: 0,
                        lpfn_wnd_proc: power_wnd_proc,
                        cb_cls_extra: 0,
                        cb_wnd_extra: 0,
                        h_instance: hinstance,
                        h_icon: null_mut(),
                        h_cursor: null_mut(),
                        hbr_background: null_mut(),
                        lpsz_menu_name: null(),
                        lpsz_class_name: class_name.as_ptr(),
                        h_icon_sm: null_mut(),
                    };
                    let _ = RegisterClassExW(&wc);

                    // Must be a top-level window (parent = NULL, not HWND_MESSAGE) to receive
                    // WM_QUERYENDSESSION, WM_ENDSESSION, and WM_POWERBROADCAST broadcasts.
                    let hwnd = CreateWindowExW(
                        0,
                        class_name.as_ptr(),
                        class_name.as_ptr(),
                        0,
                        0,
                        0,
                        0,
                        0,
                        null_mut(),
                        null_mut(),
                        hinstance,
                        null_mut(),
                    );
                    if hwnd.is_null() {
                        let _ = ready_tx.send(0);
                        return;
                    }

                    let cb = Box::new(PowerCallback {
                        func: Box::new(on_event),
                    });
                    let cb_ptr = Box::into_raw(cb);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, cb_ptr as isize);
                    let _ = ready_tx.send(hwnd as isize);

                    let mut msg = Msg {
                        hwnd: null_mut(),
                        message: 0,
                        wparam: 0,
                        lparam: 0,
                        time: 0,
                        pt: [0; 2],
                        private: 0,
                    };
                    while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }

                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(cb_ptr));
                })
                .ok()?;

            let hwnd = ready_rx.recv().unwrap_or(0);
            if hwnd == 0 {
                let _ = handle.join();
                return None;
            }
            Some(Self {
                hwnd,
                thread: Some(handle),
            })
        }
    }

    impl Drop for PowerWatcher {
        fn drop(&mut self) {
            if self.hwnd != 0 {
                unsafe {
                    PostMessageW(self.hwnd as Handle, WM_CLOSE, 0, 0);
                }
            }
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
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
    use super::PowerEvent;

    pub struct InstanceGuard;

    impl InstanceGuard {
        pub fn acquire(_name: &str, _show_existing: bool) -> Option<Self> {
            Some(Self)
        }
        pub fn listen(self, _on_show: impl Fn() + Send + 'static) {}
    }

    pub struct PowerWatcher;

    impl PowerWatcher {
        pub fn start(_on_event: impl Fn(PowerEvent) + Send + 'static) -> Option<Self> {
            Some(Self)
        }
    }

    pub fn current_thread_id() -> u32 {
        0
    }

    pub fn wake_thread(_thread_id: u32) {}

    pub fn format_startup_command(exe: &std::path::Path) -> String {
        format!("\"{}\" --minimized", exe.display())
    }

    pub fn is_auto_start_enabled() -> bool {
        false
    }

    pub fn set_auto_start(_enabled: bool) -> Result<(), String> {
        Err("Login startup is only supported on Windows".to_string())
    }

    pub fn pump_until(done: impl Fn() -> bool) {
        while !done() {
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

pub use imp::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn power_watcher_starts_and_stops_cleanly() {
        let watcher = PowerWatcher::start(|_| {}).expect("power watcher should initialize");
        drop(watcher);
    }

    #[test]
    fn startup_command_quotes_path_and_starts_minimized() {
        let cmd = format_startup_command(std::path::Path::new(
            r"C:\Users\Test User\AppData\Local\Programs\LumaRGB\luma-rgb.exe",
        ));
        assert_eq!(
            cmd,
            r#""C:\Users\Test User\AppData\Local\Programs\LumaRGB\luma-rgb.exe" --minimized"#
        );
    }
}
