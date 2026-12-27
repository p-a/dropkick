.disk [filename="speed.d64",format="speeddos"] {
[name="TABLE",type="seq",segments="A",noStartAddr],
[name="EMPTY"]
}
.disk [filename="dolphin.d64",format="dolphindos"] {
[name="DATA",segments="A",hide]
}
.segment A [start=$4000]
.fill 14000,i
