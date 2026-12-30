// SPDX-License-Identifier: Apache-2.0
//! Opt-in ISO 10303-28 (Part 28 XML, edition 2) profile adapter for AP242.
//!
//! Default un-opted [`crate::StepCodec::decode`] and
//! [`crate::StepCodec::inspect`] continue to classify and refuse
//! `step:part28-xml` inputs. Callers that hold an explicit AP242 edition,
//! EXPRESS schema, mapping configuration, generated XML schema identifier, and
//! namespace binding may invoke [`decode_part28_xml`] or [`write_part28_xml`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use cadmpeg_ir::document::CadIr;
use roxmltree::{Document, Node, ParsingOptions};

use crate::dialect::registry_ids::STEP_PART28_XML;
use crate::dialect::StepSchema;
use crate::encodings::{is_ap242_bo_model_xml, is_ap242_domain_model_xml};
use crate::express_population::{
    ap242_schema_oid, validate_reference_depth, Population, PopulationHeader, PopulationPartial,
    PopulationRecord, PopulationValue, AP242_EXPRESS_SCHEMA,
};
use crate::options::StepWriteOptions;

/// Published ISO 10303-28 edition 2 common XML Schema namespace.
pub(crate) const PART28_ED2_COMMON_NS: &str =
    "urn:iso:std:iso:10303:-28:ed-2:tech:XMLschema:common";

/// Canonical mapping edition label for ISO 10303-28 edition 2.
pub(crate) const PART28_ED2_EDITION: &str = "ISO-10303-28:ed-2";

/// Default Part 28 XML mapping configuration identifier for this profile.
pub(crate) const PART28_DEFAULT_CONFIG: &str = "default";

/// Explicit profile binding required to admit an ISO 10303-28 XML document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part28XmlProfile {
    /// Stable profile identifier recorded in decoded source provenance.
    pub profile_id: String,
    /// Bound AP242 application protocol edition (`Ap242Edition1..=3`).
    pub ap_edition: StepSchema,
    /// Governing EXPRESS schema name (e.g. `AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF`).
    pub express_schema: String,
    /// Governing EXPRESS schema OID arcs (e.g. `"1 0 10303 442 4 1 4"`).
    pub schema_oid: String,
    /// Bound ISO 10303-28 mapping edition label.
    pub part28_edition: String,
    /// Bound Part 28 XML mapping configuration identifier.
    pub configuration: String,
    /// Bound generated XML Schema identifier.
    pub xml_schema_id: String,
    /// Expected Part 28 common XML namespace URI.
    pub common_namespace: String,
    /// Expected AP242 schema target XML namespace URI.
    pub schema_namespace: String,
}

impl Part28XmlProfile {
    /// Default AP242 Edition 3 profile bound to ISO 10303-28 edition 2.
    #[must_use]
    pub fn ap242_ed3() -> Self {
        Self::build_ap242(StepSchema::Ap242Edition3, "ed3", "1 0 10303 442 4 1 4")
    }

    /// Constructs a Part 28 XML profile for an AP242 edition (`Ap242Edition1`,
    /// `Ap242Edition2`, or `Ap242Edition3`).
    ///
    /// # Errors
    ///
    /// Returns [`Part28XmlError::UnsupportedProfile`] for non-AP242 schemas.
    pub fn for_ap242_edition(schema: StepSchema) -> Result<Self, Part28XmlError> {
        let oid = ap242_schema_oid(schema).ok_or_else(|| Part28XmlError::UnsupportedProfile {
            detail: format!("Part 28 XML profile only supports AP242 editions, got {schema:?}"),
        })?;
        let tag = match schema {
            StepSchema::Ap242Edition1 => "ed1",
            StepSchema::Ap242Edition2 => "ed2",
            StepSchema::Ap242Edition3 => "ed3",
            StepSchema::Ap203Edition1 | StepSchema::Ap203Edition2 | StepSchema::Ap214 => {
                return Err(Part28XmlError::UnsupportedProfile {
                    detail: format!(
                        "Part 28 XML profile only supports AP242 editions, got {schema:?}"
                    ),
                });
            }
        };
        Ok(Self::build_ap242(schema, tag, oid))
    }

    fn build_ap242(ap_edition: StepSchema, tag: &str, oid: &str) -> Self {
        let dotted_oid = oid.replace(' ', ".");
        Self {
            profile_id: format!("ap242-{tag}-part28-ed2-default"),
            ap_edition,
            express_schema: AP242_EXPRESS_SCHEMA.to_owned(),
            schema_oid: oid.to_owned(),
            part28_edition: PART28_ED2_EDITION.to_owned(),
            configuration: PART28_DEFAULT_CONFIG.to_owned(),
            xml_schema_id: format!("urn:iso:std:iso:10303:-28:ed-2:tech:XMLschema:ap242:{tag}"),
            common_namespace: PART28_ED2_COMMON_NS.to_owned(),
            schema_namespace: format!("urn:oid:{dotted_oid}"),
        }
    }

