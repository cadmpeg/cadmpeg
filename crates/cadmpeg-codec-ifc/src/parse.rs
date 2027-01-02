// SPDX-License-Identifier: Apache-2.0
//! Bounded ISO 10303-21 Part 21 header, inventory, and typed entity-graph parser for IFC.

#![cfg_attr(
    not(test),
    deny(
        clippy::arithmetic_side_effects,
        clippy::disallowed_methods,
        clippy::indexing_slicing
    )
)]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, LimitScope, ResourceLimit, WorkBudget};
use cadmpeg_core::CodecError;
use cadmpeg_ir::part21::lex::{Lexer, LiteralAdmission, Token, TokenKind};
use cadmpeg_ir::part21::strings::{decode as decode_p21_string, DirectText};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::IfcLossCode;

/// Maximum number of `DATA;` entity records scanned per document before capping.
// resource-cap: MAX_ENTITY_WORK = 4
pub(crate) const MAX_ENTITY_WORK: usize = 2_000_000;

// resource-cap: MAX_COLLECTED_LABELS = 1
const MAX_COLLECTED_LABELS: usize = 16;

// resource-cap: MAX_HEADER_DEPTH = 1
const MAX_HEADER_DEPTH: usize = 16;

// resource-cap: MAX_ARG_DEPTH = 1
const MAX_ARG_DEPTH: usize = 32;

/// Typed ISO 10303-21 Part 21 parameter value.
#[derive(Debug, Clone)]
pub(crate) enum IfcValue {
    Null,
    Derived,
    Ref(u64),
    Int(i64),
    Real(f64),
    String(Vec<u8>),
    Enum(String),
    Typed { name: String, value: Box<IfcValue> },
    List(Vec<IfcValue>),
    Other,
}

impl IfcValue {
    pub(crate) fn as_ref_id(&self) -> Option<u64> {
        match self {
            Self::Ref(id) => Some(*id),
            _ => None,
        }
    }

    pub(crate) fn as_number(&self) -> Option<f64> {
        match self {
            Self::Real(v) => v.is_finite().then_some(*v),
            Self::Int(v) => cadmpeg_core::convert::f64_from_i64(*v),
            Self::Typed { value, .. } => value.as_number(),
            _ => None,
        }
    }

    pub(crate) fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(v) => Some(*v),
            Self::Typed { value, .. } => value.as_int(),
            _ => None,
        }
    }

    pub(crate) fn as_enum(&self) -> Option<&str> {
        match self {
            Self::Enum(name) => Some(name.as_str()),
            Self::Typed { value, .. } => value.as_enum(),
            _ => None,
        }
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self.as_enum()? {
            "T" | "TRUE" => Some(true),
            "F" | "FALSE" => Some(false),
            _ => None,
        }
    }

    pub(crate) fn as_list(&self) -> Option<&[IfcValue]> {
        match self {
            Self::List(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    pub(crate) fn as_string_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::String(bytes) => Some(bytes.as_slice()),
            Self::Typed { value, .. } => value.as_string_bytes(),
            _ => None,
        }
    }

    pub(crate) fn unwrap_typed(&self) -> (&str, &IfcValue) {
        match self {
            Self::Typed { name, value } => (name.as_str(), value.as_ref()),
            _ => ("", self),
        }
    }
}

/// One parsed `DATA;` section entity instance.
#[derive(Debug, Clone)]
pub(crate) struct EntityRecord {
    pub(crate) id: u64,
    pub(crate) type_name: String,
    pub(crate) args: Vec<IfcValue>,
}

impl EntityRecord {
    pub(crate) fn arg(&self, index: usize) -> Option<&IfcValue> {
        self.args.get(index)
    }

    pub(crate) fn ref_arg(&self, index: usize) -> Option<u64> {
        self.args.get(index).and_then(IfcValue::as_ref_id)
    }

    pub(crate) fn number_arg(&self, index: usize) -> Option<f64> {
        self.args.get(index).and_then(IfcValue::as_number)
    }

    pub(crate) fn enum_arg(&self, index: usize) -> Option<&str> {
        self.args.get(index).and_then(IfcValue::as_enum)
    }

    pub(crate) fn bool_arg(&self, index: usize) -> Option<bool> {
        self.args.get(index).and_then(IfcValue::as_bool)
    }

    pub(crate) fn list_arg(&self, index: usize) -> Option<&[IfcValue]> {
        self.args.get(index).and_then(IfcValue::as_list)
    }

    pub(crate) fn string_arg(
        &self,
        index: usize,
        direct: DirectText,
        losses: &mut Vec<LossNote>,
    ) -> Option<String> {
        let bytes = self.args.get(index)?.as_string_bytes()?;
        decode_non_empty_string(bytes, direct, losses)
    }
}

/// Indexed Part 21 entity graph for semantic IFC projection.
#[derive(Debug, Default)]
pub(crate) struct EntityGraph {
    pub(crate) entities: BTreeMap<u64, EntityRecord>,
    pub(crate) by_type: BTreeMap<String, Vec<u64>>,
    /// Faces and caps triangulated from this graph with triangles outside
    /// their outline.
    pub(crate) off_outline: std::cell::Cell<usize>,
}

impl EntityGraph {
    pub(crate) fn get(&self, id: u64) -> Option<&EntityRecord> {
        self.entities.get(&id)
    }

