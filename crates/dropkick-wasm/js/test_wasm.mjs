import fs from "node:fs";
import path from "node:path";
import assert from "node:assert/strict";
import { fileURLToPath } from "node:url";
import { DropkickWasm } from "./dropkick.mjs";

const __dirname = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(__dirname, "../../..");

const dropkickWasm = fs.readFileSync(
  path.join(root, "target/wasm32-unknown-unknown/release/dropkick_wasm.wasm"),
);
const rlePluginWasm = fs.readFileSync(
  path.join(root, "target/wasm32-unknown-unknown/release/rle_cruncher.wasm"),
);

const dk = await DropkickWasm.instantiate(dropkickWasm);

// 1. Test JS callback modifier
dk.registerModifier("XorMask", (bytes, args) => {
  const key = Number(args[0] ?? 0) & 0xff;
  return bytes.map((b) => b ^ key);
});

dk.clearFiles();
dk.addFile(
  "js_mod.asm",
  `
  * = $1000
  .modify XorMask($aa) {
      .byte $00, $ff, $55
  }
  `,
);
const prgJs = dk.assemble("js_mod.asm");
assert.deepEqual(Array.from(prgJs), [0x00, 0x10, 0xaa, 0x55, 0xff]);
console.log("PASS: dropkick-wasm JS callback modifier");

// 2. Test `.plugin "rle_cruncher.wasm"` loaded straight out of WASM VFS!
dk.clearFiles();
dk.addFile("rle_cruncher.wasm", rlePluginWasm);
dk.addFile(
  "wasm_plugin.asm",
  `
  .plugin "rle_cruncher.wasm"
  * = $1000
  lda #<end_lbl
  crunched:
  .modify RleCrunch() {
      .fill 10, $42
      .byte $01, $02
      .fill 5, $99
  }
  end_lbl:
  .byte $ee
  `,
);
const prgWasmPlugin = dk.assemble("wasm_plugin.asm");
// Expected stream: [0x8a, 0x42, 0x02, 0x01, 0x02, 0x85, 0x99, 0x00] = 8 bytes
// $1000: lda #$0a (2 bytes) + 8 bytes crunched => end_lbl = $100a
assert.deepEqual(Array.from(prgWasmPlugin), [
  0x00, 0x10,
  0xa9, 0x0a,
  0x8a, 0x42,
  0x02, 0x01, 0x02,
  0x85, 0x99,
  0x00,
  0xee,
]);
console.log("PASS: dropkick-wasm .plugin WASM cruncher + label convergence");

// 3. Outputs from `.file` and `.print` are available to the host
dk.clearFiles();
dk.addFile(
  "files.asm",
  `
  .segmentdef Code [start=$1000]
  .segmentdef Data [start=$2000, outBin="data.bin"]
  .file [name="code.prg", segments="Code"]
  .segment Code
  rts
  .segment Data
  .byte 1, 2
  .print "done"
  `,
);
dk.assemble("files.asm");
assert.deepEqual(
  dk.lastFiles().map(({ name, bytes }) => [name, Array.from(bytes)]),
  [
    ["code.prg", [0x00, 0x10, 0x60]],
    ["data.bin", [1, 2]],
  ],
);
assert.equal(dk.lastLog(), "done");

assert.deepEqual(dk.lastLines().files, ["files.asm"]);
const linesOf = (fileIndex) => Array.from(dk.lastLines(fileIndex).data);
assert.deepEqual(
  [linesOf(), linesOf(0), linesOf(1), linesOf(2)],
  [[], [0x1000, 1, 0, 6, 0], [0x2000, 2, 0, 8, 0], []],
);
assert.deepEqual(dk.lastLookups(), { found: ["files.asm"], missing: [] });


dk.assemble("files.asm");
assert.ok(dk.lastFiles().length);
const ex = dk._exports;
const invalid = ex.dk_alloc(1);
try {
  new Uint8Array(ex.memory.buffer, invalid, 1)[0] = 0xff;
  assert.equal(ex.dk_assemble(invalid, 1), 1);
} finally {
  ex.dk_free(invalid, 1);
}
assert.equal(ex.dk_output_len(), 0);
assert.equal(dk.lastSymbols(), "");
assert.deepEqual(dk.lastFiles(), []);
assert.equal(dk.lastLines().data.length, 0);
assert.deepEqual(dk.lastLookups(), { found: [], missing: [] });
assert.equal(dk.lastLog(), "");
assert.equal(dk.lastWarnings(), "");
assert.deepEqual(dk.lastDiagnostics().map(d => d.code), ["FileRead"]);
dk.assemble("files.asm");
assert.ok(dk.lastFiles().length);
assert.equal(ex.dk_error_len(), 0);
assert.equal(ex.dk_error_code_len(), 0);
assert.deepEqual(dk.lastDiagnostics(), []);
console.log("PASS: assembly snapshot replacement after invalid entry");

