//! 应用登记簿：进程名 → 显示名、发行者与图标（DESIGN §16）。
//!
//! 只在本机保存（`apps-local.json` + `icons/` 缓存），不同步：图标与安装路径换台机器就没意义，
//! 而且会是很大一块二进制。会话里仍然只写规范化的进程名（§15.9）。
//!
//! 图标用 Shell 的 32×32 大图标，经 GDI 画进 32 位 DIB 再编码成 PNG；
//! 显示名与发行者取可执行文件的版本信息。取不到就退回进程名，界面不会空着。

use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Mutex, OnceLock};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};

const APPS_FILE: &str = "apps-local.json";
const ICON_DIR: &str = "icons";
const ICON_SIZE: i32 = 32;

struct Inner {
    root: PathBuf,
    registry: Registry,
    pending: HashSet<String>,
}

static STATE: OnceLock<Mutex<Inner>> = OnceLock::new();
static QUEUE: OnceLock<mpsc::Sender<(String, String)>> = OnceLock::new();

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct Registry {
    apps: BTreeMap<String, AppMeta>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct AppMeta {
    exe_path: Option<String>,
    name: Option<String>,
    publisher: Option<String>,
    /// `icons/` 下的文件名；没有图标时为 `None`。
    icon: Option<String>,
    /// 取过一次就不再重试，避免每 5 秒对着同一个失败文件打转。
    icon_tried: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppRow {
    pub app_key: String,
    pub name: String,
    pub publisher: Option<String>,
    /// `data:image/png;base64,…`；没有图标时为空串，界面用首字母兜底。
    pub icon: String,
    pub category: Option<String>,
    pub today_minutes: i64,
    pub window_minutes: i64,
    pub unknown: bool,
    /// 在「隐藏应用」里：台账仍给出这一行，时间页自己决定不显示。
    pub hidden: bool,
}

/// 开始采集前调用一次：读登记簿、起一个补元数据/图标的后台线程。
pub fn init(root: PathBuf, app: AppHandle) {
    let registry = read_registry(&root);
    let (tx, rx) = mpsc::channel();
    let _ = QUEUE.set(tx);
    let _ = STATE.set(Mutex::new(Inner {
        root: root.clone(),
        registry,
        pending: HashSet::new(),
    }));
    std::thread::spawn(move || {
        while let Ok((app_key, exe_path)) = rx.recv() {
            let enriched = enrich(&exe_path);
            let Some(inner) = STATE.get() else {
                continue;
            };
            let mut inner = inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let entry = inner.registry.apps.entry(app_key.clone()).or_default();
            entry.exe_path = Some(exe_path);
            if let Some(name) = enriched.name {
                entry.name = Some(name);
            }
            entry.publisher = enriched.publisher;
            if let Some(bytes) = enriched.icon {
                let file = format!("{:016x}.png", fnv64(app_key.as_bytes()));
                let dir = root.join(ICON_DIR);
                let _ = fs::create_dir_all(&dir);
                if fs::write(dir.join(&file), bytes).is_ok() {
                    entry.icon = Some(file);
                }
            }
            entry.icon_tried = true;
            let _ = save_registry(&root, &inner.registry);
            inner.pending.remove(&app_key);
            drop(inner);
            let _ = app.emit("perch:apps", ());
        }
    });
}

/// 采集线程每拍叫一次：记住可执行文件路径，第一次见到的应用排队补名字和图标。
pub fn observe(app_key: &str, exe_path: Option<&str>) {
    let Some(path) = exe_path.filter(|path| !path.is_empty()) else {
        return;
    };
    let Some(inner) = STATE.get() else {
        return;
    };
    let mut inner = inner
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let entry = inner.registry.apps.entry(app_key.to_string()).or_default();
    entry.exe_path = Some(path.to_string());
    let needs_work = !entry.icon_tried;
    if !needs_work || !inner.pending.insert(app_key.to_string()) {
        return;
    }
    if let Some(queue) = QUEUE.get() {
        let _ = queue.send((app_key.to_string(), path.to_string()));
    }
}

/// 台账的数据形状：最近 7 天的应用，按分钟数排序。
#[tauri::command]
pub fn study_apps(
    state: tauri::State<'_, crate::study::StudyState>,
    prefs: tauri::State<'_, crate::store::SharedPrefs>,
) -> Vec<AppRow> {
    let hidden = prefs
        .with(|prefs| Ok(prefs.settings().study_hidden_apps.clone()))
        .unwrap_or_default();
    let mut rows = rows(&state);
    for row in &mut rows {
        row.hidden = hidden.iter().any(|key| key == &row.app_key);
    }
    rows
}

pub fn rows(state: &crate::study::StudyState) -> Vec<AppRow> {
    let categories = state.app_categories();
    let (snapshot, root) = match STATE.get() {
        Some(inner) => {
            let inner = inner
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            (inner.registry.clone(), inner.root.clone())
        }
        None => (Registry::default(), PathBuf::new()),
    };
    state
        .app_totals(7)
        .into_iter()
        .map(|(app_key, today, window)| {
            let meta = snapshot.apps.get(&app_key);
            let category = categories.get(&app_key).cloned();
            AppRow {
                name: meta
                    .and_then(|meta| meta.name.clone())
                    .unwrap_or_else(|| app_key.clone()),
                publisher: meta.and_then(|meta| meta.publisher.clone()),
                icon: meta
                    .and_then(|meta| meta.icon.as_ref())
                    .and_then(|file| icon_data_url(&root, file))
                    .unwrap_or_default(),
                unknown: category.is_none(),
                hidden: false,
                category,
                today_minutes: today,
                window_minutes: window,
                app_key,
            }
        })
        .collect()
}

fn icon_data_url(root: &Path, file: &str) -> Option<String> {
    use base64::Engine;
    let bytes = fs::read(root.join(ICON_DIR).join(file)).ok()?;
    Some(format!(
        "data:image/png;base64,{}",
        base64::engine::general_purpose::STANDARD.encode(bytes)
    ))
}

fn registry_path(root: &Path) -> PathBuf {
    root.join(APPS_FILE)
}

fn read_registry(root: &Path) -> Registry {
    fs::read_to_string(registry_path(root))
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn save_registry(root: &Path, registry: &Registry) -> Result<(), String> {
    let json = serde_json::to_string_pretty(registry)
        .map_err(|err| format!("写不出 apps-local.json: {err}"))?;
    fs::create_dir_all(root).map_err(|err| format!("创建 {} 失败: {err}", root.display()))?;
    let path = registry_path(root);
    let tmp = root.join(format!("{APPS_FILE}.tmp"));
    fs::write(&tmp, json).map_err(|err| format!("写 {} 失败: {err}", tmp.display()))?;
    fs::rename(&tmp, &path).map_err(|err| {
        let _ = fs::remove_file(&tmp);
        format!("替换 {} 失败: {err}", path.display())
    })?;
    crate::db::mirror_at(root, "apps-local.json");
    Ok(())
}

fn fnv64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100_0000_01b3);
    }
    hash
}

