use std::collections::BTreeMap;

use crate::span::SourceSpan;

/// The source line that emitted a range of bytes in the final pass.
///
/// `#[repr(C)]` with only `u32` fields, so that the WASM host can read a list of these directly.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineEntry {
    /// Address the bytes run at (inside `.pseudopc` this is not where they are loaded).
    pub addr: u32,
    pub len: u32,
    /// Index in `AssembleResult::line_files`.
    pub file: u32,
    /// 1-based line number.
    pub line: u32,
    /// The macro or pseudocommand call that this statement is in: 1 + its index in
    /// `AssembleResult::line_calls`, or 0.
    pub call: u32,
}

/// A macro or pseudocommand call. Every run of the calling statement has one of its own.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LineCall {
    pub file: u32,
    pub line: u32,
    /// The call that this one is in, as in `LineEntry::call`.
    pub parent: u32,
}

/// A line entry and where its bytes are in their block.
#[derive(Debug, Clone, Copy)]
pub(crate) struct BlockLine {
    pub continuation: bool,
    pub column: usize,
    pub offset: u32,
    pub entry: LineEntry,
}

/// A contiguous block of emitted bytes in memory.
#[derive(Debug, Clone)]
pub struct MemoryBlock {
    pub name: String,
    pub start: u32,
    pub bytes: Vec<u8>,
    pub is_virtual: bool,
    /// Statement that started the block.
    pub span: SourceSpan,
    /// The source lines of the bytes. Only filled in passes that record output.
    pub(crate) lines: Vec<BlockLine>,
}

impl MemoryBlock {
    /// Whether the block ends up in an output file.
    pub fn has_data(&self) -> bool {
        !self.is_virtual && !self.bytes.is_empty()
    }

    pub fn last_address(&self) -> usize {
        (self.start as usize + self.bytes.len()).saturating_sub(1)
    }

    pub(crate) fn describe(&self) -> String {
        let name = if self.name.is_empty() {
            "Unnamed"
        } else {
            &self.name
        };
        format!(
            "memory block '{name}' (${:04x}-${:04x})",
            self.start,
            self.last_address()
        )
    }
}

/// Combine blocks that overlap. Where they do, the later block in the list wins.
pub(crate) fn merge_overlaps(blocks: Vec<MemoryBlock>) -> Vec<MemoryBlock> {
    let mut order: Vec<usize> = (0..blocks.len())
        .filter(|&i| blocks[i].has_data())
        .collect();
    order.sort_by_key(|&i| blocks[i].start);
    // Groups of overlapping blocks as (first address, last address, block indices)
    let mut groups: Vec<(usize, usize, Vec<usize>)> = Vec::new();
    for i in order {
        let (start, last) = (blocks[i].start as usize, blocks[i].last_address());
        match groups.last_mut() {
            Some(group) if start <= group.1 => {
                group.1 = group.1.max(last);
                group.2.push(i);
            }
            _ => groups.push((start, last, vec![i])),
        }
    }
    groups
        .into_iter()
        .map(|(start, last, mut members)| {
            if members.len() == 1 {
                return blocks[members[0]].clone();
            }
            members.sort_unstable();
            let mut bytes = vec![0; last - start + 1];
            for block in members.iter().map(|&i| &blocks[i]) {
                let offset = block.start as usize - start;
                bytes[offset..offset + block.bytes.len()].copy_from_slice(&block.bytes);
            }
            let members: Vec<MemoryBlock> = members.iter().map(|&i| blocks[i].clone()).collect();
            let first = &members[0];
            MemoryBlock {
                name: first.name.clone(),
                start: start as u32,
                bytes,
                is_virtual: false,
                span: first.span.clone(),
                lines: merge_lines(start as u32, &members),
            }
        })
        .collect()
}

