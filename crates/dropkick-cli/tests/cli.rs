//! Runs the `dropkick` binary on small projects in a temporary directory.
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpListener;
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

const CODE: &str = "*=$1000\nrts\n";
const CODE_PRG: [u8; 3] = [0x00, 0x10, 0x60];

struct Project(PathBuf);

impl Project {
    fn new(name: &str, files: &[(&str, &str)]) -> Self {
        let dir = std::env::temp_dir().join(format!("dropkick_cli_{}_{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        let project = Self(dir);
        files
            .iter()
            .for_each(|(name, text)| project.write(name, text));
        project
    }

    /// Paths are relative to `src/`, where the assembler runs.
    fn path(&self, name: &str) -> PathBuf {
        self.0.join("src").join(name)
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.path(name), text).unwrap();
    }

    fn read(&self, name: &str) -> Option<Vec<u8>> {
        fs::read(self.path(name)).ok()
    }

    fn command(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_dropkick"));
        command
            .args(args)
            .current_dir(self.path(""))
            .env_remove("U64_HOST")
            .env_remove("U64_PASSWORD");
        command
    }

    fn run(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn fails(&self, args: &[&str], message: &str) {
        let output = self.run(args);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(1), "{args:?}: {stderr}");
        assert!(stderr.contains(message), "{args:?}: {stderr}");
    }

    fn succeeds(&self, args: &[&str]) {
        let output = self.run(args);
        assert!(output.status.success(), "{args:?}: {output:?}");
    }
}

impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn writes_outputs_and_reports_unknown_options() {
    let p = Project::new("basic", &[("main.asm", CODE)]);
    p.succeeds(&["main.asm", "-symbolfile", "-vicesymbols"]);
    assert_eq!(p.read("main.prg").unwrap(), CODE_PRG);
    assert!(p.read("main.sym").is_some() && p.read("main.vs").is_some());
    p.succeeds(&["main.asm", "-odir", "new/dir", "-binfile"]);
    assert_eq!(p.read("new/dir/main.bin").unwrap(), [0x60]);
    p.fails(&["main.asm", "-vicesymbol"], "Unknown option '-vicesymbol'");
    p.fails(&["main.asm", "-o"], "'-o' needs a value");
}

#[test]
fn never_overwrites_inputs() {
    let main = "#import \"lib.asm\"\n.file [name=\"LIB\", type=\"bin\", segments=\"Default\"]\n*=$1000\nrts\n";
    let lib = "// library\n";
    let p = Project::new("inputs", &[("main.asm", ""), ("lib.asm", lib)]);
    fs::hard_link(p.path("lib.asm"), p.path("hard.asm")).unwrap();
    symlink("lib.asm", p.path("soft.asm")).unwrap();
    for name in ["lib.asm", "./lib.asm", "hard.asm", "soft.asm", "main.asm"] {
        let source = main.replace("LIB", name);
        p.write("main.asm", &source);
        p.fails(&["main.asm"], "Refusing to overwrite");
        assert_eq!(p.read("lib.asm").unwrap(), lib.as_bytes(), "{name}");
        assert_eq!(p.read("main.asm").unwrap(), source.as_bytes(), "{name}");
        assert!(p.read("main.prg").is_none(), "nothing may be written");
    }
    p.write("main.asm", CODE);
    p.fails(&["main.asm", "-o", "main.asm"], "Refusing to overwrite");
}

#[test]
fn outputs_stay_in_the_output_directory() {
    let p = Project::new("confined", &[("victim", "keep")]);
    fs::create_dir(p.0.join("outside")).unwrap();
    fs::write(p.0.join("outside/victim"), "keep").unwrap();
    symlink("../outside", p.path("dir")).unwrap();
    symlink("../outside/victim", p.path("file.prg")).unwrap();
    symlink("../outside/new", p.path("dangling.prg")).unwrap();
    for name in [
        "dir/victim",
        "dir/sub/new",
        "file.prg",
        "dangling.prg",
        "../x.prg",
        "/tmp/x.prg",
    ] {
        p.write(
            "main.asm",
            &format!("{CODE}.file [name=\"{name}\", segments=\"Default\"]\n"),
        );
        p.fails(&["main.asm"], "Security error");
    }
    symlink("../outside/victim", p.path("evil.prg")).unwrap();
    p.write("evil.asm", CODE);
    p.fails(&["evil.asm"], "Security error");
    assert_eq!(fs::read(p.0.join("outside/victim")).unwrap(), b"keep");
    assert_eq!(fs::read_dir(p.0.join("outside")).unwrap().count(), 1);

    // A link inside the output directory is fine
    fs::create_dir(p.path("real")).unwrap();
    symlink("real", p.path("alias")).unwrap();
    p.write(
        "main.asm",
        &format!("{CODE}.file [name=\"alias/a.prg\", segments=\"Default\"]\n"),
    );
    p.succeeds(&["main.asm"]);
    assert_eq!(p.read("real/a.prg").unwrap(), CODE_PRG);
}

#[test]
fn outputs_do_not_replace_each_other() {
    let file = ".file [name=\"main.prg\", segments=\"Code\"]\n.segmentdef Code [start=$1000]\n.segment Code\nrts\n";
    let p = Project::new("duplicates", &[("main.asm", file)]);
    // The Default segment is empty, so there is nothing to write to `-o`
    p.succeeds(&["main.asm", "-o", "main.prg"]);
    assert_eq!(p.read("main.prg").unwrap(), CODE_PRG);
    fs::remove_file(p.path("main.prg")).unwrap();
    p.write(
        "main.asm",
        &format!("{file}.segment Default\n*=$2000\nnop\n"),
    );
    p.fails(&["main.asm"], "Two outputs have the same name");
    assert!(
        p.read("main.prg").is_none(),
        "no file should be written on duplicate output error"
    );

    // Duplicate .file outputs must also fail before writing earlier outputs
    let dup = ".segmentdef Code [start=$1000]\n\
               .file [name=\"first.prg\", segments=\"Code\"]\n\
               .file [name=\"dup.prg\", segments=\"Code\"]\n\
               .file [name=\"./dup.prg\", segments=\"Code\"]\n\
               .segment Code\nrts\n";
    p.write("main.asm", dup);
    p.fails(&["main.asm"], "Two outputs have the same name");
    assert!(p.read("first.prg").is_none());
    assert!(p.read("dup.prg").is_none());
}

#[test]
fn watch_rebuilds_for_inputs_only() {
    let main =
        "#import \"sub.asm\"\n.file [name=\"extra.bin\", type=\"bin\", segments=\"Default\"]\n";
    let p = Project::new("watch", &[("main.asm", main), ("sub.asm", CODE)]);
    p.write("watch.cfg", "-symbolfile");
    let mut child = p
        .command(&["main.asm", "--watch", "-cfgfile", "watch.cfg"])
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let (sender, lines) = mpsc::channel();
    let stdout = BufReader::new(child.stdout.take().unwrap());
    let reader = thread::spawn(move || {
        stdout.lines().map_while(Result::ok).for_each(|l| {
            let _ = sender.send(l);
        });
    });
    let next = |millis| lines.recv_timeout(Duration::from_millis(millis)).ok();

    let first = next(10_000);
    let own_outputs = next(1_000);
    p.write("unrelated.asm", "nop");
    let unrelated = next(700);
    p.write("sub.asm", "*=$1000\nnop\nrts\n");
    let changed = (next(10_000), next(10_000));
    let rebuilt = p.read("main.prg");
    p.write("watch.cfg", "-o changed.prg");
    let _ = (next(10000), next(10000));
    let reloaded = p.read("changed.prg");
    child.kill().unwrap();
    child.wait().unwrap();
    reader.join().unwrap();

    assert!(first.unwrap().starts_with("Watching"));
    assert_eq!(own_outputs, None, "own outputs must not trigger a build");
    assert_eq!(unrelated, None);
    assert!(changed.0.unwrap().contains("Change detected"));
    assert!(changed.1.unwrap().starts_with("Watching"));
    assert_eq!(reloaded, rebuilt);
    assert_eq!(rebuilt.unwrap(), [0x00, 0x10, 0xea, 0x60]);
}

#[test]
fn indirect_y_warns_without_changing_kickassembler_bytes() {
    let source = "*=$1000\nlda ($1234),y\nlda ($ff),y\nlda.zp $1234\n";
    let p = Project::new("low_byte", &[("main.asm", source)]);
    let result = p.run(&["main.asm"]);
    assert!(result.status.success());
    let stderr = String::from_utf8_lossy(&result.stderr);
    assert_eq!(stderr.matches("Warning").count(), 1);
    assert!(stderr.contains("main.asm:2:") && stderr.contains("low byte"));
    assert_eq!(
        p.read("main.prg").unwrap(),
        [0, 16, 0xb1, 0x34, 0xb1, 0xff, 0xa5, 0x34]
    );
}

#[test]
fn deploys_to_a_server_that_keeps_the_connection_open() {
    check_deploy("deploy", CODE);
}

#[test]
fn deploys_by_format_instead_of_filename() {
    check_deploy(
        "file_prg",
        r#"
        .segmentdef Code [start=$1000]
        .file [name="data.prg", type="bin", segments="Code"]
        .file [name="code.bin", type="prg", segments="Code"]
        .segment Code
        rts
    "#,
    );
    check_deploy(
        "segment_prg",
        r#"
        .segmentdef Data [start=$2000, outBin="data.prg"]
        .segmentdef Code [start=$1000, outPrg="program"]
        .segment Data
        .byte 1,2,3
        .segment Code
        rts
    "#,
    );
}

#[test]
fn refuses_to_deploy_raw_or_empty_outputs() {
    let source = r#"
        .segmentdef Empty [start=$1000, outPrg="empty.prg"]
        .segmentdef Data [start=$2000, outBin="data.prg"]
        .segment Data
        .byte 1,2,3
    "#;
    let p = Project::new("no_prg", &[("main.asm", source)]);
    p.fails(&["main.asm", "--u64", "127.0.0.1:0"], "non-empty PRG");
}

fn check_deploy(name: &str, source: &str) {
    let p = Project::new(name, &[("main.asm", source)]);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let host = listener.local_addr().unwrap().to_string();
    let (done, wait) = mpsc::channel::<()>();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut request = Vec::new();
        let mut buf = [0; 1024];
        while !request.ends_with(&CODE_PRG) {
            let n = stream.read(&mut buf).unwrap();
            assert!(n > 0, "connection closed early");
            request.extend_from_slice(&buf[..n]);
        }
        stream
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}")
            .unwrap();
        let _ = wait.recv_timeout(Duration::from_secs(20));
        request
    });
    let start = std::time::Instant::now();
    p.succeeds(&["main.asm", "--u64", &host]);
    assert!(start.elapsed() < Duration::from_secs(4));
    done.send(()).unwrap();
    assert!(server
        .join()
        .unwrap()
        .starts_with(b"POST /v1/runners:run_prg "));
}

