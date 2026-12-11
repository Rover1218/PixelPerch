//! Activates a clicked notification the way Windows' notification centre
//! does: reading its toast XML from `wpndatabase.db` (`winsqlite3.dll` in
//! System32) to follow protocol URIs, packaged app launch payloads, or a
//! desktop app's `INotificationActivationCallback` COM server, falling back
//! to opening the app by AUMID.

use std::ffi::{CString, c_char, c_int, c_void};
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, PROPERTYKEY};
use windows::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CLSCTX_LOCAL_SERVER, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoAllowSetForegroundWindow, CoCreateInstance, CoInitializeEx, CoTaskMemFree,
    CoUninitialize, IPersistFile, STGM_READ,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW};
use windows::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_SZ, RegGetValueW};
use windows::Win32::System::Variant::VT_CLSID;
use windows::Win32::UI::Notifications::INotificationActivationCallback;
use windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore;
use windows::Win32::UI::Shell::{
    AO_NONE, ApplicationActivationManager, FOLDERID_CommonPrograms, FOLDERID_LocalAppData, FOLDERID_Programs, IApplicationActivationManager, IShellLinkW, KF_FLAG_DEFAULT,
    SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, SHGetKnownFolderPath, ShellExecuteExW, ShellLink,
};
use windows::Win32::UI::WindowsAndMessaging::{ASFW_ANY, AllowSetForegroundWindow, SW_SHOWNORMAL};
use windows::core::{GUID, HSTRING, Interface, PCSTR, PCWSTR, PWSTR, w};

use crate::log;

const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 5 };
const PKEY_TOAST_ACTIVATOR_CLSID: PROPERTYKEY = PROPERTYKEY { fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3), pid: 26 };
const START_MENU_DEPTH: usize = 4;

/// How a Windows toast asks to be opened when clicked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToastActivation {
    /// `<toast activationType="protocol" launch="<uri>">`.
    Protocol(String),
    /// `<toast launch="<args>">` (default `activationType="foreground"`).
    Foreground(Option<String>),
}

/// Parses the root `<toast ...>` attributes (`activationType` and `launch`)
/// from a Windows toast XML payload.
pub fn parse_toast_xml(xml: &str) -> Option<ToastActivation> {
    let tag = find_toast_start_tag(xml)?;
    let attrs = parse_tag_attrs(tag);
    let mut activation_type = None;
    let mut launch = None;
    for (k, v) in attrs {
        if k.eq_ignore_ascii_case("activationType") {
            activation_type = Some(v);
        } else if k.eq_ignore_ascii_case("launch") {
            launch = Some(v);
        }
    }
    let launch = launch.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    if activation_type.is_some_and(|t| t.eq_ignore_ascii_case("protocol"))
        && let Some(uri) = launch
    {
        return Some(ToastActivation::Protocol(uri));
    }
    Some(ToastActivation::Foreground(launch))
}

fn find_toast_start_tag(xml: &str) -> Option<&str> {
    let bytes = xml.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            let end = xml[i + 4..].find("-->").map(|p| i + 4 + p + 3)?;
            i = end;
            continue;
        }
        if bytes[i..].starts_with(b"<?") {
            let end = xml[i + 2..].find("?>").map(|p| i + 2 + p + 2)?;
            i = end;
            continue;
        }
        let rest = xml.get(i + 1..)?;
        if rest.len() >= 5 && rest[..5].eq_ignore_ascii_case("toast") {
            let after = rest.as_bytes().get(5).copied();
            if after.is_some_and(|b| b.is_ascii_whitespace() || b == b'>' || b == b'/') {
                let end = find_tag_end(&xml[i + 6..])?;
                return Some(&xml[i + 6..i + 6 + end]);
            }
        }
        i += 1;
    }
    None
}

fn find_tag_end(s: &str) -> Option<usize> {
    let mut quote: Option<u8> = None;
    for (idx, b) in s.bytes().enumerate() {
        match quote {
            Some(q) if b == q => quote = None,
            Some(_) => {}
            None if b == b'"' || b == b'\'' => quote = Some(b),
            None if b == b'>' => return Some(idx),
            None => {}
        }
    }
    None
}

