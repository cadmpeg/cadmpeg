// SPDX-License-Identifier: Apache-2.0
//! Offline, standalone Part 21 AP242 edition-aware relationship and population
//! validator.
//!
//! Validates raw ISO 10303-21 bytes directly against the **declared** emitted
//! AP242 edition (`FILE_SCHEMA` object identifier) independently of a CADIR
//! encode/decode round trip and with zero source sidecar.
//!
//! Edition 4 metadata is registered in the catalog with its writer target
//! explicitly marked pending under issue `#4954`. ARM rules are never executed
//! directly against Part 21 MIM instances; missing mappings, empty
//! populations, unsupported checks, and unevaluated checks are reported as
//! distinct [`RuleOutcome`] variants.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeSet;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

use crate::dialect::StepSchema;
use crate::parse::{
    self, Exchange, GiveUpCause, ParseDiagnostic, ParseDiagnosticKind, RawRecord, Value,
};

use super::{RecordExt, ValueExt};

mod controls_and_careful;
mod edition_checks;
mod relationship_checks;

pub(crate) use edition_checks::{GeometricLinkCell, GeometricLinkClassification};

/// Pinned AP242 edition tracked by the validator catalog.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Ap242Edition {
    E1,
    E2,
    E3,
    E4,
}

impl Ap242Edition {
    pub(crate) const ALL: [Self; 4] = [Self::E1, Self::E2, Self::E3, Self::E4];

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::E1 => "AP242-E1",
            Self::E2 => "AP242-E2",
            Self::E3 => "AP242-E3",
            Self::E4 => "AP242-E4",
        }
    }

    pub(crate) const fn schema_revision(self) -> &'static str {
        match self {
            Self::E1 => "ap242_is_mim_lf_v1.36",
            Self::E2 => "ap242ed2_mim_lf_v1.101",
            Self::E3 => "ap242ed3_mim_lf_v1.152",
            Self::E4 => "iso_ts_10303_442_ed7_mim_lf",
        }
    }

    pub(crate) const fn file_schema_identifier(self) -> &'static str {
        match self {
            Self::E1 => StepSchema::Ap242Edition1.file_schema(),
            Self::E2 => StepSchema::Ap242Edition2.file_schema(),
            Self::E3 => StepSchema::Ap242Edition3.file_schema(),
            Self::E4 => "AP242_MANAGED_MODEL_BASED_3D_ENGINEERING_MIM_LF { 1 0 10303 442 7 1 4 }",
        }
    }

    pub(crate) const fn oid_arcs(self) -> [u64; 7] {
        match self {
            Self::E1 => [1, 0, 10303, 442, 1, 1, 4],
            Self::E2 => [1, 0, 10303, 442, 3, 1, 4],
            Self::E3 => [1, 0, 10303, 442, 4, 1, 4],
            Self::E4 => [1, 0, 10303, 442, 7, 1, 4],
        }
    }

    /// Named global rules counted in each published MIM long form.
    /// Names alone do not establish semantic equivalence across editions.
    pub(crate) const fn global_rule_count(self) -> usize {
        match self {
            Self::E1 => 57,
            Self::E2 => 55,
            Self::E3 => 56,
            Self::E4 => 58,
        }
    }

    pub(crate) const fn writer_supported(self) -> bool {
        !matches!(self, Self::E4)
    }

    pub(crate) const fn supports_locally_refined_splines(self) -> bool {
        !matches!(self, Self::E1)
    }

    pub(crate) const fn supports_task_method_graph(self) -> bool {
        matches!(self, Self::E4)
    }

    pub(crate) const fn supports_design_recipes(self) -> bool {
        matches!(self, Self::E1 | Self::E2 | Self::E3 | Self::E4)
    }

    pub(crate) const fn supports_additive_manufacturing(self) -> bool {
        matches!(self, Self::E3 | Self::E4)
    }

    pub(crate) const fn supports_e4_composite_instructions(self) -> bool {
        matches!(self, Self::E4)
    }

    pub(crate) const fn writer_status_note(self) -> &'static str {
        match self {
            Self::E1 | Self::E2 | Self::E3 => "supported writer target",
            Self::E4 => "writer target pending under #4954",
        }
    }

    pub(crate) const fn narrower_geometric_link_selects(self) -> bool {
        matches!(self, Self::E3 | Self::E4)
    }

    pub(crate) fn from_oid(oid: &[u64]) -> Option<Self> {
        match oid {
            [1, 0, 10303, 442, 1, 1, 4] => Some(Self::E1),
            [1, 0, 10303, 442, 3 | 2, 1, 4] => Some(Self::E2),
            [1, 0, 10303, 442, 4, 1, 4] => Some(Self::E3),
            [1, 0, 10303, 442, 7, 1, 4] => Some(Self::E4),
            _ => None,
        }
    }
}

/// Layer at which a rule is specified. ARM rules are tracked for traceability
/// only and are never executed directly against Part 21 MIM instances.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuleLayer {
    MimGlobal,
    MimLocal,
    ArmMappedToMim,
}

/// Independent outcome recorded per rule check or finding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RuleOutcome {
    Pass,
    Fail,
    EmptyPopulation,
    Unevaluated,
    Unsupported,
}

/// Pinned rule catalog descriptor for one AP242 edition.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct RuleDescriptor {
    pub(crate) id: &'static str,
    pub(crate) layer: RuleLayer,
    pub(crate) mim_entities: &'static [&'static str],
    pub(crate) dependencies: &'static [&'static str],
    pub(crate) editions: &'static [Ap242Edition],
    pub(crate) note: &'static str,
}