#[test]
fn exec_plugins_receive_arguments_as_plain_text() {
    let source = "*=$1000\n.modify P(\"{arg1}\", \"$(touch pwned); touch pwned\") { .byte 1 }\n";
    let p = Project::new("exec", &[("main.asm", source)]);
    p.succeeds(&["main.asm", "-plugin", "P=printf '%s' {arg0} {arg1}"]);
    assert_eq!(
        &p.read("main.prg").unwrap()[2..],
        b"{arg1}$(touch pwned); touch pwned"
    );
    assert!(!Path::new(&p.path("pwned")).exists());
}

/// The `.modify` block passes its byte on once the plugin is registered, which moves `E`.
#[test]
fn a_plugin_registered_late_settles_with_a_filled_matrix() {
    let source = r#"*=$1000
.modify P() { .byte 1 }
.plugin exec P command
.const command="cat"
.const m=Matrix().set(0,0,*-$1000)
.eval m.set(0,0,1)
.asserterror "x", {
 .if (* == $1000) .label @E=1
 .error "x"
}
.byte E
"#;
    let p = Project::new("late_plugin", &[("main.asm", source)]);
    p.succeeds(&["main.asm", "--allow-exec-plugins"]);
    assert_eq!(&p.read("main.prg").unwrap()[2..], [1, 2]);
}

