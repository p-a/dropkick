// Original Dropkick example: Cycle-exact PAL C64 intro
//   - Hardware double-IRQ stabilizer ($fffe/$ffff, 0-cycle jitter)
//   - 8-scanline unrolled badline-aware raster kernel ($d020 + $d021)
//   - 3 shaded rasterbars using Merri's Enhanced C64 Palette ramps
//   - Smooth 1-pixel hardware $d016 horizontal scroller (38-col mode)
//   - "Raster Heroes" SID music (composed with Phase 64) via LoadSid()

.var music = LoadSid("raster_heroes.sid")

BasicUpstart2(start)

.const BORDER     = $d020
.const BG         = $d021
.const IRQ_LINE   = $2c                  // Top border (safely above first badline $33)
.const BAR_LINES  = 17                   // Height of each shaded rasterbar in scanlines
.const NUM_LINES  = 200                  // Active display scanlines ($30..$f7 = 25 rows)
.const SCROLL_ROW = $0400 + 12 * 40      // Middle text row for hardware scroller

// Emit an exact N-cycle delay (N == 0 or N >= 2).
// Note: must sit inside a single 256-byte page so the `bne` never crosses a page.
.macro WaitCycles(n) {
    .var rem = n
    .if (rem >= 11) {
        .var k = floor((rem - 1) / 5)
        .eval rem = rem - (5 * k + 1)
        .if (rem == 1) {
            .eval k = k - 1
            .eval rem = 6
        }
        ldy #k
    !delay:
        dey
        bne !delay-
    }
    .if ((rem & 1) == 1) {
        bit $ea                 // 3 cycles (preserves A, X, Y)
        .eval rem = rem - 3
    }
    .for (var j = 0; j < rem / 2; j++) {
        nop                     // 2 cycles each
    }
}

// Draw a BAR_LINES-tall bar at Y-offset `barY` (in A) using palette table `palette`.
.macro DrawBar(palette) {
        tax
        ldy #$00
!draw:
        lda palette,y
        sta lineColor,x
        inx
        iny
        cpy #BAR_LINES
        bne !draw-
}

// Erase a BAR_LINES-tall bar at previous Y-offset `prevAddr`.
.macro EraseBar(prevAddr) {
        ldx prevAddr
        ldy #BAR_LINES
        lda #BLACK
!erase:
        sta lineColor,x
        inx
        dey
        bne !erase-
}

        * = music.location "Music"
        .fill music.size, music.getData(i)

        * = $2000 "Main"
start:
        sei
        // Disable CIA 1 & CIA 2 interrupts and acknowledge any pending flags
        lda #$7f
        sta $dc0d
        sta $dd0d
        lda $dc0d
        lda $dd0d

        // Bank out BASIC & Kernal ROMs (I/O visible at $d000-$dfff, RAM at $e000-$ffff)
        lda #$35
        sta $01

        // Clear screen and color RAM (WHITE text on row 12 for scroller)
        ldx #$00
!clr:
        lda #' '
        sta $0400,x
        sta $0500,x
        sta $0600,x
        sta $06e8,x
        lda #WHITE
        sta $d800,x
        sta $d900,x
        sta $da00,x
        sta $dae8,x
        inx
        bne !clr-

        // Clear raster color buffer to BLACK
        ldx #$00
        lda #BLACK
!clrCol:
        sta lineColor,x
        inx
        bne !clrCol-

        // Initialize "Raster Heroes" SID tune
        lda #music.startSong - 1
        ldx #$00
        ldy #$00
        jsr music.init

        // Turn off sprites, set 38-column mode ($d016 = 7) and normal 25-row text ($d011 = $1b)
        lda #$00
        sta $d015
        sta BORDER
        sta BG
        lda #$07
        sta scrollX
        sta $d016               // 38-column mode masks incoming/outgoing scroller edges
        lda #$1b
        sta $d011
        lda #IRQ_LINE
        sta $d012
        lda #$01
        sta $d01a
        asl $d019

        // Install first-stage hardware IRQ vector
        lda #<irq1
        sta $fffe
        lda #>irq1
        sta $ffff

        cli

        // Variable-instruction main loop (26 cycles, coprime-ish jitter phases)
        // touching regular RAM (no ZP overlap with the SID player) to stress-test double-IRQ.
