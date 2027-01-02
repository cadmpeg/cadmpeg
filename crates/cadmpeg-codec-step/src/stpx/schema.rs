// SPDX-License-Identifier: Apache-2.0
//! Pinned offline schema catalog, content-model validator, and Schematron-style
//! rule evaluator for AP242 BO-Model XML (ISO/TS 10303-3001) and Domain Model
//! XML (ISO/TS 10303-4442).
//!
//! No external network access is performed. Missing schema resources or
//! imports leave validation explicitly reported as unavailable.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

#[cfg(test)]
use std::collections::BTreeMap;
#[cfg(test)]
use std::collections::BTreeSet;

#[cfg(test)]
use roxmltree::{Document, Node};

#[cfg(test)]
use super::xml;
use crate::options::Ap242XmlSchemaVersion;

/// Canonical ISO/TS 10303-3000 Ed.1 and Ed.2 common schema imports referenced
/// by BO-Model Ed.1/Ed.2 and Domain Model Ed.2/Ed.3.
#[cfg(test)]
pub(super) const COMMON_ED1_IMPORT_NS: &str =
    "http://standards.iso.org/iso/ts/10303/-3000/-ed-1/tech/xml-schema/common";
#[cfg(test)]
pub(super) const COMMON_ED1_SCHEMA_LOCATION: &str =
    "http://standards.iso.org/iso/ts/10303/-3000/-ed-1/tech/xml-schema/common/common.xsd";
#[cfg(not(test))]
const COMMON_ED1_SCHEMA_LOCATION: &str =
    "http://standards.iso.org/iso/ts/10303/-3000/-ed-1/tech/xml-schema/common/common.xsd";
#[cfg(test)]
pub(super) const COMMON_ED2_IMPORT_NS: &str =
    "http://standards.iso.org/iso/ts/10303/-3000/-ed-2/tech/xml-schema/common";
#[cfg(test)]
pub(super) const COMMON_ED2_SCHEMA_LOCATION: &str =
    "http://standards.iso.org/iso/ts/10303/-3000/-ed-2/tech/xml-schema/common/common.xsd";
#[cfg(not(test))]
const COMMON_ED2_SCHEMA_LOCATION: &str =
    "http://standards.iso.org/iso/ts/10303/-3000/-ed-2/tech/xml-schema/common/common.xsd";

/// Total pattern count in ISO/TS 10303-4442 Ed.5 N11494 `DomainModel.sch`.
#[cfg(test)]
pub(super) const DM_ED5_SCHEMATRON_TOTAL_PATTERNS: usize = 2501;

/// Pinned metadata for one schema import dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SchemaImport {
    #[cfg(test)]
    pub(super) namespace: &'static str,
    pub(super) schema_location: &'static str,
}

/// Pinned edition specification derived from the published ISO/TS 10303-3001
/// and ISO/TS 10303-4442 XML Schema documents.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SchemaSpec {
    #[cfg(test)]
    pub(super) version: Ap242XmlSchemaVersion,
    pub(super) schema_resource: &'static str,
    #[cfg(test)]
    pub(super) target_namespace: &'static str,
    pub(super) imports: &'static [SchemaImport],
    #[cfg(test)]
    pub(super) container_elements: &'static [&'static str],
    pub(super) supports_semantic_pmi: bool,
    #[cfg(test)]
    pub(super) named_pmi_types: &'static [&'static str],
}

const COMMON_ED1_IMPORTS: &[SchemaImport] = &[SchemaImport {
    #[cfg(test)]
    namespace: COMMON_ED1_IMPORT_NS,
    schema_location: COMMON_ED1_SCHEMA_LOCATION,
}];

const COMMON_ED2_IMPORTS: &[SchemaImport] = &[SchemaImport {
    #[cfg(test)]
    namespace: COMMON_ED2_IMPORT_NS,
    schema_location: COMMON_ED2_SCHEMA_LOCATION,
}];

const NO_IMPORTS: &[SchemaImport] = &[];
#[cfg(test)]
const NO_TYPES: &[&str] = &[];

/// Pinned `AP242DataContainer` element names in ISO/TS 10303-3001 Ed.1.
#[cfg(test)]
const BOM_ED1_CONTAINER_ELEMENTS: &[&str] = &[
    "Activity",
    "ActivityMethod",
    "Address",
    "AlternativeSolution",
    "ApplicationDomain",
    "Approval",
    "Breakdown",
    "BreakdownElement",
    "Certification",
    "Class",
    "Classification",
    "ComponentPlacement",
    "ConfiguredAssemblyEffectivity",
    "Contract",
    "CreationProperty",
    "DataEnvironment",
    "DeltaChange",
    "Document",
    "Effectivity",
    "EvaluatedCharacteristic",
    "Event",
    "ExchangeContext",
    "ExchangeContextClassLibrary",
    "ExternalClass",
    "ExternalClassSystem",
    "ExternalOwlClass",
    "ExternalOwlObject",
    "ExternalPropertyDefinition",
    "ExternalTypeQualifier",
    "ExternalUnit",
    "File",
    "FormatProperty",
    "FunctionalBreakdownElementViewAssociation",
    "GeometricCoordinateSpace",
    "GeometricRepresentation",
    "IndividualPart",
    "InformationRight",
    "InformationUsageRight",
    "KinematicLinkToOccurrenceAssociation",
    "KinematicMechanismAssociation",
    "LifeCycleStage",
    "Market",
    "MeasureQualification",
    "MotionModelAssociation",
    "NumericalContext",
    "OccurrencePlacement",
    "Organization",
    "OrganizationInContract",
    "Part",
    "PartToIndividualPartAssociation",
    "PartVersionToIndividualPartVersionAssociation",
    "PartViewToIndividualPartViewAssociation",
    "Person",
    "PersonInOrganization",
    "PlyOrientationAngle",
    "PlyShape",
    "PreDefinedTypeQualifier",
    "PrecisionQualifier",
    "ProcessOperationDefinition",
    "ProcessPlan",
    "ProductConcept",
    "ProductConfiguration",
    "ProductDesignAssociation",
    "Project",
    "PropertyDefinition",
    "Proxy",
    "ReinforcementOrientationBasis",
    "Requirement",
    "RetentionPeriod",
    "SecurityClassification",
    "ShapeElement",
    "Specification",
    "SpecificationCategory",
    "SpecificationInclusion",
    "StockMaterial",
    "UncertaintyQualifier",
    "Unit",
    "ViewContext",
    "WorkOrder",
    "WorkRequest",
];