#[test]
fn aliased_import_cycles_and_importonce() {
    // Symlink directory loop (`sub -> .`) must fail immediately as a circular import.
    let p = Project::new(
        "import_cycles",
        &[("main.asm", "#import \"sub/main.asm\"\n")],
    );
    symlink(".", p.path("sub")).unwrap();
    p.fails(&["./main.asm"], "Circular #import");

    // Hard-link self-import cycle must fail immediately as a circular import.
    p.write("main.asm", "#import \"hard.asm\"\n");
    fs::hard_link(p.path("main.asm"), p.path("hard.asm")).unwrap();
    p.fails(&["main.asm"], "Circular #import");

    // Symlink self-import via `.import source` must fail immediately as a circular import.
    p.write("main.asm", ".import source \"soft.asm\"\n");
    symlink("main.asm", p.path("soft.asm")).unwrap();
    p.fails(&["main.asm"], "Circular #import");

    // `#importonce` must deduplicate across regular path, symlink, and hard link.
    p.write("lib.asm", "#importonce\n.byte $42\n");
    symlink("lib.asm", p.path("link.asm")).unwrap();
    fs::hard_link(p.path("lib.asm"), p.path("hardlib.asm")).unwrap();
    p.write(
        "main.asm",
        "*=$1000\n#import \"./lib.asm\"\n#import \"link.asm\"\n#import \"hardlib.asm\"\n#import \"sub/lib.asm\"\n",
    );
    p.succeeds(&["main.asm"]);
    assert_eq!(p.read("main.prg").unwrap(), [0x00, 0x10, 0x42]);
}

