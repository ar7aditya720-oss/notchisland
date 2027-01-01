<div align="center">
  <img src="logo.png" alt="NotchIsland Logo" width="88" height="88" />
  <h1>NotchIsland</h1>
  <p><strong>A lightweight, adaptive, glassmorphic Windows Dynamic Island &amp; Control Center built with Tauri 2 (Rust + WebView2).</strong></p>
  <p>
    <a href="https://ar7aditya720-oss.github.io/notchisland/"><img alt="Download Website" src="https://img.shields.io/badge/Website-Download%20Page-3b82f6?style=for-the-badge&logo=googlechrome&logoColor=white" /></a>
    <a href="https://github.com/ar7aditya720-oss/notchisland/releases/latest/download/NotchIsland.exe"><img alt="Download Windows exe" src="https://img.shields.io/badge/Download-NotchIsland.exe-22c55e?style=for-the-badge&logo=windows&logoColor=white" /></a>
  </p>
  <p>
    <img alt="Platform" src="https://img.shields.io/badge/platform-Windows%2010%20%7C%2011-0078D6?style=flat-square&logo=windows" />
    <img alt="Tauri" src="https://img.shields.io/badge/Tauri-2.x-24C8DB?style=flat-square&logo=tauri" />
    <img alt="Rust" src="https://img.shields.io/badge/Rust-2021-orange?style=flat-square&logo=rust" />
    <img alt="Frontend" src="https://img.shields.io/badge/Frontend-HTML%20%7C%20CSS%20%7C%20Vanilla%20JS-3b82f6?style=flat-square" />
  </p>
</div>

