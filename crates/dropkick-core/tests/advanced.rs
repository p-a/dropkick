use dropkick_core::{assemble, AssembleOptions, AssembleResult, MemoryFileProvider};

fn build(source: &str, strict: bool) -> AssembleResult {
    let mut files = MemoryFileProvider::new();
    files.add_text("main.asm", source.to_owned());
    assemble(
        "main.asm",
        &files,
        &AssembleOptions {
            strict_kickass: strict,
            ..Default::default()
        },
    )
}

#[test]
fn mega65_instruction_table_is_an_extension() {
    let mut source = String::from("*=$1000\n.cpu _45gs02\n");
    let mut expected = vec![0, 16];
    for line in include_str!("mega.txt").lines().skip(1) {
        let (hex, instruction) = line.split_once(' ').unwrap();
        source.push_str(instruction);
        source.push('\n');
        expected.extend(
            (0..hex.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()),
        );
    }
    let result = build(&source, false);
    assert!(result.first_error().is_none(), "{:?}", result.first_error());
    assert_eq!(result.prg_bytes(), expected);
    assert!(build(&source, true).first_error().is_some());
}

#[test]
fn disk_directory_and_chained_sectors() {
    let result = build(include_str!("projects/disk/main.asm"), true);
    assert!(result.first_error().is_none(), "{:?}", result.first_error());
    let (name, image) = &result.extra_files[0];
    assert_eq!(name, "test.d64");
    assert_eq!(image.len(), 174848);
    assert_eq!(&image[91392 + 144..91392 + 149], b"HELLO");
    assert_eq!(&image[91648..91653], &[0, 255, 130, 1, 0]);
    assert_eq!(&image[..6], &[1, 10, 0, 16, 0, 1]);
    assert_eq!(&image[2560..2562], &[1, 20]);
    assert_eq!(&image[5120..5122], &[0, 45]);
    assert!(build(
        ".disk [filename=\"a.d64\"] { [segments=\"Missing\"] }",
        true
    )
    .first_error()
    .is_some());
}

#[test]
fn picture_palette_and_multicolor_stride() {
    let mut files = MemoryFileProvider::new();
    files.add_text(
        "main.asm",
        include_str!("projects/pixels/main.asm").to_owned(),
    );
    files.add_bytes(
        "test.png",
        include_bytes!("projects/pixels/test.png").to_vec(),
    );
    let result = assemble("main.asm", &files, &AssembleOptions::default());
    assert_eq!(result.prg_bytes(), [0, 16, 0xcc, 0x6c, 0x30, 0x90]);
}

#[test]
fn random_stream_restarts_for_each_build() {
    let source = "*=$1000\n.fill 32, floor(random()*256)";
    let first = build(source, true).prg_bytes();
    assert_eq!(first.len(), 34);
    assert!(first[2..].windows(2).any(|p| p[0] != p[1]));
    assert_eq!(first, build(source, true).prg_bytes());
}

#[test]
fn disk_headers_depend_on_type_and_explicit_override() {
    for kind in ["prg", "PrG<", "seq", "SEQ<", "del", "usr", "rel"] {
        for (flag, raw) in [
            ("", !kind.to_ascii_lowercase().starts_with("prg")),
            ("noStartAddr,", true),
            ("noStartAddr=false,", false),
        ] {
            let source = format!(
                r#".disk [filename="test.d64"] {{ [{flag}name="T",type="{kind}",segments="A"] }}
.segment A [start=$2000]
.byte $aa,$bb"#
            );
            let result = build(&source, true);
            assert!(!result.has_errors(), "{:?}", result.first_error());
            let image = &result.extra_files[0].1;
            let expected: &[u8] = if raw {
                &[0, 3, 0xaa, 0xbb]
            } else {
                &[0, 5, 0, 32, 0xaa, 0xbb]
            };
            assert_eq!(&image[..expected.len()], expected, "{kind} {flag}");
        }
    }
}

