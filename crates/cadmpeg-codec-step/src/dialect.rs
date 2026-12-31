// SPDX-License-Identifier: Apache-2.0
//! STEP dialect identity: which registry row a document is, and how it was
//! admitted.
//!
//! The `*LossCode` template: the enum is internal, registry-generated
//! [`DialectId`] constants are the boundary, [`StepDialect::classify`] is the
//! one construction path for a [`DialectMatch`], and the vocabulary is closed.
//!
//! # The identity axis is the `FILE_SCHEMA` identifier
//!
//! Identity rows and parser grammars are independent, and STEP is the extreme
//! case of the gap. The codec has exactly one Part 21 read grammar:
//! nothing in the reader branches on the declared schema. The schema identifier
//! is read after the parse, recorded, and used for DATA-section name matching.
//! It is nonetheless the identity axis. [`StepSchema::file_schema`] owns the
//! declarations for writable Part 21 rows; [`Part21Dialect::schema_identifier`]
//! delegates those rows to it and adds the edition-unspecified AP242 row.
//!
//! The `FILE_DESCRIPTION` implementation level is the axis the parser does
//! branch on, and it is deliberately **not** an identity axis here: it is
//! recorded verbatim under [`DECLARED_IMPLEMENTATION_LEVEL`] and nothing in
//! this module reads it. Crossing the two axes would make the rows disjoint at
//! the cost of about 45 rows, most of them unwitnessed.
//!
//! # The declaration is evidence; the id is identity
//!
//! [`DialectMatch::declared`] records what `FILE_SCHEMA` says.
//! [`DialectMatch::dialect`] records which registry row the document satisfies.
//! A row matches only when *every* one of its discriminants matches. Five rows
//! share the AP242 schema name and separate on the object identifier, which
//! Part 21 makes optional: absent is [`Part21Dialect::Ap242`], the region where
//! the schema is declared and the edition is not; each declared edition has its
//! own row (`step:ap242-e1` through `step:ap242-e4`, with Edition 4 read-only);
//! an edition claim naming no declared edition satisfies no row and
//! lands on [`StepDialect::Unknown`], the mandatory totality row. Parsing an
//! edition out of an id, or expecting an id to agree with the
//! identifier beside it, is wrong for exactly the files whose declarations are
//! incomplete.
//!
//! # Alternate encodings
//!
//! Four rows — Part 28 XML, the AP242 BO-Model XML sidecar, the AP242 Domain
//! Model XML, and the Part 26 HDF5 encoding — are structural refusals below
//! decode.
//! [`refuse_alternate_encoding`] returns [`CodecError::UnsupportedDialect`]
//! before any exchange structure is read. The error carries the refused row's
//! [`DialectMatch`] even though no decode report exists.

use crate::loss::StepLossCode;
use crate::parse::schema_identifier::split_schema_identifier;
use crate::parse::Exchange;
use cadmpeg_core::dialect::{Admission, DialectId, DialectLayers, DialectMatch, Grammar};
use cadmpeg_core::target::TargetDescriptor;
use cadmpeg_core::CodecError;
use std::collections::BTreeMap;

#[path = "dialect/registry_ids.rs"]
pub(crate) mod registry_ids;
use self::registry_ids::{
    FORMAT, STEP_AP203_E1, STEP_AP203_E2, STEP_AP214, STEP_AP242, STEP_AP242_BO_MODEL_XML,
    STEP_AP242_DOMAIN_MODEL_XML, STEP_AP242_E1, STEP_AP242_E2, STEP_AP242_E3, STEP_AP242_E4,
    STEP_PART26_HDF5, STEP_PART28_XML, STEP_UNKNOWN,
};

