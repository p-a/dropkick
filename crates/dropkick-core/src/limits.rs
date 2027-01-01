//! Resource limits shared by the preprocessor, parser and evaluator.

/// Maximum nesting of `.function` / `.macro` / `.pseudocommand` calls.
pub const MAX_CALL_DEPTH: usize = 256;
/// Maximum nesting of blocks, parentheses and `else if` chains in source.
pub const MAX_PARSE_DEPTH: usize = 256;
/// Maximum height of a single expression tree (`1+1+1+...` nests one level per operator).
pub const MAX_EXPR_HEIGHT: usize = 1_000;
/// Maximum combined statement + expression nesting while evaluating.
/// The WASM host stack is fixed (about 1 MB in browsers), so it gets a lower limit.
#[cfg(not(target_arch = "wasm32"))]
pub const MAX_EVAL_DEPTH: usize = 20_000;
#[cfg(target_arch = "wasm32")]
pub const MAX_EVAL_DEPTH: usize = 1_200;

pub const MAX_FILL_COUNT: i64 = 4 * 1024 * 1024;
pub const MAX_LIST_SIZE: usize = 4 * 1024 * 1024;
pub const MAX_FORMAT_WIDTH: usize = 256;
/// Maximum length in bytes of a single script string.
pub const MAX_STRING_LEN: usize = 16 * 1024 * 1024;
/// Maximum iterations of one `.for` / `.while` loop.
pub const MAX_LOOP_ITERATIONS: usize = 1_000_000;
/// Maximum loop iterations in one assembler pass, across all (nested) loops.
pub const MAX_PASS_ITERATIONS: usize = 50_000_000;
/// Maximum bytes emitted in one assembler pass.
pub const MAX_PASS_BYTES: usize = 64 * 1024 * 1024;
/// Highest address accepted by `*=` (cartridge images may exceed 64 KiB).
pub const MAX_ADDRESS: i64 = 0xff_ffff;
/// Diagnostics kept per run; a bad expression in a big loop repeats the same error.
pub const MAX_DIAGNOSTICS: usize = 200;

/// Label scopes kept at one time. Loop iterations without labels do not count.
pub const MAX_SCOPES: usize = 500_000;
/// Maximum nesting of namespaces and labelled scopes.
pub const MAX_NAMED_DEPTH: usize = 512;
/// Largest single output file.
pub const MAX_OUTPUT_BYTES: usize = 16 * 1024 * 1024;
/// Imported files per build, and their total size. Files that import each other twice would
/// otherwise double the work at every level.
pub const MAX_IMPORTS: usize = 10_000;
pub const MAX_SOURCE_BYTES: usize = 16 * 1024 * 1024;
/// Entries kept in the table of source lines and addresses.
pub const MAX_LINE_ENTRIES: usize = 1_000_000;
/// Longest message kept in a diagnostic.
pub const MAX_MESSAGE_LEN: usize = 2_000;
/// Maximum nesting of `CmdArgument` values.
pub const MAX_CMD_ARG_DEPTH: usize = 16;
/// Approximate memory a program may hold on to while assembling.
pub const MAX_MEMORY: usize = 512 * 1024 * 1024;

/// Run `f`, growing the native stack first when it is nearly used up.
#[inline]
pub fn with_stack<R>(f: impl FnOnce() -> R) -> R {
    #[cfg(not(target_arch = "wasm32"))]
    {
        stacker::maybe_grow(256 * 1024, 4 * 1024 * 1024, f)
    }
    #[cfg(target_arch = "wasm32")]
    {
        f()
    }
}

/// Like `with_stack`, for code that calls itself with a `depth` one higher each time. The space
/// that is kept free is enough for several levels, so most of them can do without the check.
/// Debug builds use far more stack for a level.
#[inline]
pub fn with_stack_at<R>(depth: usize, f: impl FnOnce() -> R) -> R {
    if cfg!(debug_assertions) || depth & 7 == 0 {
        with_stack(f)
    } else {
        f()
    }
}