/// Finds `ToastActivatorCLSID` inside the `<Application Id="<app_id>">` block
/// of an `AppxManifest.xml`.
pub fn parse_manifest_toast_activator_clsid(xml: &str, app_id: &str) -> Option<GUID> {
    if app_id.is_empty() {
        return None;
    }
    let bytes = xml.as_bytes();
    let mut i = 0;
    let mut in_matching_app = false;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"<!--") {
            let end = xml[i + 4..].find("-->").map(|p| i + 4 + p + 3)?;
            i = end;
            continue;
        }
        if bytes[i..].starts_with(b"<?") {
            let end = xml[i + 2..].find("?>").map(|p| i + 2 + p + 2)?;
            i = end;
            continue;
        }
        let rest = xml.get(i + 1..)?;
        let end = find_tag_end(rest)?;
        let raw_tag = &rest[..end];
        let trimmed = raw_tag.trim_start();
        if let Some(close_name) = trimmed.strip_prefix('/') {
            let name = close_name.split_whitespace().next().unwrap_or("");
            if xml_local_name(name).eq_ignore_ascii_case("Application") {
                in_matching_app = false;
            }
            i += 1 + end + 1;
            continue;
        }
        let name_end = trimmed.find(|c: char| c.is_ascii_whitespace() || c == '/').unwrap_or(trimmed.len());
        let name = &trimmed[..name_end];
        let local = xml_local_name(name);
        let attr_str = trimmed[name_end..].trim_end();
        let self_closing = attr_str.ends_with('/');
        let attr_str = attr_str.strip_suffix('/').unwrap_or(attr_str);

        if local.eq_ignore_ascii_case("Application") {
            let matches_id = parse_tag_attrs(attr_str).into_iter().any(|(k, v)| k.eq_ignore_ascii_case("Id") && v.eq_ignore_ascii_case(app_id));
            in_matching_app = matches_id && !self_closing;
        } else if in_matching_app
            && local.eq_ignore_ascii_case("ToastNotificationActivation")
            && let Some((_, clsid)) = parse_tag_attrs(attr_str).into_iter().find(|(k, _)| k.eq_ignore_ascii_case("ToastActivatorCLSID"))
            && let Some(g) = parse_guid(&clsid)
        {
            return Some(g);
        }
        i += 1 + end + 1;
    }
    None
}

fn xml_local_name(name: &str) -> &str {
    name.rsplit_once(':').map_or(name, |(_, local)| local)
}

fn parse_tag_attrs(tag: &str) -> Vec<(&str, String)> {
    let mut out = Vec::new();
    let bytes = tag.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        while i < bytes.len() && (bytes[i].is_ascii_whitespace() || bytes[i] == b'/') {
            i += 1;
        }
        let name_start = i;
        while i < bytes.len() && !bytes[i].is_ascii_whitespace() && bytes[i] != b'=' && bytes[i] != b'/' {
            i += 1;
        }
        let name = &tag[name_start..i];
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() || bytes[i] != b'=' {
            continue;
        }
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let q = bytes[i];
        if q != b'"' && q != b'\'' {
            continue;
        }
        i += 1;
        let val_start = i;
        while i < bytes.len() && bytes[i] != q {
            i += 1;
        }
        if !name.is_empty() {
            out.push((name, unescape_xml(&tag[val_start..i])));
        }
        if i < bytes.len() {
            i += 1;
        }
    }
    out
}

fn unescape_xml(s: &str) -> String {
    if !s.contains('&') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp + 1..];
        if let Some(semi) = after.find(';') {
            let ent = &after[..semi];
            let ch = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ if ent.starts_with("#x") || ent.starts_with("#X") => u32::from_str_radix(&ent[2..], 16).ok().and_then(char::from_u32),
                _ if ent.starts_with('#') => ent[1..].parse::<u32>().ok().and_then(char::from_u32),
                _ => None,
            };
            if let Some(c) = ch {
                out.push(c);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

/// Refuses local-file, drive-path, script, or command-runner URI schemes from toast payloads.
pub fn is_safe_protocol_uri(uri: &str) -> bool {
    if uri.is_empty() || uri.trim() != uri || uri.chars().any(char::is_control) {
        return false;
    }
    let Some((scheme, rest)) = uri.split_once(':') else {
        return false;
    };
    if scheme.len() < 2 || rest.is_empty() {
        return false;
    }
    let mut chars = scheme.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !first.is_ascii_alphabetic() || !chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) {
        return false;
    }
    !matches!(
        scheme.to_ascii_lowercase().as_str(),
        "file"
            | "shell"
            | "search"
            | "search-ms"
            | "ms-msdt"
            | "javascript"
            | "vbscript"
            | "jscript"
            | "data"
            | "blob"
            | "about"
            | "cmd"
            | "powershell"
            | "mshta"
            | "wscript"
            | "cscript"
    )
}