    fn full_schema_identifier(&self) -> String {
        format!("{} {{ {} }}", self.express_schema, self.schema_oid)
    }
}

/// Resource and expansion limits enforced by [`decode_part28_xml`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part28XmlLimits {
    /// Maximum accepted input byte length.
    pub max_bytes: usize,
    /// Maximum accepted entity instance count.
    pub max_entities: usize,
    /// Maximum accepted length of any ordered aggregate / `<list>`.
    pub max_aggregate_len: usize,
    /// Maximum accepted XML element nesting depth.
    pub max_nesting_depth: usize,
    /// Maximum accepted XML node count passed to the parser.
    pub max_xml_nodes: u32,
    /// Maximum accepted acyclic entity-reference chain depth.
    pub max_ref_depth: usize,
}

impl Default for Part28XmlLimits {
    fn default() -> Self {
        Self {
            max_bytes: 16 * 1024 * 1024,
            max_entities: 100_000,
            max_aggregate_len: 10_000,
            max_nesting_depth: 64,
            max_xml_nodes: 500_000,
            max_ref_depth: 64,
        }
    }
}

/// Typed structured error returned by the opt-in Part 28 XML adapter.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Part28XmlError {
    /// Input exceeds [`Part28XmlLimits::max_bytes`].
    #[error("Part 28 XML input size {actual} exceeds limit {limit}")]
    ByteLimitExceeded {
        /// Actual byte length.
        actual: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Population exceeds [`Part28XmlLimits::max_entities`].
    #[error("Part 28 XML entity count {actual} exceeds limit {limit}")]
    EntityLimitExceeded {
        /// Actual entity count.
        actual: usize,
        /// Configured limit.
        limit: usize,
    },
    /// An aggregate exceeds [`Part28XmlLimits::max_aggregate_len`].
    #[error("Part 28 XML entity {entity_id:?} aggregate length {actual} exceeds limit {limit}")]
    AggregateLimitExceeded {
        /// Owning entity identifier.
        entity_id: String,
        /// Actual aggregate length.
        actual: usize,
        /// Configured limit.
        limit: usize,
    },
    /// XML element nesting exceeds [`Part28XmlLimits::max_nesting_depth`].
    #[error("Part 28 XML nesting depth {actual} exceeds limit {limit}")]
    NestingDepthExceeded {
        /// Actual nesting depth.
        actual: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Acyclic entity reference chain exceeds [`Part28XmlLimits::max_ref_depth`].
    #[error(
        "Part 28 XML reference chain at entity #{entity_id} depth {actual} exceeds limit {limit}"
    )]
    ReferenceDepthExceeded {
        /// Entity identifier where the limit was reached.
        entity_id: u64,
        /// Actual chain depth.
        actual: usize,
        /// Configured limit.
        limit: usize,
    },
    /// DTD declarations or XML entity expansion constructs are forbidden.
    #[error("Part 28 XML forbids DTD declarations and XML entity expansion")]
    DtdOrEntityExpansionForbidden,
    /// Input is not valid UTF-8.
    #[error("Part 28 XML is not valid UTF-8: {detail}")]
    InvalidUtf8 {
        /// UTF-8 decoding error detail.
        detail: String,
    },
    /// XML document is malformed or violates parser node limits.
    #[error("Part 28 XML parse error: {detail}")]
    MalformedXml {
        /// Parser diagnostic detail.
        detail: String,
    },
    /// Document is an AP242 BO-Model or Domain Model XML document (`stpx`).
    #[error("document is {detected}, not an ISO 10303-28 Part 28 XML exchange")]
    AlternateXmlModel {
        /// Detected alternate XML encoding label.
        detected: String,
    },
    /// Root element is not `<iso_10303_28>`.
    #[error("unsupported Part 28 XML root element {actual:?}; expected \"iso_10303_28\"")]
    UnsupportedRootElement {
        /// Observed root element local name.
        actual: String,
    },
    /// Common Part 28 XML namespace does not match the bound profile.
    #[error("Part 28 XML common namespace mismatch: expected {expected:?}, got {actual:?}")]
    CommonNamespaceMismatch {
        /// Expected namespace URI.
        expected: String,
        /// Observed namespace URI.
        actual: Option<String>,
    },
    /// Bound AP242 schema XML namespace does not match the bound profile.
    #[error("Part 28 XML schema namespace mismatch: expected {expected:?}, got {actual:?}")]
    SchemaNamespaceMismatch {
        /// Expected namespace URI.
        expected: String,
        /// Observed namespace URI.
        actual: Option<String>,
    },
    /// Declared EXPRESS schema or schema OID does not match the bound profile.
    #[error("Part 28 XML schema mismatch: expected {expected:?}, got {actual:?}")]
    SchemaMismatch {
        /// Expected schema name or OID.
        expected: String,
        /// Observed schema name or OID.
        actual: Option<String>,
    },
    /// Declared mapping configuration does not match the bound profile.
    #[error("Part 28 XML configuration mismatch: expected {expected:?}, got {actual:?}")]
    ConfigurationMismatch {
        /// Expected configuration identifier.
        expected: String,
        /// Observed configuration identifier.
        actual: Option<String>,
    },
    /// Declared ISO 10303-28 mapping edition does not match the bound profile.
    #[error("Part 28 XML edition mismatch: expected {expected:?}, got {actual:?}")]
    EditionMismatch {
        /// Expected edition label.
        expected: String,
        /// Observed edition label.
        actual: Option<String>,
    },
    /// Declared generated XML Schema identifier does not match the bound profile.
    #[error("Part 28 XML schema identifier mismatch: expected {expected:?}, got {actual:?}")]
    XmlSchemaMismatch {
        /// Expected XML Schema identifier.
        expected: String,
        /// Observed XML Schema identifier.
        actual: Option<String>,
    },
    /// Two entity elements share the same `id` attribute.
    #[error("Part 28 XML contains duplicate entity id {id:?}")]
    DuplicateId {
        /// Duplicated XML identifier.
        id: String,
    },
    /// An entity reference (`ref` or `href`) targets an undeclared `id`.
    #[error("Part 28 XML entity {from_id:?} references unresolved id {target:?}")]
    UnresolvedReference {
        /// Source entity identifier.
        from_id: String,
        /// Missing reference target identifier.
        target: String,
    },
    /// An attribute or literal value is invalid for its declared XML tag.
    #[error("Part 28 XML invalid value on entity {entity_id:?} field {field:?}: {detail}")]
    InvalidValue {
        /// Owning entity identifier.
        entity_id: String,
        /// Field or XML tag name.
        field: String,
        /// Validation failure detail.
        detail: String,
    },
    /// Requested profile binding is unsupported.
    #[error("unsupported Part 28 XML profile: {detail}")]
    UnsupportedProfile {
        /// Reason the profile was rejected.
        detail: String,
    },
    /// Underlying codec error while bridging with the Part 21 pipeline.
    #[error("Part 28 XML codec error: {message}")]
    Codec {
        /// Codec error message.
        message: String,
    },
}

