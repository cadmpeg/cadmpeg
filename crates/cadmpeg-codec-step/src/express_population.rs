// SPDX-License-Identifier: Apache-2.0
//! Shared EXPRESS entity-population graph bridging opt-in STEP alternate
//! encodings (Part 28 XML and Part 26 HDF5) with the Part 21 reader and
//! exporter pipeline.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;
use std::fmt::Write as _;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_core::dialect::{DialectId, DialectLayers, DialectMatch};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{target::TargetRequest, EncodeInput, Encoder};
use cadmpeg_ir::codec::Codec;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::hash::digest::Sha256Digest;
use cadmpeg_ir::part21::lex::BinaryValue;
use cadmpeg_ir::part21::strings;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::SourceMeta;

use crate::dialect::StepSchema;
use crate::options::StepWriteOptions;
use crate::parse::{self, Exchange, Value};
use crate::reader;
use crate::StepCodec;

/// Header metadata carried by an EXPRESS entity population.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PopulationHeader {
    pub(crate) name: String,
    pub(crate) description: Vec<String>,
    pub(crate) timestamp: String,
    pub(crate) author: Vec<String>,
    pub(crate) organization: Vec<String>,
    pub(crate) preprocessor_version: String,
    pub(crate) originating_system: String,
    pub(crate) authorization: String,
    pub(crate) implementation_level: String,
    pub(crate) schema_identifier: String,
}

impl PopulationHeader {
    pub(crate) fn for_schema(schema_identifier: impl Into<String>) -> Self {
        Self {
            name: "cadmpeg_model".to_owned(),
            description: vec!["CAD model exported by cadmpeg".to_owned()],
            timestamp: "1970-01-01T00:00:00".to_owned(),
            author: vec![String::new()],
            organization: vec![String::new()],
            preprocessor_version: "cadmpeg".to_owned(),
            originating_system: "cadmpeg".to_owned(),
            authorization: String::new(),
            implementation_level: "2;1".to_owned(),
            schema_identifier: schema_identifier.into(),
        }
    }
}

/// Typed EXPRESS attribute value inside a population record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PopulationValue {
    /// Reference to another entity instance identifier within the population.
    Reference(u64),
    /// Reference to an external resource instance.
    ExternalReference(u64),
    /// Reference to an EXPRESS entity constant.
    ConstantEntity(String),
    /// Reference to an EXPRESS value constant.
    ExpressValueConstant(String),
    /// Signed 64-bit integer.
    Integer(i64),
    /// Finite IEEE 754 floating-point real.
    Real(f64),
    /// Enumeration or logical literal name (without surrounding dots).
    Enumeration(String),
    /// UTF-8 string value.
    String(String),
    /// Raw Part 21 string-token bytes when not plain UTF-8.
    RawStringBytes(Vec<u8>),
    /// Packed binary octets (unused trailing bits assumed 0 on round-trip).
    Binary(Vec<u8>),
    /// Edition-3 resource URI token.
    Resource(String),
    /// Omitted / unset optional value (`$`).
    Omitted,
    /// Derived attribute placeholder (`*`).
    Derived,
    /// Ordered aggregate (`LIST`, `ARRAY`, `SET`, or `BAG`).
    List(Vec<PopulationValue>),
    /// Explicitly typed select/parameter wrapper (`TYPE(value)`).
    Typed(String, Box<PopulationValue>),
}

/// One typed entity partial inside a simple or complex EXPRESS record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PopulationPartial {
    pub(crate) name: String,
    pub(crate) args: Vec<PopulationValue>,
}

/// One EXPRESS entity instance inside a population.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PopulationRecord {
    pub(crate) id: u64,
    pub(crate) partials: Vec<PopulationPartial>,
}

/// Validated EXPRESS entity population independent of Part 21 / Part 28 / Part 26 framing.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Population {
    pub(crate) header: PopulationHeader,
    pub(crate) records: Vec<PopulationRecord>,
}