const DECLARED_FILE_SCHEMA_IDENTIFIER: &str = "file_schema_identifier";
const DECLARED_FILE_SCHEMA_IDENTIFIERS: &str = "file_schema_identifiers";
/// Key of the object-identifier arcs of the classified identifier, in
/// [`DialectMatch::declared`]. Absent when the identifier carries none.
///
/// The text between the braces, verbatim as read and untrimmed, so
/// `'… { 1 0 10303 442 3 1 4 }'` records `" 1 0 10303 442 3 1 4 "`. This is
/// evidence, not a join key: `crates/cadmpeg-registry/docs/dialects.toml` writes the same arcs trimmed
/// under `long_form_arcs`, and the resolved id is what a consumer compares.
const DECLARED_LONG_FORM_ARCS: &str = "long_form_arcs";
const DECLARED_IMPLEMENTATION_LEVEL: &str = "implementation_level";

/// One row of `crates/cadmpeg-registry/docs/dialects.toml` under the `step` namespace.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum StepDialect {
    /// A Part 21 identity row: every row with a `FILE_SCHEMA` identifier.
    Part21(Part21Dialect),
    /// AP242 Business Object Model XML (ISO/TS 10303-3001).
    Ap242BoModelXml,
    /// AP242 Domain Model XML (ISO/TS 10303-4442).
    Ap242DomainModelXml,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum AlternateEncoding {
    Part28Xml,
    Part26Hdf5,
}

impl AlternateEncoding {
    #[cfg(test)]
    const ALL: [Self; 2] = [Self::Part28Xml, Self::Part26Hdf5];

    const fn id(self) -> DialectId {
        match self {
            Self::Part28Xml => STEP_PART28_XML,
            Self::Part26Hdf5 => STEP_PART26_HDF5,
        }
    }

    const fn refusal_message(self) -> &'static str {
        match self {
            Self::Part26Hdf5 => "STEP Part 26 binary/HDF5 encoding",
            Self::Part28Xml => "STEP Part 28 XML encoding",
        }
    }

    fn refused_match(self) -> DialectMatch {
        DialectMatch::refused(self.id())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Part21Dialect {
    Schema(StepSchema),
    /// The edition-unspecified AP242 row: the schema name with no object
    /// identifier.
    Ap242,
    /// AP242 edition 4 (`{ 1 0 10303 442 7 1 4 }`), read-only with the shared
    /// Part 21 entity vocabulary; no write target is declared yet.
    Ap242Edition4,
}

impl Part21Dialect {
    const fn id(self) -> DialectId {
        match self {
            Self::Schema(schema) => schema.id(),
            Self::Ap242 => STEP_AP242,
            Self::Ap242Edition4 => STEP_AP242_E4,
        }
    }

    const fn schema_identifier(self) -> &'static str {
        match self {
            Self::Schema(schema) => schema.file_schema(),
            Self::Ap242 => "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF",
            Self::Ap242Edition4 => {
                "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 7 1 4 }"
            }
        }
    }
}

/// The row whose entity vocabulary this codec actually reads a Part 21
/// exchange with, whatever the exchange declares.
///
/// There is one Part 21 grammar and one entity vocabulary here, and it is the
/// AP242 one: tessellation, semantic PMI, and draughting presentation are
/// decoded from any exchange, and no reader stage consults `FILE_SCHEMA`.
/// Edition 3 stays the nearest strategy because Edition 4-specific entities
/// (`TESSELLATED_CLOSED_SHELL`, `HYBRID_BREP_SHAPE_REPRESENTATION`,
/// `UUID_ATTRIBUTE`, and new PMI entities) are not yet decoded and remain
/// named opaque records.
const NEAREST_STRATEGY: Part21Dialect = Part21Dialect::Schema(StepSchema::Ap242Edition3);

/// The schema name of the AP214 committee draft, a second name of the
/// `step:ap214` row. The writer does not declare it.
const AP214_COMMITTEE_DRAFT_SCHEMA_NAME: &str = "AUTOMOTIVE_DESIGN_CC2";

/// The object identifier of ISO/TS 10303-442:2018, the AP242 module edition
/// between the modules of AP242 Edition 1 and Edition 2. It selects the
/// `step:ap242-e2` row, and the writer declares only that row's canonical
/// identifier.
const AP242_MODULE_EDITION_2: &[u64] = &[1, 0, 10303, 442, 2, 1, 4];

