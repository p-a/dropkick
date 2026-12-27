.disk [filename="test.d64",name="HELLO",id="2021!"] {
[name="FILE",type="prg",segments="A"],
[name="B",type="prg<",segments="B"]
}
.segment A [start=$1000]
foo: .fill 550,i
.segment B [start=$2000]
bar: lda #2
