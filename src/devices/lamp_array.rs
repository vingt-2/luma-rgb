use crate::config::Rgb;
use crate::devices::{DeviceDescriptor, RgbDevice, ZoneInfo};
use hidapi::{HidApi, HidDevice, MAX_REPORT_DESCRIPTOR_SIZE};
use std::time::{Duration, Instant};

const HID_USAGE_PAGE_LIGHTING: u16 = 0x0059;
const HID_USAGE_LAMP_ARRAY: u16 = 0x0001;

// Usages on the Lighting page
const USAGE_ATTRIBUTES_REPORT: u16 = 0x02;
const USAGE_LAMP_COUNT: u16 = 0x03;
const USAGE_MIN_UPDATE_INTERVAL: u16 = 0x08;
const USAGE_LAMP_ID: u16 = 0x21;
const USAGE_MULTI_UPDATE_REPORT: u16 = 0x50;
const USAGE_RED: u16 = 0x51;
const USAGE_GREEN: u16 = 0x52;
const USAGE_BLUE: u16 = 0x53;
const USAGE_INTENSITY: u16 = 0x54;
const USAGE_UPDATE_FLAGS: u16 = 0x55;
const USAGE_CONTROL_REPORT: u16 = 0x70;
const USAGE_AUTONOMOUS_MODE: u16 = 0x71;

const FLAG_UPDATE_COMPLETE: u8 = 0x01;

/// One value inside a feature report. `bit_offset` counts bits after the report ID byte.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Field {
    usage: u16,
    bit_offset: usize,
    bit_size: usize,
}

/// A feature report belonging to one LampArray collection.
#[derive(Debug, Clone, Default)]
struct Report {
    id: u8,
    len: usize,
    fields: Vec<Field>,
}

impl Report {
    fn all(&self, usage: u16) -> Vec<Field> {
        self.fields.iter().filter(|f| f.usage == usage).copied().collect()
    }

    fn first(&self, usage: u16) -> Option<Field> {
        self.fields.iter().find(|f| f.usage == usage).copied()
    }

    fn read(&self, usage: u16, data: &[u8]) -> Option<u32> {
        let f = self.first(usage)?;
        if f.bit_size == 0 || f.bit_size > 32 {
            return None;
        }
        let byte_off = 1 + f.bit_offset / 8;
        let bit_in_byte = f.bit_offset % 8;
        if bit_in_byte == 0 && f.bit_size % 8 == 0 {
            let n = f.bit_size / 8;
            let bytes = data.get(byte_off..byte_off + n)?;
            Some(bytes.iter().rev().fold(0, |acc, b| (acc << 8) | u32::from(*b)))
        } else if bit_in_byte + f.bit_size <= 8 {
            let byte = *data.get(byte_off)?;
            let mask = ((1u32 << f.bit_size) - 1) as u8;
            Some(u32::from((byte >> bit_in_byte) & mask))
        } else {
            None
        }
    }
}

fn put(buf: &mut [u8], field: Field, value: u32) {
    if field.bit_size == 0 || field.bit_size > 32 {
        return;
    }
    let byte_off = 1 + field.bit_offset / 8;
    let bit_in_byte = field.bit_offset % 8;
    if bit_in_byte == 0 && field.bit_size % 8 == 0 {
        let n = (field.bit_size / 8).min(4);
        let bytes = value.to_le_bytes();
        if byte_off + n <= buf.len() {
            buf[byte_off..byte_off + n].copy_from_slice(&bytes[..n]);
        }
    } else if bit_in_byte + field.bit_size <= 8 && byte_off < buf.len() {
        let mask = ((1u32 << field.bit_size) - 1) as u8;
        buf[byte_off] = (buf[byte_off] & !(mask << bit_in_byte)) | (((value as u8) & mask) << bit_in_byte);
    }
}

/// Report IDs and field positions. The LampArray standard leaves both up to the device, so
/// they have to come from its report descriptor.
#[derive(Debug, Clone)]
struct Layout {
    attributes: Report,
    multi_update: Report,
    control: Report,
}

