.disk [filename="types.d64"] {
[name="PRG",type="prg",segments="A"],
[name="RAW",type="prg<",noStartAddr,segments="A"],
[name="TEXT",type="SEQ",segments="A"],
[name="TEXT2",type="seq<",segments="A"],
[name="USR",type="usr",segments="A"],
[name="REL",type="rel",segments="A"],
[name="DEL",type="del",segments="A"],
[name="ADDR",noStartAddr=false,type="seq",segments="A"],
[name="LAST",segments="A"]
}
.disk [filename="large.d64",format="dolphindos",dontSplitFilesOverDir] {
[name="FIRST",segments="B"],
[name="SECOND",segments="B"],
[name="THIRD",segments="B"],
[name="FOURTH",segments="B"]
}
.segment A [start=$2000]
.fill 253,i
.segment B [start=$1000]
.fill 44000,i
