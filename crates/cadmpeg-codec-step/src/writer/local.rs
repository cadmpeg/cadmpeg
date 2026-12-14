// SPDX-License-Identifier: Apache-2.0
//! Thread-local symbolic Part 21 emitter for parallel face and region encoding.

use std::collections::HashMap;

use cadmpeg_core::decode::u64_from_index;
use cadmpeg_ir::index::FastBuildHasher;

use crate::options::StepSchema;
use crate::writer::{
    push_part21_real, CoordinateKey, Emitter, NonFiniteMark, Ref, StepEmit, NON_FINITE,
};

/// Tag bit on [`Ref`] identifying an instance allocated in the current
/// [`LocalEmitter`].
pub(crate) const LOCAL_REF_BIT: u64 = 1 << 63;

/// Tag bit on [`Ref`] identifying an entity owned by an earlier emission unit
/// whose global instance name is resolved during the linear stitch pass.
pub(crate) const EXTERNAL_REF_BIT: u64 = 1 << 62;

pub(crate) const PAYLOAD_MASK: u64 = (1 << 62) - 1;

/// Construct a symbolic reference to an entry in the caller's external
/// dependency table.
pub(crate) fn external_ref(index: usize) -> Ref {
    Ref(EXTERNAL_REF_BIT | u64_from_index(index))
}

fn local_ref(index: usize) -> Ref {
    Ref(LOCAL_REF_BIT | u64_from_index(index))
}

/// Literal text segment ending at an optional symbolic reference (`0` means end
/// of entity).
#[derive(Clone, Copy)]
struct Seg {
    lit_start: usize,
    lit_len: usize,
    ref_after: u64,
}

enum LocalInstKind {
    Coord {
        tally: &'static str,
        direction: bool,
        bits: [u64; 3],
        lit_start: usize,
        lit_len: usize,
        finite: bool,
        answered: bool,
    },
    Entity {
        tally: &'static str,
        seg_start: usize,
        seg_end: usize,
        non_finite: bool,
        answered: bool,
    },
    Interned {
        type_: &'static str,
        seg_start: usize,
        seg_end: usize,
        answered: bool,
    },
    PcurveContext,
}

/// Thread-local symbolic emitter producing relocatable Part 21 instances.
pub(crate) struct LocalEmitter<'a> {
    schema: StepSchema,
    insts: Vec<LocalInstKind>,
    text: String,
    segs: Vec<Seg>,
    scratch: String,
    coordinates: HashMap<CoordinateKey, Ref, FastBuildHasher>,
    pcurve_context: Option<Ref>,
    non_finite: Vec<(usize, bool)>,
    discards: Vec<(usize, usize)>,
    record_changes: Vec<(usize, Option<&'a str>)>,
    current_record: Option<&'a str>,
}

impl<'a> LocalEmitter<'a> {
    pub(crate) fn for_schema(schema: StepSchema) -> Self {
        Self {
            schema,
            insts: Vec::new(),
            text: String::new(),
            segs: Vec::new(),
            scratch: String::new(),
            coordinates: HashMap::default(),
            pcurve_context: None,
            non_finite: Vec::new(),
            discards: Vec::new(),
            record_changes: Vec::new(),
            current_record: None,
        }
    }

    pub(crate) fn write_for(&mut self, record: Option<&'a str>) {
        if self.current_record != record || self.record_changes.is_empty() {
            self.current_record = record;
            let at = self.insts.len();
            if let Some(last) = self.record_changes.last_mut().filter(|last| last.0 == at) {
                last.1 = record;
            } else {
                self.record_changes.push((at, record));
            }
        }
    }

    /// Parse `body` into literal slices in `self.text` separated by symbolic
    /// `Ref` placeholders (`LOCAL_REF_BIT` or `EXTERNAL_REF_BIT`).
    fn push_segmented(&mut self, body: &str) -> (usize, usize) {
        let seg_start = self.segs.len();
        let bytes = body.as_bytes();
        let mut cursor = 0_usize;
        let mut lit_start = self.text.len();
        let mut quoted = false;
        let mut pos = 0_usize;
        while pos < bytes.len() {
            match bytes[pos] {
                b'\'' => {
                    quoted = !quoted;
                    pos += 1;
                }
                b'#' if !quoted => {
                    let digit_start = pos + 1;
                    let mut digit_end = digit_start;
                    while digit_end < bytes.len() && bytes[digit_end].is_ascii_digit() {
                        digit_end += 1;
                    }
                    let digits = digit_end - digit_start;
                    if digits >= 19 {
                        if let Ok(raw) = body[digit_start..digit_end].parse::<u64>() {
                            if (raw & (LOCAL_REF_BIT | EXTERNAL_REF_BIT)) != 0 {
                                self.text.push_str(&body[cursor..pos]);
                                let lit_end = self.text.len();
                                self.segs.push(Seg {
                                    lit_start,
                                    lit_len: lit_end - lit_start,
                                    ref_after: raw,
                                });
                                lit_start = lit_end;
                                cursor = digit_end;
                                pos = digit_end;
                                continue;
                            }
                        }
                    }
                    pos = digit_end;
                }
                _ => pos += 1,
            }
        }
        self.text.push_str(&body[cursor..]);
        let lit_end = self.text.len();
        self.segs.push(Seg {
            lit_start,
            lit_len: lit_end - lit_start,
            ref_after: 0,
        });
        (seg_start, self.segs.len())
    }
}