impl Layout {
    fn parse(desc: &[u8]) -> Option<Self> {
        let attributes = parse_report(desc, USAGE_ATTRIBUTES_REPORT)?;
        let multi_update = parse_report(desc, USAGE_MULTI_UPDATE_REPORT)?;
        let control = parse_report(desc, USAGE_CONTROL_REPORT)?;

        attributes.first(USAGE_LAMP_COUNT)?;
        control.first(USAGE_AUTONOMOUS_MODE)?;
        multi_update.first(USAGE_LAMP_COUNT)?;
        multi_update.first(USAGE_UPDATE_FLAGS)?;
        let slots = multi_update.all(USAGE_LAMP_ID).len();
        let complete = [USAGE_RED, USAGE_GREEN, USAGE_BLUE]
            .iter()
            .all(|u| multi_update.all(*u).len() == slots);
        (slots > 0 && complete).then_some(Self {
            attributes,
            multi_update,
            control,
        })
    }
}

/// Collects the feature-report fields inside the collection with the given Lighting usage.
fn parse_report(desc: &[u8], collection: u16) -> Option<Report> {
    #[derive(Clone, Copy, Default)]
    struct Globals {
        page: u16,
        id: u8,
        size_bits: usize,
        count: usize,
    }

    let mut g = Globals::default();
    let mut saved = Vec::new();
    // (usage page, usage); the page is resolved when the main item is reached
    let mut usages: Vec<(Option<u16>, u16)> = Vec::new();
    let mut stack: Vec<bool> = Vec::new();
    // Feature bits used so far, per report ID
    let mut used_bits = std::collections::BTreeMap::<u8, usize>::new();
    let mut report: Option<Report> = None;

    let mut pos = 0;
    while pos < desc.len() {
        let prefix = desc[pos];
        if prefix == 0xFE {
            pos += 3 + *desc.get(pos + 1)? as usize; // long item
            continue;
        }
        let len = [0, 1, 2, 4][(prefix & 0x03) as usize];
        let data = desc.get(pos + 1..pos + 1 + len)?;
        let value = data.iter().rev().fold(0u32, |acc, b| (acc << 8) | u32::from(*b));
        pos += 1 + len;

        match prefix & 0xFC {
            0x04 => g.page = value as u16,
            0x74 => g.size_bits = value as usize,
            0x84 => g.id = value as u8,
            0x94 => g.count = value as usize,
            0xA4 => saved.push(g),
            0xB4 => g = saved.pop()?,
            0x08 => usages.push(((len == 4).then_some((value >> 16) as u16), value as u16)),
            0xA0 => {
                let wanted = usages.first().is_some_and(|(page, usage)| {
                    page.unwrap_or(g.page) == HID_USAGE_PAGE_LIGHTING && *usage == collection
                });
                stack.push(wanted);
                usages.clear();
            }
            0xC0 => {
                stack.pop();
                usages.clear();
            }
            0xB0 => {
                let bits = used_bits.entry(g.id).or_insert(0);
                let start = *bits;
                *bits += g.size_bits.checked_mul(g.count)?;
                if *bits > 4096 * 8 {
                    return None;
                }
                let is_padding = value & 0x01 != 0 && usages.is_empty();
                if stack.contains(&true) && !is_padding {
                    let report = report.get_or_insert_with(|| Report {
                        id: g.id,
                        ..Default::default()
                    });
                    if g.size_bits == 0 || g.size_bits > 32 || g.id != report.id {
                        return None;
                    }
                    for i in 0..g.count {
                        let bit_offset = start + i * g.size_bits;
                        let bit_in_byte = bit_offset % 8;
                        // Allow byte-aligned 1..4 byte fields and sub-byte bit fields (e.g. 1-bit HUTRR84 flags).
                        let valid_layout = (bit_in_byte == 0 && g.size_bits % 8 == 0)
                            || (bit_in_byte + g.size_bits <= 8);
                        if !valid_layout {
                            return None;
                        }
                        // A usage list shorter than the count repeats its last entry.
                        let Some((page, usage)) = usages.get(i).or(usages.last()) else {
                            break;
                        };
                        if page.unwrap_or(g.page) == HID_USAGE_PAGE_LIGHTING {
                            report.fields.push(Field {
                                usage: *usage,
                                bit_offset,
                                bit_size: g.size_bits,
                            });
                        }
                    }
                }
                usages.clear();
            }
            0x80 | 0x90 => usages.clear(), // input / output items
            _ => {}
        }
    }

    let mut report = report?;
    report.len = 1 + used_bits.get(&report.id)?.div_ceil(8);
    Some(report)
}

