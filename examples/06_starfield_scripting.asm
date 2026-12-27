// Original Dropkick example: Scripting engine (.struct, List, Hashtable,
// .lohifill, and compile-time .assert) powering a 3-layer parallax starfield.

BasicUpstart2(start)

.const NUM_STARS = 25

// Define a Star data structure in Dropkick's scripting engine
.struct Star { row, col, speed, glyph }

// Map speed layer (1=far, 2=mid, 3=near) to C64 screen colors via Hashtable
.var layerColors = Hashtable()
.eval layerColors.put("1", DARK_GRAY)
.eval layerColors.put("2", LIGHT_BLUE)
.eval layerColors.put("3", WHITE)

// Deterministically generate 25 parallax stars (one per screen row)
.var stars = List()
.for (var r = 0; r < NUM_STARS; r++) {
    .var col   = mod(r * 17 + 5, 40)
    .var speed = mod(r, 3) + 1
    .var glyph = speed == 1 ? '.' : (speed == 2 ? '-' : '*')
    .eval stars.add(Star(r, col, speed, glyph))
}

.assert "Generated 25 stars", stars.size(), NUM_STARS
.assert "Fastest layer is WHITE", layerColors.get("3"), WHITE

        * = $1000 "Main"
start:
        sei
        lda #BLACK
        sta $d020
        sta $d021

        // Clear screen RAM and color each row according to its star's parallax depth
        ldx #$00
!clr:
        lda #' '
        sta $0400,x
        sta $0500,x
        sta $0600,x
        sta $06e8,x
        inx
        bne !clr-

        // Paint per-row color RAM for each star's depth layer
        ldx #NUM_STARS - 1
!initCol:
        lda colorRowLo,x
        sta $fb
        lda colorRowHi,x
        sta $fc
        lda starColor,x
        ldy #39
!fillRow:
        sta ($fb),y
        dey
        bpl !fillRow-
        dex
        bpl !initCol-

        // 50 Hz parallax update loop
mainLoop:
        lda #$fa
!waitRaster:
        cmp $d012
        bne !waitRaster-
!waitLeave:
        cmp $d012
        beq !waitLeave-

        inc frameCount
        ldx #NUM_STARS - 1
!starLoop:
        // Only step a star when its speed divider triggers
        lda starDelay,x
        sec
        sbc #$01
        bne !storeDelay+
        lda starSpeed,x
        sta starDelay,x

        // Set zero-page pointer to this row's screen address
        lda screenRowLo,x
        sta $fb
        lda screenRowHi,x
        sta $fc

        // Erase previous star position
        ldy starCol,x
        lda #' '
        sta ($fb),y

        // Move left by 1 column (wrap 0 -> 39)
        dey
        bpl !drawStar+
        ldy #39
!drawStar:
        tya
        sta starCol,x
        lda starGlyph,x
        sta ($fb),y
        jmp !nextStar+

!storeDelay:
        sta starDelay,x
!nextStar:
        dex
        bpl !starLoop-
        jmp mainLoop

frameCount:
        .byte 0

// Screen & color row address tables generated cleanly with `.lohifill`
screenRowLo:
        .lohifill 25, $0400 + i * 40
.label screenRowHi = screenRowLo + 25

colorRowLo:
        .lohifill 25, $d800 + i * 40
.label colorRowHi = colorRowLo + 25

// Emit parallel SoA arrays from our scripted `stars` List + `layerColors` Hashtable
starCol:
        .for (var i = 0; i < stars.size(); i++) .byte stars.get(i).col
starSpeed:
        // Delay frames between steps: near stars (speed 3) move every 1 frame, far every 3
        .for (var i = 0; i < stars.size(); i++) .byte 4 - stars.get(i).speed
starDelay:
        .for (var i = 0; i < stars.size(); i++) .byte 1
starGlyph:
        .for (var i = 0; i < stars.size(); i++) .byte stars.get(i).glyph
starColor:
        .for (var i = 0; i < stars.size(); i++) .byte layerColors.get("" + stars.get(i).speed)
