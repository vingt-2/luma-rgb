use sysinfo::System;

pub struct SystemSample {
    pub cpu_usage_pct: f32,
    pub ram_usage_pct: f32,
}

pub struct SystemMonitor {
    sys: System,
}

impl SystemMonitor {
    pub fn new() -> Self {
        let mut sys = System::new();
        sys.refresh_cpu_usage();
        sys.refresh_memory();
        Self { sys }
    }

    pub fn sample(&mut self) -> SystemSample {
        self.sys.refresh_cpu_usage();
        self.sys.refresh_memory();
        let cpu_usage_pct = self.sys.global_cpu_usage();
        let total = self.sys.total_memory().max(1) as f64;
        let used = self.sys.used_memory() as f64;
        let ram_usage_pct = ((used / total) * 100.0) as f32;
        SystemSample {
            cpu_usage_pct,
            ram_usage_pct,
        }
    }
}
