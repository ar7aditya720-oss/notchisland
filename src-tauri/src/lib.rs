use base64::{engine::general_purpose::STANDARD as B64, Engine};
use serde::Serialize;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufWriter, Read};
use std::net::IpAddr;
use std::path::{Path, PathBuf};
use std::sync::{
    atomic::{AtomicBool, AtomicU64, Ordering},
    Arc, Mutex,
};
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::{
    menu::{Menu, MenuItem},
    tray::TrayIconBuilder,
    AppHandle, Emitter, Manager, PhysicalPosition, State,
};
use tauri_plugin_opener::OpenerExt;

#[cfg(windows)]
use windows::{
    core::PWSTR,
    Devices::Bluetooth::BluetoothDevice,
    Devices::Enumeration::DeviceInformation,
    Devices::Radios::{Radio, RadioKind, RadioState},
    Media::Control::{
        GlobalSystemMediaTransportControlsSession,
        GlobalSystemMediaTransportControlsSessionManager,
        GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    },
    Storage::Streams::DataReader,
    Win32::Foundation::{CloseHandle, BOOL, HWND, LPARAM, POINT, WPARAM},
    Win32::Media::Audio::{
        eCapture, eConsole, eRender, Endpoints::IAudioEndpointVolume, IMMDeviceEnumerator,
        MMDeviceEnumerator,
    },
    Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_MULTITHREADED},
    Win32::System::Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
    Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION,
    },
    Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT,
        KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, VIRTUAL_KEY, VK_LBUTTON,
        VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP,
    },
    Win32::UI::WindowsAndMessaging::{
        AllowSetForegroundWindow, BringWindowToTop, EnumWindows, GetCursorPos,
        GetWindowTextLengthW, GetWindowThreadProcessId, IsIconic, IsWindowVisible, PostMessageW,
        SetForegroundWindow, SetWindowPos, ShowWindow, ASFW_ANY, HWND_NOTOPMOST, HWND_TOPMOST,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOW,
        WM_APPCOMMAND,
    },
};

const MAX_UPLOAD_BYTES: u64 = 20 * 1024 * 1024 * 1024; // 20 GB cap

struct MediaCache {
    key: String,
    thumbnail_b64: Option<String>,
    thumb_hash: u64,
    prev_thumb_hash: u64,
    key_changed_at: Option<std::time::Instant>,
}

fn fnv1a_hash(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for &b in bytes {
        h ^= b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

fn detect_image_mime(bytes: &[u8]) -> &'static str {
    if bytes.len() >= 3 && bytes[0] == 0xFF && bytes[1] == 0xD8 && bytes[2] == 0xFF {
        "image/jpeg"
    } else if bytes.len() >= 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
        "image/png"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a") {
        "image/gif"
    } else if bytes.len() >= 2 && bytes[0] == b'B' && bytes[1] == b'M' {
        "image/bmp"
    } else {
        "image/png"
    }
}

#[derive(Clone)]
struct SharedFileEntry {
    id: String,
    name: String,
    size_bytes: u64,
    path: PathBuf,
    source: String, // "laptop" | "phone"
    timestamp: u64,
}

#[derive(Serialize, Clone)]
struct SharedFileDto {
    id: String,
    name: String,
    size_bytes: u64,
    size_kb: f64,
    source: String,
    timestamp: u64,
    url: String,
}

#[derive(Serialize, Clone)]
struct PhoneStatusDto {
    connected: bool,
    device_label: String,
    last_seen_sec: u64,
}

#[derive(Serialize, Clone)]
struct NetInterfaceDto {
    name: String,
    ip: String,
}

#[derive(Serialize, Clone)]
struct LanInfoDto {
    port: u16,
    token: String,
    selected_ip: String,
    connect_url: String,
    local_upload_base: String,
    downloads_dir: String,
    interfaces: Vec<NetInterfaceDto>,
    phone: PhoneStatusDto,
}

struct LanState {
    files: Vec<SharedFileEntry>,
    token: String,
    selected_ip: String,
    port: u16,
    downloads_dir: PathBuf,
    last_phone_seen: u64,
    last_phone_label: String,
}

struct AppState {
    sys: Arc<Mutex<sysinfo::System>>,
    media_cache: Arc<Mutex<MediaCache>>,
    lan: Arc<Mutex<LanState>>,
    pill_rect: Arc<Mutex<(f64, f64, f64, f64)>>,
    viewport_size: Arc<Mutex<(f64, f64)>>,
    notch_x_ratio: Arc<AtomicU64>,
    is_dragging_x: Arc<AtomicBool>,
    interaction_lock: Arc<AtomicBool>,
    hover_delay_ms: Arc<AtomicU64>,
    is_expanded_hint: Arc<AtomicBool>,
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Serialize, Clone)]
struct MediaInfo {
    title: String,
    artist: String,
    album: String,
    is_playing: bool,
    position_sec: f64,
    duration_sec: f64,
    can_seek: bool,
    source_app: String,
    sampled_at_ms: u64,
    thumbnail_b64: Option<String>,
}

#[derive(Serialize)]
struct SystemStats {
    cpu: f32,
    ram: f32,
    battery: u8,
    charging: bool,
}

#[derive(Serialize)]
struct AudioState {
    volume: u32,
    mic_muted: bool,
}

#[derive(Serialize)]
struct BtDevice {
    id: String,
    name: String,
    connected: bool,
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn log_line(level: &str, context: &str, message: &str) {
    let path = std::env::temp_dir().join("notch-island.log");
    if let Ok(meta) = fs::metadata(&path) {
        if meta.len() > 512 * 1024 {
            let _ = fs::write(&path, "");
        }
    }
    if let Ok(mut file) = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
    {
        use std::io::Write;
        let _ = writeln!(file, "[{}] [{}] [{}] {}", now_secs(), level, context, message);
    }
}

fn log_error(context: &str, message: &str) {
    log_line("ERROR", context, message);
}

fn log_info(context: &str, message: &str) {
    log_line("INFO", context, message);
}

#[tauri::command]
fn client_log(level: String, context: String, message: String) {
    let lvl = if level.eq_ignore_ascii_case("error") {
        "ERROR"
    } else {
        "INFO"
    };
    log_line(lvl, &context, &message);
}

fn downloads_dir() -> PathBuf {
    let base = std::env::var("USERPROFILE")
        .map(PathBuf::from)
        .map(|p| p.join("Downloads").join("NotchIsland"))
        .unwrap_or_else(|_| std::env::temp_dir().join("NotchIsland"));
    let _ = fs::create_dir_all(&base);
    base
}

fn list_lan_interfaces() -> Vec<NetInterfaceDto> {
    let mut scored: Vec<(i32, NetInterfaceDto)> = Vec::new();
    if let Ok(ifas) = local_ip_address::list_afinet_netifas() {
        for (name, ip) in ifas {
            if let IpAddr::V4(v4) = ip {
                let oct = v4.octets();
                if v4.is_loopback() || (oct[0] == 169 && oct[1] == 254) {
                    continue;
                }
                let is_private = oct[0] == 192 && oct[1] == 168
                    || oct[0] == 10
                    || (oct[0] == 172 && (16..=31).contains(&oct[1]));
                if !is_private {
                    continue;
                }
                let lower = name.to_lowercase();
                let mut score = 0;
                if lower.contains("wi-fi") || lower.contains("wifi") || lower.contains("wlan") {
                    score += 50;
                }
                if lower.contains("local area connection*") || lower.contains("hotspot") {
                    score += 40;
                }
                if lower.contains("ethernet") && !lower.contains("vethernet") {
                    score += 30;
                }
                if oct[0] == 192 && oct[1] == 168 {
                    score += 20;
                }
                if lower.contains("vethernet")
                    || lower.contains("wsl")
                    || lower.contains("virtual")
                    || lower.contains("vmware")
                    || lower.contains("docker")
                    || lower.contains("loopback")
                    || lower.contains("hyper-v")
                {
                    score -= 100;
                }
                scored.push((
                    score,
                    NetInterfaceDto {
                        name,
                        ip: v4.to_string(),
                    },
                ));
            }
        }
    }
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.ip.cmp(&b.1.ip)));
    let mut seen = Vec::new();
    let mut out = Vec::new();
    for (_, dto) in scored {
        if !seen.contains(&dto.ip) {
            seen.push(dto.ip.clone());
            out.push(dto);
        }
    }
    if out.is_empty() {
        if let Ok(ip) = local_ip_address::local_ip() {
            out.push(NetInterfaceDto {
                name: "Default".into(),
                ip: ip.to_string(),
            });
        } else {
            out.push(NetInterfaceDto {
                name: "Local".into(),
                ip: "127.0.0.1".into(),
            });
        }
    }
    out
}

fn new_pair_token() -> String {
    uuid::Uuid::new_v4().simple().to_string()[..8].to_string()
}

fn dto_from_entry(e: &SharedFileEntry, ip: &str, port: u16, token: &str) -> SharedFileDto {
    SharedFileDto {
        id: e.id.clone(),
        name: e.name.clone(),
        size_bytes: e.size_bytes,
        size_kb: e.size_bytes as f64 / 1024.0,
        source: e.source.clone(),
        timestamp: e.timestamp,
        url: format!("http://{}:{}/api/file/{}?t={}", ip, port, e.id, token),
    }
}

fn phone_status_from_lan(lan: &LanState) -> PhoneStatusDto {
    let now = now_secs();
    let connected = lan.last_phone_seen > 0 && now.saturating_sub(lan.last_phone_seen) <= 10;
    PhoneStatusDto {
        connected,
        device_label: if lan.last_phone_label.is_empty() {
            "Phone".into()
        } else {
            lan.last_phone_label.clone()
        },
        last_seen_sec: lan.last_phone_seen,
    }
}

fn make_lan_info(lan: &LanState) -> LanInfoDto {
    let interfaces = list_lan_interfaces();
    let ip = if interfaces.iter().any(|i| i.ip == lan.selected_ip) {
        lan.selected_ip.clone()
    } else {
        interfaces
            .first()
            .map(|i| i.ip.clone())
            .unwrap_or_else(|| "127.0.0.1".into())
    };
    LanInfoDto {
        port: lan.port,
        token: lan.token.clone(),
        selected_ip: ip.clone(),
        connect_url: format!("http://{}:{}/?t={}", ip, lan.port, lan.token),
        local_upload_base: format!("http://127.0.0.1:{}", lan.port),
        downloads_dir: lan.downloads_dir.to_string_lossy().to_string(),
        interfaces,
        phone: phone_status_from_lan(lan),
    }
}

fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h1 = (bytes[i + 1] as char).to_digit(16);
            let h2 = (bytes[i + 2] as char).to_digit(16);
            if let (Some(a), Some(b)) = (h1, h2) {
                out.push(((a << 4) | b) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

fn parse_query(qs: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    for pair in qs.split('&') {
        if pair.is_empty() {
            continue;
        }
        let mut it = pair.splitn(2, '=');
        let k = percent_decode(it.next().unwrap_or(""));
        let v = percent_decode(it.next().unwrap_or(""));
        if !k.is_empty() {
            map.insert(k, v);
        }
    }
    map
}

fn sanitize_filename(raw: &str) -> String {
    let base = raw.rsplit(['/', '\\']).next().unwrap_or("upload.bin");
    let mut clean: String = base
        .chars()
        .map(|c| {
            if matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
                || (c as u32) < 32
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    clean = clean.trim().trim_end_matches(['.', ' ']).to_string();
    if clean.is_empty() {
        clean = "upload.bin".into();
    }
    let upper_stem = clean
        .split('.')
        .next()
        .unwrap_or("")
        .to_uppercase();
    if matches!(
        upper_stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL"
            | "COM1" | "COM2" | "COM3" | "COM4" | "COM5" | "COM6" | "COM7" | "COM8" | "COM9"
            | "LPT1" | "LPT2" | "LPT3" | "LPT4" | "LPT5" | "LPT6" | "LPT7" | "LPT8" | "LPT9"
    ) {
        clean = format!("_{}", clean);
    }
    clean
}

fn unique_dest_path(dir: &Path, filename: &str) -> (String, PathBuf) {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return (filename.to_string(), candidate);
    }
    let p = Path::new(filename);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = p.extension().and_then(|s| s.to_str()).unwrap_or("");
    for idx in 1..10_000 {
        let new_name = if ext.is_empty() {
            format!("{} ({})", stem, idx)
        } else {
            format!("{} ({}).{}", stem, idx, ext)
        };
        let path = dir.join(&new_name);
        if !path.exists() {
            return (new_name, path);
        }
    }
    let fallback = format!("{}_{}", now_secs(), filename);
    (fallback.clone(), dir.join(fallback))
}

fn detect_device_label(ua: &str) -> String {
    let l = ua.to_lowercase();
    if l.contains("iphone") {
        "iPhone".into()
    } else if l.contains("ipad") {
        "iPad".into()
    } else if l.contains("android") {
        "Android Phone".into()
    } else if l.contains("macintosh") {
        "Mac".into()
    } else if l.contains("windows") {
        "Windows PC".into()
    } else {
        "Connected Device".into()
    }
}

fn json_escape(s: &str) -> String {
    serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
}

#[cfg(windows)]
fn init_mta() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

#[cfg(windows)]
fn get_best_media_session(
    manager: &GlobalSystemMediaTransportControlsSessionManager,
) -> Result<GlobalSystemMediaTransportControlsSession, String> {
    if let Ok(current) = manager.GetCurrentSession() {
        let is_playing = current
            .GetPlaybackInfo()
            .ok()
            .and_then(|p| p.PlaybackStatus().ok())
            == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
        if is_playing {
            return Ok(current);
        }
    }

    if let Ok(sessions) = manager.GetSessions() {
        let count = sessions.Size().unwrap_or(0);
        for idx in 0..count {
            if let Ok(sess) = sessions.GetAt(idx) {
                let is_playing = sess
                    .GetPlaybackInfo()
                    .ok()
                    .and_then(|p| p.PlaybackStatus().ok())
                    == Some(GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing);
                if is_playing {
                    return Ok(sess);
                }
            }
        }
    }

    if let Ok(current) = manager.GetCurrentSession() {
        return Ok(current);
    }

    if let Ok(sessions) = manager.GetSessions() {
        if sessions.Size().unwrap_or(0) > 0 {
            if let Ok(first) = sessions.GetAt(0) {
                return Ok(first);
            }
        }
    }

    Err("No active media session".to_string())
}

#[cfg(windows)]
fn send_media_vk(vk: VIRTUAL_KEY) -> Result<(), String> {
    let scan = unsafe { MapVirtualKeyW(vk.0 as u32, MAPVK_VK_TO_VSC) } as u16;
    let inputs = [
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: KEYEVENTF_EXTENDEDKEY,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        },
    ];
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    if sent != inputs.len() as u32 {
        return Err(format!("SendInput sent {}/{} events", sent, inputs.len()));
    }
    Ok(())
}

// ---------- 1. WINDOWS MEDIA (SMTC) WITH THUMBNAIL CACHE ----------
#[tauri::command]
async fn get_media_info(state: State<'_, AppState>) -> Result<MediaInfo, String> {
    let cache = state.media_cache.clone();
    tauri::async_runtime::spawn_blocking(move || get_media_info_blocking(&cache))
        .await
        .map_err(|e| e.to_string())?
}

fn get_media_info_blocking(cache_arc: &Arc<Mutex<MediaCache>>) -> Result<MediaInfo, String> {
    #[cfg(windows)]
    {
        init_mta();
        let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
            .map_err(|e| e.to_string())?
            .get()
            .map_err(|e| e.to_string())?;

        let session = match get_best_media_session(&manager) {
            Ok(s) => s,
            Err(err) => {
                if let Ok(mut c) = cache_arc.lock() {
                    c.key.clear();
                    c.thumbnail_b64 = None;
                    c.thumb_hash = 0;
                    c.prev_thumb_hash = 0;
                    c.key_changed_at = None;
                }
                return Err(err);
            }
        };

        let aumid = session
            .SourceAppUserModelId()
            .map(|s| s.to_string())
            .unwrap_or_default();

        let props = session
            .TryGetMediaPropertiesAsync()
            .map_err(|e| e.to_string())?
            .get()
            .map_err(|e| e.to_string())?;

        let title = props.Title().map(|s| s.to_string()).unwrap_or_default();
        let artist = props.Artist().map(|s| s.to_string()).unwrap_or_default();
        let album = props.AlbumTitle().map(|s| s.to_string()).unwrap_or_default();
        let playback = session.GetPlaybackInfo().map_err(|e| e.to_string())?;
        let is_playing = playback.PlaybackStatus().map_err(|e| e.to_string())?
            == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing;
        let can_seek = playback
            .Controls()
            .ok()
            .and_then(|c| c.IsPlaybackPositionEnabled().ok())
            .unwrap_or(false);

        let timeline = session.GetTimelineProperties().map_err(|e| e.to_string())?;
        let start_sec = timeline
            .StartTime()
            .map(|t| t.Duration as f64 / 10_000_000.0)
            .unwrap_or(0.0);
        let raw_pos = timeline
            .Position()
            .map(|t| t.Duration as f64 / 10_000_000.0)
            .unwrap_or(0.0);
        let raw_end = timeline
            .EndTime()
            .map(|t| t.Duration as f64 / 10_000_000.0)
            .unwrap_or(0.0);
        let dur = (raw_end - start_sec).max(0.0);
        let mut pos = (raw_pos - start_sec).max(0.0);

        let sampled_at_ms = now_millis();
        if is_playing && dur > 0.0 {
            if let Ok(last_upd) = timeline.LastUpdatedTime() {
                const WIN_EPOCH_OFFSET_100NS: i64 = 116_444_736_000_000_000;
                if last_upd.UniversalTime > WIN_EPOCH_OFFSET_100NS {
                    let upd_ms = ((last_upd.UniversalTime - WIN_EPOCH_OFFSET_100NS) / 10_000) as u64;
                    if sampled_at_ms > upd_ms {
                        let elapsed = (sampled_at_ms - upd_ms) as f64 / 1000.0;
                        if elapsed <= 1800.0 {
                            pos = (pos + elapsed).min(dur);
                        }
                    }
                }
            }
        }
        if dur > 0.0 {
            pos = pos.clamp(0.0, dur);
        }

        let key = format!("{}||{}||{}", aumid, title, artist);
        let (cached_thumb, should_refetch) = cache_arc
            .lock()
            .ok()
            .map(|mut c| {
                if c.key != key || key.is_empty() {
                    // Track changed: remember the previous track's banner hash so we detect stale art
                    c.prev_thumb_hash = c.thumb_hash;
                    c.thumb_hash = 0;
                    c.thumbnail_b64 = None;
                    c.key = key.clone();
                    c.key_changed_at = Some(std::time::Instant::now());
                    (None, true)
                } else {
                    let settling = c
                        .key_changed_at
                        .map(|t| t.elapsed().as_millis() < 3500)
                        .unwrap_or(false);
                    // Never lock in a missing thumbnail or a stale previous-track banner while settling
                    let stale_art = settling
                        && c.prev_thumb_hash != 0
                        && c.thumb_hash == c.prev_thumb_hash;
                    if c.thumbnail_b64.is_none() || stale_art {
                        (c.thumbnail_b64.clone(), true)
                    } else {
                        (c.thumbnail_b64.clone(), false)
                    }
                }
            })
            .unwrap_or((None, true));

        let thumbnail_b64 = if !should_refetch {
            cached_thumb
        } else {
            let mut thumb_out = None;
            let mut new_hash = 0u64;
            if let Ok(thumb_ref) = props.Thumbnail() {
                if let Ok(stream) = thumb_ref.OpenReadAsync().and_then(|op| op.get()) {
                    let size = stream.Size().unwrap_or(0) as u32;
                    if size > 0 && size < 6_000_000 {
                        if let Ok(reader) = DataReader::CreateDataReader(&stream) {
                            if reader.LoadAsync(size).and_then(|op| op.get()).is_ok() {
                                let mut buf = vec![0u8; size as usize];
                                if reader.ReadBytes(&mut buf).is_ok() {
                                    new_hash = fnv1a_hash(&buf);
                                    let mime = detect_image_mime(&buf);
                                    thumb_out = Some(format!(
                                        "data:{};base64,{}",
                                        mime,
                                        B64.encode(&buf)
                                    ));
                                }
                            }
                        }
                    }
                }
            }
            if let Ok(mut c) = cache_arc.lock() {
                if c.key == key {
                    if let Some(ref img) = thumb_out {
                        c.thumbnail_b64 = Some(img.clone());
                        c.thumb_hash = new_hash;
                    }
                }
            }
            thumb_out.or(cached_thumb)
        };

        Ok(MediaInfo {
            title,
            artist,
            album,
            is_playing,
            position_sec: pos,
            duration_sec: dur,
            can_seek,
            source_app: aumid,
            sampled_at_ms,
            thumbnail_b64,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = cache_arc;
        Err("Windows only".into())
    }
}

#[cfg(windows)]
fn run_with_timeout<T: Send + 'static>(
    timeout_ms: u64,
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    match rx.recv_timeout(std::time::Duration::from_millis(timeout_ms)) {
        Ok(res) => res,
        Err(_) => Err(format!("timed out after {timeout_ms}ms")),
    }
}

#[cfg(windows)]
fn aumid_to_targets(aumid: &str) -> (Vec<String>, Option<&'static str>) {
    let lower = aumid.to_lowercase();
    let mut process_targets: Vec<String> = Vec::new();
    let mut launch_fallback: Option<&'static str> = None;

    if lower.contains("spotify") {
        process_targets.push("spotify.exe".into());
        launch_fallback = Some("spotify:");
    } else if lower.contains("chrome") {
        process_targets.push("chrome.exe".into());
        launch_fallback = Some("chrome");
    } else if lower.contains("msedge") || lower.contains("edge") {
        process_targets.push("msedge.exe".into());
        launch_fallback = Some("msedge");
    } else if lower.contains("brave") {
        process_targets.push("brave.exe".into());
        launch_fallback = Some("brave");
    } else if lower.contains("firefox") || lower.contains("308046b0af4a39cb") {
        process_targets.push("firefox.exe".into());
        launch_fallback = Some("firefox");
    } else if lower.contains("vlc") {
        process_targets.push("vlc.exe".into());
        launch_fallback = Some("vlc");
    } else if lower.contains("applemusic") {
        process_targets.push("applemusic.exe".into());
    } else if lower.contains("zunemusic") || lower.contains("mediaplayer") {
        process_targets.push("microsoft.media.player.exe".into());
        process_targets.push("wmplayer.exe".into());
    } else if lower.ends_with(".exe") {
        if let Some(name) = Path::new(&lower).file_name().and_then(|s| s.to_str()) {
            process_targets.push(name.to_string());
        }
    }
    (process_targets, launch_fallback)
}

#[cfg(windows)]
fn send_app_command_to_aumid(aumid: &str, app_cmd: isize) -> bool {
    let (targets, _) = aumid_to_targets(aumid);
    if targets.is_empty() {
        return false;
    }
    let mut search = WindowSearch {
        targets,
        found: None,
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_media_window_proc),
            LPARAM(&mut search as *mut WindowSearch as isize),
        );
        if let Some(hwnd) = search.found {
            let lparam = LPARAM(app_cmd << 16);
            let wparam = WPARAM(hwnd.0 as usize);
            return PostMessageW(hwnd, WM_APPCOMMAND, wparam, lparam).is_ok();
        }
    }
    false
}

#[tauri::command]
async fn media_control(
    action: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<MediaInfo>, String> {
    log_info("media_control", &format!("received action='{action}'"));
    let cache = state.media_cache.clone();
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(windows)]
        {
            init_mta();
            let manager = match GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .and_then(|op| op.get())
            {
                Ok(m) => Some(m),
                Err(e) => {
                    log_error("media_control", &format!("SMTC manager request failed: {e}"));
                    None
                }
            };

            let session = manager
                .as_ref()
                .and_then(|m| match get_best_media_session(m) {
                    Ok(s) => Some(s),
                    Err(e) => {
                        log_error("media_control", &format!("No SMTC session for '{action}': {e}"));
                        None
                    }
                });

            let before = get_media_info_blocking(&cache).ok();
            let before_title = before.as_ref().map(|m| m.title.clone()).unwrap_or_default();
            let before_artist = before.as_ref().map(|m| m.artist.clone()).unwrap_or_default();
            let before_pos = before.as_ref().map(|m| m.position_sec).unwrap_or(0.0);
            let aumid = session
                .as_ref()
                .and_then(|s| s.SourceAppUserModelId().ok())
                .map(|s| s.to_string())
                .unwrap_or_default();

            let controls = session
                .as_ref()
                .and_then(|s| s.GetPlaybackInfo().ok())
                .and_then(|p| p.Controls().ok());
            let is_next_enabled = controls.as_ref().and_then(|c| c.IsNextEnabled().ok());
            let is_prev_enabled = controls.as_ref().and_then(|c| c.IsPreviousEnabled().ok());

            let skip_allowed = match action.as_str() {
                "next" => is_next_enabled.unwrap_or(true),
                "prev" => is_prev_enabled.unwrap_or(true),
                _ => true,
            };

            let mut handled = false;
            if let Some(ref _sess) = session {
                if !skip_allowed {
                    log_info(
                        "media_control",
                        &format!(
                            "SMTC controls disabled for '{action}' on '{aumid}' (next={:?} prev={:?}); using fallbacks",
                            is_next_enabled, is_prev_enabled
                        ),
                    );
                } else {
                    let act = action.clone();
                    let smtc_res = run_with_timeout(700, move || {
                        init_mta();
                        let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                            .map_err(|e| e.to_string())?
                            .get()
                            .map_err(|e| e.to_string())?;
                        let s = get_best_media_session(&mgr)?;
                        let r = match act.as_str() {
                            "toggle" => s.TryTogglePlayPauseAsync().and_then(|op| op.get()),
                            "play" => s.TryPlayAsync().and_then(|op| op.get()),
                            "pause" => s.TryPauseAsync().and_then(|op| op.get()),
                            "stop" => s.TryStopAsync().and_then(|op| op.get()),
                            "next" => s.TrySkipNextAsync().and_then(|op| op.get()),
                            "prev" => s.TrySkipPreviousAsync().and_then(|op| op.get()),
                            _ => Ok(true),
                        };
                        r.map_err(|e| e.to_string())
                    });
                    match smtc_res {
                        Ok(true) => handled = true,
                        Ok(false) => {
                            log_error(
                                "media_control",
                                &format!("SMTC action '{action}' on '{aumid}' returned false; falling back"),
                            );
                        }
                        Err(e) => {
                            log_error(
                                "media_control",
                                &format!("SMTC action '{action}' on '{aumid}' failed ({e}); falling back"),
                            );
                        }
                    }
                }
            }

            let fallback_vk = match action.as_str() {
                "next" => Some(VK_MEDIA_NEXT_TRACK),
                "prev" => Some(VK_MEDIA_PREV_TRACK),
                "toggle" | "play" | "pause" => Some(VK_MEDIA_PLAY_PAUSE),
                "stop" => Some(VK_MEDIA_STOP),
                _ => None,
            };
            let app_cmd = match action.as_str() {
                "next" => Some(11isize),               // APPCOMMAND_MEDIA_NEXTTRACK
                "prev" => Some(12isize),               // APPCOMMAND_MEDIA_PREVIOUSTRACK
                "stop" => Some(13isize),               // APPCOMMAND_MEDIA_STOP
                "toggle" | "play" | "pause" => Some(14isize), // APPCOMMAND_MEDIA_PLAY_PAUSE
                _ => None,
            };

            let mut used_appcmd = false;
            let mut used_vk = false;

            if !handled {
                if let Some(cmd) = app_cmd {
                    used_appcmd = send_app_command_to_aumid(&aumid, cmd);
                }
                if !used_appcmd {
                    if let Some(vk) = fallback_vk {
                        if let Err(e) = send_media_vk(vk) {
                            log_error(
                                "media_control",
                                &format!("Virtual key fallback for '{action}' failed: {e}"),
                            );
                            return Err(e);
                        } else {
                            used_vk = true;
                        }
                    }
                }
            }

            // Wait so browser/player SMTC finishes updating title + artwork
            let initial_wait = if action == "next" || action == "prev" {
                600
            } else {
                250
            };
            std::thread::sleep(std::time::Duration::from_millis(initial_wait));
            let mut fresh = get_media_info_blocking(&cache).ok();

            // If SMTC reported Ok(true) but track did not change at all, try WM_APPCOMMAND (or extended VK if no window).
            if (action == "next" || action == "prev") && !used_vk && !used_appcmd && !before_title.is_empty() {
                let unchanged = fresh
                    .as_ref()
                    .map(|f| {
                        f.title == before_title
                            && f.artist == before_artist
                            && (f.position_sec - before_pos).abs() < 2.5
                    })
                    .unwrap_or(false);
                if unchanged {
                    if let Some(cmd) = app_cmd {
                        used_appcmd = send_app_command_to_aumid(&aumid, cmd);
                    }
                    if !used_appcmd {
                        if let Some(vk) = fallback_vk {
                            used_vk = send_media_vk(vk).is_ok();
                        }
                    }
                    log_info(
                        "media_control",
                        &format!(
                            "Track unchanged after SMTC '{action}' on '{aumid}'; sent appcmd={used_appcmd} vk={used_vk}"
                        ),
                    );
                    std::thread::sleep(std::time::Duration::from_millis(450));
                    fresh = get_media_info_blocking(&cache).ok();
                }
            }

            log_info(
                "media_control",
                &format!(
                    "action={} aumid='{}' next_en={:?} prev_en={:?} handled={} appcmd={} vk={} '{}' -> '{}' thumb_len={}",
                    action,
                    aumid,
                    is_next_enabled,
                    is_prev_enabled,
                    handled,
                    used_appcmd,
                    used_vk,
                    before_title,
                    fresh.as_ref().map(|m| m.title.as_str()).unwrap_or(""),
                    fresh
                        .as_ref()
                        .and_then(|m| m.thumbnail_b64.as_ref())
                        .map(|s| s.len())
                        .unwrap_or(0)
                ),
            );

            if let Some(ref info) = fresh {
                let _ = app.emit("native:media", info.clone());
            }
            Ok(fresh)
        }
        #[cfg(not(windows))]
        {
            let _ = (action, app, cache);
            Err("Windows only".into())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(windows)]
struct WindowSearch {
    targets: Vec<String>,
    found: Option<HWND>,
}

#[cfg(windows)]
unsafe extern "system" fn enum_media_window_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
    let search = &mut *(lparam.0 as *mut WindowSearch);
    if !IsWindowVisible(hwnd).as_bool() {
        return BOOL(1);
    }
    if GetWindowTextLengthW(hwnd) <= 0 {
        return BOOL(1);
    }
    let mut pid: u32 = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 {
        return BOOL(1);
    }
    if let Ok(proc_handle) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) {
        let mut buf = [0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            proc_handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
        .is_ok();
        let _ = CloseHandle(proc_handle);
        if ok && size > 0 {
            let full = String::from_utf16_lossy(&buf[..size as usize]).to_lowercase();
            let exe_name = Path::new(&full)
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("")
                .to_string();
            if search
                .targets
                .iter()
                .any(|t| exe_name == *t || exe_name.contains(t.as_str()))
            {
                search.found = Some(hwnd);
                return BOOL(0);
            }
        }
    }
    BOOL(1)
}

#[cfg(windows)]
fn focus_process_window(targets: &[String]) -> bool {
    if targets.is_empty() {
        return false;
    }
    let mut search = WindowSearch {
        targets: targets.to_vec(),
        found: None,
    };
    unsafe {
        let _ = EnumWindows(
            Some(enum_media_window_proc),
            LPARAM(&mut search as *mut WindowSearch as isize),
        );
        if let Some(hwnd) = search.found {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            }
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
            return true;
        }
    }
    false
}