mainLoop:
        inc jitterTmp0          // 6 cycles
        nop                     // 2 cycles
        lda jitterTmp1          // 4 cycles
        sta jitterTmp2          // 4 cycles
        dec jitterTmp0          // 6 cycles
        nop                     // 2 cycles
        jmp mainLoop            // 3 cycles  (total = 27)

// ---------------------------------------------------------------------------
// Stage 1 & Stage 2 Double-IRQ Stabilizer (PAL 6569, 63 cycles/line)
// Page-aligned so no branch inside irq1/irq2 can cross a page boundary.
// ---------------------------------------------------------------------------
        .align $100
irq1:
        pha                     // 3
        txa                     // 2
        pha                     // 3
        tya                     // 2
        pha                     // 3

        lda #<irq2              // 2
        sta $fffe               // 4
        lda #>irq2              // 2
        sta $ffff               // 4
        inc $d012               // 6  -> trigger irq2 on IRQ_LINE + 1 ($2d)
        asl $d019               // 6  -> acknowledge IRQ_LINE ($2c)
        tsx                     // 2  -> save stack pointer for irq2
        cli                     // 2  -> allow irq2 to interrupt the NOP slide
        .for (var n = 0; n < 10; n++) {
            nop                 // 2-cycle slide: reduces 0..7 cycle jitter to 0..1
        }

irq2:
        // Entered on line $2d with only 0 or 1 cycle of jitter
        txs                     // 2  -> discard irq2 stack frame, restore irq1 SP
        ldx #$08                // 2
!stab:
        dex                     // 2 * 8
        bne !stab-              // 3 * 7 + 2 = 39 cycles total
        bit $ea                 // 3
        lda $d012               // 4  -> reads $2d (both paths)
        cmp $d012               // 4  -> reads $2d (0-cyc path) or $2e (1-cyc path)
        beq !sync+              // 3 if still $2d, 2 if already $2e -> cycle-exact!
!sync:
        // Now locked to an exact cycle on line $2e (0 cycles of jitter).
        // Advance to horizontal blank right before line $30 (line $2f, cycle 58).
        WaitCycles(113)
        ldx #$00                // 2  -> scanline index 0..199 ($30..$f7)
        jmp rowLoop             // 3  -> jump over page-alignment padding

// ---------------------------------------------------------------------------
// Cycle-exact 8-scanline unrolled kernel (25 char rows = 200 scanlines)
// Page-aligned so every loop branch stays on one page (zero extra cycles).
// With YSCROLL=3 ($d011=$1b), rowLine 3 ($33, $3b, ..., $f3) is a VIC badline.
// ---------------------------------------------------------------------------
        .align $100
rowLoop:
        .for (var rowLine = 0; rowLine < 8; rowLine++) {
            lda lineColor,x     // 4  -> cycles 58..61 of previous line
            sta BORDER          // 4  -> writes at cycle 3 of current line (hblank)
            sta BG              // 4  -> writes at cycle 7 of current line (hblank)
            inx                 // 2
            .if (rowLine == 3) {
                // Badline ($x3/$xb): VIC steals 43 cycles via BA low (cycles 12..54).
                // Total budget: 63 - 14 (above) - 43 (stolen) = 6 CPU cycles.
                WaitCycles(6)
            } .else .if (rowLine == 7) {
                // Normal line + loop tail: cpx (2) + beq (2) + jmp (3) = 7 cycles.
                // Total budget: 63 - 14 (above) - 7 (loop) = 42 CPU cycles.
                WaitCycles(42)
            } .else {
                // Normal line: 63 - 14 (above) = 49 CPU cycles.
                WaitCycles(49)
            }
        }
        cpx #NUM_LINES          // 2
        beq !done+              // 2 (not taken), 3 (taken)
        jmp rowLoop             // 3
!done:
        // Reset border & background to BLACK cleanly on line $f8 hblank (cycle 3/7)
        WaitCycles(4)
        lda #BLACK              // 2
        sta BORDER              // 4
        sta BG                  // 4

        // -------------------------------------------------------------------
        // Frame update (runs safely in bottom border, lines $f8..$137)
        // -------------------------------------------------------------------
        // 1. Update smooth 1-pixel hardware horizontal scroller
        dec scrollX
        bpl !setScroll+
        lda #$07
        sta scrollX

        // Shift row 12 left by one character
        ldx #$00