dk.addFile("broken.asm", "lda missing");
assert.throws(() => dk.assemble("broken.asm"), /missing/);
assert.deepEqual(dk.lastFiles(), []);
assert.equal(dk.lastLines().data.length, 0);

dk.addFile("/p/main.asm", '#import "sub/lib.asm"\n.macro M() {\n  nop\n}\n* = $1000\nM()\n');
dk.addFile("/p/sub/lib.asm", '.var name = "a"\n.eval LoadBinary(name + ".bin")\n');
dk.addFile("/p/a.bin", "x");
dk.assemble("/p/main.asm");
const macroLines = dk.lastLines();
assert.deepEqual(Array.from(macroLines.data), [0x1000, 1, 0, 3, 1]);
assert.deepEqual(Array.from(macroLines.calls), [0, 6, 0]);
assert.deepEqual(dk.lastLookups(), {
  found: ["/p/a.bin", "/p/main.asm", "/p/sub/lib.asm"],
  missing: ["/p/sub/a.bin"],
});
console.log("PASS: dropkick-wasm file outputs and log");

// 4. Extreme sources give an error instead of a trap, and the instance stays usable
const extreme = {
  unary: `.byte ${"~".repeat(200000)}1`,
  sum: `.byte ${"1+".repeat(200000)}1`,
  parens: `.byte ${"(".repeat(100000)}1${")".repeat(100000)}`,
  blocks: "{".repeat(100000) + "}".repeat(100000),
  elseIf: `.if (false) nop ${"else .if (false) nop ".repeat(20000)}`,
  recursion: ".function f(x) { .return 1+(2*(3+f(x+1))) }\n.byte f(1)",
  macro: ".macro m() { .if (true) { m() } }\nm()",
  strings: '.var s = "x"\n.for (var i=0; i<60; i++) .eval s = s + s',
};
Object.entries(extreme).forEach(([name, source]) => {
  dk.addFile(`${name}.asm`, source);
  assert.throws(
    () => dk.assemble(`${name}.asm`),
    (e) => !(e instanceof WebAssembly.RuntimeError) && !(e instanceof RangeError),
    name,
  );
});
dk.addFile("after.asm", "*=$1000\nrts");
assert.deepEqual(Array.from(dk.assemble("after.asm")), [0x00, 0x10, 0x60]);
console.log("PASS: dropkick-wasm resource limits");

// Source declarations are scoped to one assembly, even on failure.
dk.clearFiles();
const crunch = "*=$1000\n.modify RleCrunch() { .fill 5,0 }";
dk.addFile("plain.asm", crunch);
assert.throws(() => dk.assemble("plain.asm"), /Unknown modifier plugin 'RleCrunch'/);
dk.addFile("r.wasm", rlePluginWasm);
dk.registerModifier("RleCrunch", () => [0x42]);
dk.addFile("local.asm", '.plugin "r.wasm"\n' + crunch);
assert.deepEqual([...dk.assemble("local.asm")], [0, 16, 0x85, 0, 0]);
assert.deepEqual([...dk.assemble("plain.asm")], [0, 16, 0x42]);
dk.addFile("bad.asm", '.plugin "r.wasm"\n' + crunch + '\n.error "stop"');
assert.throws(() => dk.assemble("bad.asm"), /stop/);
assert.deepEqual([...dk.assemble("plain.asm")], [0, 16, 0x42]);
dk.registerWasmPlugin(rlePluginWasm);
dk.clearFiles();
dk.addFile("plain.asm", crunch);
assert.deepEqual([...dk.assemble("plain.asm")], [0, 16, 0x85, 0, 0]);
console.log("PASS: source and host modifier lifetimes");

