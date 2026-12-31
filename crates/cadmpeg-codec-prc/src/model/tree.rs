// SPDX-License-Identifier: Apache-2.0
//! Typed ISO 14739-1 `ModelFileData` (`301`) and `FileStructureTree` (`304`)
//! entities.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use super::common::{
    BoundingBox, ContentPrcBase, ContentPrcRefBase, EntityReference, FileIdentifier,
    MarkupLinkedItem, MiscTransformation, PrcBaseWithGraphics, ReferenceOnPrcBase,
    RepresentationItemContent, SurfacePlane, Uuid128,
};
use super::globals::{CoordinateSystemItem, SceneDisplayParameters};

/// Root product occurrence reference in `ModelFileData`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProductOccurrenceRef {
    pub(crate) file_structure_uuid: Uuid128,
    pub(crate) root_index: u32,
    pub(crate) is_active: bool,
}

/// `PRC_TYPE_ASM_ModelFile` (`301`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ModelFileData {
    pub(crate) base: ContentPrcBase,
    pub(crate) units_from_cad_file: bool,
    pub(crate) units_in_mm: f64,
    pub(crate) root_product_occurrences: Vec<ProductOccurrenceRef>,
    pub(crate) file_structure_indices_in_model_file: Vec<u32>,
    pub(crate) user_data_bits: u32,
}

/// `PRC_TYPE_ASM_FileStructure` (`302`) trailer inside `FileStructureTree`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct FileStructureInternal {
    pub(crate) base: ContentPrcBase,
    pub(crate) next_available_index: u32,
    pub(crate) index_product_occurrence: u32,
}

/// `ContentLayerFilterItems`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct LayerFilterItems {
    pub(crate) is_inclusive: bool,
    pub(crate) layers: Vec<u32>,
}

/// `ContentEntityFilterItems`.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct EntityFilterItems {
    pub(crate) is_inclusive: bool,
    pub(crate) entities: Vec<EntityReference>,
}

/// `PRC_TYPE_ASM_Filter` (`320`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Filter {
    pub(crate) base: ContentPrcRefBase,
    pub(crate) is_active: bool,
    pub(crate) layers: LayerFilterItems,
    pub(crate) entities: EntityFilterItems,
    pub(crate) user_data_bits: u32,
}

/// `PRC_TYPE_RI_*` representation items (`231`–`240`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum RepresentationItem {
    /// Wrapped generic item (`231`).
    Wrapper {
        content: RepresentationItemContent,
        inner: Box<RepresentationItem>,
        user_data_bits: u32,
    },
    /// Exact or tessellated solid/shell B-rep model (`232`).
    BrepModel {
        content: RepresentationItemContent,
        exact_geometry: Option<(u32, u32)>,
        is_closed: bool,
        user_data_bits: u32,
    },
    /// Exact or tessellated curve (`233`).
    Curve {
        content: RepresentationItemContent,
        exact_geometry: Option<(u32, u32)>,
        user_data_bits: u32,
    },
    /// Direction vector with optional origin (`234`).
    Direction {
        content: RepresentationItemContent,
        origin: Option<[f64; 3]>,
        direction: [f64; 3],
        user_data_bits: u32,
    },
    /// Construction or datum plane (`235`).
    Plane {
        content: RepresentationItemContent,
        exact_geometry: Option<(u32, u32)>,
        user_data_bits: u32,
    },
    /// Point cloud (`236`).
    PointSet {
        content: RepresentationItemContent,
        points: Vec<[f64; 3]>,
        user_data_bits: u32,
    },
    /// Tessellation-only surface or solid mesh (`237`).
    PolyBrepModel {
        content: RepresentationItemContent,
        is_closed: bool,
        user_data_bits: u32,
    },
    /// Tessellation-only wireframe (`238`).
    PolyWire {
        content: RepresentationItemContent,
        user_data_bits: u32,
    },
    /// Recursive group of representation items (`239`).
    Set {
        content: RepresentationItemContent,
        items: Vec<RepresentationItem>,
        user_data_bits: u32,
    },
    /// Local coordinate system (`240`).
    CoordinateSystem(Box<CoordinateSystemItem>),
}

/// `PRC_TYPE_MKP_Leader` (`503`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Leader {
    pub(crate) base: PrcBaseWithGraphics,
    pub(crate) first_linked_item: Option<ReferenceOnPrcBase>,
    pub(crate) second_linked_item: Option<ReferenceOnPrcBase>,
    pub(crate) biased_index_tessellation: u32,
    pub(crate) user_data_bits: u32,
}

