// SPDX-License-Identifier: Apache-2.0
//! Writer targets and header metadata.
//!
//! These configure *how* a target is written. Which target is written is the
//! export request's answer, resolved against the source: `StepCodec::plan`
//! takes it from `TargetRequest`.

use cadmpeg_ir::ids::{RegionId, ShellId};

use crate::dialect::StepSchema;

/// Published AP242 XML schema version for BO-Model (ISO/TS 10303-3001) and
/// Domain Model (ISO/TS 10303-4442) output documents.
///
/// The XML schema version is independent of both the application protocol
/// edition and the schema edition of any linked Part 21 geometry member.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ap242XmlSchemaVersion {
    /// ISO/TS 10303-3001 edition 1 (`bo_model`).
    BoModelEd1,
    /// ISO/TS 10303-3001 edition 2 (`bo_model`).
    BoModelEd2,
    /// ISO/TS 10303-4442 edition 1/2 (`domain_model`).
    DomainModelEd1,
    /// ISO/TS 10303-4442 edition 3 (`domain_model`).
    DomainModelEd3,
    /// ISO/TS 10303-4442 edition 4 (`domain_model`).
    DomainModelEd4,
    /// ISO/TS 10303-4442 edition 5 (`domain_model`).
    DomainModelEd5,
}

impl Ap242XmlSchemaVersion {
    /// The canonical version label recorded in `xml_schema_version`.
    #[must_use]
    pub const fn version_id(self) -> &'static str {
        match self {
            Self::BoModelEd1 => "10303-3001-ed-1",
            Self::BoModelEd2 => "10303-3001-ed-2",
            Self::DomainModelEd1 => "10303-4442-ed-1",
            Self::DomainModelEd3 => "10303-4442-ed-3",
            Self::DomainModelEd4 => "10303-4442-ed-4",
            Self::DomainModelEd5 => "10303-4442-ed-5",
        }
    }

    /// The published XML target namespace URI for this schema version.
    #[must_use]
    pub const fn namespace(self) -> &'static str {
        match self {
            Self::BoModelEd1 => crate::encodings::BO_MODEL_ED1_NS,
            Self::BoModelEd2 => crate::encodings::BO_MODEL_ED2_NS,
            Self::DomainModelEd1 => crate::encodings::DOMAIN_MODEL_ED1_NS,
            Self::DomainModelEd3 => crate::encodings::DOMAIN_MODEL_ED3_NS,
            Self::DomainModelEd4 => crate::encodings::DOMAIN_MODEL_ED4_NS,
            Self::DomainModelEd5 => crate::encodings::DOMAIN_MODEL_ED5_NS,
        }
    }

    /// Returns `true` for ISO/TS 10303-3001 BO-Model schema versions.
    #[must_use]
    pub const fn is_bo_model(self) -> bool {
        matches!(self, Self::BoModelEd1 | Self::BoModelEd2)
    }

    /// Returns `true` for ISO/TS 10303-4442 Domain Model schema versions.
    #[must_use]
    pub const fn is_domain_model(self) -> bool {
        !self.is_bo_model()
    }

    /// Parses a `xml_schema_version` string recorded during decode.
    #[must_use]
    pub fn from_version_id(version_id: &str) -> Option<Self> {
        match version_id {
            "10303-3001-ed-1" => Some(Self::BoModelEd1),
            "10303-3001-ed-2" => Some(Self::BoModelEd2),
            "10303-4442-ed-1" => Some(Self::DomainModelEd1),
            "10303-4442-ed-3" => Some(Self::DomainModelEd3),
            "10303-4442-ed-4" => Some(Self::DomainModelEd4),
            "10303-4442-ed-5" => Some(Self::DomainModelEd5),
            _ => None,
        }
    }
}