/// Pinned `AP242DataContainer` element names in ISO/TS 10303-3001 Ed.2.
#[cfg(test)]
const BOM_ED2_CONTAINER_ELEMENTS: &[&str] = &[
    "Activity",
    "ActivityMethod",
    "Address",
    "AlternativeSolution",
    "ApplicationDomain",
    "Approval",
    "Breakdown",
    "BreakdownElement",
    "Certification",
    "Class",
    "Classification",
    "ComponentPlacement",
    "ConfiguredAssemblyEffectivity",
    "Contract",
    "CreationProperty",
    "DataEnvironment",
    "DeltaChange",
    "Document",
    "Effectivity",
    "EvaluatedCharacteristic",
    "Event",
    "ExchangeContext",
    "ExchangeContextClassLibrary",
    "ExternalClass",
    "ExternalClassSystem",
    "ExternalOwlClass",
    "ExternalOwlObject",
    "ExternalPropertyDefinition",
    "ExternalTypeQualifier",
    "ExternalUnit",
    "File",
    "FormatProperty",
    "FunctionalBreakdownElementViewAssociation",
    "IndividualPart",
    "InformationRight",
    "InformationUsageRight",
    "LifeCycleStage",
    "Market",
    "MeasureQualification",
    "MotionModelAssociation",
    "NumericalContext",
    "OccurrencePlacement",
    "Organization",
    "OrganizationInContract",
    "Part",
    "PartToIndividualPartAssociation",
    "PartVersionToIndividualPartVersionAssociation",
    "PartViewToIndividualPartViewAssociation",
    "Person",
    "PersonInOrganization",
    "PlyOrientationAngle",
    "PlyShape",
    "PreDefinedTypeQualifier",
    "PrecisionQualifier",
    "ProcessOperationDefinition",
    "ProcessPlan",
    "ProductConcept",
    "ProductConfiguration",
    "ProductDesignAssociation",
    "Project",
    "PropertyDefinition",
    "Proxy",
    "ReinforcementOrientationBasis",
    "RepresentationContext",
    "Requirement",
    "RetentionPeriod",
    "SecurityClassification",
    "Specification",
    "SpecificationCategory",
    "SpecificationInclusion",
    "StockMaterial",
    "UncertaintyQualifier",
    "Unit",
    "ViewContext",
    "WorkOrder",
    "WorkRequest",
];

/// Pinned `AP242DataContainer` element names in ISO/TS 10303-4442 Ed.2.
#[cfg(test)]
const DM_ED2_CONTAINER_ELEMENTS: &[&str] = &[
    "Activity",
    "ActivityMethod",
    "Address",
    "AlternativeSolution",
    "Analysis",
    "AnalysisRepresentationContext",
    "ApplicationDomain",
    "Approval",
    "Breakdown",
    "BreakdownElement",
    "Certification",
    "Class",
    "Classification",
    "ComponentPlacement",
    "Contract",
    "CreationProperty",
    "DataEnvironment",
    "DeltaChange",
    "Document",
    "Effectivity",
    "Envelope",
    "EvaluatedCharacteristic",
    "EvaluatedRequirement",
    "Event",
    "Evidence",
    "ExchangeContext",
    "ExternalClassSystem",
    "ExternalOwlClass",
    "ExternalOwlObject",
    "ExternalTypeQualifier",
    "ExternalUnit",
    "File",
    "FormatProperty",
    "FunctionalBreakdownElementViewAssociation",
    "IndividualPart",
    "InformationRight",
    "InformationUsageRight",
    "InterfaceConnector",
    "InterfaceSpecification",
    "LifeCycleStage",
    "Market",
    "MeasureQualification",
    "Message",
    "NumericalContext",
    "OccurrencePlacement",
    "Organization",
    "OrganizationInContract",
    "Part",
    "PartToIndividualPartAssociation",
    "PartVersionToIndividualPartVersionAssociation",
    "PartViewToIndividualPartViewAssociation",
    "Person",
    "PersonInOrganization",
    "PlyShape",
    "PreDefinedTypeQualifier",
    "PrecisionQualifier",
    "ProcessOperationDefinition",
    "ProcessPlan",
    "ProductConcept",
    "ProductGroup",
    "Project",
    "PropertyDefinition",
    "RepresentationContext",
    "Requirement",
    "SecurityClassification",
    "ShapeFeatureDefinition",
    "SpecificationCategory",
    "SpecificationInclusion",
    "State",
    "StateDefinition",
    "StockMaterial",
    "UncertaintyQualifier",
    "Unit",
    "Validation",
    "Verification",
    "ViewContext",
    "WorkOrder",
    "WorkRequest",
];

/// Pinned `AP242DataContainer` element names in ISO/TS 10303-4442 Ed.3.
#[cfg(test)]
const DM_ED3_CONTAINER_ELEMENTS: &[&str] = &[
    "Activity",
    "ActivityMethod",
    "Address",
    "AlternativeSolution",
    "Analysis",
    "AnalysisRepresentationContext",
    "ApplicationDomain",
    "Approval",
    "Breakdown",
    "BreakdownElement",
    "Certification",
    "Class",
    "Classification",
    "ComponentPlacement",
    "Contract",
    "CreationProperty",
    "DataEnvironment",
    "DeltaChange",
    "Document",
    "Effectivity",
    "Envelope",
    "EvaluatedCharacteristic",
    "EvaluatedRequirement",
    "Event",
    "Evidence",
    "ExchangeContext",
    "ExternalClassSystem",
    "ExternalOwlClass",
    "ExternalOwlObject",
    "ExternalTypeQualifier",
    "ExternalUnit",
    "File",
    "FormatProperty",
    "FunctionalBreakdownElementViewAssociation",
    "IndividualPart",
    "InformationRight",
    "InformationUsageRight",
    "InterfaceConnector",
    "InterfaceSpecification",
    "LifeCycleStage",
    "Market",
    "MeasureQualification",
    "MeasuredCharacteristic",
    "Message",
    "NumericalContext",
    "OccurrencePlacement",
    "Organization",
    "OrganizationInContract",
    "Part",
    "PartToIndividualPartAssociation",
    "PartVersionToIndividualPartVersionAssociation",
    "PartViewToIndividualPartViewAssociation",
    "Person",
    "PersonInOrganization",
    "PlyShape",
    "PreDefinedTypeQualifier",
    "PrecisionQualifier",
    "ProcessOperationDefinition",
    "ProcessPlan",
    "ProductConcept",
    "ProductGroup",
    "Project",
    "PropertyDefinition",
    "RepresentationContext",
    "Requirement",
    "SecurityClassification",
    "ShapeFeatureDefinition",
    "SpecificationCategory",
    "SpecificationInclusion",
    "State",
    "StateDefinition",
    "StockMaterial",
    "UncertaintyQualifier",
    "Unit",
    "Validation",
    "Verification",
    "ViewContext",
    "WorkOrder",
    "WorkRequest",
];

