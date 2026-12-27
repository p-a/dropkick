*=$1000
.macro pixels(pic) {
    .fill 8,pic.getPixel(i,0)>>16
    .fill 8,pic.getPixel(i,0)>>8
    .fill 8,pic.getPixel(i,0)
    .byte pic.getSinglecolorByte(0,0),pic.getMulticolorByte(0,0)
}
pixels(LoadPicture("alpha.png"))
pixels(LoadPicture("indexed.png"))
pixels(LoadPicture("tiny.gif"))
pixels(LoadPicture("tiny.jpg"))
pixels(LoadPicture("indexed.png",List()))
pixels(LoadPicture("indexed.png",List().add(0,$ff0000,$ff0000,0)))
.var edge=LoadPicture("9.png",List().add($ffffff,0))
.byte edge.getSinglecolorByte(1,0),edge.getMulticolorByte(1,0)
.struct Point{x,y}
.var report=createFile("values.txt")
.eval report.writeln(""+List().add(Point(1,2),Hashtable(),edge,LoadBinary("9.png")))
.for (var tag=-5;tag<=14;tag++) {
    .eval report.writeln(""+CmdArgument(tag,12))
}
.eval report.writeln(""+List().add(Point(report,2),Hashtable().put("hidden",report)))
