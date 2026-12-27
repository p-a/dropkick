/// Standard built-in C64 BASIC upstart macros (standard C64 `10 SYS xxxx` stub format).
pub const AUTOINCLUDE_SOURCE: &str = r#"
.macro BasicUpstart(address) {
    .word upstartEnd
    .word 10
    .byte $9e
    .text toIntString(address)
    .byte 0
upstartEnd:
    .word 0
}

.macro BasicUpstart2(address) {
    * = $0801 "Basic"
    .word upstartEnd
    .word 10
    .byte $9e
    .text toIntString(address)
    .byte 0
upstartEnd:
    .word 0
    * = $080e "Basic End"
}
"#;

/// 5.25 debug XML refers to the bundled jar's macro source, while the
/// embedding API refers to the smaller built-in source above.
pub(crate) fn debug_location(line: usize) -> (usize, usize, usize) {
    let source_line = match line {
        3..=9 => line + 35,
        14..=20 => line + 42,
        _ => line,
    };
    let column = match source_line {
        38 | 41 | 42 | 56 | 59 | 60 => 2,
        _ => 5,
    };
    (source_line, column, column + 4)
}
