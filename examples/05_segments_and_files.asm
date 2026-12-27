// Original Dropkick example: Segments, .pseudopc relocation, and .file outputs
// Demonstrates organizing code/data into named segments, relocating a routine
// into zero page ($0080) with `.pseudopc`, and emitting both a combined `.prg`
// and a raw `.bin` data artifact in a single build.
//
// Build:
//   dropkick examples/05_segments_and_files.asm -odir build -showmem

.segmentdef Code      [start=$0810]
.segmentdef ZpRoutine [start=$0900]
.segmentdef Data      [start=$1000]

.file [name="segments_demo.prg", segments="Default,Code,ZpRoutine,Data"]
.file [name="palette_data.bin",  type="bin", segments="Data"]

BasicUpstart2(start)

        .segment Code
start:
        sei
        // Copy the relocated ZP routine from its storage address ($0900) to $0080
        ldx #zpCodeEnd - zpCode - 1
!copy:
        lda zpCodeStore,x
        sta zpCode,x
        dex
        bpl !copy-

        // Clear screen and print title from Data segment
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

        ldx #titleEnd - title - 1
!msg:
        lda title,x
        sta $0400 + 12 * 40 + 4,x
        dex
        bpl !msg-

        // Jump into our relocated zero-page routine!
        jmp zpCode

        .segment ZpRoutine
zpCodeStore:
        .pseudopc $0080 {
zpCode:
        lda #$fa
!wait:
        cmp $d012
        bne !wait-
!leave:
        cmp $d012
        beq !leave-
        inc frameDiv
        lda frameDiv
        and #$0f
        bne zpCode
        ldx colorIdx
        lda paletteTable,x
        sta $d020
        lda #BLACK
        sta $d021
        inc colorIdx
        lda colorIdx
        and #$07
        sta colorIdx
        jmp zpCode
frameDiv:
        .byte 0
colorIdx:
        .byte 0
zpCodeEnd:
        }

.assert "ZP routine fits in 64 bytes", zpCodeEnd - zpCode <= 64, true

        .segment Data
title:
        .text "segments + .pseudopc + .file ok!"
titleEnd:

paletteTable:
        .byte BLUE, PURPLE, LIGHT_BLUE, CYAN, LIGHT_GREEN, CYAN, LIGHT_BLUE, PURPLE