!shift:
        lda SCROLL_ROW + 1,x
        sta SCROLL_ROW,x
        inx
        cpx #39
        bne !shift-

        // Fetch next character (inline SMC pointer), wrap on $ff sentinel
!readChar:
        lda scrollPtr: scrollText
        cmp #$ff
        bne !putChar+
        lda #<scrollText
        sta scrollPtr
        lda #>scrollText
        sta scrollPtr + 1
        jmp !readChar-
!putChar:
        sta SCROLL_ROW + 39
        inc scrollPtr
        bne !setScroll+
        inc scrollPtr + 1

!setScroll:
        lda scrollX
        sta $d016               // Bits 0..2 = fine scroll, bit 3 = 0 (38 columns)

        // 2. Erase previous rasterbars and draw new sine positions
        EraseBar(prevBar0Y)
        EraseBar(prevBar1Y)
        EraseBar(prevBar2Y)

        inc barPhase

        // Bar 0: Ocean / Cool ramp (trailing)
        ldx barPhase
        lda sineY,x
        sta prevBar0Y
        DrawBar(barOcean)

        // Bar 1: Emerald / Forest ramp (middle)
        lda barPhase
        clc
        adc #28
        tax
        lda sineY,x
        sta prevBar1Y
        DrawBar(barEmerald)

        // Bar 2: Fire / Warm ramp (front)
        lda barPhase
        clc
        adc #56
        tax
        lda sineY,x
        sta prevBar2Y
        DrawBar(barFire)

        // 3. Play one PAL frame of "Raster Heroes" SID music
        jsr music.play

        // Re-arm Stage 1 IRQ for next frame
        lda #<irq1
        sta $fffe
        lda #>irq1
        sta $ffff
        lda #IRQ_LINE
        sta $d012
        asl $d019

        pla
        tay
        pla
        tax
        pla
        rti

// ---------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------
scrollX:
        .byte 7
barPhase:
        .byte 0
prevBar0Y:
        .byte 0
prevBar1Y:
        .byte 0
prevBar2Y:
        .byte 0
jitterTmp0:
        .byte 0
jitterTmp1:
        .byte 0
jitterTmp2:
        .byte 0

scrollText:
        .text "   *** dropkick ***   "
        .text "native + webassembly 6502/6510 cross-assembler written in rust!   "
        .text "zero java dependency - compiles in milliseconds!   "
        .text "kickassembler-compatible syntax, macros, scripting, loadsid, loadbinary and loadpicture   ...   "
        .text "portable wasm and cli cruncher plugins via .modify   ...   "
        .text "sandboxed and hardened for untrusted sources   ...   "
        .text "music: 'raster heroes' by phase 64   ...   "
        .text "greetings to all c64 coders and demomakers!      "
        .byte $ff

// Luminance-ordered C64 color ramps (17 scanlines each)
barOcean:
        .byte BLUE, PURPLE, PURPLE, LIGHT_BLUE, LIGHT_BLUE, CYAN, CYAN, LIGHT_GREEN
        .byte WHITE
        .byte LIGHT_GREEN, CYAN, CYAN, LIGHT_BLUE, LIGHT_BLUE, PURPLE, PURPLE, BLUE

barEmerald:
        .byte BROWN, DARK_GRAY, ORANGE, GRAY, GREEN, GREEN, LIGHT_GRAY, LIGHT_GREEN
        .byte WHITE
        .byte LIGHT_GREEN, LIGHT_GRAY, GREEN, GREEN, GRAY, ORANGE, DARK_GRAY, BROWN

barFire:
        .byte BROWN, RED, RED, ORANGE, ORANGE, LIGHT_RED, LIGHT_RED, YELLOW
        .byte WHITE
        .byte YELLOW, LIGHT_RED, LIGHT_RED, ORANGE, ORANGE, RED, RED, BROWN

        .align $100
sineY:
        .fill 256, round(91 + 82 * sin(toRadians(i * 360 / 256)))

        .align $100
lineColor:
        .fill 256, BLACK
