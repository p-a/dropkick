//! One bounded interpreter for native and browser hosts.
use dropkick_core::{plugin::checked_args_payload, ModifierInput};
pub use wasmi::Module;
use wasmi::{Config, Engine, Linker, Store, StoreLimits, StoreLimitsBuilder};

/// Fuel budget per WASM plugin call (prevents infinite-loop DoS in untrusted `.wasm` plugins).
const WASM_PLUGIN_FUEL: u64 = 500_000_000;
const WASM_PROBE_FUEL: u64 = 10_000_000;
/// Maximum linear memory a `.wasm` plugin may allocate (64 MiB).
const WASM_MAX_MEMORY_BYTES: usize = 64 * 1024 * 1024;
/// Maximum output buffer size a `.wasm` plugin may return (16 MiB).
pub const WASM_MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;

pub struct Sandbox {
    engine: Engine,
}
impl Default for Sandbox {
    fn default() -> Self {
        let mut cfg = Config::default();
        cfg.consume_fuel(true);
        Self {
            engine: Engine::new(&cfg),
        }
    }
}
impl Sandbox {
    pub fn compile(&self, bytes: &[u8]) -> Result<Module, String> {
        if bytes.len() > WASM_MAX_OUTPUT_BYTES {
            return Err("Plugin exceeds 16 MiB".into());
        }
        Module::new(&self.engine, bytes).map_err(|e| e.to_string())
    }
    fn new_limited_store(&self, fuel: u64) -> Result<Store<StoreLimits>, String> {
        let limits = StoreLimitsBuilder::new()
            .memory_size(WASM_MAX_MEMORY_BYTES)
            .table_elements(10_000)
            .instances(10)
            .build();
        let mut store = Store::new(&self.engine, limits);
        store.limiter(|lim| lim);
        store
            .set_fuel(fuel)
            .map_err(|e| format!("Failed to configure WASM fuel: {e}"))?;
        Ok(store)
    }

    pub fn probe_wasm_name(&self, module: &Module) -> Option<String> {
        let mut store = self.new_limited_store(WASM_PROBE_FUEL).ok()?;
        let linker = Linker::<StoreLimits>::new(&self.engine);
        let instance = linker
            .instantiate(&mut store, module)
            .ok()?
            .start(&mut store)
            .ok()?;
        let mem = instance.get_memory(&store, "memory")?;
        let ptr_fn = instance
            .get_typed_func::<(), u32>(&store, "dk_plugin_name_ptr")
            .ok()?;
        let len_fn = instance
            .get_typed_func::<(), u32>(&store, "dk_plugin_name_len")
            .ok()?;
        let ptr = ptr_fn.call(&mut store, ()).ok()? as usize;
        let len = len_fn.call(&mut store, ()).ok()? as usize;
        if len > 256 {
            return None;
        }
        let data = mem.data(&store);
        let slice = data.get(ptr..ptr.checked_add(len)?)?;
        String::from_utf8(slice.to_vec())
            .ok()
            .filter(|s| !s.is_empty())
    }