dk.registerModifier("Count", (_, args) => [args.length]);
dk.registerModifier("Check", (_, args) => {
  assert.deepEqual(args, ["", "å\nb", "42", ""]);
  return [0x55];
});
dk.addFile("args.asm", String.raw`
  *=$1000
  .modify Count() { .byte 1 }
  .modify Count("") { .byte 1 }
  .modify Check("", "å\nb", 42, "") { .byte 1 }
`);
assert.deepEqual([...dk.assemble("args.asm")], [0, 16, 0, 1, 0x55]);
for (const arg of ['""', '"a\\nb"']) {
  dk.addFile("legacy.asm", `*=$1000\n.modify RleCrunch(${arg}) { .byte 1 }`);
  assert.throws(() => dk.assemble("legacy.asm"), /ABI v1 cannot encode/);
}
console.log("PASS: modifier argument boundaries");

dk.addFile("warn.asm", "*=$1000\nlda ($1234),y");
assert.deepEqual([...dk.assemble("warn.asm")], [0, 16, 0xb1, 0x34]);
assert.match(dk.lastWarnings(), /low byte/);
assert.equal(dk.lastLog(), "");
dk.assemble("args.asm");
assert.match(dk.lastWarnings(), /Dropkick escape/); dk.addFile("clean.asm","*=$1000\nnop"); dk.assemble("clean.asm");
assert.equal(dk.lastWarnings(), "");
console.log("PASS: nonfatal addressing warnings");

for (const [source, code] of [
  ["bne missing", "UnknownSymbol"],
  ["bne #$1002", "InvalidAddressingMode"],
  ["bne $2000", "BranchOutOfRange"],
  ["lda #", "Syntax"],
]) {
  dk.addFile("diagnostic.asm", `*=$1000\n${source}`);
  assert.throws(() => dk.assemble("diagnostic.asm"), { code });
}
dk.assemble("args.asm");
assert.equal(dk._exports.dk_error_code_len(), 0);
console.log("PASS: structured diagnostic codes");

dk.assemble("warn.asm");
assert.equal(dk.lastDiagnostics()[0].code, "PointerTruncated");
dk.addFile("outer.asm", '*=$1000\n#import "inner.asm"');
dk.addFile("inner.asm", 'lda ($1234),y\nbne $3000\n.error "åäö"');
assert.throws(() => dk.assemble("outer.asm"), { code: "BranchOutOfRange" });
const diagnostics = dk.lastDiagnostics();
assert.deepEqual(
  diagnostics.map(({ severity, code, file, line, column }) => [severity, code, file, line, column]),
  [
    ["error", "BranchOutOfRange", "inner.asm", 2, 5],
    ["error", "UserError", "inner.asm", 3, 1],
    ["warning", "PointerTruncated", "inner.asm", 1, 6],
  ],
);
assert.match(diagnostics[2].message, /low byte/);
dk.assemble("plain.asm");
assert.deepEqual(dk.lastDiagnostics(), []);
assert.equal(diagnostics[1].message, "åäö");
console.log("PASS: complete diagnostic list and reset");

dk.clearFiles();
dk.clearOptions();
dk.addCmdLineVar("build", "42");
dk.addFile("vars.asm", `*=$1000
.var f=createFile("report.txt")
.eval f.writeln(cmdLineVars.get("build"))
.eval f.writeln()
.byte cmdLineVars.get("build").asNumber()`);
assert.deepEqual(Array.from(dk.assemble("vars.asm")), [0, 16, 42]);
assert.equal(dk.lastFiles()[0].name, "report.txt");
assert.equal(new TextDecoder().decode(dk.lastFiles()[0].bytes), "42\n\n");
dk.clearOptions();
dk.addFile("empty.asm", '*=$1000\n.byte cmdLineVars.containsKey("build")?1:0');
assert.deepEqual(Array.from(dk.assemble("empty.asm")), [0, 16, 0]);
assert.deepEqual(dk.lastFiles(), []);
console.log("PASS: command variables and script outputs");

dk.addFile("extension.asm", "*=$1000\n.if (1) .byte 42");
dk.setStrictKickass();
assert.throws(() => dk.assemble("extension.asm"), { code: "TypeMismatch" });
dk.clearOptions();
assert.deepEqual(Array.from(dk.assemble("extension.asm")), [0, 16, 42]);
console.log("PASS: optional strict mode");

