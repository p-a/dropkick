#import "video.asm"
BasicUpstart2(start)
*=$1000 "Raster bars"
start:
    sei
loop:
    WaitForLine(48)
    ldx #0
next:
    lda colors,x
    sta border
    lda raster
!wait:
    cmp raster
    beq !wait-
    inx
    bpl next
    jmp loop
.align $100
colors:
    .fill 128,round(7+7*sin(i*PI/32))