impl Population {
    /// Exports `ir` through [`StepCodec`] for `schema` and captures its
    /// EXPRESS entity population.
    pub(crate) fn from_ir(
        ir: &CadIr,
        schema: StepSchema,
        options: &StepWriteOptions,
    ) -> Result<Self, CodecError> {
        let codec = StepCodec {
            options: options.clone(),
        };
        let plan = codec
            .plan(
                EncodeInput::new(ir, None)
                    .with_target(TargetRequest::Explicit(schema.descriptor().id.as_str())),
            )
            .map_err(|e| CodecError::malformed(e.to_string()))?;
        let mut p21_bytes = Vec::new();
        plan.write_to(&mut p21_bytes)
            .map_err(|e| CodecError::malformed(e.to_string()))?;
        Self::from_part21(&p21_bytes)
    }

    /// Parses a Part 21 exchange into an EXPRESS [`Population`].
    pub(crate) fn from_part21(bytes: &[u8]) -> Result<Self, CodecError> {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(bytes, &arena, &policy)?;
        let (exchange, _diagnostics) = parse::parse(root.window(), &ctx)?;
        let result = Self::from_exchange(&exchange, &ctx);
        ctx.finish_session()?;
        result
    }

    fn from_exchange(exchange: &Exchange, ctx: &DecodeContext<'_>) -> Result<Self, CodecError> {
        let schema_identifier = exchange
            .schema_identifiers()
            .next()
            .unwrap_or_default()
            .to_owned();
        let mut header = PopulationHeader::for_schema(schema_identifier);
        exchange
            .implementation_level()
            .clone_into(&mut header.implementation_level);

        for rec in exchange.header() {
            match rec.name.as_str() {
                "FILE_DESCRIPTION" => {
                    if let Some(val) = rec.parameters.first() {
                        header.description = extract_string_list(exchange, val);
                    }
                    if let Some(val) = rec.parameters.get(1) {
                        if let Some(s) = extract_single_string(exchange, val) {
                            header.implementation_level = s;
                        }
                    }
                }
                "FILE_NAME" => {
                    if let Some(s) = rec
                        .parameters
                        .first()
                        .and_then(|value| extract_single_string(exchange, value))
                    {
                        header.name = s;
                    }
                    if let Some(s) = rec
                        .parameters
                        .get(1)
                        .and_then(|value| extract_single_string(exchange, value))
                    {
                        header.timestamp = s;
                    }
                    if let Some(v) = rec.parameters.get(2) {
                        header.author = extract_string_list(exchange, v);
                    }
                    if let Some(v) = rec.parameters.get(3) {
                        header.organization = extract_string_list(exchange, v);
                    }
                    if let Some(s) = rec
                        .parameters
                        .get(4)
                        .and_then(|value| extract_single_string(exchange, value))
                    {
                        header.preprocessor_version = s;
                    }
                    if let Some(s) = rec
                        .parameters
                        .get(5)
                        .and_then(|value| extract_single_string(exchange, value))
                    {
                        header.originating_system = s;
                    }
                    if let Some(s) = rec
                        .parameters
                        .get(6)
                        .and_then(|value| extract_single_string(exchange, value))
                    {
                        header.authorization = s;
                    }
                }
                _ => {}
            }
        }

        let mut records = Vec::new();
        records
            .try_reserve_exact(exchange.records().len())
            .map_err(|_| CodecError::malformed("EXPRESS population record allocation failed"))?;
        for (&id, raw) in exchange.records() {
            let mut partials = Vec::new();
            partials
                .try_reserve_exact(raw.partials.len())
                .map_err(|_| {
                    CodecError::malformed("EXPRESS population partial allocation failed")
                })?;
            for partial in &raw.partials {
                let mut args = Vec::new();
                args.try_reserve_exact(partial.parameters.len())
                    .map_err(|_| {
                        CodecError::malformed("EXPRESS population argument allocation failed")
                    })?;
                for value in &partial.parameters {
                    args.push(convert_parse_value(exchange, value, ctx)?);
                }
                partials.push(PopulationPartial {
                    name: partial.name.as_str().to_owned(),
                    args,
                });
            }
            records.push(PopulationRecord { id, partials });
        }
        Ok(Self { header, records })
    }