/// Options controlling AP242 BO-Model XML (`step:ap242-bo-model-xml`) and
/// Domain Model XML (`step:ap242-domain-model-xml`) package exports.
///
/// The XML schema version, application protocol edition, and linked Part 21
/// member edition are configured independently.
#[derive(Debug, Clone, Default)]
pub struct StepXmlWriteOptions {
    /// Explicit XML schema version to declare on the root `<Uos>` element.
    ///
    /// When `None`, preserves the source `xml_schema_version` when it matches
    /// the requested target family, or defaults to
    /// [`Ap242XmlSchemaVersion::BoModelEd2`] for BO-Model XML and
    /// [`Ap242XmlSchemaVersion::DomainModelEd5`] for Domain Model XML.
    pub schema_version: Option<Ap242XmlSchemaVersion>,
    /// Application protocol edition label recorded independently of the XML
    /// schema version and linked Part 21 member edition.
    pub application_protocol_edition: Option<String>,
    /// Explicit Part 21 schema edition used when writing linked `.stp` geometry
    /// members inside the package.
    ///
    /// When `None`, preserves each part's declared source Part 21 edition
    /// when writable, or defaults to [`StepSchema::Ap242Edition3`].
    pub part21_schema: Option<StepSchema>,
    /// Archive member path for the root XML document (e.g. `"assembly.stpx"`).
    ///
    /// When `None`, defaults to `"<sanitized_product_name>.stpx"`.
    pub root_member_name: Option<String>,
    /// When `true`, emit standalone XML bytes instead of a ZIP package
    /// containing `stpa.ini`, the root XML document, and linked `.stp` parts.
    pub standalone_xml: bool,
}

/// Metadata written to the STEP `FILE_NAME` and `FILE_DESCRIPTION` header records.
///
/// Default values produce deterministic output. They identify the file as
/// `cadmpeg_model`, leave the author and organization empty, use `cadmpeg` as
/// the originating system, and substitute `1970-01-01T00:00:00` when the
/// timestamp is absent.
#[derive(Debug, Clone)]
pub struct StepWriteOptions {
    /// The model name: the `FILE_NAME` name field and the root `PRODUCT` name.
    ///
    /// Without product definitions, the single `PRODUCT` id and name use this
    /// value. With product definitions, it names the definition of the sole
    /// root occurrence when that definition has no label, source name, or part
    /// number. It names a part only when that part is the sole root definition.
    pub product_name: String,
    /// The sole entry in the `FILE_NAME` author list.
    pub author: String,
    /// The sole entry in the `FILE_NAME` organization list.
    pub organization: String,
    /// The `FILE_NAME` timestamp.
    ///
    /// Supply an ISO 8601 value. Absence writes `1970-01-01T00:00:00`.
    pub timestamp: Option<String>,
    /// The `FILE_NAME` originating-system field.
    pub originating_system: String,
    /// Entries written to the `FILE_DESCRIPTION` header record.
    ///
    /// When empty, defaults to `["CAD model exported by cadmpeg"]`.
    pub file_description: Vec<String>,
    /// Write source-scoped entity identifiers into `PRODUCT` identifiers when
    /// no part number or source name is stated.
    ///
    /// By default (`false`), the writer emits neutral, stable `PRODUCT`
    /// identifiers (`root` for the root product, and a sanitized product name
    /// or deterministic counter for others). Set `true` to keep source entity
    /// identifiers for provenance.
    pub preserve_source_product_ids: bool,
    /// The roles of the shells of solid regions that hold more than one shell.
    ///
    /// A region without an entry is written as one solid in its stated shell
    /// order: the first shell is the outer shell, and each later one a void.
    pub region_shells: Vec<RegionShells>,
    /// Add a seam edge to full circular cylinders, cones, and non-degenerate
    /// torus bands whose two rims are whole circles and that have no seam yet.
    ///
    /// By default (`false`), faces keep their stated loop topology. When `true`,
    /// the writer emits one exact seam curve (`LINE` for cylinders and cones,
    /// `CIRCLE` for torus bands) joining the two rims into a single loop that
    /// uses the seam once in each direction, splitting any shared rim on both
    /// faces when a rim vertex does not lie at the chosen seam azimuth. Any
    /// additional loops on the face remain inner bounds. Spheres are left as
    /// stated.
    pub add_periodic_seams: bool,
    /// Refuse export when a locally refined spline cannot be represented
    /// losslessly in the target schema (for example AP242 Edition 1, AP203, or
    /// AP214, which lack `LOCAL_B_SPLINE` and `LOCALLY_REFINED_SPLINE_*`).
    pub refuse_lossy_local_splines: bool,
    /// Policy for exporting manufacturing operation links and AP242 Edition 4
    /// task-method graphs when the target schema cannot represent them
    /// losslessly.
    pub manufacturing_links_policy: ManufacturingLinksExportPolicy,
    /// Policy for exporting authored design recipes and evaluated-shape
    /// pairings when the target schema cannot represent them losslessly or
    /// the recipe contains invalid, stale, broken, or opaque state.
    pub design_recipe_policy: DesignRecipeExportPolicy,
    /// Policy for exporting AP242 configuration control, effectivity,
    /// access-scope, interface-connector, qualification, approval-scope, and
    /// risk records when the target schema cannot represent them losslessly.
    pub configuration_control_policy: ConfigurationControlExportPolicy,
    /// Policy for exporting AP242 assembly constraints, kinematic joint frames,
    /// motion trajectories, and actuation metadata when the target schema
    /// cannot represent them losslessly.
    pub kinematics_policy: KinematicsExportPolicy,
    /// Policy for exporting AP242 electrical wire harness definitions,
    /// connector occurrences, pins, physical route segments, wires, supplied
    /// cut lengths, and groupings when the target schema cannot represent them
    /// losslessly.
    pub harness_policy: HarnessExportPolicy,
    /// Policy for exporting AP242 additive manufacturing build layouts when
    /// the target schema cannot carry AP242 Edition 3/4 build setup entities
    /// losslessly.
    pub additive_manufacturing_policy: AdditiveManufacturingExportPolicy,
    /// Policy for exporting AP242 composite laminate stacks, validation
    /// properties, and E4 point/line/area composite instructions when the
    /// target schema cannot carry them natively.
    pub laminate_policy: LaminateExportPolicy,
    /// Options for AP242 BO-Model XML and Domain Model XML package exports.
    pub xml: StepXmlWriteOptions,
}

