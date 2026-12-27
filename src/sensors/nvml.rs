use libloading::{Library, Symbol};
use std::ffi::{c_char, c_uint, CStr};

type NvmlDevice = *mut std::ffi::c_void;
type NvmlReturn = c_uint;

#[repr(C)]
struct NvmlUtilization {
    gpu: c_uint,
    memory: c_uint,
}

type FnInit = unsafe extern "C" fn() -> NvmlReturn;
type FnShutdown = unsafe extern "C" fn() -> NvmlReturn;
type FnGetHandle = unsafe extern "C" fn(c_uint, *mut NvmlDevice) -> NvmlReturn;
type FnGetName = unsafe extern "C" fn(NvmlDevice, *mut c_char, c_uint) -> NvmlReturn;
type FnGetTemp = unsafe extern "C" fn(NvmlDevice, c_uint, *mut c_uint) -> NvmlReturn;
type FnGetUtil = unsafe extern "C" fn(NvmlDevice, *mut NvmlUtilization) -> NvmlReturn;
type FnGetPower = unsafe extern "C" fn(NvmlDevice, *mut c_uint) -> NvmlReturn;

pub struct GpuSample {
    pub temp_c: f32,
    pub util_pct: f32,
    pub power_w: Option<f32>,
}

pub struct NvmlMonitor {
    _lib: Library,
    device: NvmlDevice,
    pub gpu_name: String,
    fn_shutdown: FnShutdown,
    fn_temp: FnGetTemp,
    fn_util: FnGetUtil,
    fn_power: Option<FnGetPower>,
}

// NVML handle is only accessed from our single telemetry thread
unsafe impl Send for NvmlMonitor {}

impl NvmlMonitor {
    pub fn try_init() -> Option<Self> {
        let candidates = [
            "nvml.dll",
            r"C:\Windows\System32\nvml.dll",
            r"C:\Program Files\NVIDIA Corporation\NVSMI\nvml.dll",
        ];

        let mut loaded = None;
        for path in candidates {
            if let Ok(lib) = unsafe { Library::new(path) } {
                loaded = Some(lib);
                break;
            }
        }
        let lib = loaded?;

        unsafe {
            let init: Symbol<FnInit> = lib
                .get(b"nvmlInit_v2\0")
                .or_else(|_| lib.get(b"nvmlInit\0"))
                .ok()?;
            if init() != 0 {
                return None;
            }

            let fn_shutdown: FnShutdown = *lib.get::<FnShutdown>(b"nvmlShutdown\0").ok()?;
            let get_handle: Symbol<FnGetHandle> = lib
                .get(b"nvmlDeviceGetHandleByIndex_v2\0")
                .or_else(|_| lib.get(b"nvmlDeviceGetHandleByIndex\0"))
                .ok()?;
            let mut device: NvmlDevice = std::ptr::null_mut();
            if get_handle(0, &mut device) != 0 || device.is_null() {
                fn_shutdown();
                return None;
            }

            let mut name_buf = [0 as c_char; 96];
            let gpu_name = if let Ok(get_name) = lib.get::<FnGetName>(b"nvmlDeviceGetName\0") {
                if get_name(device, name_buf.as_mut_ptr(), name_buf.len() as c_uint) == 0 {
                    CStr::from_ptr(name_buf.as_ptr())
                        .to_string_lossy()
                        .to_string()
                } else {
                    "NVIDIA GPU".to_string()
                }
            } else {
                "NVIDIA GPU".to_string()
            };

            let fn_temp: FnGetTemp = *lib.get::<FnGetTemp>(b"nvmlDeviceGetTemperature\0").ok()?;
            let fn_util: FnGetUtil =
                *lib.get::<FnGetUtil>(b"nvmlDeviceGetUtilizationRates\0").ok()?;
            let fn_power: Option<FnGetPower> = lib
                .get::<FnGetPower>(b"nvmlDeviceGetPowerUsage\0")
                .ok()
                .map(|s| *s);

            Some(Self {
                _lib: lib,
                device,
                gpu_name,
                fn_shutdown,
                fn_temp,
                fn_util,
                fn_power,
            })
        }
    }

    pub fn sample(&self) -> Option<GpuSample> {
        unsafe {
            let mut temp: c_uint = 0;
            if (self.fn_temp)(self.device, 0, &mut temp) != 0 {
                return None;
            }
            let mut util = NvmlUtilization { gpu: 0, memory: 0 };
            let util_pct = if (self.fn_util)(self.device, &mut util) == 0 {
                util.gpu as f32
            } else {
                0.0
            };
            let power_w = self.fn_power.and_then(|fp| {
                let mut mw: c_uint = 0;
                if fp(self.device, &mut mw) == 0 {
                    Some(mw as f32 / 1000.0)
                } else {
                    None
                }
            });
            Some(GpuSample {
                temp_c: temp as f32,
                util_pct,
                power_w,
            })
        }
    }
}

impl Drop for NvmlMonitor {
    fn drop(&mut self) {
        unsafe {
            (self.fn_shutdown)();
        }
    }
}