/// Parses `{xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx}` (braces optional).
pub fn parse_guid(s: &str) -> Option<GUID> {
    let s = s.trim();
    let s = s.strip_prefix('{').and_then(|r| r.strip_suffix('}')).unwrap_or(s);
    let parts: Vec<&str> = s.split('-').collect();
    if parts.len() != 5 || [parts[0].len(), parts[1].len(), parts[2].len(), parts[3].len(), parts[4].len()] != [8, 4, 4, 4, 12] {
        return None;
    }
    let data1 = u32::from_str_radix(parts[0], 16).ok()?;
    let data2 = u16::from_str_radix(parts[1], 16).ok()?;
    let data3 = u16::from_str_radix(parts[2], 16).ok()?;
    let p3 = u16::from_str_radix(parts[3], 16).ok()?;
    let p4 = u64::from_str_radix(parts[4], 16).ok()?;
    let d4 = [(p3 >> 8) as u8, p3 as u8, (p4 >> 40) as u8, (p4 >> 32) as u8, (p4 >> 24) as u8, (p4 >> 16) as u8, (p4 >> 8) as u8, p4 as u8];
    Some(GUID::from_values(data1, data2, data3, d4))
}

pub fn format_guid_braced(g: &GUID) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g.data1, g.data2, g.data3, g.data4[0], g.data4[1], g.data4[2], g.data4[3], g.data4[4], g.data4[5], g.data4[6], g.data4[7]
    )
}

pub fn choose_com_args(launch_args: Option<&str>, tag: Option<&str>, is_electron: bool) -> Option<String> {
    if let Some(args) = launch_args.map(str::trim).filter(|s| !s.is_empty()) {
        return Some(args.to_string());
    }
    if is_electron && let Some(t) = tag.map(str::trim).filter(|s| !s.is_empty() && !s.contains(['&', '='])) {
        return Some(format!("type=click&tag={t}"));
    }
    None
}

pub fn is_packaged_aumid(aumid: &str, handler_type: Option<&str>) -> bool {
    handler_type.is_some_and(|h| h.eq_ignore_ascii_case("app:immersive")) || aumid.contains('!')
}

struct ToastMeta {
    payload: String,
    tag: String,
    aumid: String,
    handler_type: String,
    parent_id: String,
}

fn allow_foreground() {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

struct ComApartmentGuard(bool);

impl Drop for ComApartmentGuard {
    fn drop(&mut self) {
        if self.0 {
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// Opens a notification on an STA worker thread so COM activation and Shell
/// calls never block the UI thread.
pub fn open(id: u32, aumid: String) {
    allow_foreground();
    let spawned = std::thread::Builder::new().name("notif-open".into()).spawn(move || {
        let _com = ComApartmentGuard(unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE).is_ok() });
        if !activate_sync(id, &aumid) {
            log::debug("notifications: open failed");
        }
    });
    if let Err(e) = spawned {
        log::debug(&format!("notifications open thread failed: {e}"));
    }
}

fn candidate_aumids<'a>(aumid: &'a str, meta: Option<&'a ToastMeta>) -> Vec<(&'a str, Option<&'a str>)> {
    let mut out: Vec<(&'a str, Option<&'a str>)> = Vec::new();
    let meta_aumid = meta.map_or("", |m| m.aumid.as_str());
    let meta_ht = meta.map(|m| m.handler_type.as_str()).filter(|s| !s.is_empty());
    let push = |out: &mut Vec<(&'a str, Option<&'a str>)>, id: &'a str, ht: Option<&'a str>| {
        if !id.is_empty() && !out.iter().any(|(existing, _)| existing.eq_ignore_ascii_case(id)) {
            out.push((id, ht));
        }
    };
    if !aumid.is_empty() {
        let ht = if meta_aumid.is_empty() || meta_aumid.eq_ignore_ascii_case(aumid) { meta_ht } else { None };
        push(&mut out, aumid, ht);
    }
    push(&mut out, meta_aumid, meta_ht);
    if let Some(m) = meta {
        push(&mut out, m.parent_id.as_str(), None);
    }
    out
}

fn activate_sync(id: u32, aumid: &str) -> bool {
    allow_foreground();
    let meta = read_toast_meta(id);
    let tag = meta.as_ref().map(|m| m.tag.as_str()).filter(|s| !s.is_empty());
    let activation = meta.as_deref_payload().and_then(parse_toast_xml);

    if let Some(ToastActivation::Protocol(uri)) = &activation
        && launch_protocol(uri)
    {
        return true;
    }

    let launch_args = match activation {
        Some(ToastActivation::Foreground(args)) => args,
        _ => None,
    };

    let candidates = candidate_aumids(aumid, meta.as_ref());
    for &(cand, handler_type) in &candidates {
        if activate_toast_by_aumid(cand, handler_type, launch_args.as_deref(), tag) {
            return true;
        }
    }
    candidates.iter().any(|&(cand, _)| crate::taskbar::pins::launch_app(cand))
}

fn activate_toast_by_aumid(aumid: &str, handler_type: Option<&str>, launch_args: Option<&str>, tag: Option<&str>) -> bool {
    if is_packaged_aumid(aumid, handler_type) {
        if let Some(clsid) = find_packaged_toast_activator_clsid(aumid) {
            let args = choose_com_args(launch_args, tag, is_electron_activator(&clsid));
            if activate_desktop_com(&clsid, aumid, args.as_deref()) {
                return true;
            }
        }
        if activate_packaged(aumid, launch_args) {
            return true;
        }
    } else if let Some(clsid) = find_toast_activator_clsid(aumid) {
        let args = choose_com_args(launch_args, tag, is_electron_activator(&clsid));
        if activate_desktop_com(&clsid, aumid, args.as_deref()) {
            return true;
        }
    }
    false
}

trait MetaPayload {
    fn as_deref_payload(&self) -> Option<&str>;
}

impl MetaPayload for Option<ToastMeta> {
    fn as_deref_payload(&self) -> Option<&str> {
        self.as_ref().map(|m| m.payload.as_str()).filter(|s| !s.is_empty())
    }
}

fn launch_protocol(uri: &str) -> bool {
    if !is_safe_protocol_uri(uri) {
        return false;
    }
    unsafe {
        let file = HSTRING::from(uri);
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            fMask: SEE_MASK_FLAG_NO_UI,
            lpVerb: w!("open"),
            lpFile: PCWSTR(file.as_ptr()),
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        ShellExecuteExW(&mut info).is_ok()
    }
}

fn activate_packaged(aumid: &str, args: Option<&str>) -> bool {
    unsafe {
        let Ok(mgr) = CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_LOCAL_SERVER) else {
            return false;
        };
        let _ = CoAllowSetForegroundWindow(&mgr, None);
        let app = HSTRING::from(aumid);
        let arg_h = args.map(HSTRING::from);
        let arg_p = arg_h.as_ref().map_or(PCWSTR::null(), |h| PCWSTR(h.as_ptr()));
        mgr.ActivateApplication(&app, arg_p, AO_NONE).is_ok()
    }
}

