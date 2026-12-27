use hidapi::HidApi;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HidCategory {
    MotherboardRgb,
    CoolingController,
    RgbController,
    PeripheralRgb,
    StandardLampArray,
}

impl HidCategory {
    pub fn label(self) -> &'static str {
        match self {
            HidCategory::MotherboardRgb => "Motherboard RGB",
            HidCategory::CoolingController => "Cooling / Telemetry",
            HidCategory::RgbController => "RGB Hub / Strip",
            HidCategory::PeripheralRgb => "Peripheral RGB",
            HidCategory::StandardLampArray => "USB HID LampArray",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DriverSupport {
    NativeRgb,
    NativeTelemetry,
    OpenRgbSdkBridge,
    StandardLampArray,
}

impl DriverSupport {
    pub fn label(self) -> &'static str {
        match self {
            DriverSupport::NativeRgb => "Native HID RGB",
            DriverSupport::NativeTelemetry => "Native HID Sensor",
            DriverSupport::OpenRgbSdkBridge => "Via OpenRGB SDK",
            DriverSupport::StandardLampArray => "Native HID LampArray",
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct KnownHidEntry {
    pub vid: u16,
    pub pid: u16,
    pub vendor: &'static str,
    pub product: &'static str,
    pub category: HidCategory,
    pub support: DriverSupport,
}

/// Embedded database of known PC RGB & cooling HID controllers sampled from OpenRGB and Linux hwmon.
pub const KNOWN_HID_DB: &[KnownHidEntry] = &[
    // --- ASRock ---
    KnownHidEntry {
        vid: 0x26CE,
        pid: 0x01A2,
        vendor: "ASRock",
        product: "Polychrome USB RGB Controller",
        category: HidCategory::MotherboardRgb,
        support: DriverSupport::NativeRgb,
    },
    KnownHidEntry {
        vid: 0x26CE,
        pid: 0x01A6,
        vendor: "ASRock",
        product: "DeskMini Addressable LED",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    // --- Aquacomputer ---
    KnownHidEntry {
        vid: 0x0C70,
        pid: 0xF011,
        vendor: "Aquacomputer",
        product: "OCTO Fan & RGBpx Controller",
        category: HidCategory::CoolingController,
        support: DriverSupport::NativeTelemetry,
    },
    KnownHidEntry {
        vid: 0x0C70,
        pid: 0xF00D,
        vendor: "Aquacomputer",
        product: "QUADRO Fan & RGBpx Controller",
        category: HidCategory::CoolingController,
        support: DriverSupport::NativeTelemetry,
    },
    KnownHidEntry {
        vid: 0x0C70,
        pid: 0xF00E,
        vendor: "Aquacomputer",
        product: "D5 NEXT Pump",
        category: HidCategory::CoolingController,
        support: DriverSupport::NativeTelemetry,
    },
    KnownHidEntry {
        vid: 0x0C70,
        pid: 0xF010,
        vendor: "Aquacomputer",
        product: "Farbwerk 360",
        category: HidCategory::CoolingController,
        support: DriverSupport::NativeTelemetry,
    },
    KnownHidEntry {
        vid: 0x0C70,
        pid: 0xF00A,
        vendor: "Aquacomputer",
        product: "Farbwerk",
        category: HidCategory::CoolingController,
        support: DriverSupport::NativeTelemetry,
    },
    KnownHidEntry {
        vid: 0x0C70,
        pid: 0xF012,
        vendor: "Aquacomputer",
        product: "High Flow NEXT",
        category: HidCategory::CoolingController,
        support: DriverSupport::NativeTelemetry,
    },
    KnownHidEntry {
        vid: 0x0C70,
        pid: 0xF001,
        vendor: "Aquacomputer",
        product: "Aquaero 5/6",
        category: HidCategory::CoolingController,
        support: DriverSupport::NativeTelemetry,
    },
    KnownHidEntry {
        vid: 0x0C70,
        pid: 0xF014,
        vendor: "Aquacomputer",
        product: "LEAKSHIELD",
        category: HidCategory::CoolingController,
        support: DriverSupport::NativeTelemetry,
    },
    // --- ASUS Aura USB ---
    KnownHidEntry {
        vid: 0x0B05,
        pid: 0x18F3,
        vendor: "ASUS",
        product: "AURA LED Controller (Mainboard)",
        category: HidCategory::MotherboardRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x0B05,
        pid: 0x1939,
        vendor: "ASUS",
        product: "AURA LED Controller (AM4/AM5/LGA1700)",
        category: HidCategory::MotherboardRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x0B05,
        pid: 0x19AF,
        vendor: "ASUS",
        product: "AURA LED Controller (Gen2)",
        category: HidCategory::MotherboardRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x0B05,
        pid: 0x1872,
        vendor: "ASUS",
        product: "ROG Aura Terminal",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x0B05,
        pid: 0x18A3,
        vendor: "ASUS",
        product: "AURA Addressable Header",
        category: HidCategory::MotherboardRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    // --- Gigabyte RGB Fusion 2 USB (ITE) ---
    KnownHidEntry {
        vid: 0x048D,
        pid: 0x8297,
        vendor: "Gigabyte",
        product: "IT8297 RGB Fusion 2 USB",
        category: HidCategory::MotherboardRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x048D,
        pid: 0x5702,
        vendor: "Gigabyte",
        product: "IT5702 RGB Fusion 2 USB",
        category: HidCategory::MotherboardRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x048D,
        pid: 0x5711,
        vendor: "Gigabyte",
        product: "IT5711 RGB Fusion 2 USB",
        category: HidCategory::MotherboardRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    // --- MSI Mystic Light USB ---
    KnownHidEntry {
        vid: 0x1462,
        pid: 0x7C37,
        vendor: "MSI",
        product: "Mystic Light USB (X570)",
        category: HidCategory::MotherboardRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x1462,
        pid: 0x7D75,
        vendor: "MSI",
        product: "Mystic Light USB (AM5)",
        category: HidCategory::MotherboardRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x0DB0,
        pid: 0x0076,
        vendor: "MSI",
        product: "Mystic Light USB Controller",
        category: HidCategory::MotherboardRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    // --- Corsair ---
    KnownHidEntry {
        vid: 0x1B1C,
        pid: 0x0C0B,
        vendor: "Corsair",
        product: "Lighting Node PRO",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x1B1C,
        pid: 0x0C1A,
        vendor: "Corsair",
        product: "Lighting Node CORE",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x1B1C,
        pid: 0x0C10,
        vendor: "Corsair",
        product: "Commander PRO",
        category: HidCategory::CoolingController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x1B1C,
        pid: 0x0C2A,
        vendor: "Corsair",
        product: "Commander CORE XT",
        category: HidCategory::CoolingController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x1B1C,
        pid: 0x0C1D,
        vendor: "Corsair",
        product: "LS100 Smart Lighting Strip",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    // --- NZXT ---
    KnownHidEntry {
        vid: 0x1E71,
        pid: 0x2006,
        vendor: "NZXT",
        product: "Hue 2",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x1E71,
        pid: 0x2009,
        vendor: "NZXT",
        product: "RGB & Fan Controller",
        category: HidCategory::CoolingController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x1E71,
        pid: 0x2011,
        vendor: "NZXT",
        product: "RGB & Fan Controller V2",
        category: HidCategory::CoolingController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x1E71,
        pid: 0x3008,
        vendor: "NZXT",
        product: "Kraken Z / Elite",
        category: HidCategory::CoolingController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    // --- Lian Li ---
    KnownHidEntry {
        vid: 0x0CF2,
        pid: 0xA100,
        vendor: "Lian Li",
        product: "UNI HUB SL",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x0CF2,
        pid: 0xA102,
        vendor: "Lian Li",
        product: "UNI HUB SL-INF",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x0CF2,
        pid: 0xA105,
        vendor: "Lian Li",
        product: "Strimer L-Connect 3",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    // --- Cooler Master ---
    KnownHidEntry {
        vid: 0x2516,
        pid: 0x0129,
        vendor: "Cooler Master",
        product: "ARGB Gen2 Controller",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x2516,
        pid: 0x0051,
        vendor: "Cooler Master",
        product: "AMD Wraith Prism",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    // --- Razer ---
    KnownHidEntry {
        vid: 0x1532,
        pid: 0x0F1F,
        vendor: "Razer",
        product: "Chroma Addressable RGB Controller",
        category: HidCategory::RgbController,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x1532,
        pid: 0x0094,
        vendor: "Razer",
        product: "Orochi V2 (No RGB)",
        category: HidCategory::PeripheralRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    // --- SteelSeries ---
    KnownHidEntry {
        vid: 0x1038,
        pid: 0x12E5,
        vendor: "SteelSeries",
        product: "Arctis Nova Wireless Receiver",
        category: HidCategory::PeripheralRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    // --- Logitech ---
    KnownHidEntry {
        vid: 0x046D,
        pid: 0xC539,
        vendor: "Logitech",
        product: "LIGHTSPEED Receiver",
        category: HidCategory::PeripheralRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x046D,
        pid: 0xC547,
        vendor: "Logitech",
        product: "LIGHTSPEED G Pro Receiver",
        category: HidCategory::PeripheralRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    // --- Wooting ---
    KnownHidEntry {
        vid: 0x31E3,
        pid: 0x1310,
        vendor: "Wooting",
        product: "60HE",
        category: HidCategory::PeripheralRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
    KnownHidEntry {
        vid: 0x31E3,
        pid: 0x1320,
        vendor: "Wooting",
        product: "80HE",
        category: HidCategory::PeripheralRgb,
        support: DriverSupport::OpenRgbSdkBridge,
    },
];

/// Known RGB-focused USB Vendor IDs (for flagging newly released PIDs from known RGB vendors).
pub const KNOWN_RGB_VENDORS: &[(u16, &str)] = &[
    (0x26CE, "ASRock"),
    (0x0C70, "Aquacomputer"),
    (0x0B05, "ASUS"),
    (0x048D, "ITE / Gigabyte"),
    (0x1462, "MSI"),
    (0x0DB0, "MSI"),
    (0x1B1C, "Corsair"),
    (0x1E71, "NZXT"),
    (0x0CF2, "Lian Li"),
    (0x2516, "Cooler Master"),
    (0x1532, "Razer"),
    (0x046D, "Logitech"),
    (0x1038, "SteelSeries"),
    (0x264A, "Thermaltake"),
    (0x31E3, "Wooting"),
    (0x3434, "Keychron"),
    (0x258A, "Glorious / SinoWealth"),
    (0x0951, "HyperX / Kingston"),
    (0x03F0, "HP / HyperX"),
];

pub fn lookup_known_hid(vid: u16, pid: u16) -> Option<&'static KnownHidEntry> {
    KNOWN_HID_DB
        .iter()
        .find(|e| e.vid == vid && e.pid == pid)
}

pub fn lookup_vendor_name(vid: u16) -> Option<&'static str> {
    KNOWN_RGB_VENDORS
        .iter()
        .find(|(v, _)| *v == vid)
        .map(|(_, name)| *name)
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ScannedHidDevice {
    pub vid: u16,
    pub pid: u16,
    pub manufacturer: String,
    pub product: String,
    pub interface_number: i32,
    pub usage_page: u16,
    pub usage: u16,
    pub path: String,
    pub db_match: Option<String>,
    pub category: Option<HidCategory>,
    pub support: Option<DriverSupport>,
}

/// Scans all connected USB HID interfaces on the system and classifies matches
/// against the embedded RGB HID database and USB-IF HID LampArray (Usage Page 0x59).
pub fn scan_hid_devices(api: &HidApi) -> Vec<ScannedHidDevice> {
    let mut results = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for info in api.device_list() {
        let vid = info.vendor_id();
        let pid = info.product_id();
        let iface = info.interface_number();
        let up = info.usage_page();
        let usage = info.usage();

        // Deduplicate by (vid, pid, usage_page, usage) for clean display
        if !seen.insert((vid, pid, 0, up, usage)) {
            continue;
        }

        let is_lamp_array = up == 0x0059 && usage == 0x0001;
        let known = lookup_known_hid(vid, pid);
        let known_vendor = lookup_vendor_name(vid);

        // Skip generic mouse/keyboard/consumer HID sub-collections unless it's a LampArray or native device
        let is_native_db = matches!(
            known.map(|k| k.support),
            Some(DriverSupport::NativeRgb | DriverSupport::NativeTelemetry)
        );
        let is_vendor_defined_page = up >= 0xFF00;
        let relevant = is_lamp_array
            || is_native_db
            || ((known.is_some() || known_vendor.is_some()) && is_vendor_defined_page);
        if !relevant {
            continue;
        }

        let manufacturer = info
            .manufacturer_string()
            .unwrap_or("")
            .trim()
            .to_string();
        let product = info.product_string().unwrap_or("").trim().to_string();

        let (db_match, category, support) = if is_lamp_array {
            (
                Some("USB-IF HID LampArray (Windows Dynamic Lighting)".to_string()),
                Some(HidCategory::StandardLampArray),
                Some(DriverSupport::StandardLampArray),
            )
        } else if let Some(entry) = known {
            (
                Some(format!("{} {}", entry.vendor, entry.product)),
                Some(entry.category),
                Some(entry.support),
            )
        } else if let Some(vname) = known_vendor {
            (
                Some(format!("{vname} HID device (unlisted PID)")),
                Some(HidCategory::PeripheralRgb),
                Some(DriverSupport::OpenRgbSdkBridge),
            )
        } else {
            (None, None, None)
        };

        results.push(ScannedHidDevice {
            vid,
            pid,
            manufacturer: if manufacturer.is_empty() {
                known_vendor.unwrap_or("Unknown").to_string()
            } else {
                manufacturer
            },
            product: if product.is_empty() {
                known.map(|k| k.product).unwrap_or("HID Interface").to_string()
            } else {
                product
            },
            interface_number: iface,
            usage_page: up,
            usage,
            path: info.path().to_string_lossy().to_string(),
            db_match,
            category,
            support,
        });
    }

    // Sort: native supported devices first, then by vendor/pid
    results.sort_by_key(|d| {
        let rank = match d.support {
            Some(DriverSupport::NativeRgb) => 0,
            Some(DriverSupport::StandardLampArray) => 1,
            Some(DriverSupport::NativeTelemetry) => 2,
            Some(DriverSupport::OpenRgbSdkBridge) => 3,
            None => 4,
        };
        (rank, d.vid, d.pid, d.interface_number, d.usage_page)
    });

    results
}
