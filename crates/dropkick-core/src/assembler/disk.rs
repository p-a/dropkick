//! D64, G64 and D81 output. Keep disk allocation separate from source and segment evaluation.
mod g64;
mod image;
use self::image::Image;
use super::parameters::ParameterContext;
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Format {
    Commodore,
    Speed,
    Dolphin,
    G64,
    D81,
}

impl Format {
    fn tracks(self) -> usize {
        match self {
            Self::D81 => 80,
            Self::Dolphin | Self::Speed => 40,
            _ => 35,
        }
    }
    fn directory(self) -> (usize, usize) {
        if self == Self::D81 {
            (40, 3)
        } else {
            (18, 1)
        }
    }
    fn sectors(self, t: usize) -> usize {
        if self == Self::D81 {
            40
        } else {
            sectors(t)
        }
    }
    fn offset(self, t: usize, s: usize) -> usize {
        if self == Self::D81 {
            ((t - 1) * 40 + s) * 256
        } else {
            offset(t, s)
        }
    }
}

pub(super) struct Disk {
    filename: String,
    title: String,
    id: String,
    format: Format,
    tracks: usize,
    interleave: usize,
    store_in_dir: bool,
    no_split: bool,
    show_info: bool,
    entries: Vec<Entry>,
    pub(super) span: SourceSpan,
}
struct Entry {
    name: String,
    kind: u8,
    hide: bool,
    raw: Option<bool>,
    interleave: usize,
    segments: Vec<String>,
    rules: OutputRules,
    imports: Vec<MemoryBlock>,
}

fn sectors(track: usize) -> usize {
    match track {
        1..=17 => 21,
        18..=24 => 19,
        25..=30 => 18,
        _ => 17,
    }
}
fn offset(track: usize, sector: usize) -> usize {
    ((1..track).map(sectors).sum::<usize>() + sector) * 256
}
const BAM: usize = 17 * 21 * 256;

fn label(dest: &mut [u8], text: &str) {
    dest.fill(0xa0);
    for (byte, ch) in dest.iter_mut().zip(text.encode_utf16()) {
        *byte = crate::encoding::TextEncoding::PetsciiUpper.encode_unit(ch);
    }
}