/// Pinned `AP242DataContainer` element names in ISO/TS 10303-4442 Ed.4 and Ed.5.
#[cfg(test)]
const DM_ED5_CONTAINER_ELEMENTS: &[&str] = &[
    "Activity",
    "ActivityMethod",
    "Address",
    "AlternativeSolution",
    "Analysis",
    "AnalysisRepresentationContext",
    "ApplicationDomain",
    "Approval",
    "Breakdown",
    "BreakdownElement",
    "Certification",
    "Class",
    "Classification",
    "ComponentPlacement",
    "Contract",
    "CreationProperty",
    "CurveAppearance",
    "DataEnvironment",
    "DeltaChange",
    "Document",
    "Effectivity",
    "Envelope",
    "EvaluatedCharacteristic",
    "EvaluatedRequirement",
    "Event",
    "Evidence",
    "ExchangeContext",
    "ExternalClassSystem",
    "ExternalOwlClass",
    "ExternalOwlObject",
    "ExternalRefBaseObject",
    "ExternalTypeQualifier",
    "ExternalUnit",
    "File",
    "FormatProperty",
    "FunctionalBreakdownElementViewAssociation",
    "GeneralDatumReference",
    "GeometricDimension",
    "GeometricTolerance",
    "IndividualPart",
    "InformationRight",
    "InformationUsageRight",
    "InterfaceConnector",
    "InterfaceSpecification",
    "LifeCycleStage",
    "Market",
    "MeasureQualification",
    "MeasuredCharacteristic",
    "Message",
    "NumericalContext",
    "Observation",
    "OccurrencePlacement",
    "Organization",
    "OrganizationInContract",
    "Part",
    "PartToIndividualPartAssociation",
    "PartVersionToIndividualPartVersionAssociation",
    "PartViewToIndividualPartViewAssociation",
    "Person",
    "PersonInOrganization",
    "PlyShape",
    "PreDefinedTypeQualifier",
    "PrecisionQualifier",
    "ProcessOperationDefinition",
    "ProcessPlan",
    "ProductConcept",
    "ProductGroup",
    "Project",
    "PropertyDefinition",
    "RepresentationContext",
    "Requirement",
    "SecurityClassification",
    "ShapeFeatureDefinition",
    "SpecificationCategory",
    "SpecificationInclusion",
    "State",
    "StateDefinition",
    "StockMaterial",
    "SurfaceAppearance",
    "TextStyle",
    "UncertaintyQualifier",
    "Unit",
    "Validation",
    "ValueFormatTypeQualifier",
    "Verification",
    "ViewContext",
    "WorkOrder",
    "WorkRequest",
];

/// Named semantic PMI types introduced in ISO/TS 10303-4442 Ed.4 / Ed.5
/// (absent from Ed.2 and Ed.3).
#[cfg(test)]
const DM_ED4_ED5_PMI_TYPES: &[&str] = &[
    "Datum",
    "DatumFeature",
    "DatumSystem",
    "DiameterSize",
    "DimensionalSize",
    "GeometricDimension",
    "GeometricTolerance",
    "PositionTolerance",
    "ToleranceZone",
];

/// Valid `DiameterTypeEnum` values in ISO/TS 10303-4442 Ed.4 and Ed.5.
#[cfg(test)]
const DIAMETER_TYPE_ENUM: &[&str] = &[
    "circular_or_cylindrical_diameter",
    "spherical_diameter",
    "toroidal_high_major_diameter",
    "toroidal_low_major_diameter",
    "toroidal_major_diameter",
    "toroidal_minor_diameter",
];

/// Valid `TolerancePrincipleTypeEnum` values in ISO/TS 10303-4442 Ed.4 and Ed.5.
#[cfg(test)]
const TOLERANCE_PRINCIPLE_ENUM: &[&str] = &["default", "envelope_requirement", "independency"];

/// Valid `ToleranceZoneTypeEnum` values in ISO/TS 10303-4442 Ed.4 and Ed.5.
#[cfg(test)]
const TOLERANCE_ZONE_TYPE_ENUM: &[&str] = &[
    "between_two_coaxial_cylinders",
    "between_two_concentric_circles",
    "between_two_equidistant_complex_lines_or_two_parallel_straight_lines",
    "between_two_equidistant_complex_surfaces_or_two_parallel_planes",
    "between_two_equidistant_curves",
    "between_two_equidistant_surfaces",
    "between_two_non_equidistant_complex_lines_or_two_non_parallel_straight_lines",
    "between_two_non_equidistant_complex_surfaces_or_two_non_parallel_planes",
    "between_two_parallel_circles_of_the_same_diameter",
    "between_two_parallel_circles_on_a_conical_surface",
    "cylindrical_or_circular",
    "non_uniform",
    "not_known",
    "spherical",
    "within_a_circle",
    "within_a_cone",
    "within_a_cylinder",
    "within_a_single_complex_surface",
    "within_a_sphere",
];

/// Header child element sequence order per ISO/TS 10303-3001 / 4442.
#[cfg(test)]
const HEADER_ORDER: &[&str] = &[
    "Name",
    "TimeStamp",
    "Author",
    "Organization",
    "PreprocessorVersion",
    "OriginatingSystem",
    "Authorization",
    "Documentation",
    "uuid5namespace",
];

/// Returns the pinned offline schema specification for `version`.
pub(super) const fn spec_for_version(version: Ap242XmlSchemaVersion) -> SchemaSpec {
    match version {
        Ap242XmlSchemaVersion::BoModelEd1 => SchemaSpec {
            #[cfg(test)]
            version,
            schema_resource:
                "https://standards.iso.org/iso/ts/10303/-3001/-ed-1/tech/xml-schema/bo_model/bom.xsd",
            #[cfg(test)]
            target_namespace: crate::encodings::BO_MODEL_ED1_NS,
            imports: COMMON_ED1_IMPORTS,
            #[cfg(test)]
            container_elements: BOM_ED1_CONTAINER_ELEMENTS,
            supports_semantic_pmi: false,
            #[cfg(test)]
            named_pmi_types: NO_TYPES,
        },
        Ap242XmlSchemaVersion::BoModelEd2 => SchemaSpec {
            #[cfg(test)]
            version,
            schema_resource:
                "https://standards.iso.org/iso/ts/10303/-3001/-ed-2/tech/xml-schema/bo_model/bom.xsd",
            #[cfg(test)]
            target_namespace: crate::encodings::BO_MODEL_ED2_NS,
            imports: COMMON_ED2_IMPORTS,
            #[cfg(test)]
            container_elements: BOM_ED2_CONTAINER_ELEMENTS,
            supports_semantic_pmi: false,
            #[cfg(test)]
            named_pmi_types: NO_TYPES,
        },
        Ap242XmlSchemaVersion::DomainModelEd1 => SchemaSpec {
            #[cfg(test)]
            version,
            schema_resource:
                "https://standards.iso.org/iso/ts/10303/-4442/ed-2/tech/xml-schema/domain_model/DomainModel.xsd",
            #[cfg(test)]
            target_namespace: crate::encodings::DOMAIN_MODEL_ED1_NS,
            imports: COMMON_ED2_IMPORTS,
            #[cfg(test)]
            container_elements: DM_ED2_CONTAINER_ELEMENTS,
            supports_semantic_pmi: false,
            #[cfg(test)]
            named_pmi_types: NO_TYPES,
        },
        Ap242XmlSchemaVersion::DomainModelEd3 => SchemaSpec {
            #[cfg(test)]
            version,
            schema_resource:
                "https://standards.iso.org/iso/ts/10303/-4442/ed-3/tech/xml-schema/domain_model/DomainModel.xsd",
            #[cfg(test)]
            target_namespace: crate::encodings::DOMAIN_MODEL_ED3_NS,
            imports: COMMON_ED2_IMPORTS,
            #[cfg(test)]
            container_elements: DM_ED3_CONTAINER_ELEMENTS,
            supports_semantic_pmi: false,
            #[cfg(test)]
            named_pmi_types: NO_TYPES,
        },
        Ap242XmlSchemaVersion::DomainModelEd4 => SchemaSpec {
            #[cfg(test)]
            version,
            schema_resource:
                "https://standards.iso.org/iso/ts/10303/-4442/ed-4/tech/xml-schema/domain_model/DomainModel.xsd",
            #[cfg(test)]
            target_namespace: crate::encodings::DOMAIN_MODEL_ED4_NS,
            imports: NO_IMPORTS,
            #[cfg(test)]
            container_elements: DM_ED5_CONTAINER_ELEMENTS,
            supports_semantic_pmi: true,
            #[cfg(test)]
            named_pmi_types: DM_ED4_ED5_PMI_TYPES,
        },
        Ap242XmlSchemaVersion::DomainModelEd5 => SchemaSpec {
            #[cfg(test)]
            version,
            schema_resource:
                "https://standards.iso.org/iso/ts/10303/-4442/ed-5/tech/xml-schema/domain_model/DomainModel.xsd",
            #[cfg(test)]
            target_namespace: crate::encodings::DOMAIN_MODEL_ED5_NS,
            imports: NO_IMPORTS,
            #[cfg(test)]
            container_elements: DM_ED5_CONTAINER_ELEMENTS,
            supports_semantic_pmi: true,
            #[cfg(test)]
            named_pmi_types: DM_ED4_ED5_PMI_TYPES,
        },
    }
}