    /// Deterministically renders this population as canonical ISO 10303-21 clear text.
    pub(crate) fn to_part21(&self) -> Result<Vec<u8>, CodecError> {
        let mut out = String::new();
        out.push_str("ISO-10303-21;\nHEADER;\n");

        out.push_str("FILE_DESCRIPTION((");
        write_p21_string_list(&mut out, &self.header.description);
        out.push_str("),'");
        out.push_str(&strings::encode(&self.header.implementation_level));
        out.push_str("');\n");

        out.push_str("FILE_NAME('");
        out.push_str(&strings::encode(&self.header.name));
        out.push_str("','");
        out.push_str(&strings::encode(&self.header.timestamp));
        out.push_str("',(");
        write_p21_string_list(&mut out, &self.header.author);
        out.push_str("),(");
        write_p21_string_list(&mut out, &self.header.organization);
        out.push_str("),'");
        out.push_str(&strings::encode(&self.header.preprocessor_version));
        out.push_str("','");
        out.push_str(&strings::encode(&self.header.originating_system));
        out.push_str("','");
        out.push_str(&strings::encode(&self.header.authorization));
        out.push_str("');\n");

        out.push_str("FILE_SCHEMA(('");
        out.push_str(&strings::encode(&self.header.schema_identifier));
        out.push_str("'));\nENDSEC;\nDATA;\n");

        for record in &self.records {
            write!(&mut out, "#{}=", record.id)
                .map_err(|e| CodecError::malformed(format!("format Part 21 id: {e}")))?;
            if let [partial] = record.partials.as_slice() {
                out.push_str(&partial.name);
                out.push('(');
                write_p21_args(&mut out, &partial.args)?;
                out.push(')');
            } else {
                out.push('(');
                for partial in &record.partials {
                    out.push_str(&partial.name);
                    out.push('(');
                    write_p21_args(&mut out, &partial.args)?;
                    out.push(')');
                }
                out.push(')');
            }
            out.push_str(";\n");
        }
        out.push_str("ENDSEC;\nEND-ISO-10303-21;\n");
        Ok(out.into_bytes())
    }

    /// Decodes this validated population through the shared STEP Part 21 reader
    /// pipeline, recording the original alternate-encoding digest and explicit
    /// adapter provenance attributes.
    pub(crate) fn decode_to_ir(
        &self,
        source_bytes: &[u8],
        dialect_id: DialectId,
        adapter_attributes: BTreeMap<NonBlankString, String>,
    ) -> Result<CadIr, CodecError> {
        let p21_bytes = self.to_part21()?;
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
        let (exchange, diagnostics) = parse::parse(&p21_bytes, &ctx)?;
        let token = Codec::native_token(&StepCodec::default());
        let source_digest = Sha256Digest::digest(source_bytes);
        let mut decoded = reader::decode_exchange(
            &p21_bytes,
            exchange,
            &diagnostics,
            &ctx,
            token,
            reader::Packaging::Bare,
            source_digest,
        )?;
        decoded.ir.state_root_definition(
            &ctx,
            reader::product::document_definition_id(),
            cadmpeg_ir::ExternalDocument::default(),
        )?;
        ctx.finish_session()?;

        let mut declared = BTreeMap::new();
        for (k, v) in &adapter_attributes {
            declared.insert(k.clone(), v.clone());
        }
        let matched = DialectMatch::admitted(dialect_id).with_declared(declared);
        let mut merged_attrs = decoded
            .ir
            .source
            .take()
            .map_or_else(BTreeMap::new, |source| source.attributes);
        merged_attrs.extend(adapter_attributes);
        decoded.ir.source = Some(SourceMeta::classified(
            DialectLayers::of(matched),
            merged_attrs,
        ));
        decoded.ir.finalize();
        Ok(decoded.ir)
    }

    /// Computes a canonical table name for an entity record (alphabetically
    /// sorted partial names joined by `+` for complex entities, per ISO 10303-26).
    pub(crate) fn table_name(record: &PopulationRecord) -> String {
        if let [partial] = record.partials.as_slice() {
            return partial.name.clone();
        }
        let mut names: Vec<&str> = record.partials.iter().map(|p| p.name.as_str()).collect();
        names.sort_unstable();
        names.join("+")
    }
}

