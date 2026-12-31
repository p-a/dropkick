use super::*;

enum SegmentSwitch {
    Resume,
    StartBlock { is_virtual: bool },
}

impl<'a> ExecCtx<'a> {
    pub(super) fn define_segment(&mut self, name: &str, params: SegmentParams, span: &SourceSpan) {
        if self.memory.segments.contains_key(name) {
            self.error_code(
                DiagnosticCode::DuplicateSymbol,
                format!("Segment '{name}' is already defined"),
                span,
            );
            return;
        }
        let mut start = params.start;
        if let Some(after) = &params.start_after {
            self.previous.uses_start_after = true;
            start = self.previous.segment_ends.get(after).copied();
            if start.is_none() {
                self.pass.convergence.unresolved += 1;
                self.error_code(
                    DiagnosticCode::UnknownSegment,
                    format!("Unknown segment '{after}'"),
                    span,
                );
            }
        }
        if let Some(align) = params.align {
            start = Some(start.unwrap_or(DEFAULT_PC).next_multiple_of(align));
        }
        self.memory.segment_order.push(name.to_string());
        self.memory.segments.insert(
            name.to_string(),
            SegmentState::new(start, params, span.clone()),
        );
    }

    pub(super) fn switch_segment(&mut self, name: &str, span: &SourceSpan) {
        if self.memory.current_segment == name {
            return;
        }
        match self.memory.switch_segment(name) {
            Ok(start) => {
                self.lines.last_emit = None;
                if let SegmentSwitch::StartBlock { is_virtual } = start {
                    self.start_block(self.memory.output.pc, name.to_string(), is_virtual);
                }
            }
            Err((code, message)) => self.error_code(code, message, span),
        }
    }

    /// Report blocks that are out of bounds or that overwrite each other.
    /// Returns false when the blocks cannot be combined.
    pub(super) fn check_blocks(
        &mut self,
        what: &str,
        blocks: &[MemoryBlock],
        rules: &OutputRules,
    ) -> bool {
        let mut real: Vec<&MemoryBlock> = blocks.iter().filter(|b| b.has_data()).collect();
        let mut problems: Vec<(DiagnosticCode, String, SourceSpan)> = Vec::new();
        if rules.min.is_some() || rules.max.is_some() {
            let min = rules.min.unwrap_or(0) as usize;
            let max = rules.max.map_or(usize::MAX, |m| m as usize);
            let bounds = match rules.max {
                Some(max) => format!("${min:04x}-${max:04x}"),
                None => format!("from ${min:04x}"),
            };
            problems.extend(
                real.iter()
                    .filter(|b| (b.start as usize) < min || b.last_address() > max)
                    .map(|b| {
                        (
                            DiagnosticCode::SegmentBounds,
                            format!("{what}, {} is outside the bounds ({bounds})", b.describe()),
                            b.span.clone(),
                        )
                    }),
            );
        }
        if !rules.allow_overlap {
            real.sort_by_key(|b| b.start);
            let mut furthest: Option<&MemoryBlock> = None;
            for block in &real {
                match furthest {
                    Some(prev) if prev.last_address() >= block.start as usize => {
                        problems.push((
                            DiagnosticCode::SegmentOverlap,
                            format!("{what}, {} overlaps {}", block.describe(), prev.describe()),
                            block.span.clone(),
                        ));
                        if block.last_address() > prev.last_address() {
                            furthest = Some(block);
                        }
                    }
                    _ => furthest = Some(block),
                }
            }
        }
        let first = real.iter().map(|b| b.start as usize).min().unwrap_or(0);
        let last = real.iter().map(|b| b.last_address()).max().unwrap_or(0);
        if last - first >= MAX_OUTPUT_BYTES {
            problems.push((
                DiagnosticCode::ResourceLimit,
                format!("{what}, the output spans more than {MAX_OUTPUT_BYTES} bytes"),
                self.lines.stmt_span.clone(),
            ));
        }
        let ok = problems.is_empty();
        for (code, message, span) in problems {
            self.error_code(code, message, &span);
        }
        ok
    }

