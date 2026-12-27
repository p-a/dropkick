// Original Dropkick example: RLE-crunched 1000-byte C64 screen using the
// portable `rle_cruncher.wasm` plugin + 6502 decruncher (`rle_decrunch.lib`).
//
// Build:
//   dropkick examples/03_rle_crunch.asm \
//     -plugin target/wasm32-unknown-unknown/release/rle_cruncher.wasm \
//     -o screen_demo.prg -showmem

#import "../plugins/rle-cruncher/rle_decrunch.lib"

BasicUpstart2(start)

        * = $1000 "Main"
start:
        lda #BLACK
        sta $d020
        sta $d021
        RleDecrunch(crunchedScreen, $0400, $fb)
        jmp *

        EmitRleDecruncher($fb)

crunchedScreen:
        .modify RleCrunch() {
            // 25 rows x 40 columns of C64 screen codes (1000 bytes -> ~70 bytes crunched!)
            .for (var row = 0; row < 25; row++) {
                .if (row == 0 || row == 24) {
                    .fill 40, $40               // top/bottom horizontal bar
                } .else .if (row == 12) {
                    .byte $5d
                    .fill 10, ' '
                    .text "dropkick + wasm!"
                    .fill 12, ' '
                    .byte $5d
                } .else {
                    .byte $5d
                    .fill 38, ' '
                    .byte $5d
                }
            }
        }
afterCrunched:
