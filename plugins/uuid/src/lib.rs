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

fn hex_nibble(n: u8) -> u8 {
    match n & 0x0F {
        0..=9 => b'0' + (n & 0x0F),
        v => b'a' + (v - 10),
    }
}

fn format_uuid_v4(mut r: [u8; 16], out: &mut [u8; 36]) {
    r[6] = (r[6] & 0x0F) | 0x40;
    r[8] = (r[8] & 0x3F) | 0x80;
    let mut j = 0;
    for i in 0..16 {
        if i == 4 || i == 6 || i == 8 || i == 10 {
            out[j] = b'-';
            j += 1;
        }
        out[j] = hex_nibble(r[i] >> 4);
        out[j + 1] = hex_nibble(r[i]);
        j += 2;
    }
}

fn encode_uuid_cbor(key: u8, uuid: &[u8; 36], out: &mut [u8]) -> usize {
    out[0] = 0xA1;
    out[1] = 0x61;
    out[2] = key;
    out[3] = 0x78;
    out[4] = 36;
    out[5..41].copy_from_slice(uuid);
    41
}

#[no_mangle]
pub extern "C" fn plugin_abi_version() -> i32 {
    1
}

#[no_mangle]
pub extern "C" fn plugin_init(_input_len: i32) -> i64 {
    let mut buf = [0u8; 128];
    let req = [0xA1u8, 0x61, b'n', 0x10];
    let reply_len = unsafe { plugin_host_call(OP_RANDOM_BYTES, req.as_ptr() as i32, req.len() as i32) };
    let mut raw = [0u8; 16];
    if reply_len > 0 {
        let n = (reply_len as usize).min(buf.len());
        let got = unsafe { plugin_host_reply(buf.as_mut_ptr() as i32, n as i32) } as usize;
        let mut k = 0;
        while k + 17 <= got {
            if buf[k] == 0x50 {
                raw.copy_from_slice(&buf[k + 1..k + 17]);
                break;
            }
            k += 1;
        }
    }
    let mut uuid = [0u8; 36];
    format_uuid_v4(raw, &mut uuid);

    let n1 = encode_uuid_cbor(b't', &uuid, &mut buf);
    unsafe { plugin_host_call(OP_CLIP_WRITE, buf.as_ptr() as i32, n1 as i32) };
    let n2 = encode_uuid_cbor(b'm', &uuid, &mut buf);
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
