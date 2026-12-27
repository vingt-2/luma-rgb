use crate::config::Rgb;
use crate::devices::{DeviceDescriptor, RgbDevice, ZoneInfo};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PKT_REQUEST_CONTROLLER_COUNT: u32 = 0;
const PKT_REQUEST_CONTROLLER_DATA: u32 = 1;
const PKT_REQUEST_PROTOCOL_VERSION: u32 = 40;
const PKT_SET_CLIENT_NAME: u32 = 50;
const PKT_UPDATE_LEDS: u32 = 1050;
const PKT_SET_CUSTOM_MODE: u32 = 1100;

struct SdkConnection {
    stream: TcpStream,
    protocol_version: u32,
}

impl SdkConnection {
    fn connect(host: &str, port: u16) -> Result<Self, String> {
        let addr = format!("{host}:{port}")
            .to_socket_addrs()
            .map_err(|e| format!("Invalid address: {e}"))?
            .next()
            .ok_or_else(|| "Could not resolve OpenRGB host".to_string())?;
        let stream = TcpStream::connect_timeout(&addr, Duration::from_millis(600))
            .map_err(|_| format!("Cannot connect to {host}:{port}"))?;
        let _ = stream.set_read_timeout(Some(Duration::from_millis(800)));
        let _ = stream.set_write_timeout(Some(Duration::from_millis(800)));
        let _ = stream.set_nodelay(true);

        let mut conn = Self {
            stream,
            protocol_version: 2,
        };

        // Negotiate protocol version 2 (widely supported across OpenRGB 0.6 - 1.0)
        let req_ver: u32 = 2;
        if conn
            .send_packet(0, PKT_REQUEST_PROTOCOL_VERSION, &req_ver.to_le_bytes())
            .is_ok()
        {
            if let Ok(resp) = conn.read_packet() {
                if resp.len() >= 4 {
                    let srv_ver = u32::from_le_bytes([resp[0], resp[1], resp[2], resp[3]]);
                    conn.protocol_version = srv_ver.min(2);
                }
            }
        }

        let _ = conn.send_packet(0, PKT_SET_CLIENT_NAME, b"LumaRGB\0");
        Ok(conn)
    }

    fn send_packet(&mut self, dev_id: u32, pkt_id: u32, payload: &[u8]) -> Result<(), String> {
        let mut hdr = [0u8; 16];
        hdr[0..4].copy_from_slice(b"ORGB");
        hdr[4..8].copy_from_slice(&dev_id.to_le_bytes());
        hdr[8..12].copy_from_slice(&pkt_id.to_le_bytes());
        hdr[12..16].copy_from_slice(&(payload.len() as u32).to_le_bytes());
        self.stream
            .write_all(&hdr)
            .map_err(|e| format!("OpenRGB write hdr: {e}"))?;
        if !payload.is_empty() {
            self.stream
                .write_all(payload)
                .map_err(|e| format!("OpenRGB write body: {e}"))?;
        }
        Ok(())
    }

    fn read_packet(&mut self) -> Result<Vec<u8>, String> {
        let mut hdr = [0u8; 16];
        self.stream
            .read_exact(&mut hdr)
            .map_err(|e| format!("OpenRGB read hdr: {e}"))?;
        if &hdr[0..4] != b"ORGB" {
            return Err("Invalid OpenRGB packet magic".to_string());
        }
        let size = u32::from_le_bytes([hdr[12], hdr[13], hdr[14], hdr[15]]) as usize;
        if size > 8 * 1024 * 1024 {
            return Err("OpenRGB packet too large".to_string());
        }
        let mut body = vec![0u8; size];
        if size > 0 {
            self.stream
                .read_exact(&mut body)
                .map_err(|e| format!("OpenRGB read body: {e}"))?;
        }
        Ok(body)
    }
}

struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }
    fn u16(&mut self) -> Option<u16> {
        let b = self.data.get(self.pos..self.pos + 2)?;
        self.pos += 2;
        Some(u16::from_le_bytes([b[0], b[1]]))
    }
    fn u32(&mut self) -> Option<u32> {
        let b = self.data.get(self.pos..self.pos + 4)?;
        self.pos += 4;
        Some(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
    }
    fn string(&mut self) -> Option<String> {
        let len = self.u16()? as usize;
        let b = self.data.get(self.pos..self.pos + len)?;
        self.pos += len;
        let s = String::from_utf8_lossy(b).trim_end_matches('\0').to_string();
        Some(s)
    }
    fn skip(&mut self, n: usize) -> Option<()> {
        if self.pos + n > self.data.len() {
            return None;
        }
        self.pos += n;
        Some(())
    }
}