/// Validates and decodes an ISO 10303-28 XML document under an explicit
/// [`Part28XmlProfile`] binding and [`Part28XmlLimits`].
///
/// # Errors
///
/// Returns a typed [`Part28XmlError`] when resource limits, DTD rules,
/// profile bindings, uniqueness constraints, reference integrity, or value
/// encoding checks fail.
pub fn decode_part28_xml(
    bytes: &[u8],
    profile: &Part28XmlProfile,
    limits: &Part28XmlLimits,
) -> Result<CadIr, Part28XmlError> {
    if bytes.len() > limits.max_bytes {
        return Err(Part28XmlError::ByteLimitExceeded {
            actual: bytes.len(),
            limit: limits.max_bytes,
        });
    }
    if contains_dtd_or_entity_decl(bytes) {
        return Err(Part28XmlError::DtdOrEntityExpansionForbidden);
    }
    if is_ap242_bo_model_xml(bytes) {
        return Err(Part28XmlError::AlternateXmlModel {
            detected: "AP242 BO-Model XML (ISO/TS 10303-3001)".to_owned(),
        });
    }
    if is_ap242_domain_model_xml(bytes) {
        return Err(Part28XmlError::AlternateXmlModel {
            detected: "AP242 Domain Model XML (ISO/TS 10303-4442)".to_owned(),
        });
    }

    let text = std::str::from_utf8(bytes).map_err(|e| Part28XmlError::InvalidUtf8 {
        detail: e.to_string(),
    })?;
    let options = ParsingOptions {
        allow_dtd: false,
        nodes_limit: limits.max_xml_nodes.max(1),
        entity_resolver: None,
    };
    let doc = Document::parse_with_options(text, options).map_err(|e| {
        let msg = e.to_string();
        if msg.contains("DTD") || msg.contains("entity") {
            Part28XmlError::DtdOrEntityExpansionForbidden
        } else {
            Part28XmlError::MalformedXml { detail: msg }
        }
    })?;

    let root = doc.root_element();
    check_nesting_depth(root, limits.max_nesting_depth)?;

    let root_name = root.tag_name().name();
    if root_name == "Uos" {
        return Err(Part28XmlError::AlternateXmlModel {
            detected: "AP242 Uos XML document".to_owned(),
        });
    }
    if root_name != "iso_10303_28" {
        return Err(Part28XmlError::UnsupportedRootElement {
            actual: root_name.to_owned(),
        });
    }

    verify_binding(root, profile)?;

    let mut header = PopulationHeader::for_schema(profile.full_schema_identifier());
    if let Some(header_el) = child_by_local(root, "header") {
        parse_header(header_el, &mut header);
    }

    let uos = child_by_local(root, "uos").ok_or_else(|| Part28XmlError::MalformedXml {
        detail: "missing <uos> element".to_owned(),
    })?;
    if let Some(uos_cfg) = uos.attribute("configuration") {
        if uos_cfg != profile.configuration {
            return Err(Part28XmlError::ConfigurationMismatch {
                expected: profile.configuration.clone(),
                actual: Some(uos_cfg.to_owned()),
            });
        }
    }

    // Pass 1: collect all entity IDs and reject duplicates + check entity cap.
    let mut id_to_num: BTreeMap<String, u64> = BTreeMap::new();
    let mut seen_ids: BTreeSet<String> = BTreeSet::new();
    let mut entity_nodes: Vec<Node<'_, '_>> = Vec::new();
    let mut next_num: u64 = 1;

    for el in uos.children().filter(Node::is_element) {
        if entity_nodes.len() >= limits.max_entities {
            return Err(Part28XmlError::EntityLimitExceeded {
                actual: entity_nodes
                    .len()
                    .checked_add(1)
                    .unwrap_or(limits.max_entities),
                limit: limits.max_entities,
            });
        }
        let id = el
            .attribute("id")
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| Part28XmlError::MalformedXml {
                detail: format!(
                    "entity element <{}> is missing required id attribute",
                    el.tag_name().name()
                ),
            })?;
        if !seen_ids.insert(id.to_owned()) {
            return Err(Part28XmlError::DuplicateId { id: id.to_owned() });
        }
        let numeric = id
            .strip_prefix('i')
            .and_then(|rest| rest.parse::<u64>().ok())
            .filter(|&v| v > 0)
            .filter(|v| !id_to_num.values().any(|existing| existing == v))
            .unwrap_or_else(|| {
                while id_to_num.values().any(|existing| *existing == next_num) {
                    if let Some(n) = next_num.checked_add(1) {
                        next_num = n;
                    } else {
                        break;
                    }
                }
                let assigned = next_num;
                if let Some(n) = next_num.checked_add(1) {
                    next_num = n;
                }
                assigned
            });
        id_to_num.insert(id.to_owned(), numeric);
        entity_nodes.push(el);
    }

    // Pass 2: parse entity arguments and resolve every ref / href against id_to_num.
    let mut records = Vec::with_capacity(entity_nodes.len());
    for el in entity_nodes {
        let entity_id = el.attribute("id").map(str::trim).unwrap_or_default();
        let entity_ns = el.tag_name().namespace();
        if entity_ns != Some(profile.schema_namespace.as_str()) {
            return Err(Part28XmlError::SchemaNamespaceMismatch {
                expected: profile.schema_namespace.clone(),
                actual: entity_ns.map(str::to_owned),
            });
        }
        let numeric_id = id_to_num[entity_id];
        let local_name = el.tag_name().name();
        let partials = if local_name == "COMPLEX" {
            let mut list = Vec::new();
            for partial_el in el.children().filter(Node::is_element) {
                if partial_el.tag_name().name() != "partial" {
                    return Err(Part28XmlError::InvalidValue {
                        entity_id: entity_id.to_owned(),
                        field: partial_el.tag_name().name().to_owned(),
                        detail: "expected <partial> child inside <COMPLEX>".to_owned(),
                    });
                }
                let pname = partial_el
                    .attribute("name")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| Part28XmlError::InvalidValue {
                        entity_id: entity_id.to_owned(),
                        field: "partial".to_owned(),
                        detail: "missing name attribute".to_owned(),
                    })?;
                let args = parse_arg_children(partial_el, entity_id, &id_to_num, limits)?;
                list.push(PopulationPartial {
                    name: pname.to_owned(),
                    args,
                });
            }
            list
        } else {
            let args = parse_arg_children(el, entity_id, &id_to_num, limits)?;
            vec![PopulationPartial {
                name: local_name.to_owned(),
                args,
            }]
        };
        records.push(PopulationRecord {
            id: numeric_id,
            partials,
        });
    }
    records.sort_unstable_by_key(|r| r.id);

    if let Err((entity_id, depth)) = validate_reference_depth(&records, limits.max_ref_depth) {
        return Err(Part28XmlError::ReferenceDepthExceeded {
            entity_id,
            actual: depth,
            limit: limits.max_ref_depth,
        });
    }

    let population = Population { header, records };
    let mut attrs = BTreeMap::new();
    attrs.insert(
        cadmpeg_core::nonblank_literal!("part28_profile"),
        profile.profile_id.clone(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_literal!("part28_edition"),
        profile.part28_edition.clone(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_literal!("part28_configuration"),
        profile.configuration.clone(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_literal!("part28_xml_schema"),
        profile.xml_schema_id.clone(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_literal!("part28_express_schema"),
        profile.full_schema_identifier(),
    );

    population
        .decode_to_ir(bytes, STEP_PART28_XML, attrs)
        .map_err(|e| Part28XmlError::Codec {
            message: e.to_string(),
        })
}

/// Serializes `ir` as a deterministic ISO 10303-28 XML document bound to `profile`.
///
/// # Errors
///
/// Returns a typed [`Part28XmlError`] if export or formatting fails.
pub fn write_part28_xml(
    ir: &CadIr,
    profile: &Part28XmlProfile,
    options: &StepWriteOptions,
) -> Result<Vec<u8>, Part28XmlError> {
    let population = Population::from_ir(ir, profile.ap_edition, options).map_err(|e| {
        Part28XmlError::Codec {
            message: e.to_string(),
        }
    })?;
    write_population_xml(&population, profile)
}

fn write_population_xml(
    population: &Population,
    profile: &Part28XmlProfile,
) -> Result<Vec<u8>, Part28XmlError> {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    let fmt_err = |e: std::fmt::Error| Part28XmlError::Codec {
        message: e.to_string(),
    };
    writeln!(
        &mut out,
        "<iso_10303_28\n    xmlns=\"{}\"\n    xmlns:ap=\"{}\"\n    configuration=\"{}\"\n    edition=\"{}\"\n    schema=\"{}\"\n    schema_oid=\"{}\"\n    xml_schema=\"{}\">",
        xml_escape_attr(&profile.common_namespace),
        xml_escape_attr(&profile.schema_namespace),
        xml_escape_attr(&profile.configuration),
        xml_escape_attr(&profile.part28_edition),
        xml_escape_attr(&profile.express_schema),
        xml_escape_attr(&profile.schema_oid),
        xml_escape_attr(&profile.xml_schema_id),
    )
    .map_err(fmt_err)?;

    out.push_str("  <header>\n");
    write_text_el(&mut out, "    ", "name", &population.header.name)?;
    write_text_el(&mut out, "    ", "time_stamp", &population.header.timestamp)?;
    for a in &population.header.author {
        write_text_el(&mut out, "    ", "author", a)?;
    }
    for o in &population.header.organization {
        write_text_el(&mut out, "    ", "organization", o)?;
    }
    write_text_el(
        &mut out,
        "    ",
        "preprocessor_version",
        &population.header.preprocessor_version,
    )?;
    write_text_el(
        &mut out,
        "    ",
        "originating_system",
        &population.header.originating_system,
    )?;
    write_text_el(
        &mut out,
        "    ",
        "authorization",
        &population.header.authorization,
    )?;
    for d in &population.header.description {
        write_text_el(&mut out, "    ", "documentation", d)?;
    }
    write_text_el(
        &mut out,
        "    ",
        "implementation_level",
        &population.header.implementation_level,
    )?;
    out.push_str("  </header>\n");

    writeln!(
        &mut out,
        "  <uos id=\"uos1\" description=\"AP242 Part 28 XML population\" configuration=\"{}\">",
        xml_escape_attr(&profile.configuration)
    )
    .map_err(fmt_err)?;

    for rec in &population.records {
        let id_str = format!("i{}", rec.id);
        if rec.partials.len() == 1 {
            let partial = &rec.partials[0];
            writeln!(&mut out, "    <ap:{} id=\"{id_str}\">", partial.name).map_err(fmt_err)?;
            for arg in &partial.args {
                out.push_str("      <arg>");
                write_xml_value(&mut out, arg)?;
                out.push_str("</arg>\n");
            }
            writeln!(&mut out, "    </ap:{}>", partial.name).map_err(fmt_err)?;
        } else {
            writeln!(&mut out, "    <ap:COMPLEX id=\"{id_str}\">").map_err(fmt_err)?;
            for partial in &rec.partials {
                writeln!(
                    &mut out,
                    "      <partial name=\"{}\">",
                    xml_escape_attr(&partial.name)
                )
                .map_err(fmt_err)?;
                for arg in &partial.args {
                    out.push_str("        <arg>");
                    write_xml_value(&mut out, arg)?;
                    out.push_str("</arg>\n");
                }
                out.push_str("      </partial>\n");
            }
            out.push_str("    </ap:COMPLEX>\n");
        }
    }
    out.push_str("  </uos>\n</iso_10303_28>\n");
    Ok(out.into_bytes())
}

fn write_xml_value(out: &mut String, value: &PopulationValue) -> Result<(), Part28XmlError> {
    let fmt_err = |e: std::fmt::Error| Part28XmlError::Codec {
        message: e.to_string(),
    };
    match value {
        PopulationValue::Reference(id) => {
            write!(out, "<entity ref=\"i{id}\"/>").map_err(fmt_err)?;
        }
        PopulationValue::ExternalReference(id) => {
            write!(out, "<ext_ref id=\"{id}\"/>").map_err(fmt_err)?;
        }
        PopulationValue::ConstantEntity(name) => {
            write!(out, "<const_entity>{}</const_entity>", xml_escape(name)).map_err(fmt_err)?;
        }
        PopulationValue::ExpressValueConstant(name) => {
            write!(out, "<const_value>{}</const_value>", xml_escape(name)).map_err(fmt_err)?;
        }
        PopulationValue::Integer(v) => {
            write!(out, "<int>{v}</int>").map_err(fmt_err)?;
        }
        PopulationValue::Real(v) => {
            if !v.is_finite() {
                return Err(Part28XmlError::InvalidValue {
                    entity_id: String::new(),
                    field: "real".to_owned(),
                    detail: "non-finite real value".to_owned(),
                });
            }
            write!(out, "<real>{v}</real>").map_err(fmt_err)?;
        }
        PopulationValue::Enumeration(e) => {
            write!(out, "<enum>{}</enum>", xml_escape(e.trim_matches('.'))).map_err(fmt_err)?;
        }
        PopulationValue::String(s) => {
            write!(out, "<str>{}</str>", xml_escape(s)).map_err(fmt_err)?;
        }
        PopulationValue::RawStringBytes(bytes) => {
            out.push_str("<raw_str>");
            for b in bytes {
                write!(out, "{b:02X}").map_err(fmt_err)?;
            }
            out.push_str("</raw_str>");
        }
        PopulationValue::Binary(bytes) => {
            out.push_str("<bin>");
            for b in bytes {
                write!(out, "{b:02X}").map_err(fmt_err)?;
            }
            out.push_str("</bin>");
        }
        PopulationValue::Resource(uri) => {
            write!(out, "<resource>{}</resource>", xml_escape(uri)).map_err(fmt_err)?;
        }
        PopulationValue::Omitted => out.push_str("<omitted/>"),
        PopulationValue::Derived => out.push_str("<derived/>"),
        PopulationValue::List(items) => {
            out.push_str("<list>");
            for item in items {
                write_xml_value(out, item)?;
            }
            out.push_str("</list>");
        }
        PopulationValue::Typed(name, inner) => {
            write!(out, "<typed name=\"{}\">", xml_escape_attr(name)).map_err(fmt_err)?;
            write_xml_value(out, inner)?;
            out.push_str("</typed>");
        }
    }
    Ok(())
}

fn verify_binding(root: Node<'_, '_>, profile: &Part28XmlProfile) -> Result<(), Part28XmlError> {
    let common_ns = root.tag_name().namespace();
    if common_ns != Some(profile.common_namespace.as_str()) {
        return Err(Part28XmlError::CommonNamespaceMismatch {
            expected: profile.common_namespace.clone(),
            actual: common_ns.map(str::to_owned),
        });
    }

    let schema_ns = root.lookup_namespace_uri(Some("ap"));
    if schema_ns != Some(profile.schema_namespace.as_str()) {
        return Err(Part28XmlError::SchemaNamespaceMismatch {
            expected: profile.schema_namespace.clone(),
            actual: schema_ns.map(str::to_owned),
        });
    }

    let edition = root.attribute("edition");
    if edition != Some(profile.part28_edition.as_str()) {
        return Err(Part28XmlError::EditionMismatch {
            expected: profile.part28_edition.clone(),
            actual: edition.map(str::to_owned),
        });
    }

    let configuration = root.attribute("configuration");
    if configuration != Some(profile.configuration.as_str()) {
        return Err(Part28XmlError::ConfigurationMismatch {
            expected: profile.configuration.clone(),
            actual: configuration.map(str::to_owned),
        });
    }

    let schema = root.attribute("schema");
    if schema != Some(profile.express_schema.as_str()) {
        return Err(Part28XmlError::SchemaMismatch {
            expected: profile.express_schema.clone(),
            actual: schema.map(str::to_owned),
        });
    }

    let schema_oid = root.attribute("schema_oid");
    if schema_oid != Some(profile.schema_oid.as_str()) {
        return Err(Part28XmlError::SchemaMismatch {
            expected: profile.schema_oid.clone(),
            actual: schema_oid.map(str::to_owned),
        });
    }

    let xml_schema = root.attribute("xml_schema");
    if xml_schema != Some(profile.xml_schema_id.as_str()) {
        return Err(Part28XmlError::XmlSchemaMismatch {
            expected: profile.xml_schema_id.clone(),
            actual: xml_schema.map(str::to_owned),
        });
    }

    Ok(())
}

fn parse_header(header_el: Node<'_, '_>, header: &mut PopulationHeader) {
    let mut description = Vec::new();
    let mut author = Vec::new();
    let mut organization = Vec::new();
    for el in header_el.children().filter(Node::is_element) {
        let text = el.text().unwrap_or_default().to_owned();
        match el.tag_name().name() {
            "name" => header.name = text,
            "time_stamp" => header.timestamp = text,
            "author" => author.push(text),
            "organization" => organization.push(text),
            "preprocessor_version" => header.preprocessor_version = text,
            "originating_system" => header.originating_system = text,
            "authorization" => header.authorization = text,
            "documentation" => description.push(text),
            "implementation_level" => header.implementation_level = text,
            _ => {}
        }
    }
    if !description.is_empty() {
        header.description = description;
    }
    if !author.is_empty() {
        header.author = author;
    }
    if !organization.is_empty() {
        header.organization = organization;
    }
}

fn parse_arg_children(
    parent: Node<'_, '_>,
    entity_id: &str,
    id_to_num: &BTreeMap<String, u64>,
    limits: &Part28XmlLimits,
) -> Result<Vec<PopulationValue>, Part28XmlError> {
    let mut args = Vec::new();
    for arg_el in parent.children().filter(Node::is_element) {
        if arg_el.tag_name().name() != "arg" {
            return Err(Part28XmlError::InvalidValue {
                entity_id: entity_id.to_owned(),
                field: arg_el.tag_name().name().to_owned(),
                detail: "expected <arg> element".to_owned(),
            });
        }
        if args.len() >= limits.max_aggregate_len {
            return Err(Part28XmlError::AggregateLimitExceeded {
                entity_id: entity_id.to_owned(),
                actual: args
                    .len()
                    .checked_add(1)
                    .unwrap_or(limits.max_aggregate_len),
                limit: limits.max_aggregate_len,
            });
        }
        let val_el = arg_el.children().find(Node::is_element).ok_or_else(|| {
            Part28XmlError::InvalidValue {
                entity_id: entity_id.to_owned(),
                field: "arg".to_owned(),
                detail: "empty <arg> element".to_owned(),
            }
        })?;
        args.push(parse_xml_value(val_el, entity_id, id_to_num, limits)?);
    }
    Ok(args)
}

fn parse_xml_value(
    node: Node<'_, '_>,
    entity_id: &str,
    id_to_num: &BTreeMap<String, u64>,
    limits: &Part28XmlLimits,
) -> Result<PopulationValue, Part28XmlError> {
    let tag = node.tag_name().name();
    let text = node.text().unwrap_or_default();
    match tag {
        "entity" => {
            let raw_target = node
                .attribute("ref")
                .or_else(|| node.attribute("href"))
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| Part28XmlError::InvalidValue {
                    entity_id: entity_id.to_owned(),
                    field: "entity".to_owned(),
                    detail: "missing ref or href attribute".to_owned(),
                })?;
            let target = raw_target.strip_prefix('#').unwrap_or(raw_target);
            let &num =
                id_to_num
                    .get(target)
                    .ok_or_else(|| Part28XmlError::UnresolvedReference {
                        from_id: entity_id.to_owned(),
                        target: raw_target.to_owned(),
                    })?;
            Ok(PopulationValue::Reference(num))
        }
        "ext_ref" => {
            let id = node
                .attribute("id")
                .ok_or_else(|| Part28XmlError::InvalidValue {
                    entity_id: entity_id.to_owned(),
                    field: "ext_ref".to_owned(),
                    detail: "missing id attribute".to_owned(),
                })?
                .parse::<u64>()
                .map_err(|e| Part28XmlError::InvalidValue {
                    entity_id: entity_id.to_owned(),
                    field: "ext_ref".to_owned(),
                    detail: e.to_string(),
                })?;
            Ok(PopulationValue::ExternalReference(id))
        }
        "const_entity" => Ok(PopulationValue::ConstantEntity(text.to_owned())),
        "const_value" => Ok(PopulationValue::ExpressValueConstant(text.to_owned())),
        "int" => {
            let v = text
                .trim()
                .parse::<i64>()
                .map_err(|e| Part28XmlError::InvalidValue {
                    entity_id: entity_id.to_owned(),
                    field: "int".to_owned(),
                    detail: e.to_string(),
                })?;
            Ok(PopulationValue::Integer(v))
        }
        "real" => {
            let v = text
                .trim()
                .parse::<f64>()
                .map_err(|e| Part28XmlError::InvalidValue {
                    entity_id: entity_id.to_owned(),
                    field: "real".to_owned(),
                    detail: e.to_string(),
                })?;
            if !v.is_finite() {
                return Err(Part28XmlError::InvalidValue {
                    entity_id: entity_id.to_owned(),
                    field: "real".to_owned(),
                    detail: "non-finite real value".to_owned(),
                });
            }
            Ok(PopulationValue::Real(v))
        }
        "enum" => Ok(PopulationValue::Enumeration(
            text.trim().trim_matches('.').to_owned(),
        )),
        "bool" => match text.trim() {
            "true" | "T" | "1" => Ok(PopulationValue::Enumeration("T".to_owned())),
            "false" | "F" | "0" => Ok(PopulationValue::Enumeration("F".to_owned())),
            other => Err(Part28XmlError::InvalidValue {
                entity_id: entity_id.to_owned(),
                field: "bool".to_owned(),
                detail: format!("invalid boolean literal {other:?}"),
            }),
        },
        "str" => Ok(PopulationValue::String(text.to_owned())),
        "raw_str" => Ok(PopulationValue::RawStringBytes(decode_hex(
            text.trim(),
            entity_id,
            "raw_str",
        )?)),
        "bin" => Ok(PopulationValue::Binary(decode_hex(
            text.trim(),
            entity_id,
            "bin",
        )?)),
        "resource" => Ok(PopulationValue::Resource(text.to_owned())),
        "omitted" => Ok(PopulationValue::Omitted),
        "derived" => Ok(PopulationValue::Derived),
        "list" => {
            let mut items = Vec::new();
            for child in node.children().filter(Node::is_element) {
                if items.len() >= limits.max_aggregate_len {
                    return Err(Part28XmlError::AggregateLimitExceeded {
                        entity_id: entity_id.to_owned(),
                        actual: items
                            .len()
                            .checked_add(1)
                            .unwrap_or(limits.max_aggregate_len),
                        limit: limits.max_aggregate_len,
                    });
                }
                items.push(parse_xml_value(child, entity_id, id_to_num, limits)?);
            }
            Ok(PopulationValue::List(items))
        }
        "typed" => {
            let name = node
                .attribute("name")
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| Part28XmlError::InvalidValue {
                    entity_id: entity_id.to_owned(),
                    field: "typed".to_owned(),
                    detail: "missing name attribute".to_owned(),
                })?;
            let inner = node.children().find(Node::is_element).ok_or_else(|| {
                Part28XmlError::InvalidValue {
                    entity_id: entity_id.to_owned(),
                    field: "typed".to_owned(),
                    detail: "missing inner value element".to_owned(),
                }
            })?;
            Ok(PopulationValue::Typed(
                name.to_owned(),
                Box::new(parse_xml_value(inner, entity_id, id_to_num, limits)?),
            ))
        }
        other => Err(Part28XmlError::InvalidValue {
            entity_id: entity_id.to_owned(),
            field: other.to_owned(),
            detail: "unsupported Part 28 XML value element".to_owned(),
        }),
    }
}

fn decode_hex(hex: &str, entity_id: &str, field: &str) -> Result<Vec<u8>, Part28XmlError> {
    if !hex.len().is_multiple_of(2) {
        return Err(Part28XmlError::InvalidValue {
            entity_id: entity_id.to_owned(),
            field: field.to_owned(),
            detail: "odd hex length".to_owned(),
        });
    }
    let bytes = hex.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let mut idx = 0_usize;
    while idx < bytes.len() {
        let pair = std::str::from_utf8(
            &bytes[idx..idx
                .checked_add(2)
                .ok_or_else(|| Part28XmlError::InvalidValue {
                    entity_id: entity_id.to_owned(),
                    field: field.to_owned(),
                    detail: "hex index overflow".to_owned(),
                })?],
        )
        .map_err(|e| Part28XmlError::InvalidValue {
            entity_id: entity_id.to_owned(),
            field: field.to_owned(),
            detail: e.to_string(),
        })?;
        let val = u8::from_str_radix(pair, 16).map_err(|e| Part28XmlError::InvalidValue {
            entity_id: entity_id.to_owned(),
            field: field.to_owned(),
            detail: e.to_string(),
        })?;
        out.push(val);
        idx = idx
            .checked_add(2)
            .ok_or_else(|| Part28XmlError::InvalidValue {
                entity_id: entity_id.to_owned(),
                field: field.to_owned(),
                detail: "hex index overflow".to_owned(),
            })?;
    }
    Ok(out)
}

fn check_nesting_depth(root: Node<'_, '_>, max_depth: usize) -> Result<(), Part28XmlError> {
    let mut stack = vec![(root, 1_usize)];
    while let Some((node, depth)) = stack.pop() {
        if depth > max_depth {
            return Err(Part28XmlError::NestingDepthExceeded {
                actual: depth,
                limit: max_depth,
            });
        }
        let next_depth = depth
            .checked_add(1)
            .ok_or(Part28XmlError::NestingDepthExceeded {
                actual: usize::MAX,
                limit: max_depth,
            })?;
        for child in node.children().filter(Node::is_element) {
            stack.push((child, next_depth));
        }
    }
    Ok(())
}

fn contains_dtd_or_entity_decl(bytes: &[u8]) -> bool {
    let lower = bytes.to_ascii_lowercase();
    lower.windows(9).any(|w| w == b"<!doctype") || lower.windows(8).any(|w| w == b"<!entity")
}

fn child_by_local<'a, 'input>(node: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
    node.children()
        .find(|n| n.is_element() && n.tag_name().name() == name)
}

fn write_text_el(
    out: &mut String,
    indent: &str,
    name: &str,
    text: &str,
) -> Result<(), Part28XmlError> {
    let fmt_err = |e: std::fmt::Error| Part28XmlError::Codec {
        message: e.to_string(),
    };
    if text.is_empty() {
        writeln!(out, "{indent}<{name}/>").map_err(fmt_err)
    } else {
        writeln!(out, "{indent}<{name}>{}</{name}>", xml_escape(text)).map_err(fmt_err)
    }
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn xml_escape_attr(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod tests;