/// Returns `true` when `version` legally defines semantic PMI types in its
/// Domain Model XSD schema.
pub(super) const fn edition_supports_semantic_pmi(version: Ap242XmlSchemaVersion) -> bool {
    spec_for_version(version).supports_semantic_pmi
}

/// Pinned offline resolver mapping canonical schema resource URIs and import
/// locations without performing network I/O.
#[cfg(test)]
#[derive(Debug, Clone)]
pub(super) struct OfflineSchemaResolver {
    available_resources: BTreeSet<&'static str>,
}

#[cfg(test)]
impl OfflineSchemaResolver {
    /// Creates a resolver containing every pinned Domain Model, BO-Model, and
    /// imported common schema resource.
    pub(super) fn new_pinned() -> Self {
        let mut available_resources = BTreeSet::new();
        for version in [
            Ap242XmlSchemaVersion::BoModelEd1,
            Ap242XmlSchemaVersion::BoModelEd2,
            Ap242XmlSchemaVersion::DomainModelEd1,
            Ap242XmlSchemaVersion::DomainModelEd3,
            Ap242XmlSchemaVersion::DomainModelEd4,
            Ap242XmlSchemaVersion::DomainModelEd5,
        ] {
            available_resources.insert(spec_for_version(version).schema_resource);
        }
        available_resources.insert(COMMON_ED1_SCHEMA_LOCATION);
        available_resources.insert(COMMON_ED2_SCHEMA_LOCATION);
        Self {
            available_resources,
        }
    }

    /// Removes one resource URI from the offline catalog so callers can verify
    /// missing-dependency handling leaves validation unavailable.
    pub(super) fn without_resource(mut self, resource: &str) -> Self {
        self.available_resources.remove(resource);
        self
    }

    /// Resolves `version` and checks that all declared schema imports exist in
    /// the pinned offline catalog.
    pub(super) fn resolve(&self, version: Ap242XmlSchemaVersion) -> SchemaResolution {
        let spec = spec_for_version(version);
        let mut missing = Vec::new();
        if !self.available_resources.contains(spec.schema_resource) {
            missing.push(spec.schema_resource.to_owned());
        }
        for imp in spec.imports {
            if !self.available_resources.contains(imp.schema_location) {
                missing.push(imp.schema_location.to_owned());
            }
        }
        if missing.is_empty() {
            SchemaResolution::Available(spec)
        } else {
            SchemaResolution::Unavailable {
                schema_resource: spec.schema_resource,
                missing_dependencies: missing,
            }
        }
    }
}

/// Outcome of resolving a schema edition and its imports offline.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SchemaResolution {
    Available(SchemaSpec),
    Unavailable {
        schema_resource: &'static str,
        missing_dependencies: Vec<String>,
    },
}

/// Content-model validation mode.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ContentModelMode {
    /// Strict XSD content-model checking matching ISO/TS 10303-4442 XSD
    /// element placement, required fields, and enum values.
    StrictXsd,
    /// Writer/package interoperability profile matching `stpx/write.rs` compact
    /// Ed.5 semantic PMI elements while still enforcing edition legality,
    /// namespace-qualified `xsi:type`, Header order, UID integrity, `DigitalFile`
    /// layout, and Ed.5 `DiameterSize/GeometryType`.
    WriterProfile,
}

/// One schema/content-model validation error.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ContentModelError {
    pub(super) element: String,
    pub(super) uid: Option<String>,
    pub(super) message: String,
}

/// Outcome of running offline schema/content-model validation.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum ValidationStatus {
    Valid,
    Invalid(Vec<ContentModelError>),
    Unavailable {
        schema_resource: &'static str,
        missing_dependencies: Vec<String>,
    },
}

