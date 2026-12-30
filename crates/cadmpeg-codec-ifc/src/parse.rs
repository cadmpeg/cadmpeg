// SPDX-License-Identifier: Apache-2.0
//! Bounded ISO 10303-21 Part 21 header and entity inventory parser for IFC.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, WorkBudget};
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
    fn direct_text(&self) -> DirectText {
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
    pub(crate) duplicate_entity_ids: usize,
    pub(crate) syntax_errors: usize,
    pub(crate) scan_capped: bool,
}

/// Parsed IFC exchange metadata and optional `DATA;` inventory.
#[derive(Debug, Default)]
pub(crate) struct ParsedIfc {
    pub(crate) header: HeaderMetadata,
    pub(crate) inventory: DataInventory,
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

/// Parses the `HEADER;` section and scans `DATA;` sections under `work`.
pub(crate) fn parse_exchange(
    bytes: &[u8],
    ctx: &DecodeContext<'_>,
    work: &WorkBudget,
) -> Result<ParsedIfc, CodecError> {
    let mut lexer = Lexer::new(bytes, ctx);
    lexer.set_literal_admission(LiteralAdmission::Metadata);
    let header = parse_header_with_lexer(&mut lexer)?;
    let mut losses = header.losses.clone();
    let direct = header.direct_text();
    let inventory = scan_data_sections(&mut lexer, direct, work, &mut losses);
    Ok(ParsedIfc {
        header,
        inventory,
        losses,
    })
}

fn parse_header_with_lexer(lexer: &mut Lexer<'_, '_, '_>) -> Result<HeaderMetadata, CodecError> {
    let mut header = HeaderMetadata::default();
    let Some(first) = next_token_or_err(lexer)? else {
        return Err(CodecError::WrongFormat("empty IFC stream".into()));
    };
    if !is_name(&first, "ISO-10303-21") {
        return Err(CodecError::WrongFormat(
            "expected ISO-10303-21 opening keyword".into(),
        ));
    }
    expect_semicolon(lexer)?;

    match next_token_or_err(lexer)? {
        Some(tok) if is_name(&tok, "HEADER") => {
            expect_semicolon(lexer)?;
        }
        _ => {
            header
                .losses
                .push(IfcLossCode::HeaderNoncanonical.note("missing HEADER section"));
            return Ok(header);
        }
    }

    loop {
        let Some(tok) = next_token_or_err(lexer)? else {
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
            skip_until_semicolon(lexer)?;
            continue;
        };
        if keyword.eq_ignore_ascii_case("ENDSEC") {
            if expect_semicolon(lexer).is_err() {
                header
                    .losses
                    .push(IfcLossCode::HeaderNoncanonical.note("missing semicolon after ENDSEC"));
            }
            break;
        }
        let args = read_statement_args(lexer)?;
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

fn parse_file_description(args: &[Arg], header: &mut HeaderMetadata) {
    // Parse implementation_level first so FILE_DESCRIPTION strings pick the right text mode.
    if let Some(Arg::String(bytes)) = args.get(1) {
        if let Some(level) = decode_ifc_string(bytes, DirectText::Latin1, &mut header.losses) {
            header.implementation_level = Some(level);
        }
    }
    let direct = header.direct_text();
    if let Some(Arg::List(items)) = args.first() {
        for item in items {
            if let Arg::String(bytes) = item {
                if let Some(text) = decode_ifc_string(bytes, direct, &mut header.losses) {
                    header.descriptions.push(text);
                }
            }
        }
    }
}

fn parse_file_name(args: &[Arg], header: &mut HeaderMetadata) {
    let direct = header.direct_text();
    if let Some(Arg::String(bytes)) = args.first() {
        header.file_name = decode_non_empty_string(bytes, direct, &mut header.losses);
    }
    if let Some(Arg::String(bytes)) = args.get(1) {
        header.time_stamp = decode_non_empty_string(bytes, direct, &mut header.losses);
    }
    if let Some(Arg::List(items)) = args.get(2) {
        for item in items {
            if let Arg::String(bytes) = item {
                if let Some(text) = decode_non_empty_string(bytes, direct, &mut header.losses) {
                    header.authors.push(text);
                }
            }
        }
    }
    if let Some(Arg::List(items)) = args.get(3) {
        for item in items {
            if let Arg::String(bytes) = item {
                if let Some(text) = decode_non_empty_string(bytes, direct, &mut header.losses) {
                    header.organizations.push(text);
                }
            }
        }
    }
    if let Some(Arg::String(bytes)) = args.get(4) {
        header.preprocessor_version = decode_non_empty_string(bytes, direct, &mut header.losses);
    }
    if let Some(Arg::String(bytes)) = args.get(5) {
        header.originating_system = decode_non_empty_string(bytes, direct, &mut header.losses);
    }
    if let Some(Arg::String(bytes)) = args.get(6) {
        header.authorization = decode_non_empty_string(bytes, direct, &mut header.losses);
    }
}

fn parse_file_schema(args: &[Arg], header: &mut HeaderMetadata) {
    let direct = header.direct_text();
    if let Some(Arg::List(items)) = args.first() {
        for item in items {
            if let Arg::String(bytes) = item {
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
) -> DataInventory {
    let mut inventory = DataInventory::default();
    let mut seen_ids: BTreeSet<u64> = BTreeSet::new();
    let mut scratch_losses = Vec::new();

    while let Some(tok) = next_token_soft(lexer) {
        let TokenKind::Name(section_name) = tok.kind else {
            continue;
        };
        if section_name.eq_ignore_ascii_case("END-ISO-10303-21") {
            break;
        }
        if !section_name.eq_ignore_ascii_case("DATA") {
            skip_until_semicolon_soft(lexer);
            continue;
        }
        if !inc_counter(&mut inventory.section_count) {
            cap_inventory(&mut inventory, losses);
            return inventory;
        }
        // Skip optional DATA(...) section parameter list and trailing semicolon.
        skip_until_semicolon_soft(lexer);

        loop {
            if !work.charge() {
                inventory.scan_capped = true;
                losses.push(IfcLossCode::DataScanCapped.note(format!(
                    "DATA section scan stopped after {} entities due to work cap",
                    inventory.total_entities
                )));
                return inventory;
            }
            let Some(tok) = next_token_soft(lexer) else {
                if !inc_counter(&mut inventory.syntax_errors) {
                    cap_inventory(&mut inventory, losses);
                    return inventory;
                }
                break;
            };
            match tok.kind {
                TokenKind::Name(name) if name.eq_ignore_ascii_case("ENDSEC") => {
                    skip_until_semicolon_soft(lexer);
                    break;
                }
                TokenKind::Instance(id) => {
                    if !seen_ids.insert(id) && !inc_counter(&mut inventory.duplicate_entity_ids) {
                        cap_inventory(&mut inventory, losses);
                        return inventory;
                    }
                    let Some(eq_tok) = next_token_soft(lexer) else {
                        if !inc_counter(&mut inventory.syntax_errors) {
                            cap_inventory(&mut inventory, losses);
                            return inventory;
                        }
                        break;
                    };
                    if !matches!(eq_tok.kind, TokenKind::Equals) {
                        if !inc_counter(&mut inventory.syntax_errors) {
                            cap_inventory(&mut inventory, losses);
                            return inventory;
                        }
                        skip_until_semicolon_soft(lexer);
                        continue;
                    }
                    let Some(type_tok) = next_token_soft(lexer) else {
                        if !inc_counter(&mut inventory.syntax_errors) {
                            cap_inventory(&mut inventory, losses);
                            return inventory;
                        }
                        break;
                    };
                    let TokenKind::Name(entity_name) = type_tok.kind else {
                        if !inc_counter(&mut inventory.syntax_errors) {
                            cap_inventory(&mut inventory, losses);
                            return inventory;
                        }
                        skip_until_semicolon_soft(lexer);
                        continue;
                    };
                    let upper = entity_name.to_ascii_uppercase();
                    if !inc_counter(&mut inventory.total_entities) {
                        cap_inventory(&mut inventory, losses);
                        return inventory;
                    }
                    let entry = inventory.entity_counts.entry(upper.clone()).or_insert(0);
                    if !inc_counter(entry) {
                        cap_inventory(&mut inventory, losses);
                        return inventory;
                    }

                    if is_product_entity(&upper) && !inc_counter(&mut inventory.product_count) {
                        cap_inventory(&mut inventory, losses);
                        return inventory;
                    }
                    if is_geometry_entity(&upper) && !inc_counter(&mut inventory.geometry_count) {
                        cap_inventory(&mut inventory, losses);
                        return inventory;
                    }
                    if is_property_entity(&upper) && !inc_counter(&mut inventory.property_count) {
                        cap_inventory(&mut inventory, losses);
                        return inventory;
                    }

                    match upper.as_str() {
                        "IFCPROJECT" => {
                            if let Some(args) = read_entity_args_soft(lexer) {
                                if inventory.projects.len() < MAX_COLLECTED_LABELS {
                                    inventory.projects.push(ProjectSummary {
                                        global_id: arg_string(
                                            args.first(),
                                            direct,
                                            &mut scratch_losses,
                                        ),
                                        name: arg_string(args.get(2), direct, &mut scratch_losses),
                                        description: arg_string(
                                            args.get(3),
                                            direct,
                                            &mut scratch_losses,
                                        ),
                                    });
                                }
                            } else if !inc_counter(&mut inventory.syntax_errors) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                        }
                        "IFCSITE" => {
                            if !inc_counter(&mut inventory.site_count) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                            if !capture_named_entity(
                                lexer,
                                2,
                                direct,
                                &mut inventory.site_names,
                                &mut inventory.syntax_errors,
                                &mut scratch_losses,
                            ) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                        }
                        "IFCBUILDING" => {
                            if !inc_counter(&mut inventory.building_count) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                            if !capture_named_entity(
                                lexer,
                                2,
                                direct,
                                &mut inventory.building_names,
                                &mut inventory.syntax_errors,
                                &mut scratch_losses,
                            ) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                        }
                        "IFCBUILDINGSTOREY" => {
                            if !inc_counter(&mut inventory.storey_count) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                            if !capture_named_entity(
                                lexer,
                                2,
                                direct,
                                &mut inventory.storey_names,
                                &mut inventory.syntax_errors,
                                &mut scratch_losses,
                            ) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                        }
                        "IFCSPACE" => {
                            if !inc_counter(&mut inventory.space_count) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                            skip_until_semicolon_soft(lexer);
                        }
                        "IFCFACILITY" | "IFCFACILITYPART" | "IFCBRIDGE" | "IFCROAD"
                        | "IFCRAILWAY" | "IFCMARINEFACILITY" => {
                            if !inc_counter(&mut inventory.facility_count) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                            skip_until_semicolon_soft(lexer);
                        }
                        "IFCSIUNIT" => {
                            if let Some(args) = read_entity_args_soft(lexer) {
                                if inventory.si_units.len() < MAX_COLLECTED_LABELS {
                                    if let Some(unit) = format_si_unit(&args) {
                                        inventory.si_units.push(unit);
                                    }
                                }
                            } else if !inc_counter(&mut inventory.syntax_errors) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                        }
                        "IFCCONVERSIONBASEDUNIT" => {
                            if let Some(args) = read_entity_args_soft(lexer) {
                                if inventory.conversion_units.len() < MAX_COLLECTED_LABELS {
                                    if let Some(name) =
                                        arg_string(args.get(2), direct, &mut scratch_losses)
                                    {
                                        if !inventory.conversion_units.contains(&name) {
                                            inventory.conversion_units.push(name);
                                        }
                                    }
                                }
                            } else if !inc_counter(&mut inventory.syntax_errors) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                        }
                        "IFCAPPLICATION" => {
                            if let Some(args) = read_entity_args_soft(lexer) {
                                if inventory.applications.len() < MAX_COLLECTED_LABELS {
                                    let version =
                                        arg_string(args.get(1), direct, &mut scratch_losses);
                                    let full_name =
                                        arg_string(args.get(2), direct, &mut scratch_losses);
                                    if version.is_some() || full_name.is_some() {
                                        inventory
                                            .applications
                                            .push(ApplicationSummary { version, full_name });
                                    }
                                }
                            } else if !inc_counter(&mut inventory.syntax_errors) {
                                cap_inventory(&mut inventory, losses);
                                return inventory;
                            }
                        }
                        _ => {
                            skip_until_semicolon_soft(lexer);
                        }
                    }
                }
                _ => {
                    if !inc_counter(&mut inventory.syntax_errors) {
                        cap_inventory(&mut inventory, losses);
                        return inventory;
                    }
                    skip_until_semicolon_soft(lexer);
                }
            }
        }
    }

    if inventory.syntax_errors > 0 {
        losses.push(IfcLossCode::SyntaxSkipped.note(format!(
            "skipped {} malformed DATA section statement(s)",
            inventory.syntax_errors
        )));
    }
    inventory
}

fn capture_named_entity(
    lexer: &mut Lexer<'_, '_, '_>,
    name_index: usize,
    direct: DirectText,
    out: &mut Vec<String>,
    syntax_errors: &mut usize,
    scratch_losses: &mut Vec<LossNote>,
) -> bool {
    if let Some(args) = read_entity_args_soft(lexer) {
        if out.len() < MAX_COLLECTED_LABELS {
            if let Some(name) = arg_string(args.get(name_index), direct, scratch_losses) {
                out.push(name);
            }
        }
        true
    } else {
        inc_counter(syntax_errors)
    }
}

fn format_si_unit(args: &[Arg]) -> Option<String> {
    let unit_type = arg_enum(args.get(1))?;
    let prefix = arg_enum(args.get(2));
    let name = arg_enum(args.get(3))?;
    match prefix {
        Some(prefix) => Some(format!("{unit_type}:{prefix}_{name}")),
        None => Some(format!("{unit_type}:{name}")),
    }
}

fn is_product_entity(upper: &str) -> bool {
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
            | "IFCSTYLEDITEM"
    )
}

#[derive(Debug, Clone)]
enum Arg {
    String(Vec<u8>),
    Enum(String),
    List(Vec<Arg>),
    Other,
}

fn arg_string(arg: Option<&Arg>, direct: DirectText, losses: &mut Vec<LossNote>) -> Option<String> {
    match arg {
        Some(Arg::String(bytes)) => decode_non_empty_string(bytes, direct, losses),
        _ => None,
    }
}

fn arg_enum(arg: Option<&Arg>) -> Option<&str> {
    match arg {
        Some(Arg::Enum(name)) => Some(name.as_str()),
        _ => None,
    }
}

fn decode_non_empty_string(
    bytes: &[u8],
    direct: DirectText,
    losses: &mut Vec<LossNote>,
) -> Option<String> {
    let text = decode_ifc_string(bytes, direct, losses)?;
    let trimmed = text.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn decode_ifc_string(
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

fn next_token_or_err(lexer: &mut Lexer<'_, '_, '_>) -> Result<Option<Token>, CodecError> {
    lexer
        .next_token()
        .map_err(cadmpeg_ir::part21::lex::LexError::into_codec_error)
}

fn next_token_soft(lexer: &mut Lexer<'_, '_, '_>) -> Option<Token> {
    lexer.next_token().ok().flatten()
}

fn expect_semicolon(lexer: &mut Lexer<'_, '_, '_>) -> Result<(), CodecError> {
    match next_token_or_err(lexer)? {
        Some(tok) if matches!(tok.kind, TokenKind::Semicolon) => Ok(()),
        _ => Err(CodecError::malformed("expected semicolon in IFC header")),
    }
}

fn skip_until_semicolon(lexer: &mut Lexer<'_, '_, '_>) -> Result<(), CodecError> {
    while let Some(tok) = next_token_or_err(lexer)? {
        if matches!(tok.kind, TokenKind::Semicolon) {
            return Ok(());
        }
    }
    Ok(())
}

fn skip_until_semicolon_soft(lexer: &mut Lexer<'_, '_, '_>) {
    while let Some(tok) = next_token_soft(lexer) {
        if matches!(tok.kind, TokenKind::Semicolon) {
            return;
        }
    }
}

fn read_statement_args(lexer: &mut Lexer<'_, '_, '_>) -> Result<Vec<Arg>, CodecError> {
    let Some(open) = next_token_or_err(lexer)? else {
        return Ok(Vec::new());
    };
    if !matches!(open.kind, TokenKind::LParen) {
        if !matches!(open.kind, TokenKind::Semicolon) {
            skip_until_semicolon(lexer)?;
        }
        return Ok(Vec::new());
    }
    let args = read_arg_list(lexer, 0)?;
    skip_until_semicolon(lexer)?;
    Ok(args)
}

fn read_entity_args_soft(lexer: &mut Lexer<'_, '_, '_>) -> Option<Vec<Arg>> {
    let open = next_token_soft(lexer)?;
    if !matches!(open.kind, TokenKind::LParen) {
        skip_until_semicolon_soft(lexer);
        return None;
    }
    let args = read_arg_list_soft(lexer, 0)?;
    skip_until_semicolon_soft(lexer);
    Some(args)
}

fn read_arg_list(lexer: &mut Lexer<'_, '_, '_>, depth: usize) -> Result<Vec<Arg>, CodecError> {
    if depth >= 16 {
        return Err(CodecError::malformed("IFC header nesting exceeds limit"));
    }
    let mut items = Vec::new();
    while let Some(tok) = next_token_or_err(lexer)? {
        match tok.kind {
            TokenKind::RParen => return Ok(items),
            TokenKind::Comma => {}
            TokenKind::String(bytes) => items.push(Arg::String(bytes)),
            TokenKind::Enumeration(name) => items.push(Arg::Enum(name)),
            TokenKind::LParen => {
                let next_depth = depth
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("IFC header nesting exceeds limit"))?;
                items.push(Arg::List(read_arg_list(lexer, next_depth)?));
            }
            TokenKind::Semicolon => return Ok(items),
            _ => items.push(Arg::Other),
        }
    }
    Ok(items)
}

fn read_arg_list_soft(lexer: &mut Lexer<'_, '_, '_>, depth: usize) -> Option<Vec<Arg>> {
    if depth >= 16 {
        skip_until_semicolon_soft(lexer);
        return None;
    }
    let mut items = Vec::new();
    while let Some(tok) = next_token_soft(lexer) {
        match tok.kind {
            TokenKind::RParen => return Some(items),
            TokenKind::Comma => {}
            TokenKind::String(bytes) => items.push(Arg::String(bytes)),
            TokenKind::Enumeration(name) => items.push(Arg::Enum(name)),
            TokenKind::LParen => {
                items.push(Arg::List(read_arg_list_soft(lexer, depth.checked_add(1)?)?));
            }
            TokenKind::Semicolon => return Some(items),
            _ => items.push(Arg::Other),
        }
    }
    None
}