#[test]
fn command_variables_and_output_confinement() {
    let p = Project::new(
        "vars",
        &[(
            "main.asm",
            include_str!("../../dropkick-core/tests/projects/arguments/main.asm"),
        )],
    );
    p.succeeds(&["main.asm", "--strict-kickass", ":version=42"]);
    assert_eq!(p.read("report.txt").unwrap(), b"version=42\n");
    p.write(
        "main.asm",
        r#".var f=createFile("../outside.txt")
.eval f.writeln("unsafe")"#,
    );
    assert!(!p.run(&["main.asm"]).status.success());
    assert!(!p.path("../outside.txt").exists());
    p.write("main.asm", "*=$1000\n.if (1) rts");
    p.fails(&["main.asm", "--strict-kickass"], "boolean");
    p.succeeds(&["main.asm"]);
}

#[test]
fn memory_map_includes_named_outputs() {
    let p = Project::new(
        "segments",
        &[(
            "main.asm",
            include_str!("../../dropkick-core/tests/projects/outputs/main.asm"),
        )],
    );
    let out = p.run(&["main.asm", "-showmem"]);
    assert!(out.status.success(), "{out:?}");
    let map = String::from_utf8(out.stdout).unwrap();
    assert!(
        map.contains("$1200-$1203 Init") && map.contains("$2000-$201f Table"),
        "{map}"
    );
    assert_eq!(p.read("code.prg").unwrap(), [0, 0x12, 0xbd, 0, 0x20, 0x60]);
    assert_eq!(p.read("table.bin").unwrap().len(), 32);
}

#[test]
fn strict_named_segments_require_explicit_outputs() {
    let p = Project::new("named", &[("main.asm", ".segment Code [start=$1000]\nrts")]);
    p.succeeds(&["main.asm", "--strict-kickass"]);
    assert_eq!(p.read("main.prg"), None);
    p.succeeds(&["main.asm"]);
    assert_eq!(p.read("main.prg").unwrap(), CODE_PRG);
}

#[test]
fn config_defaults_and_debug_dump() {
    let p = Project::new(
        "config",
        &[
            (
                "main.demo.asm",
                "*=$1000\nstart: lda #1\n.break\n.watch $d020\n",
            ),
            ("defaults.cfg", "# defaults\n-debugdump\n-dtv\n"),
        ],
    );
    p.succeeds(&["main.demo.asm", "-cfgfile", "defaults.cfg"]);
    let xml = String::from_utf8(p.read("main.demo.dbg").unwrap()).unwrap();
    assert!(xml.contains("$1000,$1001,1,2,8,2,10"));
    assert!(xml.contains("Default,$1002,"));
    assert!(xml.contains("Default,$d020,,"));
    p.write("defaults.cfg", "-execute anything\n");
    p.fails(
        &["main.demo.asm", "-cfgfile", "defaults.cfg"],
        "unsupported configuration option",
    );
}