> **Quick Download:** Visit the **[NotchIsland Download Website](https://ar7aditya720-oss.github.io/notchisland/)** or grab **[NotchIsland.exe (latest release)](https://github.com/ar7aditya720-oss/notchisland/releases/latest/download/NotchIsland.exe)** directly — no build required. *(If Windows SmartScreen appears, click **More info → Run anyway**.)*

---

## Overview

**NotchIsland** brings a compact, intelligent, always-on-top **Dynamic Island** experience to Windows. It sits quietly at the top-center of your primary monitor as a minimal pill, adapts its shape and dimensions to whichever feature is active, lets non-notch clicks pass straight through to your desktop apps, and pairs with a standalone **Control Center** window for real-time customization.

- **Lightweight by design:** ~10.7 MB single executable, zero heavy JS frameworks, zero extra TLS/network Rust crates.
- **Native Windows APIs:** Real SMTC media control & seeking, WASAPI volume/mic mute, WinRT Bluetooth status, OS clipboard, system telemetry, and optional registry startup toggle.
- **Live Sync:** Every theme, size, animation, waveform, and module change in the Control Center applies instantaneously to the floating notch with zero restarts.

---

## Features

### 1. Compact & Adaptive Dynamic Island
- **Minimal idle pill** positioned top-center (`184×28px` default) with smooth rounded corners, subtle specular sheen, and glassmorphism blur.
- **Configurable Notch Sizes:**
  | Preset | Idle Pill | Live Media Pill |
  | :--- | :---: | :---: |
  | **Micro** | `148×24px` | `196×24px` |
  | **Compact** *(default)* | `184×28px` | `232×28px` |
  | **Standard** | `224×34px` | `268×34px` |
  | **Large** | `262×38px` | `302×38px` |
- **Adaptive States:**
  - **Idle:** Tiny horizontal pill showing status dot (green = mic live, amber = mic muted) and clock (or active Focus countdown).
  - **Live Media:** Expands subtly to display album artwork thumbnail, track title, and animated 4-bar equalizer.
  - **Notification Peek:** Widens temporarily (`304×36px`) to display alerts without forcing the full panel open.
  - **Expanded Modules:** Resizes smoothly per tab — `weather` (`368px`), `bt` (`372px`), `notes` (`376px`), `notices` (`382px`), `media` (`396px`, or `414px` with Lyrics open), `clip` (`404px`), `sites`/`sys`/`github` (`416px`), `shelf` (`468px`).
- **Auto-Hide Upward (Peek Strip):** Configurable **`0–60s` slider** (`0` = Never) plus quick preset chips (**Never**, **1s**, **2s**, **3s**, **5s**, **10s**, **30s**). Touching the top edge or peek strip smoothly reveals the notch.
- **Drag Left ↔ Right Positioning:** Drag the notch bar horizontally from either the compact pill or the empty space in the expanded top bar (smooth native Win32 dragging, zero jitter). Position persists across launches, double-clicking the top bar snaps back to center, and a **Horizontal Position** slider (**Left / Center / Right**) is also available in Control Center.
- **Smart Click-Through & DPI Scaling:** OS-level cursor watcher (`GetCursorPos` + `set_ignore_cursor_events`) derives the true CSS-to-physical scale from actual window size vs. `innerWidth`/`innerHeight`, preventing right-edge buttons (`⚙`, `📌`, `—`, `Next`, `Stop`) from ever becoming click-through under Windows display scaling or WebView2 zoom. Automatically re-centers on resolution/DPI changes.

### 2. Advanced Music Player & Interactive Audio Waveform
- **Windows SMTC Integration:** Works with Spotify, YouTube / YouTube Music (Chrome, Brave, Edge, Firefox), VLC, Apple Music, and Windows Media Player — backed by a cached MTA worker with bounded timeouts, automatic reset/retry on COM errors (e.g. `0x80010002`), window-title fallback when SMTC is unavailable, and `WM_APPCOMMAND` / media-key fallbacks.
- **Manual & Auto Refresh (`↻`):** Dedicated refresh button next to the Lyrics chip clears the cache, resets the SMTC session manager, and shows live sync status (plus automatic self-refresh after repeated errors). Decoupled polling ensures CPU/RAM/battery/volume updates never stall if SMTC is busy.
- **Live Album Art & App Jump:** Cached thumbnail loading with stale-art detection after track skips. Click the artwork or track info to bring the source media app to the foreground.
- **Controls:** Previous, Play/Pause, Next, Stop, and live WASAPI master volume slider.
- **Interactive Seekable Waveform (`<canvas>`):**
  - High-DPI crisp rendering (`devicePixelRatio`-aware) with 46 rounded bars deterministically shaped per track.
  - Played vs. unplayed gradient contrast + crisp playhead marker.
  - Subtle motion breathing while playing; pauses the `requestAnimationFrame` loop completely when collapsed, paused, on another tab, or when animations are reduced/off.
  - **Click or drag** anywhere on the waveform to seek live via Windows SMTC (`TryChangePlaybackPositionAsync`).
  - Hover preview timestamp tooltip + keyboard `←` / `→` (`±5s`) seeking.
  - Real-time timeline interpolation using SMTC `LastUpdatedTime` drift adjustment between polls.
- **3 Progress Styles:** Switch between **Waveform**, **Bars**, and **Minimal** in the Control Center.

### 3. Optional Synchronized Lyrics
- Powered by the open-source [LRCLIB](https://lrclib.net/) API (no API key required, zero extra Rust dependencies).
- Toggle **Lyrics** inside the Music Player (or disable the feature entirely in Control Center).
- Parses synced LRC timestamps, highlights the current line, auto-scrolls smoothly, and lets you **click any lyric line to seek** the track to that timestamp.
- Falls back honestly to plain (unsynced) lyrics or an unavailable message when offline or not found — never injects fake lyrics.

### 4. GitHub Contribution Activity Widget
- Displays the full-size **11px rounded contribution heatmap** with aligned month labels (`Jan`–`Dec`) and smooth horizontal scrolling across all 53 weeks of the selected year (auto-positioned to today for the current year).
- Includes a **GitHub-style vertical year selector** on the right (`2027`, `2026`, …) to switch between calendar years instantly, plus an **`18w` toggle** for the compact 18-week view.
- Shows the selected year's total contributions and active streak (with cross-year rollover and local date handling), or the longest streak (`Best:`) when viewing past years.
- Hover any square to inspect the exact contribution count and date; click `@username` to open that profile in your default browser.
- Works for **any public GitHub username** (no login/token needed) — configure under **Control Center → Behavior & Startup → GitHub Username**.
- Uses `https://github-contributions-api.jogruber.de/v4/<username>?y=all` with day-aware 30-minute `localStorage` caching and an offline fallback state.

### 5. All 10 Built-In Modules (Toggle & Reorder)
| Module | Description |
| :--- | :--- |
| **Media Player** | SMTC playback controls, album art, interactive waveform seek, volume slider, optional synced lyrics |
| **Quick Sites** | Add/remove/launch favorite URLs (defaults: YT Music, YouTube, Spotify) |
| **Smart Notices** | Live mic-muted alert, incoming phone file alerts, and runtime status notices |
| **GitHub Activity** | Compact public contribution heatmap, yearly count, and streak tracker |
| **Phone Drop & Shelf** | Two-way Wi-Fi/Hotspot LAN file transfer (up to 20 GB per file) with built-in offline QR generator, IP adapter selector, token regeneration, Explorer drag-and-drop, and `Downloads\NotchIsland` shortcut |
| **Bluetooth Devices** | View paired Windows Bluetooth devices and connection status; toggle Bluetooth radio ON/OFF |
| **Clipboard & Scratchpad** | Grab current Windows clipboard text, save snippets, one-click copy, and delete |
| **System & Focus** | Live CPU, RAM, and Battery gauges, default microphone mute toggle, 25-minute Pomodoro timer, and hover auto-hide delay selector |
| **Weather** | Configurable city weather card |
| **Quick Notes** | Local auto-saved scratchpad |

### 6. 12 Themes & Glass Controls
Switch themes live without restarting — persisted automatically in `localStorage` (`notch_config_v4`) with automatic contrast foreground (`--accent-fg`) calculation so bright accents stay readable:

**Original 6:**
- **Liquid Glass** — Translucent blur + specular rim
- **OLED Obsidian** — Deep pure black contrast
- **Frosted Aurora** — Soft teal & indigo frost
- **Cyber Halftone** — Vibrant magenta-blue edge
- **Dark Slate** — Matte neutral studio look
- **Warm Amber** — Late-night warm glow

**Added 6:**
- **Deep Black** — Pure black background with subtle borders and crisp white icons
- **Midnight** — Deep dark grey with balanced contrast
- **Frosted Glass** — High translucency with heavy backdrop blur and bright glass rim
- **Midnight Purple** — Dark obsidian shell with violet accents
- **Neon Blue** — Dark surface with subtle cyan-blue highlights and glow
- **AMOLED Black** — True `#000000` optimized for OLED panels (zero shadow bleed)

Additional sliders & controls: **Glass Blur**, **Surface Opacity**, **Corner Radius**, **Specular Rim Glow**, **Accent Color**, **Animation Mode** (`Smooth` / `Snappy` / `Reduced` / `Off`), **Show Album Artwork**, **Compact Live Media Pill**, **Optional Lyrics**, **Idle Auto-Hide Slider (`0–60s`)**, **Auto-Hide Hover Delay**, **Launch on Windows Startup**, **Module Visibility & Ordering**, and **Config JSON Export/Reset**.

---

## Project Architecture

```text
notch-island/
├── dist/
│   ├── index.html          # Floating Dynamic Island UI, waveform canvas, lyrics, GitHub widget, modules
│   ├── settings.html       # Standalone Control Center window (12 themes, sliders, modules, startup)
│   ├── bridge.js           # Tauri IPC bridge, hit-rect sync (with viewport size), event listeners
│   └── qrcode.js           # Zero-dependency offline QR generator (ISO/IEC 18004, Versions 1–5)
├── src-tauri/
│   ├── src/
│   │   ├── main.rs         # Windows GUI entry point
│   │   └── lib.rs          # Rust backend: SMTC + seek, WASAPI, WinRT BT, Clipboard, LAN server,
│   │                       # cursor watcher, system tray, single-instance, startup registry commands
│   ├── capabilities/
│   │   └── default.json    # Tauri 2 window & opener permissions
│   ├── icons/              # App & tray icons (.ico, .png)
│   ├── Cargo.toml          # Rust dependencies
│   └── tauri.conf.json     # Tauri 2 window & bundle configuration
├── logo.png                # App logo
└── README.md
```

### Native Tauri Commands (`src-tauri/src/lib.rs`)
- **Media:** `get_media_info`, `refresh_media`, `media_control`, `seek_media`, `open_media_app`
- **Audio & System:** `get_system_stats`, `get_audio_state`, `set_master_volume`, `toggle_mic_mute`
- **Bluetooth & Clipboard:** `list_bluetooth_devices`, `toggle_bluetooth_radio`, `set_clipboard_text`, `get_clipboard_text`
- **Window & Sync:** `update_pill_rect`, `set_notch_x_ratio`, `start_notch_drag`, `set_interaction_lock`, `set_hover_delay`, `open_settings_window`, `broadcast_config`, `hide_to_tray`, `open_external_url`
- **Startup (Windows Registry `HKCU\...\Run`):** `get_startup_enabled`, `set_startup_enabled`
- **LAN Phone Drop (Ports `8787–8796`):** `get_lan_info`, `set_pair_ip`, `regenerate_pair_token`, `get_shared_files`, `share_file_over_lan`, `remove_shared_file`, `open_shared_file`, `reveal_shared_file`, `open_downloads_folder`
- **Diagnostics:** `client_log` (writes to `%TEMP%\notch-island.log`)

---

## Prerequisites

- **Windows 10 / 11** (64-bit) with **WebView2 Runtime** (pre-installed on Windows 11 and modern Windows 10)
- **Rust** (`stable-x86_64-pc-windows-msvc`)
- **Tauri CLI v2** (`cargo install tauri-cli --version "^2"`)
- **Microsoft Visual Studio C++ Build Tools** (Desktop development with C++ + Windows SDK)

---

## Running & Building

### Launch Pre-Built Executable
```powershell
.\NotchIsland.exe
```

Open Control Center directly at launch:
```powershell
.\NotchIsland.exe --open-settings
```

### Development Mode
```powershell
cargo tauri dev
```

### Build Release Executable
```powershell
cargo tauri build --no-bundle
```
The compiled binary is generated at `src-tauri\target\release\notch-island.exe`.

### Build Installers (`.msi` & `.exe` NSIS)
```powershell
cargo tauri build
```
Installers are output to `src-tauri\target\release\bundle\`.

> **Tip (VS Build Tools not on default `PATH`):** If `cargo` reports `failed to find tool "cl.exe"`, initialize MSVC first in `cmd`:
> ```powershell
> cmd /c "call ""C:\Program Files (x86)\Microsoft Visual Studio\18\BuildTools\VC\Auxiliary\Build\vcvars64.bat"" >nul && cargo tauri build --no-bundle"
> ```
> *(Adjust the Visual Studio version folder — e.g. `2022` or `18` — to match your installation.)*

### Updating a Running Copy
Because NotchIsland uses `tauri-plugin-single-instance`, close any running instance before replacing or relaunching:
```powershell
Stop-Process -Name "NotchIsland","notch-island" -Force -ErrorAction SilentlyContinue
Start-Sleep -Milliseconds 400
Copy-Item ".\src-tauri\target\release\notch-island.exe" ".\NotchIsland.exe" -Force
Start-Process ".\NotchIsland.exe"
```

---

## Privacy & Data Storage

- **Settings, Quick Sites, Clipboard snippets, Quick Notes, and GitHub cache** are stored locally inside WebView2 `localStorage` (`notch_config_v4`, `notch_sites`, `notch_clips`, `notch_quick_notes`, `notch_hover_delay`, `notch_idle_hide_sec`).
- **Phone Drop** runs strictly over your local Wi-Fi/Hotspot (`http://<LAN-IP>:8787–8796/?t=<token>`) with a random pairing token. Files received from your phone are saved to `%USERPROFILE%\Downloads\NotchIsland`.
- **Optional external requests** (only when you use them):
  - **Synced Lyrics:** `https://lrclib.net/api/get`
  - **GitHub Activity:** `https://github-contributions-api.jogruber.de/v4/<username>?y=all`
- **Startup toggle** only writes/removes a single `NotchIsland` string entry under your current user registry key (`HKCU\Software\Microsoft\Windows\CurrentVersion\Run`) — no admin rights required.

---

## Troubleshooting

- **Settings / buttons feel unclickable:** Ensure you are running the latest build (it computes effective CSS-to-physical scale from `innerWidth`/`innerHeight` and covers the full expanded width).
- **Phone can't reach QR URL:** Make sure both phone and PC are on the same Wi-Fi/hotspot network, select the matching adapter IP in the QR dropdown, and allow NotchIsland through Windows Defender Firewall on **Private** networks.
- **GitHub graph shows old data after fast typing:** Click the **↻** button inside the GitHub tab after finishing typing your username.
- **Logs:** Runtime diagnostics are written to `%TEMP%\notch-island.log` (auto-rotated at 512 KB).

---

## License

Add your preferred license (e.g., MIT) before distributing binaries publicly.