/// Edition-scoped inventory snapshot published in every validation report.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct EditionCatalogInfo {
    pub(crate) edition: Ap242Edition,
    pub(crate) schema_revision: &'static str,
    pub(crate) global_rule_count: usize,
    pub(crate) local_constraints_tracked: usize,
    pub(crate) global_rules_tracked: usize,
    pub(crate) dependency_edges_tracked: usize,
    pub(crate) writer_status: &'static str,
    pub(crate) equivalence_note: &'static str,
}

pub(crate) const EQUIVALENCE_NOTE: &str =
    "Global rule names alone do not establish equivalence across AP242 editions; local constraints, global rules, and dependencies are tracked per edition.";

pub(crate) const RULE_CATALOG: &[RuleDescriptor] = &[
    RuleDescriptor {
        id: "consistent_uncertainty",
        layer: RuleLayer::MimGlobal,
        mim_entities: &[
            "GLOBAL_UNCERTAINTY_ASSIGNED_CONTEXT",
            "UNCERTAINTY_MEASURE_WITH_UNIT",
        ],
        dependencies: &["REPRESENTATION_CONTEXT"],
        editions: &Ap242Edition::ALL,
        note: "First condition: unique uncertainty measure name within each representation context.",
    },
    RuleDescriptor {
        id: "unique_gdt_element_id_constraint",
        layer: RuleLayer::MimGlobal,
        mim_entities: &[
            "PRODUCT_DEFINITION_SHAPE",
            "SHAPE_ASPECT",
            "IDENTIFICATION_ASSIGNMENT",
            "APPLIED_IDENTIFICATION_ASSIGNMENT",
        ],
        dependencies: &["PRODUCT_DEFINITION"],
        editions: &Ap242Edition::ALL,
        note: "Distinguishes all-present, all-absent, and mixed ID assignment across shape aspects of one product definition shape.",
    },
    RuleDescriptor {
        id: "tessellated_geometric_link_select",
        layer: RuleLayer::MimLocal,
        mim_entities: &["TESSELLATED_EDGE", "TESSELLATED_FACE"],
        dependencies: &["EDGE", "EDGE_CURVE", "CURVE", "FACE", "FACE_SURFACE", "SURFACE"],
        editions: &Ap242Edition::ALL,
        note: "E1/E2 allow EDGE/FACE on edge_or_curve and face_or_surface; E3/E4 narrow to EDGE_CURVE/CURVE and FACE_SURFACE/SURFACE.",
    },
    RuleDescriptor {
        id: "datum_reference_modifier_positive_length_wr1",
        layer: RuleLayer::MimLocal,
        mim_entities: &[
            "DATUM_REFERENCE_MODIFIER_WITH_VALUE",
            "MEASURE_WITH_UNIT",
            "LENGTH_MEASURE_WITH_UNIT",
        ],
        dependencies: &[
            "DATUM_REFERENCE_COMPARTMENT",
            "DATUM_SYSTEM",
            "GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE",
        ],
        editions: &Ap242Edition::ALL,
        note: "WR1 requires modifier length measure > 0; resolves all modifiers sharing a mutated measure.",
    },
    RuleDescriptor {
        id: "e4_non_uniform_zone_definition_form",
        layer: RuleLayer::MimLocal,
        mim_entities: &[
            "NON_UNIFORM_ZONE_DEFINITION",
            "TOLERANCE_ZONE",
            "TOLERANCE_ZONE_FORM",
        ],
        dependencies: &["TOLERANCE_ZONE_DEFINITION"],
        editions: &[Ap242Edition::E4],
        note: "E4 MIM check on the form linked by NON_UNIFORM_ZONE_DEFINITION; writer target pending under #4954.",
    },
    RuleDescriptor {
        id: "app_id_uniqueness_and_effectivity",
        layer: RuleLayer::ArmMappedToMim,
        mim_entities: &[
            "PRODUCT",
            "DOCUMENT",
            "PRODUCT_DEFINITION_FORMATION",
            "PRODUCT_DEFINITION",
            "CONFIGURATION_EFFECTIVITY",
            "DATED_EFFECTIVITY",
        ],
        dependencies: &["PRODUCT_RELATED_PRODUCT_CATEGORY", "EFFECTIVITY"],
        editions: &Ap242Edition::ALL,
        note: "ARM-to-MIM mapping for duplicate IDs per kind, parent-scoped version/view uniqueness, and dated vs undated applicability.",
    },
    RuleDescriptor {
        id: "app_specialized_link_preservation",
        layer: RuleLayer::ArmMappedToMim,
        mim_entities: &[
            "PRODUCT_DEFINITION",
            "DOCUMENT",
            "DOCUMENT_FILE",
            "DOCUMENT_PRODUCT_EQUIVALENCE",
            "PRODUCT_RELATED_PRODUCT_CATEGORY",
        ],
        dependencies: &["PRODUCT_DEFINITION_FORMATION", "PROPERTY_DEFINITION"],
        editions: &Ap242Edition::ALL,
        note: "Detects generic object substitution at specialized part, document, information-product, and substance links.",
    },
    RuleDescriptor {
        id: "app_rule_and_software_chains",
        layer: RuleLayer::ArmMappedToMim,
        mim_entities: &[
            "RULE_SET",
            "RULE_VERSION",
            "RULE_DEFINITION",
            "SOFTWARE_PRODUCT",
            "PRODUCT_DEFINITION_FORMATION",
            "PRODUCT_DEFINITION",
            "PRODUCT_DEFINITION_RELATIONSHIP",
        ],
        dependencies: &["PRODUCT_CONTEXT"],
        editions: &Ap242Edition::ALL,
        note: "Verifies rule and software typed version/definition chains while keeping rule expressions inert.",
    },
    RuleDescriptor {
        id: "app_lifecycle_and_domain_contexts",
        layer: RuleLayer::ArmMappedToMim,
        mim_entities: &[
            "APPLICATION_CONTEXT",
            "PRODUCT_DEFINITION_CONTEXT",
            "PRODUCT_CONTEXT",
            "REPRESENTATION_CONTEXT",
        ],
        dependencies: &["PRODUCT_DEFINITION", "SHAPE_REPRESENTATION"],
        editions: &Ap242Edition::ALL,
        note: "Detects isolated primary lifecycle stage, primary domain, and nominal model stage mutations.",
    },
    RuleDescriptor {
        id: "app_occurrence_defining_view_and_usage",
        layer: RuleLayer::ArmMappedToMim,
        mim_entities: &[
            "PRODUCT_DEFINITION",
            "PRODUCT_DEFINITION_USAGE",
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
            "SPECIFIED_HIGHER_USAGE_OCCURRENCE",
            "PROMISSORY_USAGE_OCCURRENCE",
        ],
        dependencies: &["PRODUCT_DEFINITION_CONTEXT"],
        editions: &Ap242Edition::ALL,
        note: "Independently reports orphan occurrences, incompatible defining ends, and incompatible occurrence ends.",
    },
    RuleDescriptor {
        id: "app_address_person_prefix_and_feature_graph",
        layer: RuleLayer::ArmMappedToMim,
        mim_entities: &[
            "ADDRESS",
            "APPLIED_ADDRESS_ASSIGNMENT",
            "PERSON",
            "PERSON_AND_ORGANIZATION",
            "APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT",
            "PRODUCT_DEFINITION_FORMATION_RELATIONSHIP",
            "SHAPE_ASPECT_RELATIONSHIP",
        ],
        dependencies: &["ID_ATTRIBUTE", "NAME_ATTRIBUTE"],
        editions: &Ap242Edition::ALL,
        note: "Localizes unused address, unassigned person, duplicate/extra entity prefix, and cyclic feature graph with bounded traversal.",
    },
    RuleDescriptor {
        id: "app_styled_element_appearance_and_tessellation",
        layer: RuleLayer::ArmMappedToMim,
        mim_entities: &[
            "STYLED_ITEM",
            "PRESENTATION_STYLE_ASSIGNMENT",
            "INDEXED_COLOUR_MAP",
            "COLOUR_RGB_LIST",
            "COMPLEX_TRIANGULATED_SURFACE_SET",
            "TRIANGULATED_FACE",
        ],
        dependencies: &["TESSELLATED_SHAPE_REPRESENTATION"],
        editions: &Ap242Edition::ALL,
        note: "Checks missing appearance on STYLED_ITEM separately from the coloured tessellation exception.",
    },
    RuleDescriptor {
        id: "mandatory_part_occurrence_definition_relationship",
        layer: RuleLayer::ArmMappedToMim,
        mim_entities: &[
            "PRODUCT_DEFINITION_OCCURRENCE",
            "PRODUCT_DEFINITION_OCCURRENCE_RELATIONSHIP",
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
        ],
        dependencies: &["PRODUCT_DEFINITION"],
        editions: &Ap242Edition::ALL,
        note: "Reports EmptyPopulation when no occurrence instance is reached; never silently assumes Pass.",
    },
    RuleDescriptor {
        id: "total_over_assembly_component_relationship_constraint",
        layer: RuleLayer::MimGlobal,
        mim_entities: &[
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
            "SPECIFIED_HIGHER_USAGE_OCCURRENCE",
            "MULTI_LEVEL_REFERENCE_DESIGNATOR",
            "PROMISSORY_USAGE_OCCURRENCE",
        ],
        dependencies: &["PRODUCT_DEFINITION_USAGE"],
        editions: &Ap242Edition::ALL,
        note: "Evaluates WR1-WR4 separately across upper usage, multilevel reference designator, direct usage, and promissory usage.",
    },
    RuleDescriptor {
        id: "nominal_3d_model_shape_constraint",
        layer: RuleLayer::MimGlobal,
        mim_entities: &[
            "SHAPE_REPRESENTATION",
            "ADVANCED_BREP_SHAPE_REPRESENTATION",
            "MANIFOLD_SURFACE_SHAPE_REPRESENTATION",
            "FACETED_BREP_SHAPE_REPRESENTATION",
            "TESSELLATED_SHAPE_REPRESENTATION",
        ],
        dependencies: &["PRODUCT_DEFINITION_SHAPE", "SHAPE_DEFINITION_REPRESENTATION"],
        editions: &Ap242Edition::ALL,
        note: "Checks WR2 listed types against actual MIM mapping and marks unresolved interpretations explicitly without blanket-rejecting valid B-reps or assemblies.",
    },
    RuleDescriptor {
        id: "mim_known_source_property_name_scope",
        layer: RuleLayer::MimGlobal,
        mim_entities: &[
            "PROPERTY_DEFINITION",
            "GENERAL_PROPERTY",
            "GENERAL_PROPERTY_ASSOCIATION",
            "GENERAL_PROPERTY_RELATIONSHIP",
            "NAME_SCOPE",
        ],
        dependencies: &["IDENTIFICATION_ASSIGNMENT"],
        editions: &Ap242Edition::ALL,
        note: "Direct MIM control: known-source property requires exactly 1 qualifying name scope; detects 0 and 2 independently while leaving siblings with the same display name valid.",
    },
    RuleDescriptor {
        id: "mim_duplicate_language_assignment",
        layer: RuleLayer::MimGlobal,
        mim_entities: &[
            "ATTRIBUTE_LANGUAGE_ASSIGNMENT",
            "MULTI_LANGUAGE_ATTRIBUTE_ASSIGNMENT",
        ],
        dependencies: &["LANGUAGE"],
        editions: &Ap242Edition::ALL,
        note: "Direct MIM control: detects duplicate language assignment on the same (item, attribute_name, language/class) while keeping a different item valid.",
    },
    RuleDescriptor {
        id: "mim_centre_of_mass_representation",
        layer: RuleLayer::MimGlobal,
        mim_entities: &[
            "PROPERTY_DEFINITION",
            "PROPERTY_DEFINITION_REPRESENTATION",
            "REPRESENTATION",
            "CARTESIAN_POINT",
        ],
        dependencies: &["PRODUCT_DEFINITION_SHAPE"],
        editions: &Ap242Edition::ALL,
        note: "Direct MIM control: centre-of-mass representation must contain exactly one CARTESIAN_POINT; adding a second fails without moving the first.",
    },
    RuleDescriptor {
        id: "manufacturing_operation_links",
        layer: RuleLayer::MimLocal,
        mim_entities: &[
            "ACTION",
            "EXECUTED_ACTION",
            "DIRECTED_ACTION",
            "ACTION_RELATIONSHIP",
            "ACTION_METHOD_WITH_ASSOCIATED_DOCUMENTS",
            "ACTION_PROPERTY",
            "ACTION_PROPERTY_REPRESENTATION",
        ],
        dependencies: &[
            "DOCUMENT",
            "APPLIED_ACTION_ASSIGNMENT",
            "APPLIED_ORGANIZATION_ASSIGNMENT",
            "APPLIED_PERSON_AND_ORGANIZATION_ASSIGNMENT",
        ],
        editions: &Ap242Edition::ALL,
        note: "Checks operation-to-document resolution, scoped inspection observations, and cycles restricted strictly to declared precedence edges.",
    },
    RuleDescriptor {
        id: "task_method_graph_constraints",
        layer: RuleLayer::MimLocal,
        mim_entities: &[
            "TASK_METHOD",
            "TASK_METHOD_VERSION",
            "TASK_INVOCATION",
            "TASK_ELEMENT",
            "TASK_ELEMENT_SEQUENCE",
            "DECISION_POINT",
            "LOOPING_ELEMENT",
            "EXIT_LOOP",
            "CONCURRENT_TASK_ELEMENT",
        ],
        dependencies: &["ACTION_METHOD_RELATIONSHIP", "TASK_ELEMENT_RELATIONSHIP"],
        editions: &Ap242Edition::ALL,
        note: "E4-only usable task-method graph; keeps legal LOOPING_ELEMENT distinct from precedence cycles and reports missing EXIT_LOOP or TASK_METHOD_VERSION links.",
    },
    RuleDescriptor {
        id: "design_recipe_separation",
        layer: RuleLayer::MimLocal,
        mim_entities: &[
            "PROCEDURAL_SHAPE_REPRESENTATION",
            "PROCEDURAL_SHAPE_REPRESENTATION_SEQUENCE",
            "EXPLICIT_CONSTRAINT",
            "VARIATIONAL_CURRENT_REPRESENTATION_RELATIONSHIP",
        ],
        dependencies: &[
            "MEASURE_REPRESENTATION_ITEM",
            "DESCRIPTIVE_REPRESENTATION_ITEM",
            "SHAPE_ASPECT",
            "PRODUCT_DEFINITION_SHAPE",
        ],
        editions: &Ap242Edition::ALL,
        note: "Validates separation of authored design recipes from evaluated shapes, constraint roles, sequence order, inert unsupported expressions, stale pairings, missing operation refs, and broken PMI attachments.",
    },
    RuleDescriptor {
        id: "configuration_control_and_effectivity",
        layer: RuleLayer::MimLocal,
        mim_entities: &[
            "CONFIGURATION_ITEM",
            "CONFIGURATION_DESIGN",
            "SERIAL_NUMBERED_EFFECTIVITY",
            "APPLIED_EFFECTIVITY_ASSIGNMENT",
            "APPLIED_SECURITY_CLASSIFICATION_ASSIGNMENT",
            "INTERFACE_CONNECTOR_DESIGN",
            "INTERFACE_CONNECTOR_DESIGN_TO_PLANNED",
            "INTERFACE_CONNECTOR_DESIGN_TO_REALIZED",
            "APPLIED_QUALIFICATION_TYPE_ASSIGNMENT",
            "APPLIED_APPROVAL_ASSIGNMENT",
            "RISK_CONSEQUENCE",
        ],
        dependencies: &[
            "PRODUCT",
            "PRODUCT_DEFINITION_FORMATION",
            "PRODUCT_DEFINITION",
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
            "EXECUTED_ACTION",
            "PERSON",
        ],
        editions: &Ap242Edition::ALL,
        note: "Validates serial-number effectivity ambiguity/missing targets, scoped security classifications, interface connector same-product links, E4 qualifications, approval target types, and scoped risk consequences without a source sidecar.",
    },
    RuleDescriptor {
        id: "kinematic_and_assembly_constraints",
        layer: RuleLayer::MimLocal,
        mim_entities: &[
            "KINEMATIC_LINK",
            "KINEMATIC_JOINT",
            "REVOLUTE_PAIR",
            "PRISMATIC_PAIR",
            "CYLINDRICAL_PAIR",
            "SPHERICAL_PAIR",
            "PLANAR_PAIR",
            "UNIVERSAL_PAIR",
            "SCREW_PAIR",
            "GEAR_PAIR",
            "RACK_AND_PINION_PAIR",
            "LOW_ORDER_KINEMATIC_PAIR_WITH_MOTION_COUPLING",
            "HIGH_ORDER_KINEMATIC_PAIR",
            "FULLY_CONSTRAINED_PAIR",
            "KINEMATIC_LOOP",
            "MECHANISM_STATE_REPRESENTATION",
            "LINK_MOTION_RELATIONSHIP",
            "INTERPOLATED_CONFIGURATION_SEQUENCE",
            "ASSEMBLY_GEOMETRIC_CONSTRAINT",
            "SURFACE_DISTANCE_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
            "ANGLE_ASSEMBLY_CONSTRAINT_WITH_DIMENSION",
        ],
        dependencies: &[
            "AXIS2_PLACEMENT_3D",
            "CARTESIAN_POINT",
            "DIRECTION",
            "ITEM_DEFINED_TRANSFORMATION",
            "SI_UNIT",
            "CONVERSION_BASED_UNIT",
        ],
        editions: &Ap242Edition::ALL,
        note: "Validates assembly mating constraints, kinematic joint endpoints, attachment frames, explicit units, couplings, closed loops, poses, and time-indexed motion without a source sidecar.",
    },
    RuleDescriptor {
        id: "electrical_wire_harness",
        layer: RuleLayer::MimLocal,
        mim_entities: &[
            "HARNESS_SEGMENT",
            "CABLE_SEGMENT",
            "HARNESS_ASSEMBLY",
            "ELECTRICAL_CONTEXT",
            "CONNECTOR_OCCURRENCE",
            "CONNECTOR_TERMINAL",
            "TERMINAL_OCCURRENCE",
            "ROUTING_CURVE",
            "WIRE",
            "SLEEVE",
            "PROTECTIVE_COVERING",
            "GROUP",
        ],
        dependencies: &[
            "AXIS2_PLACEMENT_3D",
            "CARTESIAN_POINT",
            "POLYLINE",
            "DESCRIPTIVE_REPRESENTATION_ITEM",
            "REPRESENTATION",
        ],
        editions: &Ap242Edition::ALL,
        note: "Validates electrical wire harness connector occurrences, contact/pin resolution and duplicate local IDs, physical route segment references, cut-length bounds, and groupings without a source sidecar.",
    },
    RuleDescriptor {
        id: "additive_manufacturing_build_setup",
        layer: RuleLayer::MimLocal,
        mim_entities: &[
            "ADDITIVE_MANUFACTURING_SETUP",
            "ADDITIVE_MANUFACTURING_SETUP_RELATIONSHIP",
            "ADDITIVE_MANUFACTURING_BUILD_PLATE_RELATIONSHIP",
            "ADDITIVE_MANUFACTURING_SETUP_WORKPIECE_RELATIONSHIP",
            "ADDITIVE_MANUFACTURING_SUPPORT_STRUCTURE_GEOMETRY_RELATIONSHIP",
            "ADDITIVE_MANUFACTURING_FEATURE",
        ],
        dependencies: &[
            "AXIS2_PLACEMENT_3D",
            "CARTESIAN_POINT",
            "DIRECTION",
            "DESCRIPTIVE_REPRESENTATION_ITEM",
            "REPRESENTATION",
        ],
        editions: &Ap242Edition::ALL,
        note: "Validates AP242 Edition 3/4 additive manufacturing build setup legality across E1..E4, placement target resolution, support target ambiguity, shape-role separation, and process-resource separation without a source sidecar.",
    },
    RuleDescriptor {
        id: "laminate_stack_and_instructions",
        layer: RuleLayer::MimLocal,
        mim_entities: &[
            "LAMINATE_TABLE",
            "PART_LAMINATE_TABLE",
            "PLY_LAMINATE_TABLE",
            "COMPOSITE_ASSEMBLY_TABLE",
            "PLY_LAMINATE_SEQUENCE_DEFINITION",
            "COMPOSITE_ASSEMBLY_SEQUENCE_DEFINITION",
            "ZONE_STRUCTURAL_MAKEUP",
            "THICKNESS_LAMINATE_TABLE",
            "POINT_ZONE_GIVEN_BY_POINT",
            "GUIDE_CURVE",
            "FIBRE_ORIENTATION_TOLERANCE_REGION",
        ],
        dependencies: &[
            "PRODUCT",
            "PRODUCT_DEFINITION",
            "PRODUCT_DEFINITION_FORMATION",
            "NEXT_ASSEMBLY_USAGE_OCCURRENCE",
            "CARTESIAN_POINT",
            "DESCRIPTIVE_REPRESENTATION_ITEM",
            "REPRESENTATION",
        ],
        editions: &Ap242Edition::ALL,
        note: "Validates composite laminate stacks, per-layer material and local orientation frame presence, validation properties, and AP242 E4 point/line/area composite instruction legality and target resolution without a source sidecar.",
    },
];