struct Enriched {
    name: Option<String>,
    publisher: Option<String>,
    icon: Option<Vec<u8>>,
}

fn enrich(exe_path: &str) -> Enriched {
    let (name, publisher) = version_strings(exe_path);
    let fallback = Path::new(exe_path)
        .file_stem()
        .map(|stem| stem.to_string_lossy().to_string())
        .filter(|stem| !stem.is_empty());
    Enriched {
        name: name.or(fallback),
        publisher,
        icon: icon_png(exe_path),
    }
}

// ── 版本信息 ────────────────────────────────────────────────────────────────

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn version_strings(path: &str) -> (Option<String>, Option<String>) {
    use windows_sys::Win32::Storage::FileSystem::{
        GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW,
    };

    let path_w = wide(path);
    let size = unsafe { GetFileVersionInfoSizeW(path_w.as_ptr(), std::ptr::null_mut()) };
    if size == 0 {
        return (None, None);
    }
    let mut block = vec![0u8; size as usize];
    let ok = unsafe {
        GetFileVersionInfoW(
            path_w.as_ptr(),
            0,
            size,
            block.as_mut_ptr().cast::<std::ffi::c_void>(),
        )
    };
    if ok == 0 {
        return (None, None);
    }

    let mut translations = Vec::new();
    let key = wide("\\VarFileInfo\\Translation");
    let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut len = 0u32;
    let found = unsafe {
        VerQueryValueW(
            block.as_ptr().cast::<std::ffi::c_void>(),
            key.as_ptr(),
            &mut ptr,
            &mut len,
        )
    };
    if found != 0 && !ptr.is_null() {
        let bytes = unsafe { std::slice::from_raw_parts(ptr as *const u8, len as usize) };
        translations.extend(bytes.as_chunks::<4>().0.iter().map(|chunk| {
            (
                u16::from_le_bytes([chunk[0], chunk[1]]),
                u16::from_le_bytes([chunk[2], chunk[3]]),
            )
        }));
    }
    translations.push((0x0409, 0x04b0));
    translations.push((0x0804, 0x04b0));

    let mut name = None;
    let mut publisher = None;
    for (lang, codepage) in translations {
        if name.is_none() {
            let query = format!("\\StringFileInfo\\{lang:04x}{codepage:04x}\\FileDescription");
            name = query_value(&block, &query);
        }
        if publisher.is_none() {
            let query = format!("\\StringFileInfo\\{lang:04x}{codepage:04x}\\CompanyName");
            publisher = query_value(&block, &query);
        }
        if name.is_some() && publisher.is_some() {
            break;
        }
    }
    (name, publisher)
}