impl StepEmit for LocalEmitter<'_> {
    fn operator_2d_entity(&self) -> &'static str {
        match self.schema {
            StepSchema::Ap203Edition1 => "CARTESIAN_TRANSFORMATION_OPERATOR",
            _ => "CARTESIAN_TRANSFORMATION_OPERATOR_2D",
        }
    }

    fn supports_operator_3d(&self) -> bool {
        !matches!(self.schema, StepSchema::Ap203Edition1)
    }

    fn non_finite_mark(&self) -> NonFiniteMark {
        NonFiniteMark {
            non_finite: self.non_finite.len(),
            line: self.insts.len(),
        }
    }

    fn take_non_finite_since(&mut self, mark: NonFiniteMark) -> bool {
        let mut fresh = false;
        for &(inst_idx, answered) in self.non_finite.iter().skip(mark.non_finite) {
            if !answered {
                fresh = true;
                match &mut self.insts[inst_idx] {
                    LocalInstKind::Coord { answered, .. }
                    | LocalInstKind::Entity { answered, .. }
                    | LocalInstKind::Interned { answered, .. } => *answered = true,
                    LocalInstKind::PcurveContext => {}
                }
            }
        }
        for (_, answered) in self.non_finite.iter_mut().skip(mark.non_finite) {
            *answered = true;
        }
        if fresh {
            self.discards.push((mark.line, self.insts.len()));
        }
        fresh
    }

    fn emit_with(&mut self, tally: &'static str, body: impl FnOnce(&mut String)) -> Ref {
        let index = self.insts.len();
        self.scratch.clear();
        body(&mut self.scratch);
        let non_finite = self.scratch.contains(NON_FINITE);
        let scratch = std::mem::take(&mut self.scratch);
        let (seg_start, seg_end) = self.push_segmented(&scratch);
        self.scratch = scratch;
        if non_finite {
            self.non_finite.push((index, false));
        }
        self.insts.push(LocalInstKind::Entity {
            tally,
            seg_start,
            seg_end,
            non_finite,
            answered: false,
        });
        local_ref(index)
    }

    fn coordinates(&mut self, direction: bool, values: &[f64]) -> Ref {
        let tally = if direction {
            "DIRECTION"
        } else {
            "CARTESIAN_POINT"
        };
        let key = CoordinateKey {
            direction,
            bits: std::array::from_fn(|i| values.get(i).copied().unwrap_or(f64::NAN).to_bits()),
        };
        let finite = values.iter().all(|v| v.is_finite());
        if let Some(&reference) = self.coordinates.get(&key).filter(|_| finite) {
            return reference;
        }
        let index = self.insts.len();
        let lit_start = self.text.len();
        self.text.push_str(tally);
        self.text.push_str("('',(");
        for (i, &value) in values.iter().enumerate() {
            if i > 0 {
                self.text.push(',');
            }
            if !push_part21_real(&mut self.text, value) {
                self.text.push_str(NON_FINITE);
            }
        }
        self.text.push_str("))");
        let lit_len = self.text.len() - lit_start;
        if !finite {
            self.non_finite.push((index, false));
        }
        self.insts.push(LocalInstKind::Coord {
            tally,
            direction,
            bits: key.bits,
            lit_start,
            lit_len,
            finite,
            answered: false,
        });
        let reference = local_ref(index);
        if finite {
            self.coordinates.insert(key, reference);
        }
        reference
    }

    fn emit_interned(&mut self, type_: &'static str, params: &str) -> Ref {
        if params.contains(NON_FINITE) {
            return self.emit(type_, params);
        }
        let index = self.insts.len();
        let (seg_start, seg_end) = self.push_segmented(params);
        self.insts.push(LocalInstKind::Interned {
            type_,
            seg_start,
            seg_end,
            answered: false,
        });
        local_ref(index)
    }

    fn pcurve_context(&mut self) -> Ref {
        if let Some(context) = self.pcurve_context {
            return context;
        }
        let index = self.insts.len();
        self.insts.push(LocalInstKind::PcurveContext);
        let reference = local_ref(index);
        self.pcurve_context = Some(reference);
        reference
    }
}