/// Validates an AP242 XML document against `expected_version` using `resolver`.
#[cfg(test)]
pub(super) fn validate_content_model(
    xml_bytes: &[u8],
    expected_version: Ap242XmlSchemaVersion,
    resolver: &OfflineSchemaResolver,
    mode: ContentModelMode,
) -> ValidationStatus {
    let spec = match resolver.resolve(expected_version) {
        SchemaResolution::Available(spec) => spec,
        SchemaResolution::Unavailable {
            schema_resource,
            missing_dependencies,
        } => {
            return ValidationStatus::Unavailable {
                schema_resource,
                missing_dependencies,
            };
        }
    };

    let Ok(text) = std::str::from_utf8(xml_bytes) else {
        return ValidationStatus::Invalid(vec![ContentModelError {
            element: "<document>".to_owned(),
            uid: None,
            message: "document is not valid UTF-8".to_owned(),
        }]);
    };
    let doc = match Document::parse(text) {
        Ok(doc) => doc,
        Err(err) => {
            return ValidationStatus::Invalid(vec![ContentModelError {
                element: "<document>".to_owned(),
                uid: None,
                message: format!("XML parse error: {err}"),
            }]);
        }
    };

    let mut errors = Vec::new();
    let root = doc.root_element();
    if root.tag_name().name() != "Uos" {
        errors.push(ContentModelError {
            element: root.tag_name().name().to_owned(),
            uid: None,
            message: "root element must be Uos".to_owned(),
        });
    }
    if root.tag_name().namespace() != Some(spec.target_namespace) {
        errors.push(ContentModelError {
            element: root.tag_name().name().to_owned(),
            uid: None,
            message: format!(
                "root namespace {:?} does not match expected schema namespace {:?}",
                root.tag_name().namespace(),
                spec.target_namespace
            ),
        });
    }

    let uos_children: Vec<Node<'_, '_>> = root.children().filter(Node::is_element).collect();
    if uos_children.len() < 2 {
        errors.push(ContentModelError {
            element: "Uos".to_owned(),
            uid: None,
            message: "Uos requires Header and at least one DataContainer".to_owned(),
        });
        return ValidationStatus::Invalid(errors);
    }

    if uos_children[0].tag_name().name() == "Header" {
        validate_header(uos_children[0], &mut errors);
    } else {
        errors.push(ContentModelError {
            element: uos_children[0].tag_name().name().to_owned(),
            uid: None,
            message: "first child of Uos must be Header".to_owned(),
        });
    }

    // Check UID uniqueness and uidRef integrity across the entire document.
    let mut uids = BTreeSet::new();
    let mut refs = Vec::new();
    for node in doc.descendants().filter(Node::is_element) {
        if let Some(u) = node.attribute("uid") {
            if u.trim().is_empty() {
                errors.push(ContentModelError {
                    element: node.tag_name().name().to_owned(),
                    uid: None,
                    message: "empty uid attribute".to_owned(),
                });
            } else if !uids.insert(u.to_owned()) {
                errors.push(ContentModelError {
                    element: node.tag_name().name().to_owned(),
                    uid: Some(u.to_owned()),
                    message: format!("duplicate XML uid {u:?}"),
                });
            }
        }
        for attr in node.attributes() {
            if attr.name().ends_with("Ref") {
                refs.push((
                    node.tag_name().name().to_owned(),
                    node.attribute("uid").map(str::to_owned),
                    attr.value().to_owned(),
                ));
            }
        }
    }
    for (el_name, uid, target_uid) in refs {
        if !uids.contains(&target_uid) {
            errors.push(ContentModelError {
                element: el_name,
                uid,
                message: format!("dangling uidRef {target_uid:?}"),
            });
        }
    }

    for container in &uos_children[1..] {
        if container.tag_name().name() != "DataContainer" {
            errors.push(ContentModelError {
                element: container.tag_name().name().to_owned(),
                uid: None,
                message: "expected DataContainer element under Uos".to_owned(),
            });
            continue;
        }
        match xml::resolve_ap242_xsi_type(*container, Some(spec.target_namespace)) {
            Ok(Some("AP242DataContainer")) => {}
            Ok(Some(other)) => {
                errors.push(ContentModelError {
                    element: "DataContainer".to_owned(),
                    uid: container.attribute("uid").map(str::to_owned),
                    message: format!("unexpected DataContainer xsi:type {other:?}"),
                });
                continue;
            }
            Ok(None) => {
                errors.push(ContentModelError {
                    element: "DataContainer".to_owned(),
                    uid: container.attribute("uid").map(str::to_owned),
                    message: "DataContainer is missing xsi:type attribute".to_owned(),
                });
                continue;
            }
            Err(foreign) => {
                errors.push(ContentModelError {
                    element: "DataContainer".to_owned(),
                    uid: container.attribute("uid").map(str::to_owned),
                    message: format!(
                        "DataContainer xsi:type {:?} resolves to foreign or unbound namespace {:?}",
                        foreign.raw, foreign.namespace
                    ),
                });
                continue;
            }
        }

        validate_container_children(*container, &spec, mode, &mut errors);
    }

    if errors.is_empty() {
        ValidationStatus::Valid
    } else {
        ValidationStatus::Invalid(errors)
    }
}

#[cfg(test)]
fn validate_header(header: Node<'_, '_>, errors: &mut Vec<ContentModelError>) {
    let mut last_rank = 0usize;
    for el in header.children().filter(Node::is_element) {
        let name = el.tag_name().name();
        let Some(rank) = HEADER_ORDER.iter().position(|&expected| expected == name) else {
            errors.push(ContentModelError {
                element: name.to_owned(),
                uid: None,
                message: format!("unexpected Header child element {name}"),
            });
            continue;
        };
        if rank < last_rank {
            errors.push(ContentModelError {
                element: name.to_owned(),
                uid: None,
                message: format!("Header element {name} is out of schema sequence order"),
            });
        }
        last_rank = rank;
    }
}

#[cfg(test)]
fn validate_container_children(
    container: Node<'_, '_>,
    spec: &SchemaSpec,
    mode: ContentModelMode,
    errors: &mut Vec<ContentModelError>,
) {
    let writer_profile_pmi_roots = [
        "Datum",
        "DatumFeature",
        "DatumSystem",
        "DiameterSize",
        "PositionTolerance",
        "ShapeElement",
        "ToleranceZone",
    ];

    for el in container.children().filter(Node::is_element) {
        let name = el.tag_name().name();
        let uid = el.attribute("uid").map(str::to_owned);
        let in_schema_container = spec.container_elements.contains(&name);
        let in_writer_pmi = mode == ContentModelMode::WriterProfile
            && spec.supports_semantic_pmi
            && writer_profile_pmi_roots.contains(&name);

        if !in_schema_container && !in_writer_pmi {
            let reason = if spec.named_pmi_types.contains(&name) {
                format!(
                    "element <{name}> is a named type in {} and cannot appear directly under AP242DataContainer",
                    spec.version.version_id()
                )
            } else if DM_ED4_ED5_PMI_TYPES.contains(&name) && !spec.supports_semantic_pmi {
                format!(
                    "semantic PMI element <{name}> does not exist in {} ({})",
                    spec.version.version_id(),
                    spec.schema_resource
                )
            } else {
                format!(
                    "element <{name}> is not allowed in AP242DataContainer for {}",
                    spec.version.version_id()
                )
            };
            errors.push(ContentModelError {
                element: name.to_owned(),
                uid,
                message: reason,
            });
            continue;
        }

        let resolved_type = match xml::resolve_ap242_xsi_type(el, Some(spec.target_namespace)) {
            Ok(t) => t,
            Err(foreign) => {
                errors.push(ContentModelError {
                    element: name.to_owned(),
                    uid,
                    message: format!(
                        "element <{name}> has xsi:type {:?} bound to foreign or unbound namespace {:?}",
                        foreign.raw, foreign.namespace
                    ),
                });
                continue;
            }
        };

        let effective = resolved_type.unwrap_or(name);
        if DM_ED4_ED5_PMI_TYPES.contains(&effective) && !spec.supports_semantic_pmi {
            errors.push(ContentModelError {
                element: name.to_owned(),
                uid,
                message: format!(
                    "named type {effective:?} is not defined in {} ({})",
                    spec.version.version_id(),
                    spec.schema_resource
                ),
            });
            continue;
        }

        match name {
            "File" => validate_digital_file(el, spec, errors),
            "Part" => validate_part(el, spec, mode, errors),
            _ => {}
        }

        if spec.supports_semantic_pmi {
            match effective {
                "DiameterSize" => validate_diameter_size(el, mode, errors),
                "PositionTolerance" => validate_position_tolerance(el, mode, errors),
                "Datum" => require_child(el, "Identification", "Datum", errors),
                "DatumFeature" => require_child(el, "OfDatum", "DatumFeature", errors),
                "DatumSystem" => validate_datum_system(el, mode, errors),
                "ToleranceZone" => validate_tolerance_zone(el, mode, errors),
                _ => {}
            }
        }
    }
}