    /// Combine blocks into one output, checked and padded according to `rules`.
    pub(super) fn apply_rules(
        &mut self,
        what: &str,
        blocks: Vec<MemoryBlock>,
        rules: &OutputRules,
        span: &SourceSpan,
    ) -> Vec<MemoryBlock> {
        if !self.check_blocks(what, &blocks, rules) || !rules.fill {
            return blocks;
        }
        let (Some(min), Some(max)) = (rules.min, rules.max) else {
            self.error_code(
                DiagnosticCode::MissingBounds,
                "'fill' requires both 'min' and 'max'",
                span,
            );
            return blocks;
        };
        if max < min {
            self.error_code(
                DiagnosticCode::SegmentBounds,
                "'max' must not be lower than 'min'",
                span,
            );
            return blocks;
        }
        let len = ((max - min) as usize).saturating_add(1);
        if len > crate::limits::MAX_OUTPUT_BYTES {
            self.fatal("Fill exceeds output limit");
            return vec![];
        }
        self.charge(len);
        if self.budget.fatal {
            return vec![];
        }
        let lines = merge_lines(min, &blocks);
        let mut bytes = vec![rules.fill_byte; len];
        blocks.iter().filter(|b| b.has_data()).for_each(|b| {
            let offset = (b.start - min) as usize;
            bytes[offset..offset + b.bytes.len()].copy_from_slice(&b.bytes);
        });
        vec![MemoryBlock {
            name: String::new(),
            start: min,
            bytes,
            is_virtual: false,
            span: span.clone(),
            lines,
        }]
    }

    /// Apply a segment or file modifier once the complete input layout is known.
    pub(super) fn modify_output(
        &mut self,
        mut blocks: Vec<MemoryBlock>,
        rules: &OutputRules,
        span: &SourceSpan,
    ) -> Vec<MemoryBlock> {
        let Some(name) = &rules.modifier else {
            return blocks;
        };
        if self.budget.fatal || !self.messages.errors.is_empty() {
            return blocks;
        }
        let (start, bytes) = if name == "BasicUpstart" {
            let Some((_, ModifierArg::Number(target))) =
                rules.arguments.iter().find(|(k, _)| k == "_start")
            else {
                self.error_code(
                    DiagnosticCode::MissingParameter,
                    "BasicUpstart requires numeric _start",
                    span,
                );
                return blocks;
            };
            let digits = (*target as i64).to_string();
            let mut bytes = Vec::from((0x807 + digits.len() as u16).to_le_bytes());
            bytes.extend([10, 0, 0x9e]);
            bytes.extend(digits.bytes());
            bytes.extend([0; 3]);
            (0x801, bytes)
        } else {
            let (start, bytes) = flatten_captured_blocks(&blocks, 0);
            let mut arguments = rules.arguments.clone();
            arguments.sort_by_key(|(k, _)| {
                k.strip_prefix("marg")
                    .and_then(|n| n.parse::<usize>().ok())
                    .unwrap_or(6)
            });
            let args = arguments.into_iter().map(|(_, v)| v).collect::<Vec<_>>();
            let input = ModifierInput {
                name,
                start_addr: start,
                bytes: &bytes,
                blocks: &blocks,
                args: &args,
            };
            match self.plugins.run_modifier(&input) {
                Ok(out) if out.len() <= MAX_OUTPUT_BYTES => {
                    blocks.clear();
                    (start, out)
                }
                Ok(_) => {
                    self.error_code(
                        DiagnosticCode::ResourceLimit,
                        "Modifier output too large",
                        span,
                    );
                    return blocks;
                }
                Err(e) => {
                    self.error_code(DiagnosticCode::PluginExecution, e, span);
                    return blocks;
                }
            }
        };
        self.charge(bytes.len());
        blocks.push(MemoryBlock {
            name: name.clone(),
            start,
            bytes,
            is_virtual: false,
            span: span.clone(),
            lines: Vec::new(),
        });
        if !self.check_blocks(name, &blocks, rules) {
            return Vec::new();
        }
        blocks
    }
    /// Nothing needs the line tables of a rejected trial, and copies are not counted.
    fn drop_rejected_lines(&self, blocks: &mut [MemoryBlock]) {
        if self.pass.trial_failed {
            blocks.iter_mut().for_each(|b| b.lines = Vec::new());
        }
    }

