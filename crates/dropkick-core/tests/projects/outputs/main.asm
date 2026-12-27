.segmentdef Code [start=$1200,outPrg="code.prg"]
.segmentdef Data [start=$2000,outBin="table.bin"]
.file [name="combined.prg",segments="Code,Data"]
.segment Code "Init"
start: lda table,x
rts
.segment Data "Table"
table: .fillword 8,[i,i*256]
