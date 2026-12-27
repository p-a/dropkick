.const raster=$d012
.const border=$d020
.macro WaitForLine(ypos) {
    lda #ypos
!wait:
    cmp raster
    bne !wait-
}
