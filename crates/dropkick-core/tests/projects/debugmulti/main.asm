#import "copy.asm"
.segmentdef Code [start=$1200,outPrg="code.prg"]
.segmentdef Data [start=$2000,outPrg="table.prg"]
.segment Code "Init"
.namespace Outer {
start: copy(2)
}
.segment Data "Table"
table: .fillword 8,i