/// The lines of blocks that are combined into one that begins at `start`. Where blocks overlap
/// the later one wins, and a statement that lost its first bytes is left out.
pub(crate) fn merge_lines(start: u32, blocks: &[MemoryBlock]) -> Vec<BlockLine> {
    let real = || blocks.iter().filter(|b| b.has_data()).enumerate();
    if real().all(|(_, b)| b.lines.is_empty()) {
        return Vec::new();
    }
    let mut spans: Vec<(usize, usize)> = real()
        .map(|(_, b)| (b.start as usize, b.last_address()))
        .collect();
    spans.sort_unstable_by_key(|&(from, _)| from);
    if !spans.windows(2).any(|w| w[0].1 >= w[1].0) {
        return real()
            .flat_map(|(_, block)| {
                let base = block.start - start;
                block.lines.iter().map(move |line| BlockLine {
                    offset: base + line.offset,
                    entry: line.entry,
                    ..*line
                })
            })
            .collect();
    }
    let end = real().map(|(_, b)| b.last_address() + 1).max().unwrap_or(0);
    let mut owner = vec![0u32; end.saturating_sub(start as usize)];
    for (i, block) in real() {
        let from = (block.start - start) as usize;
        owner[from..from + block.bytes.len()].fill(i as u32);
    }
    real()
        .flat_map(|(i, block)| {
            block
                .lines
                .iter()
                .map(move |line| (i as u32, block.start, line))
        })
        .filter_map(|(i, block_start, line)| {
            let offset = block_start - start + line.offset;
            let own = &owner[offset as usize..][..line.entry.len as usize];
            let len = own.iter().take_while(|&&o| o == i).count() as u32;
            let entry = LineEntry { len, ..line.entry };
            (len > 0).then_some(BlockLine {
                offset,
                entry,
                ..*line
            })
        })
        .collect()
}

/// The lines of an output file that consists of `blocks`.
pub(crate) fn output_lines(blocks: &[MemoryBlock]) -> Vec<LineEntry> {
    let start = blocks
        .iter()
        .filter(|b| b.has_data())
        .map(|b| b.start)
        .min();
    let end = blocks
        .iter()
        .filter(|b| b.has_data())
        .map(MemoryBlock::last_address)
        .max();
    match (start, end) {
        (Some(start), Some(end)) if end - (start as usize) < crate::limits::MAX_OUTPUT_BYTES => {
            let mut rows: Vec<LineEntry> = Vec::new();
            for record in merge_lines(start, blocks) {
                if record.continuation {
                    if let Some(last) = rows.last_mut().filter(|last| {
                        last.addr + last.len == record.entry.addr
                            && last.line == record.entry.line
                            && last.file == record.entry.file
                            && last.call == record.entry.call
                    }) {
                        last.len += record.entry.len;
                        continue;
                    }
                }
                rows.push(record.entry);
            }
            rows
        }
        _ => Vec::new(),
    }
}

/// Build a C64 PRG file (2-byte little-endian load address + contiguous memory
/// spanning from lowest non-virtual address to highest non-virtual address,
/// zero-filling any gaps between blocks).
pub fn build_prg(blocks: &[MemoryBlock]) -> Vec<u8> {
    let real_blocks: Vec<&MemoryBlock> = blocks.iter().filter(|b| b.has_data()).collect();
    if real_blocks.is_empty() {
        return vec![0x00, 0x00];
    }
    let min_addr = real_blocks.iter().map(|b| b.start as usize).min().unwrap();
    let max_end = real_blocks
        .iter()
        .map(|b| b.start as usize + b.bytes.len())
        .max()
        .unwrap();
    let len = max_end.saturating_sub(min_addr);
    // Cap contiguous PRG output at 16 MiB to guard against runaway gap allocations
    if len > crate::limits::MAX_OUTPUT_BYTES {
        return vec![0x00, 0x00];
    }
    let mut out = vec![0u8; 2 + len];
    out[0] = (min_addr & 0xff) as u8;
    out[1] = ((min_addr >> 8) & 0xff) as u8;
    for b in real_blocks {
        let off = 2 + (b.start as usize - min_addr);
        out[off..off + b.bytes.len()].copy_from_slice(&b.bytes);
    }
    out
}

/// Build raw binary without the 2-byte PRG load address.
pub fn build_bin(blocks: &[MemoryBlock]) -> Vec<u8> {
    let prg = build_prg(blocks);
    if prg.len() > 2 {
        prg[2..].to_vec()
    } else {
        Vec::new()
    }
}

