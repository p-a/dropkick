*=$1000
.byte 42
.file [name="omitted.bin",type="bin"]
.file [name="empty.prg",segments=""]
.file [name="selected.bin",type="bin",segments="Default,Code"]
.segment Code [start=$1004]
.byte 7
