# LumaRGB

A lightweight, native Rust desktop RGB lighting controller with hardware-signal reactivity (Aquacomputer, NVIDIA GPU, CPU/RAM) and astronomical day/night brightness control.

## Install

Download **`LumaRGB-x64.msi`** from the [Releases](https://github.com/vingt-2/luma-rgb/releases) page and run it:

- Standard Microsoft Windows Installer (`.msi`) executed natively by `msiexec.exe`
- Per-user install to `%LOCALAPPDATA%\Programs\LumaRGB` (no administrator privileges required)
- Adds a Start Menu shortcut, user `PATH` entry, and clean Windows **Installed Apps** uninstallation

You can also download the standalone portable **`luma-rgb.exe`** from Releases.

## Features

- **Hardware Discovery & Embedded HID Database**
  - **ASRock Polychrome USB** (`26CE:01A2`): Native USB HID per-LED direct streaming across motherboard & ARGB headers, RG-swap handling, and addressable zone LED-count resizing.
  - **USB-IF HID LampArray (`Usage Page 0x59`)**: Automatic control of Windows Dynamic Lighting / HID LampArray keyboards, mice, and controllers.
  - **OpenRGB SDK Bridge**: Optional TCP client (`127.0.0.1:6742`) to drive SMBus RAM, GPU I2C, and any other OpenRGB-supported device.
  - **RGB/Cooling HID Scanner**: Embedded VID/PID registry sampled from OpenRGB and Linux `hwmon`.
- **Hardware Signal Reactivity**
  - **Aquacomputer Direct USB HID Telemetry** (`0x0C70` — OCTO, QUADRO, D5 NEXT, Farbwerk 360, Farbwerk, High Flow NEXT, Aquaero, LEAKSHIELD): Reads physical & virtual temperatures, coolant flow, fan RPMs, and power directly alongside Aquasuite.
  - **NVIDIA GPU (NVML)**: Dynamic `nvml.dll` loading for GPU temperature, load, and power draw.
  - **System Telemetry**: CPU and memory usage via `sysinfo`.
  - Map any signal to a multi-stop **Color Gradient**, **Bar Meter**, **Over-Temp Alert Pulse**, **Color Tint Blend**, or **Dynamic Brightness Curve**.
- **Day & Night Brightness**
  - Offline NOAA sunrise/sunset + solar elevation calculator with city presets and custom coordinates.
  - Smooth cosine-eased dusk/dawn transitions, configurable sunrise/sunset offsets, fixed clock schedule mode, perceptual gamma dimming, and manual Day/Night overrides.
- **RGB Effects & Profiles**
  - Solid, Breathing, Rainbow Wave, Spectrum Cycle, Dual Color Wave, Comet Scanner, Ember/Fire, Aurora Borealis, Starlight Sparkle, Hardware Signal Gradient, Hardware Signal Meter, and Off.
  - Global effects plus per-zone overrides and saved profiles in `%APPDATA%\LumaRGB\LumaRGB\config\config.json`.
- **Background Engine & System Tray**
  - Dedicated background render & sensor threads keep animations, thermal reactivity, and sunset dimming active while minimized to the system tray.

## Build From Source (Windows)

```powershell
# 1. Run tests and build LumaRGB
cargo test
cargo build --release

# 2. Build the Windows MSI installer (requires .NET SDK + WiX v5)
dotnet tool install --global wix --version 5.0.2
wix extension add -g WixToolset.UI.wixext/5.0.2
wix build installer\LumaRGB.wxs -ext WixToolset.UI.wixext -arch x64 -o dist\LumaRGB-x64.msi

# Outputs:
#   target\release\luma-rgb.exe
#   dist\LumaRGB-x64.msi
```

## CLI Diagnostics

```powershell
# Read-only hardware, HID database, Aquacomputer/GPU sensor, and solar probe
luma-rgb.exe --probe

# Launch directly minimized to the system tray
luma-rgb.exe --minimized
```

## License

MIT — see [LICENSE](LICENSE).