pub(crate) fn catalog_info_for(edition: Ap242Edition) -> EditionCatalogInfo {
    let mut local_constraints_tracked: usize = 0;
    let mut global_rules_tracked: usize = 0;
    let mut dependency_edges_tracked: usize = 0;
    for descriptor in RULE_CATALOG {
        if !descriptor.editions.contains(&edition) {
            continue;
        }
        match descriptor.layer {
            RuleLayer::MimLocal => {
                local_constraints_tracked = local_constraints_tracked
                    .checked_add(1)
                    .unwrap_or(local_constraints_tracked);
            }
            RuleLayer::MimGlobal | RuleLayer::ArmMappedToMim => {
                global_rules_tracked = global_rules_tracked
                    .checked_add(1)
                    .unwrap_or(global_rules_tracked);
            }
        }
        dependency_edges_tracked = dependency_edges_tracked
            .checked_add(descriptor.dependencies.len())
            .unwrap_or(dependency_edges_tracked);
    }
    EditionCatalogInfo {
        edition,
        schema_revision: edition.schema_revision(),
        global_rule_count: edition.global_rule_count(),
        local_constraints_tracked,
        global_rules_tracked,
        dependency_edges_tracked,
        writer_status: edition.writer_status_note(),
        equivalence_note: EQUIVALENCE_NOTE,
    }
}