fn activate_desktop_com(clsid: &GUID, aumid: &str, args: Option<&str>) -> bool {
    unsafe {
        let Ok(cb) = CoCreateInstance::<_, INotificationActivationCallback>(clsid, None, CLSCTX_LOCAL_SERVER) else {
            return false;
        };
        let _ = CoAllowSetForegroundWindow(&cb, None);
        cb.Activate(&HSTRING::from(aumid), &HSTRING::from(args.unwrap_or("")), &[]).is_ok()
    }
}

fn is_electron_activator(clsid: &GUID) -> bool {
    let key_path = format!(r"Software\Classes\CLSID\{}", format_guid_braced(clsid));
    [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .filter_map(|hive| reg_sz(hive, &key_path, ""))
        .any(|name| name.trim().eq_ignore_ascii_case("Electron Notification Activator"))
}

fn find_packaged_toast_activator_clsid(aumid: &str) -> Option<GUID> {
    let (family, app_id) = aumid.split_once('!')?;
    if family.is_empty() || app_id.is_empty() {
        return None;
    }
    let family_h = HSTRING::from(family);
    let mut count = 0u32;
    let mut buf_len = 0u32;
    let rc = unsafe { GetPackagesByPackageFamily(&family_h, &mut count, None, &mut buf_len, None) };
    if rc != ERROR_INSUFFICIENT_BUFFER || count == 0 || buf_len == 0 {
        return None;
    }
    let mut ptrs = vec![PWSTR::null(); count as usize];
    let mut chars = vec![0u16; buf_len as usize];
    let rc = unsafe { GetPackagesByPackageFamily(&family_h, &mut count, Some(ptrs.as_mut_ptr()), &mut buf_len, Some(PWSTR(chars.as_mut_ptr()))) };
    if rc != ERROR_SUCCESS {
        return None;
    }
    for p in ptrs.into_iter().take(count as usize) {
        let Ok(full_name) = (unsafe { p.to_string() }) else { continue };
        if let Some(dir) = package_path_by_full_name(&full_name)
            && let Ok(xml) = std::fs::read_to_string(dir.join("AppxManifest.xml"))
            && let Some(clsid) = parse_manifest_toast_activator_clsid(&xml, app_id)
        {
            return Some(clsid);
        }
    }
    None
}

fn package_path_by_full_name(full_name: &str) -> Option<PathBuf> {
    let full_h = HSTRING::from(full_name);
    let mut len = 0u32;
    if unsafe { GetPackagePathByFullName(&full_h, &mut len, None) } != ERROR_INSUFFICIENT_BUFFER || len == 0 {
        return None;
    }
    let mut buf = vec![0u16; len as usize];
    if unsafe { GetPackagePathByFullName(&full_h, &mut len, Some(PWSTR(buf.as_mut_ptr()))) } != ERROR_SUCCESS {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(PathBuf::from(String::from_utf16_lossy(&buf[..end])))
}

fn find_toast_activator_clsid(aumid: &str) -> Option<GUID> {
    if aumid.is_empty() || aumid.contains('\0') {
        return None;
    }
    let key_path = format!(r"Software\Classes\AppUserModelId\{aumid}");
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        if let Some(val) = reg_sz(hive, &key_path, "CustomActivator")
            && let Some(g) = parse_guid(&val)
        {
            return Some(g);
        }
    }
    for folder_id in [FOLDERID_Programs, FOLDERID_CommonPrograms] {
        if let Some(root) = known_folder_path(&folder_id)
            && let Some(g) = find_shortcut_activator(&root, aumid, 0)
        {
            return Some(g);
        }
    }
    None
}

fn reg_sz(hive: HKEY, subkey: &str, value: &str) -> Option<String> {
    let mut len = 0u32;
    let subkey_h = HSTRING::from(subkey);
    let value_h = HSTRING::from(value);
    let ok = unsafe { RegGetValueW(hive, &subkey_h, &value_h, RRF_RT_REG_SZ, None, None, Some(&mut len)) };
    if ok != ERROR_SUCCESS || len < 2 {
        return None;
    }
    let mut buf = vec![0u16; (len as usize).div_ceil(2)];
    let ok = unsafe { RegGetValueW(hive, &subkey_h, &value_h, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) };
    if ok != ERROR_SUCCESS {
        return None;
    }
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..end]))
}

