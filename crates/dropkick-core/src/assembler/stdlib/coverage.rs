//! Exercise the real call path, including receiver dispatch and argument checks.
use super::*;
use crate::{assemble, MemoryFileProvider};

fn files() -> MemoryFileProvider {
    let mut files = MemoryFileProvider::new();
    files.add_bytes("bin", vec![42]);
    let mut header = vec![0; 0x77];
    header[..10].copy_from_slice(b"PSID\0\x01\0\x76\x10\0");
    header[0x76] = 42;
    files.add_bytes("sid", header);
    let mut png = std::io::Cursor::new(Vec::new());
    image::RgbImage::new(8, 1)
        .write_to(&mut png, image::ImageFormat::Png)
        .unwrap();
    files.add_bytes("pic", png.into_inner());
    files
}

fn check(files: &mut MemoryFileProvider, call: &str, error: Option<DiagnosticCode>) {
    files.add_text(
        "test.asm",
        format!("*=$1000\n.struct Sample {{ member }}\n.eval {call}\n.byte 42"),
    );
    let result = assemble("test.asm", files, &Default::default());
    assert_eq!(
        result.first_error().map(|d| d.code),
        error,
        "{call}: {:?}",
        result.diagnostics
    );
    if error.is_none() {
        assert_eq!(result.bin_bytes(), [42], "{call}");
    }
}

#[test]
fn every_builtin_and_method_accepts_a_sample_and_rejects_bad_arguments() {
    let mut files = files();
    for (receiver, names) in [
        ("", Constructor::NAMES),
        ("", Geometry::NAMES),
        ("Vector(1,2,3).", VectorMethod::NAMES),
        ("Matrix().", MatrixMethod::NAMES),
        ("Sample(0).", StructMethod::NAMES),
        (r#"createFile("x")."#, FileMethod::NAMES),
        ("", IntegerFormat::NAMES),
        ("", MathFunction::NAMES),
        ("List(1).", ListMethod::NAMES),
        ("Hashtable().", MapMethod::NAMES),
        ("\"a\".", StringMethod::NAMES),
        ("CmdArgument(1,1).", ArgumentMethod::NAMES),
        ("LoadSid(\"sid\").", SidMethod::NAMES),
        ("LoadBinary(\"bin\").", BinaryMethod::NAMES),
        ("LoadPicture(\"pic\").", PictureMethod::NAMES),
    ] {
        for &name in names {
            let args = match (receiver, name) {
                ("", "Matrix") | (_, "getX" | "getY" | "getZ") => "",
                ("", "PerspectiveMatrix") => "1",
                ("", "Vector" | "MoveMatrix" | "ScaleMatrix" | "RotationMatrix") => "1,2,3",
                (_, "X") => "Vector(1,2,3)",
                ("Matrix().", "get") => "1,2",
                ("Matrix().", "set") => "1,2,3",
                ("", "List" | "Hashtable" | "random") => "",
                ("", "LoadSid") => "\"sid\"",
                ("", "LoadPicture") => "\"pic\"",
                ("", "LoadBinary" | "LoadFile" | "createFile") => "\"bin\"",
                (
                    "",
                    "hypot" | "IEEEremainder" | "CmdArgument" | "pow" | "atan2" | "min" | "max"
                    | "mod",
                ) => "1,1",
                ("", _)
                    if MathFunction::NAMES.contains(&name)
                        || IntegerFormat::NAMES.contains(&name) =>
                {
                    "1"
                }
                (
                    _,
                    "getStructName" | "getNoOfFields" | "getFieldNames" | "writeln" | "asBoolean"
                    | "shuffle" | "size" | "length" | "reverse" | "sort" | "lock" | "keys"
                    | "toUpperCase" | "toLowerCase" | "trim" | "getType" | "getValue" | "getSize",
                ) => "",
                (_, "addAll") => "List()",
                (
                    _,
                    "add" | "get" | "remove" | "contains" | "containsKey" | "charAt" | "getData"
                    | "uget",
                ) => "0",
                (_, "set" | "getPixel" | "getSinglecolorByte" | "getMulticolorByte") => "0,0",
                (_, "put" | "substring") => "0,1",
                (_, "asNumber") => "16",
                (_, "indexOf" | "startsWith" | "endsWith" | "split") => "\"a\"",
                (_, "replace") => "\"a\",\"b\"",
                _ => panic!("Add a valid invocation for {receiver}{name}"),
            };
            check(&mut files, &format!("{receiver}{name}({args})"), None);
            // add accepts any number of arguments of any type.
            if name == "add" {
                check(
                    &mut files,
                    "List().lock().add(1)",
                    Some(DiagnosticCode::LockedCollection),
                );
            } else {
                check(
                    &mut files,
                    &format!("{receiver}{name}(1,2,3,4,5)"),
                    Some(DiagnosticCode::InvalidArgumentCount),
                );
            }
        }
    }
}