    pub fn run_wasm(&self, module: &Module, input: &ModifierInput<'_>) -> Result<Vec<u8>, String> {
        let mut store = self.new_limited_store(WASM_PLUGIN_FUEL)?;
        let linker = Linker::<StoreLimits>::new(&self.engine);
        let instance = linker
            .instantiate(&mut store, module)
            .map_err(|e| format!("WASM plugin '{}' instantiate error: {e}", input.name))?
            .start(&mut store)
            .map_err(|e| format!("WASM plugin '{}' start error: {e}", input.name))?;

        let mem = instance
            .get_memory(&store, "memory")
            .ok_or_else(|| format!("WASM plugin '{}' missing exported 'memory'", input.name))?;
        let alloc_fn = instance
            .get_typed_func::<u32, u32>(&store, "dk_plugin_alloc")
            .map_err(|_| {
                format!(
                    "WASM plugin '{}' missing exported 'dk_plugin_alloc(u32) -> u32'",
                    input.name
                )
            })?;
        let modify_fn = instance
            .get_typed_func::<(u32, u32, u32, u32, u32), i32>(&store, "dk_plugin_modify")
            .map_err(|_| {
                format!(
                    "WASM plugin '{}' missing exported 'dk_plugin_modify(u32, u32, u32, u32, u32) -> i32'",
                    input.name
                )
            })?;
        let out_ptr_fn = instance
            .get_typed_func::<(), u32>(&store, "dk_plugin_out_ptr")
            .map_err(|_| {
                format!(
                    "WASM plugin '{}' missing exported 'dk_plugin_out_ptr() -> u32'",
                    input.name
                )
            })?;
        let out_len_fn = instance
            .get_typed_func::<(), u32>(&store, "dk_plugin_out_len")
            .map_err(|_| {
                format!(
                    "WASM plugin '{}' missing exported 'dk_plugin_out_len() -> u32'",
                    input.name
                )
            })?;

        let in_len = u32::try_from(input.bytes.len())
            .map_err(|_| format!("Input too large for WASM plugin '{}'", input.name))?;
        let in_ptr = if in_len > 0 {
            let p = alloc_fn
                .call(&mut store, in_len)
                .map_err(|e| format!("WASM plugin '{}' alloc failed: {e}", input.name))?;
            mem.write(&mut store, p as usize, input.bytes)
                .map_err(|e| format!("WASM plugin '{}' memory write failed: {e}", input.name))?;
            p
        } else {
            0
        };

        let args_bytes = checked_args_payload(input.args)?;
        let args_len = u32::try_from(args_bytes.len())
            .map_err(|_| format!("Args too large for WASM plugin '{}'", input.name))?;
        let args_ptr = if args_len > 0 {
            let p = alloc_fn
                .call(&mut store, args_len)
                .map_err(|e| format!("WASM plugin '{}' args alloc failed: {e}", input.name))?;
            mem.write(&mut store, p as usize, &args_bytes)
                .map_err(|e| format!("WASM plugin '{}' args write failed: {e}", input.name))?;
            p
        } else {
            0
        };

        let rc = modify_fn
            .call(
                &mut store,
                (in_ptr, in_len, args_ptr, args_len, input.start_addr),
            )
            .map_err(|e| format!("WASM plugin '{}' trapped: {e}", input.name))?;

        if rc != 0 {
            let err_msg = (|| {
                let eptr = instance
                    .get_typed_func::<(), u32>(&store, "dk_plugin_err_ptr")
                    .ok()?
                    .call(&mut store, ())
                    .ok()? as usize;
                let elen = instance
                    .get_typed_func::<(), u32>(&store, "dk_plugin_err_len")
                    .ok()?
                    .call(&mut store, ())
                    .ok()? as usize;
                let elen = elen.min(4096);
                let slice = mem.data(&store).get(eptr..eptr.checked_add(elen)?)?;
                String::from_utf8(slice.to_vec()).ok()
            })()
            .unwrap_or_else(|| format!("returned error code {rc}"));
            return Err(format!("WASM plugin '{}' failed: {err_msg}", input.name));
        }

        let out_ptr = out_ptr_fn
            .call(&mut store, ())
            .map_err(|e| format!("WASM plugin '{}' out_ptr failed: {e}", input.name))?
            as usize;
        let out_len = out_len_fn
            .call(&mut store, ())
            .map_err(|e| format!("WASM plugin '{}' out_len failed: {e}", input.name))?
            as usize;

        if out_len > WASM_MAX_OUTPUT_BYTES {
            return Err(format!(
                "WASM plugin '{}' output ({out_len} bytes) exceeds safety limit ({WASM_MAX_OUTPUT_BYTES})",
                input.name
            ));
        }

        let mut out = vec![0u8; out_len];
        if out_len > 0 {
            mem.read(&store, out_ptr, &mut out)
                .map_err(|e| format!("WASM plugin '{}' memory read failed: {e}", input.name))?;
        }
        Ok(out)
    }
}