/// Generic USB-IF HID LampArray (Windows Dynamic Lighting standard) driver.
/// Works automatically with any USB HID keyboard, mouse, motherboard, or controller
/// implementing Usage Page 0x59 (Lighting and Illumination).
pub struct HidLampArrayDevice {
    dev: HidDevice,
    layout: Layout,
    id: String,
    name: String,
    vendor: String,
    lamp_count: usize,
    min_interval: Duration,
    last_update: Option<Instant>,
    autonomous_disabled: bool,
}

/// Opens every LampArray device. Problems are returned as messages for the engine log.
pub fn discover(api: &HidApi) -> (Vec<HidLampArrayDevice>, Vec<String>) {
    let mut found = Vec::new();
    let mut warnings = Vec::new();
    let mut seen = std::collections::HashSet::new();

    for info in api.device_list() {
        if info.usage_page() != HID_USAGE_PAGE_LIGHTING
            || info.usage() != HID_USAGE_LAMP_ARRAY
            || !seen.insert(info.path().to_owned())
        {
            continue;
        }
        let product = info
            .product_string()
            .unwrap_or("LampArray Device")
            .trim()
            .to_string();
        match open(api, info, &product) {
            Ok(dev) => found.push(dev),
            Err(e) => warnings.push(format!("LampArray device {product} skipped: {e}")),
        }
    }

    (found, warnings)
}

fn open(
    api: &HidApi,
    info: &hidapi::DeviceInfo,
    product: &str,
) -> Result<HidLampArrayDevice, String> {
    let dev = info.open_device(api).map_err(|e| e.to_string())?;

    let mut desc = vec![0u8; MAX_REPORT_DESCRIPTOR_SIZE];
    let n = dev
        .get_report_descriptor(&mut desc)
        .map_err(|e| e.to_string())?;
    let layout = Layout::parse(&desc[..n]).ok_or("unsupported report layout")?;

    let max_report_len = layout
        .attributes
        .len
        .max(layout.multi_update.len)
        .max(layout.control.len)
        .max(65);
    let mut attrs = vec![0u8; max_report_len];
    attrs[0] = layout.attributes.id;
    let n = dev
        .get_feature_report(&mut attrs)
        .map_err(|e| e.to_string())?;
    let attrs = &attrs[..n.min(attrs.len())];
    let lamp_count = layout
        .attributes
        .read(USAGE_LAMP_COUNT, attrs)
        .unwrap_or(0) as usize;
    if lamp_count == 0 || lamp_count > 1024 {
        return Err(format!("it reports {lamp_count} LEDs"));
    }
    let min_interval_us = layout
        .attributes
        .read(USAGE_MIN_UPDATE_INTERVAL, attrs)
        .unwrap_or(0);

    Ok(HidLampArrayDevice {
        dev,
        layout,
        id: format!(
            "lamparray:{:04x}:{:04x}:if{}:n{}",
            info.vendor_id(),
            info.product_id(),
            info.interface_number(),
            lamp_count
        ),
        name: format!("{product} ({lamp_count} LEDs)"),
        vendor: info
            .manufacturer_string()
            .unwrap_or("USB HID")
            .trim()
            .to_string(),
        lamp_count,
        min_interval: Duration::from_micros(min_interval_us.into()).min(Duration::from_secs(1)),
        last_update: None,
        autonomous_disabled: false,
    })
}

/// Builds the multi-update reports for one frame.
fn build_updates(report: &Report, lamp_count: usize, colors: &[Rgb]) -> Vec<Vec<u8>> {
    let ids = report.all(USAGE_LAMP_ID);
    let red = report.all(USAGE_RED);
    let green = report.all(USAGE_GREEN);
    let blue = report.all(USAGE_BLUE);
    // Not every device has an intensity channel.
    let intensity = report.all(USAGE_INTENSITY);

    let mut out = Vec::new();
    let mut first = 0;
    while first < lamp_count {
        let batch = (lamp_count - first).min(ids.len());
        let mut buf = vec![0u8; report.len];
        buf[0] = report.id;
        if let Some(f) = report.first(USAGE_LAMP_COUNT) {
            put(&mut buf, f, batch as u32);
        }
        if let Some(f) = report.first(USAGE_UPDATE_FLAGS) {
            let last = first + batch >= lamp_count;
            put(&mut buf, f, if last { FLAG_UPDATE_COMPLETE.into() } else { 0 });
        }
        for i in 0..batch {
            let c = colors.get(first + i).copied().unwrap_or(Rgb::BLACK);
            put(&mut buf, ids[i], (first + i) as u32);
            put(&mut buf, red[i], c.r.into());
            put(&mut buf, green[i], c.g.into());
            put(&mut buf, blue[i], c.b.into());
            if let Some(f) = intensity.get(i) {
                put(&mut buf, *f, 255);
            }
        }
        out.push(buf);
        first += batch;
    }
    out
}

