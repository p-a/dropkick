// Original Dropkick example: External CLI `.modify` plugin (stdin -> stdout)
// Encodes a message at assemble time using `examples/scripts/xor_pack.py`
// and decodes it on the C64 with a tiny 6502 routine.
//
// Build:
//   dropkick examples/07_cli_plugin.asm \
//     -plugin 'XorPack=python3 examples/scripts/xor_pack.py' \
//     -o xor_demo.prg -showmem

BasicUpstart2(start)

        * = $1000 "Main"
start:
        lda #BLACK
        sta $d020
        sta $d021

        ldx #$00
!clr:
        lda #' '
        sta $0400,x
        sta $0500,x
        sta $0600,x
        sta $06e8,x
        lda #LIGHT_GREEN
        sta $d800,x
        sta $d900,x
        sta $da00,x
        sta $dae8,x
        inx
        bne !clr-

        // Format produced by xor_pack.py: [key, len, payload[0..len-1]]
        lda encodedMsg          // key byte
        sta xorKey
        ldy encodedMsg + 1      // length byte
        ldx #$00
!decode:
        lda encodedMsg + 2,x
        eor xorKey: #$00        // inline SMC patches the immediate key byte
        sta $0400 + 12 * 40 + 4,x
        inx
        dey
        bne !decode-
        jmp *

encodedMsg:
        .modify XorPack($5a) {
            .text "decoded by 6502 from cli plugin!"
        }
afterEncoded:

.assert "Header + 32-byte payload", afterEncoded - encodedMsg, 34