/// Hierarchical symbol table node for KickAss `.sym` output.
#[derive(Debug, Clone, Default)]
pub struct SymbolScope {
    pub labels: BTreeMap<String, i64>,
    pub children: BTreeMap<String, SymbolScope>,
}

/// Format KickAss `.sym` file contents (flat map).
pub fn format_symbol_file(symbols: &BTreeMap<String, i64>) -> String {
    let mut s = String::new();
    for (name, val) in symbols {
        if *val >= 0 && *val <= 0xffff {
            s.push_str(&format!(".label {name}=${val:x}\n"));
        } else {
            s.push_str(&format!(".label {name}={val}\n"));
        }
    }
    s
}

/// Format KickAss hierarchical `.sym` file contents with `.namespace` and scoped `.label` blocks.
pub fn format_symbol_tree(root: &SymbolScope) -> String {
    fn write_scope(scope: &SymbolScope, indent: usize, out: &mut String) {
        let pad = "  ".repeat(indent);
        for (name, val) in &scope.labels {
            let val_str = if *val >= 0 && *val <= 0xffff {
                format!("${val:x}")
            } else {
                format!("{val}")
            };
            if let Some(child) = scope.children.get(name) {
                out.push_str(&format!("{pad}.label {name}={val_str} {{\n"));
                write_scope(child, indent + 1, out);
                out.push_str(&format!("{pad}}}\n"));
            } else {
                out.push_str(&format!("{pad}.label {name}={val_str}\n"));
            }
        }
        for (name, child) in &scope.children {
            if scope.labels.contains_key(name) {
                continue;
            }
            out.push_str(&format!("{pad}.namespace {name} {{\n"));
            write_scope(child, indent + 1, out);
            out.push_str(&format!("{pad}}}\n"));
        }
    }
    let mut out = String::new();
    write_scope(root, 0, &mut out);
    out
}

/// Format VICE monitor label file (`.vs`) from a hierarchical symbol tree.
/// Unique names emit as `.name`; colliding names across scopes are disambiguated
/// with `__0`, `__1`, ... (matching KickAssembler's VICE symbol output).
pub fn format_vice_symbols_tree(root: &SymbolScope) -> String {
    fn collect<'a>(scope: &'a SymbolScope, entries: &mut Vec<(&'a str, i64)>) {
        for (name, &val) in &scope.labels {
            if (0..=0xffff).contains(&val) {
                entries.push((name.as_str(), val));
            }
        }
        for child in scope.children.values() {
            collect(child, entries);
        }
    }

    let mut entries = Vec::new();
    collect(root, &mut entries);

    let mut totals: BTreeMap<&str, usize> = BTreeMap::new();
    for &(name, _) in &entries {
        *totals.entry(name).or_insert(0) += 1;
    }

    let mut seen: BTreeMap<&str, usize> = BTreeMap::new();
    let mut out = String::new();
    for (name, val) in entries {
        if totals[name] > 1 {
            let idx = seen.entry(name).or_insert(0);
            out.push_str(&format!("al C:{val:04x} .{name}__{idx}\n"));
            *idx += 1;
        } else {
            out.push_str(&format!("al C:{val:04x} .{name}\n"));
        }
    }
    out
}

/// Format VICE monitor label file (`.vs`).
pub fn format_vice_symbols(symbols: &BTreeMap<String, i64>) -> String {
    let mut s = String::new();
    for (name, val) in symbols {
        if *val >= 0 && *val <= 0xffff {
            s.push_str(&format!("al C:{val:04x} .{name}\n"));
        }
    }
    s
}

/// Format a human-readable KickAss-style memory map.
pub fn format_memory_map(blocks: &[MemoryBlock]) -> String {
    let mut s = String::from("Memory Map\n----------\n");
    append_memory_map(&mut s, blocks);
    s
}
pub(crate) fn append_memory_map(s: &mut String, blocks: &[MemoryBlock]) {
    for b in blocks {
        if b.bytes.is_empty() {
            continue;
        }
        let end = b.last_address();
        let virt = if b.is_virtual { " (virtual)" } else { "" };
        let label = if b.name.is_empty() {
            "Untitled"
        } else {
            b.name.as_str()
        };
        s.push_str(&format!(
            "  ${:04x}-${:04x} {}{}\n",
            b.start, end, label, virt
        ));
    }
}