#[cfg(test)]
fn validate_digital_file(el: Node<'_, '_>, spec: &SchemaSpec, errors: &mut Vec<ContentModelError>) {
    let uid = el.attribute("uid").map(str::to_owned);
    if xml::read_id(el).is_none() {
        errors.push(ContentModelError {
            element: "File".to_owned(),
            uid: uid.clone(),
            message: "DigitalFile requires Id".to_owned(),
        });
    }
    if spec.version.is_bo_model() {
        if xml::child(el, "Locations").is_none() {
            errors.push(ContentModelError {
                element: "File".to_owned(),
                uid: uid.clone(),
                message: "BO-Model DigitalFile requires Locations/ExternalItem".to_owned(),
            });
        }
        if xml::child(el, "FileLocations").is_some() {
            errors.push(ContentModelError {
                element: "File".to_owned(),
                uid,
                message: "BO-Model DigitalFile must not contain Domain Model FileLocations"
                    .to_owned(),
            });
        }
    } else if let Some(flocs) = xml::child(el, "FileLocations") {
        let Some(fli) = xml::child(flocs, "FileLocationIdentification") else {
            errors.push(ContentModelError {
                element: "FileLocations".to_owned(),
                uid,
                message: "FileLocations requires FileLocationIdentification".to_owned(),
            });
            return;
        };
        require_child(fli, "SourceId", "FileLocationIdentification", errors);
        require_child(fli, "SourceType", "FileLocationIdentification", errors);
    } else {
        errors.push(ContentModelError {
            element: "File".to_owned(),
            uid,
            message: "Domain Model DigitalFile requires FileLocations".to_owned(),
        });
    }
}