/// Resource bounds for offline validation traversal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TraversalBudget {
    pub(crate) max_depth: usize,
    pub(crate) max_visits: usize,
}

impl Default for TraversalBudget {
    fn default() -> Self {
        Self {
            max_depth: 64,
            max_visits: 4096,
        }
    }
}

/// Request metadata identifying the source and requested target independently
/// from the emitted `FILE_SCHEMA` declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValidationRequest {
    pub(crate) source: String,
    pub(crate) requested_target: Option<String>,
    pub(crate) budget: TraversalBudget,
}

impl ValidationRequest {
    pub(crate) fn new(source: impl Into<String>, requested_target: Option<&str>) -> Self {
        Self {
            source: source.into(),
            requested_target: requested_target.map(str::to_owned),
            budget: TraversalBudget::default(),
        }
    }
}

/// One independent validation finding carrying full provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValidationFinding {
    pub(crate) source: String,
    pub(crate) requested_target: Option<String>,
    pub(crate) declared_target: Option<String>,
    pub(crate) validator: String,
    pub(crate) schema_revision: String,
    pub(crate) applicable_rule: String,
    pub(crate) affected_instance_path: String,
    pub(crate) result: RuleOutcome,
    pub(crate) detail: String,
}

/// Complete offline validation report for one Part 21 byte buffer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ValidationReport {
    pub(crate) source: String,
    pub(crate) requested_target: Option<String>,
    pub(crate) declared_target: Option<String>,
    pub(crate) selected_edition: Option<Ap242Edition>,
    pub(crate) validator: String,
    pub(crate) schema_revision: String,
    pub(crate) catalog: Option<EditionCatalogInfo>,
    pub(crate) findings: Vec<ValidationFinding>,
}