#[test]
fn adjacent_configuration_selects_dtv() {
    let p = Project::new(
        "adjacent",
        &[("main.asm", "*=$1000\nsac #1\n"), ("KickAss.cfg", "-dtv\n")],
    );
    // Copied by another process: a program that another test starts meanwhile would inherit the
    // open file, and Linux does not run a file that is open for writing
    assert!(Command::new("cp")
        .arg(env!("CARGO_BIN_EXE_dropkick"))
        .arg(p.path("dropkick"))
        .status()
        .unwrap()
        .success());
    assert!(Command::new(p.path("dropkick"))
        .current_dir(p.path(""))
        .arg("main.asm")
        .output()
        .unwrap()
        .status
        .success());
    assert_eq!(p.read("main.prg").unwrap(), [0, 16, 0x32, 1]);
}

#[test]
fn debugger_uses_physical_ranges_and_logical_labels() {
    let p = Project::new(
        "relocated",
        &[(
            "main.asm",
            "*=$1000\n.pseudopc $2000 {\nstart: lda #2\n.break \"a==0\"\n.word *\n}\n",
        )],
    );
    p.succeeds(&["main.asm", "-debugdump"]);
    let xml = String::from_utf8(p.read("main.dbg").unwrap()).unwrap();
    assert!(xml.contains("$1000,$1001,1,3,8,3,10"));
    assert!(xml.contains("$1002,$1003,1,5,1,5,5"));
    assert!(xml.contains("Default,$2000,start,"));
    assert!(xml.contains("Default,$2002,a==0"));
}

#[test]
fn strict_cli_directories_config_and_debug_names() {
    let p = Project::new("paths", &[]);
    fs::create_dir(p.path("sub")).unwrap();
    p.write(
        "sub/game.asm",
        "*=$1000\nstart: .byte cmdLineVars.get(\"v\").asNumber()\n",
    );
    p.write("sub/build.cfg", ":v=11\n-odir cfg\n");
    p.succeeds(&[
        "sub/game.asm",
        "--strict-kickass",
        "-cfgfile",
        "build.cfg",
        ":v=22",
        "-odir",
        "out",
        "-symbolfiledir",
        "labels",
        "-vicesymbols",
        "-debugdump",
        "-o",
        "foo.prg",
    ]);
    assert_eq!(p.read("foo.prg").unwrap(), [0, 16, 11]);
    assert!(p.read("foo.dbg").is_some());
    assert!(p.read("game.vs").is_some());
    assert!(p.read("sub/cfg/labels/game.sym").is_some());
    assert!(p.read("sub/cfg/game.dbg").is_none());
    p.succeeds(&[
        "sub/game.asm",
        "-cfgfile",
        "build.cfg",
        ":v=22",
        "-odir",
        "out",
    ]);
    assert_eq!(p.read("out/game.prg").unwrap(), [0, 16, 22]);
}

#[test]
fn debugger_uses_instruction_token_columns() {
    let p = Project::new(
        "columns",
        &[(
            "main.asm",
            "*=$1000\nstart:lda #1\n lda.abs $01\n lda arg:#2\n",
        )],
    );
    p.succeeds(&["main.asm", "-debugdump"]);
    let xml = String::from_utf8(p.read("main.dbg").unwrap()).unwrap();
    for row in [
        "$1000,$1001,1,2,7,2,9",
        "$1002,$1004,1,3,2,3,4",
        "Default,$1006,arg,1,4,2,4,4",
    ] {
        assert!(xml.contains(row), "{xml}");
    }
}