impl ExecCtx<'_> {
    pub(super) fn exec_disk(
        &mut self,
        params: &[(String, Expr)],
        rows: &[Vec<(String, Expr)>],
        span: &SourceSpan,
    ) {
        if self.strict_kickass {
            for group in std::iter::once(params).chain(rows.iter().map(Vec::as_slice)) {
                let mut keys = HashSet::new();
                for (key, expr) in group {
                    if !keys.insert(key) {
                        self.error_code(
                            DiagnosticCode::UnknownParameter,
                            format!("Duplicate parameter '{key}'"),
                            &expr.span,
                        );
                        return;
                    }
                }
            }
        }
        let mut disk = Disk {
            filename: String::new(),
            title: "UNNAMED".into(),
            id: "   2A".into(),
            format: Format::Commodore,
            tracks: 0,
            interleave: 10,
            store_in_dir: false,
            no_split: false,
            show_info: false,
            entries: Vec::new(),
            span: span.clone(),
        };
        for (key, expr) in params {
            let value = self.eval_expr(expr);
            if value.is_unresolved() {
                self.pass.convergence.unresolved += 1;
                return;
            }
            match key.as_str() {
                "filename" => {
                    let template = self.script_text(&value, &expr.span);
                    let stem = std::path::Path::new(&self.file_stack[0])
                        .file_stem()
                        .and_then(|s| s.to_str())
                        .unwrap_or("out");
                    let stem = stem.to_owned();
                    self.charge(
                        template.len().saturating_add(
                            template.matches("%o").count().saturating_mul(stem.len()),
                        ),
                    );
                    if self.budget.fatal {
                        return;
                    }
                    disk.filename = template.replace("%o", &stem);
                }
                "name" => disk.title = self.script_text(&value, &expr.span),
                "id" => disk.id = self.script_text(&value, &expr.span),
                "format" => {
                    disk.format = match self
                        .script_text(&value, &expr.span)
                        .to_ascii_lowercase()
                        .as_str()
                    {
                        "commodore" => Format::Commodore,
                        "speeddos" => Format::Speed,
                        "dolphindos" => Format::Dolphin,
                        "d64" if !self.strict_kickass => Format::Commodore,
                        "g64" if !self.strict_kickass => Format::G64,
                        "d81" if !self.strict_kickass => Format::D81,
                        _ => {
                            self.error_code(
                                DiagnosticCode::UnknownFileType,
                                "Unknown disk format",
                                span,
                            );
                            return;
                        }
                    }
                }
                "tracks" if !self.strict_kickass => {
                    let Some(n) = value
                        .as_f64()
                        .filter(|n| n.fract() == 0.0 && (35.0..=40.0).contains(n))
                    else {
                        self.error_code(
                            DiagnosticCode::InvalidNumber,
                            "Expected 35 to 40 whole tracks",
                            span,
                        );
                        return;
                    };
                    disk.tracks = n as usize;
                }
                "interleave" => disk.interleave = self.interleave(&value, span),
                "storeFilesInDir" => disk.store_in_dir = self.flag_param(key, &value, span),
                "dontSplitFilesOverDir" => disk.no_split = self.flag_param(key, &value, span),
                "showInfo" => disk.show_info = self.flag_param(key, &value, span),
                _ => self.error_code(
                    DiagnosticCode::UnknownParameter,
                    format!("Unknown disk parameter '{key}'"),
                    span,
                ),
            }
        }
        if disk.tracks == 0 {
            disk.tracks = disk.format.tracks();
        } else if disk.format == Format::D81 {
            self.error_code(
                DiagnosticCode::UnknownParameter,
                "D81 has a fixed 80-track geometry",
                span,
            );
            return;
        }
        if disk.filename.is_empty() {
            self.error_code(
                DiagnosticCode::MissingParameter,
                "Disk needs a filename",
                span,
            );
            return;
        }
        for row in rows {
            // An explicitly empty directory name is legal, an absent name isn't.
            if !row.iter().any(|(key, _)| key == "name") {
                self.error_code(
                    DiagnosticCode::MissingParameter,
                    "Disk entry needs a name",
                    span,
                );
                return;
            }
            self.charge(std::mem::size_of::<Entry>());
            if self.budget.fatal {
                return;
            }
            let mut entry = Entry {
                name: String::new(),
                kind: 0x82,
                hide: false,
                raw: None,
                interleave: disk.interleave,
                segments: Vec::new(),
                rules: OutputRules::default(),
                imports: Vec::new(),
            };
            let mut shared = Vec::new();
            for (key, expr) in row {
                if !matches!(
                    key.as_str(),
                    "name" | "type" | "hide" | "interleave" | "noStartAddr"
                ) {
                    shared.push((key.clone(), expr.clone()));
                    continue;
                }
                let v = self.eval_expr(expr);
                if v.is_unresolved() {
                    self.pass.convergence.unresolved += 1;
                    return;
                }
                match key.as_str() {
                    "name" => entry.name = self.script_text(&v, &expr.span),
                    "type" => {
                        let kind = self.script_text(&v, &expr.span).to_ascii_lowercase();
                        let locked = kind.ends_with('<');
                        let Some(code) = ["del", "seq", "prg", "usr", "rel"]
                            .iter()
                            .position(|k| *k == kind.strip_suffix('<').unwrap_or(&kind))
                        else {
                            self.error_code(
                                DiagnosticCode::UnknownFileType,
                                "Unknown disk file type",
                                span,
                            );
                            return;
                        };
                        entry.kind = 0x80 | code as u8 | if locked { 64 } else { 0 };
                    }
                    "hide" => entry.hide = self.flag_param(key, &v, span),
                    "interleave" => entry.interleave = self.interleave(&v, span),
                    "noStartAddr" => entry.raw = Some(self.flag_param(key, &v, span)),
                    _ => unreachable!(),
                }
            }
            let parsed = self.eval_segment_params(&shared, ParameterContext::File);
            entry.imports = parsed.imports;
            entry.rules = parsed.rules;
            entry.segments = parsed.segments;
            disk.entries.push(entry);
        }
        self.pass.disks.push(disk);
    }

    fn interleave(&mut self, v: &Value, span: &SourceSpan) -> usize {
        match v.as_i64() {
            Some(n) if n >= 0 => n as usize,
            _ => {
                self.error_code(
                    DiagnosticCode::InvalidNumber,
                    "Expected nonnegative interleave",
                    span,
                );
                1
            }
        }
    }

    pub(super) fn disk_output(
        &mut self,
        disk: Disk,
        segments: &HashMap<String, Vec<MemoryBlock>>,
    ) -> Result<OutputFile, String> {
        let image_size = disk.format.offset(disk.tracks + 1, 0);
        let encoded_size = if disk.format == Format::G64 {
            g64::size(disk.tracks)
        } else {
            0
        };
        self.charge(image_size + encoded_size);
        if self.budget.fatal {
            return Err("Disk output exceeds memory limit".into());
        }
        let mut image = Image::new(&disk)?;
        for mut entry in disk.entries {
            let mut blocks = std::mem::take(&mut entry.imports);
            for name in &entry.segments {
                let Some(source) = segments.get(name) else {
                    return Err(format!("Undefined segment '{name}'"));
                };
                self.charge(
                    source
                        .iter()
                        .map(|b| b.bytes.len() + std::mem::size_of_val(b.lines.as_slice()) + 64)
                        .sum(),
                );
                if self.budget.fatal {
                    return Err("Disk input exceeds memory limit".into());
                }
                blocks.extend_from_slice(source);
            }
            let blocks = self.apply_rules(&entry.name, blocks, &entry.rules, &disk.span);
            let blocks = self.modify_output(blocks, &entry.rules, &disk.span);
            if !self.messages.errors.is_empty() {
                return Err("Invalid disk file layout".into());
            }
            let bytes = if !blocks.iter().any(MemoryBlock::has_data) {
                Vec::new()
            } else if entry.raw.unwrap_or(entry.kind & 7 != 2) {
                build_bin(&blocks)
            } else {
                build_prg(&blocks)
            };
            let [track, sector] = image.write(&entry, &bytes, disk.no_split)?;
            if disk.show_info {
                self.messages
                    .logs
                    .push(format!("{} track {track} sector {sector}", entry.name));
            }
        }
        Ok(OutputFile {
            name: disk.filename,
            format: OutputFormat::Bin,
            bytes: if disk.format == Format::G64 {
                g64::from_d64(&image.bytes, disk.tracks)
            } else {
                image.bytes
            },
            lines: Vec::new(),
        })
    }
}
