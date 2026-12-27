*=$1000
.encoding "ascii"
.text ""+List().add("z","b","a").sort()
.text ""+List().add("b",2,1,"a").sort()
.text ""+List().add(true,false,1,0).sort()
.text ""+List().add("z",1/0,3,-1/0,"a",0/0).sort()
.text ""+List().add('z','a',98,1).sort()
