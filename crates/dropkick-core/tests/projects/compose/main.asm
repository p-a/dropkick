*=$1000
.segmentout [segments="Bundle"]
.byte 42
.file [name="just.prg",prgFiles="code.dat"]
.file [name="all.bin",segments="Bundle",type="bin"]
.segmentdef Bundle [prgFiles="code.dat",segments="Tail"]
.segment Tail [start=$2006]
.byte 5
.file [name="padding.bin",type="bin",min=0,max=2,fill,fillByte=7]
