// SPDX-License-Identifier: Apache-2.0
//! ISO 14739-1 schema extension table and bounded token evaluator.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};

use super::{BitError, BitReader};

/// Native ISO 14739-1 version decoded directly by the typed readers.
/// `Block_Version` sections with version `<= NATIVE_VERSION` are skipped.
pub(crate) const NATIVE_VERSION: u32 = 8137;

// resource-cap: MAX_DEPTH = 2
const MAX_DEPTH: usize = 64;
/// Evaluation steps one stream may take before the allowances below.
const BASE_STEP_BUDGET: u64 = 1 << 24;
/// Steps added for each bit the programs consume and for each evaluation.
const STEPS_PER_UNIT: u64 = 64;
/// Values a program may hold beyond one for each bit it consumed.
const BASE_STACK_BUDGET: usize = 1 << 16;
/// Entries of one schema table. An entry describes one entity type.
// resource-cap: MAX_SCHEMA_ENTRIES = 1
const MAX_SCHEMA_ENTRIES: usize = 1 << 16;
/// Tokens of all programs of one schema table.
// resource-cap: MAX_SCHEMA_TOKENS = 1
const MAX_SCHEMA_TOKENS: usize = 1 << 20;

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

/// The per-entity schema extension programs in force, carried at the start of
/// `FileStructureGlobals` or `ModelFileData`, and the evaluation work spent on
/// every table of one stream.
#[derive(Debug, Clone)]
pub(crate) struct SchemaTable {
    programs: BTreeMap<u32, Vec<u32>>,
    entries: usize,
    native_version: u32,
    steps: u64,
    step_budget: u64,
}

impl SchemaTable {
    /// Builds an empty evaluator with [`NATIVE_VERSION`].
    pub(crate) fn empty() -> Self {
        Self {
            programs: BTreeMap::new(),
            entries: 0,
            native_version: NATIVE_VERSION,
            steps: 0,
            step_budget: BASE_STEP_BUDGET,
        }
    }

    /// The number of entries the table in force was read with.
    pub(crate) fn len(&self) -> usize {
        self.entries
    }

    /// Drops the programs in force. The work already spent stays counted.
    pub(crate) fn clear(&mut self) {
        self.programs.clear();
        self.entries = 0;
    }

