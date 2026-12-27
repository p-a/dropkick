// Original Dropkick example: Ultimate 64 hardware detection & REU/UCI demo
// Imports `libs/u64.lib` to probe for the Ultimate Command Interface ($df1d)
// and REU DMA controller ($df00-$df0a). Runs safely on both a real Ultimate 64
// and standard C64 / VICE (`x64sc` with or without `-reu`).
//
// Deploy directly to an Ultimate 64:
//   dropkick examples/08_ultimate64_hardware.asm --u64 192.168.1.64

#import "../libs/u64.lib"

BasicUpstart2(start)

.macro PrintLine(row, col, textAddr, color) {
        ldx #$00
!loop:
        lda textAddr,x
        beq !done+
        sta $0400 + row * 40 + col,x
        lda #color
        sta $d800 + row * 40 + col,x
        inx
        bne !loop-
!done:
}

        * = $1000 "Main"
start:
        sei
        lda #BLUE
        sta $d020
        lda #BLACK
        sta $d021

        // Clear screen
        ldx #$00
!clr:
        lda #' '
        sta $0400,x
        sta $0500,x
        sta $0600,x
        sta $06e8,x
        lda #LIGHT_GRAY
        sta $d800,x
        sta $d900,x
        sta $da00,x
        sta $dae8,x
        inx
        bne !clr-

        PrintLine(3, 4, msgHeader, WHITE)
        PrintLine(4, 4, msgRule, CYAN)
        PrintLine(7, 4, msgUciLabel, LIGHT_GRAY)
        PrintLine(9, 4, msgReuLabel, LIGHT_GRAY)

        // 1. Detect Ultimate Command Interface: $df1d returns $c9 (or $49 if IRQ pending)
        lda UCI_ID
        and #UCI_ID_MASK
        cmp #UCI_ID_SIGNATURE
        bne !noUci+
        PrintLine(7, 22, msgDetected, LIGHT_GREEN)
        jmp !checkReu+
!noUci:
        PrintLine(7, 22, msgNotFound, YELLOW)

        // 2. Detect REU DMA controller by testing whether $df02/$df03 latch values
!checkReu:
        lda #$5a
        sta REU_C64_LO
        lda #$a5
        sta REU_C64_HI
        lda REU_C64_LO
        cmp #$5a
        beq !hiCheck+
        jmp !noReu+
!hiCheck:
        lda REU_C64_HI
        cmp #$a5
        beq !reuFound+
        jmp !noReu+
!reuFound:

        // REU present: round-trip a 16-byte buffer through REU address $000000
        ReuCopyToReu(reuTestSrc, $000000, 16)
        ReuCopyFromReu($0400 + 13 * 40 + 4, $000000, 16)
        PrintLine(9, 22, msgDetected, LIGHT_GREEN)
        PrintLine(11, 4, msgReuOk, CYAN)
        jmp !halt+
!noReu:
        PrintLine(9, 22, msgNotFound, YELLOW)

!halt:
        PrintLine(17, 4, msgFooter, DARK_GRAY)
        jmp *

msgHeader:   .text "dropkick - ultimate 64 probe"; .byte 0
msgRule:     .text "----------------------------"; .byte 0
msgUciLabel: .text "uci ($df1d)     :";            .byte 0
msgReuLabel: .text "reu ($df00-$0a) :";            .byte 0
msgDetected: .text "detected!";                    .byte 0
msgNotFound: .text "not present";                  .byte 0
msgReuOk:    .text "reu dma round-trip verified:"; .byte 0
msgFooter:   .text "tip: dropkick file.asm --u64 ip"; .byte 0

reuTestSrc:  .text "reu dma ok!     "
