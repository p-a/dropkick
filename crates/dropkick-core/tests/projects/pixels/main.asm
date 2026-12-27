*=$1000
.var pic=LoadPicture("test.png")
.byte pic.getSinglecolorByte(0,0),pic.getMulticolorByte(0,0)
.var mapped=LoadPicture("test.png",List().add(3,2,1,0))
.byte mapped.getSinglecolorByte(0,0),mapped.getMulticolorByte(0,0)