/// Checks whether a [`StepSchema`] is an AP242 edition supported by the opt-in
/// Part 28 XML and Part 26 HDF5 bindings, returning its canonical OID arcs
/// (e.g. `"1 0 10303 442 4 1 4"`).
pub(crate) fn ap242_schema_oid(schema: StepSchema) -> Option<&'static str> {
    match schema {
        StepSchema::Ap242Edition1 => Some("1 0 10303 442 1 1 4"),
        StepSchema::Ap242Edition2 => Some("1 0 10303 442 3 1 4"),
        StepSchema::Ap242Edition3 => Some("1 0 10303 442 4 1 4"),
        StepSchema::Ap203Edition1 | StepSchema::Ap203Edition2 | StepSchema::Ap214 => None,
    }
}

/// Base EXPRESS schema identifier for AP242.
pub(crate) const AP242_EXPRESS_SCHEMA: &str = "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF";

/// The text a string token states, or its octets as UTF-8 where an escape of
/// them states no text.
fn extract_single_string(exchange: &Exchange, value: &Value) -> Option<String> {
    match value {
        Value::String(bytes) => Some(
            exchange
                .decode_string(bytes)
                .unwrap_or_else(|_| String::from_utf8_lossy(bytes).into_owned()),
        ),
        _ => None,
    }
}

fn extract_string_list(exchange: &Exchange, value: &Value) -> Vec<String> {
    match value {
        Value::List(items) => items
            .iter()
            .filter_map(|item| extract_single_string(exchange, item))
            .collect(),
        _ => extract_single_string(exchange, value).into_iter().collect(),
    }
}

fn convert_parse_value(
    exchange: &Exchange,
    value: &Value,
    ctx: &DecodeContext<'_>,
) -> Result<PopulationValue, CodecError> {
    let _depth = ctx.enter_nested("express_population_value_depth")?;
    Ok(match value {
        Value::Reference(id) => PopulationValue::Reference(*id),
        Value::ExternalReference(id) => PopulationValue::ExternalReference(*id),
        Value::ConstantEntity(text) => PopulationValue::ConstantEntity(text.as_str().to_owned()),
        Value::ExpressValueConstant(text) => {
            PopulationValue::ExpressValueConstant(text.as_str().to_owned())
        }
        Value::Integer(v) => PopulationValue::Integer(*v),
        Value::Real(v) => PopulationValue::Real(v.get()),
        Value::UninterpretedLiteral(cause) => {
            return Err(CodecError::malformed(format!(
                "uninterpreted literal in EXPRESS population: {cause:?}"
            )));
        }
        Value::Enumeration(text) => PopulationValue::Enumeration(text.as_str().to_owned()),
        Value::String(bytes) => exchange.decode_string(bytes).map_or_else(
            |_| PopulationValue::RawStringBytes(bytes.to_vec()),
            PopulationValue::String,
        ),
        Value::Binary(bin) => convert_binary(bin),
        Value::Resource(text) => PopulationValue::Resource(text.as_str().to_owned()),
        Value::Omitted => PopulationValue::Omitted,
        Value::Derived => PopulationValue::Derived,
        Value::List(items) => {
            let mut out = Vec::new();
            out.try_reserve_exact(items.len())
                .map_err(|_| CodecError::malformed("EXPRESS population list allocation failed"))?;
            for item in items {
                out.push(convert_parse_value(exchange, item, ctx)?);
            }
            PopulationValue::List(out)
        }
        Value::Typed(name, inner) => PopulationValue::Typed(
            name.as_str().to_owned(),
            Box::new(convert_parse_value(exchange, inner, ctx)?),
        ),
    })
}

fn convert_binary(bin: &BinaryValue) -> PopulationValue {
    PopulationValue::Binary(bin.data().to_vec())
}

fn write_p21_string_list(out: &mut String, items: &[String]) {
    if items.is_empty() {
        out.push_str("''");
        return;
    }
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        out.push('\'');
        out.push_str(&strings::encode(item));
        out.push('\'');
    }
}