#[cfg(test)]
fn validate_part(
    part: Node<'_, '_>,
    spec: &SchemaSpec,
    mode: ContentModelMode,
    errors: &mut Vec<ContentModelError>,
) {
    let uid = part.attribute("uid").map(str::to_owned);
    if xml::read_id(part).is_none() {
        errors.push(ContentModelError {
            element: "Part".to_owned(),
            uid: uid.clone(),
            message: "Part requires Id".to_owned(),
        });
    }
    let Some(versions) = xml::child(part, "Versions") else {
        errors.push(ContentModelError {
            element: "Part".to_owned(),
            uid,
            message: "Part requires Versions".to_owned(),
        });
        return;
    };
    for pv in xml::children(versions, "PartVersion") {
        if let Some(views) = xml::child(pv, "Views") {
            for view in xml::children(views, "PartView") {
                for rel in xml::children(view, "ViewOccurrenceRelationship") {
                    if let Err(foreign) =
                        xml::resolve_ap242_xsi_type(rel, Some(spec.target_namespace))
                    {
                        errors.push(ContentModelError {
                            element: "ViewOccurrenceRelationship".to_owned(),
                            uid: rel.attribute("uid").map(str::to_owned),
                            message: format!(
                                "xsi:type {:?} bound to foreign or unbound namespace {:?}",
                                foreign.raw, foreign.namespace
                            ),
                        });
                    }
                    if let Some(ct) = xml::child(rel, "Placement")
                        .and_then(|p| xml::child(p, "CartesianTransformation"))
                    {
                        let rot_ok = xml::child(ct, "RotationMatrix")
                            .and_then(xml::non_empty_text)
                            .is_some_and(|s| s.split_whitespace().count() == 9);
                        let tr_ok = xml::child(ct, "TranslationVector")
                            .and_then(xml::non_empty_text)
                            .is_some_and(|s| s.split_whitespace().count() == 3);
                        if !rot_ok || !tr_ok {
                            errors.push(ContentModelError {
                                element: "CartesianTransformation".to_owned(),
                                uid: ct.attribute("uid").map(str::to_owned),
                                message:
                                    "CartesianTransformation requires 9-value RotationMatrix and 3-value TranslationVector"
                                        .to_owned(),
                            });
                        }
                    }
                }
                for se in xml::children(view, "ShapeElement") {
                    let se_type = match xml::resolve_ap242_xsi_type(se, Some(spec.target_namespace))
                    {
                        Ok(t) => t.unwrap_or("ShapeElement"),
                        Err(foreign) => {
                            errors.push(ContentModelError {
                                element: "ShapeElement".to_owned(),
                                uid: se.attribute("uid").map(str::to_owned),
                                message: format!(
                                    "xsi:type {:?} bound to foreign or unbound namespace {:?}",
                                    foreign.raw, foreign.namespace
                                ),
                            });
                            continue;
                        }
                    };
                    if DM_ED4_ED5_PMI_TYPES.contains(&se_type) && !spec.supports_semantic_pmi {
                        errors.push(ContentModelError {
                            element: "ShapeElement".to_owned(),
                            uid: se.attribute("uid").map(str::to_owned),
                            message: format!(
                                "named type {se_type:?} is not defined in {}",
                                spec.version.version_id()
                            ),
                        });
                        continue;
                    }
                    if spec.supports_semantic_pmi {
                        match se_type {
                            "Datum" => require_child(se, "Identification", "Datum", errors),
                            "DatumFeature" => require_child(se, "OfDatum", "DatumFeature", errors),
                            "DatumSystem" => validate_datum_system(se, mode, errors),
                            "ToleranceZone" => validate_tolerance_zone(se, mode, errors),
                            _ => {}
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
fn validate_diameter_size(
    el: Node<'_, '_>,
    mode: ContentModelMode,
    errors: &mut Vec<ContentModelError>,
) {
    let uid = el.attribute("uid").map(str::to_owned);
    if mode == ContentModelMode::StrictXsd {
        for required in [
            "Auxiliary",
            "DimensionValue",
            "Id",
            "TheoreticalExact",
            "TolerancePrinciple",
            "IsAppliedTo",
        ] {
            require_child(el, required, "DiameterSize", errors);
        }
        if let Some(tp) = xml::child(el, "TolerancePrinciple").and_then(xml::non_empty_text) {
            if !TOLERANCE_PRINCIPLE_ENUM.contains(&tp) {
                errors.push(ContentModelError {
                    element: "TolerancePrinciple".to_owned(),
                    uid: uid.clone(),
                    message: format!("invalid TolerancePrincipleTypeEnum value {tp:?}"),
                });
            }
        }
    }
    match xml::child(el, "GeometryType").and_then(xml::non_empty_text) {
        Some(gt) if DIAMETER_TYPE_ENUM.contains(&gt) => {}
        Some(gt) => errors.push(ContentModelError {
            element: el.tag_name().name().to_owned(),
            uid,
            message: format!(
                "DiameterSize child GeometryType has invalid DiameterTypeEnum value {gt:?}"
            ),
        }),
        None => errors.push(ContentModelError {
            element: el.tag_name().name().to_owned(),
            uid,
            message: "DiameterSize is missing required child element GeometryType".to_owned(),
        }),
    }
}

#[cfg(test)]
fn validate_position_tolerance(
    el: Node<'_, '_>,
    mode: ContentModelMode,
    errors: &mut Vec<ContentModelError>,
) {
    if mode == ContentModelMode::StrictXsd {
        require_child(el, "AppliedTo", "PositionTolerance", errors);
        require_child(el, "ToleranceValue", "PositionTolerance", errors);
    }
}

#[cfg(test)]
fn validate_datum_system(
    el: Node<'_, '_>,
    mode: ContentModelMode,
    errors: &mut Vec<ContentModelError>,
) {
    let uid = el.attribute("uid").map(str::to_owned);
    let Some(cons) = xml::child(el, "Constituents") else {
        errors.push(ContentModelError {
            element: el.tag_name().name().to_owned(),
            uid,
            message: "DatumSystem is missing required child element Constituents".to_owned(),
        });
        return;
    };
    let count = match mode {
        ContentModelMode::StrictXsd => xml::children(cons, "DatumReferenceCompartment").count(),
        ContentModelMode::WriterProfile => xml::children(cons, "DatumReference")
            .chain(xml::children(cons, "DatumReferenceCompartment"))
            .count(),
    };
    if !(1..=3).contains(&count) {
        errors.push(ContentModelError {
            element: "Constituents".to_owned(),
            uid,
            message: format!(
                "DatumSystem Constituents must contain 1..=3 datum references, found {count}"
            ),
        });
    }
    if mode == ContentModelMode::WriterProfile {
        let mut precs = Vec::new();
        for dr in xml::children(cons, "DatumReference") {
            match dr
                .attribute("precedence")
                .and_then(|s| s.parse::<u32>().ok())
            {
                Some(p) if p >= 1 => precs.push(p),
                _ => errors.push(ContentModelError {
                    element: "DatumReference".to_owned(),
                    uid: dr.attribute("uid").map(str::to_owned),
                    message: "DatumReference requires numeric precedence >= 1".to_owned(),
                }),
            }
        }
        let mut sorted = precs.clone();
        sorted.sort_unstable();
        if precs != sorted {
            errors.push(ContentModelError {
                element: "Constituents".to_owned(),
                uid: el.attribute("uid").map(str::to_owned),
                message: "DatumReference elements must be ordered by precedence".to_owned(),
            });
        }
    }
}

#[cfg(test)]
fn validate_tolerance_zone(
    el: Node<'_, '_>,
    mode: ContentModelMode,
    errors: &mut Vec<ContentModelError>,
) {
    let uid = el.attribute("uid").map(str::to_owned);
    if mode == ContentModelMode::StrictXsd {
        match xml::child(el, "FormType").and_then(xml::non_empty_text) {
            Some(ft) if TOLERANCE_ZONE_TYPE_ENUM.contains(&ft) => {}
            Some(ft) => errors.push(ContentModelError {
                element: "FormType".to_owned(),
                uid: uid.clone(),
                message: format!("invalid ToleranceZoneTypeEnum value {ft:?}"),
            }),
            None => errors.push(ContentModelError {
                element: el.tag_name().name().to_owned(),
                uid: uid.clone(),
                message: "ToleranceZone is missing required child element FormType".to_owned(),
            }),
        }
        require_child(el, "ZoneFor", "ToleranceZone", errors);
    } else if xml::child(el, "Form").is_none() && xml::child(el, "FormType").is_none() {
        errors.push(ContentModelError {
            element: el.tag_name().name().to_owned(),
            uid,
            message: "ToleranceZone requires Form or FormType".to_owned(),
        });
    }
}

#[cfg(test)]
fn require_child(
    parent: Node<'_, '_>,
    child_name: &str,
    type_name: &str,
    errors: &mut Vec<ContentModelError>,
) {
    if xml::child(parent, child_name).is_none() {
        errors.push(ContentModelError {
            element: parent.tag_name().name().to_owned(),
            uid: parent.attribute("uid").map(str::to_owned),
            message: format!("{type_name} is missing required child element {child_name}"),
        });
    }
}

// ---------------------------------------------------------------------------
// Offline Schematron validator (ISO/TS 10303-4442 Ed.5 N11494 DomainModel.sch)
// ---------------------------------------------------------------------------

/// One Schematron pattern rule keyed by its source location (1-based pattern
/// index), never solely by `id`, so distinct rules sharing an ID remain
/// completely independent.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct SchematronRule {
    pub(super) pattern_index: usize,
    pub(super) source_location: &'static str,
    pub(super) id: &'static str,
    pub(super) context: &'static str,
    pub(super) kind: SchematronRuleKind,
}

#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SchematronRuleKind {
    /// Pattern 1339: `ClassString/text() = 'next assembly occurrence'`.
    RelationTypeValue,
    /// Pattern 1344: referenced object type inside `RelationType/*` must be a
    /// member of `ClassSelect`.
    RelationTypeObjectType,
    /// Pattern 1343: `Related/@uidRef` must reference a
    /// `DefinitionBasedOccurrence` subtype.
    RelatedTargetType,
}

/// Summary of one evaluated Schematron rule (distinct per `pattern_index`).
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct EvaluatedRule {
    pub(super) pattern_index: usize,
    pub(super) source_location: &'static str,
    pub(super) rule_id: &'static str,
    pub(super) context: &'static str,
    pub(super) checked_nodes: usize,
    pub(super) failed_nodes: usize,
}

/// One individual assertion finding emitted by a Schematron rule.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SchematronFinding {
    pub(super) pattern_index: usize,
    pub(super) source_location: &'static str,
    pub(super) rule_id: &'static str,
    pub(super) context: &'static str,
    pub(super) usage_uid: Option<String>,
    pub(super) message: String,
}

/// Explicit record for rules from `DomainModel.sch` that this offline subset
/// validator does not execute.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct UnevaluatedRulesSummary {
    pub(super) total_patterns: usize,
    pub(super) unevaluated_count: usize,
    pub(super) reason: &'static str,
}

/// Complete Schematron report preserving distinct rules sharing an ID.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SchematronReport {
    pub(super) evaluated_rules: Vec<EvaluatedRule>,
    pub(super) findings: Vec<SchematronFinding>,
    pub(super) unevaluated: UnevaluatedRulesSummary,
}

#[cfg(test)]
const PINNED_SCHEMATRON_RULES: &[SchematronRule] = &[
    SchematronRule {
        pattern_index: 1339,
        source_location: "DomainModel.sch#pattern[1339]",
        id: "NextAssemblyOccurrenceUsage_RelationType",
        context: "//*[@uid and ((self::SubObject and substring-after(@xsi:type,':')='NextAssemblyOccurrenceUsage') or (self::ViewOccurrenceRelationship and substring-after(@xsi:type,':')='NextAssemblyOccurrenceUsage'))]/RelationType",
        kind: SchematronRuleKind::RelationTypeValue,
    },
    SchematronRule {
        pattern_index: 1343,
        source_location: "DomainModel.sch#pattern[1343]",
        id: "NextAssemblyOccurrenceUsage_Related",
        context: "//*[@uid and ((self::SubObject and substring-after(@xsi:type,':')='NextAssemblyOccurrenceUsage') or (self::ViewOccurrenceRelationship and substring-after(@xsi:type,':')='NextAssemblyOccurrenceUsage'))]/Related",
        kind: SchematronRuleKind::RelatedTargetType,
    },
    SchematronRule {
        pattern_index: 1344,
        source_location: "DomainModel.sch#pattern[1344]",
        id: "NextAssemblyOccurrenceUsage_RelationType",
        context: "//*[@uid and ((self::SubObject and substring-after(@xsi:type,':')='NextAssemblyOccurrenceUsage') or (self::ViewOccurrenceRelationship and substring-after(@xsi:type,':')='NextAssemblyOccurrenceUsage'))]/RelationType/*",
        kind: SchematronRuleKind::RelationTypeObjectType,
    },
];

/// Runs pinned N11494 `DomainModel.sch` rules against `xml_bytes`, keeping
/// distinct patterns sharing the same `id` completely separate.
#[cfg(test)]
pub(super) fn validate_schematron(
    xml_bytes: &[u8],
    expected_ns: &str,
) -> Result<SchematronReport, String> {
    let text = std::str::from_utf8(xml_bytes).map_err(|e| format!("non-UTF-8 XML: {e}"))?;
    let doc = Document::parse(text).map_err(|e| format!("XML parse error: {e}"))?;

    let mut nodes_by_uid: BTreeMap<&str, Node<'_, '_>> = BTreeMap::new();
    for node in doc.descendants().filter(Node::is_element) {
        if let Some(u) = xml::uid(node) {
            nodes_by_uid.entry(u).or_insert(node);
        }
    }

    let is_nauo = |node: Node<'_, '_>| -> bool {
        let name = node.tag_name().name();
        if !matches!(name, "ViewOccurrenceRelationship" | "SubObject") {
            return false;
        }
        if xml::uid(node).is_none() {
            return false;
        }
        matches!(
            xml::resolve_ap242_xsi_type(node, Some(expected_ns)),
            Ok(Some("NextAssemblyOccurrenceUsage"))
        )
    };

    let mut evaluated_rules = Vec::new();
    // discarded-value: fixed small table preallocation
    let _ = evaluated_rules.try_reserve_exact(PINNED_SCHEMATRON_RULES.len());
    let mut findings = Vec::new();

    for rule in PINNED_SCHEMATRON_RULES {
        let mut checked_nodes = 0usize;
        let mut failed_nodes = 0usize;

        for node in doc.descendants().filter(|n| n.is_element() && is_nauo(*n)) {
            let usage_uid = xml::uid(node).map(str::to_owned);
            match rule.kind {
                SchematronRuleKind::RelationTypeValue => {
                    for rel_type in xml::children(node, "RelationType") {
                        checked_nodes += 1;
                        let actual = xml::child(rel_type, "ClassString")
                            .and_then(|cs| cs.text())
                            .map(str::trim);
                        if actual != Some("next assembly occurrence") {
                            failed_nodes += 1;
                            findings.push(SchematronFinding {
                                pattern_index: rule.pattern_index,
                                source_location: rule.source_location,
                                rule_id: rule.id,
                                context: rule.context,
                                usage_uid: usage_uid.clone(),
                                message: format!(
                                    "(NextAssemblyOccurrenceUsage : {}) The value of RelationType shall be 'next assembly occurrence', found {:?}",
                                    usage_uid.as_deref().unwrap_or("<unnamed>"),
                                    actual
                                ),
                            });
                        }
                    }
                }
                SchematronRuleKind::RelationTypeObjectType => {
                    for rel_type in xml::children(node, "RelationType") {
                        for child in rel_type.children().filter(Node::is_element) {
                            checked_nodes += 1;
                            let child_name = child.tag_name().name();
                            let ok = match child_name {
                                "ClassString" => true,
                                "Class" => xml::uid_ref(child).is_some_and(|uid_ref| {
                                    target_matches_type(
                                        &nodes_by_uid,
                                        uid_ref,
                                        expected_ns,
                                        &["Class"],
                                    )
                                }),
                                "ExternalOwlClass" => xml::uid_ref(child).is_some_and(|uid_ref| {
                                    target_matches_type(
                                        &nodes_by_uid,
                                        uid_ref,
                                        expected_ns,
                                        &["ExternalOwlClass"],
                                    )
                                }),
                                _ => false,
                            };
                            if !ok {
                                failed_nodes += 1;
                                let uid_ref = xml::uid_ref(child).unwrap_or("<none>");
                                let target_kind = xml::uid_ref(child)
                                    .and_then(|r| nodes_by_uid.get(r))
                                    .map_or("<missing>", |n| n.tag_name().name());
                                findings.push(SchematronFinding {
                                    pattern_index: rule.pattern_index,
                                    source_location: rule.source_location,
                                    rule_id: rule.id,
                                    context: rule.context,
                                    usage_uid: usage_uid.clone(),
                                    message: format!(
                                        "(NextAssemblyOccurrenceUsage : {}) The NextAssemblyOccurrenceUsage.RelationType contains a bad reference ({uid_ref} -> {target_kind}) must be an element of ClassSelect",
                                        usage_uid.as_deref().unwrap_or("<unnamed>"),
                                    ),
                                });
                            }
                        }
                    }
                }
                SchematronRuleKind::RelatedTargetType => {
                    const ALLOWED_OCC_TYPES: &[&str] = &[
                        "DefinitionBasedOccurrence",
                        "QuantifiedOccurrence",
                        "CableOccurrence",
                        "WireOccurrence",
                        "SingleOccurrence",
                    ];
                    for related in xml::children(node, "Related") {
                        checked_nodes += 1;
                        let ok = xml::uid_ref(related).is_some_and(|uid_ref| {
                            target_matches_type(
                                &nodes_by_uid,
                                uid_ref,
                                expected_ns,
                                ALLOWED_OCC_TYPES,
                            )
                        });
                        if !ok {
                            failed_nodes += 1;
                            let uid_ref = xml::uid_ref(related).unwrap_or("<none>");
                            findings.push(SchematronFinding {
                                pattern_index: rule.pattern_index,
                                source_location: rule.source_location,
                                rule_id: rule.id,
                                context: rule.context,
                                usage_uid: usage_uid.clone(),
                                message: format!(
                                    "(NextAssemblyOccurrenceUsage : {}) The NextAssemblyOccurrenceUsage.Related contains a bad reference ({uid_ref}) must be of type DefinitionBasedOccurrence",
                                    usage_uid.as_deref().unwrap_or("<unnamed>"),
                                ),
                            });
                        }
                    }
                }
            }
        }

        evaluated_rules.push(EvaluatedRule {
            pattern_index: rule.pattern_index,
            source_location: rule.source_location,
            rule_id: rule.id,
            context: rule.context,
            checked_nodes,
            failed_nodes,
        });
    }

    Ok(SchematronReport {
        evaluated_rules,
        findings,
        unevaluated: UnevaluatedRulesSummary {
            total_patterns: DM_ED5_SCHEMATRON_TOTAL_PATTERNS,
            unevaluated_count: DM_ED5_SCHEMATRON_TOTAL_PATTERNS - PINNED_SCHEMATRON_RULES.len(),
            reason: "offline subset executes pinned NextAssemblyOccurrenceUsage patterns (1339, 1343, 1344) only; full XSLT2/XPath2 Schematron engine not bundled",
        },
    })
}

#[cfg(test)]
fn target_matches_type(
    nodes_by_uid: &BTreeMap<&str, Node<'_, '_>>,
    uid_ref: &str,
    expected_ns: &str,
    allowed_types: &[&str],
) -> bool {
    let Some(&target) = nodes_by_uid.get(uid_ref) else {
        return false;
    };
    let name = target.tag_name().name();
    match name {
        "ExternalRefBaseObject" => target
            .attribute("typeRef")
            .is_some_and(|t| allowed_types.contains(&t)),
        "SubObject" | "Occurrence" => matches!(
            xml::resolve_ap242_xsi_type(target, Some(expected_ns)),
            Ok(Some(t)) if allowed_types.contains(&t)
        ),
        other => allowed_types.contains(&other),
    }
}