impl ValidationReport {
    pub(crate) fn findings_for(&self, rule_prefix: &str) -> Vec<&ValidationFinding> {
        self.findings
            .iter()
            .filter(|finding| finding.applicable_rule.starts_with(rule_prefix))
            .collect()
    }

    pub(crate) fn failures(&self) -> Vec<&ValidationFinding> {
        self.findings
            .iter()
            .filter(|finding| finding.result == RuleOutcome::Fail)
            .collect()
    }

    pub(crate) fn failures_for(&self, rule_prefix: &str) -> Vec<&ValidationFinding> {
        self.findings
            .iter()
            .filter(|finding| {
                finding.result == RuleOutcome::Fail
                    && finding.applicable_rule.starts_with(rule_prefix)
            })
            .collect()
    }

    pub(crate) fn has_failure(&self, rule_prefix: &str) -> bool {
        self.findings.iter().any(|finding| {
            finding.result == RuleOutcome::Fail && finding.applicable_rule.starts_with(rule_prefix)
        })
    }

    pub(crate) fn outcomes_for(&self, rule_prefix: &str) -> Vec<RuleOutcome> {
        self.findings_for(rule_prefix)
            .into_iter()
            .map(|finding| finding.result)
            .collect()
    }
}

pub(crate) const VALIDATOR_NAME: &str = "cadmpeg-step-ap242-part21-validator/1";