impl Emitter {
    /// Stitch a [`LocalEmitter`] chunk into this global emitter in exact
    /// emission order, resolving local and external symbolic references and
    /// globally interning coordinates.
    pub(crate) fn stitch_local(
        &mut self,
        local: LocalEmitter<'_>,
        external_refs: &[Ref],
    ) -> Vec<Ref> {
        let mut local_to_global = Vec::with_capacity(local.insts.len());
        let mut line_starts = Vec::with_capacity(local.insts.len() + 1);
        self.arena
            .reserve(local.text.len() + local.insts.len() * 16);
        self.lines.reserve(local.insts.len());
        self.records.reserve(local.insts.len());

        let mut discards_by_end = local.discards;
        discards_by_end.sort_unstable_by_key(|&(_, end)| end);
        let mut discard_cursor = 0_usize;
        let mut record_cursor = 0_usize;

        let resolve = |raw: u64, local_to_global: &[Ref]| -> Ref {
            let slot = usize::try_from(raw & PAYLOAD_MASK).unwrap_or(0);
            if (raw & LOCAL_REF_BIT) != 0 {
                local_to_global[slot]
            } else {
                external_refs[slot]
            }
        };

        for (inst_idx, inst) in local.insts.into_iter().enumerate() {
            while let Some(&(at, record)) = local.record_changes.get(record_cursor) {
                if at != inst_idx {
                    break;
                }
                self.write_for(record);
                record_cursor += 1;
            }
            while let Some(&(start_inst, end_inst)) = discards_by_end.get(discard_cursor) {
                if end_inst != inst_idx {
                    break;
                }
                let start_line = line_starts[start_inst];
                self.discarded.push(start_line..self.lines.len());
                discard_cursor += 1;
            }
            line_starts.push(self.lines.len());
            match inst {
                LocalInstKind::Coord {
                    tally,
                    direction,
                    bits,
                    lit_start,
                    lit_len,
                    finite,
                    answered,
                } => {
                    let key = CoordinateKey { direction, bits };
                    if finite {
                        if let Some(&existing) = self.coordinates.get(&key) {
                            local_to_global.push(existing);
                            continue;
                        }
                    }
                    let index = self.lines.len();
                    let id = u64_from_index(index) + 1;
                    let start = self.arena.len();
                    self.arena.push('#');
                    self.arena.push_str(itoa::Buffer::new().format(id));
                    self.arena.push_str(" = ");
                    self.arena
                        .push_str(&local.text[lit_start..lit_start + lit_len]);
                    self.arena.push(';');
                    if !finite {
                        self.non_finite.push((index, answered));
                    }
                    self.lines.push(Some((start..self.arena.len(), tally)));
                    self.arena.push('\n');
                    self.records.push(self.record.clone());
                    *self.counts.entry(tally).or_insert(0) += 1;
                    let reference = Ref(id);
                    if finite {
                        self.coordinates.insert(key, reference);
                        self.last_coordinate = Some((reference, key));
                    }
                    local_to_global.push(reference);
                }
                LocalInstKind::PcurveContext => {
                    let reference = self.pcurve_context();
                    local_to_global.push(reference);
                }
                LocalInstKind::Entity {
                    tally,
                    seg_start,
                    seg_end,
                    non_finite,
                    answered,
                } => {
                    let index = self.lines.len();
                    let id = u64_from_index(index) + 1;
                    let start = self.arena.len();
                    self.arena.push('#');
                    self.arena.push_str(itoa::Buffer::new().format(id));
                    self.arena.push_str(" = ");
                    let mut itoa_buf = itoa::Buffer::new();
                    for seg in &local.segs[seg_start..seg_end] {
                        self.arena
                            .push_str(&local.text[seg.lit_start..seg.lit_start + seg.lit_len]);
                        if seg.ref_after != 0 {
                            let resolved = resolve(seg.ref_after, &local_to_global);
                            self.arena.push('#');
                            self.arena.push_str(itoa_buf.format(resolved.0));
                        }
                    }
                    self.arena.push(';');
                    if non_finite {
                        self.non_finite.push((index, answered));
                    }
                    self.lines.push(Some((start..self.arena.len(), tally)));
                    self.arena.push('\n');
                    self.records.push(self.record.clone());
                    *self.counts.entry(tally).or_insert(0) += 1;
                    local_to_global.push(Ref(id));
                }
                LocalInstKind::Interned {
                    type_,
                    seg_start,
                    seg_end,
                    ..
                } => {
                    let mut params = String::new();
                    let mut itoa_buf = itoa::Buffer::new();
                    for seg in &local.segs[seg_start..seg_end] {
                        params.push_str(&local.text[seg.lit_start..seg.lit_start + seg.lit_len]);
                        if seg.ref_after != 0 {
                            let resolved = resolve(seg.ref_after, &local_to_global);
                            params.push('#');
                            params.push_str(itoa_buf.format(resolved.0));
                        }
                    }
                    let reference = self.emit_interned(type_, &params);
                    local_to_global.push(reference);
                }
            }
        }
        line_starts.push(self.lines.len());
        while let Some(&(at, record)) = local.record_changes.get(record_cursor) {
            if at != local_to_global.len() {
                break;
            }
            self.write_for(record);
            record_cursor += 1;
        }
        while let Some(&(start_inst, _end_inst)) = discards_by_end.get(discard_cursor) {
            let start_line = line_starts[start_inst];
            self.discarded.push(start_line..self.lines.len());
            discard_cursor += 1;
        }
        local_to_global
    }
}
