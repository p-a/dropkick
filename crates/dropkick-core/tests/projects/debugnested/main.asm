#import "defs.asm"
#import "macros.asm"
BasicUpstart2(start)
start: lda #1; sta $20
.pseudopc $3000 {
    .for(var j=0;j<count;j++) {
        outer(j)
    }
    .break
}
.segmentout [segments="Payload"]
rts
.segment Payload [start=$4000,dest="drive",outPrg="drive.prg"]
.byte 1,2
