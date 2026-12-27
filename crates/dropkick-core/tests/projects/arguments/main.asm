*=$0801 "Build"
.var report=createFile("report.txt")
.var version=cmdLineVars.get("version")
.eval report.writeln("version="+version)
.byte version.asNumber()