    /// Reads the schema entry table from the beginning of a globals or
    /// model-file section and puts it in force in place of the previous one.
    pub(crate) fn read(
        &mut self,
        reader: &mut BitReader<'_>,
        ctx: &DecodeContext<'_>,
    ) -> Result<(), BitError> {
        self.clear();
        let count = reader.read_length(1)?;
        if count > MAX_SCHEMA_ENTRIES {
            return Err(BitError::invalid(
                reader.bit_pos(),
                format!("schema table has {count} entries"),
            ));
        }
        ctx.charge_entities(u64_from_index(count), "PRC schema entry")?;
        let mut token_total = 0usize;
        for _ in 0..count {
            let entity_type = reader.read_u32()?;
            let token_count = reader.read_length(1)?;
            token_total = token_total
                .checked_add(token_count)
                .filter(|total| *total <= MAX_SCHEMA_TOKENS)
                .ok_or_else(|| {
                    BitError::invalid(reader.bit_pos(), "schema table has too many tokens")
                })?;
            ctx.charge_entities(u64_from_index(token_count), "PRC schema token")?;
            let mut tokens = Vec::new();
            tokens.try_reserve_exact(token_count).map_err(|_| {
                BitError::invalid(reader.bit_pos(), "schema token allocation failed")
            })?;
            for _ in 0..token_count {
                tokens.push(reader.read_u32()?);
            }
            self.programs.insert(entity_type, tokens);
        }
        self.entries = count;
        Ok(())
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
        self.step_budget = self
            .step_budget
            .checked_add(STEPS_PER_UNIT)
            .ok_or_else(|| BitError::invalid(start_bit, "schema step budget overflows"))?;
        let mut state = EvalState {
            vars: BTreeMap::new(),
            stack: Vec::new(),
            loops: Vec::new(),
            start_bit,
            steps: self.steps,
            step_budget: self.step_budget,
        };
        let result = self.eval_type(reader, entity_type, &mut state, &mut geom, 0);
        self.steps = state.steps;
        result?;
        let consumed = reader
            .bit_pos()
            .checked_sub(start_bit)
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema cursor moved backward"))?;
        self.step_budget = u64_from_index(consumed)
            .checked_mul(STEPS_PER_UNIT)
            .and_then(|earned| self.step_budget.checked_add(earned))
            .ok_or_else(|| BitError::invalid(start_bit, "schema step budget overflows"))?;
        Ok(consumed)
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
                BitError::invalid(reader.bit_pos(), "schema step count overflows")
            })?;
        let consumed = reader
            .bit_pos()
            .checked_sub(frame.state.start_bit)
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema cursor moved backward"))?;
        let earned = u64_from_index(consumed)
            .checked_mul(STEPS_PER_UNIT)
            .ok_or_else(|| BitError::invalid(reader.bit_pos(), "schema step budget overflows"))?;
        let over = frame.state.steps.checked_sub(frame.state.step_budget);
        if over.is_some_and(|over| over > earned) {
            return Err(BitError::invalid(
                reader.bit_pos(),
                "schema step budget exceeded",
            ));
        }
        let over = frame.state.stack.len().checked_sub(BASE_STACK_BUDGET);
        if over.is_some_and(|over| over > consumed) {
            return Err(BitError::invalid(
                reader.bit_pos(),
                "schema value stack exceeded",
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
    steps: u64,
    step_budget: u64,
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
    use cadmpeg_core::decode::{DecodeArena, DecodeDemand, DecodePolicy};

    use super::*;
    use crate::test_writer::BitWriter;

    /// A stream holding one program for `entity_type`, repeated `entries` times.
    fn table_bytes(entity_type: u32, tokens: &[u32], entries: u32) -> Vec<u8> {
        let mut w = BitWriter::new();
        w.write_u32(entries);
        for _ in 0..entries {
            w.write_u32(entity_type);
            w.write_u32(u32::try_from(tokens.len()).unwrap());
            for &t in tokens {
                w.write_u32(t);
            }
        }
        w.finish()
    }

    /// Evaluates a program until it is refused, returning how often it ran.
    fn evaluations_until_refused(tokens: &[u32], limit: u32) -> u32 {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
        let bytes = table_bytes(201, tokens, 1);
        let mut reader = BitReader::new(&bytes);
        let mut table = SchemaTable::empty();
        table.read(&mut reader, &decode).expect("schema reads");
        (0..limit)
            .find(|_| table.evaluate(&mut reader, 201, None).is_err())
            .unwrap_or(limit)
    }

    #[test]
    fn blocks_nested_past_the_limit_are_refused() {
        let tokens = [TOK_BLOCK_START; MAX_DEPTH + 2];
        assert_eq!(evaluations_until_refused(&tokens, 1), 0);
    }

    #[test]
    fn a_loop_that_reads_no_bit_spends_one_budget_for_all_evaluations() {
        let tokens = [TOK_FOR, TOK_VALUE_CONSTANT, 999_000, TOK_VALUE_DECLARE, 1];
        let ran = evaluations_until_refused(&tokens, 1000);
        assert!((1..100).contains(&ran), "{ran}");
    }

    #[test]
    fn a_loop_that_piles_up_values_is_refused() {
        let tokens = [TOK_FOR, TOK_VALUE_CONSTANT, 999_000, TOK_VALUE_CONSTANT, 1];
        assert_eq!(evaluations_until_refused(&tokens, 1), 0);
    }

    #[test]
    fn a_table_with_more_entries_than_entity_types_is_refused() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
        let bytes = table_bytes(9999, &[], u32::try_from(MAX_SCHEMA_ENTRIES).unwrap() + 1);
        let mut table = SchemaTable::empty();
        let refused = table.read(&mut BitReader::new(&bytes), &decode);
        assert!(matches!(refused, Err(BitError::Invalid { .. })));
    }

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
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let decode = DecodeContext::new(&arena, &policy, DecodeDemand::default());
        let mut eval = SchemaTable::empty();
        eval.read(&mut r, &decode).expect("schema reads");
        assert_eq!(eval.len(), 1);
        assert_eq!(r.bit_pos(), payload_start);
        let consumed = eval.evaluate(&mut r, 310, None).expect("eval");
        assert!(consumed > 0);
        assert!(r.is_only_zero_padding());
    }
}
