#import "copy.asm"
*=$1000 "Code"
entry:
Copy(data)
rts
.memblock "Tables"
data: .fill 3,[i,i+1]