#[test]
fn disk_limits_and_duplicate_parameters() {
    let repeated = |n, body: &str| {
        format!(
            r#".disk [filename="test.d64"] {{ {} }}
{body}"#,
            vec![r#"[name="T",segments="A"]"#; n].join(",\n")
        )
    };
    let small = ".segment A [start=$1000]\n.byte 1";
    assert!(!build(&repeated(144, small), true).has_errors());
    assert!(build(&repeated(145, small), true).has_errors());
    assert!(build(&repeated(4, ".segment A [start=0]\n.fill 50000,0"), true).has_errors());
    for src in [
        r#".disk [filename="a",filename="b"] { [name="X"] }"#,
        r#".disk [filename="a"] { [name="X",name="Y"] }"#,
    ] {
        assert!(build(src, true).has_errors());
    }
}

#[test]
fn cyclic_locking_terminates_and_reaches_shared_lists() {
    let source = r#"*=$1000
.var a=List()
.var b=List().add(a)
.eval a.add(b,b,a)
.eval a.lock()
.byte b.size()"#;
    for strict in [true, false] {
        assert_eq!(build(source, strict).prg_bytes(), [0, 16, 1]);
        let result = build(&format!("{source}\n.eval b.add(3)"), strict);
        assert_eq!(
            result.first_error().unwrap().code.as_str(),
            "LockedCollection"
        );
    }
}

#[test]
fn picture_edges_and_palette_validation() {
    let mut files = MemoryFileProvider::new();
    files.add_bytes("9.png", include_bytes!("projects/graphics/9.png").to_vec());
    for (expr, code) in [
        ("p.getPixel(9,0)", "IndexOutOfBounds"),
        ("p.getMulticolorByte(2,0)", "IndexOutOfBounds"),
        ("p.getSinglecolorByte(-1,0)", "IndexOutOfBounds"),
        ("p.getSinglecolorByte(1,1)", "IndexOutOfBounds"),
        (
            "LoadPicture(\"9.png\",List().add(\"bad\")).width",
            "TypeMismatch",
        ),
    ] {
        files.add_text(
            "main.asm",
            format!("*=$1000\n.var p=LoadPicture(\"9.png\")\n.byte {expr}"),
        );
        let result = assemble("main.asm", &files, &AssembleOptions::default());
        assert_eq!(result.first_error().unwrap().code.as_str(), code);
    }
    files.add_text("main.asm","*=$1000\n.var p=LoadPicture(\"9.png\")\n.var e=LoadPicture(\"9.png\",List())\n.byte p.getSinglecolorByte(1,0),p.getMulticolorByte(1,0),e.getSinglecolorByte(0,0)".to_owned());
    assert_eq!(
        assemble("main.asm", &files, &AssembleOptions::default()).prg_bytes(),
        [0, 16, 128, 64, 0]
    );
}

#[test]
fn disk_extensions_have_explicit_geometry() {
    let source = |options: &str| {
        format!(
            r#".disk [filename="test.img",{options}] {{ [name="T",segments="A"] }}
.segment A [start=$2000]
.byte $aa,$bb"#
        )
    };
    for tracks in 35..=40 {
        let d64 = source(&format!("tracks={tracks}"));
        let result = build(&d64, false);
        assert_eq!(
            result.extra_files[0].1.len(),
            174848 + (tracks - 35) * 17 * 256
        );
        assert!(build(&d64, true).has_errors());
        let g64 = source(&format!("format=\"g64\",tracks={tracks}"));
        let result = build(&g64, false);
        let bytes = &result.extra_files[0].1;
        assert_eq!(&bytes[..10], b"GCR-1541\x00\x54");
        for track in 0..42 {
            let at = 12 + 8 * track;
            let pos = u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap()) as usize;
            assert_eq!(pos != 0, track < tracks);
            assert_eq!(&bytes[at + 4..at + 8], &[0; 4]);
            if pos != 0 {
                assert_eq!(&bytes[pos + 2..pos + 7], &[255; 5]);
            }
        }
        assert!(build(&g64, true).has_errors());
    }
    let d81 = source("format=\"d81\"");
    assert!(build(&d81, true).has_errors());
    let result = build(&d81, false);
    let bytes = &result.extra_files[0].1;
    assert_eq!(bytes.len(), 819200);
    let header = 39 * 40 * 256;
    assert_eq!(&bytes[header..header + 4], &[40, 3, 68, 0]);
    assert_eq!(&bytes[header + 256..header + 260], &[40, 2, 68, 187]);
    assert_eq!(&bytes[header + 512..header + 516], &[0, 255, 68, 187]);
    assert_eq!(&bytes[header + 768..header + 773], &[0, 255, 130, 1, 0]);
    for invalid in [
        "tracks=34",
        "tracks=41",
        "tracks=35.1",
        "format=\"d81\",tracks=40",
        "tracks=35,format=\"d81\"",
    ] {
        assert!(build(&source(invalid), false).has_errors(), "{invalid}");
    }
}