fn query_value(block: &[u8], key: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::VerQueryValueW;

    let key = wide(key);
    let mut ptr: *mut std::ffi::c_void = std::ptr::null_mut();
    let mut len = 0u32;
    let found = unsafe {
        VerQueryValueW(
            block.as_ptr().cast::<std::ffi::c_void>(),
            key.as_ptr(),
            &mut ptr,
            &mut len,
        )
    };
    if found == 0 || ptr.is_null() || len == 0 {
        return None;
    }
    let chars = unsafe { std::slice::from_raw_parts(ptr as *const u16, len as usize) };
    let end = chars.iter().position(|&c| c == 0).unwrap_or(chars.len());
    let text = String::from_utf16_lossy(&chars[..end]).trim().to_string();
    (!text.is_empty()).then_some(text)
}

// ── 图标 ────────────────────────────────────────────────────────────────────

fn icon_png(path: &str) -> Option<Vec<u8>> {
    let rgba = icon_rgba(path)?;
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, ICON_SIZE as u32, ICON_SIZE as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&rgba).ok()?;
    }
    Some(out)
}

fn icon_rgba(path: &str) -> Option<Vec<u8>> {
    use windows_sys::Win32::UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_ICON, SHGFI_LARGEICON};
    use windows_sys::Win32::UI::WindowsAndMessaging::DestroyIcon;

    let path_w = wide(path);
    let mut info: SHFILEINFOW = unsafe { std::mem::zeroed() };
    let ok = unsafe {
        SHGetFileInfoW(
            path_w.as_ptr(),
            0,
            &mut info,
            std::mem::size_of::<SHFILEINFOW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if ok == 0 || info.hIcon.is_null() {
        return None;
    }

    let result = unsafe { draw_icon(info.hIcon) };
    unsafe { DestroyIcon(info.hIcon) };
    result
}

unsafe fn draw_icon(hicon: *mut std::ffi::c_void) -> Option<Vec<u8>> {
    use windows_sys::Win32::Graphics::Gdi::{
        CreateCompatibleDC, CreateDIBSection, DeleteDC, DeleteObject, GetDIBits, SelectObject,
        BITMAPINFO, BITMAPINFOHEADER, BI_RGB, DIB_RGB_COLORS,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        DrawIconEx, GetIconInfo, DI_NORMAL, ICONINFO,
    };

    let mut icon_info: ICONINFO = std::mem::zeroed();
    if GetIconInfo(hicon, &mut icon_info) == 0 {
        return None;
    }

    let size = ICON_SIZE as u32;
    let mut bmi: BITMAPINFO = std::mem::zeroed();
    bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bmi.bmiHeader.biWidth = ICON_SIZE;
    bmi.bmiHeader.biHeight = -ICON_SIZE;
    bmi.bmiHeader.biPlanes = 1;
    bmi.bmiHeader.biBitCount = 32;
    bmi.bmiHeader.biCompression = BI_RGB;

    let hdc = CreateCompatibleDC(std::ptr::null_mut());
    if hdc.is_null() {
        cleanup_info(icon_info);
        return None;
    }
    let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
    let hbmp = CreateDIBSection(
        hdc,
        &bmi,
        DIB_RGB_COLORS,
        &mut bits,
        std::ptr::null_mut(),
        0,
    );
    if hbmp.is_null() || bits.is_null() {
        DeleteDC(hdc);
        cleanup_info(icon_info);
        return None;
    }
    let old = SelectObject(hdc, hbmp);
    let drawn = DrawIconEx(
        hdc,
        0,
        0,
        hicon,
        ICON_SIZE,
        ICON_SIZE,
        0,
        std::ptr::null_mut(),
        DI_NORMAL,
    );
    SelectObject(hdc, old);

    if drawn == 0 || icon_info.hbmMask.is_null() {
        DeleteObject(hbmp);
        DeleteDC(hdc);
        cleanup_info(icon_info);
        return None;
    }

    // 1bpp 的 AND 掩码：1 = 透明。用来给没有 alpha 通道的老图标补透明。
    let stride = (size.div_ceil(32) * 4) as usize;
    let mut mask = vec![0u8; stride * size as usize];
    let mut mask_bmi: BITMAPINFO = std::mem::zeroed();
    mask_bmi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    mask_bmi.bmiHeader.biWidth = ICON_SIZE;
    mask_bmi.bmiHeader.biHeight = -ICON_SIZE;
    mask_bmi.bmiHeader.biPlanes = 1;
    mask_bmi.bmiHeader.biBitCount = 1;
    mask_bmi.bmiHeader.biCompression = BI_RGB;
    let mask_lines = GetDIBits(
        hdc,
        icon_info.hbmMask,
        0,
        size,
        mask.as_mut_ptr().cast::<std::ffi::c_void>(),
        &mut mask_bmi,
        DIB_RGB_COLORS,
    );

    let src = std::slice::from_raw_parts(bits as *const u8, (size * size * 4) as usize);
    let has_alpha = src.as_chunks::<4>().0.iter().any(|pixel| pixel[3] > 0);
    let mut rgba = Vec::with_capacity(src.len());
    for y in 0..size as usize {
        for x in 0..size as usize {
            let i = (y * size as usize + x) * 4;
            let (b, g, r, a) = (src[i], src[i + 1], src[i + 2], src[i + 3]);
            let transparent = mask_lines > 0 && mask_bit(&mask, stride, x, y);
            let alpha = if transparent {
                0
            } else if has_alpha {
                a
            } else {
                255
            };
            rgba.extend_from_slice(&[r, g, b, alpha]);
        }
    }

    DeleteObject(hbmp);
    DeleteDC(hdc);
    cleanup_info(icon_info);
    Some(rgba)
}

unsafe fn cleanup_info(info: windows_sys::Win32::UI::WindowsAndMessaging::ICONINFO) {
    use windows_sys::Win32::Graphics::Gdi::DeleteObject;
    if !info.hbmColor.is_null() {
        DeleteObject(info.hbmColor);
    }
    if !info.hbmMask.is_null() {
        DeleteObject(info.hbmMask);
    }
}

fn mask_bit(mask: &[u8], stride: usize, x: usize, y: usize) -> bool {
    let byte = mask[y * stride + x / 8];
    byte & (0x80 >> (x % 8)) != 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_notepad_has_a_name_and_a_png_icon() {
        let path = format!(
            "{}\\System32\\notepad.exe",
            std::env::var("WINDIR").unwrap()
        );
        if !Path::new(&path).exists() {
            return;
        }
        let (name, _) = version_strings(&path);
        assert!(name.is_some(), "记事本应该有 FileDescription");
        let png = icon_png(&path).expect("记事本图标该能转成 PNG");
        assert!(png.starts_with(&[0x89, b'P', b'N', b'G']));
        assert!(png.len() > 100);
    }

    #[test]
    fn a_missing_file_has_no_icon_instead_of_panicking() {
        assert!(icon_png("Z:\\definitely\\missing.exe").is_none());
        assert_eq!(version_strings("Z:\\definitely\\missing.exe"), (None, None));
    }

    #[test]
    fn icon_names_are_stable_and_filename_safe() {
        let a = fnv64(b"microsoft teams");
        assert_eq!(a, fnv64(b"microsoft teams"));
        assert_ne!(a, fnv64(b"momo"));
        assert_eq!(format!("{a:016x}").len(), 16);
    }
}