    pub(crate) fn ids_of_type(&self, upper_type: &str) -> &[u64] {
        self.by_type.get(upper_type).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn insert(&mut self, record: EntityRecord) {
        let id = record.id;
        let type_name = record.type_name.clone();
        self.entities.insert(id, record);
        self.by_type.entry(type_name).or_default().push(id);
    }
}

/// Extracted ISO 10303-21 `HEADER;` metadata for an IFC exchange.
#[derive(Debug, Default)]
pub(crate) struct HeaderMetadata {
    pub(crate) descriptions: Vec<String>,
    pub(crate) implementation_level: Option<String>,
    pub(crate) file_name: Option<String>,
    pub(crate) time_stamp: Option<String>,
    pub(crate) authors: Vec<String>,
    pub(crate) organizations: Vec<String>,
    pub(crate) preprocessor_version: Option<String>,
    pub(crate) originating_system: Option<String>,
    pub(crate) authorization: Option<String>,
    pub(crate) file_schema: Vec<String>,
    pub(crate) has_file_description: bool,
    pub(crate) has_file_name: bool,
    pub(crate) has_file_schema: bool,
    pub(crate) losses: Vec<LossNote>,
}

impl HeaderMetadata {
    pub(crate) fn direct_text(&self) -> DirectText {
        match self.implementation_level.as_deref() {
            Some(level) if level.trim().starts_with('3') => DirectText::Utf8,
            _ => DirectText::Latin1,
        }
    }
}

/// Summary of an `IFCPROJECT` entity.
#[derive(Debug, Default)]
pub(crate) struct ProjectSummary {
    pub(crate) global_id: Option<String>,
    pub(crate) name: Option<String>,
    pub(crate) description: Option<String>,
}

/// Summary of an `IFCAPPLICATION` entity.
#[derive(Debug, Default)]
pub(crate) struct ApplicationSummary {
    pub(crate) version: Option<String>,
    pub(crate) full_name: Option<String>,
}

/// Extracted `DATA;` section inventory and key IFC metadata.
#[derive(Debug, Default)]
pub(crate) struct DataInventory {
    pub(crate) section_count: usize,
    pub(crate) total_entities: usize,
    pub(crate) entity_counts: BTreeMap<String, usize>,
    pub(crate) projects: Vec<ProjectSummary>,
    pub(crate) site_count: usize,
    pub(crate) building_count: usize,
    pub(crate) storey_count: usize,
    pub(crate) space_count: usize,
    pub(crate) facility_count: usize,
    pub(crate) site_names: Vec<String>,
    pub(crate) building_names: Vec<String>,
    pub(crate) storey_names: Vec<String>,
    pub(crate) si_units: Vec<String>,
    pub(crate) conversion_units: Vec<String>,
    pub(crate) applications: Vec<ApplicationSummary>,
    pub(crate) product_count: usize,
    pub(crate) geometry_count: usize,
    pub(crate) property_count: usize,
    /// Each statement that repeats an instance number, with its byte span.
    pub(crate) repeats: Vec<String>,
    pub(crate) syntax_errors: usize,
    pub(crate) scan_capped: bool,
}

/// Parsed IFC exchange metadata, `DATA;` inventory, and optional entity graph.
#[derive(Debug, Default)]
pub(crate) struct ParsedIfc {
    pub(crate) header: HeaderMetadata,
    pub(crate) inventory: DataInventory,
    pub(crate) graph: EntityGraph,
    pub(crate) losses: Vec<LossNote>,
}

/// Parses only the `HEADER;` section of an IFC Part 21 stream.
pub(crate) fn parse_header(
    bytes: &[u8],
    ctx: &DecodeContext<'_>,
) -> Result<HeaderMetadata, CodecError> {
    let mut lexer = Lexer::new(bytes, ctx);
    lexer.set_literal_admission(LiteralAdmission::Metadata);
    parse_header_with_lexer(&mut lexer)
}

/// Parses the `HEADER;` section and scans `DATA;` sections into inventory only.
pub(crate) fn parse_exchange(
    bytes: &[u8],
    ctx: &DecodeContext<'_>,
    work: &WorkBudget,
) -> Result<ParsedIfc, CodecError> {
    parse_exchange_inner(bytes, ctx, work, false)
}

/// Parses the `HEADER;` section and `DATA;` sections into both inventory and
/// typed entity graph under `work`.
pub(crate) fn parse_exchange_graph(
    bytes: &[u8],
    ctx: &DecodeContext<'_>,
    work: &WorkBudget,
) -> Result<ParsedIfc, CodecError> {
    parse_exchange_inner(bytes, ctx, work, true)
}

fn parse_exchange_inner(
    bytes: &[u8],
    ctx: &DecodeContext<'_>,
    work: &WorkBudget,
    collect_graph: bool,
) -> Result<ParsedIfc, CodecError> {
    let mut lexer = Lexer::new(bytes, ctx);
    lexer.set_literal_admission(LiteralAdmission::Metadata);
    let header = parse_header_with_lexer(&mut lexer)?;
    let mut losses = header.losses.clone();
    let direct = header.direct_text();
    let mut graph = EntityGraph::default();
    let inventory = scan_data_sections(
        &mut lexer,
        direct,
        work,
        &mut losses,
        collect_graph.then_some(&mut graph),
    )?;
    if !inventory.repeats.is_empty() {
        losses.push(IfcLossCode::EntityRepeated.note(format!(
            "{} DATA statement(s) repeat an instance number and are left out: {}",
            inventory.repeats.len(),
            inventory.repeats.join("; ")
        )));
    }
    Ok(ParsedIfc {
        header,
        inventory,
        graph,
        losses,
    })
}

fn parse_header_with_lexer(lexer: &mut Lexer<'_, '_, '_>) -> Result<HeaderMetadata, CodecError> {
    let mut header = HeaderMetadata::default();
    let mut fatal = None;
    let Some(first) = next_token_soft(lexer, &mut fatal) else {
        if let Some(err) = fatal {
            return Err(err);
        }
        return Err(CodecError::WrongFormat("empty IFC stream".into()));
    };
    if !is_name(&first, "ISO-10303-21") {
        return Err(CodecError::WrongFormat(
            "expected ISO-10303-21 opening keyword".into(),
        ));
    }
    let after_magic = next_token_soft(lexer, &mut fatal);
    if let Some(err) = fatal {
        return Err(err);
    }
    let maybe_header = match after_magic {
        Some(tok) if matches!(tok.kind, TokenKind::Semicolon) => next_token_soft(lexer, &mut fatal),
        other => {
            header.losses.push(
                IfcLossCode::HeaderNoncanonical
                    .note("missing semicolon after ISO-10303-21 opening keyword"),
            );
            other
        }
    };
    if let Some(err) = fatal {
        return Err(err);
    }

    let mut pending_tok = None;
    match maybe_header {
        Some(tok) if is_name(&tok, "HEADER") => {
            let after_header = next_token_soft(lexer, &mut fatal);
            if let Some(err) = fatal {
                return Err(err);
            }
            match after_header {
                Some(tok) if matches!(tok.kind, TokenKind::Semicolon) => {}
                other => {
                    header.losses.push(
                        IfcLossCode::HeaderNoncanonical
                            .note("missing semicolon after HEADER keyword"),
                    );
                    pending_tok = other;
                }
            }
        }
        _ => {
            header
                .losses
                .push(IfcLossCode::HeaderNoncanonical.note("missing HEADER section"));
            return Ok(header);
        }
    }

    loop {
        let Some(tok) = pending_tok
            .take()
            .or_else(|| next_token_soft(lexer, &mut fatal))
        else {
            if let Some(err) = fatal {
                return Err(err);
            }
            header
                .losses
                .push(IfcLossCode::HeaderNoncanonical.note("unterminated HEADER section"));
            break;
        };
        let TokenKind::Name(keyword) = tok.kind else {
            header.losses.push(
                IfcLossCode::HeaderNoncanonical
                    .note("unexpected token in HEADER section; skipping to next statement"),
            );
            skip_until_semicolon_soft(lexer, &mut fatal);
            if let Some(err) = fatal {
                return Err(err);
            }
            continue;
        };
        if keyword.eq_ignore_ascii_case("ENDSEC") {
            match next_token_soft(lexer, &mut fatal) {
                Some(tok) if matches!(tok.kind, TokenKind::Semicolon) => {}
                _ => {
                    if let Some(err) = fatal {
                        return Err(err);
                    }
                    header.losses.push(
                        IfcLossCode::HeaderNoncanonical.note("missing semicolon after ENDSEC"),
                    );
                }
            }
            break;
        }
        let args = read_statement_args(lexer, &mut header.losses, &mut fatal)?;
        match keyword.to_ascii_uppercase().as_str() {
            "FILE_DESCRIPTION" => {
                header.has_file_description = true;
                parse_file_description(&args, &mut header);
            }
            "FILE_NAME" => {
                header.has_file_name = true;
                parse_file_name(&args, &mut header);
            }
            "FILE_SCHEMA" => {
                header.has_file_schema = true;
                parse_file_schema(&args, &mut header);
            }
            _ => {}
        }
    }

    if !header.has_file_description || !header.has_file_name || !header.has_file_schema {
        let mut missing = Vec::new();
        if !header.has_file_description {
            missing.push("FILE_DESCRIPTION");
        }
        if !header.has_file_name {
            missing.push("FILE_NAME");
        }
        if !header.has_file_schema {
            missing.push("FILE_SCHEMA");
        }
        header
            .losses
            .push(IfcLossCode::HeaderNoncanonical.note(format!(
                "HEADER section omits required statement(s): {}",
                missing.join(", ")
            )));
    }
    Ok(header)
}

fn parse_file_description(args: &[IfcValue], header: &mut HeaderMetadata) {
    // Parse implementation_level first so FILE_DESCRIPTION strings pick the right text mode.
    if let Some(IfcValue::String(bytes)) = args.get(1) {
        if let Some(level) = decode_ifc_string(bytes, DirectText::Latin1, &mut header.losses) {
            header.implementation_level = Some(level);
        }
    }
    let direct = header.direct_text();
    if let Some(IfcValue::List(items)) = args.first() {
        for item in items {
            if let IfcValue::String(bytes) = item {
                if let Some(text) = decode_ifc_string(bytes, direct, &mut header.losses) {
                    header.descriptions.push(text);
                }
            }
        }
    }
}

fn parse_file_name(args: &[IfcValue], header: &mut HeaderMetadata) {
    let direct = header.direct_text();
    if let Some(IfcValue::String(bytes)) = args.first() {
        header.file_name = decode_non_empty_string(bytes, direct, &mut header.losses);
    }
    if let Some(IfcValue::String(bytes)) = args.get(1) {
        header.time_stamp = decode_non_empty_string(bytes, direct, &mut header.losses);
    }
    if let Some(IfcValue::List(items)) = args.get(2) {
        for item in items {
            if let IfcValue::String(bytes) = item {
                if let Some(text) = decode_non_empty_string(bytes, direct, &mut header.losses) {
                    header.authors.push(text);
                }
            }
        }
    }
    if let Some(IfcValue::List(items)) = args.get(3) {
        for item in items {
            if let IfcValue::String(bytes) = item {
                if let Some(text) = decode_non_empty_string(bytes, direct, &mut header.losses) {
                    header.organizations.push(text);
                }
            }
        }
    }
    if let Some(IfcValue::String(bytes)) = args.get(4) {
        header.preprocessor_version = decode_non_empty_string(bytes, direct, &mut header.losses);
    }
    if let Some(IfcValue::String(bytes)) = args.get(5) {
        header.originating_system = decode_non_empty_string(bytes, direct, &mut header.losses);
    }
    if let Some(IfcValue::String(bytes)) = args.get(6) {
        header.authorization = decode_non_empty_string(bytes, direct, &mut header.losses);
    }
}

fn parse_file_schema(args: &[IfcValue], header: &mut HeaderMetadata) {
    let direct = header.direct_text();
    if let Some(IfcValue::List(items)) = args.first() {
        for item in items {
            if let IfcValue::String(bytes) = item {
                if let Some(text) = decode_non_empty_string(bytes, direct, &mut header.losses) {
                    header.file_schema.push(text);
                }
            }
        }
    } else {
        header.losses.push(
            IfcLossCode::HeaderNoncanonical.note("FILE_SCHEMA argument is not a string list"),
        );
    }
}

fn inc_counter(counter: &mut usize) -> bool {
    let Some(next) = (*counter).checked_add(1) else {
        return false;
    };
    *counter = next;
    true
}

fn cap_inventory(inventory: &mut DataInventory, losses: &mut Vec<LossNote>) {
    inventory.scan_capped = true;
    losses.push(IfcLossCode::DataScanCapped.note(format!(
        "DATA section scan stopped after {} entities due to work or counter cap",
        inventory.total_entities
    )));
}

fn scan_data_sections(
    lexer: &mut Lexer<'_, '_, '_>,
    direct: DirectText,
    work: &WorkBudget,
    losses: &mut Vec<LossNote>,
    mut graph: Option<&mut EntityGraph>,
) -> Result<DataInventory, CodecError> {
    let mut inventory = DataInventory::default();
    let mut seen_ids: BTreeSet<u64> = BTreeSet::new();
    let mut scratch_losses = Vec::new();
    let mut fatal = None;

    while let Some(tok) = next_token_soft(lexer, &mut fatal) {
        let TokenKind::Name(section_name) = tok.kind else {
            continue;
        };
        if section_name.eq_ignore_ascii_case("END-ISO-10303-21") {
            break;
        }
        if !section_name.eq_ignore_ascii_case("DATA") {
            skip_until_semicolon_soft(lexer, &mut fatal);
            continue;
        }
        if !inc_counter(&mut inventory.section_count) {
            cap_inventory(&mut inventory, losses);
            return Ok(inventory);
        }
        // Skip optional DATA(...) section parameter list and trailing semicolon.
        skip_until_semicolon_soft(lexer, &mut fatal);

        loop {
            if !work.charge() {
                inventory.scan_capped = true;
                losses.push(IfcLossCode::DataScanCapped.note(format!(
                    "DATA section scan stopped after {} entities due to work cap",
                    inventory.total_entities
                )));
                return Ok(inventory);
            }
            let Some(tok) = next_token_soft(lexer, &mut fatal) else {
                if fatal.is_none() && !inc_counter(&mut inventory.syntax_errors) {
                    cap_inventory(&mut inventory, losses);
                    return Ok(inventory);
                }
                break;
            };
            match tok.kind {
                TokenKind::Name(name) if name.eq_ignore_ascii_case("ENDSEC") => {
                    skip_until_semicolon_soft(lexer, &mut fatal);
                    break;
                }
                TokenKind::Instance(id) => {
                    let is_unique = seen_ids.insert(id);
                    if !is_unique {
                        let start = tok.span.start;
                        inventory
                            .repeats
                            .push(lexer.statement_end(start).map_or_else(
                                |_| format!("#{id} (byte {start})"),
                                |end| format!("#{id} (bytes {start}..{end})"),
                            ));
                    }
                    let Some(eq_tok) = next_token_soft(lexer, &mut fatal) else {
                        if fatal.is_none() && !inc_counter(&mut inventory.syntax_errors) {
                            cap_inventory(&mut inventory, losses);
                            return Ok(inventory);
                        }
                        break;
                    };
                    if !matches!(eq_tok.kind, TokenKind::Equals) {
                        if !inc_counter(&mut inventory.syntax_errors) {
                            cap_inventory(&mut inventory, losses);
                            return Ok(inventory);
                        }
                        skip_until_semicolon_soft(lexer, &mut fatal);
                        continue;
                    }
                    let Some(type_tok) = next_token_soft(lexer, &mut fatal) else {
                        if fatal.is_none() && !inc_counter(&mut inventory.syntax_errors) {
                            cap_inventory(&mut inventory, losses);
                            return Ok(inventory);
                        }
                        break;
                    };
                    let TokenKind::Name(entity_name) = type_tok.kind else {
                        if !inc_counter(&mut inventory.syntax_errors) {
                            cap_inventory(&mut inventory, losses);
                            return Ok(inventory);
                        }
                        skip_until_semicolon_soft(lexer, &mut fatal);
                        continue;
                    };
                    let upper = entity_name.to_ascii_uppercase();
                    if !inc_counter(&mut inventory.total_entities) {
                        cap_inventory(&mut inventory, losses);
                        return Ok(inventory);
                    }
                    let entry = inventory.entity_counts.entry(upper.clone()).or_insert(0);
                    if !inc_counter(entry) {
                        cap_inventory(&mut inventory, losses);
                        return Ok(inventory);
                    }

                    if is_product_entity(&upper) && !inc_counter(&mut inventory.product_count) {
                        cap_inventory(&mut inventory, losses);
                        return Ok(inventory);
                    }
                    if is_geometry_entity(&upper) && !inc_counter(&mut inventory.geometry_count) {
                        cap_inventory(&mut inventory, losses);
                        return Ok(inventory);
                    }
                    if is_property_entity(&upper) && !inc_counter(&mut inventory.property_count) {
                        cap_inventory(&mut inventory, losses);
                        return Ok(inventory);
                    }

                    let need_args = graph.is_some() || needs_inventory_args(&upper);
                    if need_args {
                        let Some(args) = read_entity_args_soft(lexer, &mut fatal) else {
                            if let Some(err) = fatal {
                                return Err(err);
                            }
                            if !inc_counter(&mut inventory.syntax_errors) {
                                cap_inventory(&mut inventory, losses);
                                return Ok(inventory);
                            }
                            continue;
                        };
                        if !update_inventory_from_args(
                            &upper,
                            &args,
                            direct,
                            &mut inventory,
                            &mut scratch_losses,
                        ) {
                            cap_inventory(&mut inventory, losses);
                            return Ok(inventory);
                        }
                        if is_unique {
                            if let Some(target_graph) = graph.as_deref_mut() {
                                target_graph.insert(EntityRecord {
                                    id,
                                    type_name: upper,
                                    args,
                                });
                            }
                        }
                    } else {
                        if !update_inventory_counts(&upper, &mut inventory) {
                            cap_inventory(&mut inventory, losses);
                            return Ok(inventory);
                        }
                        skip_until_semicolon_soft(lexer, &mut fatal);
                    }
                }
                _ => {
                    if !inc_counter(&mut inventory.syntax_errors) {
                        cap_inventory(&mut inventory, losses);
                        return Ok(inventory);
                    }
                    skip_until_semicolon_soft(lexer, &mut fatal);
                }
            }
        }
    }

    if let Some(err) = fatal {
        return Err(err);
    }
    if inventory.syntax_errors > 0 {
        losses.push(IfcLossCode::SyntaxSkipped.note(format!(
            "skipped {} malformed DATA section statement(s)",
            inventory.syntax_errors
        )));
    }
    Ok(inventory)
}

fn needs_inventory_args(upper: &str) -> bool {
    matches!(
        upper,
        "IFCPROJECT"
            | "IFCSITE"
            | "IFCBUILDING"
            | "IFCBUILDINGSTOREY"
            | "IFCSIUNIT"
            | "IFCCONVERSIONBASEDUNIT"
            | "IFCAPPLICATION"
    )
}

fn update_inventory_counts(upper: &str, inventory: &mut DataInventory) -> bool {
    match upper {
        "IFCSPACE" => inc_counter(&mut inventory.space_count),
        "IFCFACILITY" | "IFCFACILITYPART" | "IFCBRIDGE" | "IFCROAD" | "IFCRAILWAY"
        | "IFCMARINEFACILITY" => inc_counter(&mut inventory.facility_count),
        _ => true,
    }
}

fn update_inventory_from_args(
    upper: &str,
    args: &[IfcValue],
    direct: DirectText,
    inventory: &mut DataInventory,
    scratch_losses: &mut Vec<LossNote>,
) -> bool {
    match upper {
        "IFCPROJECT" => {
            if inventory.projects.len() < MAX_COLLECTED_LABELS {
                inventory.projects.push(ProjectSummary {
                    global_id: arg_string(args.first(), direct, scratch_losses),
                    name: arg_string(args.get(2), direct, scratch_losses),
                    description: arg_string(args.get(3), direct, scratch_losses),
                });
            }
            true
        }
        "IFCSITE" => {
            if !inc_counter(&mut inventory.site_count) {
                return false;
            }
            capture_named_from_args(args, 2, direct, &mut inventory.site_names, scratch_losses);
            true
        }
        "IFCBUILDING" => {
            if !inc_counter(&mut inventory.building_count) {
                return false;
            }
            capture_named_from_args(
                args,
                2,
                direct,
                &mut inventory.building_names,
                scratch_losses,
            );
            true
        }
        "IFCBUILDINGSTOREY" => {
            if !inc_counter(&mut inventory.storey_count) {
                return false;
            }
            capture_named_from_args(args, 2, direct, &mut inventory.storey_names, scratch_losses);
            true
        }
        "IFCSIUNIT" => {
            if inventory.si_units.len() < MAX_COLLECTED_LABELS {
                if let Some(unit) = format_si_unit(args) {
                    inventory.si_units.push(unit);
                }
            }
            true
        }
        "IFCCONVERSIONBASEDUNIT" => {
            if inventory.conversion_units.len() < MAX_COLLECTED_LABELS {
                if let Some(name) = arg_string(args.get(2), direct, scratch_losses) {
                    if !inventory.conversion_units.contains(&name) {
                        inventory.conversion_units.push(name);
                    }
                }
            }
            true
        }
        "IFCAPPLICATION" => {
            if inventory.applications.len() < MAX_COLLECTED_LABELS {
                let version = arg_string(args.get(1), direct, scratch_losses);
                let full_name = arg_string(args.get(2), direct, scratch_losses);
                if version.is_some() || full_name.is_some() {
                    inventory
                        .applications
                        .push(ApplicationSummary { version, full_name });
                }
            }
            true
        }
        _ => update_inventory_counts(upper, inventory),
    }
}

fn capture_named_from_args(
    args: &[IfcValue],
    name_index: usize,
    direct: DirectText,
    out: &mut Vec<String>,
    scratch_losses: &mut Vec<LossNote>,
) {
    if out.len() < MAX_COLLECTED_LABELS {
        if let Some(name) = arg_string(args.get(name_index), direct, scratch_losses) {
            out.push(name);
        }
    }
}

fn format_si_unit(args: &[IfcValue]) -> Option<String> {
    let unit_type = arg_enum(args.get(1))?;
    let prefix = arg_enum(args.get(2));
    let name = arg_enum(args.get(3))?;
    match prefix {
        Some(prefix) => Some(format!("{unit_type}:{prefix}_{name}")),
        None => Some(format!("{unit_type}:{name}")),
    }
}

pub(crate) fn is_product_entity(upper: &str) -> bool {
    matches!(
        upper,
        "IFCWALL"
            | "IFCWALLSTANDARDCASE"
            | "IFCWALLELEMENTEDCASE"
            | "IFCSLAB"
            | "IFCSLABSTANDARDCASE"
            | "IFCSLABELEMENTEDCASE"
            | "IFCBEAM"
            | "IFCBEAMSTANDARDCASE"
            | "IFCCOLUMN"
            | "IFCCOLUMNSTANDARDCASE"
            | "IFCDOOR"
            | "IFCDOORSTANDARDCASE"
            | "IFCWINDOW"
            | "IFCWINDOWSTANDARDCASE"
            | "IFCROOF"
            | "IFCSTAIR"
            | "IFCSTAIRFLIGHT"
            | "IFCRAMP"
            | "IFCRAMPFLIGHT"
            | "IFCRAILING"
            | "IFCCURTAINWALL"
            | "IFCMEMBER"
            | "IFCMEMBERSTANDARDCASE"
            | "IFCPLATE"
            | "IFCPLATESTANDARDCASE"
            | "IFCCOVERING"
            | "IFCFOOTING"
            | "IFCPILE"
            | "IFCBUILDINGELEMENTPROXY"
            | "IFCOPENINGELEMENT"
            | "IFCFURNISHINGELEMENT"
            | "IFCFURNITURE"
            | "IFCPIPESEGMENT"
            | "IFCPIPEFITTING"
            | "IFCDUCTSEGMENT"
            | "IFCDUCTFITTING"
            | "IFCFLOWTERMINAL"
            | "IFCFLOWSEGMENT"
            | "IFCFLOWFITTING"
            | "IFCSANITARYTERMINAL"
            | "IFCDISTRIBUTIONELEMENT"
            | "IFCREINFORCINGBAR"
            | "IFCREINFORCINGMESH"
            | "IFCCHIMNEY"
            | "IFCSHADINGDEVICE"
            | "IFCGEOGRAPHICELEMENT"
    )
}

pub(crate) fn is_spatial_entity(upper: &str) -> bool {
    matches!(
        upper,
        "IFCPROJECT"
            | "IFCSITE"
            | "IFCBUILDING"
            | "IFCBUILDINGSTOREY"
            | "IFCSPACE"
            | "IFCFACILITY"
            | "IFCFACILITYPART"
            | "IFCBRIDGE"
            | "IFCROAD"
            | "IFCRAILWAY"
            | "IFCMARINEFACILITY"
    )
}

fn is_geometry_entity(upper: &str) -> bool {
    matches!(
        upper,
        "IFCSHAPEREPRESENTATION"
            | "IFCPRODUCTDEFINITIONSHAPE"
            | "IFCGEOMETRICREPRESENTATIONCONTEXT"
            | "IFCGEOMETRICREPRESENTATIONSUBCONTEXT"
            | "IFCEXTRUDEDAREASOLID"
            | "IFCEXTRUDEDAREASOLIDTAPERED"
            | "IFCREVOLVEDAREASOLID"
            | "IFCSWEPTDISKSOLID"
            | "IFCSWEPTAREASOLID"
            | "IFCFIXEDREFERENCESWEPTAREASOLID"
            | "IFCSURFACECURVESWEPTAREASOLID"
            | "IFCADVANCEDBREP"
            | "IFCADVANCEDBREPWITHVOIDS"
            | "IFCFACETEDBREP"
            | "IFCFACETEDBREPWITHVOIDS"
            | "IFCSHELLBASEDSURFACEMODEL"
            | "IFCFACEBASEDSURFACEMODEL"
            | "IFCTRIANGULATEDFACESET"
            | "IFCPOLYGONALFACESET"
            | "IFCBOOLEANRESULT"
            | "IFCBOOLEANCLIPPINGRESULT"
            | "IFCCSGSOLID"
            | "IFCMAPPEDITEM"
            | "IFCBOUNDINGBOX"
    )
}

fn is_property_entity(upper: &str) -> bool {
    matches!(
        upper,
        "IFCPROPERTYSET"
            | "IFCELEMENTQUANTITY"
            | "IFCRELDEFINESBYPROPERTIES"
            | "IFCRELDEFINESBYTYPE"
            | "IFCRELAGGREGATES"
            | "IFCRELCONTAINEDINSPATIALSTRUCTURE"
            | "IFCRELASSOCIATESMATERIAL"
            | "IFCRELVOIDSELEMENT"
            | "IFCRELFILLSELEMENT"
            | "IFCMATERIAL"
            | "IFCMATERIALLAYERSET"
            | "IFCMATERIALCONSTITUENTSET"
            | "IFCMATERIALPROFILE"
            | "IFCMATERIALPROFILESET"
            | "IFCMATERIALPROFILESETUSAGE"
            | "IFCSTYLEDITEM"
    )
}

fn arg_string(
    arg: Option<&IfcValue>,
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    arg.and_then(IfcValue::as_string_bytes)
        .and_then(|bytes| decode_non_empty_string(bytes, direct, losses))
}

fn arg_enum(arg: Option<&IfcValue>) -> Option<&str> {
    arg.and_then(IfcValue::as_enum)
}

pub(crate) fn decode_non_empty_string(
    bytes: &[u8],
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    let text = decode_ifc_string(bytes, direct, losses)?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

pub(crate) fn decode_ifc_string(
    bytes: &[u8],
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    if let Ok(decoded) = decode_p21_string(bytes, direct) {
        return Some(decoded);
    }
    let fallback = match direct {
        DirectText::Latin1 => DirectText::Utf8,
        DirectText::Utf8 => DirectText::Latin1,
    };
    match decode_p21_string(bytes, fallback) {
        Ok(decoded) => Some(decoded),
        Err(error) => {
            losses.push(
                IfcLossCode::HeaderNoncanonical
                    .note(format!("invalid Part 21 string escape: {error}")),
            );
            None
        }
    }
}

fn is_name(token: &Token, expected: &str) -> bool {
    matches!(&token.kind, TokenKind::Name(name) if name.eq_ignore_ascii_case(expected))
}

fn is_fatal(error: &CodecError) -> bool {
    matches!(
        error,
        CodecError::Io(_)
            | CodecError::ResourceLimit(ResourceLimit {
                scope: LimitScope::Session,
                ..
            })
    )
}

fn next_token_soft(lexer: &mut Lexer<'_, '_, '_>, fatal: &mut Option<CodecError>) -> Option<Token> {
    if fatal.is_some() {
        return None;
    }
    match lexer.next_token() {
        Ok(tok) => tok,
        Err(err) => {
            if let Some(resource) = err.into_resource_error() {
                if is_fatal(&resource) {
                    *fatal = Some(resource);
                }
            }
            None
        }
    }
}

fn skip_until_semicolon_soft(lexer: &mut Lexer<'_, '_, '_>, fatal: &mut Option<CodecError>) {
    while let Some(tok) = next_token_soft(lexer, fatal) {
        if matches!(tok.kind, TokenKind::Semicolon) {
            return;
        }
    }
}

fn read_statement_args(
    lexer: &mut Lexer<'_, '_, '_>,
    losses: &mut Vec<LossNote>,
    fatal: &mut Option<CodecError>,
) -> Result<Vec<IfcValue>, CodecError> {
    let Some(open) = next_token_soft(lexer, fatal) else {
        if let Some(err) = fatal.take() {
            return Err(err);
        }
        return Ok(Vec::new());
    };
    if !matches!(open.kind, TokenKind::LParen) {
        if !matches!(open.kind, TokenKind::Semicolon) {
            skip_until_semicolon_soft(lexer, fatal);
            if let Some(err) = fatal.take() {
                return Err(err);
            }
        }
        return Ok(Vec::new());
    }
    let mut terminated_by_semicolon = false;
    let args = read_arg_list(lexer, 0, losses, fatal, &mut terminated_by_semicolon)?;
    if !terminated_by_semicolon {
        skip_until_semicolon_soft(lexer, fatal);
        if let Some(err) = fatal.take() {
            return Err(err);
        }
    }
    Ok(args)
}

fn read_entity_args_soft(
    lexer: &mut Lexer<'_, '_, '_>,
    fatal: &mut Option<CodecError>,
) -> Option<Vec<IfcValue>> {
    let open = next_token_soft(lexer, fatal)?;
    if !matches!(open.kind, TokenKind::LParen) {
        if !matches!(open.kind, TokenKind::Semicolon) {
            skip_until_semicolon_soft(lexer, fatal);
        }
        return None;
    }
    let mut terminated_by_semicolon = false;
    let args = read_arg_list_soft(lexer, 0, fatal, &mut terminated_by_semicolon)?;
    if !terminated_by_semicolon {
        skip_until_semicolon_soft(lexer, fatal);
    }
    Some(args)
}

fn read_arg_list(
    lexer: &mut Lexer<'_, '_, '_>,
    depth: usize,
    losses: &mut Vec<LossNote>,
    fatal: &mut Option<CodecError>,
    terminated_by_semicolon: &mut bool,
) -> Result<Vec<IfcValue>, CodecError> {
    if depth >= MAX_HEADER_DEPTH {
        losses.push(
            IfcLossCode::HeaderNoncanonical
                .note("IFC header nesting exceeds limit; skipping rest of statement"),
        );
        skip_until_semicolon_soft(lexer, fatal);
        if let Some(err) = fatal.take() {
            return Err(err);
        }
        *terminated_by_semicolon = true;
        return Ok(Vec::new());
    }
    let mut items = Vec::new();
    while let Some(tok) = next_token_soft(lexer, fatal) {
        match tok.kind {
            TokenKind::RParen => return Ok(items),
            TokenKind::Comma => {}
            TokenKind::Omitted => items.push(IfcValue::Null),
            TokenKind::Derived => items.push(IfcValue::Derived),
            TokenKind::Instance(id) => items.push(IfcValue::Ref(id)),
            TokenKind::Integer(v) => items.push(IfcValue::Int(v)),
            TokenKind::Real(v) => items.push(IfcValue::Real(v.get())),
            TokenKind::String(bytes) => items.push(IfcValue::String(bytes)),
            TokenKind::Enumeration(name) => items.push(IfcValue::Enum(name)),
            TokenKind::LParen => {
                let Some(next_depth) = depth.checked_add(1) else {
                    losses.push(
                        IfcLossCode::HeaderNoncanonical
                            .note("IFC header nesting exceeds limit; skipping rest of statement"),
                    );
                    skip_until_semicolon_soft(lexer, fatal);
                    if let Some(err) = fatal.take() {
                        return Err(err);
                    }
                    *terminated_by_semicolon = true;
                    return Ok(items);
                };
                items.push(IfcValue::List(read_arg_list(
                    lexer,
                    next_depth,
                    losses,
                    fatal,
                    terminated_by_semicolon,
                )?));
                if *terminated_by_semicolon {
                    return Ok(items);
                }
            }
            TokenKind::Semicolon => {
                *terminated_by_semicolon = true;
                return Ok(items);
            }
            _ => items.push(IfcValue::Other),
        }
    }
    if let Some(err) = fatal.take() {
        return Err(err);
    }
    Ok(items)
}

fn read_arg_list_soft(
    lexer: &mut Lexer<'_, '_, '_>,
    depth: usize,
    fatal: &mut Option<CodecError>,
    terminated_by_semicolon: &mut bool,
) -> Option<Vec<IfcValue>> {
    if depth >= MAX_ARG_DEPTH {
        skip_until_semicolon_soft(lexer, fatal);
        *terminated_by_semicolon = true;
        return None;
    }
    let mut items = Vec::new();
    let mut pending_typed: Option<String> = None;
    while let Some(tok) = next_token_soft(lexer, fatal) {
        match tok.kind {
            TokenKind::RParen => {
                if let Some(name) = pending_typed.take() {
                    items.push(IfcValue::Enum(name));
                }
                return Some(items);
            }
            TokenKind::Comma => {
                if let Some(name) = pending_typed.take() {
                    items.push(IfcValue::Enum(name));
                }
            }
            TokenKind::Omitted => {
                pending_typed = None;
                items.push(IfcValue::Null);
            }
            TokenKind::Derived => {
                pending_typed = None;
                items.push(IfcValue::Derived);
            }
            TokenKind::Instance(id) => {
                pending_typed = None;
                items.push(IfcValue::Ref(id));
            }
            TokenKind::Integer(v) => {
                pending_typed = None;
                items.push(IfcValue::Int(v));
            }
            TokenKind::Real(v) => {
                pending_typed = None;
                items.push(IfcValue::Real(v.get()));
            }
            TokenKind::String(bytes) => {
                pending_typed = None;
                items.push(IfcValue::String(bytes));
            }
            TokenKind::Enumeration(name) => {
                pending_typed = None;
                items.push(IfcValue::Enum(name));
            }
            TokenKind::Name(name) => {
                pending_typed = Some(name.to_ascii_uppercase());
            }
            TokenKind::LParen => {
                let next_depth = depth.checked_add(1)?;
                let mut sub =
                    read_arg_list_soft(lexer, next_depth, fatal, terminated_by_semicolon)?;
                if let Some(name) = pending_typed.take() {
                    let inner = if sub.len() == 1 {
                        sub.pop().unwrap_or(IfcValue::Null)
                    } else {
                        IfcValue::List(sub)
                    };
                    items.push(IfcValue::Typed {
                        name,
                        value: Box::new(inner),
                    });
                } else {
                    items.push(IfcValue::List(sub));
                }
                if *terminated_by_semicolon {
                    return None;
                }
            }
            TokenKind::Semicolon => {
                *terminated_by_semicolon = true;
                return None;
            }
            _ => {
                pending_typed = None;
                items.push(IfcValue::Other);
            }
        }
    }
    None
}