pub struct OpenRgbSdkDevice {
    conn: Arc<Mutex<SdkConnection>>,
    dev_idx: u32,
    desc: DeviceDescriptor,
}

pub fn discover(host: &str, port: u16) -> Result<Vec<OpenRgbSdkDevice>, String> {
    let mut conn = SdkConnection::connect(host, port)?;
    conn.send_packet(0, PKT_REQUEST_CONTROLLER_COUNT, &[])?;
    let count_pkt = conn.read_packet()?;
    if count_pkt.len() < 4 {
        return Err("Invalid controller count response".to_string());
    }
    let count = u32::from_le_bytes([count_pkt[0], count_pkt[1], count_pkt[2], count_pkt[3]]);
    let proto_ver = conn.protocol_version;

    let mut parsed = Vec::new();
    for idx in 0..count {
        conn.send_packet(idx, PKT_REQUEST_CONTROLLER_DATA, &proto_ver.to_le_bytes())?;
        let data = conn.read_packet()?;
        if let Some(desc) = parse_controller_data(idx, &data, proto_ver) {
            // Switch to Direct / Custom mode
            let _ = conn.send_packet(idx, PKT_SET_CUSTOM_MODE, &[]);
            parsed.push((idx, desc));
        }
    }

    let shared = Arc::new(Mutex::new(conn));
    Ok(parsed
        .into_iter()
        .map(|(dev_idx, desc)| OpenRgbSdkDevice {
            conn: Arc::clone(&shared),
            dev_idx,
            desc,
        })
        .collect())
}

fn parse_controller_data(dev_idx: u32, data: &[u8], proto_ver: u32) -> Option<DeviceDescriptor> {
    let mut c = Cursor::new(data);
    let _data_size = c.u32()?;
    let _dev_type = c.u32()?;
    let name = c.string()?;
    let vendor = if proto_ver >= 1 {
        c.string()?
    } else {
        "OpenRGB".to_string()
    };
    let _description = c.string()?;
    let _version = c.string()?;
    let _serial = c.string()?;
    let _location = c.string()?;

    let num_modes = c.u16()? as usize;
    let _active_mode = c.u32()?;
    for _ in 0..num_modes {
        let _mode_name = c.string()?;
        let _val = c.u32()?;
        let _flags = c.u32()?;
        let _speed_min = c.u32()?;
        let _speed_max = c.u32()?;
        if proto_ver >= 3 {
            let _bright_min = c.u32()?;
            let _bright_max = c.u32()?;
        }
        let _colors_min = c.u32()?;
        let _colors_max = c.u32()?;
        let _speed = c.u32()?;
        if proto_ver >= 3 {
            let _brightness = c.u32()?;
        }
        let _dir = c.u32()?;
        let _color_mode = c.u32()?;
        let num_colors = c.u16()? as usize;
        c.skip(num_colors * 4)?;
    }

    let num_zones = c.u16()? as usize;
    let mut zones = Vec::with_capacity(num_zones);
    for z_idx in 0..num_zones {
        let z_name = c.string()?;
        let _z_type = c.u32()?;
        let leds_min = c.u32()? as usize;
        let leds_max = c.u32()? as usize;
        let led_count = c.u32()? as usize;
        let matrix_len = c.u16()? as usize;
        c.skip(matrix_len)?;
        zones.push(ZoneInfo {
            index: z_idx,
            name: z_name,
            led_count,
            leds_min,
            leds_max,
            resizable: false,
        });
    }

    Some(DeviceDescriptor {
        id: format!("openrgb:{dev_idx}:{name}"),
        name,
        vendor: if vendor.is_empty() {
            "OpenRGB".to_string()
        } else {
            vendor
        },
        backend: "OpenRGB SDK Bridge".to_string(),
        zones,
    })
}

impl RgbDevice for OpenRgbSdkDevice {
    fn descriptor(&self) -> DeviceDescriptor {
        self.desc.clone()
    }

    fn apply_leds(&mut self, colors: &[Rgb]) -> Result<(), String> {
        let led_count = self.desc.total_leds();
        let data_size = 4 + 2 + led_count * 4;
        let mut payload = Vec::with_capacity(data_size);
        payload.extend_from_slice(&(data_size as u32).to_le_bytes());
        payload.extend_from_slice(&(led_count as u16).to_le_bytes());
        for i in 0..led_count {
            let c = colors.get(i).copied().unwrap_or(Rgb::BLACK);
            payload.push(c.r);
            payload.push(c.g);
            payload.push(c.b);
            payload.push(0);
        }
        let mut guard = self
            .conn
            .lock()
            .map_err(|_| "OpenRGB mutex poisoned".to_string())?;
        guard.send_packet(self.dev_idx, PKT_UPDATE_LEDS, &payload)
    }
}
