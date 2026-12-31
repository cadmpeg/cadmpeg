// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 schema extension table and bounded token evaluator.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use super::{BitError, BitReader};

/// Native ISO 14739-1 version decoded directly by the typed readers.
/// `Block_Version` sections with version `<= NATIVE_VERSION` are skipped.
pub(crate) const NATIVE_VERSION: u32 = 8137;

// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 64;
const BASE_STEP_BUDGET: usize = 1_000_000;
const STEPS_PER_CONSUMED_BIT: usize = 64;

/// One schema delta entry read at the head of globals or model-file sections.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SchemaEntry {
    pub(crate) entity_type: u32,
    pub(crate) tokens: Vec<u32>,
}

const TOK_DATA_BOOL: u32 = 0;
const TOK_DATA_DOUBLE: u32 = 1;
const TOK_DATA_CHAR: u32 = 2;
const TOK_DATA_U32: u32 = 3;
const TOK_DATA_I32: u32 = 4;
const TOK_DATA_STRING: u32 = 5;
const TOK_FATHER_TYPE: u32 = 6;
const TOK_VEC2: u32 = 7;
const TOK_VEC3: u32 = 8;
const TOK_EXTENT1: u32 = 9;
const TOK_EXTENT2: u32 = 10;
const TOK_EXTENT3: u32 = 11;
const TOK_PTR_TYPE: u32 = 12;
const TOK_PTR_SURFACE: u32 = 13;
const TOK_PTR_CURVE: u32 = 14;
const TOK_FOR: u32 = 15;
const TOK_SIMPLE_FOR: u32 = 16;
const TOK_IF: u32 = 17;
const TOK_ELSE: u32 = 18;
const TOK_BLOCK_START: u32 = 19;
const TOK_BLOCK_VERSION: u32 = 20;
const TOK_BLOCK_END: u32 = 21;
const TOK_VALUE_DECLARE: u32 = 22;
const TOK_VALUE_SET: u32 = 23;
const TOK_VALUE_DECLARE_AND_SET: u32 = 24;
const TOK_VALUE: u32 = 25;
const TOK_VALUE_CONSTANT: u32 = 26;
const TOK_VALUE_FOR: u32 = 27;
const TOK_VALUE_CURVE_IS_3D: u32 = 28;
const TOK_OP_MULT: u32 = 29;
const TOK_OP_DIV: u32 = 30;
const TOK_OP_ADD: u32 = 31;
const TOK_OP_SUB: u32 = 32;
const TOK_OP_LT: u32 = 33;
const TOK_OP_LE: u32 = 34;
const TOK_OP_GT: u32 = 35;
const TOK_OP_GE: u32 = 36;
const TOK_OP_EQ: u32 = 37;
const TOK_OP_NEQ: u32 = 38;
const TOK_OBSOLETE_39: u32 = 39;
const TOK_OBSOLETE_40: u32 = 40;