/// `PRC_TYPE_MKP_Markup` (`502`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Markup {
    pub(crate) base: PrcBaseWithGraphics,
    pub(crate) kind: u32,
    pub(crate) subtype: u32,
    pub(crate) linked_items: Vec<ReferenceOnPrcBase>,
    pub(crate) leaders: Vec<ReferenceOnPrcBase>,
    pub(crate) biased_index_tessellation: u32,
    pub(crate) user_data_bits: u32,
}

/// `AnnotationEntity` (`504`–`506`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum AnnotationEntity {
    /// `PRC_TYPE_MKP_AnnotationItem` (`504`).
    Item {
        base: PrcBaseWithGraphics,
        markup_ref: ReferenceOnPrcBase,
        user_data_bits: u32,
    },
    /// `PRC_TYPE_MKP_AnnotationSet` (`505`).
    Set {
        base: PrcBaseWithGraphics,
        entities: Vec<AnnotationEntity>,
        user_data_bits: u32,
    },
    /// `PRC_TYPE_MKP_AnnotationReference` (`506`).
    Reference {
        base: PrcBaseWithGraphics,
        linked_items: Vec<ReferenceOnPrcBase>,
        user_data_bits: u32,
    },
}

/// Markup block attached to a part definition or product occurrence.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct MarkupData {
    pub(crate) linked_items: Vec<MarkupLinkedItem>,
    pub(crate) leaders: Vec<Leader>,
    pub(crate) markups: Vec<Markup>,
    pub(crate) annotation_entities: Vec<AnnotationEntity>,
}

/// `PRC_TYPE_MKP_View` (`501`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct View {
    pub(crate) base: PrcBaseWithGraphics,
    pub(crate) annotations: Vec<ReferenceOnPrcBase>,
    pub(crate) annotation_plane: SurfacePlane,
    pub(crate) scene_display_parameters: Option<SceneDisplayParameters>,
    pub(crate) for_annotations: Option<bool>,
    pub(crate) is_default: Option<bool>,
    pub(crate) is_direction: Option<bool>,
    pub(crate) linked_items: Vec<ReferenceOnPrcBase>,
    pub(crate) filters: Vec<Filter>,
    pub(crate) user_data_bits: u32,
}

/// `PRC_TYPE_ASM_PartDefinition` (`311`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PartDefinition {
    pub(crate) base: PrcBaseWithGraphics,
    pub(crate) bounding_box: BoundingBox,
    pub(crate) representation_items: Vec<RepresentationItem>,
    pub(crate) markups: MarkupData,
    pub(crate) views: Vec<View>,
    pub(crate) user_data_bits: u32,
}

/// `ReferencesOfProductOccurrence`.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub(crate) struct ReferencesOfProductOccurrence {
    pub(crate) biased_index_part: u32,
    pub(crate) biased_index_prototype: u32,
    pub(crate) prototype_file_id: Option<FileIdentifier>,
    pub(crate) biased_index_external_data: u32,
    pub(crate) external_data_file_id: Option<FileIdentifier>,
    pub(crate) child_occurrence_indices: Vec<u32>,
}

/// `ProductInformation`.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
pub(crate) struct ProductInformation {
    pub(crate) unit_from_cad_file: bool,
    pub(crate) unit: f64,
    pub(crate) flags: i8,
    pub(crate) product_load_status: i32,
}

/// `PRC_TYPE_ASM_ProductOccurrence` (`310`).
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct ProductOccurrence {
    pub(crate) base: PrcBaseWithGraphics,
    pub(crate) references: ReferencesOfProductOccurrence,
    pub(crate) product_behavior: i8,
    pub(crate) product_information: ProductInformation,
    pub(crate) location: Option<MiscTransformation>,
    pub(crate) entity_references: Vec<EntityReference>,
    pub(crate) markups: MarkupData,
    pub(crate) views: Vec<View>,
    pub(crate) entity_filter: Option<Filter>,
    pub(crate) display_filters: Vec<Filter>,
    pub(crate) scene_display_parameters: Vec<SceneDisplayParameters>,
    pub(crate) user_data_bits: u32,
}

/// Complete `PRC_TYPE_ASM_FileStructureTree` (`304`) section.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct FileStructureTree {
    pub(crate) base: ContentPrcBase,
    pub(crate) parts: Vec<PartDefinition>,
    pub(crate) products: Vec<ProductOccurrence>,
    pub(crate) internal_data: FileStructureInternal,
    pub(crate) user_data_bits: u32,
}
