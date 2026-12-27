//! Example Dropkick WASM Modifier Plugin (ABI v1):
//! 6502-friendly RLE cruncher paired with `rle_decrunch.lib` (~50-byte C64 decruncher).
//!
//! Stream format:
//!   - `$00`           : end of stream
//!   - `$01..=$7F`     : copy the next `N` literal bytes (`1..=127`)
//!   - `$82..=$FF`     : repeat the next single byte `(N & $7F)` times (`2..=127`)
//!
//! Optional arg 0: `"header"` to prepend the 2-byte little-endian uncompressed length.

use std::cell::RefCell;

const PLUGIN_NAME: &[u8] = b"RleCrunch";

thread_local! {
    static OUTPUT: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
    static ERROR: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

#[no_mangle]
pub extern "C" fn dk_plugin_name_ptr() -> u32 {
    PLUGIN_NAME.as_ptr() as u32
}

#[no_mangle]
pub extern "C" fn dk_plugin_name_len() -> u32 {
    PLUGIN_NAME.len() as u32
}

#[no_mangle]
pub extern "C" fn dk_plugin_alloc(len: u32) -> u32 {
    let mut buf = Vec::<u8>::with_capacity(len as usize);
    let ptr = buf.as_mut_ptr();
    std::mem::forget(buf);
    ptr as u32
}

///
/// # Safety
/// The pointer and length must match a live allocation from this module. Free it only once.
#[no_mangle]
pub unsafe extern "C" fn dk_plugin_free(ptr: u32, len: u32) {
    if ptr != 0 && len > 0 {
        drop(Vec::from_raw_parts(ptr as *mut u8, 0, len as usize));
    }
}

///
/// # Safety
/// Each nonempty input buffer must be readable for its stated length for the entire call.
#[no_mangle]
pub unsafe extern "C" fn dk_plugin_modify(
    in_ptr: u32,
    in_len: u32,
    args_ptr: u32,
    args_len: u32,
    _start_addr: u32,
) -> i32 {
    let input = if in_len == 0 || in_ptr == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(in_ptr as *const u8, in_len as usize)
    };
    let args_bytes = if args_len == 0 || args_ptr == 0 {
        &[]
    } else {
        std::slice::from_raw_parts(args_ptr as *const u8, args_len as usize)
    };
    let args_str = std::str::from_utf8(args_bytes).unwrap_or("");
    let include_header = args_str
        .lines()
        .any(|l| l.trim().eq_ignore_ascii_case("header"));

    let mut out = Vec::new();
    if include_header {
        let len16 = (input.len() & 0xffff) as u16;
        out.push((len16 & 0xff) as u8);
        out.push((len16 >> 8) as u8);
    }

    rle_compress(input, &mut out);
    out.push(0x00); // $00 = end-of-stream marker

    OUTPUT.with(|o| *o.borrow_mut() = out);
    0
}

#[no_mangle]
pub extern "C" fn dk_plugin_out_ptr() -> u32 {
    OUTPUT.with(|o| o.borrow().as_ptr() as u32)
}

#[no_mangle]
pub extern "C" fn dk_plugin_out_len() -> u32 {
    OUTPUT.with(|o| o.borrow().len() as u32)
}

#[no_mangle]
pub extern "C" fn dk_plugin_err_ptr() -> u32 {
    ERROR.with(|e| e.borrow().as_ptr() as u32)
}

#[no_mangle]
pub extern "C" fn dk_plugin_err_len() -> u32 {
    ERROR.with(|e| e.borrow().len() as u32)
}

fn rle_compress(input: &[u8], out: &mut Vec<u8>) {
    let mut i = 0usize;
    let n = input.len();
    let mut literals: Vec<u8> = Vec::new();

    let flush_literals = |lits: &mut Vec<u8>, dst: &mut Vec<u8>| {
        let mut off = 0;
        while off < lits.len() {
            let chunk = (lits.len() - off).min(127);
            dst.push(chunk as u8);
            dst.extend_from_slice(&lits[off..off + chunk]);
            off += chunk;
        }
        lits.clear();
    };

    while i < n {
        let b = input[i];
        let mut run = 1usize;
        while i + run < n && input[i + run] == b && run < 127 {
            run += 1;
        }
        if run >= 3 {
            flush_literals(&mut literals, out);
            out.push(0x80 | (run as u8));
            out.push(b);
            i += run;
        } else {
            literals.push(b);
            i += 1;
        }
    }
    flush_literals(&mut literals, out);
}