impl HidLampArrayDevice {
    fn set_autonomous_mode(&mut self, autonomous: bool) -> Result<(), String> {
        let control = &self.layout.control;
        let mut buf = vec![0u8; control.len];
        buf[0] = control.id;
        if let Some(f) = control.first(USAGE_AUTONOMOUS_MODE) {
            put(&mut buf, f, autonomous.into());
        }
        self.dev
            .send_feature_report(&buf)
            .map_err(|e| format!("LampArray control failed: {e}"))?;
        self.autonomous_disabled = !autonomous;
        Ok(())
    }
}

impl Drop for HidLampArrayDevice {
    fn drop(&mut self) {
        // Hand the lights back to the device's own effects.
        if self.autonomous_disabled {
            let _ = self.set_autonomous_mode(true);
        }
    }
}

impl RgbDevice for HidLampArrayDevice {
    fn descriptor(&self) -> DeviceDescriptor {
        DeviceDescriptor {
            id: self.id.clone(),
            name: self.name.clone(),
            vendor: self.vendor.clone(),
            backend: "Native HID LampArray (0x59)".to_string(),
            zones: vec![ZoneInfo {
                index: 0,
                name: "LampArray".to_string(),
                led_count: self.lamp_count,
                leds_min: self.lamp_count,
                leds_max: self.lamp_count,
                resizable: false,
            }],
        }
    }

    fn ready(&self) -> bool {
        self.last_update
            .map_or(true, |t| t.elapsed() >= self.min_interval)
    }

