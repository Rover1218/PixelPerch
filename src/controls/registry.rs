//! Windows' own switches that are values in the user's registry.

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};

use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{HKEY_CURRENT_USER, REG_BINARY, REG_DWORD, REG_VALUE_TYPE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW, RegSetKeyValueW};
use windows::Win32::System::Threading::CREATE_NO_WINDOW;
use windows::core::PCWSTR;

use crate::store::STORE;

/// A number of the user's, or None when it isn't there.
pub fn read_number(key: PCWSTR, name: PCWSTR) -> Option<u32> {
    let mut v = 0u32;
    let mut len = 4u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_DWORD, None, Some((&mut v as *mut u32).cast()), Some(&mut len)) };
    (r == ERROR_SUCCESS).then_some(v)
}

/// A short string of the user's. Leave longer values to Windows.
pub fn read_string(key: PCWSTR, name: PCWSTR) -> Option<String> {
    let mut buf = [0u16; 256];
    let mut len = std::mem::size_of_val(&buf) as u32;
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_REG_SZ, None, Some(buf.as_mut_ptr().cast()), Some(&mut len)) };
    if r != ERROR_SUCCESS {
        return None;
    }
    let text = buf.get(..len as usize / 2)?;
    String::from_utf16(text.strip_suffix(&[0])?).ok()
}

pub fn write_number(key: PCWSTR, name: PCWSTR, v: u32) -> Result<(), String> {
    write(key, name, REG_DWORD, &v.to_le_bytes())
}

pub fn write_bytes(key: PCWSTR, name: PCWSTR, v: &[u8]) -> Result<(), String> {
    write(key, name, REG_BINARY, v)
}

/// What an app from the Store writes stays in a registry of its own, which
/// Windows doesn't look at. Windows' reg.exe isn't part of the app.
fn write(key: PCWSTR, name: PCWSTR, kind: REG_VALUE_TYPE, v: &[u8]) -> Result<(), String> {
    if !STORE {
        let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, kind.0, Some(v.as_ptr().cast()), v.len() as u32) };
        return r.ok().map_err(|e| e.message().to_string());
    }
    by_reg_exe(key, name, kind, v)
}

fn by_reg_exe(key: PCWSTR, name: PCWSTR, kind: REG_VALUE_TYPE, v: &[u8]) -> Result<(), String> {
    let exe = super::system::system32("reg.exe").ok_or(k!("Windows' folder wasn't found"))?;
    let text = |s: PCWSTR| unsafe { s.to_string() }.map_err(|e| e.to_string());
    let (kind, data) = as_text(kind, v);
    let done = Command::new(exe)
        .args(["add", &format!(r"HKCU\{}", text(key)?), "/v", &text(name)?, "/t", kind, "/d", &data, "/f"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .status()
        .map_err(|e| e.to_string())?;
    if done.success() { Ok(()) } else { Err(k!("Windows refused the change").into()) }
}

/// A value the way reg.exe wants it: its type's name, and the text for `/d`.
fn as_text(kind: REG_VALUE_TYPE, v: &[u8]) -> (&'static str, String) {
    match <[u8; 4]>::try_from(v) {
        Ok(n) if kind == REG_DWORD => ("REG_DWORD", u32::from_le_bytes(n).to_string()),
        _ => ("REG_BINARY", v.iter().map(|b| format!("{b:02x}")).collect()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::{REG_SZ, RRF_RT_ANY, RegDeleteTreeW, RegGetValueW};
    use windows::core::{HSTRING, w};

    #[test]
    fn only_strings_are_read_as_text() {
        let path = HSTRING::from(format!(r"Software\PixelPerch string test {}", std::process::id()));
        let key = PCWSTR(path.as_ptr());
        let name = w!("choice");
        let put = |value: &str| {
            let text: Vec<u16> = value.encode_utf16().chain([0]).collect();
            unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, key, name, REG_SZ.0, Some(text.as_ptr().cast()), (text.len() * 2) as u32) }.ok().unwrap();
        };
        for value in ["", "Search", "Türkçe", &"x".repeat(255)] {
            put(value);
            assert_eq!(read_string(key, name).as_deref(), Some(value));
        }
        assert_eq!(read_string(key, w!("missing")), None);
        put(&"x".repeat(256));
        assert_eq!(read_string(key, name), None);
        write_number(key, name, 1).unwrap();
        assert_eq!(read_string(key, name), None);
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key) }.ok().unwrap();
    }

    #[test]
    fn both_ways_write_the_same() {
        // A key of this run's own: another run of the tests at the same time
        // would delete it in the middle.
        let path = HSTRING::from(format!(r"Software\PixelPerch test $a.b {}", std::process::id()));
        let key = PCWSTR(path.as_ptr());
        let read = |name| {
            let (mut buf, mut len, mut kind) = ([0u8; 64], 64u32, REG_VALUE_TYPE(0));
            unsafe { RegGetValueW(HKEY_CURRENT_USER, key, name, RRF_RT_ANY, Some(&mut kind), Some(buf.as_mut_ptr().cast()), Some(&mut len)) }.ok().unwrap();
            (kind, buf[..len as usize].to_vec())
        };
        // Four bytes that aren't a number stay bytes.
        for (kind, v) in [(REG_DWORD, vec![1, 0, 0, 0]), (REG_DWORD, vec![0, 0, 0, 0x80]), (REG_BINARY, vec![0x43, 0, 0xFF, 1]), (REG_BINARY, vec![7; 43])] {
            by_reg_exe(key, w!("new way"), kind, &v).unwrap();
            assert_eq!(read(w!("new way")), (kind, v.clone()));
            write(key, w!("usual way"), kind, &v).unwrap();
            assert_eq!(read(w!("usual way")), (kind, v));
        }
        unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, key) }.ok().unwrap();
    }
}