/// Optional callback supplied by exact-geometry readers for schema tokens that
/// reference geometry entities or query curve dimensionality.
pub(crate) trait SchemaGeometryHook {
    /// Consumes a referenced entity of type `entity_type`.
    fn read_ptr_type(
        &mut self,
        reader: &mut BitReader<'_>,
        entity_type: u32,
    ) -> Result<(), BitError>;
    /// Consumes a referenced surface entity.
    fn read_ptr_surface(&mut self, reader: &mut BitReader<'_>) -> Result<(), BitError>;
    /// Consumes a referenced curve entity.
    fn read_ptr_curve(&mut self, reader: &mut BitReader<'_>) -> Result<(), BitError>;
    /// Returns whether the enclosing curve is three-dimensional.
    fn curve_is_3d(&self) -> bool;
}

/// Collection of per-entity schema extension programs carried at the start of
/// `FileStructureGlobals` or `ModelFileData`.
#[derive(Debug, Clone, Default)]
pub(crate) struct SchemaTable {
    programs: BTreeMap<u32, Vec<u32>>,
    native_version: u32,
    /// Number of unknown tokens encountered in skipped branches.
    pub(crate) unknown_skipped_tokens: usize,
}

impl SchemaTable {
    /// Builds an empty evaluator with [`NATIVE_VERSION`].
    pub(crate) fn empty() -> Self {
        Self {
            programs: BTreeMap::new(),
            native_version: NATIVE_VERSION,
            unknown_skipped_tokens: 0,
        }
    }

    /// Reads the schema entry table from the beginning of a globals or
    /// model-file section.
    pub(crate) fn read(reader: &mut BitReader<'_>) -> Result<(Vec<SchemaEntry>, Self), BitError> {
        let count = reader.read_length(1)?;
        let mut entries = Vec::new();
        entries
            .try_reserve_exact(count)
            .map_err(|_| BitError::invalid(reader.bit_pos(), "schema entry allocation failed"))?;
        let mut programs = BTreeMap::new();
        for _ in 0..count {
            let entity_type = reader.read_u32()?;
            let token_count = reader.read_length(1)?;
            let mut tokens = Vec::new();
            tokens.try_reserve_exact(token_count).map_err(|_| {
                BitError::invalid(reader.bit_pos(), "schema token allocation failed")
            })?;
            for _ in 0..token_count {
                tokens.push(reader.read_u32()?);
            }
            programs.insert(entity_type, tokens.clone());
            entries.push(SchemaEntry {
                entity_type,
                tokens,
            });
        }
        Ok((
            entries,
            Self {
                programs,
                native_version: NATIVE_VERSION,
                unknown_skipped_tokens: 0,
            },
        ))
    }

    /// Evaluates the schema extension for `entity_type`, returning the number
    /// of bits consumed from `reader`.
    pub(crate) fn evaluate(
        &mut self,
        reader: &mut BitReader<'_>,
        entity_type: u32,
        mut geom: Option<&mut dyn SchemaGeometryHook>,
    ) -> Result<usize, BitError> {
        if !self.programs.contains_key(&entity_type) {
            return Ok(0);
        }
        let start_bit = reader.bit_pos();
        let mut state = EvalState {
            vars: BTreeMap::new(),
            stack: Vec::new(),
            loops: Vec::new(),
            start_bit,
            steps: 0,
            unknown_skipped: 0,
        };
        let result = self.eval_type(reader, entity_type, &mut state, &mut geom, 0);
        self.unknown_skipped_tokens = self
            .unknown_skipped_tokens
            .checked_add(state.unknown_skipped)
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema skip counter overflow"))?;
        result?;
        reader
            .bit_pos()
            .checked_sub(start_bit)
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema cursor moved backward"))
    }

    fn eval_type(
        &self,
        reader: &mut BitReader<'_>,
        entity_type: u32,
        state: &mut EvalState,
        geom: &mut Option<&mut dyn SchemaGeometryHook>,
        depth: usize,
    ) -> Result<(), BitError> {
        let Some(tokens) = self.programs.get(&entity_type) else {
            return Ok(());
        };
        if depth > MAX_DEPTH {
            return Err(BitError::invalid(
                reader.bit_pos(),
                "schema recursion depth exceeded",
            ));
        }
        let stack_base = state.stack.len();
        let mut pos = 0usize;
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema depth overflow"))?;
        let mut frame = EvalFrame {
            tokens,
            pos: &mut pos,
            state,
            geom,
        };
        while *frame.pos < frame.tokens.len() {
            self.step(reader, &mut frame, false, next_depth)?;
        }
        frame.state.stack.truncate(stack_base);
        Ok(())
    }

    fn step(
        &self,
        reader: &mut BitReader<'_>,
        frame: &mut EvalFrame<'_, '_, '_, '_, '_>,
        skip: bool,
        depth: usize,
    ) -> Result<(), BitError> {
        if depth > MAX_DEPTH {
            return Err(BitError::invalid(
                reader.bit_pos(),
                "schema nesting depth exceeded",
            ));
        }
        frame.state.steps =
            frame.state.steps.checked_add(1).ok_or_else(|| {
                BitError::invalid(reader.bit_pos(), "schema step counter overflow")
            })?;
        let consumed = reader
            .bit_pos()
            .checked_sub(frame.state.start_bit)
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema cursor moved backward"))?;
        let budget = consumed
            .checked_mul(STEPS_PER_CONSUMED_BIT)
            .and_then(|extra| BASE_STEP_BUDGET.checked_add(extra))
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema step budget overflow"))?;
        if frame.state.steps > budget {
            return Err(BitError::invalid(
                reader.bit_pos(),
                "schema step budget exceeded",
            ));
        }
        let tok = next_token(frame.tokens, frame.pos, reader.bit_pos())?;
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema depth overflow"))?;

        match tok {
            TOK_DATA_BOOL => {
                if !skip {
                    frame
                        .state
                        .stack
                        .push(if reader.read_bool()? { 1.0 } else { 0.0 });
                }
            }
            TOK_DATA_DOUBLE => {
                if !skip {
                    frame.state.stack.push(reader.read_double()?);
                }
            }
            TOK_DATA_CHAR => {
                if !skip {
                    frame.state.stack.push(f64::from(reader.read_u8()?));
                }
            }
            TOK_DATA_U32 => {
                if !skip {
                    frame.state.stack.push(f64::from(reader.read_u32()?));
                }
            }
            TOK_DATA_I32 => {
                if !skip {
                    frame.state.stack.push(f64::from(reader.read_i32()?));
                }
            }
            TOK_DATA_STRING => {
                if !skip {
                    reader.skip_string()?;
                    frame.state.stack.push(f64::NAN);
                }
            }
            TOK_FATHER_TYPE => {
                let father = next_token(frame.tokens, frame.pos, reader.bit_pos())?;
                if !skip {
                    self.eval_type(reader, father, frame.state, frame.geom, depth)?;
                }
            }
            TOK_VEC2 | TOK_EXTENT1 => {
                if !skip {
                    reader.read_double()?;
                    reader.read_double()?;
                }
            }
            TOK_VEC3 => {
                if !skip {
                    reader.read_double()?;
                    reader.read_double()?;
                    reader.read_double()?;
                }
            }
            TOK_EXTENT2 => {
                if !skip {
                    for _ in 0..4 {
                        reader.read_double()?;
                    }
                }
            }
            TOK_EXTENT3 => {
                if !skip {
                    for _ in 0..6 {
                        reader.read_double()?;
                    }
                }
            }
            TOK_PTR_TYPE => {
                let target = next_token(frame.tokens, frame.pos, reader.bit_pos())?;
                if !skip {
                    if self.programs.contains_key(&target) {
                        self.eval_type(reader, target, frame.state, frame.geom, depth)?;
                    } else if let Some(hook) = frame.geom.as_deref_mut() {
                        hook.read_ptr_type(reader, target)?;
                    } else {
                        return Err(BitError::unsupported(
                            reader.bit_pos(),
                            format!("schema Ptr_Type({target}) requires geometry reader"),
                        ));
                    }
                }
            }
            TOK_PTR_SURFACE => {
                if !skip {
                    if let Some(hook) = frame.geom.as_deref_mut() {
                        hook.read_ptr_surface(reader)?;
                    } else {
                        return Err(BitError::unsupported(
                            reader.bit_pos(),
                            "schema Ptr_Surface requires geometry reader",
                        ));
                    }
                }
            }
            TOK_PTR_CURVE => {
                if !skip {
                    if let Some(hook) = frame.geom.as_deref_mut() {
                        hook.read_ptr_curve(reader)?;
                    } else {
                        return Err(BitError::unsupported(
                            reader.bit_pos(),
                            "schema Ptr_Curve requires geometry reader",
                        ));
                    }
                }
            }
            TOK_FOR => {
                if skip {
                    self.step(reader, frame, true, next_depth)?;
                    self.step(reader, frame, true, next_depth)?;
                } else {
                    self.step(reader, frame, false, next_depth)?;
                    let count = pop_stack(frame.state, reader.bit_pos())?;
                    self.run_loop(reader, frame, count, depth)?;
                }
            }
            TOK_SIMPLE_FOR => {
                if skip {
                    self.step(reader, frame, true, next_depth)?;
                } else {
                    let count = f64::from(reader.read_u32()?);
                    self.run_loop(reader, frame, count, depth)?;
                }
            }
            TOK_IF => {
                if skip {
                    self.step(reader, frame, true, next_depth)?;
                    self.step(reader, frame, true, next_depth)?;
                    if frame.tokens.get(*frame.pos) == Some(&TOK_ELSE) {
                        self.step(reader, frame, true, next_depth)?;
                    }
                } else {
                    self.step(reader, frame, false, next_depth)?;
                    let cond = pop_stack(frame.state, reader.bit_pos())?;
                    let is_true = cond != 0.0 && !cond.is_nan();
                    self.step(reader, frame, !is_true, next_depth)?;
                    if frame.tokens.get(*frame.pos) == Some(&TOK_ELSE) {
                        self.step(reader, frame, is_true, next_depth)?;
                    }
                }
            }
            TOK_ELSE => {
                self.step(reader, frame, skip, next_depth)?;
            }
            TOK_BLOCK_START => {
                self.read_block(reader, frame, skip, depth)?;
            }
            TOK_BLOCK_VERSION => {
                let version = next_token(frame.tokens, frame.pos, reader.bit_pos())?;
                self.read_block(reader, frame, skip || version <= self.native_version, depth)?;
            }
            TOK_BLOCK_END => {}
            TOK_VALUE_DECLARE => {
                let id = next_token(frame.tokens, frame.pos, reader.bit_pos())?;
                if !skip {
                    frame.state.vars.insert(id, 0.0);
                }
            }
            TOK_VALUE_SET | TOK_VALUE_DECLARE_AND_SET => {
                let id = next_token(frame.tokens, frame.pos, reader.bit_pos())?;
                self.step(reader, frame, skip, next_depth)?;
                if !skip {
                    let val = pop_stack(frame.state, reader.bit_pos())?;
                    frame.state.vars.insert(id, val);
                }
            }
            TOK_VALUE => {
                let id = next_token(frame.tokens, frame.pos, reader.bit_pos())?;
                if !skip {
                    let &val = frame.state.vars.get(&id).ok_or_else(|| {
                        BitError::invalid(
                            reader.bit_pos(),
                            format!("schema reads unset variable {id}"),
                        )
                    })?;
                    frame.state.stack.push(val);
                }
            }
            TOK_VALUE_CONSTANT => {
                let constant = next_token(frame.tokens, frame.pos, reader.bit_pos())?;
                if !skip {
                    frame.state.stack.push(f64::from(constant));
                }
            }
            TOK_VALUE_FOR => {
                if !skip {
                    let &idx = frame.state.loops.last().ok_or_else(|| {
                        BitError::invalid(reader.bit_pos(), "schema Value_For outside loop")
                    })?;
                    frame.state.stack.push(f64::from(idx));
                }
            }
            TOK_VALUE_CURVE_IS_3D => {
                if !skip {
                    let is_3d = frame
                        .geom
                        .as_deref()
                        .is_some_and(SchemaGeometryHook::curve_is_3d);
                    frame.state.stack.push(if is_3d { 1.0 } else { 0.0 });
                }
            }
            TOK_OP_MULT..=TOK_OP_NEQ => {
                self.step(reader, frame, skip, next_depth)?;
                self.step(reader, frame, skip, next_depth)?;
                if !skip {
                    let rhs = pop_stack(frame.state, reader.bit_pos())?;
                    let lhs = pop_stack(frame.state, reader.bit_pos())?;
                    let result = match tok {
                        TOK_OP_MULT => lhs * rhs,
                        TOK_OP_DIV => {
                            if rhs == 0.0 {
                                0.0
                            } else {
                                lhs / rhs
                            }
                        }
                        TOK_OP_ADD => lhs + rhs,
                        TOK_OP_SUB => lhs - rhs,
                        TOK_OP_LT => f64::from(u8::from(lhs < rhs)),
                        TOK_OP_LE => f64::from(u8::from(lhs <= rhs)),
                        TOK_OP_GT => f64::from(u8::from(lhs > rhs)),
                        TOK_OP_GE => f64::from(u8::from(lhs >= rhs)),
                        TOK_OP_EQ => f64::from(u8::from(lhs == rhs)),
                        _ => f64::from(u8::from(lhs != rhs)),
                    };
                    frame.state.stack.push(result);
                }
            }
            TOK_OBSOLETE_39 | TOK_OBSOLETE_40 => {
                next_token(frame.tokens, frame.pos, reader.bit_pos())?;
            }
            other => {
                if !skip {
                    return Err(BitError::unsupported(
                        reader.bit_pos(),
                        format!("unknown schema token {other}"),
                    ));
                }
                frame.state.unknown_skipped =
                    frame.state.unknown_skipped.checked_add(1).ok_or_else(|| {
                        BitError::invalid(reader.bit_pos(), "schema skip counter overflow")
                    })?;
            }
        }
        Ok(())
    }

    fn read_block(
        &self,
        reader: &mut BitReader<'_>,
        frame: &mut EvalFrame<'_, '_, '_, '_, '_>,
        skip: bool,
        depth: usize,
    ) -> Result<(), BitError> {
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema depth overflow"))?;
        if next_depth > MAX_DEPTH {
            return Err(BitError::invalid(
                reader.bit_pos(),
                "schema block depth exceeded",
            ));
        }
        while let Some(&tok) = frame.tokens.get(*frame.pos) {
            if tok == TOK_BLOCK_END {
                *frame.pos = frame
                    .pos
                    .checked_add(1)
                    .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema pos overflow"))?;
                return Ok(());
            }
            self.step(reader, frame, skip, next_depth)?;
        }
        Err(BitError::invalid(reader.bit_pos(), "unclosed schema block"))
    }

    fn run_loop(
        &self,
        reader: &mut BitReader<'_>,
        frame: &mut EvalFrame<'_, '_, '_, '_, '_>,
        count_val: f64,
        depth: usize,
    ) -> Result<(), BitError> {
        let next_depth = depth
            .checked_add(1)
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema depth overflow"))?;
        let body_start = *frame.pos;
        if !count_val.is_finite() || count_val <= 0.0 {
            return self.step(reader, frame, true, next_depth);
        }
        if count_val > f64::from(u32::MAX) {
            return Err(BitError::invalid(
                reader.bit_pos(),
                "schema loop count exceeds u32",
            ));
        }
        let mut count: u32 = 0;
        let max_iters = count_val;
        let mut end_pos = body_start;
        while f64::from(count) < max_iters {
            *frame.pos = body_start;
            frame.state.loops.push(count);
            let step_res = self.step(reader, frame, false, next_depth);
            frame.state.loops.pop();
            step_res?;
            end_pos = *frame.pos;
            count = count.checked_add(1).ok_or_else(|| {
                BitError::invalid(reader.bit_pos(), "schema loop counter overflow")
            })?;
        }
        *frame.pos = end_pos;
        Ok(())
    }
}

struct EvalFrame<'t, 'p, 's, 'g, 'h> {
    tokens: &'t [u32],
    pos: &'p mut usize,
    state: &'s mut EvalState,
    geom: &'g mut Option<&'h mut dyn SchemaGeometryHook>,
}

struct EvalState {
    vars: BTreeMap<u32, f64>,
    stack: Vec<f64>,
    loops: Vec<u32>,
    start_bit: usize,
    steps: usize,
    unknown_skipped: usize,
}

fn next_token(tokens: &[u32], pos: &mut usize, bit_pos: usize) -> Result<u32, BitError> {
    let &tok = tokens
        .get(*pos)
        .ok_or_else(|| BitError::invalid(bit_pos, "schema operand past end of program"))?;
    *pos = pos
        .checked_add(1)
        .ok_or_else(|| BitError::invalid(bit_pos, "schema pos overflow"))?;
    Ok(tok)
}

fn pop_stack(state: &mut EvalState, bit_pos: usize) -> Result<f64, BitError> {
    state
        .stack
        .pop()
        .ok_or_else(|| BitError::invalid(bit_pos, "schema stack underflow"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_writer::BitWriter;

    #[test]
    fn evaluates_version_gated_and_simple_for_extensions() {
        let mut w = BitWriter::new();
        // Schema entry for type 310:
        // Block_Version 8137 { Data_Double } Block_End (skipped)
        // Block_Version 9000 { Data_Boolean SimpleFor Data_Unsigned_Integer } Block_End (read)
        let tokens = vec![
            TOK_BLOCK_VERSION,
            8137,
            TOK_DATA_DOUBLE,
            TOK_BLOCK_END,
            TOK_BLOCK_VERSION,
            9000,
            TOK_DATA_BOOL,
            TOK_SIMPLE_FOR,
            TOK_DATA_U32,
            TOK_BLOCK_END,
        ];
        w.write_u32(1);
        w.write_u32(310);
        w.write_u32(u32::try_from(tokens.len()).unwrap());
        for t in tokens {
            w.write_u32(t);
        }
        let payload_start = w.bit_len();
        w.write_bool(true);
        w.write_u32(2);
        w.write_u32(11);
        w.write_u32(22);
        let bytes = w.finish();

        let mut r = BitReader::new(&bytes);
        let (entries, mut eval) = SchemaTable::read(&mut r).expect("schema reads");
        assert_eq!(entries.len(), 1);
        assert_eq!(r.bit_pos(), payload_start);
        let consumed = eval.evaluate(&mut r, 310, None).expect("eval");
        assert!(consumed > 0);
        assert!(r.is_only_zero_padding());
    }
}