impl StepDialect {
    #[cfg(test)]
    const ALL: [Self; 11] = [
        Self::Part21(Part21Dialect::Schema(StepSchema::Ap203Edition1)),
        Self::Part21(Part21Dialect::Schema(StepSchema::Ap203Edition2)),
        Self::Part21(Part21Dialect::Schema(StepSchema::Ap214)),
        Self::Part21(Part21Dialect::Ap242),
        Self::Part21(Part21Dialect::Schema(StepSchema::Ap242Edition1)),
        Self::Part21(Part21Dialect::Schema(StepSchema::Ap242Edition2)),
        Self::Part21(Part21Dialect::Schema(StepSchema::Ap242Edition3)),
        Self::Part21(Part21Dialect::Ap242Edition4),
        Self::Ap242BoModelXml,
        Self::Ap242DomainModelXml,
        Self::Unknown,
    ];

    pub(crate) const fn id(self) -> DialectId {
        match self {
            Self::Part21(row) => row.id(),
            Self::Ap242BoModelXml => STEP_AP242_BO_MODEL_XML,
            Self::Ap242DomainModelXml => STEP_AP242_DOMAIN_MODEL_XML,
            Self::Unknown => STEP_UNKNOWN,
        }
    }

    /// The row for one `FILE_SCHEMA` identifier, or [`Self::Unknown`] where the
    /// registry declares no such row.
    ///
    /// The schema name is the first discriminant of every Part 21 row, and the
    /// single-row names need nothing else: their arcs, present or absent,
    /// separate no two rows. This matches the reader's own bare-or-arc-bearing
    /// name comparison (`crate::parse::schema_identifier_matches`).
    ///
    /// The AP242 name is shared by five rows, so the object identifier is the
    /// second discriminant there and its three states are distinct facts:
    ///
    /// - absent — a complete declaration naming no edition, [`Part21Dialect::Ap242`].
    ///   The object identifier is optional in Part 21; leaving it out is legal
    ///   and says the edition is unspecified, not that the file is unrecognized.
    /// - present and naming an edition — that edition's row, decided against
    ///   this enum's own canonical identifiers and the ISO/TS 10303-442:2018
    ///   module identifier, which selects the Edition 2 row.
    /// - present and naming no edition — [`Self::Unknown`]. An edition claim
    ///   that matches nothing this codec declares is an unrecognized
    ///   declaration, unlike making no claim at all. Arcs that do not read as a
    ///   numeric object identifier reach the same place, through the same call.
    fn from_schema_identifier(identifier: &str, object_identifier: Option<&[u64]>) -> Self {
        let Some((name, object_identifier_text)) = split_schema_identifier(identifier) else {
            return Self::Unknown;
        };
        let ap242_name = Part21Dialect::Ap242.schema_identifier();
        if name.eq_ignore_ascii_case(ap242_name) {
            if object_identifier_text.is_none() {
                return Self::Part21(Part21Dialect::Ap242);
            }
            return Self::ap242_edition(object_identifier).map_or(Self::Unknown, Self::Part21);
        }
        if name.eq_ignore_ascii_case(AP214_COMMITTEE_DRAFT_SCHEMA_NAME) {
            return Self::Part21(Part21Dialect::Schema(StepSchema::Ap214));
        }
        [
            Part21Dialect::Schema(StepSchema::Ap203Edition1),
            Part21Dialect::Schema(StepSchema::Ap203Edition2),
            Part21Dialect::Schema(StepSchema::Ap214),
        ]
        .into_iter()
        .find(|row| {
            split_schema_identifier(row.schema_identifier())
                .is_some_and(|(candidate, _)| name.eq_ignore_ascii_case(candidate))
        })
        .map_or(Self::Unknown, Self::Part21)
    }