#[test]
fn full_directory_sector_reserves_the_next_without_linking_it() {
    for count in [7, 8, 9, 16, 144] {
        let rows = vec![r#"[name="A"]"#; count].join(",\n");
        let result = build(&format!(".disk [filename=\"a.d64\"] {{ {rows} }}"), true);
        let image = &result.extra_files[0].1;
        assert_eq!(image[91464], 17u8.saturating_sub((count / 8) as u8));
        assert_eq!(
            &image[91648..91650],
            if count <= 8 { &[0, 255] } else { &[18, 2] }
        );
    }
}

#[test]
fn disk_interleave_and_name_validation() {
    for strict in [true, false] {
        let missing = build(r#".disk [filename="x.d64"] { [type="prg"] }"#, strict);
        assert_eq!(
            missing.first_error().unwrap().code.as_str(),
            "MissingParameter"
        );
        let project = |step| {
            format!(
                r#".disk [filename="x.d64",interleave={step}] {{ [name="",segments="A"] }}
.segment A [start=$2000]
.fill 2000,i"#
            )
        };
        let zero = build(&project(0), strict);
        assert!(!zero.has_errors());
        assert_eq!(zero.extra_files, build(&project(1), strict).extra_files);
        assert!(build(&project(-1), strict).has_errors());
    }
}

#[test]
fn directory_and_sector_limits_for_each_geometry() {
    for (fmt, capacity) in [
        ("commodore", 664),
        ("speeddos", 749),
        ("dolphindos", 749),
        ("d81", 3160),
    ] {
        let limit = if fmt == "d81" { 296 } else { 144 };
        for n in (8..=limit).step_by(8).chain([limit + 1]) {
            let rows = vec![r#"[name="ENTRY"]"#; n].join(",\n");
            let source = format!(r#".disk [filename="test.img",format="{fmt}"] {{ {rows} }}"#);
            assert_eq!(build(&source, false).has_errors(), n > limit, "{fmt} {n}");
        }
        for extra in [0, 1] {
            let mut rows = vec![r#"[name="A",segments="A"]"#; capacity / 200];
            rows.push(r#"[name="B",segments="B"]"#);
            let tail = (capacity % 200 + extra) * 254 - 2;
            let source = format!(
                r#".disk [filename="test.img",format="{fmt}"] {{ {} }}
.segment A [start=$1000]
.fill 50798,0
.segment B [start=$1000]
.fill {tail},0"#,
                rows.join(",\n")
            );
            let result = build(&source, false);
            assert_eq!(
                result.has_errors(),
                extra == 1,
                "{fmt} {:?}",
                result.first_error()
            );
            if extra == 1 {
                assert!(result.first_error().unwrap().message.contains("Disk full"));
            }
        }
    }
}

#[test]
fn kick525_operand_and_disk_probes() {
    let r = build("*=$1000\n.cpu _65c02\nstz flag: $1234\nstz %111", true);
    assert_eq!(r.prg_bytes(), [0, 16, 156, 52, 18, 100, 7]);
    let r = build("*=$1000\nlda reg+$100\n.zp { .label reg=$10 }", true);
    assert_eq!(r.prg_bytes(), [0, 16, 165, 16]);
    assert!(r.diagnostics.iter().any(|d| d.message.contains("low byte")));
    assert_eq!(
        build(
            "*=$1000\n.label alias=reg\nlda alias+$100\n.zp { .label reg=$10 }",
            true
        )
        .prg_bytes(),
        [0, 16, 173, 16, 1]
    );
    for (fmt, offset) in [("speeddos", 176), ("dolphindos", 196)] {
        let r=build(&format!(".disk [filename=\"a.d64\",format=\"{fmt}\"] {{ [name=\"X\",segments=\"A\"] }}\n.segment A [start=$2000]\n.byte 1"),true);
        assert_eq!(
            &r.extra_files[0].1[91392 + offset..91392 + offset + 20],
            &[17, 255, 255, 1].repeat(5)
        );
    }
}
#[test]
fn imported_braces_and_quoted_comments() {
    for src in ["}", ".if (true) { nop"] {
        let mut files = MemoryFileProvider::new();
        files.add_text("main.asm", "*=$1000\n#import \"part.asm\"\n".to_string());
        files.add_text("part.asm", src.to_string());
        let result = assemble("main.asm", &files, &Default::default());
        assert!(result
            .first_error()
            .unwrap()
            .message
            .contains("imported file"));
    }
    assert!(!build(
        "*=$1000\ncmp #'\"' /*\n#import \"missing.asm\"\n*/\nrts",
        false
    )
    .has_errors());
    assert!(build("*=$1000\n.text \"a\\nb\"", false)
        .diagnostics
        .iter()
        .any(|d| d.message.contains("escape")));
}

#[test]
fn mnemonic_names_inside_expressions_are_operands() {
    for name in ["tab", "row", "map", "stz", "bra", "lda"] {
        let source = format!("*=$1000\n.var {name}=5\n.byte {name} %10,({name} %10)");
        assert_eq!(build(&source, false).prg_bytes(), [0, 16, 5, 5], "{name}");
        assert!(build(&source, true).has_errors());
    }
    assert_eq!(
        build(".cpu _65c02\n*=$1000\nstart: stz %10", false).prg_bytes(),
        [0, 16, 0x64, 2]
    );
}

#[test]
fn modulo_after_conditional_and_loop_separators() {
    let r=build("*=$1000\n.var row=5\n.byte false ? 0 : row %10\n.for(var i=0; row %10 > i; i++) { .byte i }",false);
    assert_eq!(
        r.prg_bytes(),
        [0, 16, 5, 0, 1, 2, 3, 4],
        "{:?}",
        r.diagnostics
    );
}

#[test]
fn qualified_modulo_does_not_consume_a_binary_literal() {
    let source = "*=$1000\n.namespace foo { .const x=27 }\n.byte foo.x %10, foo.x % 10, (foo.x%10)";
    assert_eq!(build(source, false).prg_bytes(), [0, 16, 7, 7, 7]);
    assert!(build(source, true).has_errors());
    let binary = "*=$1000\n.byte %10\nlabel: lda.zp %11";
    assert_eq!(build(binary, true).prg_bytes(), [0, 16, 2, 0xa5, 3]);
}
