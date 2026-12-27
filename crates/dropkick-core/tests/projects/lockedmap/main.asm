*=$1000
.var table=Hashtable().put("a",1).lock()
.eval table.put("a",2)
.word end,table.get("a")
end:rts