/// Validate raw Part 21 STEP bytes directly against the edition declared in
/// `FILE_SCHEMA`, with zero source sidecar and zero CADIR round trip.
pub(crate) fn validate_part21_bytes(bytes: &[u8], request: &ValidationRequest) -> ValidationReport {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let Ok((ctx, _)) = DecodeContext::from_root_bytes(bytes, &arena, &policy) else {
        return unsupported_report(
            request,
            None,
            None,
            "input exceeds offline validation policy bounds",
        );
    };
    let Ok((exchange, diagnostics)) = parse::parse(bytes, &ctx) else {
        return unsupported_report(
            request,
            None,
            None,
            "input is not a parseable ISO 10303-21 Part 21 exchange",
        );
    };
    validate_exchange(bytes, &exchange, &diagnostics, request, &ctx)
}

fn unsupported_report(
    request: &ValidationRequest,
    declared_target: Option<String>,
    selected_edition: Option<Ap242Edition>,
    reason: &str,
) -> ValidationReport {
    let schema_revision = selected_edition
        .map_or("unresolved", Ap242Edition::schema_revision)
        .to_owned();
    let finding = ValidationFinding {
        source: request.source.clone(),
        requested_target: request.requested_target.clone(),
        declared_target: declared_target.clone(),
        validator: VALIDATOR_NAME.to_owned(),
        schema_revision: schema_revision.clone(),
        applicable_rule: "file_schema_edition_selection".to_owned(),
        affected_instance_path: "HEADER/FILE_SCHEMA".to_owned(),
        result: RuleOutcome::Unsupported,
        detail: reason.to_owned(),
    };
    ValidationReport {
        source: request.source.clone(),
        requested_target: request.requested_target.clone(),
        declared_target,
        selected_edition,
        validator: VALIDATOR_NAME.to_owned(),
        schema_revision,
        catalog: selected_edition.map(catalog_info_for),
        findings: vec![finding],
    }
}