/// Policy for exporting manufacturing operation links and AP242 Edition 4
/// task-method graphs to target schemas that cannot carry every association.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ManufacturingLinksExportPolicy {
    /// Emit named loss notes for unrepresentable associations or graphs and continue.
    #[default]
    BestEffort,
    /// Refuse export when any operation link, document association, or
    /// task-method graph cannot be transferred losslessly.
    RefuseLossy,
}

impl ManufacturingLinksExportPolicy {
    /// Returns `true` when lossy manufacturing-link export must be refused.
    #[must_use]
    pub const fn refuse_lossy(self) -> bool {
        matches!(self, Self::RefuseLossy)
    }
}

/// Policy for exporting authored design recipes separately from evaluated
/// shapes to target schemas.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum DesignRecipeExportPolicy {
    /// Emit named loss notes for schema gaps, opaque recovery, stale shapes,
    /// broken links, or inert/invalid expressions and continue.
    #[default]
    BestEffort,
    /// Refuse export when any design recipe cannot be transferred losslessly.
    RefuseLossy,
}

impl DesignRecipeExportPolicy {
    /// Returns `true` when lossy design-recipe export must be refused.
    #[must_use]
    pub const fn refuse_lossy(self) -> bool {
        matches!(self, Self::RefuseLossy)
    }
}

/// Policy for exporting configuration control, effectivity, scoped security
/// classifications, interface connectors, qualifications, approval scopes, and
/// risk consequences to target schemas that cannot carry every link.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ConfigurationControlExportPolicy {
    /// Emit named loss notes for unrepresentable links or invariant violations and continue.
    #[default]
    BestEffort,
    /// Refuse export when any configuration-control link or governance rule
    /// cannot be transferred losslessly.
    RefuseLossy,
}

impl ConfigurationControlExportPolicy {
    /// Returns `true` when lossy configuration-control export must be refused.
    #[must_use]
    pub const fn refuse_lossy(self) -> bool {
        matches!(self, Self::RefuseLossy)
    }
}

/// Policy for exporting AP242 assembly mating constraints, kinematic joints,
/// frames, loops, poses, motion trajectories, and actuation metadata to target
/// schemas that cannot carry every link.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum KinematicsExportPolicy {
    /// Emit named loss notes for unrepresentable links or diagnostics and continue.
    #[default]
    BestEffort,
    /// Refuse export when any constraint, joint, coupling, loop, motion, or
    /// actuation link cannot be transferred losslessly.
    RefuseLossy,
}