    /// The AP242 edition row whose canonical object identifier, or for Edition 2
    /// the ISO/TS 10303-442:2018 module identifier, the declaration names. A
    /// future or malformed object identifier names no declared row.
    fn ap242_edition(object_identifier: Option<&[u64]>) -> Option<Part21Dialect> {
        match object_identifier? {
            [1, 0, 10303, 442, 1, 1, 4] => Some(Part21Dialect::Schema(StepSchema::Ap242Edition1)),
            [1, 0, 10303, 442, 3, 1, 4] | AP242_MODULE_EDITION_2 => {
                Some(Part21Dialect::Schema(StepSchema::Ap242Edition2))
            }
            [1, 0, 10303, 442, 4, 1, 4] => Some(Part21Dialect::Schema(StepSchema::Ap242Edition3)),
            [1, 0, 10303, 442, 7, 1, 4] => Some(Part21Dialect::Ap242Edition4),
            _ => None,
        }
    }

    /// Classifies one Part 21 exchange. The single construction path for a
    /// [`DialectMatch`] in this codec, so a classification bug and the report
    /// can never disagree.
    ///
    /// Identity is the row whose discriminants the declared identifier
    /// satisfies. Admission follows from that one predicate: a document whose
    /// identifier matched a row was read with the grammar that row declares —
    /// there is only one — and a document on [`Self::Unknown`] was read with a
    /// grammar no row declares for it, which is [`NEAREST_STRATEGY`].
    /// [`dialect_loss`] reads the admission back rather than recomputing it, so
    /// the biconditional the decode policy requires holds by construction
    /// rather than by two authors agreeing.
    ///
    /// A `FILE_SCHEMA` list declaring several identifiers is legal Part 21 and
    /// has no representation in [`DialectMatch`], which holds one dialect per
    /// format layer. The first identifier is the identity, matching the dialect
    /// note the codec reports, and the whole list is recorded under
    /// [`DECLARED_FILE_SCHEMA_IDENTIFIERS`].
    pub(crate) fn classify(exchange: &Exchange) -> DialectMatch {
        let first = exchange.schema_identifiers().next();
        let object_identifier = exchange.primary_schema_object_identifier();
        let dialect = first.map_or(Self::Unknown, |identifier| {
            Self::from_schema_identifier(identifier, object_identifier.as_deref())
        });

        let mut declared = BTreeMap::new();
        if let Some(identifier) = first {
            declared.insert(
                cadmpeg_core::nonblank_const!(DECLARED_FILE_SCHEMA_IDENTIFIER),
                identifier.to_owned(),
            );
            if let Some((_, Some(arcs))) = split_schema_identifier(identifier) {
                declared.insert(
                    cadmpeg_core::nonblank_const!(DECLARED_LONG_FORM_ARCS),
                    arcs.to_owned(),
                );
            }
        }
        if exchange.schema_identifiers().nth(1).is_some() {
            declared.insert(
                cadmpeg_core::nonblank_const!(DECLARED_FILE_SCHEMA_IDENTIFIERS),
                exchange.joined_schema_identifiers(),
            );
        }
        declared.insert(
            cadmpeg_core::nonblank_const!(DECLARED_IMPLEMENTATION_LEVEL),
            exchange.implementation_level().to_owned(),
        );

        if dialect == Self::Unknown {
            DialectMatch::unverified(dialect.id(), Grammar::of(&NEAREST_STRATEGY.id()))
        } else {
            DialectMatch::admitted(dialect.id())
        }
        .with_declared(declared)
    }
}

