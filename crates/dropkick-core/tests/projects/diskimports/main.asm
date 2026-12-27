.disk [filename="mixed.d64",interleave=0] {
    [name="TWO",prgFiles="a.dat,b.dat"],
    [name="MERGED",prgFiles="a.dat",segments="B",interleave=21],
    [name="RAW",type="seq",prgFiles="a.dat",segments="B",interleave=0],
    [name="",segments="B",interleave=255]
}
.segment B [start=$2008]
.fill 2048,i