fn validate_exchange(
    input: &[u8],
    exchange: &Exchange,
    diagnostics: &[ParseDiagnostic],
    request: &ValidationRequest,
    _ctx: &DecodeContext<'_>,
) -> ValidationReport {
    let declared_target = exchange.schema_identifiers().next().map(str::to_owned);
    let selected_edition = exchange
        .primary_schema_object_identifier()
        .as_deref()
        .and_then(Ap242Edition::from_oid);
    let Some(edition) = selected_edition else {
        let detail = match &declared_target {
            Some(schema) => format!(
                "FILE_SCHEMA '{schema}' does not declare a recognized AP242 edition OID; refusing to infer rules from source edition or reader fallback"
            ),
            None => "FILE_SCHEMA is missing; refusing to infer AP242 edition rules".to_owned(),
        };
        return unsupported_report(request, declared_target, None, &detail);
    };

    let catalog = catalog_info_for(edition);
    let mut emitter = FindingEmitter {
        request,
        declared_target: declared_target.clone(),
        edition,
        findings: Vec::new(),
    };

    // Surface parser recovery omissions and given-up statements (e.g., dangling
    // references) explicitly so broken links are never silently dropped before
    // rule evaluation.
    for diag in diagnostics {
        if matches!(
            diag.kind,
            ParseDiagnosticKind::RecordOmitted | ParseDiagnosticKind::SectionEntryOmitted
        ) {
            emitter.emit(
                "part21_record_integrity",
                format!("byte#{}", diag.offset),
                RuleOutcome::Fail,
                format!("Part 21 parser omitted record: {}", diag.message),
            );
        }
    }
    for statement in exchange.given_up() {
        let message = match &statement.cause {
            GiveUpCause::Syntax(msg)
            | GiveUpCause::Unrepresentable(msg)
            | GiveUpCause::Content(_, msg) => msg.as_str(),
            GiveUpCause::Resource(_) => "resource limit exceeded while parsing statement",
        };
        emitter.emit(
            "part21_record_integrity",
            format!("byte#{}", statement.span.start),
            RuleOutcome::Fail,
            format!(
                "Part 21 parser gave up {} statement: {message}",
                statement.kind
            ),
        );
    }

    // Edition-scoped checks (consistent_uncertainty, GDT IDs, geometric links,
    // shared measure WR1, and E4 non-uniform zone definition).
    edition_checks::check_consistent_uncertainty(exchange, &mut emitter);
    edition_checks::check_unique_gdt_element_id_constraint(exchange, &mut emitter);
    edition_checks::check_geometric_links(exchange, edition, &mut emitter);
    edition_checks::check_datum_modifier_shared_measures(exchange, &mut emitter);
    edition_checks::check_e4_non_uniform_zone_definition(exchange, edition, &mut emitter);
    edition_checks::check_locally_refined_splines(exchange, edition, &mut emitter);
    edition_checks::check_manufacturing_operation_links(input, exchange, edition, &mut emitter);
    edition_checks::check_task_method_graph_constraints(input, exchange, edition, &mut emitter);
    edition_checks::check_design_recipe_separation(input, exchange, edition, &mut emitter);
    edition_checks::check_configuration_control_and_effectivity(
        input,
        exchange,
        edition,
        &mut emitter,
    );
    edition_checks::check_kinematic_and_assembly_constraints(
        input,
        exchange,
        edition,
        &mut emitter,
    );
    edition_checks::check_electrical_wire_harness(input, exchange, edition, &mut emitter);
    edition_checks::check_additive_manufacturing_build_setup(
        input,
        exchange,
        edition,
        &mut emitter,
    );
    edition_checks::check_laminate_stack_and_instructions(input, exchange, edition, &mut emitter);

    // Seven grouped application-level relationship checks on MIM populations.
    relationship_checks::check_id_uniqueness_and_effectivity(exchange, &mut emitter);
    relationship_checks::check_specialized_links(exchange, &mut emitter);
    relationship_checks::check_rule_and_software_chains(exchange, &mut emitter);
    relationship_checks::check_lifecycle_and_domain_contexts(exchange, &mut emitter);
    relationship_checks::check_occurrence_defining_view_and_usage(exchange, &mut emitter);
    relationship_checks::check_address_person_prefix_and_feature_graph(exchange, &mut emitter);
    relationship_checks::check_styled_element_appearance(exchange, &mut emitter);

    // Careful conditions and direct MIM controls.
    controls_and_careful::check_mandatory_part_occurrence(exchange, &mut emitter);
    controls_and_careful::check_total_over_assembly_component(exchange, &mut emitter);
    controls_and_careful::check_nominal_3d_model_shape_wr2(exchange, &mut emitter);
    controls_and_careful::check_known_source_property_name_scope(exchange, &mut emitter);
    controls_and_careful::check_duplicate_language_assignment(exchange, &mut emitter);
    controls_and_careful::check_centre_of_mass_representation(exchange, &mut emitter);

    // Deterministic ordering independent of record order in the input file.
    emitter.findings.sort_by(|left, right| {
        (
            left.applicable_rule.as_str(),
            outcome_rank(left.result),
            left.affected_instance_path.as_str(),
            left.detail.as_str(),
        )
            .cmp(&(
                right.applicable_rule.as_str(),
                outcome_rank(right.result),
                right.affected_instance_path.as_str(),
                right.detail.as_str(),
            ))
    });

    ValidationReport {
        source: request.source.clone(),
        requested_target: request.requested_target.clone(),
        declared_target,
        selected_edition: Some(edition),
        validator: VALIDATOR_NAME.to_owned(),
        schema_revision: edition.schema_revision().to_owned(),
        catalog: Some(catalog),
        findings: emitter.findings,
    }
}