// Run the same 5.25 byte fixtures as the native assembler.
const fixtures = fs.readFileSync(
  path.join(root, "crates/dropkick-core/tests/compat_cases.txt"), "utf8",
);
const mathCases = fixtures.split("\n=== ").filter(row => row.startsWith("math "));
assert.ok(mathCases.length >= 15);
dk.setStrictKickass();
mathCases.forEach(row => {
  const [name, ...lines] = row.trim().split("\n");
  const expected = lines.pop();
  assert.match(expected, /^--> prg: [0-9a-f]+$/);
  dk.addFile("math.asm", lines.join("\n"));
  assert.equal(Buffer.from(dk.assemble("math.asm")).toString("hex"), expected.slice(9), name);
});
dk.clearOptions();
console.log("PASS: KickAssembler math fixtures");

dk.addFile("seed.asm", '*=$1000\n.var l=List().add(0,1,2,3,4,5,6,7,8,9)\n.eval l.shuffle()\n.fill 10,l.get(i)\n.fill 4,floor(random()*256)');
const draw = () => Buffer.from(dk.assemble("seed.asm")).toString("hex");
const unseeded = draw();
dk.setSeed(42);
assert.equal(draw(), "001004060201070908050300177361b0");
dk.setSeed(-1n);
assert.equal(draw(), "0010080407010902060005030e4f11b0");
assert.throws(() => dk.setSeed(1n << 63n), RangeError);
assert.throws(() => dk.setSeed(1.5), TypeError);
dk.clearOptions();
assert.equal(draw(), unseeded);
console.log("PASS: seeded streams and shuffles");

// Analysis can share an instance with a build without changing the last result.
{
  const before = dk.lastSymbols();
  const files = ["main", "lib"];
  const doc = dk.analysis({ op: "update", file: "main", text: "jsr init\n.const value = (" });
  assert.ok(doc.issues.length);
  dk.analysis({ op: "update", file: "lib", text: "init: rts" });
  const query = { op: "at", files, file: "main", line: 0, column: 5 };
  const target = dk.analysis(query);
  assert.deepEqual(target, { file: "lib", index: 0 });
  assert.equal(dk.analysis({ op: "references", files, ...target, include: true }).length, 2);
  assert.equal(DropkickWasm.forAnalysis(dropkickWasm).analysis(query), null);
  dk.analysis({ op: "remove", file: "lib" });
  assert.equal(dk.analysis(query), null);
  assert.equal(dk.lastSymbols(), before);
  console.log("PASS: isolated editor analysis, imports and references");
}

{
  const asm = await DropkickWasm.instantiate(dropkickWasm);
  asm.enableListing();
  asm.addFile("/trace.asm", "*=$1000\n.pseudopc $2000 {\n lda #42\n .byte 0\n}");
  const bytes = asm.assemble("/trace.asm");
  assert.deepEqual([...bytes], [0,16,169,42,0]);
  const rows = asm.lastListing();
  assert.equal(rows.length, 1);
  assert.equal(rows[0].address, "$2000");
  assert.equal(rows[0].bytes, "A9 2A");
  asm.addFile("/bad.asm", "lda bad_symbol");
  assert.throws(() => asm.assemble("/bad.asm"));
  assert.deepEqual(asm.lastListing(), []);
  console.log("PASS: listing uses logical PC and clears stale instructions");
}

{
  const asm = await DropkickWasm.instantiate(dropkickWasm);
  asm.enableListing();
  asm.addFile("/main.asm", '*=$1000\n#import "lib.asm"\n.for(var x=0;x<3;x++) { draw(x) }\n.byte 5');
  asm.addFile("/lib.asm", ".macro draw(x) {\n lda #x\n}");
  asm.assemble("/main.asm");
  const s = asm.lastSnapshot();
  assert.deepEqual(s.emissions.map(i=>i.bytes), ["A9 00","A9 01","A9 02"]);
  assert.equal(s.listing[0].count, 3);
  assert.equal(s.blocks[0].size,7);
  assert.equal(s.blocks[0].bytes,"A900A901A90205");
  assert.ok(s.source.some(row=>row.file==="/lib.asm"));
  assert.ok(s.emissions[0].call);
  asm.addFile("/prints.asm", '*=$1000\nrts\n.print @"first\\nsecond"\n.print ""');
  asm.assemble("/prints.asm");
  assert.deepEqual(asm.lastSnapshot().logLineCounts, [2, 1]);
  assert.throws(()=>asm.assemble("/oops"));
  assert.equal(asm.lastSnapshot(), null);
  console.log("PASS: ordered assembly snapshot with source and macro calls");
}