    /// Everything a segment contributes to an output, including the segments it pulls in.
    fn segment_output(
        &mut self,
        name: &str,
        done: &mut HashMap<String, Vec<MemoryBlock>>,
        active: &mut Vec<String>,
    ) -> Vec<MemoryBlock> {
        if let Some(blocks) = done.get(name) {
            let size: usize = blocks.iter().map(|b| b.bytes.len() + 64).sum();
            let lines: usize = blocks
                .iter()
                .map(|b| std::mem::size_of_val(b.lines.as_slice()))
                .sum();
            if self.pass.phase == Phase::Trial {
                self.charge(size);
                self.charge_trial(lines);
            } else {
                self.charge(size + lines);
            }
            if self.budget.fatal {
                return Vec::new();
            }
            let mut blocks = blocks.clone();
            self.drop_rejected_lines(&mut blocks);
            return blocks;
        }
        let Some(mut seg) = self.memory.segments.get(name).cloned() else {
            return Vec::new();
        };
        self.drop_rejected_lines(&mut seg.blocks);
        if active.iter().any(|a| a == name) {
            self.error_code(
                DiagnosticCode::CircularSegment,
                format!("Segment '{name}' includes itself"),
                &seg.span,
            );
            return Vec::new();
        }
        if seg.is_virtual {
            // Nothing is written, but the code still has to stay inside the bounds
            let mut blocks = seg.blocks;
            blocks.iter_mut().for_each(|b| b.is_virtual = false);
            let bounds = OutputRules {
                allow_overlap: true,
                ..seg.rules
            };
            self.check_blocks(&format!("In segment '{name}'"), &blocks, &bounds);
            done.insert(name.to_string(), Vec::new());
            return Vec::new();
        }
        let mut blocks = seg.blocks;
        active.push(name.to_string());
        for include in &seg.includes {
            if self.memory.segments.contains_key(include) {
                blocks.extend(self.segment_output(include, done, active));
            } else {
                self.error_code(
                    DiagnosticCode::UnknownSegment,
                    format!("Undefined segment '{include}'"),
                    &seg.span,
                );
            }
        }
        active.pop();
        let mut blocks = self.apply_rules(
            &format!("In segment '{name}'"),
            blocks,
            &seg.rules,
            &seg.span,
        );
        if seg.rules.allow_overlap && !self.budget.fatal {
            // Settled here, so that the files using this segment see no overlap
            blocks = merge_overlaps(blocks);
        }
        blocks = self.modify_output(blocks, &seg.rules, &seg.span);
        self.drop_rejected_lines(&mut blocks);
        done.insert(name.to_string(), blocks.clone());
        blocks
    }

    // Check the combined graph before consulting cached output. Each
    // .segmentout is an edge even if its previous pass emitted zero bytes.
    fn embedding_cycle(&self) -> Option<SourceSpan> {
        let mut edges = HashMap::<&str, Vec<&str>>::new();
        for (name, state) in &self.memory.segments {
            edges
                .entry(name)
                .or_default()
                .extend(state.includes.iter().map(String::as_str));
        }
        for (owner, spec, _) in &self.pass.embedded {
            edges
                .entry(owner)
                .or_default()
                .extend(spec.segments.iter().map(String::as_str));
        }
        let mut incoming = HashMap::<&str, usize>::new();
        for target in edges.values().flatten() {
            *incoming.entry(target).or_default() += 1;
        }
        let mut ready: Vec<_> = edges
            .keys()
            .copied()
            .filter(|n| !incoming.contains_key(n))
            .collect();
        while let Some(node) = ready.pop() {
            for target in edges.get(node).into_iter().flatten() {
                let count = incoming.get_mut(target).unwrap();
                *count -= 1;
                if *count == 0 {
                    ready.push(target);
                }
            }
        }
        self.pass
            .embedded
            .iter()
            .find(|(owner, _, _)| incoming.get(owner.as_str()).is_some_and(|n| *n > 0))
            .map(|(_, _, span)| span.clone())
    }