const fn outcome_rank(outcome: RuleOutcome) -> u8 {
    match outcome {
        RuleOutcome::Fail => 0,
        RuleOutcome::Unsupported => 1,
        RuleOutcome::Unevaluated => 2,
        RuleOutcome::EmptyPopulation => 3,
        RuleOutcome::Pass => 4,
    }
}

pub(super) struct FindingEmitter<'a> {
    pub(super) request: &'a ValidationRequest,
    pub(super) declared_target: Option<String>,
    pub(super) edition: Ap242Edition,
    pub(super) findings: Vec<ValidationFinding>,
}

impl FindingEmitter<'_> {
    pub(super) fn emit(
        &mut self,
        rule: &str,
        instance_path: impl Into<String>,
        result: RuleOutcome,
        detail: impl Into<String>,
    ) {
        self.findings.push(ValidationFinding {
            source: self.request.source.clone(),
            requested_target: self.request.requested_target.clone(),
            declared_target: self.declared_target.clone(),
            validator: VALIDATOR_NAME.to_owned(),
            schema_revision: self.edition.schema_revision().to_owned(),
            applicable_rule: format!("{}::{rule}", self.edition.label()),
            affected_instance_path: instance_path.into(),
            result,
            detail: detail.into(),
        });
    }

    pub(super) fn budget(&self) -> TraversalBudget {
        self.request.budget
    }
}

pub(super) fn decode_str(exchange: &Exchange, value: &Value) -> Option<String> {
    match value {
        Value::String(bytes) => exchange.decode_string(bytes).ok(),
        _ => None,
    }
}

pub(super) fn param<'a>(record: &'a RawRecord, entity: &str, index: usize) -> Option<&'a Value> {
    record
        .partial(entity)
        .and_then(|partial| partial.parameters.get(index))
}

pub(super) fn str_param(
    exchange: &Exchange,
    record: &RawRecord,
    entity: &str,
    index: usize,
) -> Option<String> {
    param(record, entity, index).and_then(|value| decode_str(exchange, value))
}

pub(super) fn ref_param(record: &RawRecord, entity: &str, index: usize) -> Option<u64> {
    param(record, entity, index).and_then(ValueExt::reference)
}

pub(super) fn ref_list_param(record: &RawRecord, entity: &str, index: usize) -> Vec<u64> {
    param(record, entity, index)
        .and_then(ValueExt::list)
        .map(|items| items.iter().filter_map(ValueExt::reference).collect())
        .unwrap_or_default()
}

pub(super) fn record_has_any_entity(record: &RawRecord, names: &[&str]) -> bool {
    record
        .partials
        .iter()
        .any(|partial| names.contains(&partial.name.as_str()))
}

/// Collect direct `#id` references inside a parameter value, bounded by depth
/// and visit budget.
pub(super) fn collect_refs_bounded(value: &Value, budget: TraversalBudget) -> BTreeSet<u64> {
    let mut out = BTreeSet::new();
    let mut stack = vec![(value, 0usize)];
    let mut visits = 0usize;
    while let Some((current, depth)) = stack.pop() {
        if visits >= budget.max_visits || depth > budget.max_depth {
            break;
        }
        visits = match visits.checked_add(1) {
            Some(next) => next,
            None => break,
        };
        match current {
            Value::Reference(id) => {
                out.insert(*id);
            }
            Value::List(values) => {
                if let Some(next_depth) = depth.checked_add(1) {
                    for item in values {
                        stack.push((item, next_depth));
                    }
                }
            }
            Value::Typed(_, inner) => {
                if let Some(next_depth) = depth.checked_add(1) {
                    stack.push((inner.as_ref(), next_depth));
                }
            }
            _ => {}
        }
    }
    out
}

/// Format a stable, renumber-friendly instance path using an entity kind and
/// record ID.
pub(super) fn path_of(entity: &str, id: u64) -> String {
    format!("{entity}#{id}")
}

/// Resolve every record ID belonging to a given entity name in ascending order.
pub(super) fn sorted_entity_ids(exchange: &Exchange, name: &str) -> Vec<u64> {
    let mut ids: Vec<u64> = exchange.entities(name).map(|(id, _)| id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// Helper to read a numeric value possibly wrapped in a typed SELECT/DEFINED
/// type such as `POSITIVE_LENGTH_MEASURE(0.25)` or `LENGTH_MEASURE(0.25)`.
pub(super) fn typed_number_param(value: &Value) -> Option<f64> {
    value.typed_number()
}