#[test]
fn build_modes_keep_logs_and_protect_inputs() {
    let p = Project::new(
        "modes",
        &[("main.asm", ".error \"stop\""), ("alt.asm", CODE)],
    );
    p.succeeds(&["main.asm", "-noeval"]);
    p.fails(&["main.asm", "-nooutput", "-log", "report.txt"], "stop");
    assert!(String::from_utf8(p.read("report.txt").unwrap())
        .unwrap()
        .contains("stop"));
    p.fails(
        &[
            "main.asm",
            "-replacefile",
            "main.asm",
            "alt.asm",
            "-log",
            "alt.asm",
        ],
        "Refusing to overwrite",
    );
    assert_eq!(p.read("alt.asm").unwrap(), CODE.as_bytes());
    p.write("check.cfg", "-nooutput\n-warningsoff\n");
    p.succeeds(&["alt.asm", "-cfgfile", "check.cfg", "-symbolfile"]);
    assert!(p.read("alt.prg").is_none() && p.read("alt.sym").is_none());
    p.write(
        "main.asm",
        "*=$1000 \"Code\"\n.byte 1\n*=$1002 \"Code\"\n.byte 2\n*=$2000 \"Data\"\nrts",
    );
    p.succeeds(&["main.asm", "-mbfiles"]);
    assert_eq!(p.read("main_Code.prg").unwrap(), [0, 16, 1, 0, 2]);
    assert_eq!(p.read("main_Data.prg").unwrap(), [0, 32, 0x60]);
    assert!(p.read("main.prg").is_none());
}

#[test]
fn noeval_resolves_imported_names_without_executing_code() {
    let p = Project::new(
        "parse_only",
        &[
            (
                "main.asm",
                "#import \"lib.asm\"\nlda later\n.error \"skip\"\nlater:rts",
            ),
            ("lib.asm", ".macro test(p) {lda #p}"),
        ],
    );
    p.succeeds(&["main.asm", "-noeval", "-symbolfile"]);
    assert!(p.read("main.prg").is_none() && p.read("main.sym").is_none());
    p.write("lib.asm", ".macro test(p) {lda #missing}");
    p.fails(&["main.asm", "-noeval"], "Unknown symbol 'missing'");
}

#[test]
fn block_file_suffixes_and_debug_output_from_config() {
    let p = Project::new(
        "block_names",
        &[
            ("main.asm", "*=$1000 \"Code\"\nrts"),
            ("build.cfg", "-mbfiles\n-debugdump\n-o xyz.dat"),
        ],
    );
    p.succeeds(&["main.asm", "-cfgfile", "build.cfg"]);
    assert_eq!(p.read("xyz.dat_Code").unwrap(), CODE_PRG);
    assert!(p.read("xyz.dbg").is_none());
}

#[test]
fn seed_overrides_config_and_restarts_each_build() {
    let project = Project::new(
        "random_seed",
        &[
            ("main.asm", "*=$1000\n.fill 4,floor(random()*256)"),
            ("build.cfg", "--seed 1\n"),
            ("setter.asm", "*=$1000\n.eval setSeed(7)\n.byte 5"),
        ],
    );
    for seed in ["42", "0", "42"] {
        project.succeeds(&["main.asm", "-cfgfile", "build.cfg", "--seed", seed]);
        let expected = if seed == "42" {
            [0xba, 0xae, 0x4f, 0x46]
        } else {
            [0xbb, 0x3d, 0xa3, 0x8c]
        };
        assert_eq!(&project.read("main.prg").unwrap()[2..], &expected);
    }
    project.fails(&["main.asm", "--seed", "123.5"], "signed 64-bit");
    project.fails(&["setter.asm"], "Unknown function");
}