    /// A source segment may be defined or extended after its use. Resolve it
    /// after all blocks close, then replay at each insertion site next pass.
    /// Compare bytes too: relocated operands can change without changing size.
    pub(super) fn resolve_embedded_segments(&mut self) {
        if !self.pass.embedded.is_empty() {
            if let Some(span) = self.embedding_cycle() {
                self.error_code(
                    DiagnosticCode::CircularSegment,
                    "Circular .segmentout dependency",
                    &span,
                );
                return;
            }
        }
        let mut done = HashMap::new();
        let mut next = Vec::new();
        for (owner, spec, span) in std::mem::take(&mut self.pass.embedded) {
            let mut blocks = spec.imports;
            for name in spec.segments {
                if !self.memory.segments.contains_key(&name) {
                    self.error_code(
                        DiagnosticCode::UnknownSegment,
                        format!("Subsegment '{name}' not defined."),
                        &span,
                    );
                    continue;
                }
                blocks.extend(self.segment_output(&name, &mut done, &mut vec![owner.clone()]));
            }
            let blocks = self.apply_rules("In .segmentout", blocks, &spec.rules, &span);
            let blocks = self.modify_output(blocks, &spec.rules, &span);
            let data = build_bin(&blocks);
            self.charge(data.len());
            if self.budget.fatal {
                return;
            }
            next.push(data);
        }
        self.pass.convergence.changed |= next != self.previous.embedded;
        self.previous.embedded = next;
    }

    /// Build the default output and every file declared with `.file` or `outPrg`/`outBin`.
    pub(super) fn build_outputs(&mut self) -> Outputs {
        let mut line_budget = MAX_LINE_ENTRIES;
        let mut lines_of = |blocks: &[MemoryBlock]| {
            let mut lines = output_lines(blocks);
            lines.truncate(line_budget);
            line_budget -= lines.len();
            lines
        };
        let mut output_file = |ctx: &mut Self, name, format, blocks: &[MemoryBlock]| {
            let mut start = usize::MAX;
            let mut end = 0;
            for b in blocks.iter().filter(|b| b.has_data()) {
                start = start.min(b.start as usize);
                end = end.max(b.start as usize + b.bytes.len());
            }
            ctx.charge(end.saturating_sub(start) + 2);
            if ctx.budget.fatal {
                return None;
            }
            Some(OutputFile {
                name,
                format,
                bytes: match format {
                    OutputFormat::Prg => build_prg(blocks),
                    OutputFormat::Bin => build_bin(blocks),
                },
                lines: lines_of(blocks),
            })
        };
        let order = self.memory.segment_order.clone();
        let mut done = HashMap::new();
        let mut active = Vec::new();
        for name in &order {
            self.segment_output(name, &mut done, &mut active);
        }

        let mut files = Vec::new();
        for disk in std::mem::take(&mut self.pass.disks) {
            let span = disk.span.clone();
            match self.disk_output(disk, &done) {
                Ok(file) => files.push(file),
                Err(e) if self.messages.errors.is_empty() => {
                    self.error_code(DiagnosticCode::InvalidDisk, e, &span)
                }
                Err(_) => break,
            }
        }
        for spec in std::mem::take(&mut self.memory.file_outputs) {
            if self.budget.fatal {
                break;
            }
            let names =
                if !self.strict_kickass && spec.segments.is_empty() && spec.imports.is_empty() {
                    &order
                } else {
                    &spec.segments
                };
            let mut blocks = spec.imports;
            for name in names {
                if self.memory.segments.contains_key(name) {
                    blocks.extend(self.segment_output(name, &mut done, &mut active));
                } else {
                    self.error_code(
                        DiagnosticCode::UnknownSegment,
                        format!("Undefined segment '{name}'"),
                        &spec.span,
                    );
                }
            }
            let what = format!("In file '{}'", spec.name);
            let blocks = self.apply_rules(&what, blocks, &spec.rules, &spec.span);
            let blocks = self.modify_output(blocks, &spec.rules, &spec.span);
            files.extend(output_file(self, spec.name, spec.format, &blocks));
        }
        for name in &order {
            let Some(seg) = self.memory.segments.get(name) else {
                continue;
            };
            let (prg, bin) = (seg.out_prg.clone(), seg.out_bin.clone());
            let blocks = done.get(name).map(Vec::as_slice).unwrap_or_default();
            if let Some(name) = prg {
                files.extend(output_file(self, name, OutputFormat::Prg, blocks));
            }
            if let Some(name) = bin {
                files.extend(output_file(self, name, OutputFormat::Bin, blocks));
            }
        }

        // Without `.file` directives, a program that only uses named segments still gets a PRG.
        let mut default_blocks = self
            .memory
            .segments
            .get(DEFAULT_SEGMENT)
            .map(|s| s.blocks.clone())
            .unwrap_or_default();
        if !self.strict_kickass
            && files.is_empty()
            && !default_blocks.iter().any(MemoryBlock::has_data)
        {
            // Segments included by another segment are part of its output already
            let included: HashSet<String> = self
                .memory
                .segments
                .values()
                .flat_map(|s| s.includes.iter().cloned())
                .collect();
            for name in order
                .iter()
                .filter(|n| *n != DEFAULT_SEGMENT && !included.contains(*n))
            {
                default_blocks.extend(self.segment_output(name, &mut done, &mut active));
            }
            self.check_blocks(
                "In the default output (use .file to write segments separately)",
                &default_blocks,
                &OutputRules::default(),
            );
        }
        Outputs {
            lines: lines_of(&default_blocks),
            blocks: default_blocks,
            files,
        }
    }
}