fn known_folder_path(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DEFAULT, None).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty()).map(PathBuf::from)
    }
}

fn find_shortcut_activator(dir: &Path, aumid: &str, depth: usize) -> Option<GUID> {
    if depth > START_MENU_DEPTH {
        return None;
    }
    let entries = std::fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if let Some(g) = find_shortcut_activator(&path, aumid, depth + 1) {
                return Some(g);
            }
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
            && let Some(g) = shortcut_activator_if_matches(&path, aumid)
        {
            return Some(g);
        }
    }
    None
}

fn shortcut_activator_if_matches(path: &Path, aumid: &str) -> Option<GUID> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path.as_os_str()), STGM_READ).ok()?;
        let store: IPropertyStore = link.cast().ok()?;
        let link_aumid = store.GetValue(&PKEY_APP_USER_MODEL_ID).ok().map(|v| v.to_string()).unwrap_or_default();
        if !link_aumid.eq_ignore_ascii_case(aumid) {
            return None;
        }
        let pv = store.GetValue(&PKEY_TOAST_ACTIVATOR_CLSID).ok()?;
        if pv.Anonymous.Anonymous.vt == VT_CLSID {
            let p = pv.Anonymous.Anonymous.Anonymous.puuid;
            if !p.is_null() {
                return Some(*p);
            }
        }
        None
    }
}

// --- Reading Windows' notification store (winsqlite3.dll in System32) ---

const SQLITE_OK: c_int = 0;
const SQLITE_ROW: c_int = 100;
const SQLITE_OPEN_READONLY: c_int = 0x0000_0001;

struct SqliteApi {
    open_v2: unsafe extern "C" fn(*const c_char, *mut *mut c_void, c_int, *const c_char) -> c_int,
    close_v2: unsafe extern "C" fn(*mut c_void) -> c_int,
    busy_timeout: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    prepare_v2: unsafe extern "C" fn(*mut c_void, *const c_char, c_int, *mut *mut c_void, *mut *const c_char) -> c_int,
    bind_int64: unsafe extern "C" fn(*mut c_void, c_int, i64) -> c_int,
    step: unsafe extern "C" fn(*mut c_void) -> c_int,
    column_blob: unsafe extern "C" fn(*mut c_void, c_int) -> *const c_void,
    column_text: unsafe extern "C" fn(*mut c_void, c_int) -> *const u8,
    column_bytes: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    finalize: unsafe extern "C" fn(*mut c_void) -> c_int,
}

fn sqlite() -> Option<&'static SqliteApi> {
    static API: OnceLock<Option<SqliteApi>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let module = LoadLibraryExW(w!("winsqlite3.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
        let sym = |name: PCSTR| -> Option<*const c_void> { GetProcAddress(module, name).map(|f| f as *const c_void) };
        Some(SqliteApi {
            open_v2: std::mem::transmute(sym(windows::core::s!("sqlite3_open_v2"))?),
            close_v2: std::mem::transmute(sym(windows::core::s!("sqlite3_close_v2"))?),
            busy_timeout: std::mem::transmute(sym(windows::core::s!("sqlite3_busy_timeout"))?),
            prepare_v2: std::mem::transmute(sym(windows::core::s!("sqlite3_prepare_v2"))?),
            bind_int64: std::mem::transmute(sym(windows::core::s!("sqlite3_bind_int64"))?),
            step: std::mem::transmute(sym(windows::core::s!("sqlite3_step"))?),
            column_blob: std::mem::transmute(sym(windows::core::s!("sqlite3_column_blob"))?),
            column_text: std::mem::transmute(sym(windows::core::s!("sqlite3_column_text"))?),
            column_bytes: std::mem::transmute(sym(windows::core::s!("sqlite3_column_bytes"))?),
            finalize: std::mem::transmute(sym(windows::core::s!("sqlite3_finalize"))?),
        })
    })
    .as_ref()
}

