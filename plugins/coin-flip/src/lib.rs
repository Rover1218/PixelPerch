#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_: &PanicInfo) -> ! {
    loop {}
}

#[link(wasm_import_module = "env")]
extern "C" {
    fn plugin_host_call(op: i32, ptr: i32, len: i32) -> i32;
    fn plugin_host_reply(ptr: i32, len: i32) -> i32;
}

const OP_CLIP_WRITE: i32 = 11;
const OP_NOTIFY_TOAST: i32 = 30;
const OP_RANDOM_BYTES: i32 = 61;

fn encode_kv_text(key: u8, val: &[u8], out: &mut [u8]) -> usize {
    out[0] = 0xA1;
    out[1] = 0x61;
    out[2] = key;
    out[3] = 0x60 | (val.len() as u8);
    out[4..4 + val.len()].copy_from_slice(val);
    4 + val.len()
}

#[no_mangle]
pub extern "C" fn plugin_abi_version() -> i32 {
    1
}

#[no_mangle]
pub extern "C" fn plugin_init(_input_len: i32) -> i64 {
    let mut buf = [0u8; 64];
    let req = [0xA1u8, 0x61, b'n', 0x01];
    let reply_len = unsafe { plugin_host_call(OP_RANDOM_BYTES, req.as_ptr() as i32, req.len() as i32) };
    let mut bit = 0u8;
    if reply_len > 0 {
        let n = (reply_len as usize).min(buf.len());
        let got = unsafe { plugin_host_reply(buf.as_mut_ptr() as i32, n as i32) } as usize;
        if got > 0 {
            bit = buf[got - 1] & 1;
        }
    }
    let result: &[u8] = if bit == 0 { b"Heads" } else { b"Tails" };
    let n1 = encode_kv_text(b't', result, &mut buf);
    unsafe { plugin_host_call(OP_CLIP_WRITE, buf.as_ptr() as i32, n1 as i32) };
    let n2 = encode_kv_text(b'm', result, &mut buf);
    unsafe { plugin_host_call(OP_NOTIFY_TOAST, buf.as_ptr() as i32, n2 as i32) };
    1
}

#[no_mangle]
pub extern "C" fn plugin_update(_handle: i64, _input_len: i32) -> i32 {
    0
}

#[no_mangle]
pub extern "C" fn plugin_view(_handle: i64, _slot_id: i32) -> i32 {
    0
}