impl context::MemoryState {
    pub(super) fn flush_active_segment(&mut self) {
        if let Some(seg) = self.segments.get_mut(&self.current_segment) {
            seg.blocks = std::mem::take(&mut self.output.blocks);
            seg.cur_block = self.output.cur_block.take();
            seg.pc = self.output.pc;
        }
    }

    fn switch_segment(&mut self, name: &str) -> Result<SegmentSwitch, (DiagnosticCode, String)> {
        if let Some(block) = self
            .output
            .capture
            .or(self.pseudo_offset.map(|_| IN_PSEUDOPC))
        {
            return Err((
                DiagnosticCode::SegmentLocked,
                format!("Cannot switch segment inside {block}"),
            ));
        }
        if !self.segments.contains_key(name) {
            return Err((
                DiagnosticCode::UnknownSegment,
                format!("Undefined segment '{name}'"),
            ));
        }
        self.flush_active_segment();
        self.current_segment = name.to_string();
        let seg = self
            .segments
            .get_mut(name)
            .expect("checked before flushing");
        self.output.blocks = std::mem::take(&mut seg.blocks);
        self.output.cur_block = seg.cur_block.take();
        self.output.pc = seg.pc;
        Ok(
            if self.output.cur_block.is_none() && (seg.start.is_some() || seg.is_virtual) {
                SegmentSwitch::StartBlock {
                    is_virtual: seg.is_virtual,
                }
            } else {
                SegmentSwitch::Resume
            },
        )
    }
}

#[test]
fn padded_outputs_share_the_pass_budget() {
    let files = crate::MemoryFileProvider::new();
    let mut host = NoopPluginHost;
    let mut ctx = ExecCtx::new(&files, &mut host, "main.asm", vec![]);
    ctx.budget.charge_pass(MAX_MEMORY - 8);
    let rules = OutputRules {
        fill: true,
        min: Some(0),
        max: Some(7),
        ..Default::default()
    };
    let span = SourceSpan::new("main.asm", 1, 1);
    assert_eq!(ctx.apply_rules("first", vec![], &rules, &span).len(), 1);
    assert!(ctx.apply_rules("second", vec![], &rules, &span).is_empty());
    assert!(ctx.budget.fatal);
}
