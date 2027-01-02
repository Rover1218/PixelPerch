//! Unpacks what build.rs packed with Windows' own compression (cabinet.dll,
//! LZMS): the translations take a sixth of the room that way.

use std::ffi::c_void;

#[link(name = "cabinet", kind = "raw-dylib")]
unsafe extern "system" {
    fn CreateDecompressor(algorithm: u32, allocation: *const c_void, handle: *mut isize) -> i32;
    fn Decompress(handle: isize, data: *const u8, size: usize, out: *mut u8, room: usize, written: *mut usize) -> i32;
    fn CloseDecompressor(handle: isize) -> i32;
}

const LZMS: u32 = 5;

pub fn unpack(packed: &[u8]) -> Option<Vec<u8>> {
    let (mut handle, mut size) = (0isize, 0usize);
    // SAFETY: the sizes given are those of the buffers.
    unsafe {
        if CreateDecompressor(LZMS, std::ptr::null(), &mut handle) == 0 {
            return None;
        }
        // Without room it says how much it needs.
        Decompress(handle, packed.as_ptr(), packed.len(), std::ptr::null_mut(), 0, &mut size);
        let mut out = vec![0u8; size];
        let done = size > 0 && Decompress(handle, packed.as_ptr(), packed.len(), out.as_mut_ptr(), size, &mut size) != 0;
        CloseDecompressor(handle);
        out.truncate(size);
        done.then_some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_language_comes_out_as_it_went_in() {
        use crate::i18n::{Lang, keys, parse, table};
        for lang in Lang::ALL.into_iter().filter(|l| *l != Lang::En) {
            assert_eq!(*table(lang), parse(&lang.file()), "{}", lang.native_name());
        }
        assert_eq!(keys().lines().count(), table(Lang::De).len(), "one line for each text");
        let packed = include_bytes!(concat!(env!("OUT_DIR"), "/de.packed"));
        assert!(packed.len() * 4 < include_bytes!("lang/de.txt").len());
        assert_eq!(unpack(b"not packed at all"), None);
    }
}