{
  const asm = await DropkickWasm.instantiate(dropkickWasm);
  const file = "/format.asm";
  const source = "*=$1000\n.namespace Demo {\nstart: lda #$af // color\nsta $d020\n.byte  1,  2\n}";
  const format = (text) => {
    asm.analysis({ op: "update", file, text });
    const edits = asm.analysis({ op: "query", method: "textDocument/formatting", files: [file], file,
      params: { strict: true, options: { opcodeCase: "upper", hexCase: "upper", braces: "nextLine" } } });
    const lines = text.split("\n");
    edits.forEach(({range,newText}) => { lines[range.start.line] = newText; });
    return lines.join("\n");
  };
  asm.addFile(file, source);
  const before = [...asm.assemble(file)];
  const formatted = format(source);
  assert.match(formatted, /lda +#\$AF/);
  assert.equal(format(formatted), formatted);
  asm.addFile(file, formatted);
  assert.deepEqual([...asm.assemble(file)], before);
  console.log("PASS: formatting is idempotent and preserves the program");
}

{
  const asm=await DropkickWasm.instantiate(dropkickWasm);
  asm.enableListing();
  const file="/main.asm", lib="/lib.asm", files=[file,lib];
  for (const [name,valid] of [["init",true],["Demo.init",false]]) {
    for(const [f,text] of [[file,'*=$1000\n.namespace Demo {\n#import "lib.asm"\n}\njsr '+name],[lib,"init: rts"]]){
      asm.addFile(f,text);
      asm.analysis({op:"update",file:f,text});
    }
    const d=asm.analysis({op:"query",file,files,method:"textDocument/definition",params:{position:{line:4,character:name.length+2}}});
    assert.equal(Boolean(d),valid);
    if(valid){
      asm.assemble(file);
      assert.equal(asm.lastSnapshot().definitions.init.file,d.uri);
    }else assert.throws(()=>asm.assemble(file));
  }
  console.log("PASS: assembly and editor agree on imported labels");
}

{
  const editor = DropkickWasm.forAnalysis(dropkickWasm);
  editor.analysis({op:"update", file:"recover", text:"start: rts"});
  editor._exports = { ...editor._exports, dk_analysis() { throw new WebAssembly.RuntimeError("trap"); } };
  assert.throws(() => editor.analysis({op:"version"}), /trap/);
  assert.ok(editor.analysis({op:"version"}));
  assert.ok(editor.analysis({op:"at",file:"recover",files:["recover"],line:0,column:1}));
  dk.clearFiles();
  dk.registerModifier("Nested", () => dk.addFile("bad", "nop"));
  dk.addFile("nested.asm", "*=$1000\n.modify Nested() { .byte 1 }");
  assert.throws(() => dk.assemble("nested.asm"), /during assembly/);
  dk.addFile("ok.asm", "*=$1000\nnop");
  dk.assemble("ok.asm");
  assert.throws(() => dk.registerWasmPlugin(new Uint8Array(16777217), "Large"), /16 MiB/);
}

{
  const asm=await DropkickWasm.instantiate(dropkickWasm);
  asm.addDefine("READY");
  asm.addLibDir("lib");
  asm.addLibDir("lib");
  asm.addFile("recover.asm","*=$1000\n#if READY\n.byte 42\n#endif");
  asm._exports={...asm._exports,dk_assemble(){throw new WebAssembly.RuntimeError("assembly trap");}};
  const broken=asm._exports;
  const free = asm._freeGuest;
  asm._freeGuest = function(...args) {if(this._exports===broken)throw new WebAssembly.RuntimeError("secondary trap");return free.apply(this,args);};
  assert.throws(()=>asm.assemble("recover.asm"),/assembly trap/);
  asm._freeGuest = free;
  assert.deepEqual([...asm.assemble("recover.asm")],[0,16,42]);
  console.log("PASS: assembly trap restores files and options");
}

{
  // The stack of the module has a fixed size, and must be enough for the deepest recursion
  const deep = await DropkickWasm.instantiate(dropkickWasm);
  deep.addFile("deep.asm", "*=$1000\n.macro m(n) {\n.if (n>0) {\n{\nm(n-1)\n}\n}\n}\nm(255)\n.byte 1");
  assert.deepEqual([...deep.assemble("deep.asm")], [0, 16, 1]);
  console.log("PASS: deepest macro recursion");
}