    fn apply_leds(&mut self, colors: &[Rgb]) -> Result<(), String> {
        if !self.autonomous_disabled {
            self.set_autonomous_mode(false)?;
        }
        self.last_update = Some(Instant::now());
        for report in build_updates(&self.layout.multi_update, self.lamp_count, colors) {
            self.dev
                .send_feature_report(&report)
                .map_err(|e| format!("LampArray update failed: {e}"))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Relevant collections of a Razer Orochi V2: report IDs 1/4/6 and no intensity channel.
    fn razer_descriptor() -> Vec<u8> {
        let mut d = vec![
            0x05, 0x59, 0x09, 0x01, 0xa1, 0x01, 0x09, 0x02, 0xa1, 0x02, 0x85, 0x01, 0x09, 0x03,
            0x75, 0x10, 0x95, 0x01, 0xb1, 0x03, 0x09, 0x04, 0x09, 0x05, 0x09, 0x06, 0x09, 0x07,
            0x09, 0x08, 0x75, 0x20, 0x95, 0x05, 0xb1, 0x03, 0xc0, 0x09, 0x50, 0xa1, 0x02, 0x85,
            0x04, 0x09, 0x03, 0x09, 0x55, 0x75, 0x08, 0x95, 0x02, 0xb1, 0x02, 0x09, 0x21, 0x75,
            0x10, 0x95, 0x08, 0xb1, 0x02,
        ];
        for _ in 0..8 {
            d.extend([0x09, 0x51, 0x09, 0x52, 0x09, 0x53]);
        }
        d.extend([
            0x75, 0x08, 0x95, 0x18, 0xb1, 0x02, 0xc0, 0x09, 0x70, 0xa1, 0x02, 0x85, 0x06, 0x09,
            0x71, 0x75, 0x08, 0x95, 0x01, 0xb1, 0x02, 0xc0, 0xc0,
        ]);
        d
    }

    #[test]
    fn layout_comes_from_the_descriptor() {
        let l = Layout::parse(&razer_descriptor()).unwrap();
        assert_eq!(
            (l.attributes.id, l.multi_update.id, l.control.id),
            (1, 4, 6)
        );
        assert_eq!(l.multi_update.len, 1 + 2 + 16 + 24);
        assert_eq!(l.control.len, 2);

        let attrs = [
            0x01, 0x6e, 0x00, 0xb4, 0xe0, 0x06, 0x00, 0xea, 0x68, 0x02, 0x00, 0x7e, 0xa4, 0, 0,
            0x01, 0, 0, 0, 0x35, 0x82, 0, 0,
        ];
        assert_eq!(l.attributes.read(USAGE_LAMP_COUNT, &attrs), Some(110));
        assert_eq!(
            l.attributes.read(USAGE_MIN_UPDATE_INTERVAL, &attrs),
            Some(33333)
        );
    }

    #[test]
    fn updates_are_packed_for_the_device() {
        let l = Layout::parse(&razer_descriptor()).unwrap();
        let colors: Vec<Rgb> = (0..10).map(|i| Rgb::new(i, 100 + i, 200 + i)).collect();
        let out = build_updates(&l.multi_update, 10, &colors);
        assert_eq!(out.len(), 2);
        assert_eq!(&out[0][..5], &[4, 8, 0, 0, 0]);
        assert_eq!(&out[0][19..25], &[0, 100, 200, 1, 101, 201]);
        // Last batch: 2 lamps, "update complete" set, IDs 8 and 9
        assert_eq!(&out[1][..7], &[4, 2, 1, 8, 0, 9, 0]);
        assert_eq!(&out[1][19..25], &[8, 108, 208, 9, 109, 209]);
    }

    #[test]
    fn truncated_descriptors_are_rejected() {
        let d = razer_descriptor();
        for n in 0..d.len() - 2 {
            assert!(Layout::parse(&d[..n]).is_none(), "accepted {n} bytes");
        }
    }

    #[test]
    fn hutrr84_one_bit_flags_are_supported() {
        // Standard USB-IF HUTRR84 layout where LampUpdateFlags and AutonomousMode are 1-bit + 7-bit pad
        let mut d = vec![
            0x05, 0x59, 0x09, 0x01, 0xa1, 0x01,
            // Attributes report (ID 1): LampCount (16-bit)
            0x09, 0x02, 0xa1, 0x02, 0x85, 0x01, 0x09, 0x03, 0x75, 0x10, 0x95, 0x01, 0xb1, 0x03, 0xc0,
            // MultiUpdate report (ID 5): LampCount (8), LampUpdateFlags (1-bit) + 7-bit pad, 2x LampId (16), 2x RGBI (8)
            0x09, 0x50, 0xa1, 0x02, 0x85, 0x05,
            0x09, 0x03, 0x75, 0x08, 0x95, 0x01, 0xb1, 0x02,
            0x09, 0x55, 0x75, 0x01, 0x95, 0x01, 0xb1, 0x02,
            0x75, 0x07, 0x95, 0x01, 0xb1, 0x03, // 7-bit constant padding
            0x09, 0x21, 0x75, 0x10, 0x95, 0x02, 0xb1, 0x02,
        ];
        for _ in 0..2 {
            d.extend([0x09, 0x51, 0x09, 0x52, 0x09, 0x53, 0x09, 0x54]);
        }
        d.extend([
            0x75, 0x08, 0x95, 0x08, 0xb1, 0x02, 0xc0,
            // Control report (ID 7): AutonomousMode (1-bit) + 7-bit pad
            0x09, 0x70, 0xa1, 0x02, 0x85, 0x07,
            0x09, 0x71, 0x75, 0x01, 0x95, 0x01, 0xb1, 0x02,
            0x75, 0x07, 0x95, 0x01, 0xb1, 0x03,
            0xc0, 0xc0,
        ]);

        let l = Layout::parse(&d).expect("HUTRR84 1-bit descriptor should parse");
        assert_eq!(l.multi_update.len, 1 + 1 + 1 + 4 + 8);
        assert_eq!(l.control.len, 2);

        let out = build_updates(&l.multi_update, 2, &[Rgb::new(10, 20, 30), Rgb::new(40, 50, 60)]);
        assert_eq!(out.len(), 1);
        assert_eq!(&out[0][..3], &[5, 2, 1]); // id=5, count=2, flags bit 0 = 1
        assert_eq!(&out[0][7..15], &[10, 20, 30, 255, 40, 50, 60, 255]);
    }
}