struct DbGuard {
    api: &'static SqliteApi,
    db: *mut c_void,
}

impl Drop for DbGuard {
    fn drop(&mut self) {
        if !self.db.is_null() {
            unsafe {
                (self.api.close_v2)(self.db);
            }
        }
    }
}

struct StmtGuard {
    api: &'static SqliteApi,
    stmt: *mut c_void,
}

impl Drop for StmtGuard {
    fn drop(&mut self) {
        if !self.stmt.is_null() {
            unsafe {
                (self.api.finalize)(self.stmt);
            }
        }
    }
}

fn read_toast_meta(id: u32) -> Option<ToastMeta> {
    let db_path = known_folder_path(&FOLDERID_LocalAppData)?.join(r"Microsoft\Windows\Notifications\wpndatabase.db");
    let path_c = CString::new(db_path.to_str()?).ok()?;
    let api = sqlite()?;
    let mut db = std::ptr::null_mut();
    if unsafe { (api.open_v2)(path_c.as_ptr(), &mut db, SQLITE_OPEN_READONLY, std::ptr::null()) } != SQLITE_OK || db.is_null() {
        if !db.is_null() {
            unsafe {
                (api.close_v2)(db);
            }
        }
        return None;
    }
    let db = DbGuard { api, db };
    unsafe {
        (api.busy_timeout)(db.db, 200);
    }
    let sql = "SELECT n.Payload, n.Tag, h.PrimaryId, h.HandlerType, h.ParentId FROM Notification n LEFT JOIN NotificationHandler h ON n.HandlerId = h.RecordId WHERE n.Id = ?1 AND n.Type IN ('toast', 'toastCondensed') ORDER BY (n.Type = 'toast') DESC LIMIT 1";
    let mut stmt = std::ptr::null_mut();
    if unsafe { (api.prepare_v2)(db.db, sql.as_ptr().cast(), sql.len() as c_int, &mut stmt, std::ptr::null_mut()) } != SQLITE_OK || stmt.is_null() {
        return None;
    }
    let stmt = StmtGuard { api, stmt };
    if unsafe { (api.bind_int64)(stmt.stmt, 1, i64::from(id)) } != SQLITE_OK {
        return None;
    }
    if unsafe { (api.step)(stmt.stmt) } != SQLITE_ROW {
        return None;
    }
    let payload = unsafe {
        let ptr = (api.column_blob)(stmt.stmt, 0);
        let len = (api.column_bytes)(stmt.stmt, 0);
        if ptr.is_null() || len <= 0 {
            String::new()
        } else {
            let slice = std::slice::from_raw_parts(ptr.cast::<u8>(), len as usize);
            String::from_utf8_lossy(slice).into_owned()
        }
    };
    let read_text = |col: c_int| -> String {
        unsafe {
            let ptr = (api.column_text)(stmt.stmt, col);
            let len = (api.column_bytes)(stmt.stmt, col);
            if ptr.is_null() || len <= 0 {
                String::new()
            } else {
                let slice = std::slice::from_raw_parts(ptr, len as usize);
                String::from_utf8_lossy(slice).into_owned()
            }
        }
    };
    Some(ToastMeta { payload, tag: read_text(1), aumid: read_text(2), handler_type: read_text(3), parent_id: read_text(4) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_protocol_toast_with_xml_entities() {
        let xml = r#"<?xml version="1.0"?><toast activationType="protocol" launch="ms-outlook:toastActivated?a=1&amp;b=2"><visual/></toast>"#;
        assert_eq!(parse_toast_xml(xml), Some(ToastActivation::Protocol("ms-outlook:toastActivated?a=1&b=2".into())));
    }

    #[test]
    fn parses_foreground_toast_with_single_quotes() {
        let xml = r#"<toast launch='action=Click&amp;key=chat%3A123'><visual/></toast>"#;
        assert_eq!(parse_toast_xml(xml), Some(ToastActivation::Foreground(Some("action=Click&key=chat%3A123".into()))));
    }

    #[test]
    fn parses_toast_without_launch_as_foreground_none() {
        let xml = r#"<toast><visual><binding template="ToastGeneric"><text>Hi</text></binding></visual></toast>"#;
        assert_eq!(parse_toast_xml(xml), Some(ToastActivation::Foreground(None)));
    }

    #[test]
    fn skips_comments_and_ignores_unrelated_tags() {
        let xml = r#"<!-- <toast launch="wrong"/> --><toaster/><toast activationType="Protocol" launch="discord://open"><visual/></toast>"#;
        assert_eq!(parse_toast_xml(xml), Some(ToastActivation::Protocol("discord://open".into())));
        assert_eq!(parse_toast_xml("<visual/>"), None);
    }

    #[test]
    fn unescapes_numeric_entities() {
        assert_eq!(unescape_xml("a&#38;b&#x26;c&unknown;"), "a&b&c&unknown;");
    }

    #[test]
    fn safe_protocol_uri_allows_app_schemes_and_rejects_dangerous_ones() {
        assert!(is_safe_protocol_uri("ms-outlook:toastActivated?id=1"));
        assert!(is_safe_protocol_uri("discord://-/channels/1/2/3"));
        assert!(is_safe_protocol_uri("https://example.com/msg"));
        assert!(!is_safe_protocol_uri(""));
        assert!(!is_safe_protocol_uri("C:\\Windows\\System32\\calc.exe"));
        assert!(!is_safe_protocol_uri("d:/scripts/run.bat"));
        assert!(!is_safe_protocol_uri("file:///C:/Windows/notepad.exe"));
        assert!(!is_safe_protocol_uri("FILE://server/share/a.exe"));
        assert!(!is_safe_protocol_uri("javascript:alert(1)"));
        assert!(!is_safe_protocol_uri("jscript:alert(1)"));
        assert!(!is_safe_protocol_uri("search:query=foo"));
        assert!(!is_safe_protocol_uri("ms-msdt:/id"));
        assert!(!is_safe_protocol_uri("discord://a\nb"));
        assert!(!is_safe_protocol_uri("not a uri"));
    }

    #[test]
    fn parses_manifest_toast_activator_clsid_for_matching_application() {
        let manifest = r#"<?xml version="1.0" encoding="utf-8"?>
<Package>
  <Applications>
    <Application Id="OtherApp" Executable="other.exe">
      <Extensions>
        <desktop:Extension Category="windows.toastNotificationActivation">
          <desktop:ToastNotificationActivation ToastActivatorCLSID="11111111-1111-1111-1111-111111111111" />
        </desktop:Extension>
      </Extensions>
    </Application>
    <!-- <Application Id="App"><desktop:ToastNotificationActivation ToastActivatorCLSID="22222222-2222-2222-2222-222222222222" /></Application> -->
    <Application Id="App" Executable="WhatsApp.Root.exe">
      <Extensions>
        <desktop:Extension Category="windows.toastNotificationActivation">
          <desktop:ToastNotificationActivation ToastActivatorCLSID="bebd6a5e-1b14-4a57-a195-c772d28b6d15" />
        </desktop:Extension>
      </Extensions>
    </Application>
  </Applications>
</Package>"#;
        assert_eq!(parse_manifest_toast_activator_clsid(manifest, "app"), Some(GUID::from_u128(0xbebd6a5e_1b14_4a57_a195_c772d28b6d15)));
        assert_eq!(parse_manifest_toast_activator_clsid(manifest, "Missing"), None);
        assert_eq!(parse_manifest_toast_activator_clsid(manifest, ""), None);
    }

    #[test]
    fn formats_guid_and_builds_electron_click_args_only_when_appropriate() {
        let g = GUID::from_u128(0xdc371f17_f2e0_48b1_8381_7ee6aca1320e);
        assert_eq!(format_guid_braced(&g), "{DC371F17-F2E0-48B1-8381-7EE6ACA1320E}");
        assert_eq!(choose_com_args(Some("channel=123"), Some("uuid-1"), true), Some("channel=123".into()));
        assert_eq!(choose_com_args(None, Some("uuid-1"), true), Some("type=click&tag=uuid-1".into()));
        assert_eq!(choose_com_args(None, Some("uuid-1"), false), None);
        assert_eq!(choose_com_args(None, Some(""), true), None);
        assert_eq!(choose_com_args(None, Some("bad&tag=1"), true), None);
    }

    #[test]
    fn parses_guid_with_or_without_braces() {
        let g = parse_guid("{DC371F17-F2E0-48B1-8381-7EE6ACA1320E}").unwrap();
        assert_eq!(g, GUID::from_u128(0xdc371f17_f2e0_48b1_8381_7ee6aca1320e));
        assert_eq!(parse_guid("dc371f17-f2e0-48b1-8381-7ee6aca1320e"), Some(g));
        assert_eq!(parse_guid("not-a-guid"), None);
    }

    #[test]
    fn identifies_packaged_aumids() {
        assert!(is_packaged_aumid("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App", None));
        assert!(is_packaged_aumid("CustomId", Some("app:immersive")));
        assert!(!is_packaged_aumid("com.squirrel.Discord.Discord", Some("app:desktop")));
    }

    #[test]
    fn parses_self_closing_and_multiline_toast_tags() {
        assert_eq!(parse_toast_xml("<toast\n  launch='a=1&amp;b=2'\n  activationType='foreground'/>"), Some(ToastActivation::Foreground(Some("a=1&b=2".into()))));
        assert_eq!(
            parse_toast_xml("<toast launch=\"ms-settings:notifications\" activationType=\"protocol\"/>"),
            Some(ToastActivation::Protocol("ms-settings:notifications".into()))
        );
    }

    #[test]
    fn candidate_aumids_deduplicates_and_keeps_handler_type_on_meta_aumid() {
        let meta = ToastMeta { payload: String::new(), tag: String::new(), aumid: "Meta.Aumid".into(), handler_type: "app:desktop".into(), parent_id: "Parent.Aumid".into() };
        assert_eq!(candidate_aumids("Passed.Aumid", Some(&meta)), vec![("Passed.Aumid", None), ("Meta.Aumid", Some("app:desktop")), ("Parent.Aumid", None)]);
        assert_eq!(candidate_aumids("meta.aumid", Some(&meta)), vec![("meta.aumid", Some("app:desktop")), ("Parent.Aumid", None)]);
        assert_eq!(candidate_aumids("", Some(&meta)), vec![("Meta.Aumid", Some("app:desktop")), ("Parent.Aumid", None)]);
        assert_eq!(candidate_aumids("", None), vec![]);
    }

    #[test]
    #[ignore = "reads live Windows wpndatabase.db and Start Menu shortcuts (read-only, counts/bools only)"]
    fn live_reads_wpn_and_activator_without_opening() {
        use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let db = known_folder_path(&FOLDERID_LocalAppData).unwrap().join(r"Microsoft\Windows\Notifications\wpndatabase.db");
        assert!(db.exists(), "wpndatabase.db missing");
        let api = sqlite().expect("winsqlite3.dll missing");
        let path_c = CString::new(db.to_str().unwrap()).unwrap();
        let mut conn = std::ptr::null_mut();
        assert_eq!(unsafe { (api.open_v2)(path_c.as_ptr(), &mut conn, SQLITE_OPEN_READONLY, std::ptr::null()) }, SQLITE_OK);
        let conn = DbGuard { api, db: conn };
        let sql = "SELECT Id, Type FROM Notification WHERE Type IN ('toast', 'toastCondensed') ORDER BY (Type = 'toastCondensed') DESC LIMIT 20";
        let mut stmt = std::ptr::null_mut();
        assert_eq!(unsafe { (api.prepare_v2)(conn.db, sql.as_ptr().cast(), sql.len() as c_int, &mut stmt, std::ptr::null_mut()) }, SQLITE_OK);
        let stmt = StmtGuard { api, stmt };
        let mut count = 0usize;
        let mut condensed_count = 0usize;
        while unsafe { (api.step)(stmt.stmt) } == SQLITE_ROW {
            let ptr = unsafe { (api.column_text)(stmt.stmt, 0) };
            let len = unsafe { (api.column_bytes)(stmt.stmt, 0) };
            if ptr.is_null() || len <= 0 {
                continue;
            }
            let row_type = unsafe {
                let tptr = (api.column_text)(stmt.stmt, 1);
                let tlen = (api.column_bytes)(stmt.stmt, 1);
                if tptr.is_null() || tlen <= 0 { "" } else { std::str::from_utf8_unchecked(std::slice::from_raw_parts(tptr, tlen as usize)) }
            };
            let s = unsafe { std::str::from_utf8_unchecked(std::slice::from_raw_parts(ptr, len as usize)) };
            if let Ok(id) = s.parse::<u32>() {
                let meta = read_toast_meta(id);
                assert!(meta.is_some());
                let m = meta.unwrap();
                if !m.payload.is_empty() {
                    assert!(parse_toast_xml(&m.payload).is_some());
                }
                for (cand, ht) in candidate_aumids(&m.aumid, Some(&m)) {
                    if is_packaged_aumid(cand, ht) {
                        let _ = find_packaged_toast_activator_clsid(cand);
                    } else {
                        let _ = find_toast_activator_clsid(cand);
                    }
                }
                if row_type == "toastCondensed" {
                    condensed_count += 1;
                }
                count += 1;
            }
        }
        let discord_clsid = find_toast_activator_clsid("com.squirrel.Discord.Discord");
        let discord_electron = discord_clsid.as_ref().is_some_and(is_electron_activator);
        let whatsapp_clsid = find_packaged_toast_activator_clsid("5319275A.WhatsAppDesktop_cv1g1gvanyjgm!App");
        println!(
            "checked {count} live toast rows (condensed={condensed_count}); discord_clsid={} electron={discord_electron} whatsapp_clsid={}",
            discord_clsid.is_some(),
            whatsapp_clsid.is_some()
        );
    }
}