/// The dialect-unverified loss a match requires.
///
/// `None` exactly when `matched.admission` is [`Admission::Admitted`], because
/// this reads that field rather than reclassifying the document. Design §7
/// requires the charge on every [`Admission::Unverified`], and this is
/// how STEP satisfies it: the codec decodes an unrecognized schema by recording
/// the string and reading the exchange with the AP242 entity vocabulary
/// anyway, which is a recovery, not a verified read.
pub(crate) fn dialect_loss(matched: &DialectMatch) -> Option<cadmpeg_ir::report::loss::LossNote> {
    let Admission::Unverified { using } = matched.admission() else {
        return None;
    };
    let message = match matched.declared().get(DECLARED_FILE_SCHEMA_IDENTIFIER) {
        Some(identifier) => format!("FILE_SCHEMA identifier {identifier}; it satisfies no declared STEP dialect, so this decode read the exchange \
        with the entity vocabulary verified for {FORMAT}:{}",
        using.as_str()),
        None => format!("The exchange declares no FILE_SCHEMA identifier; it satisfies no declared STEP dialect, so this decode read the exchange \
        with the entity vocabulary verified for {FORMAT}:{}",
        using.as_str()),
    };
    Some(StepLossCode::SourceDialectUnverified.note(message))
}

/// The assumption loss for a declaration that selects an AP242 edition row
/// through the identifier of an intermediate module edition.
pub(crate) fn schema_edition_loss(
    exchange: &Exchange,
    matched: &DialectMatch,
) -> Option<cadmpeg_ir::report::loss::LossNote> {
    if matched.dialect() != &STEP_AP242_E2
        || exchange.primary_schema_object_identifier().as_deref() != Some(AP242_MODULE_EDITION_2)
    {
        return None;
    }
    Some(StepLossCode::SourceSchemaEditionAssumed.note(format!(
        "FILE_SCHEMA object identifier {{ 1 0 10303 442 2 1 4 }} names ISO/TS 10303-442:2018; this decode reads it as {}",
        STEP_AP242_E2.as_str()
    )))
}

/// Refuses the four alternate encodings this codec identifies and does not
/// decode.
///
/// Structural refusal below decode: it runs before the ISO-10303-21 magic test
/// and returns before any exchange structure exists, so no report is produced.
/// The error carries the structurally identified row as a [`DialectMatch`].
///
/// CE-03/CE-04: Part 28 marker detection is not UOS conformance or schema
/// mapping. The caller owns the exact binding, governing EXPRESS schema,
/// derived XML Schema, identity/reference checks, and validation result; this
/// codec has no Part 28 adapter and builds no partial graph.
/// CE-05: HDF5 signature detection is not HDF5 validation or Part 26 mapping.
/// The caller owns the mapping edition, governing EXPRESS schema, HDF5 and Part
/// 26 validation, resource-local row/reference mapping, and malformed-input
/// result; this codec builds no partial graph.
/// CE-06: Part 26 and Part 21 resource graphs have no universal join. The
/// caller owns the exact resource identities, row-to-occurrence map,
/// schema/unit/context agreement, conflict policy, and retention of both source
/// graphs.
pub(crate) fn refuse_alternate_encoding(bytes: &[u8]) -> Result<(), CodecError> {
    let encoding = if crate::encodings::is_part26_hdf5(bytes) {
        AlternateEncoding::Part26Hdf5
    } else if crate::encodings::is_part28_xml(bytes) {
        AlternateEncoding::Part28Xml
    } else {
        return Ok(());
    };
    Err(CodecError::UnsupportedDialect {
        dialects: Box::new(DialectLayers::of(encoding.refused_match())),
        message: encoding.refusal_message().into(),
    })
}

/// STEP application-protocol targets supported by the Part 21 writer.
///
/// The AP242 edition number and the long-form schema revision are distinct:
/// editions 1, 2, and 3 use long-form revisions 1, 3, and 4 respectively.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum StepSchema {
    /// AP203 edition 1 `CONFIG_CONTROL_DESIGN`.
    Ap203Edition1,
    /// AP203 edition 2 modular long form.
    Ap203Edition2,
    /// AP214 `AUTOMOTIVE_DESIGN`.
    Ap214,
    /// AP242 edition 1 modular long form.
    Ap242Edition1,
    /// AP242 edition 2 modular long form.
    Ap242Edition2,
    /// AP242 edition 3 modular long form.
    Ap242Edition3,
}