#[test]
fn config_checks_every_option_and_expands_quoted_paths() {
    let p = Project::new(
        "compound_cfg",
        &[
            ("main.asm", CODE),
            ("build.cfg", r#"-binfile -o "test build.bin" // raw bytes"#),
        ],
    );
    p.succeeds(&["main.asm", "-cfgfile", "build.cfg"]);
    assert_eq!(p.read("test build.bin"), Some(vec![0x60]));
    p.write("build.cfg", "-symbolfile --allow-exec-plugins");
    p.fails(
        &["main.asm", "-cfgfile", "build.cfg"],
        "unsupported configuration option",
    );
    p.write("build.cfg", "-o \"bad");
    p.fails(
        &["main.asm", "-cfgfile", "build.cfg"],
        "unterminated quoted value",
    );
}

#[test]
fn project_outputs_and_new_block_directories() {
    let p = Project::new("nested_strict", &[("main.asm", CODE)]);
    fs::create_dir_all(p.path("demo/src")).unwrap();
    p.write("demo/src/main.asm", CODE);
    p.write(
        "demo/dropkick.json",
        r#"{"entry":"src/main.asm","strictKickass":true,"output":"build"}"#,
    );
    p.succeeds(&["--project", "demo/dropkick.json"]);
    assert_eq!(p.read("demo/build/main.prg").unwrap(), CODE_PRG);
    p.succeeds(&["main.asm", "-mbfiles", "-o", "out/new/x.prg"]);
    assert!(p.read("out/new/x_Unnamed.prg").is_some());
}
#[test]
fn analysis_errors_fail_the_command() {
    let p = Project::new("analysis_error", &[]);
    let mut child = p
        .command(&["--analyze"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(br#"{"op":"execution","input":{"studio":"compare","version":99}}"#)
        .unwrap();
    let r = child.wait_with_output().unwrap();
    assert!(!r.status.success());
    assert!(String::from_utf8_lossy(&r.stdout).contains("error"));
}
#[test]
fn plugin_timeout_and_secret_filter() {
    let p = Project::new(
        "plugin_limits",
        &[("main.asm", "*=$1000\n.modify P() { .byte 1 }\n")],
    );
    let r = p
        .command(&["main.asm", "-plugin", "P=test -z \"$U64_PASSWORD\" && cat"])
        .env("U64_PASSWORD", "private")
        .output()
        .unwrap();
    assert!(r.status.success(), "{:?}", r.stderr);
    let r = p
        .command(&["main.asm", "-plugin", "P=sleep 5"])
        .env("DROPKICK_PLUGIN_TIMEOUT_MS", "100")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&r.stderr).contains("timeout"));
}

#[test]
fn help_and_watch_configuration_boundaries() {
    let p = Project::new(
        "help-options",
        &[("main.asm", CODE), ("bad.cfg", "--u64 example.invalid")],
    );
    let output = p.command(&["--help"]).output().unwrap();
    let help = String::from_utf8_lossy(&output.stderr);
    for flag in ["--target", "--version", "--analyze"] {
        assert!(help.contains(flag));
    }
    let bad = p
        .command(&["main.asm", "-cfgfile", "bad.cfg"])
        .output()
        .unwrap();
    assert!(!bad.status.success());
    assert!(String::from_utf8_lossy(&bad.stderr).contains("unsupported configuration"));
}

#[test]
fn report_is_complete_confined_and_omits_secrets() {
    let p = Project::new("build-report", &[("main.asm", CODE)]);
    p.succeeds(&[
        "main.asm",
        "--build-report",
        "out/report.json",
        ":private=hidden-value",
    ]);
    let bytes = fs::read(p.path("out/report.json")).unwrap();
    let r: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(r["version"], 1);
    assert_eq!(r["snapshot"]["emissions"][0]["bytes"], "60");
    assert_eq!(r["engine"]["source"].as_str().unwrap().len(), 64);
    assert_eq!(r["artifacts"][0]["sha256"], r["default"]["sha256"]);
    assert!(!String::from_utf8(bytes).unwrap().contains("hidden-value"));
    assert!(!p
        .command(&["main.asm", "--build-report", "main.asm"])
        .output()
        .unwrap()
        .status
        .success());
    p.write("main.asm", "lda #missing");
    assert!(!p
        .command(&["main.asm", "--build-report", "fail.json"])
        .output()
        .unwrap()
        .status
        .success());
    let bad: serde_json::Value =
        serde_json::from_slice(&fs::read(p.path("fail.json")).unwrap()).unwrap();
    assert_eq!(bad["ok"], false);
    assert!(bad["diagnostics"][0]["code"].is_string());
}

#[test]
fn report_records_resolved_project_selection() {
    let p = Project::new(
        "selection",
        &[
            ("main.asm", CODE),
            (
                "dropkick.json",
                r#"{"entry":"main.asm","profiles":{"fast":{"seed":9}},"defaultProfile":"fast","targets":{"intro":{"seed":13}}}"#,
            ),
        ],
    );
    p.succeeds(&[
        "--project",
        "dropkick.json",
        "--target",
        "intro",
        "--build-report",
        "out.json",
    ]);
    let report: serde_json::Value =
        serde_json::from_slice(&fs::read(p.path("out.json")).unwrap()).unwrap();
    assert_eq!(report["project"]["profile"], "fast");
    assert_eq!(report["project"]["target"], "intro");
    assert_eq!(report["project"]["seed"], "13");
}