fn push_hex_byte(out: &mut String, byte: u8) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    if let Some(&hi) = HEX.get(usize::from(byte >> 4)) {
        out.push(char::from(hi));
    }
    if let Some(&lo) = HEX.get(usize::from(byte & 0x0F)) {
        out.push(char::from(lo));
    }
}

fn push_p21_raw_bytes(out: &mut String, bytes: &[u8]) {
    for &b in bytes {
        if b == b'\'' {
            out.push_str("''");
        } else if b.is_ascii() {
            out.push(char::from(b));
        } else {
            out.push_str("\\X\\");
            push_hex_byte(out, b);
        }
    }
}

fn write_p21_args(out: &mut String, args: &[PopulationValue]) -> Result<(), CodecError> {
    for (idx, arg) in args.iter().enumerate() {
        if idx > 0 {
            out.push(',');
        }
        write_p21_value(out, arg)?;
    }
    Ok(())
}

fn write_p21_value(out: &mut String, value: &PopulationValue) -> Result<(), CodecError> {
    match value {
        PopulationValue::Reference(id) => {
            write!(out, "#{id}")
                .map_err(|e| CodecError::malformed(format!("format Part 21 ref: {e}")))?;
        }
        PopulationValue::ExternalReference(id) => {
            write!(out, "#{id}")
                .map_err(|e| CodecError::malformed(format!("format Part 21 ext ref: {e}")))?;
        }
        PopulationValue::ConstantEntity(name) => {
            out.push('#');
            out.push_str(name);
        }
        PopulationValue::ExpressValueConstant(name) => {
            out.push('@');
            out.push_str(name);
        }
        PopulationValue::Integer(v) => {
            write!(out, "{v}")
                .map_err(|e| CodecError::malformed(format!("format Part 21 int: {e}")))?;
        }
        PopulationValue::Real(v) => {
            let finite = FiniteReal::new(*v)
                .ok_or_else(|| CodecError::malformed("non-finite real in EXPRESS population"))?;
            let val = finite.get();
            if val.fract() == 0.0 && val.abs() < 1e15 {
                write!(out, "{val:.1}")
                    .map_err(|e| CodecError::malformed(format!("format Part 21 real: {e}")))?;
            } else {
                write!(out, "{val}")
                    .map_err(|e| CodecError::malformed(format!("format Part 21 real: {e}")))?;
            }
        }
        PopulationValue::Enumeration(name) => {
            let trimmed = name.trim_matches('.');
            out.push('.');
            out.push_str(trimmed);
            out.push('.');
        }
        PopulationValue::String(s) => {
            out.push('\'');
            out.push_str(&strings::encode(s));
            out.push('\'');
        }
        PopulationValue::RawStringBytes(bytes) => {
            out.push('\'');
            push_p21_raw_bytes(out, bytes);
            out.push('\'');
        }
        PopulationValue::Binary(bytes) => {
            out.push_str("\"0");
            for &b in bytes {
                push_hex_byte(out, b);
            }
            out.push('"');
        }
        PopulationValue::Resource(uri) => {
            out.push('<');
            out.push_str(uri);
            out.push('>');
        }
        PopulationValue::Omitted => out.push('$'),
        PopulationValue::Derived => out.push('*'),
        PopulationValue::List(items) => {
            out.push('(');
            write_p21_args(out, items)?;
            out.push(')');
        }
        PopulationValue::Typed(name, inner) => {
            out.push_str(name);
            out.push('(');
            write_p21_value(out, inner)?;
            out.push(')');
        }
    }
    Ok(())
}