impl KinematicsExportPolicy {
    /// Returns `true` when lossy kinematics export must be refused.
    #[must_use]
    pub const fn refuse_lossy(self) -> bool {
        matches!(self, Self::RefuseLossy)
    }
}

/// Policy for exporting AP242 electrical wire harness definitions, connector
/// occurrences, contacts, physical routes, wires, supplied cut lengths, and
/// groupings to target schemas that cannot represent them losslessly.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HarnessExportPolicy {
    /// Emit named loss notes for unrepresentable routes, wires, or diagnostics and continue.
    #[default]
    BestEffort,
    /// Refuse export when any harness pin, route, wire, cut length, grouping,
    /// or target mapping cannot be transferred losslessly.
    RefuseLossy,
}

impl HarnessExportPolicy {
    /// Returns `true` when lossy electrical wire harness export must be refused.
    #[must_use]
    pub const fn refuse_lossy(self) -> bool {
        matches!(self, Self::RefuseLossy)
    }
}

/// Policy for exporting AP242 additive manufacturing build layouts to target
/// schemas that cannot carry AP242 Edition 3/4 additive build setup entities.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AdditiveManufacturingExportPolicy {
    /// Emit named loss notes for reduced or unrepresentable build setup items and continue.
    #[default]
    BestEffort,
    /// Refuse export when any additive build setup, placement, platform,
    /// support, or process-metadata association cannot be transferred losslessly.
    RefuseLossy,
}

impl AdditiveManufacturingExportPolicy {
    /// Returns `true` when lossy additive manufacturing export must be refused.
    #[must_use]
    pub const fn refuse_lossy(self) -> bool {
        matches!(self, Self::RefuseLossy)
    }
}

/// Policy for exporting AP242 composite laminate stacks, validation
/// properties, and E4 point/line/area composite instructions to target schemas
/// that cannot represent them natively.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum LaminateExportPolicy {
    /// Emit named loss notes for reduced or unrepresentable laminate items and
    /// E4 instructions (without widening regional specs) and continue.
    #[default]
    BestEffort,
    /// Refuse export when any laminate stack, validation property, or E4
    /// point/line/area composite instruction cannot be exported losslessly.
    RefuseLossy,
}

impl LaminateExportPolicy {
    /// Returns `true` when lossy laminate export must be refused.
    #[must_use]
    pub const fn refuse_lossy(self) -> bool {
        matches!(self, Self::RefuseLossy)
    }
}

/// The roles of the shells of one solid region.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegionShells {
    /// The region.
    pub region: RegionId,
    /// What its shells bound.
    pub roles: ShellRoles,
}

/// What the shells of a solid region bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellRoles {
    /// The solids of the region. Each lists its outer shell, then its voids.
    /// Together they list every shell of the region once.
    Solids(Vec<Vec<ShellId>>),
    /// The solids of the region, listed as in [`ShellRoles::Solids`], where
    /// more than one of them can hold a void. The writer reports the choice as
    /// `topology.region-void-owner-assumed`.
    AssumedVoids {
        /// The solids.
        solids: Vec<Vec<ShellId>>,
        /// The assumption.
        reason: String,
    },
    /// The roles are not established, for this reason. The region keeps its
    /// stated order, and the writer reports `topology.region-shell-order-assumed`.
    Undecided(String),
}

impl Default for StepWriteOptions {
    fn default() -> Self {
        StepWriteOptions {
            product_name: "cadmpeg_model".to_string(),
            author: String::new(),
            organization: String::new(),
            timestamp: None,
            originating_system: "cadmpeg".to_string(),
            file_description: Vec::new(),
            preserve_source_product_ids: false,
            region_shells: Vec::new(),
            add_periodic_seams: false,
            refuse_lossy_local_splines: false,
            manufacturing_links_policy: ManufacturingLinksExportPolicy::BestEffort,
            design_recipe_policy: DesignRecipeExportPolicy::BestEffort,
            configuration_control_policy: ConfigurationControlExportPolicy::BestEffort,
            kinematics_policy: KinematicsExportPolicy::BestEffort,
            harness_policy: HarnessExportPolicy::BestEffort,
            additive_manufacturing_policy: AdditiveManufacturingExportPolicy::BestEffort,
            laminate_policy: LaminateExportPolicy::BestEffort,
            xml: StepXmlWriteOptions::default(),
        }
    }
}