macro_rules! writer_vocabulary {
    ($(#[$all_meta:meta])* $count:literal; $($variant:ident),+ $(,)?) => {
        $(#[$all_meta])*
        pub(crate) const ALL: [Self; $count] = [$(Self::$variant),+];
    };
}

impl StepSchema {
    writer_vocabulary!(
        /// Every schema the Part 21 writer can emit, and so every row of the
        /// synthesis catalog. The same invocation projects the generic encoder
        /// catalog, so adding a typed schema cannot omit its target descriptor.
        /// Every row names the exact `FILE_SCHEMA` declaration this enum writes;
        /// AP214 is the cross-format default.
        6;
        Ap203Edition1,
        Ap203Edition2,
        Ap214,
        Ap242Edition1,
        Ap242Edition2,
        Ap242Edition3,
    );

    pub(crate) const DEFAULT_INDEX: usize = 2;
    #[cfg(test)]
    pub(crate) const DEFAULT: Self = Self::ALL[Self::DEFAULT_INDEX];

    /// Exact schema identifier written in `FILE_SCHEMA`.
    pub const fn file_schema(self) -> &'static str {
        match self {
            Self::Ap203Edition1 => "CONFIG_CONTROL_DESIGN",
            Self::Ap203Edition2 => "AP203_CONFIGURATION_CONTROLLED_3D_DESIGN_OF_MECHANICAL_PARTS_AND_ASSEMBLIES_MIM_LF { 1 0 10303 403 2 1 2 }",
            Self::Ap214 => "AUTOMOTIVE_DESIGN { 1 0 10303 214 1 1 1 1 }",
            Self::Ap242Edition1 => "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 1 1 4 }",
            Self::Ap242Edition2 => "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 3 1 4 }",
            Self::Ap242Edition3 => "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 4 1 4 }",
        }
    }

    pub(crate) const fn id(self) -> DialectId {
        match self {
            Self::Ap203Edition1 => STEP_AP203_E1,
            Self::Ap203Edition2 => STEP_AP203_E2,
            Self::Ap214 => STEP_AP214,
            Self::Ap242Edition1 => STEP_AP242_E1,
            Self::Ap242Edition2 => STEP_AP242_E2,
            Self::Ap242Edition3 => STEP_AP242_E3,
        }
    }

    /// The typed write-target catalog row for this schema.
    #[must_use]
    pub const fn descriptor(self) -> TargetDescriptor {
        let aliases = match self {
            Self::Ap203Edition1 => &["ap203e1"].as_slice(),
            Self::Ap203Edition2 => &["ap203e2"].as_slice(),
            Self::Ap214 => &["ap214"].as_slice(),
            Self::Ap242Edition1 => &["ap242e1"].as_slice(),
            Self::Ap242Edition2 => &["ap242e2"].as_slice(),
            Self::Ap242Edition3 => &["ap242e3"].as_slice(),
        };
        TargetDescriptor {
            id: self.id(),
            aliases,
        }
    }

    pub(crate) const fn supports_tessellation(self) -> bool {
        matches!(
            self,
            Self::Ap242Edition1 | Self::Ap242Edition2 | Self::Ap242Edition3
        )
    }

    pub(crate) const fn supports_semantic_pmi(self) -> bool {
        self.supports_tessellation()
    }

    /// Whether the schema carries mass, centre-of-mass, moments-of-inertia,
    /// directional thermal-expansion, and temperature-applicability material
    /// property records.
    pub(crate) const fn supports_mass_property_records(self) -> bool {
        self.supports_semantic_pmi()
    }

    /// Whether the schema defines `local_b_spline` and
    /// `locally_refined_spline_{curve,surface,volume}` (plus their rational
    /// subtypes). Introduced in AP242 Edition 2.
    pub(crate) const fn supports_locally_refined_splines(self) -> bool {
        matches!(self, Self::Ap242Edition2 | Self::Ap242Edition3)
    }

    /// Whether the schema defines `action_method_with_associated_documents`.
    pub(crate) const fn supports_action_method_with_documents(self) -> bool {
        matches!(
            self,
            Self::Ap214 | Self::Ap242Edition1 | Self::Ap242Edition2 | Self::Ap242Edition3
        )
    }

    /// Whether the schema defines `applied_action_assignment`,
    /// `applied_organization_assignment`, and
    /// `applied_person_and_organization_assignment`.
    pub(crate) const fn supports_applied_manufacturing_assignments(self) -> bool {
        !matches!(self, Self::Ap203Edition1)
    }

    /// Whether the schema defines `procedural_shape_representation_sequence`,
    /// `explicit_constraint`, and `variational_current_representation_relationship`.
    pub(crate) const fn supports_design_recipes(self) -> bool {
        matches!(
            self,
            Self::Ap242Edition1 | Self::Ap242Edition2 | Self::Ap242Edition3
        )
    }

    /// Whether the schema supports `APPLIED_*_ASSIGNMENT`,
    /// `SERIAL_NUMBERED_EFFECTIVITY`, and `CONFIGURATION_DESIGN` links.
    pub(crate) const fn supports_applied_configuration_assignments(self) -> bool {
        !matches!(self, Self::Ap203Edition1)
    }

    /// Whether the schema supports AP242 assembly geometric constraints,
    /// kinematic joint pairs, mechanism states, and motion sequences.
    pub(crate) const fn supports_kinematics(self) -> bool {
        matches!(
            self,
            Self::Ap242Edition1 | Self::Ap242Edition2 | Self::Ap242Edition3
        )
    }

    /// Whether the schema supports AP242 electrical wire harness exchange.
    pub(crate) const fn supports_harness(self) -> bool {
        matches!(
            self,
            Self::Ap242Edition1 | Self::Ap242Edition2 | Self::Ap242Edition3
        )
    }

    /// Whether the schema defines AP242 additive manufacturing build setup
    /// entities (`ADDITIVE_MANUFACTURING_SETUP*`, build plate, support
    /// structure geometry, and additive feature relationships).
    pub(crate) const fn supports_additive_manufacturing(self) -> bool {
        matches!(self, Self::Ap242Edition3)
    }

    /// Whether the schema supports AP242 composite laminate tables, sequences,
    /// cores, ply pieces, zones, and validation properties.
    pub(crate) const fn supports_laminate_tables(self) -> bool {
        matches!(
            self,
            Self::Ap242Edition1 | Self::Ap242Edition2 | Self::Ap242Edition3
        )
    }

    /// Whether the schema natively defines AP242 Edition 4 point, line, and
    /// area composite instruction entities (`POINT_ZONE_GIVEN_BY_POINT`,
    /// `GUIDE_CURVE`, `FIBRE_ORIENTATION_TOLERANCE_REGION`).
    ///
    /// AP242 Edition 4 is read-only pending a writable E4 target, so every
    /// currently writable schema returns `false` and must emit named losses
    /// before any widening.
    pub(crate) const fn supports_e4_composite_instructions(self) -> bool {
        match self {
            Self::Ap203Edition1
            | Self::Ap203Edition2
            | Self::Ap214
            | Self::Ap242Edition1
            | Self::Ap242Edition2
            | Self::Ap242Edition3 => false,
        }
    }

    /// Whether the schema holds `cartesian_transformation_operator_3d`.
    pub(crate) const fn supports_operator_3d(self) -> bool {
        !matches!(self, Self::Ap203Edition1)
    }

    pub(crate) const fn operator_2d_entity(self) -> &'static str {
        match self {
            Self::Ap203Edition1 => "CARTESIAN_TRANSFORMATION_OPERATOR",
            _ => "CARTESIAN_TRANSFORMATION_OPERATOR_2D",
        }
    }

    pub(crate) const fn supports_visibility(self) -> bool {
        !matches!(self, Self::Ap203Edition1)
    }

    /// Whether the schema defines `context_dependent_over_riding_styled_item`
    /// for occurrence-scoped style overrides.
    pub(crate) const fn supports_occurrence_style_overrides(self) -> bool {
        !matches!(self, Self::Ap203Edition1)
    }

    /// Whether the schema holds `document_file` and the assignments that link
    /// an external file to product data.
    pub(crate) const fn supports_external_files(self) -> bool {
        !matches!(self, Self::Ap203Edition1)
    }

    pub(crate) const fn application_protocol(self) -> (&'static str, &'static str, i32) {
        match self {
            Self::Ap203Edition1 => (
                "configuration controlled 3d designs of mechanical parts and assemblies",
                "config_control_design",
                1994,
            ),
            Self::Ap203Edition2 => (
                "configuration controlled 3d designs of mechanical parts and assemblies",
                "ap203_configuration_controlled_3d_design_of_mechanical_parts_and_assemblies",
                2011,
            ),
            Self::Ap214 => ("automotive design", "automotive_design", 2000),
            Self::Ap242Edition1 => (
                "managed model based 3d engineering",
                "ap242_managed_model_based_3d_engineering",
                2014,
            ),
            Self::Ap242Edition2 => (
                "managed model based 3d engineering",
                "ap242_managed_model_based_3d_engineering",
                2020,
            ),
            Self::Ap242Edition3 => (
                "managed model based 3d engineering",
                "ap242_managed_model_based_3d_engineering",
                2022,
            ),
        }
    }
}