/// Validates that the reference graph stays within `max_ref_depth` for acyclic
/// chain lengths. Cycles are tolerated by tracking active DFS stack members.
pub(crate) fn validate_reference_depth(
    records: &[PopulationRecord],
    max_ref_depth: usize,
) -> Result<(), (u64, usize)> {
    let mut adj: BTreeMap<u64, Vec<u64>> = BTreeMap::new();
    for rec in records {
        let mut targets = Vec::new();
        for partial in &rec.partials {
            for arg in &partial.args {
                collect_refs(arg, &mut targets);
            }
        }
        adj.insert(rec.id, targets);
    }

    // `memo[node]` stores the maximum acyclic chain length starting at `node`.
    let mut memo: BTreeMap<u64, usize> = BTreeMap::new();
    let mut visiting: BTreeMap<u64, bool> = BTreeMap::new();

    for rec in records {
        if memo.contains_key(&rec.id) {
            continue;
        }
        // Stack entries: (node, next_child_idx, max_height_so_far).
        let mut stack: Vec<(u64, usize, usize)> = vec![(rec.id, 0, 0)];
        visiting.insert(rec.id, true);
        while let Some((node, next_idx, max_height)) = stack.last().copied() {
            let targets_len = adj.get(&node).map_or(0, Vec::len);
            if next_idx < targets_len {
                let Some(next_slot) = next_idx.checked_add(1) else {
                    return Err((node, max_ref_depth));
                };
                if let Some(last) = stack.last_mut() {
                    last.1 = next_slot;
                }
                let Some(target) = adj
                    .get(&node)
                    .and_then(|targets| targets.get(next_idx))
                    .copied()
                else {
                    continue;
                };
                if let Some(&child_height) = memo.get(&target) {
                    let Some(candidate) = child_height.checked_add(1) else {
                        return Err((node, max_ref_depth));
                    };
                    if candidate > max_ref_depth {
                        return Err((node, candidate));
                    }
                    if let Some(last) = stack.last_mut() {
                        last.2 = last.2.max(candidate);
                    }
                } else if !visiting.get(&target).copied().unwrap_or(false) {
                    // Guard against very deep unmemoized stacks before pushing.
                    if stack.len() > max_ref_depth {
                        return Err((target, stack.len()));
                    }
                    visiting.insert(target, true);
                    stack.push((target, 0, 0));
                }
            } else {
                visiting.remove(&node);
                memo.insert(node, max_height);
                stack.pop();
                if max_height > max_ref_depth {
                    return Err((node, max_height));
                }
                if let Some(parent) = stack.last_mut() {
                    let Some(candidate) = max_height.checked_add(1) else {
                        return Err((parent.0, max_ref_depth));
                    };
                    if candidate > max_ref_depth {
                        return Err((parent.0, candidate));
                    }
                    parent.2 = parent.2.max(candidate);
                }
            }
        }
    }
    Ok(())
}

fn collect_refs(value: &PopulationValue, out: &mut Vec<u64>) {
    match value {
        PopulationValue::Reference(id) => out.push(*id),
        PopulationValue::List(items) => {
            for item in items {
                collect_refs(item, out);
            }
        }
        PopulationValue::Typed(_, inner) => collect_refs(inner, out),
        PopulationValue::ExternalReference(_)
        | PopulationValue::ConstantEntity(_)
        | PopulationValue::ExpressValueConstant(_)
        | PopulationValue::Integer(_)
        | PopulationValue::Real(_)
        | PopulationValue::Enumeration(_)
        | PopulationValue::String(_)
        | PopulationValue::RawStringBytes(_)
        | PopulationValue::Binary(_)
        | PopulationValue::Resource(_)
        | PopulationValue::Omitted
        | PopulationValue::Derived => {}
    }
}

#[cfg(test)]
mod tests {
    use super::PopulationValue;
    use super::{Population, PopulationHeader, PopulationPartial, PopulationRecord};

    #[test]
    fn a_string_of_the_population_reads_back_from_its_part21_text() {
        let text = "a\\b 'c' \u{eb}".to_owned();
        let mut header = PopulationHeader::for_schema("AP242_MANAGED_MODEL_BASED_3D_ENGINEERING");
        header.name.clone_from(&text);
        let population = Population {
            header,
            records: vec![PopulationRecord {
                id: 1,
                partials: vec![PopulationPartial {
                    name: "DESCRIPTIVE_REPRESENTATION_ITEM".to_owned(),
                    args: vec![PopulationValue::String(text.clone())],
                }],
            }],
        };
        let written = population.to_part21().expect("write Part 21");
        let read = Population::from_part21(&written).expect("read Part 21");
        assert_eq!(read.header.name, text);
        assert_eq!(read.records, population.records);
    }
}
