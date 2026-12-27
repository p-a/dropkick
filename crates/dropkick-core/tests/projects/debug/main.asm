*=$1000 "main"
start: lda #1
sta $d020
loop: jmp loop
.byte 1,2
.break
.watch $d020
.label border=$d020
.pseudopc $3000 {
relocated: lda #2
.break "a==0"
.watch $d020,$d022,"x"
.word *
}
.byte 5
.watch $d020,,"x"
.watch $d021,$d023,3
compact:lda #1
lda.zp $22
lda.abs $12
  lda arg:#1
  jmp foo: start
  @again: lda #2
  lda @bar: #0
