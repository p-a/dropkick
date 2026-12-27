// Original Dropkick example: LoadPicture() multicolor sprite conversion
// Converts `dropkick_sprite.png` (48x21 = four 24x21 C64 multicolor frames)
// at assemble time using pure-Rust PNG decoding (works on native and WASM).
// Animates a bouncing cartoon character with squash, stretch, and rebound!

BasicUpstart2(start)

.var palette = List().add($000000, $352879, $70a4b2, $ffffff)
.var sheet   = LoadPicture("dropkick_sprite.png", palette)

// This sheet stores one pixel per color pair. getMulticolorByte expects
// doubled pixels, so pack four adjacent samples from the compact sheet.
.function packedByte(xByte, y) {
    .var result = 0
    .for (var i = 0; i < 4; i++) {
        .var rgb = sheet.getPixel(xByte * 4 + i, y)
        .for (var j = 0; j < 4; j++) {
            .if (palette.get(j) == rgb) {
                .eval result = (result << 2) | j
            }
        }
    }
    .return result
}

.const SPRITE_BASE = $2000
.const SPRITE_PTR  = $07f8
.const NUM_FRAMES  = 4
.const FLOOR_Y     = 196

        * = $1000 "Main"
start:
        sei
        // Clear screen to dark background with a subtle horizon floor line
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
        lda #DARK_GRAY
        sta $d800,x
        sta $d900,x
        sta $da00,x
        sta $dae8,x
        inx
        bne !clr-

        // Draw a simple floor line on row 20
        ldx #39
        lda #$40
!floor:
        sta $0400 + 20 * 40,x
        dex
        bpl !floor-

        // Configure multicolor hardware sprite 0 (double-sized for crisp visibility)
        lda #$01
        sta $d015               // Enable sprite 0
        sta $d01c               // Multicolor mode for sprite 0
        sta $d017               // Double height
        sta $d01d               // Double width
        lda #BLUE
        sta $d025               // Multicolor 0 (outline/shadow)
        lda #WHITE
        sta $d026               // Multicolor 1 (highlight/eyes)
        lda #CYAN
        sta $d027               // Sprite 0 main color

        lda #$00
        sta $d010               // Sprite X MSB = 0
        lda #160
        sta $d000               // Centered horizontally

        // Main 50 Hz raster-synced bounce loop
mainLoop:
        lda #$fa
!waitRaster:
        cmp $d012
        bne !waitRaster-
!waitLeave:
        cmp $d012
        beq !waitLeave-

        // Advance bounce cycle (64 frames per bounce)
        inc phase
        lda phase
        and #$3f
        tax

        // Update sprite Y position from parabolic gravity arc
        lda bounceY,x
        sta $d001

        // Pick cartoon squash/stretch frame based on phase in the bounce arc:
        //   0..3, 60..63 : impact squash (frame 2)
        //   4..10        : springy rebound (frame 3)
        //   11..20, 44..59: high-speed stretch (frame 1)
        //   21..43       : hang-time apex (frame 0)
        lda frameLut,x
        clc
        adc #(SPRITE_BASE / 64)
        sta SPRITE_PTR

        // Gentle horizontal drift across screen
        lda phase
        tax
        lda driftX,x
        sta $d000

        jmp mainLoop

phase:
        .byte 0

        .align $100
// Parabolic gravity bounce arc (64 steps: 0 = floor impact, 32 = apex)
bounceY:
        .for (var i = 0; i < 64; i++) {
            .var t = (i - 32) / 32.0             // -1.0 .. +1.0
            .var y = round(FLOOR_Y - 104 * (1.0 - t * t))
            .byte y
        }

// Squash-and-stretch frame selector matching each point of the arc
frameLut:
        .for (var i = 0; i < 64; i++) {
            .if (i <= 3 || i >= 60) {
                .byte 2                          // Squash on floor contact
            } else {
                .if (i <= 10) {
                    .byte 3                          // Rebound upward
                } else {
                    .if (i <= 20 || i >= 44) {
                        .byte 1                          // Mid-air vertical stretch
                    } else {
                        .byte 0                          // Round hang-time at apex
                    }
                }
            }
        }

        .align $100
driftX:
        .fill 256, round(152 + 72 * sin(toRadians(i * 360 / 256)))

// Convert all 4 multicolor sprite frames directly from `dropkick_sprite.png`
        * = SPRITE_BASE "Sprites"
        .for (var f = 0; f < NUM_FRAMES; f++) {
            .for (var y = 0; y < 21; y++) {
                .for (var xb = 0; xb < 3; xb++) {
                    .byte packedByte(f * 3 + xb, y)
                }
            }
            .byte 0                              // 64th padding byte per hardware sprite
        }
