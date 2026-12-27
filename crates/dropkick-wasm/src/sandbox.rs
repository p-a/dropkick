use super::guest_slice;
use dropkick_core::{plugin::ModifierArg, ModifierInput};
use dropkick_plugins::{Module, Sandbox};
use std::collections::VecDeque;

#[derive(Default)]
struct Plugins {
    sandbox: Sandbox,
    // Keep an exact, small LRU. Each invocation still receives a fresh fuel-limited store.
    recent: VecDeque<(Vec<u8>, Module)>,
}
impl Plugins {
    fn module(&mut self, bytes: &[u8]) -> Result<Module, String> {
        if let Some(index) = self.recent.iter().position(|(key, _)| key == bytes) {
            let hit = self.recent.remove(index).unwrap();
            let module = hit.1.clone();
            self.recent.push_front(hit);
            return Ok(module);
        }
        let module = self.sandbox.compile(bytes)?;
        if bytes.len() <= 1024 * 1024 {
            if self.recent.len() == 4 {
                self.recent.pop_back();
            }
            self.recent.push_front((bytes.to_vec(), module.clone()));
        }
        Ok(module)
    }
}
thread_local! {static PLUGINS:RefCell<Plugins>=RefCell::new(Plugins::default());}
use std::cell::RefCell;

thread_local! { static RESULT:RefCell<Vec<u8>>=const{RefCell::new(Vec::new())}; }

/// # Safety
/// Buffers must remain readable for the indicated lengths until return.
#[no_mangle]
pub unsafe extern "C" fn dk_sandbox(
    module: *const u8,
    m: usize,
    data: *const u8,
    d: usize,
    args: *const u8,
    a: usize,
    start: u32,
) -> i32 {
    let result = PLUGINS.with_borrow_mut(|cache| -> Result<Vec<u8>, String> {
        let module = cache.module(guest_slice(module, m))?;
        let sandbox = &cache.sandbox;
        let (name, params): (Option<String>, Option<Vec<String>>) =
            serde_json::from_slice(guest_slice(args, a)).map_err(|e| e.to_string())?;
        let name = name
            .or_else(|| sandbox.probe_wasm_name(&module))
            .ok_or("Missing WASM plugin name")?;
        let Some(params) = params else {
            return Ok(name.into_bytes());
        };
        let args = params
            .into_iter()
            .map(ModifierArg::String)
            .collect::<Vec<_>>();
        sandbox.run_wasm(
            &module,
            &ModifierInput {
                name: &name,
                start_addr: start,
                bytes: guest_slice(data, d),
                blocks: &[],
                args: &args,
            },
        )
    });
    let code = i32::from(result.is_err());
    RESULT.replace(result.unwrap_or_else(String::into_bytes));
    code
}
#[no_mangle]
pub extern "C" fn dk_sandbox_ptr() -> *const u8 {
    RESULT.with(|r| r.borrow().as_ptr())
}
#[no_mangle]
pub extern "C" fn dk_sandbox_len() -> usize {
    RESULT.with(|r| r.borrow().len())
}

#[test]
fn modules_are_cached_by_bytes_and_evicted() {
    let mut p = Plugins::default();
    let bytes = |n| [0, 97, 115, 109, 1, 0, 0, 0, 0, 2, 1, n];
    for n in 65..=68 {
        p.module(&bytes(n)).unwrap();
    }
    p.module(&bytes(65)).unwrap();
    p.module(&bytes(69)).unwrap();
    assert_eq!(p.recent.len(), 4);
    assert_eq!(p.recent[1].0, bytes(65));
    assert!(!p.recent.iter().any(|(b, _)| *b == bytes(66)));
    assert!(p.module(b"invalid").is_err());
}