/// Every write target exposed by [`crate::StepCodec`]'s encoder catalog.
///
/// The first six rows delegate directly to [`StepSchema`] (Part 21 clear-text
/// exchanges). The two AP242 XML rows emit BO-Model XML (ISO/TS 10303-3001) and
/// Domain Model XML (ISO/TS 10303-4442) packages respectively.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum StepWriteTarget {
    Part21(StepSchema),
    Ap242BoModelXml,
    Ap242DomainModelXml,
}

impl StepWriteTarget {
    pub(crate) const ALL: [Self; 8] = [
        Self::Part21(StepSchema::Ap203Edition1),
        Self::Part21(StepSchema::Ap203Edition2),
        Self::Part21(StepSchema::Ap214),
        Self::Part21(StepSchema::Ap242Edition1),
        Self::Part21(StepSchema::Ap242Edition2),
        Self::Part21(StepSchema::Ap242Edition3),
        Self::Ap242BoModelXml,
        Self::Ap242DomainModelXml,
    ];

    pub(crate) const TARGETS: &'static [TargetDescriptor] = &[
        Self::ALL[0].descriptor(),
        Self::ALL[1].descriptor(),
        Self::ALL[2].descriptor(),
        Self::ALL[3].descriptor(),
        Self::ALL[4].descriptor(),
        Self::ALL[5].descriptor(),
        Self::ALL[6].descriptor(),
        Self::ALL[7].descriptor(),
    ];

    pub(crate) const DEFAULT_INDEX: usize = StepSchema::DEFAULT_INDEX;
    pub(crate) const DEFAULT: Self = Self::ALL[Self::DEFAULT_INDEX];

    pub(crate) const fn from_target_index(index: usize) -> Option<Self> {
        if index < Self::ALL.len() {
            Some(Self::ALL[index])
        } else {
            None
        }
    }

    pub(crate) const fn descriptor(self) -> TargetDescriptor {
        match self {
            Self::Part21(schema) => schema.descriptor(),
            Self::Ap242BoModelXml => TargetDescriptor {
                id: STEP_AP242_BO_MODEL_XML,
                aliases: ["ap242-bo-model-xml", "bo-model-xml", "stpx-bo"].as_slice(),
            },
            Self::Ap242DomainModelXml => TargetDescriptor {
                id: STEP_AP242_DOMAIN_MODEL_XML,
                aliases: [
                    "ap242-domain-model-xml",
                    "domain-model-xml",
                    "stpx",
                    "stpxz",
                ]
                .as_slice(),
            },
        }
    }
}

#[cfg(test)]
mod tests;