#[tauri::command]
async fn seek_media(
    position_sec: f64,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Option<MediaInfo>, String> {
    let cache = state.media_cache.clone();
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(windows)]
        {
            let target_sec = position_sec.max(0.0);
            let res = run_with_timeout(700, move || {
                init_mta();
                let mgr = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                    .map_err(|e| e.to_string())?
                    .get()
                    .map_err(|e| e.to_string())?;
                let session = get_best_media_session(&mgr)?;
                let timeline = session.GetTimelineProperties().map_err(|e| e.to_string())?;
                let start_ticks = timeline.StartTime().map(|t| t.Duration).unwrap_or(0);
                let end_ticks = timeline.EndTime().map(|t| t.Duration).unwrap_or(0);
                let mut req_ticks = start_ticks + (target_sec * 10_000_000.0).round() as i64;
                if end_ticks > start_ticks {
                    req_ticks = req_ticks.clamp(start_ticks, end_ticks);
                } else {
                    req_ticks = req_ticks.max(0);
                }
                let ok = session
                    .TryChangePlaybackPositionAsync(req_ticks)
                    .map_err(|e| e.to_string())?
                    .get()
                    .map_err(|e| e.to_string())?;
                Ok(ok)
            });
            match res {
                Ok(ok) => {
                    log_info("seek_media", &format!("seek={target_sec:.2}s ok={ok}"));
                }
                Err(e) => {
                    log_error("seek_media", &format!("seek={target_sec:.2}s failed: {e}"));
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(120));
            let fresh = get_media_info_blocking(&cache).ok();
            if let Some(ref info) = fresh {
                let _ = app.emit("native:media", info.clone());
            }
            Ok(fresh)
        }
        #[cfg(not(windows))]
        {
            let _ = (position_sec, app, cache);
            Err("Windows only".into())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
fn get_startup_enabled() -> Result<bool, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        let out = std::process::Command::new("reg")
            .args([
                "query",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "NotchIsland",
            ])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        Ok(out.status.success())
    }
    #[cfg(not(windows))]
    Ok(false)
}

#[tauri::command]
fn set_startup_enabled(enabled: bool) -> Result<bool, String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x08000000;
        if enabled {
            let exe = std::env::current_exe().map_err(|e| e.to_string())?;
            let val = format!("\"{}\"", exe.to_string_lossy());
            let out = std::process::Command::new("reg")
                .args([
                    "add",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "NotchIsland",
                    "/t",
                    "REG_SZ",
                    "/d",
                    &val,
                    "/f",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .output()
                .map_err(|e| e.to_string())?;
            if !out.status.success() {
                return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
            }
            Ok(true)
        } else {
            let _ = std::process::Command::new("reg")
                .args([
                    "delete",
                    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                    "/v",
                    "NotchIsland",
                    "/f",
                ])
                .creation_flags(CREATE_NO_WINDOW)
                .output();
            Ok(false)
        }
    }
    #[cfg(not(windows))]
    Ok(enabled)
}

#[tauri::command]
async fn open_media_app() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(windows)]
        {
            init_mta();
            let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()
                .map_err(|e| {
                    let msg = format!("SMTC manager request failed: {e}");
                    log_error("open_media_app", &msg);
                    msg
                })?
                .get()
                .map_err(|e| {
                    let msg = format!("SMTC manager get failed: {e}");
                    log_error("open_media_app", &msg);
                    msg
                })?;

            let session = get_best_media_session(&manager).map_err(|e| {
                log_error("open_media_app", &e);
                e
            })?;

            let aumid = session
                .SourceAppUserModelId()
                .map(|s| s.to_string())
                .map_err(|e| {
                    let msg = format!("Failed to read SourceAppUserModelId: {e}");
                    log_error("open_media_app", &msg);
                    msg
                })?;

            let (process_targets, launch_fallback) = aumid_to_targets(&aumid);

            if focus_process_window(&process_targets) {
                return Ok(());
            }

            if aumid.contains('!') {
                let target = format!("shell:AppsFolder\\{}", aumid);
                if let Err(e) = std::process::Command::new("explorer.exe").arg(&target).spawn() {
                    let msg = format!("Failed to launch AppsFolder '{aumid}': {e}");
                    log_error("open_media_app", &msg);
                    return Err(msg);
                }
                return Ok(());
            }

            if let Some(cmd) = launch_fallback {
                let launched = if cmd.ends_with(':') {
                    open::that(cmd).map_err(|e| e.to_string())
                } else {
                    std::process::Command::new("cmd")
                        .args(["/C", "start", "", cmd])
                        .spawn()
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                };
                if let Err(e) = launched {
                    let msg = format!("Failed to launch '{cmd}' for AUMID '{aumid}': {e}");
                    log_error("open_media_app", &msg);
                    return Err(msg);
                }
                return Ok(());
            }

            let msg = format!("Could not find or launch window for AUMID '{aumid}'");
            log_error("open_media_app", &msg);
            Err(msg)
        }
        #[cfg(not(windows))]
        {
            Err("Windows only".into())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- 2. SYSTEM TELEMETRY ----------
#[tauri::command]
async fn get_system_stats(state: State<'_, AppState>) -> Result<SystemStats, String> {
    let sys_arc = state.sys.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let mut sys = sys_arc.lock().map_err(|e| e.to_string())?;
        sys.refresh_cpu_usage();
        sys.refresh_memory();

        let cpu = sys.global_cpu_usage();
        let total_mem = sys.total_memory().max(1) as f32;
        let ram = (sys.used_memory() as f32 / total_mem) * 100.0;

        let (mut battery, mut charging) = (100u8, false);
        #[cfg(windows)]
        unsafe {
            let mut status = SYSTEM_POWER_STATUS::default();
            if GetSystemPowerStatus(&mut status).is_ok() {
                if status.BatteryLifePercent <= 100 {
                    battery = status.BatteryLifePercent;
                }
                charging = status.ACLineStatus == 1;
            }
        }

        Ok(SystemStats {
            cpu,
            ram,
            battery,
            charging,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- 3. WASAPI VOLUME & MIC MUTE ----------
#[cfg(windows)]
unsafe fn get_endpoint(capture: bool) -> Result<IAudioEndpointVolume, String> {
    init_mta();
    let enumerator: IMMDeviceEnumerator =
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).map_err(|e| e.to_string())?;
    let flow = if capture { eCapture } else { eRender };
    let device = enumerator
        .GetDefaultAudioEndpoint(flow, eConsole)
        .map_err(|e| e.to_string())?;
    device
        .Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None)
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn get_audio_state() -> Result<AudioState, String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(windows)]
        unsafe {
            let speaker = get_endpoint(false)?;
            let vol = (speaker
                .GetMasterVolumeLevelScalar()
                .map_err(|e| e.to_string())?
                * 100.0)
                .round() as u32;
            let mic_muted = get_endpoint(true)
                .and_then(|m| m.GetMute().map(|b| b.as_bool()).map_err(|e| e.to_string()))
                .unwrap_or(false);
            Ok(AudioState {
                volume: vol,
                mic_muted,
            })
        }
        #[cfg(not(windows))]
        Ok(AudioState {
            volume: 70,
            mic_muted: false,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn set_master_volume(level: f32) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(windows)]
        unsafe {
            let speaker = get_endpoint(false)?;
            speaker
                .SetMasterVolumeLevelScalar((level / 100.0).clamp(0.0, 1.0), std::ptr::null())
                .map_err(|e| e.to_string())
        }
        #[cfg(not(windows))]
        {
            let _ = level;
            Ok(())
        }
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn toggle_mic_mute() -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(windows)]
        unsafe {
            let mic = get_endpoint(true)?;
            let currently_muted = mic.GetMute().map_err(|e| e.to_string())?.as_bool();
            let next = !currently_muted;
            mic.SetMute(next, std::ptr::null())
                .map_err(|e| e.to_string())?;
            Ok(next)
        }
        #[cfg(not(windows))]
        Ok(false)
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- 4. BLUETOOTH (WinRT) ----------
#[tauri::command]
async fn list_bluetooth_devices() -> Result<Vec<BtDevice>, String> {
    tauri::async_runtime::spawn_blocking(|| {
        #[cfg(windows)]
        {
            init_mta();
            let selector = BluetoothDevice::GetDeviceSelector().map_err(|e| e.to_string())?;
            let devices = DeviceInformation::FindAllAsyncAqsFilter(&selector)
                .map_err(|e| e.to_string())?
                .get()
                .map_err(|e| e.to_string())?;

            let mut list = Vec::new();
            for i in 0..devices.Size().unwrap_or(0) {
                if let Ok(info) = devices.GetAt(i) {
                    if let Ok(id_hstr) = info.Id() {
                        let id = id_hstr.to_string();
                        let name = info.Name().map(|s| s.to_string()).unwrap_or_default();
                        let connected = BluetoothDevice::FromIdAsync(&id_hstr)
                            .and_then(|op| op.get())
                            .and_then(|d| d.ConnectionStatus())
                            .map(|s| s.0 == 1)
                            .unwrap_or(false);
                        list.push(BtDevice {
                            id,
                            name,
                            connected,
                        });
                    }
                }
            }
            Ok(list)
        }
        #[cfg(not(windows))]
        Ok(vec![])
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn toggle_bluetooth_radio(enable: bool) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || {
        #[cfg(windows)]
        {
            init_mta();
            let radios = Radio::GetRadiosAsync()
                .map_err(|e| e.to_string())?
                .get()
                .map_err(|e| e.to_string())?;
            for i in 0..radios.Size().unwrap_or(0) {
                if let Ok(radio) = radios.GetAt(i) {
                    if radio.Kind().ok() == Some(RadioKind::Bluetooth) {
                        let target = if enable {
                            RadioState::On
                        } else {
                            RadioState::Off
                        };
                        radio
                            .SetStateAsync(target)
                            .map_err(|e| e.to_string())?
                            .get()
                            .ok();
                        return Ok(enable);
                    }
                }
            }
            Err("No Bluetooth adapter found".into())
        }
        #[cfg(not(windows))]
        Ok(enable)
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- 5. OS CLIPBOARD ----------
#[tauri::command]
async fn set_clipboard_text(text: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        cb.set_text(text).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
async fn get_clipboard_text() -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(|| {
        let mut cb = arboard::Clipboard::new().map_err(|e| e.to_string())?;
        cb.get_text().map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ---------- 6. WINDOW, HOVER TIMING & EXTERNAL LINKS ----------
#[tauri::command]
fn update_pill_rect(
    left: f64,
    top: f64,
    right: f64,
    bottom: f64,
    expanded: bool,
    win_w: Option<f64>,
    win_h: Option<f64>,
    state: State<'_, AppState>,
) {
    let was_expanded = state.is_expanded_hint.swap(expanded, Ordering::Relaxed);
    if let Ok(mut rect) = state.pill_rect.lock() {
        *rect = (left, top, right, bottom);
    }
    if let (Some(w), Some(h)) = (win_w, win_h) {
        if w > 50.0 && h > 50.0 {
            if let Ok(mut vp) = state.viewport_size.lock() {
                *vp = (w, h);
            }
        }
    }
    if was_expanded != expanded {
        log_info(
            "pill_rect",
            &format!("expanded={expanded} rect=({left:.1}, {top:.1}, {right:.1}, {bottom:.1})"),
        );
    }
}

fn load_ratio(atom: &AtomicU64) -> f64 {
    let r = f64::from_bits(atom.load(Ordering::Relaxed));
    if r.is_finite() {
        r.clamp(0.0, 1.0)
    } else {
        0.5
    }
}

fn compute_notch_x(mpos_x: i32, mon_w: i32, win_w: i32, ratio: f64) -> i32 {
    let max_offset = (mon_w - win_w).max(0) as f64;
    mpos_x + (max_offset * ratio.clamp(0.0, 1.0)).round() as i32
}

#[tauri::command]
fn set_notch_x_ratio(
    ratio: f64,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<f64, String> {
    let clamped = if ratio.is_finite() {
        ratio.clamp(0.0, 1.0)
    } else {
        0.5
    };
    state
        .notch_x_ratio
        .store(clamped.to_bits(), Ordering::Relaxed);
    if let Some(win) = app.get_webview_window("main") {
        if let Ok(Some(monitor)) = win.primary_monitor() {
            let msize = monitor.size();
            let mpos = monitor.position();
            let win_w = win.outer_size().map(|s| s.width as i32).unwrap_or(540);
            let target_x = compute_notch_x(mpos.x, msize.width as i32, win_w, clamped);
            let _ = win.set_position(PhysicalPosition::new(target_x, mpos.y));
        }
    }
    let _ = app.emit("notch:position-changed", clamped);
    Ok(clamped)
}

#[tauri::command]
fn start_notch_drag(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    #[cfg(windows)]
    {
        if state
            .is_dragging_x
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::Relaxed)
            .is_err()
        {
            return Ok(());
        }
        let Some(win) = app.get_webview_window("main") else {
            state.is_dragging_x.store(false, Ordering::Relaxed);
            return Err("Main window not found".into());
        };
        let drag_flag = state.is_dragging_x.clone();
        let ratio_atom = state.notch_x_ratio.clone();
        let lock_flag = state.interaction_lock.clone();
        let app_handle = app.clone();

        std::thread::spawn(move || {
            lock_flag.store(true, Ordering::Relaxed);
            let Ok(raw_hwnd) = win.hwnd() else {
                lock_flag.store(false, Ordering::Relaxed);
                drag_flag.store(false, Ordering::Relaxed);
                return;
            };
            let hwnd = HWND(raw_hwnd.0);
            let (mpos_x, mpos_y, mon_w) = win
                .primary_monitor()
                .ok()
                .flatten()
                .map(|m| {
                    (
                        m.position().x,
                        m.position().y,
                        m.size().width as i32,
                    )
                })
                .unwrap_or((0, 0, 1920));
            let win_w = win.outer_size().map(|s| s.width as i32).unwrap_or(540);
            let start_win_x = win.outer_position().map(|p| p.x).unwrap_or(mpos_x);
            let mut start_pt = POINT::default();
            if unsafe { GetCursorPos(&mut start_pt) }.is_err() {
                lock_flag.store(false, Ordering::Relaxed);
                drag_flag.store(false, Ordering::Relaxed);
                return;
            }
            let min_x = mpos_x;
            let max_x = mpos_x + (mon_w - win_w).max(0);
            let mut last_ratio = load_ratio(&ratio_atom);
            let mut last_x = start_win_x;

            loop {
                let lbtn_down = unsafe { GetAsyncKeyState(VK_LBUTTON.0 as i32) } < 0;
                if !lbtn_down {
                    break;
                }
                let mut cur_pt = POINT::default();
                if unsafe { GetCursorPos(&mut cur_pt) }.is_ok() {
                    let dx = cur_pt.x - start_pt.x;
                    let next_x = (start_win_x + dx).clamp(min_x, max_x);
                    if next_x != last_x {
                        last_x = next_x;
                        let span = (max_x - min_x).max(1) as f64;
                        last_ratio = ((next_x - min_x) as f64 / span).clamp(0.0, 1.0);
                        ratio_atom.store(last_ratio.to_bits(), Ordering::Relaxed);
                        unsafe {
                            let _ = SetWindowPos(
                                hwnd,
                                HWND_TOPMOST,
                                next_x,
                                mpos_y,
                                0,
                                0,
                                SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
                            );
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(8));
            }

            let _ = app_handle.emit("notch:position-changed", last_ratio);
            lock_flag.store(false, Ordering::Relaxed);
            drag_flag.store(false, Ordering::Relaxed);
        });
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = (app, state);
        Err("Windows only".into())
    }
}

#[tauri::command]
fn set_interaction_lock(locked: bool, state: State<'_, AppState>) {
    state.interaction_lock.store(locked, Ordering::Relaxed);
}

#[tauri::command]
fn set_hover_delay(ms: u64, state: State<'_, AppState>) {
    state
        .hover_delay_ms
        .store(ms.clamp(250, 30000), Ordering::Relaxed);
}

#[tauri::command]
fn open_external_url(url: String, app: AppHandle) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("Only http/https URLs are allowed".into());
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

#[cfg(windows)]
fn force_foreground_window(win: &tauri::WebviewWindow) {
    if let Ok(raw_hwnd) = win.hwnd() {
        let hwnd = HWND(raw_hwnd.0);
        unsafe {
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindow(hwnd, SW_RESTORE);
            } else {
                let _ = ShowWindow(hwnd, SW_SHOW);
            }
            let _ = SetWindowPos(
                hwnd,
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = BringWindowToTop(hwnd);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(windows)]
fn release_topmost_later(win: tauri::WebviewWindow, delay_ms: u64) {
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(delay_ms));
        if let Err(e) = win.set_always_on_top(false) {
            log_error(
                "show_or_create_settings",
                &format!("deferred set_always_on_top(false) failed: {e}"),
            );
        }
        if let Ok(raw_hwnd) = win.hwnd() {
            let hwnd = HWND(raw_hwnd.0);
            unsafe {
                let _ = SetWindowPos(
                    hwnd,
                    HWND_NOTOPMOST,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
                );
            }
        }
    });
}

fn show_or_create_settings(app: &AppHandle) -> Result<(), String> {
    if let Some(win) = app.get_webview_window("settings") {
        log_info("show_or_create_settings", "re-showing existing settings window");
        if let Err(e) = win.unminimize() {
            log_error("show_or_create_settings", &format!("unminimize failed: {e}"));
        }
        if let Err(e) = win.center() {
            log_error("show_or_create_settings", &format!("center failed: {e}"));
        }
        if let Err(e) = win.set_skip_taskbar(false) {
            log_error("show_or_create_settings", &format!("set_skip_taskbar(false) failed: {e}"));
        }
        if let Err(e) = win.set_always_on_top(true) {
            log_error("show_or_create_settings", &format!("set_always_on_top(true) failed: {e}"));
        }
        if let Err(e) = win.show() {
            let msg = format!("show failed: {e}");
            log_error("show_or_create_settings", &msg);
            return Err(msg);
        }
        if let Err(e) = win.set_focus() {
            log_error("show_or_create_settings", &format!("set_focus failed: {e}"));
        }
        #[cfg(windows)]
        {
            force_foreground_window(&win);
            release_topmost_later(win.clone(), 300);
        }
        #[cfg(not(windows))]
        {
            let win_clone = win.clone();
            std::thread::spawn(move || {
                std::thread::sleep(std::time::Duration::from_millis(250));
                let _ = win_clone.set_always_on_top(false);
            });
        }
        log_info(
            "show_or_create_settings",
            &format!("settings re-shown visible={:?}", win.is_visible()),
        );
        return Ok(());
    }

    log_info("show_or_create_settings", "creating new settings window");
    let win = tauri::WebviewWindowBuilder::new(
        app,
        "settings",
        tauri::WebviewUrl::App("settings.html".into()),
    )
    .title("NotchIsland Control Center")
    .inner_size(940.0, 640.0)
    .min_inner_size(760.0, 520.0)
    .center()
    .resizable(true)
    .skip_taskbar(false)
    .visible(true)
    .focused(true)
    .always_on_top(true)
    .build()
    .map_err(|e| {
        let msg = format!("build settings window failed: {e}");
        log_error("show_or_create_settings", &msg);
        msg
    })?;

    let sw = win.clone();
    win.on_window_event(move |event| {
        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
            api.prevent_close();
            log_info("settings_window", "CloseRequested -> hiding window");
            let _ = sw.hide();
        }
    });

    if let Err(e) = win.show() {
        log_error("show_or_create_settings", &format!("initial show failed: {e}"));
    }
    if let Err(e) = win.set_focus() {
        log_error("show_or_create_settings", &format!("initial set_focus failed: {e}"));
    }
    #[cfg(windows)]
    {
        force_foreground_window(&win);
        release_topmost_later(win.clone(), 350);
    }
    #[cfg(not(windows))]
    {
        let win_clone = win.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let _ = win_clone.set_always_on_top(false);
        });
    }
    log_info(
        "show_or_create_settings",
        &format!(
            "settings created visible={:?} hwnd={:?}",
            win.is_visible(),
            win.hwnd().map(|h| h.0 as usize)
        ),
    );
    Ok(())
}

#[tauri::command]
async fn open_settings_window(app: AppHandle) -> Result<(), String> {
    log_info("open_settings_window", "command invoked from UI");
    show_or_create_settings(&app)
}

#[tauri::command]
fn broadcast_config(config: String, app: AppHandle) -> Result<(), String> {
    let _ = app.emit("notch:config-updated", config);
    Ok(())
}

#[tauri::command]
fn hide_to_tray(app: AppHandle) -> Result<(), String> {
    if let Some(w) = app.get_webview_window("main") {
        w.hide().map_err(|e| e.to_string())?;
    }
    Ok(())
}

// ---------- 7. TWO-WAY LAN PHONE <-> LAPTOP FILE DROP ----------
#[tauri::command]
fn get_lan_info(state: State<'_, AppState>) -> Result<LanInfoDto, String> {
    let lan = state.lan.lock().map_err(|e| e.to_string())?;
    Ok(make_lan_info(&lan))
}

#[tauri::command]
fn set_pair_ip(ip: String, state: State<'_, AppState>) -> Result<LanInfoDto, String> {
    let mut lan = state.lan.lock().map_err(|e| e.to_string())?;
    lan.selected_ip = ip;
    Ok(make_lan_info(&lan))
}

#[tauri::command]
fn regenerate_pair_token(
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<LanInfoDto, String> {
    let mut lan = state.lan.lock().map_err(|e| e.to_string())?;
    lan.token = new_pair_token();
    lan.last_phone_seen = 0;
    let info = make_lan_info(&lan);
    let _ = app.emit("phone:status", info.phone.clone());
    Ok(info)
}

#[tauri::command]
fn get_shared_files(state: State<'_, AppState>) -> Result<Vec<SharedFileDto>, String> {
    let lan = state.lan.lock().map_err(|e| e.to_string())?;
    let info = make_lan_info(&lan);
    Ok(lan
        .files
        .iter()
        .map(|e| dto_from_entry(e, &info.selected_ip, lan.port, &lan.token))
        .collect())
}

#[tauri::command]
fn share_file_over_lan(
    path: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<SharedFileDto, String> {
    let pb = PathBuf::from(&path);
    if !pb.is_file() {
        return Err("File not found".into());
    }
    let name = pb
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file")
        .to_string();
    let size_bytes = fs::metadata(&pb).map(|m| m.len()).unwrap_or(0);
    let entry = SharedFileEntry {
        id: uuid::Uuid::new_v4().simple().to_string()[..10].to_string(),
        name,
        size_bytes,
        path: pb,
        source: "laptop".into(),
        timestamp: now_secs(),
    };
    let (dto, all_dtos) = {
        let mut lan = state.lan.lock().map_err(|e| e.to_string())?;
        lan.files.insert(0, entry.clone());
        let info = make_lan_info(&lan);
        let dto = dto_from_entry(&entry, &info.selected_ip, lan.port, &lan.token);
        let all = lan
            .files
            .iter()
            .map(|e| dto_from_entry(e, &info.selected_ip, lan.port, &lan.token))
            .collect::<Vec<_>>();
        (dto, all)
    };
    let _ = app.emit("phone:files-changed", all_dtos);
    Ok(dto)
}

#[tauri::command]
fn remove_shared_file(
    id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let all_dtos = {
        let mut lan = state.lan.lock().map_err(|e| e.to_string())?;
        lan.files.retain(|e| e.id != id);
        let info = make_lan_info(&lan);
        lan.files
            .iter()
            .map(|e| dto_from_entry(e, &info.selected_ip, lan.port, &lan.token))
            .collect::<Vec<_>>()
    };
    let _ = app.emit("phone:files-changed", all_dtos);
    Ok(())
}

#[tauri::command]
fn open_shared_file(id: String, state: State<'_, AppState>) -> Result<(), String> {
    let path = {
        let lan = state.lan.lock().map_err(|e| e.to_string())?;
        lan.files
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.path.clone())
            .ok_or_else(|| "File not found in shelf".to_string())?
    };
    #[cfg(windows)]
    {
        if !path.exists() {
            return Err("File not found on disk".into());
        }
        // Use the `open` crate (ShellExecuteW) so images/PDFs/videos/etc. reliably open in their default app
        open::that(&path).map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("Windows only".into())
    }
}

#[tauri::command]
fn reveal_shared_file(id: String, state: State<'_, AppState>) -> Result<(), String> {
    let path = {
        let lan = state.lan.lock().map_err(|e| e.to_string())?;
        lan.files
            .iter()
            .find(|e| e.id == id)
            .map(|e| e.path.clone())
            .ok_or_else(|| "File not found in shelf".to_string())?
    };
    #[cfg(windows)]
    {
        if !path.exists() {
            return Err("File not found on disk".into());
        }
        use std::os::windows::process::CommandExt;
        let arg = format!("/select,\"{}\"", path.to_string_lossy().replace('"', ""));
        std::process::Command::new("explorer.exe")
            .raw_arg(arg)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        Err("Windows only".into())
    }
}

#[tauri::command]
fn open_downloads_folder(state: State<'_, AppState>) -> Result<(), String> {
    let dir = {
        let lan = state.lan.lock().map_err(|e| e.to_string())?;
        lan.downloads_dir.clone()
    };
    let _ = fs::create_dir_all(&dir);
    #[cfg(windows)]
    {
        std::process::Command::new("explorer.exe")
            .arg(&dir)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = dir;
        Err("Windows only".into())
    }
}

fn cors_headers() -> Vec<tiny_http::Header> {
    let mut hs = Vec::new();
    for (k, v) in [
        ("Access-Control-Allow-Origin", "*"),
        ("Access-Control-Allow-Methods", "GET, POST, OPTIONS"),
        ("Access-Control-Allow-Headers", "Content-Type"),
    ] {
        if let Ok(h) = tiny_http::Header::from_bytes(k.as_bytes(), v.as_bytes()) {
            hs.push(h);
        }
    }
    hs
}

fn respond_json(request: tiny_http::Request, status: u16, body: String) {
    let mut resp = tiny_http::Response::from_string(body).with_status_code(status);
    if let Ok(h) = tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..]) {
        resp = resp.with_header(h);
    }
    for h in cors_headers() {
        resp = resp.with_header(h);
    }
    let _ = request.respond(resp);
}

const PHONE_PORTAL_HTML: &str = r##"<!DOCTYPE html>
<html lang="en">
<head>
<meta charset="UTF-8" />
<meta name="viewport" content="width=device-width, initial-scale=1.0, maximum-scale=1.0" />
<title>NotchIsland Drop</title>
<style>
  :root {
    --bg: #0b0d12; --card: #151821; --border: rgba(255,255,255,0.09);
    --text: #f5f7fc; --muted: #8f98ad; --accent: #3b82f6; --green: #22c55e; --red: #ef4444;
  }
  * { box-sizing: border-box; margin: 0; padding: 0; }
  body {
    background: radial-gradient(circle at 50% 0%, #172033, var(--bg) 60%);
    color: var(--text); font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
    min-height: 100vh; padding: 18px 14px 40px; max-width: 520px; margin: 0 auto;
  }
  .hdr {
    display: flex; align-items: center; justify-content: space-between;
    background: rgba(21,24,33,0.92); border: 1px solid var(--border);
    border-radius: 18px; padding: 13px 16px; margin-bottom: 14px;
  }
  .brand { font-weight: 700; font-size: 16px; letter-spacing: -0.2px; }
  .pill { display: inline-flex; align-items: center; gap: 6px; font-size: 12px; color: #bbf7d0; background: rgba(34,197,94,0.14); padding: 4px 10px; border-radius: 99px; }
  .dot { width: 7px; height: 7px; border-radius: 50%; background: var(--green); box-shadow: 0 0 8px var(--green); }
  .card { background: var(--card); border: 1px solid var(--border); border-radius: 18px; padding: 16px; margin-bottom: 14px; }
  .card-title { font-size: 13px; font-weight: 600; color: var(--muted); margin-bottom: 10px; text-transform: uppercase; letter-spacing: 0.4px; }
  .drop-btn {
    width: 100%; padding: 26px 14px; border-radius: 14px;
    border: 2px dashed rgba(59,130,246,0.5); background: rgba(59,130,246,0.08);
    color: #dbeafe; font-size: 15px; font-weight: 600; cursor: pointer; text-align: center;
  }
  .drop-btn small { display: block; font-size: 12px; font-weight: 400; color: var(--muted); margin-top: 6px; }
  .prog-wrap { margin-top: 12px; display: none; }
  .prog-bg { height: 8px; background: rgba(255,255,255,0.08); border-radius: 99px; overflow: hidden; }
  .prog-fill { height: 100%; width: 0%; background: var(--accent); transition: width 0.1s linear; }
  .prog-txt { font-size: 12px; color: var(--muted); margin-top: 6px; text-align: center; }
  .item {
    display: flex; align-items: center; justify-content: space-between; gap: 10px;
    background: rgba(255,255,255,0.04); border: 1px solid var(--border);
    border-radius: 12px; padding: 11px 12px; margin-top: 8px;
  }
  .meta { min-width: 0; flex: 1; }
  .name { font-size: 14px; font-weight: 600; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .sub { font-size: 11px; color: var(--muted); margin-top: 2px; }
  .tag { display: inline-block; padding: 1px 6px; border-radius: 6px; font-size: 10px; margin-left: 5px; background: rgba(59,130,246,0.2); color: #93c5fd; }
  .tag.ph { background: rgba(34,197,94,0.18); color: #86efac; }
  .dl {
    background: var(--accent); color: #fff; text-decoration: none;
    padding: 8px 13px; border-radius: 10px; font-size: 12px; font-weight: 600; flex-shrink: 0;
  }
  .empty { text-align: center; color: var(--muted); font-size: 13px; padding: 18px 8px; }
  .toast {
    position: fixed; left: 50%; bottom: 20px; transform: translateX(-50%);
    background: #1f2937; border: 1px solid var(--border); color: #fff;
    padding: 10px 16px; border-radius: 99px; font-size: 13px; display: none;
    box-shadow: 0 10px 30px rgba(0,0,0,0.5);
  }
</style>
</head>
<body>
  <div class="hdr">
    <div class="brand">NotchIsland Drop</div>
    <div class="pill"><span class="dot"></span>Connected</div>
  </div>

  <div class="card">
    <div class="card-title">Send to Laptop</div>
    <button class="drop-btn" id="pickBtn">
      + Tap to Send Files
      <small>Photos, videos, PDFs, APKs — up to 20 GB each</small>
    </button>
    <input type="file" id="fileInput" multiple hidden />
    <div class="prog-wrap" id="progWrap">
      <div class="prog-bg"><div class="prog-fill" id="progFill"></div></div>
      <div class="prog-txt" id="progTxt">Uploading...</div>
    </div>
  </div>

  <div class="card">
    <div class="card-title">Shared Shelf (Laptop &amp; Phone)</div>
    <div id="filesList"><div class="empty">Loading files...</div></div>
  </div>

  <div class="toast" id="toast"></div>

<script>
  const params = new URLSearchParams(location.search);
  const token = params.get('t') || '';
  const toastEl = document.getElementById('toast');
  const showToast = (msg) => {
    toastEl.textContent = msg;
    toastEl.style.display = 'block';
    clearTimeout(showToast._t);
    showToast._t = setTimeout(() => { toastEl.style.display = 'none'; }, 2400);
  };
  const fmtSize = (b) => {
    if (b >= 1024 * 1024) return (b / (1024 * 1024)).toFixed(2) + ' MB';
    return (b / 1024).toFixed(1) + ' KB';
  };
  const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({'&':'&amp;','<':'&lt;','>':'&gt;','"':'&quot;',"'":'&#39;'}[c]));

  async function refresh() {
    try {
      const res = await fetch('/api/list?t=' + encodeURIComponent(token));
      if (!res.ok) throw new Error('Pair code expired — re-scan QR');
      const items = await res.json();
      const box = document.getElementById('filesList');
      if (!items.length) {
        box.innerHTML = '<div class="empty">Drop files on your laptop notch or tap above to send from phone.</div>';
        return;
      }
      box.innerHTML = items.map(f => `
        <div class="item">
          <div class="meta">
            <div class="name">${esc(f.name)}</div>
            <div class="sub">${fmtSize(f.size_bytes)} <span class="tag ${f.source==='phone'?'ph':''}">${f.source==='phone'?'Phone':'Laptop'}</span></div>
          </div>
          <a class="dl" href="/api/file/${encodeURIComponent(f.id)}?t=${encodeURIComponent(token)}" download>Save</a>
        </div>
      `).join('');
    } catch (e) {
      document.getElementById('filesList').innerHTML = `<div class="empty">${esc(e.message)}</div>`;
    }
  }

  document.getElementById('pickBtn').onclick = () => document.getElementById('fileInput').click();
  document.getElementById('fileInput').onchange = async (e) => {
    const files = Array.from(e.target.files || []);
    if (!files.length) return;
    const progWrap = document.getElementById('progWrap');
    const progFill = document.getElementById('progFill');
    const progTxt = document.getElementById('progTxt');
    progWrap.style.display = 'block';

    for (let i = 0; i < files.length; i++) {
      const file = files[i];
      await new Promise((resolve) => {
        const xhr = new XMLHttpRequest();
        const url = `/api/upload?t=${encodeURIComponent(token)}&source=phone&name=${encodeURIComponent(file.name)}`;
        xhr.open('POST', url, true);
        xhr.upload.onprogress = (ev) => {
          if (ev.lengthComputable) {
            const pct = Math.round((ev.loaded / ev.total) * 100);
            progFill.style.width = pct + '%';
            progTxt.textContent = `Sending ${i + 1}/${files.length}: ${file.name} (${pct}%)`;
          }
        };
        xhr.onload = () => {
          if (xhr.status === 200) {
            showToast(`Sent: ${file.name}`);
          } else {
            showToast(`Failed: ${file.name}`);
          }
          resolve();
        };
        xhr.onerror = () => { showToast('Upload error'); resolve(); };
        xhr.send(file);
      });
    }
    e.target.value = '';
    setTimeout(() => { progWrap.style.display = 'none'; progFill.style.width = '0%'; }, 900);
    refresh();
  };

  refresh();
  setInterval(refresh, 2000);
</script>
</body>
</html>
"##;

fn handle_http_request(
    mut request: tiny_http::Request,
    lan_arc: Arc<Mutex<LanState>>,
    app: AppHandle,
) {
    if request.method() == &tiny_http::Method::Options {
        let mut resp = tiny_http::Response::empty(204);
        for h in cors_headers() {
            resp = resp.with_header(h);
        }
        let _ = request.respond(resp);
        return;
    }

    let full_url = request.url().to_string();
    let (path, qs) = match full_url.split_once('?') {
        Some((p, q)) => (p, q),
        None => (full_url.as_str(), ""),
    };
    let q = parse_query(qs);
    let supplied_token = q.get("t").map(|s| s.as_str()).unwrap_or("");
    let ua = request
        .headers()
        .iter()
        .find(|h| h.field.as_str().to_string().eq_ignore_ascii_case("user-agent"))
        .map(|h| h.value.as_str().to_string())
        .unwrap_or_default();

    let (valid_token, port, token_str, selected_ip, downloads) = {
        let lan = match lan_arc.lock() {
            Ok(g) => g,
            Err(_) => {
                respond_json(request, 500, r#"{"error":"state error"}"#.into());
                return;
            }
        };
        let info = make_lan_info(&lan);
        (
            supplied_token == lan.token,
            lan.port,
            lan.token.clone(),
            info.selected_ip,
            lan.downloads_dir.clone(),
        )
    };

    if path == "/" {
        if !valid_token {
            let _ = request.respond(
                tiny_http::Response::from_string(
                    "Invalid or expired pairing code. Re-scan the QR code on your laptop NotchIsland."
                )
                .with_status_code(403),
            );
            return;
        }
        if let Ok(mut lan) = lan_arc.lock() {
            lan.last_phone_seen = now_secs();
            lan.last_phone_label = detect_device_label(&ua);
            let _ = app.emit("phone:status", phone_status_from_lan(&lan));
        }
        let mut resp = tiny_http::Response::from_string(PHONE_PORTAL_HTML);
        if let Ok(h) = tiny_http::Header::from_bytes(&b"Content-Type"[..], &b"text/html; charset=utf-8"[..]) {
            resp = resp.with_header(h);
        }
        let _ = request.respond(resp);
        return;
    }

    if path == "/api/list" {
        if !valid_token {
            respond_json(request, 403, r#"{"error":"unauthorized"}"#.into());
            return;
        }
        let role = q.get("role").map(|s| s.as_str()).unwrap_or("phone");
        let list = if let Ok(mut lan) = lan_arc.lock() {
            if role != "laptop" {
                lan.last_phone_seen = now_secs();
                lan.last_phone_label = detect_device_label(&ua);
                let _ = app.emit("phone:status", phone_status_from_lan(&lan));
            }
            lan.files
                .iter()
                .map(|e| dto_from_entry(e, &selected_ip, port, &token_str))
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        let body = serde_json::to_string(&list).unwrap_or_else(|_| "[]".into());
        respond_json(request, 200, body);
        return;
    }

    if path == "/api/upload" && request.method() == &tiny_http::Method::Post {
        if !valid_token {
            respond_json(request, 403, r#"{"error":"unauthorized"}"#.into());
            return;
        }
        let raw_name = q.get("name").map(|s| s.as_str()).unwrap_or("upload.bin");
        let source = if q.get("source").map(|s| s.as_str()) == Some("laptop") {
            "laptop"
        } else {
            "phone"
        };
        let clean_name = sanitize_filename(raw_name);
        let _ = fs::create_dir_all(&downloads);
        let (final_name, dest_path) = unique_dest_path(&downloads, &clean_name);

        let file = match File::create(&dest_path) {
            Ok(f) => f,
            Err(e) => {
                respond_json(
                    request,
                    500,
                    format!(r#"{{"error":{}}}"#, json_escape(&e.to_string())),
                );
                return;
            }
        };
        let mut writer = BufWriter::with_capacity(1024 * 1024, file);
        let copied = {
            let mut limited = request.as_reader().take(MAX_UPLOAD_BYTES + 1);
            std::io::copy(&mut limited, &mut writer)
        };
        drop(writer);
        let bytes_written = match copied {
            Ok(n) if n <= MAX_UPLOAD_BYTES => n,
            Ok(_) => {
                let _ = fs::remove_file(&dest_path);
                respond_json(request, 413, r#"{"error":"file exceeds 20 GB limit"}"#.into());
                return;
            }
            Err(e) => {
                let _ = fs::remove_file(&dest_path);
                respond_json(
                    request,
                    500,
                    format!(r#"{{"error":{}}}"#, json_escape(&e.to_string())),
                );
                return;
            }
        };

        let entry = SharedFileEntry {
            id: uuid::Uuid::new_v4().simple().to_string()[..10].to_string(),
            name: final_name,
            size_bytes: bytes_written,
            path: dest_path,
            source: source.into(),
            timestamp: now_secs(),
        };
        let (dto, all_dtos, status_opt) = {
            let mut lan = match lan_arc.lock() {
                Ok(g) => g,
                Err(_) => {
                    respond_json(request, 500, r#"{"error":"state error"}"#.into());
                    return;
                }
            };
            lan.files.insert(0, entry.clone());
            let mut st = None;
            if source == "phone" {
                lan.last_phone_seen = now_secs();
                lan.last_phone_label = detect_device_label(&ua);
                st = Some(phone_status_from_lan(&lan));
            }
            let info = make_lan_info(&lan);
            let dto = dto_from_entry(&entry, &info.selected_ip, lan.port, &lan.token);
            let all = lan
                .files
                .iter()
                .map(|e| dto_from_entry(e, &info.selected_ip, lan.port, &lan.token))
                .collect::<Vec<_>>();
            (dto, all, st)
        };
        if let Some(st) = status_opt {
            let _ = app.emit("phone:status", st);
        }
        let _ = app.emit("phone:files-changed", all_dtos);
        if source == "phone" {
            let _ = app.emit("phone:file-received", dto.clone());
        }
        let body = format!(
            r#"{{"ok":true,"item":{}}}"#,
            serde_json::to_string(&dto).unwrap_or_else(|_| "null".into())
        );
        respond_json(request, 200, body);
        return;
    }

    if let Some(id) = path.strip_prefix("/api/file/") {
        if !valid_token {
            respond_json(request, 403, r#"{"error":"unauthorized"}"#.into());
            return;
        }
        let entry_opt = lan_arc
            .lock()
            .ok()
            .and_then(|lan| lan.files.iter().find(|e| e.id == id).cloned());
        if let Some(entry) = entry_opt {
            if let Ok(file) = File::open(&entry.path) {
                let safe_disp: String = entry
                    .name
                    .chars()
                    .filter(|c| *c != '"' && *c != '\r' && *c != '\n')
                    .collect();
                let mut resp = tiny_http::Response::from_file(file);
                if let Ok(h) = tiny_http::Header::from_bytes(
                    &b"Content-Disposition"[..],
                    format!("attachment; filename=\"{}\"", safe_disp).as_bytes(),
                ) {
                    resp = resp.with_header(h);
                }
                if let Ok(h) = tiny_http::Header::from_bytes(
                    &b"Content-Type"[..],
                    &b"application/octet-stream"[..],
                ) {
                    resp = resp.with_header(h);
                }
                let _ = request.respond(resp);
                return;
            }
        }
        respond_json(request, 404, r#"{"error":"file not found"}"#.into());
        return;
    }

    respond_json(request, 404, r#"{"error":"not found"}"#.into());
}

fn bind_lan_server() -> Option<(tiny_http::Server, u16)> {
    for port in 8787u16..=8796u16 {
        if let Ok(server) = tiny_http::Server::http(format!("0.0.0.0:{}", port)) {
            return Some((server, port));
        }
    }
    None
}

fn spawn_lan_server(server: tiny_http::Server, lan_arc: Arc<Mutex<LanState>>, app: AppHandle) {
    std::thread::spawn(move || {
        for request in server.incoming_requests() {
            let lan_c = lan_arc.clone();
            let app_c = app.clone();
            std::thread::spawn(move || {
                handle_http_request(request, lan_c, app_c);
            });
        }
    });
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let interfaces = list_lan_interfaces();
    let default_ip = interfaces
        .first()
        .map(|i| i.ip.clone())
        .unwrap_or_else(|| "127.0.0.1".into());
    let bound = bind_lan_server();
    let lan_port = bound.as_ref().map(|(_, p)| *p).unwrap_or(8787);

    let lan_state = Arc::new(Mutex::new(LanState {
        files: Vec::new(),
        token: new_pair_token(),
        selected_ip: default_ip,
        port: lan_port,
        downloads_dir: downloads_dir(),
        last_phone_seen: 0,
        last_phone_label: String::new(),
    }));
    let lan_for_server = lan_state.clone();

    let pill_rect = Arc::new(Mutex::new((150.0, 5.0, 390.0, 34.0)));
    let pill_rect_watcher = pill_rect.clone();
    let viewport_size = Arc::new(Mutex::new((540.0, 510.0)));
    let viewport_size_watcher = viewport_size.clone();
    let notch_x_ratio = Arc::new(AtomicU64::new(0.5f64.to_bits()));
    let notch_x_ratio_watcher = notch_x_ratio.clone();
    let is_dragging_x = Arc::new(AtomicBool::new(false));
    let is_dragging_x_watcher = is_dragging_x.clone();
    let interaction_lock = Arc::new(AtomicBool::new(false));
    let lock_watcher = interaction_lock.clone();
    let hover_delay_ms = Arc::new(AtomicU64::new(750));
    let delay_watcher = hover_delay_ms.clone();
    let is_expanded_hint = Arc::new(AtomicBool::new(false));
    let expanded_hint_watcher = is_expanded_hint.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.show();
                let _ = win.unminimize();
                let _ = win.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .manage(AppState {
            sys: Arc::new(Mutex::new(sysinfo::System::new())),
            media_cache: Arc::new(Mutex::new(MediaCache {
                key: String::new(),
                thumbnail_b64: None,
                thumb_hash: 0,
                prev_thumb_hash: 0,
                key_changed_at: None,
            })),
            lan: lan_state,
            pill_rect,
            viewport_size,
            notch_x_ratio,
            is_dragging_x,
            interaction_lock,
            hover_delay_ms,
            is_expanded_hint,
        })
        .setup(move |app| {
            log_info(
                "setup",
                &format!(
                    "NotchIsland started pid={} exe={:?} args={:?}",
                    std::process::id(),
                    std::env::current_exe().ok(),
                    std::env::args().collect::<Vec<_>>()
                ),
            );
            if let Some((server, _)) = bound {
                spawn_lan_server(server, lan_for_server, app.handle().clone());
            }

            if let Some(win) = app.get_webview_window("main") {
                if let Ok(Some(monitor)) = win.primary_monitor() {
                    let size = monitor.size();
                    let mpos = monitor.position();
                    let win_w = win.outer_size().map(|s| s.width as i32).unwrap_or(540);
                    let x = mpos.x + ((size.width as i32) - win_w) / 2;
                    let _ = win.set_position(PhysicalPosition::new(x, mpos.y));
                }

                // OS-level cursor watcher with generous hit-box, top-bezel capture,
                // interaction lock (drag/input), and smooth collapse grace timer!
                #[cfg(windows)]
                {
                    let win_clone = win.clone();
                    std::thread::spawn(move || {
                        let mut ignoring = false;
                        let mut ui_open = false;
                        let mut left_at: Option<std::time::Instant> = None;
                        let mut cached_scale = win_clone.scale_factor().unwrap_or(1.0);
                        let mut cached_pos = win_clone
                            .outer_position()
                            .unwrap_or(PhysicalPosition::new(0, 0));
                        let mut cached_size = win_clone
                            .outer_size()
                            .unwrap_or(tauri::PhysicalSize::new(540, 510));
                        let mut tick: u32 = 0;

                        loop {
                            std::thread::sleep(std::time::Duration::from_millis(20));
                            if !win_clone.is_visible().unwrap_or(true) {
                                continue;
                            }
                            tick = tick.wrapping_add(1);
                            if tick % 10 == 0 {
                                cached_scale = win_clone.scale_factor().unwrap_or(cached_scale);
                                cached_pos = win_clone.outer_position().unwrap_or(cached_pos);
                                cached_size = win_clone.outer_size().unwrap_or(cached_size);
                            }
                            if tick % 100 == 0 && !is_dragging_x_watcher.load(Ordering::Relaxed) {
                                if let Ok(Some(monitor)) = win_clone.primary_monitor() {
                                    let msize = monitor.size();
                                    let mpos = monitor.position();
                                    let ratio = load_ratio(&notch_x_ratio_watcher);
                                    let expected_x = compute_notch_x(
                                        mpos.x,
                                        msize.width as i32,
                                        cached_size.width as i32,
                                        ratio,
                                    );
                                    if (cached_pos.x - expected_x).abs() > 4
                                        || (cached_pos.y - mpos.y).abs() > 4
                                    {
                                        let _ = win_clone.set_position(PhysicalPosition::new(
                                            expected_x, mpos.y,
                                        ));
                                        cached_pos = PhysicalPosition::new(expected_x, mpos.y);
                                    }
                                }
                            }

                            let mut pt = POINT::default();
                            if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                                let (l, t, r, b) = pill_rect_watcher
                                    .lock()
                                    .map(|g| *g)
                                    .unwrap_or((150.0, 5.0, 390.0, 34.0));
                                let (vp_w, vp_h) = viewport_size_watcher
                                    .lock()
                                    .map(|g| *g)
                                    .unwrap_or((0.0, 0.0));
                                // Derive the true CSS-to-physical ratio from actual window size vs innerWidth/innerHeight.
                                // This prevents WebView2 zoom / Windows text scaling (e.g. 400x378 inside 540x510)
                                // from cutting off right-edge buttons like Settings/Pin/Hide.
                                let eff_scale_x = if vp_w > 50.0 {
                                    cached_size.width as f64 / vp_w
                                } else {
                                    cached_scale
                                };
                                let eff_scale_y = if vp_h > 50.0 {
                                    cached_size.height as f64 / vp_h
                                } else {
                                    cached_scale
                                };

                                let expanded_now = expanded_hint_watcher.load(Ordering::Relaxed);
                                let locked = lock_watcher.load(Ordering::Relaxed);
                                let delay_ms = delay_watcher.load(Ordering::Relaxed);

                                // Flush top-edge trigger so flicking cursor to y=0 always catches
                                // (also keeps a reliable peek strip target when idle-hidden upward!)
                                let min_y_logical = if t <= 22.0 { 0.0 } else { t - 8.0 };
                                let pad_x = if expanded_now { 18.0 } else { 10.0 };
                                let pad_b = if expanded_now { 24.0 } else { 10.0 };

                                // When expanded, cover the full physical window width so right-edge buttons
                                // (#openSettingsBtn, #pinBtn, #hideBtn, #nextBtn) can NEVER become click-through.
                                let (min_x_phys, max_x_phys, min_y_phys, max_y_phys) = if expanded_now {
                                    let min_h_phys = (b.max(185.0) + pad_b) * eff_scale_y;
                                    (
                                        cached_pos.x as f64,
                                        cached_pos.x as f64 + cached_size.width as f64,
                                        cached_pos.y as f64,
                                        cached_pos.y as f64 + min_h_phys.min(cached_size.height as f64),
                                    )
                                } else {
                                    let safe_b = b.max(10.0);
                                    (
                                        cached_pos.x as f64 + (l - pad_x).max(0.0) * eff_scale_x,
                                        cached_pos.x as f64 + ((r + pad_x) * eff_scale_x).min(cached_size.width as f64),
                                        cached_pos.y as f64 + min_y_logical * eff_scale_y,
                                        cached_pos.y as f64 + ((safe_b + pad_b) * eff_scale_y).min(cached_size.height as f64),
                                    )
                                };

                                let inside = (pt.x as f64) >= min_x_phys
                                    && (pt.x as f64) <= max_x_phys
                                    && (pt.y as f64) >= min_y_phys
                                    && (pt.y as f64) <= max_y_phys;

                                // While dragging a slider / interacting, keep pointer events alive
                                let should_ignore = !(inside || locked);
                                if should_ignore != ignoring {
                                    ignoring = should_ignore;
                                    let _ = win_clone.set_ignore_cursor_events(should_ignore);
                                    if expanded_now {
                                        log_info(
                                            "cursor_watch",
                                            &format!(
                                                "ignore={} pt=({},{}) box=({:.0},{:.0},{:.0},{:.0}) rect=({:.1},{:.1},{:.1},{:.1}) scale={:.2}",
                                                should_ignore,
                                                pt.x,
                                                pt.y,
                                                min_x_phys,
                                                min_y_phys,
                                                max_x_phys,
                                                max_y_phys,
                                                l, t, r, b,
                                                cached_scale
                                            ),
                                        );
                                    }
                                }

                                if inside || locked {
                                    left_at = None;
                                    if !ui_open {
                                        ui_open = true;
                                        let _ = win_clone.emit("notch:hover", true);
                                    }
                                } else if ui_open {
                                    let started = *left_at.get_or_insert_with(std::time::Instant::now);
                                    if started.elapsed().as_millis() as u64 >= delay_ms {
                                        ui_open = false;
                                        left_at = None;
                                        let _ = win_clone.emit("notch:hover", false);
                                    }
                                }
                            }
                        }
                    });
                }
            }

            let settings_i =
                MenuItem::with_id(app, "settings", "Open Control Center", true, None::<&str>)?;
            let toggle_i =
                MenuItem::with_id(app, "toggle", "Show / Hide Notch", true, None::<&str>)?;
            let quit_i = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&settings_i, &toggle_i, &quit_i])?;
            let mut tray_builder = TrayIconBuilder::new().menu(&menu);
            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _tray = tray_builder
                .on_menu_event(|app, event| match event.id.as_ref() {
                    "settings" => {
                        log_info("tray", "Open Control Center clicked");
                        let handle = app.clone();
                        std::thread::spawn(move || {
                            let _ = show_or_create_settings(&handle);
                        });
                    }
                    "toggle" => {
                        if let Some(w) = app.get_webview_window("main") {
                            if w.is_visible().unwrap_or(false) {
                                let _ = w.hide();
                            } else {
                                let _ = w.show();
                            }
                        }
                    }
                    "quit" => app.exit(0),
                    _ => {}
                })
                .build(app)?;

            if std::env::args().any(|a| a == "--open-settings") {
                let handle = app.handle().clone();
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_millis(700));
                    let _ = show_or_create_settings(&handle);
                });
            }

            if let Some(settings_win) = app.get_webview_window("settings") {
                let sw = settings_win.clone();
                settings_win.on_window_event(move |event| {
                    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        let _ = sw.hide();
                    }
                });
            }

            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            client_log,
            get_media_info,
            media_control,
            seek_media,
            open_media_app,
            get_startup_enabled,
            set_startup_enabled,
            get_system_stats,
            get_audio_state,
            set_master_volume,
            toggle_mic_mute,
            list_bluetooth_devices,
            toggle_bluetooth_radio,
            set_clipboard_text,
            get_clipboard_text,
            update_pill_rect,
            set_notch_x_ratio,
            start_notch_drag,
            set_interaction_lock,
            set_hover_delay,
            open_external_url,
            hide_to_tray,
            open_settings_window,
            broadcast_config,
            get_lan_info,
            set_pair_ip,
            regenerate_pair_token,
            get_shared_files,
            share_file_over_lan,
            remove_shared_file,
            open_shared_file,
            reveal_shared_file,
            open_downloads_folder,
        ])
        .run(tauri::generate_context!())
        .expect("error running NotchIsland");
}
