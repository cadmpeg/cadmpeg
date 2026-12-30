// SPDX-License-Identifier: Apache-2.0
//! Typed `PmDc` feature records and feature-list terminators.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
use cadmpeg_core::decode::unique_index;
use cadmpeg_ir::native::bytes::NativeBytes;

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use crate::design::ParameterValue;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::CadIr;
use serde::{Deserialize, Serialize};

use crate::label::{
    linked_header, parse_label, ClassId, PmDcFeatureLabel, PmDcLinkedHeader, FEATURE_LABEL_TYPE,
};
use crate::layout::pm_dc_work_point_fields as work_point;
use crate::loss::InventorLossCode;
use crate::pmdc::{
    content_header, entity_values, frame_marker, inventor_id, reference_list, state_content_header,
    type_id_string, u32_list, PmDcContentHeader, PmDcReferenceList, PmDcU32List,
};
use crate::reader::Cursor;
use crate::record_identity::{
    history_feature_id, push_identity, push_record, Located, RecordPayload,
};
use crate::record_issue::{RecordIssue, RecordIssueFamily};
use crate::rse::{RseInventory, SegmentKind};
use crate::sketch::read::{ReadEntity, ReadSketch};
use crate::sketch::spatial::{WORK_AXIS_TYPE, WORK_POINT_TYPE};
use crate::units::point_mm;
use crate::{
    design::{DesignInventory, ReadParameter},
    sketch::SketchInventory,
};
use operation::operands::{ChamferSize, EdgeRead, FaceRead, FilletSet, Hole, HoleHead};
use operation::{Operation, PlaneSource, PlaneTarget, Termination};
use result::FeatureResult;
use sheet_metal::refusal::{require, PlateError, PlateRefusal, Refuse as _};

pub(crate) mod base;
mod bend_part;
pub(crate) mod body_selection;
pub(crate) mod boundary_patch;
pub(crate) mod chamfer;
pub(crate) mod circpat;
pub(crate) mod coil;
pub(crate) mod combine;
pub(crate) mod delete_face;
pub(crate) mod derived;
pub(crate) mod edge_selection;
pub(crate) mod extrusion;
pub(crate) mod face_draft;
pub(crate) mod face_selection;
pub(crate) mod fillet;
pub(crate) mod history;
pub(crate) mod history_bodies;
pub(crate) mod history_states;
pub(crate) mod history_views;
mod hole;
pub(crate) mod loft_sweep;
pub(crate) mod maps;
pub(crate) mod mirror;
pub(crate) mod motion;
pub(crate) mod naming_attribute;
pub(crate) mod node;
pub(crate) mod operation;
pub(crate) mod pattern;
pub(crate) mod profile;
pub(crate) mod result;
use profile::ProfileMode;
pub(crate) mod revolve;
mod sheet_cut;
pub(crate) mod sheet_metal;
pub(crate) mod shell;
pub(crate) mod source_options;
pub(crate) mod split;
pub(crate) mod step_effects;
pub(crate) mod stitch;
pub(crate) mod tagging;
pub(crate) mod thicken;
pub(crate) mod thread;
pub(crate) mod work_geometry;
pub(crate) mod work_plane;

pub(crate) mod composite;

const EPS_FEATURE_PROJECT_HOLE_E10: f64 = 1.0e-10;

pub(crate) const FLAT_PATTERN_DEFINITION_KIND: &str = "FlatPatternDefinition";
pub(crate) const FEATURE_TYPE: [u8; 16] = inventor_id(0x9087_4d91);
const END_OF_FEATURES_TYPE: [u8; 16] = [
    0x24, 0xfd, 0x41, 0x8f, 0xd2, 0x11, 0xac, 0x6e, 0x00, 0x08, 0x2a, 0xab, 0x32, 0xa3, 0xdc, 0x09,
];
pub(crate) const BOOLEAN_TYPE: [u8; 16] = inventor_id(0x9087_4d28);
const PLATE_SIDE_TYPE: [u8; 16] = [
    0x69, 0xb9, 0x50, 0x5e, 0xfb, 0x4b, 0xba, 0xa9, 0x25, 0xc3, 0xdf, 0xa8, 0x70, 0x81, 0x78, 0x10,
];
pub(crate) const SURFACE_BODY_TYPE: [u8; 16] = inventor_id(0x9087_4d47);
const ENTITY_STYLE_LINK_TYPE: [u8; 16] = inventor_id(0x9087_4d15);
pub(crate) const PART_OPERATION_TYPE: [u8; 16] = [
    0x28, 0xbe, 0x9a, 0x72, 0xd1, 0x11, 0x44, 0x09, 0x00, 0x08, 0x4e, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(crate) const BOUNDARY_PATCH_TYPE: [u8; 16] = [
    0x91, 0x73, 0x94, 0x22, 0xd1, 0x11, 0x07, 0xcf, 0x00, 0x08, 0x35, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
pub(crate) const SELECTION_LIST_TYPE: [u8; 16] = [
    0x7a, 0x25, 0xf2, 0xef, 0xd1, 0x11, 0x05, 0xaf, 0x00, 0x08, 0x47, 0xb0, 0x05, 0x24, 0xdc, 0x09,
];
const EXTENT_TYPE: [u8; 16] = [
    0x29, 0x7d, 0x63, 0x92, 0xd1, 0x11, 0x3c, 0xb9, 0x00, 0x08, 0x31, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
pub(crate) const FEATURE_DIMENSIONS_TYPE: [u8; 16] = [
    0x71, 0xf2, 0x3e, 0xd8, 0xd2, 0x11, 0x50, 0x94, 0xa0, 0x00, 0x49, 0x80, 0x36, 0x03, 0xc8, 0xc9,
];
pub(crate) const RDX_VARIABLE_TYPE: [u8; 16] = [
    0xdf, 0xd5, 0x1d, 0xbb, 0xd1, 0x11, 0x6e, 0x72, 0x00, 0x08, 0x17, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
const AUXILIARY_ENUM_TYPE: [u8; 16] = [
    0x73, 0x39, 0xfd, 0xce, 0x7a, 0x4e, 0x40, 0x11, 0xbe, 0xe3, 0x43, 0x89, 0x79, 0x08, 0xba, 0x92,
];
pub(crate) const OBJECT_COLLECTION_TYPE: [u8; 16] = [
    0xae, 0x70, 0x68, 0x0e, 0xd1, 0x4a, 0x1e, 0x86, 0xd7, 0x62, 0x48, 0xb0, 0x3c, 0x2a, 0x96, 0xe1,
];
pub(crate) const BODY_SET_TYPE: [u8; 16] = [
    0x1f, 0x41, 0x02, 0xca, 0xa0, 0x41, 0xe9, 0xf2, 0xff, 0xd8, 0x78, 0x82, 0x55, 0x38, 0xb1, 0xfe,
];
pub(crate) const FACE_COLLECTION_TYPE: [u8; 16] = [
    0xf1, 0xb2, 0xbc, 0x24, 0xd0, 0x11, 0x21, 0xdd, 0x00, 0x08, 0xd0, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
pub(crate) const HOLE_TYPE: [u8; 16] = [
    0x11, 0x7c, 0xcd, 0x43, 0xd2, 0x11, 0x96, 0x58, 0xa0, 0x00, 0x21, 0x80, 0x36, 0x03, 0xc8, 0xc9,
];
const PLACEMENT_TYPE: [u8; 16] = [
    0x2c, 0x92, 0x56, 0x72, 0x4d, 0x4d, 0x6d, 0x70, 0x94, 0x27, 0xfd, 0x96, 0x4d, 0x84, 0xdf, 0x16,
];
pub(crate) const FILLET_EDGE_SETS_TYPE: [u8; 16] = [
    0xda, 0xe9, 0x48, 0x1b, 0xd2, 0x11, 0xdc, 0x2c, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09,
];
const FILLET_EDGE_SET_TYPE: [u8; 16] = [
    0x16, 0x41, 0xd6, 0xaa, 0xd2, 0x11, 0xdb, 0x2c, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09,
];
const EDGE_COLLECTION_TYPE: [u8; 16] = inventor_id(0x9087_4d51);
const EDGE_ITEM_TYPE: [u8; 16] = [
    0x82, 0x69, 0x5c, 0x37, 0xd1, 0x11, 0x51, 0x6b, 0x00, 0x08, 0xa1, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(crate) const FACE_ITEM_TYPE: [u8; 16] = [
    0xcc, 0xb5, 0x9f, 0x50, 0xd1, 0x11, 0x4f, 0x6b, 0x00, 0x08, 0xa1, 0xba, 0x32, 0xa3, 0xdc, 0x09,
];
pub(crate) const FILLET_TYPE: [u8; 16] = [
    0x27, 0x88, 0xf2, 0x78, 0xc5, 0x4d, 0xd7, 0xbe, 0x43, 0x13, 0xb3, 0x98, 0x60, 0x39, 0xb5, 0x2e,
];
pub(crate) const CHAMFER_TYPE: [u8; 16] = [
    0x32, 0x00, 0xaa, 0x7d, 0xd2, 0x11, 0x2b, 0x83, 0x60, 0x00, 0xf3, 0xa8, 0x9d, 0xcc, 0xef, 0xb0,
];
const FILLET_EDGE_SELECTION_TYPE: [u8; 16] = [
    0x4a, 0x37, 0x49, 0x49, 0xd2, 0x11, 0x00, 0x1d, 0x00, 0x08, 0x3b, 0xab, 0x1b, 0x14, 0xdc, 0x09,
];
pub(crate) const RECTANGULAR_PATTERN_FEATURE_TYPE: [u8; 16] = [
    0x44, 0x32, 0x67, 0x20, 0xd2, 0x11, 0xc5, 0x1d, 0x60, 0x00, 0x2a, 0xab, 0x01, 0xf3, 0x1b, 0xb0,
];
pub(crate) const MIRROR_FEATURE_TYPE: [u8; 16] = [
    0xb5, 0xa9, 0xd9, 0xfa, 0xd2, 0x11, 0x05, 0x33, 0x60, 0x00, 0x2c, 0xab, 0x01, 0xf3, 0x1b, 0xb0,
];
pub(crate) const CIRCULAR_PATTERN_FEATURE_TYPE: [u8; 16] = [
    0x31, 0x71, 0x97, 0x06, 0xd2, 0x11, 0x32, 0x32, 0x60, 0x00, 0x2c, 0xab, 0x01, 0xf3, 0x1b, 0xb0,
];
pub(crate) const PATTERN_FEATURE_TYPES: [[u8; 16]; 3] = [
    RECTANGULAR_PATTERN_FEATURE_TYPE,
    MIRROR_FEATURE_TYPE,
    CIRCULAR_PATTERN_FEATURE_TYPE,
];
const CIRCULAR_PATTERN_MODE_TYPE: [u8; 16] = [
    0x2e, 0xe6, 0x2b, 0x8b, 0xd2, 0x11, 0xdc, 0xdb, 0x60, 0x00, 0xa6, 0xab, 0xc8, 0x43, 0x3c, 0xb0,
];
pub(crate) const PROFILE_SELECTION_TYPE: [u8; 16] = [
    0x3b, 0x24, 0x77, 0xa4, 0xd1, 0x11, 0x8f, 0x96, 0x00, 0x08, 0x26, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
const PLATE_PROFILE_SELECTION_TYPE: [u8; 16] = [
    0x47, 0x3f, 0x20, 0xfc, 0xd1, 0x11, 0x01, 0xcf, 0x00, 0x08, 0x35, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
pub(crate) const KERNEL_ENTITY_LINK_TYPE: [u8; 16] = [
    0x21, 0x75, 0x0f, 0xcc, 0xd1, 0x11, 0x27, 0x80, 0xe3, 0x86, 0x19, 0x96, 0x22, 0x59, 0x01, 0x7a,
];
pub(crate) const WORK_PLANE_TYPE: [u8; 16] = crate::sketch::sketch_entity_id(0xce52_df42);
const TERMINATION_FLAG_TYPE: [u8; 16] = [
    0xfd, 0x24, 0x89, 0x3d, 0xd2, 0x11, 0xfa, 0x99, 0x00, 0x08, 0x40, 0xab, 0x06, 0x63, 0xdc, 0x09,
];
const SURFACE_TYPE: [u8; 16] = [
    0xf0, 0x80, 0x12, 0x15, 0xd4, 0x11, 0x9e, 0x8e, 0xef, 0x90, 0xa8, 0xac, 0x7f, 0x9a, 0xc3, 0xff,
];
const PLANE_SURFACE_FORM: u32 = 25;
const FORM_29_SURFACE_FORM: u32 = 29;
const FORM_29_PARAMETER_BYTES: usize = 116;
const FORM_73_SURFACE_FORM: u32 = 73;
const FORM_73_PARAMETER_BYTES: usize = 156;
const SURFACE_EXTENSION_FIRST_MAJOR: u8 = 22;
pub(crate) const ORIGIN_FOLDER_TYPE: [u8; 16] = [
    0x09, 0x13, 0x24, 0x2b, 0xd2, 0x11, 0xcc, 0x72, 0x60, 0x00, 0x7b, 0xb7, 0x9b, 0x49, 0xeb, 0xb0,
];
pub(crate) const USER_COORDINATE_SYSTEM_TYPE: [u8; 16] = [
    0x4d, 0x20, 0xca, 0x4a, 0x7b, 0x40, 0x3e, 0x43, 0x9a, 0x1b, 0x1c, 0x82, 0x46, 0x47, 0xee, 0xc9,
];
const REVOLVE_EXTENT_FULL: u16 = 3;

#[derive(Debug, Default)]
pub(crate) struct FeatureInventory {
    edge_inputs: edge_selection::EdgeInventory,
    record_types: HashMap<cadmpeg_ir::ids::IdentityKey, HashMap<u32, Option<String>>>,
    pub(crate) features: Vec<PmDcFeature>,
    pub(crate) pattern_features: Vec<PmDcPatternFeature>,
    pub(crate) pattern_operands: pattern::Operands,
    pub(crate) circular_suppressions: HashMap<(String, u32), Vec<[u32; 2]>>,
    pub(crate) terminators: Vec<PmDcFeatureTerminator>,
    pub(crate) properties: Vec<PmDcFeatureProperty>,
    pub(crate) sheet_metal_unfold_rules: Vec<sheet_metal::unfold::Rule>,
    pub(crate) sheet_metal_unfold_selections: Vec<sheet_metal::unfold::Selection>,
    pub(crate) sheet_metal_styles: Vec<sheet_metal::style::Style>,
    pub(crate) sheet_metal_flanges: Vec<sheet_metal::flange::Flange>,
    pub(crate) sheet_metal_faces: Vec<sheet_metal::flange::Flange>,
    pub(crate) unread_style_versions: std::collections::BTreeSet<u8>,
    pub(crate) dimensions: Vec<revolve::Dimension>,
    pub(crate) labels: Vec<PmDcFeatureLabel>,
    pub(crate) origin_folders: Vec<crate::record_identity::RecordIdentity>,
    pub(crate) user_coordinate_systems: Vec<crate::record_identity::RecordIdentity>,
    pub(crate) thread_definitions: Vec<thread::Definition>,
    pub(crate) thread_definition_layout_native: usize,
    pub(crate) entity_style_links: Vec<PmDcEntityStyleLink>,
    pub(crate) kernel_entity_links: Vec<PmDcKernelEntityLink>,
    pub(crate) work_planes: Vec<PmDcWorkPlane>,
    pub(crate) boundary_patch_loops: HashMap<(String, u32), boundary_patch::EdgeLoop>,
    pub(crate) issues: Vec<RecordIssue>,
}

impl FeatureInventory {
    pub(crate) fn unnamed_optional_label_count(
        &self,
        fixed_owners: &HashSet<(cadmpeg_ir::ids::IdentityKey, u32)>,
    ) -> usize {
        self.labels
            .iter()
            .filter(|label| {
                label.name().is_none()
                    && !label.header.owner.record_ordinal().is_some_and(|owner| {
                        fixed_owners.contains(&(label.identity.segment_token.clone(), owner))
                    })
            })
            .count()
    }
}

pub(crate) struct FeatureProjection {
    pub(crate) feature_options: BTreeMap<FeatureId, cadmpeg_ir::design::options::NativeOptions>,
    pub(crate) results: Vec<FeatureResult>,
    pub(crate) unresolved_features: usize,
    pub(crate) unresolved_states: usize,
    pub(crate) extrusion_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) revolve_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) edge_treatment_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) loft_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) refused_loft_sweeps: std::collections::HashSet<String>,
    pub(crate) split_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// The refused operands of the families without a loss list of their own.
    pub(crate) operand_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) plate_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) mirror_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// The attached plates and bends whose history step proves that the bend
    /// takes the whole joined edge.
    pub(crate) whole_edge_joints: HashSet<FeatureId>,
    pub(crate) operations: BTreeMap<String, operation::Operation>,
    pub(crate) selection_reads: BTreeMap<String, loft_sweep::ResolvedSelection>,
    pub(crate) nodes: Vec<node::Node>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcFeaturePropertyPayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) kind: PmDcFeaturePropertyKind,
}

impl PmDcFeatureProperty {
    pub(crate) fn part_operation(&self) -> Option<u16> {
        match self.kind {
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value,
            } => Some(value),
            _ => None,
        }
    }

    pub(crate) fn listed(
        &self,
        family: PmDcFeatureReferenceFamily,
    ) -> Option<&crate::pmdc::PmDcReferenceList> {
        match &self.kind {
            PmDcFeaturePropertyKind::References {
                family: stored,
                items,
            } if *stored == family => Some(items),
            _ => None,
        }
    }

    pub(crate) fn sole_result(&self) -> Option<crate::pmdc::PmDcReference> {
        match self
            .listed(PmDcFeatureReferenceFamily::ObjectCollection)?
            .references()
        {
            [body] if body.index() != 0 => Some(*body),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "form", rename_all = "snake_case")]
pub(crate) enum PmDcFeaturePropertyKind {
    Derived {
        definition: derived::Property,
    },
    Mirror {
        definition: mirror::Property,
    },
    SheetMetal {
        definition: sheet_metal::SheetMetalProperty,
    },
    Enumeration {
        family: PmDcFeatureEnumFamily,
        type_value: i16,
        value: u16,
    },
    ThickenSelection {
        faces: crate::pmdc::PmDcReference,
        parameter: crate::pmdc::PmDcReference,
    },
    WideEnumeration {
        type_value: u32,
        value: u32,
    },
    /// The mode enumeration of a circular pattern: the value and the u32
    /// values that follow it.
    CircularPatternMode {
        type_value: i16,
        value: u16,
        values: Vec<u32>,
    },
    Boolean {
        name: String,
        name_value: u32,
        value: bool,
    },
    References {
        family: PmDcFeatureReferenceFamily,
        items: PmDcReferenceList,
    },
    /// A stored-body composite body set: the body-set prefix and its members.
    BodySet {
        value: u32,
        items: PmDcReferenceList,
    },
    RdxVariable {
        name: String,
        name_value: u32,
        nominal_value: u32,
        model_value: u32,
    },
    SurfaceBody {
        body: crate::pmdc::PmDcReference,
    },
    ProfileSelection {
        entity_link: crate::pmdc::PmDcReference,
        value: u8,
    },
    LoftSection {
        entity_link: crate::pmdc::PmDcReference,
        value: u8,
        condition: crate::pmdc::PmDcReference,
        parameters: [crate::pmdc::PmDcReference; 2],
        map_value: u32,
        source_value: u32,
        option: crate::pmdc::PmDcReference,
    },
    LoftFaceLoopParticipant {
        face_item: crate::pmdc::PmDcReference,
        edge_items: crate::pmdc::PmDcReferenceList,
        group: crate::pmdc::PmDcReference,
        value: u32,
    },
    LoftFaceLoopGroup {
        state: i32,
        items: crate::pmdc::PmDcReferenceList,
        owner: crate::pmdc::PmDcReference,
    },
    /// One mapped point of a loft point map: the sketch curve reference and
    /// the endpoint selector, 0 for the curve start and 1 for the curve end.
    MappedPoint {
        curve: crate::pmdc::PmDcReference,
        endpoint: cadmpeg_ir::scalar::FiniteReal,
    },
    Placement {
        transform: crate::pmdc::PmDcReference,
        point: crate::pmdc::PmDcReference,
        value: crate::pmdc::PmDcReference,
    },
    VariableFilletSet {
        edges: crate::pmdc::PmDcReference,
        stations: crate::pmdc::PmDcReference,
        control: crate::pmdc::PmDcReference,
    },
    FilletStation {
        point: crate::pmdc::PmDcReference,
        radius: crate::pmdc::PmDcReference,
        edge: crate::pmdc::PmDcReference,
    },
    FilletStations {
        items: crate::pmdc::PmDcReferenceList,
        extra: crate::pmdc::PmDcReferenceList,
    },
    FilletEdgeSet {
        edges: crate::pmdc::PmDcReference,
        radius: crate::pmdc::PmDcReference,
        selection: crate::pmdc::PmDcReference,
        continuity: crate::pmdc::PmDcReference,
        /// The fifth reference that segment major version 23 and later store:
        /// null or a Boolean record.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_edge_set_option"
        )]
        option: Option<crate::pmdc::PmDcReference>,
    },
    EdgeItem {
        index_references: PmDcU32List,
        index_reference_value: i32,
        value: u32,
    },
    FaceItem {
        index_references: PmDcU32List,
    },
    TerminationFlag {
        value: u8,
    },
    /// A work axis: the line through `origin` along `span`, in internal
    /// centimetres.
    WorkAxis {
        entity_flags: u32,
        values: Vec<u32>,
        references: PmDcReferenceList,
        marker: bool,
        origin: [cadmpeg_ir::scalar::FiniteReal; 3],
        span: [cadmpeg_ir::scalar::FiniteReal; 3],
        state: u8,
    },
    /// A work point: a position in internal centimetres.
    WorkPoint {
        entity_flags: u32,
        values: Vec<u32>,
        origin: [cadmpeg_ir::scalar::FiniteReal; 3],
        references: [PmDcReferenceList; 2],
    },
    /// A parametric face surface of form 29 or 73. The record keeps its
    /// fixed fields; the class parameters that follow them select no body face.
    ParametricSurface {
        references: [crate::pmdc::PmDcReference; 3],
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_surface_extension"
        )]
        extension: Option<u32>,
        state: u8,
        surface_form: u32,
        value: u32,
    },
    PlaneSurface {
        references: [crate::pmdc::PmDcReference; 3],
        /// The u32 value that segment major versions above 21 store after the
        /// references.
        #[serde(
            default,
            skip_serializing_if = "Option::is_none",
            deserialize_with = "deserialize_surface_extension"
        )]
        extension: Option<u32>,
        state: u8,
        surface_form: u32,
        value: u32,
        origin: [cadmpeg_ir::scalar::FiniteReal; 3],
        u_axis: [cadmpeg_ir::scalar::FiniteReal; 3],
        v_axis: [cadmpeg_ir::scalar::FiniteReal; 3],
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PmDcFeatureEnumFamily {
    PartOperation,
    Extent,
    Hole,
    Fillet,
    Chamfer,
    Auxiliary,
    PlateSide,
    Motion,
    ShellDirection,
    ThickenControl13,
    ThickenControl14,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PmDcPatternFamily {
    Rectangular,
    Circular,
    Mirror,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PmDcPatternFeaturePayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) state: i32,
    pub(crate) outline_value: u32,
    pub(crate) properties: PmDcReferenceList,
    pub(crate) value: u32,
    pub(crate) participants: PmDcReferenceList,
    pub(crate) family: PmDcPatternFamily,
    pub(crate) property_slots: Vec<crate::pmdc::PmDcReference>,
    pub(crate) control: u8,
    pub(crate) extension_values: Vec<u32>,
}

impl PmDcPatternFeaturePayload {
    pub(crate) fn is_rectangular(&self) -> bool {
        self.family == PmDcPatternFamily::Rectangular
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum PmDcFeatureReferenceFamily {
    BoundaryPatch,
    SelectionList,
    HoleCenters,
    FeatureDimensions,
    ObjectCollection,
    FilletEdgeSets,
    VariableFilletSets,
    EdgeCollection,
    FaceCollection,
    LoftSections,
    /// The mapped-point list of a loft slot-8 operand.
    MappedPoints,
    SheetMetalAttachmentSelections,
    TransformList,
    BodySelection,
    /// The slot-4 list of an Unfold or Refold.
    SheetMetalFoldList,
}

cadmpeg_core::named_optional_field!(deserialize_surface_extension, u32, "extension");
cadmpeg_core::named_optional_field!(
    deserialize_edge_set_option,
    crate::pmdc::PmDcReference,
    "option"
);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PmDcEntityStyleLinkPayload {
    save_version_major: u8,
    pub(crate) header: PmDcLinkedHeader,
    value: u32,
    associative_id: u32,
    entity_type: u32,
}

/// Link from a selection to one entity of its segment's kernel body.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PmDcKernelEntityLinkPayload {
    save_version_major: u8,
    header_value: u32,
    header_id: u16,
    pub(crate) selection_source: u32,
    pub(crate) state: u8,
    pub(crate) body: crate::pmdc::PmDcReference,
    pub(crate) entity_id: u32,
    entity_type: u32,
}

/// A planar work feature with its resolved frame in internal centimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcWorkPlanePayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) entity_flags: u32,
    pub(crate) values: Vec<u32>,
    pub(crate) marker: bool,
    pub(crate) origin: [cadmpeg_ir::scalar::FiniteReal; 3],
    pub(crate) u_axis: [cadmpeg_ir::scalar::FiniteReal; 3],
    pub(crate) v_axis: [cadmpeg_ir::scalar::FiniteReal; 3],
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PmDcFeaturePayload {
    save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    state: i32,
    outline_value: u32,
    pub(crate) properties: PmDcReferenceList,
    value: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PmDcFeatureTerminatorPayload {
    save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    state: i32,
}

pub(crate) fn inventory(
    ctx: &DecodeContext<'_>,
    document: &RseInventory<'_>,
    history: &history_states::History<'_>,
) -> Result<FeatureInventory, CodecError> {
    let mut issues = Vec::new();
    let mut inventory = FeatureInventory {
        edge_inputs: edge_selection::inventory(ctx, document, &mut issues)?,
        issues,
        ..Default::default()
    };
    for (segment, version, table) in
        document.readable_tables(&[SegmentKind::PmDc, SegmentKind::PmBRep])
    {
        let record_types = inventory
            .record_types
            .entry(segment.pair.token.key().clone())
            .or_default();
        let has_rectangular_pattern = table
            .records
            .iter()
            .any(|record| record.type_id == RECTANGULAR_PATTERN_FEATURE_TYPE);
        let has_circular_pattern = table
            .records
            .iter()
            .any(|record| record.type_id == CIRCULAR_PATTERN_FEATURE_TYPE);
        let has_boundary_patch_loop = segment.kind == SegmentKind::PmDc
            && table
                .records
                .iter()
                .any(|record| record.type_id == boundary_patch::LOOP_SET_TYPE);
        for record in &table.records {
            cadmpeg_core::decode::insert_unique_with(record_types, record.ordinal, || {
                Some(type_id_string(record.type_id))
            });
            if has_rectangular_pattern {
                inventory.pattern_operands.note_record(
                    segment.pair.token.as_str(),
                    record.ordinal,
                    record.type_id,
                );
            }
            if segment.kind == SegmentKind::PmBRep && record.type_id != KERNEL_ENTITY_LINK_TYPE {
                continue;
            }
            let parsed = match record.type_id {
                sheet_metal::style::TYPE if sheet_metal::style::prefix_len(version).is_none() => {
                    inventory.unread_style_versions.insert(version);
                    Ok(())
                }
                sheet_metal::style::TYPE => sheet_metal::style::parse(ctx, record.payload, version)
                    .and_then(|style| {
                        push_record(
                            ctx,
                            &mut inventory.sheet_metal_styles,
                            style,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor sheet-metal style",
                        )
                    }),
                sheet_metal::flange::TYPE | sheet_metal::flange::CONTOUR_TYPE => {
                    sheet_metal::flange::parse(record.payload, version).and_then(|flange| {
                        push_record(
                            ctx,
                            &mut inventory.sheet_metal_flanges,
                            flange,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor sheet-metal flange",
                        )
                    })
                }
                revolve::DIMENSION_TYPE => {
                    revolve::parse_dimension(ctx, record.payload).and_then(|dimension| {
                        push_record(
                            ctx,
                            &mut inventory.dimensions,
                            dimension,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor feature dimension",
                        )
                    })
                }
                FEATURE_TYPE => parse_feature(record.payload, version).and_then(|feature| {
                    push_record(
                        ctx,
                        &mut inventory.features,
                        feature,
                        segment.pair.token.key(),
                        record,
                        "admit Inventor PmDc feature record",
                    )
                }),
                RECTANGULAR_PATTERN_FEATURE_TYPE
                | MIRROR_FEATURE_TYPE
                | CIRCULAR_PATTERN_FEATURE_TYPE => {
                    let family = if record.type_id == RECTANGULAR_PATTERN_FEATURE_TYPE {
                        PmDcPatternFamily::Rectangular
                    } else if record.type_id == CIRCULAR_PATTERN_FEATURE_TYPE {
                        PmDcPatternFamily::Circular
                    } else {
                        PmDcPatternFamily::Mirror
                    };
                    parse_pattern_feature(record.payload, version, family).and_then(|feature| {
                        push_record(
                            ctx,
                            &mut inventory.pattern_features,
                            feature,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc pattern feature record",
                        )
                    })
                }
                END_OF_FEATURES_TYPE => {
                    parse_terminator(record.payload, version).and_then(|terminator| {
                        push_record(
                            ctx,
                            &mut inventory.terminators,
                            terminator,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc feature terminator record",
                        )
                    })
                }
                thread::TYPE if thread::definition_version_supported(version) => {
                    match thread::parse(ctx, record.payload, version) {
                        Ok(definition) => push_record(
                            ctx,
                            &mut inventory.thread_definitions,
                            definition,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor thread definition",
                        ),
                        Err(error) if matches!(error, CodecError::ResourceLimit(_)) => Err(error),
                        Err(_) => {
                            ctx.charge_entities(1, "admit Inventor thread definition")?;
                            inventory.thread_definition_layout_native = inventory
                                .thread_definition_layout_native
                                .checked_add(1)
                                .ok_or_else(|| {
                                    CodecError::malformed(
                                        "Inventor thread definition count overflows",
                                    )
                                })?;
                            Ok(())
                        }
                    }
                }
                FEATURE_LABEL_TYPE => parse_label(ctx, record.payload, version).and_then(|label| {
                    push_record(
                        ctx,
                        &mut inventory.labels,
                        label,
                        segment.pair.token.key(),
                        record,
                        "admit Inventor PmDc feature label record",
                    )
                }),
                ENTITY_STYLE_LINK_TYPE => parse_entity_style_link(record.payload, version)
                    .and_then(|link| {
                        push_record(
                            ctx,
                            &mut inventory.entity_style_links,
                            link,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc entity style link record",
                        )
                    }),
                KERNEL_ENTITY_LINK_TYPE => parse_kernel_entity_link(record.payload, version)
                    .and_then(|link| {
                        push_record(
                            ctx,
                            &mut inventory.kernel_entity_links,
                            link,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc kernel entity link record",
                        )
                    }),
                WORK_PLANE_TYPE => parse_work_plane(record.payload, version).and_then(|plane| {
                    push_record(
                        ctx,
                        &mut inventory.work_planes,
                        plane,
                        segment.pair.token.key(),
                        record,
                        "admit Inventor PmDc work plane record",
                    )
                }),
                ORIGIN_FOLDER_TYPE => push_identity(
                    ctx,
                    &mut inventory.origin_folders,
                    segment.pair.token.key(),
                    record,
                    "admit Inventor PmDc origin folder record",
                ),
                USER_COORDINATE_SYSTEM_TYPE => push_identity(
                    ctx,
                    &mut inventory.user_coordinate_systems,
                    segment.pair.token.key(),
                    record,
                    "admit Inventor PmDc user coordinate system record",
                ),
                SURFACE_TYPE => parse_surface(record.payload, version).and_then(|surface| {
                    surface.map_or(Ok(()), |surface| {
                        push_record(
                            ctx,
                            &mut inventory.properties,
                            surface,
                            segment.pair.token.key(),
                            record,
                            "admit Inventor PmDc surface record",
                        )
                    })
                }),
                type_id => feature_property_parser(type_id)
                    .or_else(|| derived::parser(type_id, version))
                    .map_or_else(
                        || Ok(()),
                        |dispatch| {
                            dispatch
                                .parse(ctx, record.payload, version)
                                .and_then(|property| {
                                    push_record(
                                        ctx,
                                        &mut inventory.properties,
                                        property,
                                        segment.pair.token.key(),
                                        record,
                                        "admit Inventor PmDc feature property record",
                                    )
                                })
                        },
                    ),
            };
            if let Err(error) = parsed {
                RecordIssue::admit(
                    ctx,
                    &mut inventory.issues,
                    RecordIssueFamily::Feature {
                        type_id: crate::record_identity::RecordTypeId::from_bytes(record.type_id),
                    },
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor PmDc feature issue",
                    error,
                )?;
            }
        }
        if has_circular_pattern {
            let mut listed = HashSet::new();
            for pattern in inventory.pattern_features.iter().filter(|pattern| {
                pattern.identity.segment_token.as_str() == segment.pair.token.as_str()
                    && pattern.family == PmDcPatternFamily::Circular
            }) {
                if let Some(ordinal) = pattern
                    .property_slots
                    .get(circpat::SUPPRESSION_SLOT)
                    .and_then(|reference| reference.record_ordinal())
                {
                    listed.insert(ordinal);
                }
            }
            for record in &table.records {
                if !listed.contains(&record.ordinal) || record.type_id != pattern::SUPPRESSION_TYPE
                {
                    continue;
                }
                let pairs = circpat::read_suppression(ctx, record.payload, version).map(|pairs| {
                    inventory.circular_suppressions.insert(
                        (segment.pair.token.as_str().to_owned(), record.ordinal),
                        pairs,
                    );
                });
                if let Err(error) = pairs {
                    RecordIssue::admit(
                        ctx,
                        &mut inventory.issues,
                        RecordIssueFamily::Feature {
                            type_id: crate::record_identity::RecordTypeId::from_bytes(
                                record.type_id,
                            ),
                        },
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc feature issue",
                        error,
                    )?;
                }
            }
        }
        if has_boundary_patch_loop {
            boundary_patch::collect_loops(
                segment.pair.token.as_str(),
                version,
                table,
                &mut inventory.boundary_patch_loops,
            );
        }
        if has_circular_pattern || has_rectangular_pattern {
            for record in table
                .records
                .iter()
                .filter(|record| record.type_id == pattern::COUNT_BINDING_TYPE)
            {
                if let Err(error) = inventory.pattern_operands.read_count_binding(
                    ctx,
                    segment.pair.token.as_str(),
                    record.payload,
                    version,
                ) {
                    RecordIssue::admit(
                        ctx,
                        &mut inventory.issues,
                        RecordIssueFamily::Feature {
                            type_id: crate::record_identity::RecordTypeId::from_bytes(
                                record.type_id,
                            ),
                        },
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc feature issue",
                        error,
                    )?;
                }
            }
        }
        if !has_rectangular_pattern {
            continue;
        }
        let operand_references = inventory
            .pattern_features
            .iter()
            .filter(|pattern| {
                pattern.identity.segment_token.as_str() == segment.pair.token.as_str()
                    && pattern.family == PmDcPatternFamily::Rectangular
            })
            .flat_map(|pattern| {
                pattern
                    .property_slots
                    .iter()
                    .filter_map(|reference| reference.record_ordinal())
            })
            .collect::<HashSet<_>>();
        for record in &table.records {
            if !operand_references.contains(&record.ordinal) || !pattern::is_operand(record.type_id)
            {
                continue;
            }
            if let Err(error) = inventory.pattern_operands.read(
                ctx,
                segment.pair.token.as_str(),
                record.ordinal,
                record.type_id,
                record.payload,
                version,
            ) {
                RecordIssue::admit(
                    ctx,
                    &mut inventory.issues,
                    RecordIssueFamily::Feature {
                        type_id: crate::record_identity::RecordTypeId::from_bytes(record.type_id),
                    },
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor PmDc feature issue",
                    error,
                )?;
            }
        }
        for pattern in inventory.pattern_features.iter().filter(|pattern| {
            pattern.identity.segment_token.as_str() == segment.pair.token.as_str()
                && pattern.family == PmDcPatternFamily::Rectangular
        }) {
            if let Err(error) = inventory
                .pattern_operands
                .validate_suppression(pattern, &inventory.properties)
            {
                RecordIssue::admit(
                    ctx,
                    &mut inventory.issues,
                    RecordIssueFamily::Feature {
                        type_id: pattern.identity.type_id.clone(),
                    },
                    &pattern.identity.segment_token,
                    pattern.identity.record_ordinal,
                    "admit Inventor PmDc feature issue",
                    error,
                )?;
            }
        }
    }
    sheet_metal::unfold::admit(
        ctx,
        document,
        &mut inventory.sheet_metal_unfold_rules,
        &mut inventory.sheet_metal_unfold_selections,
        &mut inventory.issues,
    )?;
    mirror::admit_operands(ctx, document, &mut inventory)?;
    sheet_metal::contour::read_attachments(ctx, document, history, &mut inventory)?;
    sheet_metal::plate_inputs::read(ctx, document, history, &mut inventory)?;
    Ok(inventory)
}

fn push_n<'a, T>(
    cursor: &mut Cursor<'a>,
    count: usize,
    out: &mut Vec<T>,
    read: fn(&mut Cursor<'a>, &'static str) -> Result<T, CodecError>,
    field: &'static str,
) -> Result<(), CodecError> {
    for _ in 0..count {
        out.push(read(cursor, field)?);
    }
    Ok(())
}

fn parse_pattern_feature(
    source: View<'_>,
    version: u8,
    family: PmDcPatternFamily,
) -> Result<PmDcPatternFeaturePayload, CodecError> {
    const SLOT: &str = "pattern-feature property slot";
    const VALUE: &str = "pattern-feature extension value";
    crate::pmdc::parse_state_record(
        source,
        version,
        "pattern-feature state",
        "pattern feature",
        |cursor, header, state| {
            let outline_value = cursor.u32("pattern-feature outline value")?;
            let properties = reference_list(cursor, 2, "pattern-feature properties")?;
            let value = cursor.u32("pattern-feature value")?;
            let participants = reference_list(cursor, 2, "pattern-feature participants")?;
            let mut property_slots = Vec::new();
            push_n(cursor, 6, &mut property_slots, Cursor::reference, SLOT)?;
            let control = cursor.u8("pattern-feature control")?;
            let mut extension_values = Vec::new();
            match family {
                PmDcPatternFamily::Rectangular if version >= 29 => {
                    push_n(cursor, 12, &mut property_slots, Cursor::reference, SLOT)?;
                    push_n(cursor, 8, &mut extension_values, Cursor::u32, VALUE)?;
                    push_n(cursor, 14, &mut property_slots, Cursor::reference, SLOT)?;
                    if version >= 30 {
                        push_n(cursor, 6, &mut extension_values, Cursor::u32, VALUE)?;
                    }
                }
                PmDcPatternFamily::Rectangular => {
                    let remaining = if version > 20 { 26 } else { 20 };
                    push_n(
                        cursor,
                        remaining,
                        &mut property_slots,
                        Cursor::reference,
                        SLOT,
                    )?;
                }
                PmDcPatternFamily::Circular => {
                    while cursor.remaining() >= 4 {
                        property_slots.push(cursor.reference(SLOT)?);
                    }
                }
                PmDcPatternFamily::Mirror => {
                    push_n(cursor, 5, &mut property_slots, Cursor::reference, SLOT)?;
                    if version > 20 {
                        push_n(cursor, 6, &mut extension_values, Cursor::u32, VALUE)?;
                    }
                    if version >= 29 {
                        push_n(cursor, 1, &mut property_slots, Cursor::reference, SLOT)?;
                        push_n(cursor, 8, &mut extension_values, Cursor::u32, VALUE)?;
                        push_n(cursor, 1, &mut property_slots, Cursor::reference, SLOT)?;
                    } else {
                        push_n(cursor, 2, &mut property_slots, Cursor::reference, SLOT)?;
                    }
                }
            }
            Ok(PmDcPatternFeaturePayload {
                save_version_major: version,
                header,
                state,
                outline_value,
                properties,
                value,
                participants,
                family,
                property_slots,
                control,
                extension_values,
            })
        },
    )
}

pub(crate) fn parse_feature(
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePayload, CodecError> {
    crate::pmdc::parse_state_record(
        source,
        version,
        "feature state",
        "feature",
        |cursor, header, state| {
            let outline_value = cursor.u32("feature outline value")?;
            let properties = reference_list(cursor, 2, "feature property list")?;
            let value = cursor.u32("feature value")?;
            Ok(PmDcFeaturePayload {
                save_version_major: version,
                header,
                state,
                outline_value,
                properties,
                value,
            })
        },
    )
}

fn parse_terminator(
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeatureTerminatorPayload, CodecError> {
    crate::pmdc::parse_state_record(
        source,
        version,
        "feature terminator state",
        "feature terminator",
        |_, header, state| {
            Ok(PmDcFeatureTerminatorPayload {
                save_version_major: version,
                header,
                state,
            })
        },
    )
}

pub(super) type PropertyParser =
    for<'a> fn(&DecodeContext<'a>, View<'a>, u8) -> Result<PmDcFeaturePropertyPayload, CodecError>;

#[derive(Clone, Copy)]
pub(super) enum PropertyDispatch {
    Cursor(
        &'static str,
        fn(&mut Cursor<'_>) -> Result<PmDcFeaturePropertyKind, CodecError>,
    ),
    References(PmDcFeatureReferenceFamily),
    Enumeration(PmDcFeatureEnumFamily),
    TerminatedEnum(&'static str, PmDcFeatureEnumFamily),
    Boolean(&'static str, bool),
    Full(PropertyParser),
}

impl PropertyDispatch {
    pub(super) fn parse(
        self,
        ctx: &DecodeContext<'_>,
        source: View<'_>,
        version: u8,
    ) -> Result<PmDcFeaturePropertyPayload, CodecError> {
        match self {
            Self::Cursor(record, read) => parse_property(source, version, record, read),
            Self::References(family) => parse_references(source, version, family),
            Self::Enumeration(family) => parse_enumeration(source, version, family),
            Self::TerminatedEnum(record, family) => {
                parse_terminated_enumeration(source, version, record, family)
            }
            Self::Boolean(record, require_empty_name) => {
                parse_boolean_property(ctx, source, version, record, require_empty_name)
            }
            Self::Full(parser) => parser(ctx, source, version),
        }
    }
}

fn feature_property_parser(type_id: [u8; 16]) -> Option<PropertyDispatch> {
    use PmDcFeatureEnumFamily as Enum;
    use PmDcFeatureReferenceFamily as Ref;
    use PropertyDispatch as D;
    match type_id {
        loft_sweep::SECTION_LIST_TYPE => Some(D::References(Ref::LoftSections)),
        loft_sweep::SECTION_TYPE => Some(D::Full(loft_sweep::parse_section)),
        loft_sweep::FACE_LOOP_PARTICIPANT_TYPE => {
            Some(D::Full(loft_sweep::parse_face_loop_participant))
        }
        loft_sweep::FACE_LOOP_GROUP_TYPE => Some(D::Full(loft_sweep::parse_face_loop_group)),
        loft_sweep::POINT_MAP_TYPE => Some(D::References(Ref::MappedPoints)),
        loft_sweep::MAPPED_POINT_TYPE => Some(D::Cursor(
            "loft mapped point",
            loft_sweep::parse_mapped_point,
        )),
        loft_sweep::LOFT_MODE_TYPE
        | loft_sweep::SECTION_CONDITION_TYPE
        | loft_sweep::SWEEP_MODE_TYPE
        | loft_sweep::SWEEP_ORIENTATION_TYPE
        | loft_sweep::SWEEP_SCALING_TYPE
        | AUXILIARY_ENUM_TYPE
        | revolve::CONTROL_TYPE => Some(D::Enumeration(Enum::Auxiliary)),
        PART_OPERATION_TYPE => Some(D::Enumeration(Enum::PartOperation)),
        EXTENT_TYPE => Some(D::Enumeration(Enum::Extent)),
        HOLE_TYPE => Some(D::Enumeration(Enum::Hole)),
        [0x50, 0xa8, 0x7a, 0xca, 0xd2, 0x11, 0x52, 0x2d, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09] => {
            Some(D::References(Ref::VariableFilletSets))
        }
        [0xb2, 0xe9, 0x99, 0xb7, 0xd2, 0x11, 0x52, 0x2d, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09] => {
            Some(D::Cursor(
                "variable fillet set",
                fillet::variable::parse_set,
            ))
        }
        [0x12, 0x31, 0x6e, 0xba, 0xd2, 0x11, 0xde, 0x2c, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09] => {
            Some(D::Cursor(
                "fillet stations",
                fillet::variable::parse_stations,
            ))
        }
        [0x2c, 0x9a, 0xb9, 0x91, 0xd2, 0x11, 0xde, 0x2c, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09] => {
            Some(D::Cursor("fillet station", fillet::variable::parse_station))
        }
        FILLET_TYPE => Some(D::Enumeration(Enum::Fillet)),
        CHAMFER_TYPE => Some(D::TerminatedEnum("chamfer enumeration", Enum::Chamfer)),
        FILLET_EDGE_SELECTION_TYPE
        | face_draft::CONSTRUCTION_TYPE
        | face_draft::HOLD_TYPE
        | face_draft::CONTROL_16_TYPE => {
            Some(D::Cursor("wide enumeration", parse_wide_enumeration))
        }
        PLATE_SIDE_TYPE => Some(D::Enumeration(Enum::PlateSide)),
        BOOLEAN_TYPE => Some(D::Boolean("feature Boolean", false)),
        coil::EXTENT_TYPE => Some(D::TerminatedEnum("coil extent", Enum::Auxiliary)),
        BOUNDARY_PATCH_TYPE => Some(D::References(Ref::BoundaryPatch)),
        SELECTION_LIST_TYPE => Some(D::References(Ref::SelectionList)),
        hole::CENTERS_TYPE => Some(D::References(Ref::HoleCenters)),
        FEATURE_DIMENSIONS_TYPE => Some(D::References(Ref::FeatureDimensions)),
        OBJECT_COLLECTION_TYPE => Some(D::References(Ref::ObjectCollection)),
        BODY_SET_TYPE => Some(D::Cursor("body set", parse_body_set)),
        FILLET_EDGE_SETS_TYPE => Some(D::References(Ref::FilletEdgeSets)),
        [0xe4, 0x69, 0xa1, 0xb3, 0xd1, 0x11, 0x38, 0x29, 0x60, 0x00, 0x8c, 0xb8, 0x01, 0xf3, 0x1b, 0xb0] => {
            Some(D::Enumeration(Enum::ShellDirection))
        }
        RDX_VARIABLE_TYPE => Some(D::Full(parse_rdx_variable)),
        SURFACE_BODY_TYPE => Some(D::Cursor("feature surface body", parse_surface_body)),
        PROFILE_SELECTION_TYPE | PLATE_PROFILE_SELECTION_TYPE => {
            Some(D::Cursor("profile selection", parse_profile_selection))
        }
        PLACEMENT_TYPE => Some(D::Cursor("feature placement", parse_placement)),
        FILLET_EDGE_SET_TYPE => Some(D::Full(parse_fillet_edge_set)),
        EDGE_COLLECTION_TYPE => Some(D::References(Ref::EdgeCollection)),
        FACE_COLLECTION_TYPE => Some(D::References(Ref::FaceCollection)),
        EDGE_ITEM_TYPE => Some(D::Cursor("edge item", parse_edge_item)),
        FACE_ITEM_TYPE => Some(D::Full(parse_face_item)),
        TERMINATION_FLAG_TYPE => Some(D::Cursor("termination flag", parse_termination_flag)),
        WORK_AXIS_TYPE => Some(D::Full(parse_work_axis)),
        WORK_POINT_TYPE => Some(D::Full(parse_work_point)),
        CIRCULAR_PATTERN_MODE_TYPE => Some(D::Cursor(
            "circular-pattern mode",
            parse_circular_pattern_mode,
        )),
        _ => sheet_metal::property_parser(type_id)
            .or_else(|| split::property_parser(type_id))
            .or_else(|| motion::parser(type_id))
            .or_else(|| thicken::property_parser(type_id)),
    }
}

fn property(
    version: u8,
    header: PmDcContentHeader,
    kind: PmDcFeaturePropertyKind,
) -> PmDcFeaturePropertyPayload {
    PmDcFeaturePropertyPayload {
        save_version_major: version,
        header,
        kind,
    }
}

fn parse_property(
    source: View<'_>,
    version: u8,
    record: &str,
    kind: impl FnOnce(&mut Cursor<'_>) -> Result<PmDcFeaturePropertyKind, CodecError>,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let kind = kind(&mut cursor)?;
    cursor.finish(record)?;
    Ok(property(version, header, kind))
}

fn parse_state_property(
    source: View<'_>,
    version: u8,
    record: &str,
    kind: impl FnOnce(&mut Cursor<'_>) -> Result<PmDcFeaturePropertyKind, CodecError>,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = state_content_header(&mut cursor, version)?;
    let kind = kind(&mut cursor)?;
    cursor.finish(record)?;
    Ok(property(version, header, kind))
}

fn enumeration_fields(
    cursor: &mut Cursor<'_>,
    field: &'static str,
) -> Result<(i16, u16), CodecError> {
    Ok((cursor.i16(field)?, cursor.u16(field)?))
}

fn parse_enumeration(
    source: View<'_>,
    version: u8,
    family: PmDcFeatureEnumFamily,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "feature enumeration", |cursor| {
        let (type_value, value) = enumeration_fields(cursor, "feature enumeration")?;
        Ok(PmDcFeaturePropertyKind::Enumeration {
            family,
            type_value,
            value,
        })
    })
}

fn parse_terminated_enumeration(
    source: View<'_>,
    version: u8,
    record: &'static str,
    family: PmDcFeatureEnumFamily,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, record, |cursor| {
        let (type_value, value) = enumeration_fields(cursor, record)?;
        let terminal = cursor.u32(record)?;
        if terminal != 0 {
            return Err(CodecError::malformed(format_args!(
                "Inventor PmDc {record} terminal value is {terminal}"
            )));
        }
        Ok(PmDcFeaturePropertyKind::Enumeration {
            family,
            type_value,
            value,
        })
    })
}

fn parse_circular_pattern_mode(
    cursor: &mut Cursor<'_>,
) -> Result<PmDcFeaturePropertyKind, CodecError> {
    let (type_value, value) = enumeration_fields(cursor, "circular-pattern mode")?;
    let mut values = Vec::new();
    while cursor.remaining() >= 4 {
        values.push(cursor.u32("circular-pattern mode extension value")?);
    }
    Ok(PmDcFeaturePropertyKind::CircularPatternMode {
        type_value,
        value,
        values,
    })
}

fn parse_wide_enumeration(cursor: &mut Cursor<'_>) -> Result<PmDcFeaturePropertyKind, CodecError> {
    let type_value = cursor.u32("wide enumeration type value")?;
    let value = cursor.u32("wide enumeration value")?;
    Ok(PmDcFeaturePropertyKind::WideEnumeration { type_value, value })
}

fn parse_boolean_property(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
    record: &'static str,
    require_empty_name: bool,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, record, |cursor| {
        let (name, name_value) = if crate::pmdc::class_offsets::stores_class_offsets(version) {
            (String::new(), 0)
        } else if require_empty_name {
            let name_count = cursor.u32("split Boolean name count")?;
            let name_value = cursor.u32("split Boolean name value")?;
            if name_count != 0 || name_value != 0 {
                return Err(CodecError::malformed(
                    "Inventor PmDc split Boolean requires an empty name and zero name value",
                ));
            }
            (String::new(), name_value)
        } else {
            (
                cursor.utf16(ctx, "feature Boolean name")?,
                cursor.u32("feature Boolean name value")?,
            )
        };
        let raw = cursor.u8("feature Boolean raw value")?;
        if raw > 1 {
            return Err(CodecError::malformed(format_args!(
                "Inventor PmDc {record} value is {raw}"
            )));
        }
        Ok(PmDcFeaturePropertyKind::Boolean {
            name,
            name_value,
            value: raw != 0,
        })
    })
}

fn parse_references(
    source: View<'_>,
    version: u8,
    family: PmDcFeatureReferenceFamily,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "feature-property references", |cursor| {
        let items = reference_list(cursor, 2, "feature-property references")?;
        Ok(PmDcFeaturePropertyKind::References { family, items })
    })
}

fn parse_body_set(cursor: &mut Cursor<'_>) -> Result<PmDcFeaturePropertyKind, CodecError> {
    let value = cursor.u32("body-set value")?;
    let items = reference_list(cursor, 2, "body-set members")?;
    Ok(PmDcFeaturePropertyKind::BodySet { value, items })
}

fn parse_rdx_variable(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "feature RDx variable", |cursor| {
        let name = cursor.utf16(ctx, "feature RDx variable name")?;
        let name_value = if crate::pmdc::class_offsets::stores_class_offsets(version) {
            0
        } else {
            cursor.u32("feature RDx variable name value")?
        };
        let nominal_value = cursor.u32("feature RDx variable nominal value")?;
        let model_value = cursor.u32("feature RDx variable model value")?;
        Ok(PmDcFeaturePropertyKind::RdxVariable {
            name,
            name_value,
            nominal_value,
            model_value,
        })
    })
}

fn parse_surface_body(cursor: &mut Cursor<'_>) -> Result<PmDcFeaturePropertyKind, CodecError> {
    let body = cursor.reference("feature surface body reference")?;
    Ok(PmDcFeaturePropertyKind::SurfaceBody { body })
}

fn parse_profile_selection(cursor: &mut Cursor<'_>) -> Result<PmDcFeaturePropertyKind, CodecError> {
    let entity_link = cursor.reference("profile selection entity link")?;
    let value = cursor.u8("profile selection value")?;
    Ok(PmDcFeaturePropertyKind::ProfileSelection { entity_link, value })
}

pub(crate) fn parse_kernel_entity_link(
    source: View<'_>,
    version: u8,
) -> Result<PmDcKernelEntityLinkPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header_value = cursor.u32("kernel entity link header value")?;
    let header_id = cursor.u16("kernel entity link header id")?;
    let selection_source = cursor.u32("kernel entity link selection source")?;
    let state = cursor.u8("kernel entity link state")?;
    let body = cursor.reference("kernel entity link body reference")?;
    let entity_id = cursor.u32("kernel entity link entity id")?;
    let entity_type = cursor.u32("kernel entity link entity type")?;
    cursor.finish("kernel entity link")?;
    Ok(PmDcKernelEntityLinkPayload {
        save_version_major: version,
        header_value,
        header_id,
        selection_source,
        state,
        body,
        entity_id,
        entity_type,
    })
}

pub(crate) fn parse_work_plane(
    source: View<'_>,
    version: u8,
) -> Result<PmDcWorkPlanePayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("work plane entity flags")?;
    let mut values = entity_values(&mut cursor, version, "work plane value")?;
    let marker = frame_marker(&mut cursor, "work plane frame marker")?;
    values.push(cursor.u32("work plane value")?);
    let origin = cursor.f64_array("work plane origin")?;
    let u_axis = cursor.f64_array("work plane u axis")?;
    let v_axis = cursor.f64_array("work plane v axis")?;
    cursor.finish("work plane")?;
    Ok(PmDcWorkPlanePayload {
        save_version_major: version,
        header,
        entity_flags,
        values,
        marker,
        origin,
        u_axis,
        v_axis,
    })
}

pub(crate) fn parse_work_axis(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "work axis", |cursor| {
        let entity_flags = cursor.u32("work axis entity flags")?;
        let values = entity_values(cursor, version, "work axis value")?;
        let references = reference_list(cursor, 2, "work axis references")?;
        let marker = frame_marker(cursor, "work axis frame marker")?;
        let origin = cursor.f64_array("work axis origin")?;
        let span = cursor.f64_array("work axis span")?;
        let state = cursor.u8("work axis state")?;
        Ok(PmDcFeaturePropertyKind::WorkAxis {
            entity_flags,
            values,
            references,
            marker,
            origin,
            span,
            state,
        })
    })
}

pub(crate) fn parse_work_point(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "work point", |cursor| {
        let extension_len: usize = if version > 21 { 4 } else { 0 };
        let min_len = work_point::LEN
            .checked_add(extension_len)
            .ok_or_else(|| CodecError::malformed("Inventor PmDc work point length overflows"))?;
        if cursor.remaining() < min_len {
            return Err(CodecError::malformed(format_args!(
                "Inventor PmDc work point body has {} bytes before its reference lists",
                cursor.remaining()
            )));
        }
        let entity_flags = cursor.u32("work point entity flags")?;
        let values = entity_values(cursor, version, "work point value")?;
        let origin = cursor.f64_array("work point origin")?;
        let references = [
            reference_list(cursor, 2, "work point references")?,
            reference_list(cursor, 2, "work point references")?,
        ];
        Ok(PmDcFeaturePropertyKind::WorkPoint {
            entity_flags,
            values,
            origin,
            references,
        })
    })
}

fn parse_termination_flag(cursor: &mut Cursor<'_>) -> Result<PmDcFeaturePropertyKind, CodecError> {
    let value = cursor.u8("termination flag value")?;
    Ok(PmDcFeaturePropertyKind::TerminationFlag { value })
}

fn parse_surface(
    source: View<'_>,
    version: u8,
) -> Result<Option<PmDcFeaturePropertyPayload>, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let references = [
        cursor.reference("surface reference")?,
        cursor.reference("surface reference")?,
        cursor.reference("surface reference")?,
    ];
    let extension = (version >= SURFACE_EXTENSION_FIRST_MAJOR)
        .then(|| cursor.u32("surface extension"))
        .transpose()?;
    let state = cursor.u8("surface state")?;
    let form = cursor.u32("surface form")?;
    let parameter_bytes = match form {
        FORM_29_SURFACE_FORM => Some(FORM_29_PARAMETER_BYTES),
        FORM_73_SURFACE_FORM => Some(FORM_73_PARAMETER_BYTES),
        _ => None,
    };
    if let Some(parameter_bytes) = parameter_bytes {
        let value = cursor.u32("surface value")?;
        if cursor.remaining() != parameter_bytes {
            return Err(CodecError::malformed(format_args!(
                "Inventor PmDc form {form} surface has {} class-parameter bytes, expected {parameter_bytes}",
                cursor.remaining()
            )));
        }
        return Ok(Some(property(
            version,
            header,
            PmDcFeaturePropertyKind::ParametricSurface {
                references,
                extension,
                state,
                surface_form: form,
                value,
            },
        )));
    }
    if form != PLANE_SURFACE_FORM {
        return Ok(None);
    }
    let value = cursor.u32("surface value")?;
    let origin = cursor.f64_array("surface plane origin")?;
    let u_axis = cursor.f64_array("surface plane u axis")?;
    let v_axis = cursor.f64_array("surface plane v axis")?;
    cursor.finish("plane surface")?;
    Ok(Some(property(
        version,
        header,
        PmDcFeaturePropertyKind::PlaneSurface {
            references,
            extension,
            state,
            surface_form: form,
            value,
            origin,
            u_axis,
            v_axis,
        },
    )))
}

const NARROW_ENTITY_STYLE_LINK_MAJOR: u8 = 10;

fn parse_entity_style_link(
    source: View<'_>,
    version: u8,
) -> Result<PmDcEntityStyleLinkPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = linked_header(&mut cursor, version)?;
    // Segment major version 10 stores the value and the associative identifier
    // as u16 values.
    let (value, associative_id) = if version == NARROW_ENTITY_STYLE_LINK_MAJOR {
        (
            u32::from(cursor.u16("entity-style link value")?),
            u32::from(cursor.u16("entity-style link associative id")?),
        )
    } else {
        (
            cursor.u32("entity-style link value")?,
            cursor.u32("entity-style link associative id")?,
        )
    };
    let entity_type = cursor.u32("entity-style link entity type")?;
    cursor.finish("entity-style link")?;
    Ok(PmDcEntityStyleLinkPayload {
        save_version_major: version,
        header,
        value,
        associative_id,
        entity_type,
    })
}

fn parse_placement(cursor: &mut Cursor<'_>) -> Result<PmDcFeaturePropertyKind, CodecError> {
    let [transform, point, value] = cursor.references("feature placement reference")?;
    Ok(PmDcFeaturePropertyKind::Placement {
        transform,
        point,
        value,
    })
}

pub(crate) const FILLET_EDGE_SET_NO_CONTINUITY_MAJOR: u8 = 10;

fn parse_fillet_edge_set(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "fillet edge set", |cursor| {
        let edges = cursor.reference("fillet edge-set edges reference")?;
        let radius = cursor.reference("fillet edge-set radius reference")?;
        let selection = cursor.reference("fillet edge-set selection reference")?;
        // Segment major version 10 stores no continuity reference.
        let continuity = if version == FILLET_EDGE_SET_NO_CONTINUITY_MAJOR {
            crate::pmdc::PmDcReference::from_packed(0)
        } else {
            cursor.reference("fillet edge-set continuity reference")?
        };
        let option = if version >= 23 {
            Some(cursor.reference("fillet edge-set option reference")?)
        } else {
            None
        };
        Ok(PmDcFeaturePropertyKind::FilletEdgeSet {
            edges,
            radius,
            selection,
            continuity,
            option,
        })
    })
}

fn parse_edge_item(cursor: &mut Cursor<'_>) -> Result<PmDcFeaturePropertyKind, CodecError> {
    let index_references = u32_list(cursor, 2, "edge-item index references")?;
    let index_reference_value = if index_references.values().is_empty() {
        -1
    } else {
        cursor.i32("edge-item index reference value")?
    };
    let value = cursor.u32("edge-item value")?;
    Ok(PmDcFeaturePropertyKind::EdgeItem {
        index_references,
        index_reference_value,
        value,
    })
}

fn parse_face_item(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_property(source, version, "face item", |cursor| {
        let index_references = u32_list(cursor, 2, "face-item index references")?;
        if !index_references.values().is_empty() && cursor.i32("face-item terminal value")? != -1 {
            return Err(CodecError::malformed(
                "Inventor PmDc face item has an invalid terminal value",
            ));
        }
        Ok(PmDcFeaturePropertyKind::FaceItem { index_references })
    })
}

const BASE_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x2d, 0x11, 0xa9, 0x0c, 0xd0, 0x11, 0x8b, 0x83, 0x00, 0x08, 0x19, 0xb0, 0x05, 0x24, 0xdc, 0x09,
]));
const EXTRUSION_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x31, 0x11, 0xa9, 0x0c, 0xd0, 0x11, 0x8b, 0x83, 0x00, 0x08, 0x19, 0xb0, 0x05, 0x24, 0xdc, 0x09,
]));
const SURFACE_EXTRUSION_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xf0, 0xa4, 0x97, 0xe5, 0xd4, 0x11, 0xd8, 0x84, 0x10, 0x00, 0xfa, 0xa5, 0xbb, 0xa6, 0x47, 0xb5,
]));
const RECTANGULAR_PATTERN_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xda, 0xc2, 0x7a, 0x76, 0xd2, 0x11, 0x0d, 0x2e, 0x60, 0x00, 0x2a, 0xab, 0x01, 0xf3, 0x1b, 0xb0,
]));
const FILLET_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xdc, 0x15, 0xf7, 0xf1, 0xd1, 0x11, 0x42, 0x05, 0x00, 0x08, 0x30, 0xb0, 0x05, 0x24, 0xdc, 0x09,
]));
pub(crate) const CORNER_ROUND_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xb5, 0x4d, 0xd6, 0xf6, 0xd3, 0x11, 0xc4, 0x96, 0x60, 0x00, 0xf2, 0xb2, 0x1d, 0x6e, 0xef, 0xb0,
]));
const REVOLVE_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x5f, 0x01, 0x54, 0x00, 0xd2, 0x11, 0x25, 0x1c, 0x60, 0x00, 0x67, 0xb7, 0x9b, 0x49, 0xeb, 0xb0,
]));
const PLATE_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xc6, 0x5f, 0x58, 0x55, 0xd3, 0x11, 0x73, 0x0c, 0x60, 0x00, 0x3a, 0xa9, 0x9d, 0xcc, 0xef, 0xb0,
]));
const CHAMFER_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x3f, 0x71, 0x00, 0xf9, 0xd2, 0x11, 0x8b, 0x6f, 0x60, 0x00, 0xf0, 0xa8, 0x9d, 0xcc, 0xef, 0xb0,
]));
pub(crate) const CORNER_CHAMFER_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x85, 0x98, 0xcc, 0x98, 0xd3, 0x11, 0xeb, 0xa8, 0x60, 0x00, 0xf4, 0xb2, 0x1d, 0x6e, 0xef, 0xb0,
]));
pub(crate) const HOLE_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x1a, 0x7d, 0x75, 0x1f, 0xd2, 0x11, 0x9c, 0x54, 0xa0, 0x00, 0x20, 0x80, 0x36, 0x03, 0xc8, 0xc9,
]));
pub(crate) const THREAD_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x06, 0x19, 0xaa, 0x28, 0xd4, 0x11, 0xc7, 0x7a, 0x60, 0x00, 0xc4, 0xa4, 0xca, 0xe1, 0xfb, 0xb0,
]));
pub(crate) const THICKEN_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xec, 0xf4, 0x81, 0x72, 0x9c, 0x4d, 0x5f, 0x92, 0x5f, 0x21, 0x92, 0xb4, 0xa8, 0x30, 0x96, 0xac,
]));
const THICKEN_SURFACE_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x9e, 0xf0, 0x2c, 0xa8, 0xe0, 0x47, 0x86, 0x9b, 0xaa, 0x22, 0x23, 0x82, 0x3f, 0x55, 0x06, 0xd2,
]));
const SHELL_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x12, 0x96, 0x3c, 0xb8, 0xd1, 0x11, 0x8a, 0x28, 0x60, 0x00, 0x8b, 0xb8, 0x01, 0xf3, 0x1b, 0xb0,
]));

const NATIVE_CLASSES: &[([u8; 16], &str)] = &[
    (
        [
            0x07, 0xbf, 0x96, 0xd3, 0x34, 0x4d, 0x47, 0x45, 0xcb, 0x00, 0xa4, 0x85, 0x31, 0x19,
            0x8c, 0xd7,
        ],
        "BendPart",
    ),
    (
        [
            0x08, 0x43, 0xc7, 0xc2, 0x24, 0x4c, 0x2d, 0xee, 0x62, 0xb9, 0x5a, 0xb0, 0x11, 0x18,
            0xd1, 0x08,
        ],
        "Composite",
    ),
    (
        [
            0x06, 0x19, 0xaa, 0x28, 0xd4, 0x11, 0xc7, 0x7a, 0x60, 0x00, 0xc4, 0xa4, 0xca, 0xe1,
            0xfb, 0xb0,
        ],
        "Thread",
    ),
    (
        [
            0x2d, 0x11, 0xa9, 0x0c, 0xd0, 0x11, 0x8b, 0x83, 0x00, 0x08, 0x19, 0xb0, 0x05, 0x24,
            0xdc, 0x09,
        ],
        "Base",
    ),
    (
        [
            0x12, 0x96, 0x3c, 0xb8, 0xd1, 0x11, 0x8a, 0x28, 0x60, 0x00, 0x8b, 0xb8, 0x01, 0xf3,
            0x1b, 0xb0,
        ],
        "Shell",
    ),
    (
        [
            0x33, 0x67, 0x23, 0xc0, 0x7e, 0x40, 0xea, 0xcb, 0x2e, 0xff, 0x66, 0x9e, 0x9a, 0xdd,
            0x87, 0xf8,
        ],
        "Combine",
    ),
    (
        [
            0x3a, 0x6f, 0xed, 0x36, 0xd4, 0x11, 0x42, 0x88, 0x10, 0x00, 0xfc, 0xa5, 0xbb, 0xa6,
            0x47, 0xb5,
        ],
        "RevolveSurface",
    ),
    (delete_face::CLASS_BYTES, "DeleteFace"),
    (
        [
            0x7f, 0x58, 0x80, 0x68, 0xb7, 0x43, 0x78, 0xa0, 0x55, 0x95, 0x15, 0x94, 0x6f, 0x7a,
            0x1c, 0x12,
        ],
        "SheetMetalCorner",
    ),
    (
        [
            0x82, 0xdf, 0x98, 0x9f, 0xd3, 0x11, 0x00, 0x5b, 0x00, 0x08, 0x92, 0x8f, 0x8b, 0x1f,
            0x0f, 0x69,
        ],
        "SheetMetalCornerSeam",
    ),
    (sheet_metal::HEM_CLASS_BYTES, "SheetMetalHem"),
    (
        [
            0x85, 0x5b, 0x33, 0xe7, 0x04, 0x45, 0xdf, 0x5c, 0x25, 0xb4, 0x8c, 0xb8, 0xa8, 0xb2,
            0x69, 0x22,
        ],
        "Decal",
    ),
    (
        [
            0x8c, 0x39, 0x5e, 0x28, 0x4c, 0x4f, 0xeb, 0x8b, 0xc9, 0x81, 0x4c, 0xab, 0xad, 0xec,
            0x94, 0x39,
        ],
        "Emboss",
    ),
    (
        [
            0x94, 0x26, 0xc2, 0xb6, 0xd2, 0x11, 0x26, 0x36, 0x60, 0x00, 0x2c, 0xab, 0x01, 0xf3,
            0x1b, 0xb0,
        ],
        "CircularPattern",
    ),
    (
        [
            0xa3, 0x26, 0xc2, 0xb6, 0xd2, 0x11, 0x26, 0x36, 0x60, 0x00, 0x2c, 0xab, 0x01, 0xf3,
            0x1b, 0xb0,
        ],
        "Mirror",
    ),
    (
        [
            0xaa, 0xf2, 0x10, 0x93, 0xd3, 0x44, 0x20, 0x9a, 0x04, 0xcc, 0x79, 0x96, 0x56, 0xcd,
            0x7e, 0x09,
        ],
        FLAT_PATTERN_DEFINITION_KIND,
    ),
    (
        [
            0xb5, 0x4d, 0xd6, 0xf6, 0xd3, 0x11, 0xc4, 0x96, 0x60, 0x00, 0xf2, 0xb2, 0x1d, 0x6e,
            0xef, 0xb0,
        ],
        "CornerRound",
    ),
    (
        [
            0xba, 0xa8, 0x71, 0x83, 0xd3, 0x11, 0x34, 0x7b, 0xc0, 0x00, 0xe3, 0x95, 0x45, 0xdf,
            0x72, 0x4f,
        ],
        "Split",
    ),
    (
        [
            0xc6, 0x5f, 0x58, 0x55, 0xd3, 0x11, 0x73, 0x0c, 0x60, 0x00, 0x3a, 0xa9, 0x9d, 0xcc,
            0xef, 0xb0,
        ],
        "SheetMetalPlate",
    ),
    (coil::CLASS_BYTES, "Coil"),
    (
        [
            0xda, 0xc2, 0x7a, 0x76, 0xd2, 0x11, 0x0d, 0x2e, 0x60, 0x00, 0x2a, 0xab, 0x01, 0xf3,
            0x1b, 0xb0,
        ],
        "RectangularPattern",
    ),
    (
        [
            0xde, 0xa6, 0xa6, 0x8f, 0x4c, 0x4b, 0x52, 0x91, 0x88, 0xca, 0x31, 0xb5, 0x63, 0x01,
            0x98, 0xc8,
        ],
        "Move",
    ),
    (
        [
            0xe0, 0xd1, 0x68, 0xd9, 0xd4, 0x11, 0xe2, 0x35, 0x00, 0x00, 0x41, 0x8c, 0x74, 0x73,
            0x65, 0x64,
        ],
        "Rib",
    ),
    (
        [
            0xe6, 0xda, 0x3f, 0x26, 0x92, 0x4b, 0x5d, 0xab, 0x8e, 0x1b, 0xc5, 0xa9, 0x3f, 0xea,
            0xd7, 0xde,
        ],
        "Rotate",
    ),
    (
        [
            0xe8, 0x99, 0xdb, 0xdf, 0xd3, 0x11, 0x65, 0xaf, 0xc0, 0x00, 0x01, 0x85, 0xe8, 0x9c,
            0x6b, 0x4f,
        ],
        "Tagging",
    ),
    (
        [
            0xe9, 0x9f, 0x83, 0x2b, 0x7a, 0x42, 0x95, 0xa1, 0xd9, 0x76, 0x33, 0x83, 0xbe, 0xa1,
            0x7c, 0xce,
        ],
        "MoveBody",
    ),
    (
        [
            0xf2, 0x58, 0xf7, 0x4c, 0xd3, 0x11, 0x4f, 0x24, 0x60, 0x00, 0x47, 0xa9, 0x9d, 0xcc,
            0xef, 0xb0,
        ],
        "SheetMetalBend",
    ),
];

#[derive(Clone, Copy)]
pub(crate) enum FeatureFamily {
    Base,
    Extrusion,
    SurfaceExtrusion,
    Fillet,
    Chamfer,
    Hole,
    Plate,
    Bend,
    Thicken,
    Shell,
    Sweep,
    Loft,
    SurfaceLoft,
    Coil,
    Revolve,
    Motion,
    Combine,
    Split,
    Stitch,
    BoundaryPatch,
    FaceDraft,
}

impl FeatureFamily {
    pub(crate) fn class_ids(self) -> &'static [ClassId] {
        match self {
            Self::Base => &[BASE_CLASS_ID, derived::CLASS_ID],
            Self::Extrusion => &[EXTRUSION_CLASS_ID, sheet_cut::CLASS_ID],
            Self::SurfaceExtrusion => &[SURFACE_EXTRUSION_CLASS_ID],
            Self::Fillet => &[FILLET_CLASS_ID, CORNER_ROUND_CLASS_ID],
            Self::Chamfer => &[CHAMFER_CLASS_ID, CORNER_CHAMFER_CLASS_ID],
            Self::Hole => &[HOLE_CLASS_ID],
            Self::Plate => &[PLATE_CLASS_ID],
            Self::Bend => &[sheet_metal::BEND_CLASS],
            Self::Thicken => &[THICKEN_CLASS_ID, THICKEN_SURFACE_CLASS_ID],
            Self::Shell => &[SHELL_CLASS_ID],
            Self::Sweep => &[loft_sweep::slots::SWEEP_CLASS],
            Self::Loft => &[loft_sweep::slots::LOFT_CLASS],
            Self::SurfaceLoft => &[loft_sweep::slots::SURFACE_LOFT_CLASS],
            Self::Coil => &[coil::CLASS_ID],
            Self::Revolve => &[REVOLVE_CLASS_ID],
            Self::Motion => &[
                motion::MOVE_CLASS_ID,
                motion::MOVE_BODY_CLASS_ID,
                motion::ROTATE_CLASS_ID,
            ],
            Self::Combine => &[combine::CLASS_ID],
            Self::Split => &[split::CLASS_ID],
            Self::Stitch => &[stitch::CLASS_ID],
            Self::BoundaryPatch => &[boundary_patch::CLASS_ID],
            Self::FaceDraft => &[face_draft::CLASS_ID],
        }
    }

    pub(crate) fn output_slot(self, source: &PmDcFeature) -> usize {
        match self {
            Self::Base => 1,
            Self::Extrusion if source.properties.references().len() == 20 => 19,
            Self::Extrusion => 26,
            Self::SurfaceExtrusion => 16,
            Self::Fillet => 15,
            Self::Chamfer => 11,
            Self::Hole => 24,
            Self::Plate
                if source.properties.references().len() == 17
                    && source.properties.references()[6].index() == 0 =>
            {
                15
            }
            Self::Plate => 6,
            Self::Bend
                if source.properties.references().len()
                    == sheet_metal::operands::PlateForm::Body.bend_count() =>
            {
                sheet_metal::operands::PlateForm::Body.bend_result_slot()
            }
            Self::Bend => sheet_metal::operands::PlateForm::Collection.bend_result_slot(),
            Self::Thicken => 15,
            Self::Shell => 9,
            Self::Sweep => 15,
            Self::Loft => 13,
            Self::SurfaceLoft => 6,
            Self::Coil => 19,
            Self::Revolve => 17,
            Self::Motion if source.properties.references().len() == 13 => 8,
            Self::Motion => 0,
            Self::Combine => 0,
            Self::Split => 9,
            Self::Stitch => stitch::RESULT_SLOT,
            Self::BoundaryPatch => boundary_patch::RESULT_SLOT,
            Self::FaceDraft => face_draft::RESULT_SLOT,
        }
    }

    pub(crate) fn from_class_id(class_id: ClassId) -> Option<Self> {
        [
            Self::Base,
            Self::Extrusion,
            Self::SurfaceExtrusion,
            Self::Fillet,
            Self::Chamfer,
            Self::Hole,
            Self::Plate,
            Self::Bend,
            Self::Thicken,
            Self::Shell,
            Self::Sweep,
            Self::Loft,
            Self::SurfaceLoft,
            Self::Coil,
            Self::Revolve,
            Self::Motion,
            Self::Combine,
            Self::Split,
            Self::Stitch,
            Self::BoundaryPatch,
            Self::FaceDraft,
        ]
        .into_iter()
        .find(|family| family.class_ids().contains(&class_id))
    }
}

#[derive(Default)]
pub(crate) struct ProjectionIndex<'a> {
    result_model: Option<&'a CadIr>,
    result_states: Option<&'a dyn history_views::ResultStates>,
    thread_definitions: &'a [thread::Definition],
    edge_names: HashMap<
        (String, edge_selection::historical::EdgeKey),
        Option<operation::operands::GeneratedEdge>,
    >,
    dimensions: HashMap<(&'a str, u32), Option<&'a revolve::Dimension>>,
    sketch_entities: HashMap<(&'a str, u32), Option<&'a crate::sketch::PmDcSketchEntity>>,
    properties: HashMap<(&'a str, u32), Option<&'a PmDcFeatureProperty>>,
    parameters: HashMap<(&'a str, u32), Option<&'a crate::design::PmDcParameter>>,
    parameter_values: HashMap<&'a str, ParameterValue>,
    sketches: HashMap<(&'a str, u32), Option<&'a crate::sketch::PmDcSketch>>,
    sketch_ids: HashMap<&'a str, cadmpeg_ir::design::ids::SketchId>,
    sketches_by_id: HashMap<&'a str, &'a ReadSketch>,
    open_sketches: HashMap<&'a str, &'a ReadSketch>,
    neutral_entities: HashMap<&'a str, &'a ReadEntity>,
    incomplete_sketches: HashSet<(&'a str, u32)>,
    directions: HashMap<(&'a str, u32), Option<&'a crate::sketch::PmDcDirection>>,
    transforms: HashMap<(&'a str, u32), Option<&'a crate::sketch::PmDcTransform>>,
    entity_style_links: HashSet<(&'a str, u32)>,
    work_planes: HashMap<(&'a str, u32), Option<&'a PmDcWorkPlane>>,
    solid_wrappers: HashMap<(&'a str, u32), u64>,
    positions: HashMap<(&'a str, u32), u64>,
    profiles: profile::ProfileIndex<'a>,
    plate_sketches: HashMap<(&'a str, u32), u32>,
    operations: std::cell::RefCell<BTreeMap<String, operation::Operation>>,
    selection_reads: std::cell::RefCell<BTreeMap<String, loft_sweep::ResolvedSelection>>,
    plate_operands: std::cell::RefCell<HashMap<String, sheet_metal::operands::PlateOperands>>,
}

#[derive(Default)]
pub(crate) struct ProjectedSketches<'a> {
    pub(crate) sketches: &'a [ReadSketch],
    pub(crate) entities: &'a [ReadEntity],
    pub(crate) open_sketches: &'a [ReadSketch],
    pub(crate) open_entities: &'a [ReadEntity],
    pub(crate) profile_bodies: &'a [profile::ProfileBody],
    pub(crate) result_model: Option<&'a CadIr>,
    pub(crate) result_states: Option<&'a dyn history_views::ResultStates>,
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    inventory: &FeatureInventory,
    design: &DesignInventory,
    sketch: &SketchInventory,
    spatial: &crate::sketch::spatial::Inventory,
    parameters: &[ReadParameter],
    projected: &ProjectedSketches<'_>,
) -> Result<FeatureProjection, CodecError> {
    let ProjectedSketches {
        sketches,
        entities: sketch_entities,
        open_sketches,
        open_entities,
        profile_bodies,
        result_model,
        result_states,
    } = *projected;
    let total = inventory
        .features
        .len()
        .checked_add(inventory.pattern_features.len())
        .ok_or_else(|| CodecError::malformed("Inventor feature inventory count overflows"))?;
    let mut feature_tokens = HashSet::new();
    for token in inventory
        .features
        .iter()
        .map(|feature| feature.identity.segment_token.as_str())
        .chain(
            inventory
                .pattern_features
                .iter()
                .map(|feature| feature.identity.segment_token.as_str()),
        )
    {
        feature_tokens.insert(token);
    }
    if feature_tokens.len() > 1 {
        return Ok(FeatureProjection {
            feature_options: BTreeMap::new(),
            results: Vec::new(),
            unresolved_features: total,
            unresolved_states: 0,
            extrusion_losses: Vec::new(),
            revolve_losses: Vec::new(),
            edge_treatment_losses: Vec::new(),
            loft_losses: Vec::new(),
            refused_loft_sweeps: std::collections::HashSet::new(),
            split_losses: Vec::new(),
            operand_losses: Vec::new(),
            plate_losses: (!inventory.sheet_metal_flanges.is_empty())
                .then(|| {
                    InventorLossCode::FeatureSheetMetalNativeUnexplained.note(format!(
                        "Retained every sheet-metal feature as native; the projection stage is segments: the feature records span {} PmDc segments.",
                        feature_tokens.len()
                    ))
                })
                .into_iter()
                .collect(),
            mirror_losses: mirror::native_losses(
                &inventory.pattern_features,
                node::Nodes::EMPTY,
                &[],
            ),
            whole_edge_joints: HashSet::new(),
            nodes: Vec::new(),
            operations: BTreeMap::new(),
            selection_reads: BTreeMap::new(),
        });
    }

    let unique_properties = crate::record_identity::record_index(&inventory.properties);
    let unique_parameters = crate::record_identity::record_index(&design.parameters);
    let unique_sketches = crate::record_identity::record_index(&sketch.sketches);
    let unique_directions = crate::record_identity::record_index(&sketch.directions);
    let unique_work_planes = crate::record_identity::record_index(&inventory.work_planes);
    let unique_transforms = crate::record_identity::record_index(&sketch.transforms);
    let profile_entities = {
        let capacity = sketch_entities
            .len()
            .checked_add(open_entities.len())
            .ok_or_else(|| CodecError::malformed("Inventor sketch entity count overflows"))?;
        let mut all = Vec::with_capacity(capacity);
        all.extend_from_slice(sketch_entities);
        all.extend_from_slice(open_entities);
        all
    };
    let mut index = ProjectionIndex {
        result_model,
        result_states,
        thread_definitions: &inventory.thread_definitions,
        edge_names: HashMap::new(),
        sketch_entities: if inventory.properties.iter().any(|property| {
            matches!(
                property.kind,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::HoleCenters,
                    ..
                }
            )
        }) {
            unique_index(
                sketch
                    .entities
                    .iter()
                    .filter(|record| {
                        matches!(
                            record.kind,
                            crate::sketch::PmDcSketchEntityKind::Point { .. }
                        )
                    })
                    .map(|record| {
                        (
                            (
                                record.identity.segment_token.as_str(),
                                record.identity.record_ordinal,
                            ),
                            record,
                        )
                    }),
            )
        } else {
            HashMap::new()
        },
        dimensions: crate::record_identity::record_index(&inventory.dimensions),
        properties: unique_properties,
        parameters: unique_parameters,
        parameter_values: unique_index(
            parameters
                .iter()
                .map(|parameter| (parameter.native_ref.as_str(), parameter)),
        )
        .into_iter()
        .filter_map(|(record, parameter)| Some((record, parameter?.value()?)))
        .collect(),
        sketches: unique_sketches,
        sketch_ids: {
            let mut ids = HashMap::new();
            for sketch in sketches {
                if let Some(native) = sketch.native_ref.as_deref() {
                    let id = sketch.id.clone();
                    ids.insert(native, id);
                }
            }
            ids
        },
        sketches_by_id: sketches
            .iter()
            .map(|sketch| (sketch.id.as_str(), sketch))
            .collect(),
        open_sketches: open_sketches
            .iter()
            .filter_map(|sketch| sketch.native_ref.as_deref().map(|native| (native, sketch)))
            .collect(),
        neutral_entities: sketch_entities
            .iter()
            .map(|entity| (entity.id.as_str(), entity))
            .collect(),
        incomplete_sketches: extrusion::incomplete_sketches(&sketch.entities, sketch_entities),
        directions: unique_directions,
        transforms: unique_transforms,
        entity_style_links: {
            let mut links = HashSet::new();
            for record in &inventory.entity_style_links {
                let key = (
                    record.identity.segment_token.as_str(),
                    record.identity.record_ordinal,
                );
                links.insert(key);
            }
            for record in &inventory.kernel_entity_links {
                let key = (
                    record.identity.segment_token.as_str(),
                    record.identity.record_ordinal,
                );
                links.insert(key);
            }
            links
        },
        work_planes: unique_work_planes,
        solid_wrappers: HashMap::new(),
        positions: HashMap::new(),
        profiles: profile::ProfileIndex::new(
            profile_bodies,
            &inventory.kernel_entity_links,
            &inventory.entity_style_links,
            &sketch.entities,
            &profile_entities,
        ),
        plate_sketches: plate_sketches(inventory, sketch),
        operations: std::cell::RefCell::new(BTreeMap::new()),
        selection_reads: std::cell::RefCell::new(BTreeMap::new()),
        plate_operands: std::cell::RefCell::new(HashMap::new()),
    };
    let labels = crate::label::labels_by_owner(&inventory.labels);
    let token = feature_tokens.iter().next().copied();
    let history = match token {
        Some(token) => history::build(
            ctx,
            token,
            inventory,
            design,
            &sketch.sketches,
            &spatial.records,
        )?,
        None => history::History::default(),
    };
    let mut contours =
        sheet_metal::contour::project_all(ctx, inventory, &index, |token, ordinal| {
            labels
                .get(&(token, ordinal))
                .and_then(Option::as_ref)
                .copied()
        })?;
    let consumed = contours.consumed();
    index.edge_names = edge_selection::generated_names(inventory, &history, sketch, &consumed);
    let label_of = |ordinal: u32| {
        token.and_then(|token| {
            labels
                .get(&(token, ordinal))
                .and_then(Option::as_ref)
                .copied()
        })
    };
    if let Some(token) = token {
        index.positions = history
            .placements
            .iter()
            .map(|(ordinal, placement)| ((token, *ordinal), placement.ordinal))
            .collect();
    }
    index.solid_wrappers = extrusion::solid_result_wrappers(
        &inventory.features,
        |feature| {
            label_of(feature.identity.record_ordinal).is_some_and(|label| {
                matches!(
                    FeatureFamily::from_class_id(label.class_id()),
                    Some(FeatureFamily::Extrusion)
                )
            })
        },
        &index.properties,
        &index.positions,
    );
    let mut projected = Vec::new();
    let mut feature_options = BTreeMap::new();
    let mut extrusion_losses = Vec::new();
    let mut revolve_losses = Vec::new();
    let mut edge_treatment_losses = Vec::new();
    let mut loft_losses = Vec::new();
    let mut refused_loft_sweeps = std::collections::HashSet::new();
    let mut split_losses = Vec::new();
    let mut operand_losses = Vec::new();
    let mut bends_with_options = 0_usize;
    let mut plate_refusals = sheet_metal::projection::Refusals::default();
    let mut contour_refusals = sheet_metal::contour::Refusals::default();
    let mut fold_refusals = sheet_metal::fold::Refusals::default();
    let mut face_refusals = BTreeMap::<String, PlateRefusal>::new();
    let mut neutral = 0_usize;
    let surface_occurrences = SurfaceOccurrenceIndex::new(inventory, &label_of);
    for feature in &inventory.features {
        let token = feature.identity.segment_token.as_str();
        if consumed.contains_key(&(token.to_owned(), feature.identity.record_ordinal)) {
            continue;
        }
        let mut label = label_of(feature.identity.record_ordinal);
        let placed = history.placement(feature.identity.record_ordinal).is_some();
        if !placed && surface_occurrences.contains(feature, label, &index) {
            neutral = neutral.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor projected feature count overflows")
            })?;
            continue;
        }
        let revolve_loss_count = revolve_losses.len();
        let mut refusal = None;
        let mut refused = |code: InventorLossCode, family: &str, reason: &str| {
            refusal = Some(code.note(format!("Retained an Inventor {family} natively: {reason}.")));
        };
        if label.is_some_and(|label| native_kind(Some(label.class_id())) == "BendPart") {
            match bend_part::options(feature, &index)? {
                Ok(options) => {
                    feature_options.insert(history_feature_id(&feature.identity)?, options);
                    bends_with_options = bends_with_options
                        .checked_add(usize::from(placed))
                        .ok_or_else(|| {
                            CodecError::malformed("Inventor bend options count overflows")
                        })?;
                }
                Err(reason) => refused(
                    InventorLossCode::FeatureBendPartOperandsNative,
                    "solid Bend Part",
                    &reason,
                ),
            }
        }
        let contour = contours.take(token, feature.identity.record_ordinal);
        let value = if let Some(outcome) = contour {
            match outcome {
                Ok(projected) => {
                    label = Some(projected.label);
                    feature_options.insert(projected.result.output_of.clone(), projected.options);
                    Some(Some(projected.result))
                }
                Err(refusal) => {
                    contour_refusals.insert(feature.id(), refusal);
                    None
                }
            }
        } else if let Some(kind) =
            label.and_then(|label| sheet_metal::fold::FoldKind::of(label.class_id()))
        {
            match sheet_metal::fold::project(ctx, feature, kind, |reference| {
                resolve_property(token, reference.index(), &index)
            })? {
                Ok(operation) => {
                    index.note_operation(&feature.id(), operation);
                    Some(None)
                }
                Err(refusal) => {
                    fold_refusals.insert(feature.id(), refusal);
                    None
                }
            }
        } else if label.is_some_and(|label| label.class_id() == delete_face::CLASS_ID) {
            let types = inventory.record_types.get(&feature.identity.segment_token);
            match delete_face::operation(
                feature,
                |reference| resolve_property(token, reference.index(), &index),
                |ordinal| types?.get(&ordinal)?.as_deref(),
            ) {
                Ok(operation) => {
                    ctx.charge_entities(1, "project Inventor feature")?;
                    index.note_operation(&feature.id(), operation);
                    Some(None)
                }
                Err(reason) => {
                    refused(
                        InventorLossCode::FeatureDeleteFaceOperandsNative,
                        "DeleteFace",
                        reason,
                    );
                    None
                }
            }
        } else {
            match label.and_then(|label| {
                FeatureFamily::from_class_id(label.class_id()).map(|family| (label, family))
            }) {
                Some((label, family)) => match family {
                    FeatureFamily::Base => None,
                    FeatureFamily::Extrusion => {
                        extrusion::project(ctx, feature, label, &index, &mut extrusion_losses)
                    }
                    FeatureFamily::SurfaceExtrusion => extrusion::project_surface(
                        ctx,
                        feature,
                        label,
                        &index,
                        &mut extrusion_losses,
                    ),
                    FeatureFamily::Fillet => project_fillet(ctx, feature, label, &index),
                    FeatureFamily::Chamfer => project_chamfer(ctx, feature, &index),
                    FeatureFamily::Hole => project_hole(ctx, feature, label, &index)
                        .map_err(|reason| {
                            refused(InventorLossCode::FeatureHoleOperandsNative, "Hole", reason);
                        })
                        .ok(),
                    FeatureFamily::Plate if is_bent_plate(feature) => {
                        match sheet_metal::projection::project_plate(
                            ctx, feature, &index, inventory,
                        ) {
                            Ok(value) => Some(Ok(value)),
                            Err(PlateError::Codec(error)) => Some(Err(error)),
                            Err(PlateError::Refused(refusal)) => {
                                plate_refusals.insert(feature.id(), refusal);
                                sheet_metal::projection::project_partial_plate(
                                    ctx, feature, &index, inventory,
                                )
                            }
                        }
                    }
                    FeatureFamily::Plate => match project_plate(ctx, feature, &index) {
                        Ok(value) => Some(Ok(value)),
                        Err(PlateError::Codec(error)) => Some(Err(error)),
                        Err(PlateError::Refused(refusal)) => {
                            face_refusals.insert(feature.id(), refusal);
                            None
                        }
                    },
                    FeatureFamily::Bend => None,
                    FeatureFamily::Thicken => project_thicken(ctx, feature, &index, inventory),
                    FeatureFamily::Shell => project_shell(ctx, feature, &index)
                        .map_err(|reason| {
                            refused(
                                InventorLossCode::FeatureShellOperandsNative,
                                "Shell",
                                reason,
                            );
                        })
                        .ok(),
                    FeatureFamily::Sweep | FeatureFamily::Loft | FeatureFamily::SurfaceLoft => {
                        if matches!(family, FeatureFamily::SurfaceLoft)
                            && loft_sweep::projection::refuse_used_wrapper(
                                feature,
                                &inventory.features,
                                &index.positions,
                                &mut loft_losses,
                            )
                        {
                            refused_loft_sweeps.insert(feature.id());
                            None
                        } else {
                            let before = loft_losses.len();
                            let projected = loft_sweep::projection::project(
                                ctx,
                                feature,
                                label,
                                &index,
                                family,
                                |ordinal| {
                                    inventory
                                        .record_types
                                        .get(&feature.identity.segment_token)?
                                        .get(&ordinal)?
                                        .as_deref()
                                },
                                &mut loft_losses,
                            );
                            if projected.is_none() && loft_losses.len() > before {
                                refused_loft_sweeps.insert(feature.id());
                            }
                            projected
                        }
                    }
                    FeatureFamily::Coil => {
                        coil::project(ctx, feature, label, &index, &mut revolve_losses)
                    }
                    FeatureFamily::Revolve => {
                        project_revolve(ctx, feature, label, &index, &mut revolve_losses)
                    }
                    FeatureFamily::Motion => {
                        motion::project(ctx, feature, label, &index, &mut operand_losses)
                    }
                    FeatureFamily::Combine => combine::project(ctx, feature, &index)
                        .map_err(|reason| {
                            refused(
                                InventorLossCode::FeatureCombineOperandsNative,
                                "Combine",
                                reason,
                            );
                        })
                        .ok(),
                    FeatureFamily::Split => split::project(
                        ctx,
                        feature,
                        Some(label),
                        &index,
                        &history,
                        &mut split_losses,
                    ),
                    FeatureFamily::Stitch => stitch::project(ctx, feature, &index)
                        .map_err(|reason| {
                            refused(
                                InventorLossCode::FeatureStitchOperandsNative,
                                "Stitch Surface",
                                reason,
                            );
                        })
                        .ok(),
                    FeatureFamily::BoundaryPatch => boundary_patch::project(
                        ctx,
                        feature,
                        label,
                        &index,
                        &inventory.boundary_patch_loops,
                    ),
                    FeatureFamily::FaceDraft => face_draft::project(ctx, feature, &index),
                }
                .transpose()?
                .map(Some),
                None => None,
            }
        };
        let value = match value {
            Some(value) => Some(value),
            None => label
                .filter(|label| label.class_id() == THREAD_CLASS_ID)
                .and_then(|label| project_thread(ctx, feature, label, &index))
                .transpose()?
                .map(|()| None),
        };
        match value {
            Some(result) => {
                if label.is_some_and(|label| label.class_id() == sheet_cut::CLASS_ID) {
                    if let Some(result) = &result {
                        feature_options.insert(
                            result.output_of.clone(),
                            sheet_cut::controls(feature, &index),
                        );
                    }
                }
                neutral = neutral.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("Inventor projected feature count overflows")
                })?;
                let mut node = node::Node::feature(
                    &feature.identity,
                    feature.id(),
                    feature.header.flags,
                    label,
                )?;
                node.name = node.name.or_else(|| {
                    label_of(feature.identity.record_ordinal)
                        .and_then(|label| label.name())
                        .map(str::to_owned)
                });
                projected.push(HistoryItem {
                    record: feature.identity.record_ordinal,

                    node,
                    label,
                    result,
                    neutral: true,
                });
            }
            None if placed => {
                operand_losses.extend(refusal);
                if label.is_some_and(|label| label.class_id() == REVOLVE_CLASS_ID)
                    && revolve_losses.len() == revolve_loss_count
                {
                    revolve_losses.push(
                        revolve::indexed_operands(feature, &index)
                            .err()
                            .unwrap_or(revolve::NativeReason::ProfileOrResult)
                            .note(),
                    );
                }
                if label.is_some_and(|label| {
                    [THICKEN_CLASS_ID, THICKEN_SURFACE_CLASS_ID].contains(&label.class_id())
                }) {
                    let reason = indexed_thicken_operation(feature, &index, inventory)
                        .err()
                        .unwrap_or(thicken::NativeReason::Result);
                    operand_losses.push(reason.note());
                }
                if let Some(label) = label {
                    let property = |reference: crate::pmdc::PmDcReference| {
                        resolve_property(
                            feature.identity.segment_token.as_str(),
                            reference.index(),
                            &index,
                        )
                    };
                    if label.class_id() == FILLET_CLASS_ID
                        || label.class_id() == CORNER_ROUND_CLASS_ID
                    {
                        let corner = label.class_id() == CORNER_ROUND_CLASS_ID;
                        let reason = if feature
                            .properties
                            .references()
                            .get(1)
                            .is_some_and(|r| r.index() != 0)
                        {
                            fillet::variable::read(feature, &index)
                                .err()
                                .unwrap_or(fillet::NativeReason::Result)
                        } else {
                            fillet::operands(feature, corner, property, |reference| {
                                length_reference(
                                    feature.identity.segment_token.as_str(),
                                    reference.index(),
                                    &index,
                                )
                            })
                            .err()
                            .unwrap_or(fillet::NativeReason::Result)
                        };
                        if let Some(note) = fillet::native_loss(reason, corner) {
                            edge_treatment_losses.push(note);
                        }
                    }
                    if label.class_id() == CHAMFER_CLASS_ID
                        || label.class_id() == CORNER_CHAMFER_CLASS_ID
                    {
                        let corner = label.class_id() == CORNER_CHAMFER_CLASS_ID;
                        let reason = chamfer::operands(
                            feature,
                            property,
                            |slot| length_parameter(feature, slot, &index),
                            |slot| angle_parameter(feature, slot, &index),
                        )
                        .err()
                        .unwrap_or(chamfer::NativeReason::Result);
                        if corner || reason != chamfer::NativeReason::EmptyItems {
                            edge_treatment_losses.push(reason.note());
                        }
                    }
                }
                charge_history_feature(ctx)?;
                let node = node::Node::feature(
                    &feature.identity,
                    feature.id(),
                    feature.header.flags,
                    label,
                )?;
                projected.push(HistoryItem {
                    record: feature.identity.record_ordinal,

                    node,
                    label,
                    result: None,
                    neutral: false,
                });
            }
            None => {}
        }
    }
    let mirrors = inventory
        .pattern_features
        .iter()
        .any(mirror::is_mirror_record)
        .then(|| {
            let index = mirror::MirrorIndex::new(
                &inventory.properties,
                &sketch.transforms,
                &inventory.work_planes,
            )
            .with_generated_nodes(&inventory.features, &inventory.labels)
            .with_sheet_metal_parents(
                inventory
                    .sheet_metal_flanges
                    .iter()
                    .chain(&inventory.sheet_metal_faces),
            );
            let seeds = unique_index(
                inventory
                    .features
                    .iter()
                    .map(|record| &record.identity)
                    .chain(
                        inventory
                            .pattern_features
                            .iter()
                            .map(|record| &record.identity),
                    )
                    .chain(inventory.work_planes.iter().map(|record| &record.identity))
                    .map(|identity| (identity.record_ordinal, identity)),
            );
            (index, seeds)
        });
    let mut mirror_refusals = if mirrors.is_some() {
        ctx.alloc_filled(
            inventory.pattern_features.len(),
            None,
            "track Inventor mirror Boolean refusals",
        )?
    } else {
        Vec::new()
    };
    for (pattern_index, pattern) in inventory.pattern_features.iter().enumerate() {
        if history.placement(pattern.identity.record_ordinal).is_none() {
            continue;
        }
        let label = label_of(pattern.identity.record_ordinal);
        let value = match pattern.family {
            PmDcPatternFamily::Mirror => label.and_then(|label| {
                let (mirror_index, seed_records) = mirrors.as_ref()?;
                mirror_index.project(
                    ctx,
                    pattern,
                    label,
                    |ordinal| {
                        let seed = seed_records.get(&ordinal)?.as_ref()?;
                        mirror::seed_feature_id(&history, pattern.identity.record_ordinal, seed)
                    },
                    |refusal| mirror_refusals[pattern_index] = Some(refusal),
                    |operation| index.note_operation(&pattern.id(), operation),
                )
            }),
            PmDcPatternFamily::Rectangular => {
                pattern::project(ctx, pattern, &index, &inventory.pattern_operands, &history)
                    .map(|result| result.map(Some))
            }
            PmDcPatternFamily::Circular => circpat::project(
                ctx,
                pattern,
                &index,
                &inventory.pattern_operands,
                &history,
                &inventory.circular_suppressions,
            )
            .map(|result| result.map(Some)),
        }
        .transpose()?;
        match value {
            Some(_) => {
                neutral = neutral.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("Inventor projected feature count overflows")
                })?;
            }
            None => charge_history_feature(ctx)?,
        }
        projected.push(HistoryItem {
            record: pattern.identity.record_ordinal,

            node: node::Node::feature(
                &pattern.identity,
                pattern.id(),
                pattern.header.flags,
                label,
            )?,
            label,
            neutral: value.is_some(),
            result: value.flatten(),
        });
    }
    let mut push_history_node = |identity: &crate::record_identity::RecordIdentity,
                                 id: String,
                                 flags: u32,
                                 kind: node::NodeKind,
                                 matches: fn(history::HistoryNodeKind) -> bool|
     -> Result<(), CodecError> {
        if history
            .placement(identity.record_ordinal)
            .is_none_or(|placement| !matches(placement.kind))
        {
            return Ok(());
        }
        let label = label_of(identity.record_ordinal);
        charge_history_feature(ctx)?;
        projected.push(HistoryItem {
            record: identity.record_ordinal,
            node: node::Node::new(identity, id, flags, label, kind)?,
            label,
            result: None,
            neutral: false,
        });
        Ok(())
    };
    for record in &sketch.sketches {
        push_history_node(
            &record.identity,
            record.id(),
            record.header.flags,
            node::NodeKind::Sketch,
            |kind| kind == history::HistoryNodeKind::Sketch,
        )?;
    }
    for record in &spatial.records {
        push_history_node(
            &record.identity,
            record.id(),
            record.header.flags,
            node::NodeKind::Sketch,
            |kind| kind == history::HistoryNodeKind::Sketch,
        )?;
    }
    for record in &inventory.work_planes {
        push_history_node(
            &record.identity,
            record.id(),
            record.header.flags,
            node::NodeKind::WorkPlane(work_plane::plane(record)),
            |kind| kind == history::HistoryNodeKind::WorkPlane,
        )?;
    }
    for record in &inventory.properties {
        let kind = match &record.kind {
            PmDcFeaturePropertyKind::WorkAxis { origin, span, .. } => {
                node::NodeKind::WorkAxis(work_geometry::axis(origin, span))
            }
            PmDcFeaturePropertyKind::WorkPoint { origin, .. } => {
                node::NodeKind::WorkPoint(work_geometry::point(origin))
            }
            _ => continue,
        };
        push_history_node(
            &record.identity,
            record.id(),
            record.header.flags,
            kind,
            |kind| {
                matches!(
                    kind,
                    history::HistoryNodeKind::WorkAxis | history::HistoryNodeKind::WorkPoint
                )
            },
        )?;
    }
    for record in &inventory.user_coordinate_systems {
        if history
            .placement(record.record_ordinal)
            .is_none_or(|placement| placement.kind != history::HistoryNodeKind::WorkFrame)
        {
            continue;
        }
        let token = record.segment_token.as_str();
        let label = label_of(record.record_ordinal);
        charge_history_feature(ctx)?;
        let mut node = node::Node::new(
            record,
            format!(
                "inventor:rse:record#{}-{}",
                record.segment_token, record.record_ordinal
            ),
            0,
            label,
            node::NodeKind::WorkFrame(work_geometry::frame(label, token, &index.properties)),
        )?;
        node.suppressed = None;
        projected.push(HistoryItem {
            record: record.record_ordinal,
            node,
            label,
            result: None,
            neutral: false,
        });
    }
    let mut operations = index.operations.take();
    let selection_reads = index.selection_reads.take();
    let mut work_ids = HashMap::new();
    for record in &inventory.work_planes {
        if Some(record.identity.segment_token.as_str()) != token {
            continue;
        }
        if matches!(
            history.placement(record.identity.record_ordinal),
            Some(placement) if placement.kind == history::HistoryNodeKind::WorkPlane
        ) {
            work_ids.insert(
                record.identity.record_ordinal,
                history_feature_id(&record.identity)?,
            );
        }
    }
    for record in &inventory.properties {
        if Some(record.identity.segment_token.as_str()) != token {
            continue;
        }
        let kind = match &record.kind {
            PmDcFeaturePropertyKind::WorkAxis { .. } => history::HistoryNodeKind::WorkAxis,
            PmDcFeaturePropertyKind::WorkPoint { .. } => history::HistoryNodeKind::WorkPoint,
            _ => continue,
        };
        if matches!(
            history.placement(record.identity.record_ordinal),
            Some(placement) if placement.kind == kind
        ) {
            work_ids.insert(
                record.identity.record_ordinal,
                history_feature_id(&record.identity)?,
            );
        }
    }
    apply_history(&mut projected, &history, &work_ids)?;
    let mut unresolved_states = projected
        .iter()
        .filter(|item| item.neutral && history.placement(item.record).is_none())
        .count();
    drop_duplicate_ordinals(&mut projected, &mut neutral, &mut operand_losses)?;
    let contour_count = projected
        .iter()
        .filter(|item| {
            item.neutral && matches!(item.operation(&operations), Some(Operation::Contour { .. }))
        })
        .count();
    let contour_extra = contour_count
        .checked_mul(2)
        .ok_or_else(|| CodecError::malformed("Inventor projected feature count overflows"))?;
    neutral = neutral
        .checked_add(contour_extra)
        .ok_or_else(|| CodecError::malformed("Inventor projected feature count overflows"))?;
    let bend_count = sheet_metal::projection::project_bends(
        ctx,
        &mut projected,
        &mut operations,
        &index,
        inventory,
    )?;
    neutral = neutral
        .checked_add(bend_count)
        .ok_or_else(|| CodecError::malformed("Inventor projected feature count overflows"))?;
    loop {
        let rejected_pairs = sheet_metal::projection::reject_incomplete_pairs(
            ctx,
            &mut projected,
            &mut operations,
            inventory,
            &mut plate_refusals,
        )?;
        let rejected_inputs = sheet_metal::projection::reject_unresolved_inputs(
            ctx,
            &mut projected,
            &mut operations,
            inventory,
            &mut plate_refusals,
        )?;
        let rejected = rejected_pairs
            .checked_add(rejected_inputs)
            .ok_or_else(|| CodecError::malformed("Inventor rejected plate count overflows"))?;
        neutral = neutral.checked_sub(rejected).ok_or_else(|| {
            CodecError::malformed("Inventor rejected plate count exceeds neutral")
        })?;
        if rejected == 0 {
            break;
        }
    }
    let mut corner_losses = Vec::new();
    let corner_count = sheet_metal::corner::project(
        &mut projected,
        &mut operations,
        &index,
        inventory,
        &mut corner_losses,
        &mut feature_options,
    )?;
    neutral = neutral
        .checked_add(corner_count)
        .ok_or_else(|| CodecError::malformed("Inventor projected feature count overflows"))?;
    let source_features = crate::record_identity::records_by_id(&inventory.features);
    let walls = projected
        .iter()
        .filter(|item| item.neutral && item.node.is_of(PLATE_CLASS_ID))
        .map(|item| {
            (
                item.node.record.clone(),
                (item.node.id.clone(), item.node.ordinal),
            )
        })
        .collect::<HashMap<_, _>>();
    let plates_by_key = sheet_metal::projection::plates_by_shared_key(inventory);
    for item in &mut projected {
        if item.neutral || !item.node.is_of(sheet_metal::BEND_CLASS) {
            continue;
        }
        let Some(source) = source_features
            .get(item.node.record.as_str())
            .copied()
            .flatten()
        else {
            continue;
        };
        let ordinal = item.node.ordinal;
        let Some(result) = sheet_metal::projection::project_bend_with_unread_line(
            ctx,
            source,
            &index,
            &plates_by_key,
            inventory,
            |plate| {
                let (id, place) = walls.get(&plate.id())?;
                (*place < ordinal).then(|| id.clone())
            },
        ) else {
            continue;
        };
        item.result = Some(result?);
        item.neutral = true;
        neutral = neutral
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("Inventor projected feature count overflows"))?;
        unresolved_states = unresolved_states
            .checked_add(usize::from(history.placement(item.record).is_none()))
            .ok_or_else(|| {
                CodecError::malformed("Inventor unresolved feature state count overflows")
            })?;
    }
    operations.extend(index.operations.take());
    let mut selection_reads = selection_reads;
    selection_reads.extend(index.selection_reads.take());
    projected.sort_unstable_by_key(|item| item.node.ordinal);
    let stated = projected
        .iter()
        .filter(|item| item.neutral)
        .map(|item| item.node.record.clone())
        .collect::<HashSet<_>>();
    operations.retain(|record, _| stated.contains(record));
    let mut nodes = Vec::new();
    let mut results = Vec::new();
    for item in projected {
        nodes.push(item.node);
        results.extend(item.result);
    }
    let admitted = nodes.iter().map(|node| &node.id).collect::<HashSet<_>>();
    feature_options.retain(|id, _| admitted.contains(id));
    edge_selection::bind_generated(&nodes, &mut operations, &mut results);
    sheet_metal::inputs::project(ctx, &nodes, &mut operations, inventory)?;
    edge_selection::historical::project(ctx, &nodes, &mut operations, inventory, result_states)?;
    face_selection::project(ctx, &nodes, &mut operations, inventory)?;
    chamfer::oriented::project(
        ctx,
        &nodes,
        &mut operations,
        inventory,
        |token, reference| resolve_property(token, reference.index(), &index),
        |source, slot| length_parameter(source, slot, &index),
        |source, slot| angle_parameter(source, slot, &index),
    )?;
    sheet_metal::joint::settle_unattached(&nodes, &mut operations, inventory);
    let read = node::Nodes {
        nodes: &nodes,
        operations: &operations,
    };
    let whole_edge_joints = sheet_metal::joint::whole_edge_joints(ctx, read, inventory, &index)?;
    let unread_chamfers = read
        .stated()
        .filter_map(|(_, operation)| match operation {
            Operation::Chamfer {
                size: ChamferSize::Unread { values, .. },
                ..
            } => Some(*values),
            _ => None,
        })
        .collect::<Vec<_>>();
    edge_treatment_losses.extend(
        unread_chamfers
            .iter()
            .copied()
            .map(chamfer::orientation_loss),
    );
    let native_operand_features = read
        .stated()
        .filter(|(_, operation)| operation.has_native_section())
        .count();
    extrusion_losses.extend(index.profiles.split_losses());
    Ok(FeatureProjection {
        feature_options,
        unresolved_features: total
            .checked_sub(neutral)
            .and_then(|unresolved| unresolved.checked_add(unread_chamfers.len()))
            .and_then(|unresolved| unresolved.checked_add(native_operand_features))
            .ok_or_else(|| {
                CodecError::malformed("Inventor feature projection exceeds inventory")
            })?,
        unresolved_states: unresolved_states.min(neutral),
        extrusion_losses,
        revolve_losses,
        edge_treatment_losses,
        loft_losses,
        refused_loft_sweeps,
        split_losses,
        operand_losses: operand_losses
            .into_iter()
            .chain(bend_part::retained_loss(bends_with_options))
            .collect(),
        plate_losses: sheet_metal::projection::losses(&plate_refusals, read)
            .into_iter()
            .chain(sheet_metal::contour::losses(&contour_refusals, read))
            .chain(fold_refusals.losses(read))
            .chain(sheet_metal::face_losses(&face_refusals, read))
            .chain(sheet_metal::unexplained_losses(inventory, read, |id| {
                plate_refusals.contains(id)
                    || contour_refusals.contains(id)
                    || face_refusals.contains_key(id)
            }))
            .chain(corner_losses)
            .collect(),
        mirror_losses: mirror::native_losses(&inventory.pattern_features, read, &mirror_refusals),
        whole_edge_joints,
        results,
        operations,
        selection_reads,
        nodes,
    })
}

fn drop_duplicate_ordinals(
    projected: &mut Vec<HistoryItem<'_>>,
    neutral: &mut usize,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    let duplicate_ordinals =
        cadmpeg_core::decode::repeated_keys(projected.iter().map(|item| item.node.ordinal));
    let mut dropped: usize = 0;
    let mut dropped_neutral: usize = 0;
    for item in projected.iter() {
        if duplicate_ordinals.contains(&item.node.ordinal) {
            dropped = dropped.checked_add(1).ok_or_else(|| {
                CodecError::malformed("Inventor duplicate history node count overflows")
            })?;
            if item.neutral {
                dropped_neutral = dropped_neutral.checked_add(1).ok_or_else(|| {
                    CodecError::malformed("Inventor duplicate neutral node count overflows")
                })?;
            }
        }
    }
    *neutral = neutral.checked_sub(dropped_neutral).ok_or_else(|| {
        CodecError::malformed("Inventor duplicate neutral node count exceeds neutral")
    })?;
    projected.retain(|item| !duplicate_ordinals.contains(&item.node.ordinal));
    losses.extend(
        InventorLossCode::FeatureHistoryStateUnplaced.counted(dropped, |count| {
            format!(
                "Removed {count} history node(s) sharing a duplicate ordinal; their records cannot be ordered unambiguously."
            )
        }),
    );
    Ok(())
}

struct HistoryItem<'a> {
    record: u32,
    node: node::Node,
    label: Option<&'a PmDcFeatureLabel>,
    result: Option<FeatureResult>,
    neutral: bool,
}

impl HistoryItem<'_> {
    fn operation<'a>(&self, operations: &'a operation::Operations) -> Option<&'a Operation> {
        self.node.operation(operations)
    }
}

fn charge_history_feature(ctx: &DecodeContext<'_>) -> Result<(), CodecError> {
    ctx.charge_entities(1, "project Inventor history feature")
}

fn apply_history(
    projected: &mut [HistoryItem<'_>],
    history: &history::History,
    work_ids: &HashMap<u32, FeatureId>,
) -> Result<(), CodecError> {
    if history.placements.is_empty() {
        return Ok(());
    }
    let mut unplaced = projected
        .iter()
        .enumerate()
        .filter(|(_, item)| history.placement(item.record).is_none())
        .map(|(position, item)| (item.label.map(|label| label.index), item.record, position))
        .collect::<Vec<_>>();
    unplaced.sort_unstable_by_key(|&(label, record, _)| (label.is_none(), label, record));
    let mut next = history.next_ordinal;
    for (_, _, position) in unplaced {
        if let Some(item) = projected.get_mut(position) {
            item.node.ordinal = next;
            next = next
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("Inventor feature ordinal overflows"))?;
        }
    }
    for item in projected.iter_mut() {
        let Some(placement) = history.placement(item.record) else {
            continue;
        };
        item.node.ordinal = placement.ordinal;
        item.node.below_end = placement.below_end_of_part;
        item.node.flat_pattern = !placement.model_history;
        item.node.placed = true;
        item.node.holder = placement.holder;
        if item.node.holder == history::WorkGeometryHolder::User
            && matches!(
                &item.node.kind,
                node::NodeKind::WorkPlane(_)
                    | node::NodeKind::WorkAxis(_)
                    | node::NodeKind::WorkPoint(_)
            )
        {
            item.node.inputs = work_item_inputs(item, work_ids);
        }
    }
    Ok(())
}

fn work_item_inputs(item: &HistoryItem<'_>, work_ids: &HashMap<u32, FeatureId>) -> Vec<FeatureId> {
    let mut inputs = Vec::new();
    for reference in item
        .label
        .into_iter()
        .flat_map(|label| label.participants.references())
    {
        let Some(ordinal) = reference.record_ordinal() else {
            continue;
        };
        if ordinal == item.record {
            continue;
        }
        let Some(id) = work_ids.get(&ordinal) else {
            continue;
        };
        if !inputs.contains(id) {
            inputs.push(id.clone());
        }
    }
    inputs
}

pub(crate) fn unrecognized_class_losses(
    nodes: node::Nodes<'_>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let derived = format!("InventorClass:{}", derived::CLASS_ID);
    let mut classes: Vec<&str> = nodes
        .native()
        .filter_map(|(_, family)| {
            family
                .strip_prefix("InventorClass:")
                .filter(|_| family != derived)
        })
        .collect();
    classes.sort_unstable();
    classes
        .chunk_by(|left, right| left == right)
        .filter_map(|group| {
            let class = group.first()?;
            let count = group.len();
            Some(
                InventorLossCode::FeatureNativeClassUnrecognized.note(format!(
                "Retained {count} feature(s) of unrecognized feature-label class {class} as native."
            )),
            )
        })
        .collect()
}

fn native_kind(class_id: Option<ClassId>) -> Cow<'static, str> {
    let Some(class_id) = class_id else {
        return "InventorFeature".into();
    };
    if class_id == derived::CLASS_ID {
        return format!("InventorClass:{class_id}").into();
    }
    if let Some(family) = FeatureFamily::from_class_id(class_id) {
        return match family {
            FeatureFamily::Base => "Base".into(),
            FeatureFamily::Extrusion => "Extrude".into(),
            FeatureFamily::SurfaceExtrusion => "ExtrudeSurface".into(),
            FeatureFamily::Fillet => "Fillet".into(),
            FeatureFamily::Chamfer => "Chamfer".into(),
            FeatureFamily::Hole => "Hole".into(),
            FeatureFamily::Plate => "Plate".into(),
            FeatureFamily::Bend => "SheetMetalBend".into(),
            FeatureFamily::Thicken => "Thicken".into(),
            FeatureFamily::Shell => "Shell".into(),
            FeatureFamily::Sweep => "Sweep".into(),
            FeatureFamily::Loft => "Loft".into(),
            FeatureFamily::SurfaceLoft => "LoftSurface".into(),
            FeatureFamily::Coil => "Coil".into(),
            FeatureFamily::Revolve => "Revolve".into(),
            FeatureFamily::Motion => NATIVE_CLASSES
                .iter()
                .find(|(bytes, _)| *bytes == class_id.0.into_inner())
                .map_or("MoveBody", |(_, name)| *name)
                .into(),
            FeatureFamily::Combine => "Combine".into(),
            FeatureFamily::Split => "Split".into(),
            FeatureFamily::Stitch => "Stitch".into(),
            FeatureFamily::BoundaryPatch => boundary_patch::KIND.into(),
            FeatureFamily::FaceDraft => face_draft::KIND.into(),
        };
    }
    NATIVE_CLASSES
        .iter()
        .find(|(bytes, _)| *bytes == class_id.0.into_inner())
        .map_or_else(
            || format!("InventorClass:{class_id}").into(),
            |(_, name)| (*name).into(),
        )
}

pub(crate) fn thread_face_collection<'a>(
    source: &PmDcFeature,
    property: impl Fn(u32) -> Option<&'a PmDcFeatureProperty>,
    parameter: impl Fn(u32) -> bool,
) -> Option<&'a PmDcFeatureProperty> {
    let slots = source.properties.references();
    if source.properties.marker() != 2 || slots.len() != 9 {
        return None;
    }
    let faces = property(slots[0].index())?;
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::FaceCollection,
        items,
    } = &faces.kind
    else {
        return None;
    };
    if items.marker() != 2
        || items.references().is_empty()
        || !items.references().iter().all(|reference| {
            property(reference.index()).is_some_and(|item| {
                matches!(
                    &item.kind,
                    PmDcFeaturePropertyKind::FaceItem { index_references }
                        if index_references.marker() == 2 && !index_references.values().is_empty()
                )
            })
        })
        || [1, 2, 6].into_iter().any(|slot| {
            !property(slots[slot].index())
                .is_some_and(|value| matches!(value.kind, PmDcFeaturePropertyKind::Boolean { .. }))
        })
        || [3, 4]
            .into_iter()
            .any(|slot| !parameter(slots[slot].index()))
    {
        return None;
    }
    for (slot, family) in [
        (5, PmDcFeatureReferenceFamily::EdgeCollection),
        (8, PmDcFeatureReferenceFamily::FeatureDimensions),
    ] {
        let PmDcFeaturePropertyKind::References {
            family: actual,
            items,
        } = &property(slots[slot].index())?.kind
        else {
            return None;
        };
        if *actual != family || items.marker() != 2 {
            return None;
        }
        if family == PmDcFeatureReferenceFamily::EdgeCollection
            && !items.references().iter().all(|reference| {
                property(reference.index()).is_some_and(|item| {
                    matches!(&item.kind, PmDcFeaturePropertyKind::EdgeItem { .. })
                })
            })
        {
            return None;
        }
    }
    Some(faces)
}

fn project_thread(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<Result<(), CodecError>> {
    let token = source.identity.segment_token.as_str();
    let faces = thread_face_collection(
        source,
        |reference| resolve_property(token, reference, index),
        |reference| {
            reference
                .checked_sub(1)
                .and_then(|ordinal| index.parameter(token, ordinal))
                .is_some()
        },
    )?;
    if let Err(error) = ctx.charge_entities(1, "project Inventor thread annotation") {
        return Some(Err(error));
    }
    let thread_fields = thread::fields(source, label, index.thread_definitions);
    let operation = Operation::Thread {
        face: FaceRead::Native(faces.id()),
        diameter: thread_fields.diameter,
        pitch: thread_fields.pitch,
        standard: thread_fields.standard,
        designation: thread_fields.designation,
        decimal_comma_assumed: thread_fields.decimal_comma_assumed,
    };
    index.note_operation(&source.id(), operation);
    Some(Ok(()))
}

const PROFILE_SELECTION_REGION: u32 = 0x8000_0000;

struct BoundaryProfile<'a> {
    selections: Vec<String>,
    links: Vec<u32>,
    inner: Vec<bool>,
    sketch: &'a crate::sketch::PmDcSketch,
    sketch_id: cadmpeg_ir::design::ids::SketchId,
}

fn boundary_selections(
    source: &PmDcFeature,
    slot: usize,
    index: &ProjectionIndex<'_>,
    require_zero_value: bool,
    required_type: Option<[u8; 16]>,
) -> Option<(Vec<String>, Vec<u32>, Vec<bool>)> {
    let boundary = references(
        source,
        slot,
        PmDcFeatureReferenceFamily::BoundaryPatch,
        index,
    )?;
    let mut distinct = HashSet::new();
    if !boundary
        .references()
        .iter()
        .all(|selection| distinct.insert(selection.index()))
    {
        return None;
    }
    let token = source.identity.segment_token.as_str();
    let mut selections = Vec::new();
    let mut links = Vec::new();
    let mut inner = Vec::new();
    for reference in boundary.references() {
        let property = resolve_property(token, reference.index(), index)?;
        if let Some(expected) = required_type {
            if !crate::pmdc::type_id_eq(property.identity.type_id.as_str(), expected) {
                return None;
            }
        }
        let PmDcFeaturePropertyKind::ProfileSelection { entity_link, value } = &property.kind
        else {
            return None;
        };
        if require_zero_value && *value != 0 {
            return None;
        }
        let ordinal = entity_link.index().checked_sub(1)?;
        if !index.entity_style_links.contains(&(token, ordinal)) {
            return None;
        }
        selections.push(property.id());
        links.push(ordinal);
        inner.push(property.header.flags & PROFILE_SELECTION_REGION == 0);
    }
    (!selections.is_empty()).then_some((selections, links, inner))
}

fn resolve_material_profile(
    sketch: &crate::sketch::PmDcSketch,
    neutral: &crate::sketch::read::ReadSketch,
    links: &[u32],
    inner: &[bool],
    index: &ProjectionIndex<'_>,
) -> Option<maps::ProfileRead> {
    let token = sketch.identity.segment_token.as_str();
    let ordinal = sketch.identity.record_ordinal;
    let marked = if inner.first() == Some(&false) {
        let mode = ProfileMode::MaterialMarked(inner);
        index.profiles.select(token, ordinal, neutral, links, mode)
    } else {
        None
    };
    marked.or_else(|| {
        index
            .profiles
            .select(token, ordinal, neutral, links, ProfileMode::Material)
    })
}

impl<'a> BoundaryProfile<'a> {
    fn new(
        source: &PmDcFeature,
        label: &PmDcFeatureLabel,
        slot: usize,
        index: &ProjectionIndex<'a>,
        require_zero_value: bool,
    ) -> Option<Self> {
        let (selections, links, inner) =
            boundary_selections(source, slot, index, require_zero_value, None)?;
        if label.participants.references().len() != 1 {
            return None;
        }
        let sketch_reference = label.participants.references().first()?;
        let sketch = index
            .sketches
            .get(&(
                source.identity.segment_token.as_str(),
                sketch_reference.index().checked_sub(1)?,
            ))
            .and_then(Option::as_ref)
            .copied()?;
        let sketch_id = index.sketch_ids.get(sketch.id().as_str())?.clone();
        Some(Self {
            selections,
            links,
            inner,
            sketch,
            sketch_id,
        })
    }

    fn selection(self) -> maps::ProfileRead {
        maps::ProfileRead::Selection {
            sketch: self.sketch_id,
            names: self.selections,
        }
    }

    fn open_path(&self, index: &ProjectionIndex<'_>) -> Option<maps::ProfileRead> {
        let ([link], [selection]) = (self.links.as_slice(), self.selections.as_slice()) else {
            return None;
        };
        let sketch = *index.sketches_by_id.get(self.sketch_id.as_str())?;
        let path = index.profiles.selected_path(
            self.sketch.identity.segment_token.as_str(),
            *link,
            selection.clone(),
            &[(self.sketch.identity.record_ordinal, sketch)],
        )?;
        let operation::PathRead::Curves { curves } = path.reference else {
            return None;
        };
        Some(maps::ProfileRead::Entities {
            sketch: self.sketch_id.clone(),
            entities: curves,
        })
    }

    fn resolve(self, index: &ProjectionIndex<'_>) -> maps::ProfileRead {
        index
            .sketches_by_id
            .get(self.sketch_id.as_str())
            .and_then(|&neutral| {
                resolve_material_profile(self.sketch, neutral, &self.links, &self.inner, index)
            })
            .unwrap_or_else(|| self.selection())
    }
}

fn open_sketch_regions(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<maps::ProfileRead> {
    let [participant] = label.participants.references() else {
        return None;
    };
    let raw = index
        .sketches
        .get(&(
            source.identity.segment_token.as_str(),
            participant.record_ordinal()?,
        ))?
        .as_ref()?;
    let neutral = *index.open_sketches.get(raw.id().as_str())?;
    let (_, links, inner) = boundary_selections(source, 1, index, true, None)?;
    let read = resolve_material_profile(raw, neutral, &links, &inner, index)?;
    matches!(read, maps::ProfileRead::Regions { .. }).then_some(read)
}

fn project_extrusion(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<Result<FeatureResult, CodecError>> {
    let cut = label.class_id() == sheet_cut::CLASS_ID;
    let compact_cut = cut && source.properties.references().len() == 20;
    if !cut && !extrusion::boundary_patch_is_single_or_repeated(source.properties.references()) {
        return None;
    }
    let boundary = BoundaryProfile::new(source, label, 1, index, false);
    let native_profile = if boundary.is_none() {
        Some(extrusion::native_profile(source, label, index)?)
    } else {
        None
    };
    let extrusion::Operands {
        profile_normal,
        op,
        direction,
        origin,
        extent,
        plane_side_assumed,
    } = extrusion::indexed_operands(source, label, index, extrusion::Output::Solid)?;
    let (mut profile_normal, mut direction, mut plane_side_assumed) =
        (profile_normal, direction, plane_side_assumed);
    let slots = if compact_cut {
        ResultSlots::COMPACT_CUT
    } else {
        ResultSlots::EXTRUSION
    };
    let result = match versioned_result(ctx, source, slots, index)? {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
    let profile = match boundary {
        Some(boundary) => boundary.resolve(index),
        None => {
            let native = native_profile?;
            open_sketch_regions(source, label, index).unwrap_or(native)
        }
    };
    if plane_side_assumed {
        plane_side_assumed = extrusion::refine_plane_side(
            source,
            label,
            &profile,
            &extent,
            &mut direction,
            &mut profile_normal,
            index,
        );
    }
    if plane_side_assumed {
        losses.push(plane_side_loss());
    }
    let bodies = body_targets(source, slots, op, index);
    let operation = Operation::Extrude {
        profile_normal,
        profile,
        direction,
        origin,
        extent: Box::new(extent),
        op,
        solid: true,
        bodies,
    };
    index.note_operation(&source.id(), operation);
    Some(Ok(result))
}

fn body_targets(
    source: &PmDcFeature,
    slots: ResultSlots,
    op: operation::BodyBoolean,
    index: &ProjectionIndex<'_>,
) -> maps::BodyOperand {
    if matches!(op, operation::BodyBoolean::NewBody)
        || crate::pmdc::class_offsets::stores_class_offsets(source.save_version_major())
    {
        return maps::BodyOperand::set(Vec::new());
    }
    extrusion::target_bodies(source, Some(slots.collection), index)
}

fn plane_side_loss() -> cadmpeg_ir::report::loss::LossNote {
    InventorLossCode::FeatureExtrusionPlaneSideAssumed.note(
        "An extrusion to a plane keeps the stored reverse direction: the records state no side of the profile plane for the terminating plane.",
    )
}

const SURFACE_EXTRUSION_NULL_SLOTS: [usize; 4] = [8, 9, 12, 26];

const SURFACE_EXTRUSION_START_FACE_SLOTS: [usize; 2] = [10, 17];

/// Content-header flags of a generated surface-extrusion instance.
/// `0x6604` is `0x6200` with the suppression bit and one further bit set.
/// Those extra bits have no separate reading.
const SURFACE_EXTRUSION_OCCURRENCE_FLAGS: [u32; 2] = [0x0000_6200, 0x0000_6604];

type PatternParticipants = (HashSet<u32>, HashSet<u32>);

struct SurfaceOccurrenceIndex<'a> {
    patterns_by_owner: HashMap<(&'a str, u32), Vec<PatternParticipants>>,
}

impl<'a> SurfaceOccurrenceIndex<'a> {
    fn new(
        inventory: &'a FeatureInventory,
        label_of: &impl Fn(u32) -> Option<&'a PmDcFeatureLabel>,
    ) -> Self {
        let mut source_indices = HashMap::new();
        for record in &inventory.features {
            source_indices
                .entry((
                    record.identity.segment_token.as_str(),
                    record.identity.record_ordinal,
                ))
                .or_insert(record.header.source_index);
        }
        for record in &inventory.pattern_features {
            source_indices
                .entry((
                    record.identity.segment_token.as_str(),
                    record.identity.record_ordinal,
                ))
                .or_insert(record.header.source_index);
        }
        let mut patterns_by_owner: HashMap<(&'a str, u32), Vec<PatternParticipants>> =
            HashMap::new();
        for pattern in &inventory.pattern_features {
            if pattern.header.source_index == 0 {
                continue;
            }
            let Some(pattern_label) = label_of(pattern.identity.record_ordinal) else {
                continue;
            };
            if pattern_label.class_id() != RECTANGULAR_PATTERN_CLASS_ID {
                continue;
            }
            let token = pattern.identity.segment_token.as_str();
            let participants = pattern_label
                .participants
                .references()
                .iter()
                .filter_map(|reference| reference.record_ordinal())
                .collect::<HashSet<_>>();
            let seed_sources = pattern
                .participants
                .references()
                .iter()
                .filter_map(|reference| {
                    source_indices
                        .get(&(token, reference.record_ordinal()?))
                        .copied()
                })
                .collect::<HashSet<_>>();
            patterns_by_owner
                .entry((token, pattern.header.source_index))
                .or_default()
                .push((participants, seed_sources));
        }
        Self { patterns_by_owner }
    }

    fn contains(
        &self,
        feature: &PmDcFeature,
        label: Option<&PmDcFeatureLabel>,
        index: &ProjectionIndex<'_>,
    ) -> bool {
        let Some(label) = label else {
            return false;
        };
        let references = feature.properties.references();
        if label.class_id() != SURFACE_EXTRUSION_CLASS_ID
            || !label.participants.references().is_empty()
            || feature.value != 0
            || !matches!(feature.outline_value, 3 | 4 | 9)
            || !SURFACE_EXTRUSION_OCCURRENCE_FLAGS.contains(&feature.header.flags)
            || feature.properties.marker() != 2
            || !matches!(
                feature.properties.metadata(),
                Some(&crate::pmdc::PmDcListMetadata::U32([4, second]))
                    if second == 0 || second == 16
            )
            || references.len() != 4
            || references
                .iter()
                .any(|reference| !reference.qualified() || reference.index() == 0)
        {
            return false;
        }
        let mut words = [0_u32; 3];
        for (slot, word) in words.iter_mut().enumerate() {
            let Some(PmDcFeaturePropertyKind::RdxVariable {
                name_value: 0,
                nominal_value,
                model_value,
                ..
            }) = slot_property(feature, slot, index).map(|property| &property.kind)
            else {
                return false;
            };
            if nominal_value != model_value {
                return false;
            }
            *word = *nominal_value;
        }
        let Some(PmDcFeaturePropertyKind::SurfaceBody { body }) =
            slot_property(feature, 3, index).map(|property| &property.kind)
        else {
            return false;
        };
        if body.qualified() || body.index() == 0 {
            return false;
        }
        let [_, seed_index, owner_index] = words;
        let token = feature.identity.segment_token.as_str();
        self.patterns_by_owner
            .get(&(token, owner_index))
            .is_some_and(|patterns| {
                patterns.iter().any(|(participants, seed_sources)| {
                    participants.contains(&feature.identity.record_ordinal)
                        && seed_sources.contains(&seed_index)
                })
            })
    }
}

fn surface_extrusion_profile(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<maps::ProfileRead> {
    let slots = source.properties.references();
    let from_to = enum16(source, 6, PmDcFeatureEnumFamily::Extent, index) == Some(EXTENT_FROM_TO);
    let slot_count = slots.len() == 30 || (slots.len() == 31 && slots[30].index() == 0);
    if !slot_count
        || slots.get(23)? != slots.get(1)?
        || SURFACE_EXTRUSION_NULL_SLOTS
            .iter()
            .any(|slot| slots[*slot].index() != 0)
        || (!from_to
            && SURFACE_EXTRUSION_START_FACE_SLOTS
                .iter()
                .any(|slot| slots[*slot].index() != 0))
        || !extrusion::surface_input_is_solid(source, index)
    {
        return None;
    }
    match BoundaryProfile::new(source, label, 1, index, true) {
        Some(boundary) => Some(
            boundary
                .open_path(index)
                .unwrap_or_else(|| boundary.selection()),
        ),
        None => extrusion::native_profile(source, label, index),
    }
}

fn project_surface_extrusion(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<Result<FeatureResult, CodecError>> {
    let profile = surface_extrusion_profile(source, label, index)?;
    let extrusion::Operands {
        profile_normal,
        op,
        direction,
        origin,
        extent,
        plane_side_assumed,
    } = extrusion::indexed_operands(source, label, index, extrusion::Output::Surface)?;
    let (mut profile_normal, mut direction, mut plane_side_assumed) =
        (profile_normal, direction, plane_side_assumed);
    let result = match body_result(ctx, source, 16, index)? {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
    if plane_side_assumed {
        plane_side_assumed = extrusion::refine_plane_side(
            source,
            label,
            &profile,
            &extent,
            &mut direction,
            &mut profile_normal,
            index,
        );
    }
    if plane_side_assumed {
        losses.push(plane_side_loss());
    }
    let operation = Operation::Extrude {
        profile_normal,
        profile,
        direction,
        origin,
        extent: Box::new(extent),
        op,
        solid: false,
        bodies: maps::BodyOperand::set(Vec::new()),
    };
    index.note_operation(&source.id(), operation);
    Some(Ok(result))
}

fn project_revolve(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<Result<FeatureResult, CodecError>> {
    let revolve::Operands {
        axis,
        angle,
        symmetric,
        op,
        unresolved_control,
        direction_assumed,
    } = revolve::indexed_operands(source, index).ok()?;
    let boundary = BoundaryProfile::new(source, label, 1, index, false)?;
    let result = if revolve::is_body_form(source) {
        body_result(ctx, source, revolve::BODY_SLOT, index)?
    } else {
        feature_result(ctx, source, 17, index)?
    };
    let result = match result {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
    let profile = boundary.resolve(index);
    if revolve::profile_crosses_axis(
        &profile,
        &axis,
        |id| index.sketches_by_id.get(id.as_str()).copied(),
        |id| index.neutral_entities.get(id.as_str()).copied(),
    ) == Some(true)
    {
        losses.push(revolve::NativeReason::ProfileCrossesAxis.note());
        return None;
    }
    let operation = Operation::Revolve {
        profile,
        origin: axis.origin,
        direction: axis.direction,
        angle,
        symmetric,
        op,
        unread_control: unresolved_control,
    };
    index.note_operation(&source.id(), operation);
    if unresolved_control {
        losses.push(InventorLossCode::FeatureRevolveControlUnresolved.note(
            "Projected Inventor revolve with its true slot-16 control retained natively with unresolved meaning.",
        ));
    }
    if direction_assumed {
        losses.push(InventorLossCode::FeatureRevolveDirectionAssumed.note(
            "Projected Inventor revolve with the most likely reading of its slot-5 direction control: value 1 reverses the work-axis span outside segment major version 16, and value 2 spans the slot-4 total angle symmetrically about the profile plane.",
        ));
    }
    Some(Ok(result))
}

fn face_profile_pair(
    participants: &[crate::pmdc::PmDcReference],
    is_bend: impl Fn(crate::pmdc::PmDcReference) -> bool,
) -> Option<(u32, u32)> {
    let (sketch, plate) = match participants {
        [sketch, plate] => (sketch, plate),
        [sketch, plate, bend] if is_bend(*bend) => (sketch, plate),
        _ => return None,
    };
    Some((sketch.record_ordinal()?, plate.record_ordinal()?))
}

fn plate_sketches<'a>(
    inventory: &'a FeatureInventory,
    sketch: &'a SketchInventory,
) -> HashMap<(&'a str, u32), u32> {
    let sketches = sketch
        .sketches
        .iter()
        .map(|record| {
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            )
        })
        .collect::<HashSet<_>>();
    let features = inventory
        .features
        .iter()
        .map(|record| {
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            )
        })
        .collect::<HashSet<_>>();
    let mut plates = sheet_metal::projection::profiles(inventory, &sketches);
    let labels = crate::label::labels_by_owner(&inventory.labels);
    let mut bent_faces = Vec::new();
    for label in &inventory.labels {
        let token = label.identity.segment_token.as_str();
        let Some((sketch_ordinal, plate_ordinal)) =
            face_profile_pair(label.participants.references(), |bend| {
                bend.record_ordinal().is_some_and(|ordinal| {
                    features.contains(&(token, ordinal))
                        && matches!(
                            labels.get(&(token, ordinal)),
                            Some(Some(label)) if label.class_id() == sheet_metal::BEND_CLASS
                        )
                })
            })
        else {
            continue;
        };
        if sketches.contains(&(token, sketch_ordinal)) && features.contains(&(token, plate_ordinal))
        {
            if label.participants.references().len() == 3 {
                bent_faces.push(((token, plate_ordinal), sketch_ordinal));
            } else {
                plates.insert((token, plate_ordinal), sketch_ordinal);
            }
        }
    }
    for (plate, sketch) in unique_index(bent_faces) {
        if let Some(sketch) = sketch {
            plates.entry(plate).or_insert(sketch);
        }
    }
    plates
}

const PLATE_BEND_SLOTS: [usize; 6] = [4, 9, 10, 11, 12, 13];

fn is_bent_plate(source: &PmDcFeature) -> bool {
    PLATE_BEND_SLOTS
        .iter()
        .any(|slot| source.slot_is_set(*slot))
}

fn project_plate(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Result<FeatureResult, PlateError> {
    let (profile, normal) = plate_profile(source, index).refuse(PlateRefusal::Profile)?;
    let direction = resolve_direction(source, 1, index)
        .and_then(|record| record.unit())
        .refuse(PlateRefusal::Direction)?;
    require(
        cadmpeg_ir::topology::parallel::directions(
            direction,
            cadmpeg_ir::scalar::UnitVector3::normalized(*normal.as_raw())
                .refuse(PlateRefusal::DirectionNormal)?,
            (2.0 * EPS_FEATURE_PROJECT_HOLE_E10).sqrt(),
        ) == Some(cadmpeg_ir::topology::Sense::Forward),
        PlateRefusal::DirectionNormal,
    )?;
    let side = slot_property(source, 2, index)
        .and_then(sheet_metal::operands::plate_side)
        .refuse(PlateRefusal::Side)?;
    let thickness = length_parameter(source, 3, index)
        .and_then(|length| cadmpeg_ir::scalar::PositiveLength::try_from(length).ok())
        .refuse(PlateRefusal::Thickness)?;
    let result = plate_result(ctx, source, index);
    let operation = Operation::Wall {
        profile,
        thickness,
        side,
    };
    Ok(noted_result(ctx, source, index, result, operation).refuse(PlateRefusal::Result)??)
}

fn plate_profile(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Option<(maps::ProfileRead, cadmpeg_ir::scalar::FiniteVector3)> {
    let token = source.identity.segment_token.as_str();
    let selection = slot_property(source, 0, index)?;
    let PmDcFeaturePropertyKind::ProfileSelection { entity_link, .. } = &selection.kind else {
        return None;
    };
    let link = entity_link.index().checked_sub(1)?;
    let sketch_ordinal = *index
        .plate_sketches
        .get(&(token, source.identity.record_ordinal))?;
    let sketch = index
        .sketches
        .get(&(token, sketch_ordinal))
        .and_then(Option::as_ref)?;
    let sketch_id = index.sketch_ids.get(sketch.id().as_str())?.clone();
    let neutral_sketch = index.sketches_by_id.get(sketch_id.as_str())?;
    let mode = ProfileMode::Material;
    let profile = index
        .profiles
        .select(token, sketch_ordinal, neutral_sketch, &[link], mode)?;
    Some((profile, neutral_sketch.axes.normal.into()))
}

fn plate_result(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let output_slot = FeatureFamily::Plate.output_slot(source);
    if output_slot == 15 {
        if source.properties.references().get(6)?.index() != 0
            || enum16(source, 16, PmDcFeatureEnumFamily::PartOperation, index)? != 1
        {
            return None;
        }
        feature_result(ctx, source, output_slot, index)
    } else {
        if [15, 16].iter().any(|slot| source.slot_is_set(*slot)) {
            return None;
        }
        body_result(ctx, source, output_slot, index)
    }
}

fn body_result(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    slot: usize,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let body = slot_property(source, slot, index)?;
    if !matches!(body.kind, PmDcFeaturePropertyKind::SurfaceBody { .. }) {
        return None;
    }
    let bodies = vec![cadmpeg_core::text::NonBlankString::new(body.id())?];
    charged_result(ctx, &source.identity, bodies, body.id())
}

fn charged_result(
    ctx: &DecodeContext<'_>,
    source: &crate::record_identity::RecordIdentity,
    bodies: Vec<cadmpeg_core::text::NonBlankString>,
    native_ref: String,
) -> Option<Result<FeatureResult, CodecError>> {
    let result = FeatureResult::new(source, bodies, native_ref).transpose()?;
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature result topology") {
        return Some(Err(error));
    }
    Some(result)
}

const EXTENT_DISTANCE: u16 = 1;
const EXTENT_SYMMETRIC_DISTANCE: u16 = 2;
const EXTENT_TO_NEXT: u16 = 4;
const EXTENT_THROUGH_ALL: u16 = 5;
const EXTENT_FROM_TO: u16 = 6;
const EXTENT_TO: u16 = 7;

const EXTENT_FROM_PLANE_DISTANCE: u16 = 12;

#[derive(Clone, Copy)]
struct ExtrusionSideSlots {
    length: usize,
    taper: usize,
    point: Option<usize>,
    terminator: Option<usize>,
}

impl ExtrusionSideSlots {
    const FIRST: Self = Self {
        length: 4,
        taper: 5,
        point: Some(25),
        terminator: Some(24),
    };
    const SECOND: Self = Self {
        length: 27,
        taper: 28,
        point: None,
        terminator: None,
    };
}

fn to_next_termination(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    slots: ExtrusionSideSlots,
) -> Option<Termination> {
    let Some(slot) = slots.terminator else {
        return Some(Termination::Unread);
    };
    if source.properties.references().get(slot)?.index() == 0 {
        return Some(Termination::ToFirst);
    }
    let terminator = references(
        source,
        slot,
        PmDcFeatureReferenceFamily::BodySelection,
        index,
    );
    let result = references(
        source,
        26,
        PmDcFeatureReferenceFamily::ObjectCollection,
        index,
    );
    let own = match (terminator, result) {
        (Some(terminator), Some(result)) => {
            !terminator.references().is_empty()
                && terminator.references().iter().all(|body| {
                    result
                        .references()
                        .iter()
                        .any(|member| member.index() == body.index())
                })
        }
        _ => false,
    };
    Some(if own {
        Termination::ToFirst
    } else {
        Termination::Unread
    })
}

fn extrusion_side(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    slots: ExtrusionSideSlots,
    extent: u16,
    label: &PmDcFeatureLabel,
    direction: &cadmpeg_ir::scalar::UnitVector3,
) -> Option<operation::Side> {
    let taper =
        cadmpeg_ir::scalar::SlopeAngle::try_from(angle_parameter(source, slots.taper, index)?)
            .ok()?;
    let termination = match extent {
        EXTENT_DISTANCE | EXTENT_SYMMETRIC_DISTANCE | EXTENT_FROM_PLANE_DISTANCE => {
            Termination::Blind(cadmpeg_ir::scalar::NonZeroLength::from(
                cadmpeg_ir::scalar::PositiveLength::try_from(length_parameter(
                    source,
                    slots.length,
                    index,
                )?)
                .ok()?,
            ))
        }
        EXTENT_TO_NEXT => to_next_termination(source, index, slots)?,
        EXTENT_THROUGH_ALL => Termination::ThroughAll,
        EXTENT_TO if side_has_point(source, slots) => {
            extrusion::work_point_plane(source, label, index, direction)?
        }
        EXTENT_FROM_TO | EXTENT_TO => {
            if side_has_point(source, slots) {
                return None;
            }
            if let Some(target) = extent_target_plane(source, index, 11, 13, 18) {
                Termination::ToPlane(target)
            } else if let Some(target) = extent_target_face(
                source,
                index,
                TargetFace {
                    zero_slots: &[11],
                    flag_slot: 13,
                    expected_flag: 1,
                    target_slot: 18,
                    expected_type: SURFACE_TYPE,
                    selection: operation::FaceSelection::Surface,
                },
                |surface| {
                    matches!(
                        surface.kind,
                        PmDcFeaturePropertyKind::ParametricSurface {
                            references,
                            extension,
                            state,
                            value: 1,
                            ..
                        } if extrusion::zero_surface_controls(
                            surface.save_version_major,
                            references,
                            extension,
                            state,
                        )
                    )
                },
            ) {
                target
            } else if extent == EXTENT_TO {
                extent_target_face(
                    source,
                    index,
                    TargetFace {
                        zero_slots: &[11, 18],
                        flag_slot: 13,
                        expected_flag: 0,
                        target_slot: 12,
                        expected_type: FACE_ITEM_TYPE,
                        selection: operation::FaceSelection::Item,
                    },
                    |item| matches!(&item.kind, PmDcFeaturePropertyKind::FaceItem { index_references } if matches!(index_references.values(), [value] if *value != 0)),
                )?
            } else {
                return None;
            }
        }
        _ => return None,
    };
    Some(operation::Side {
        termination,
        draft: (taper.get() != 0.0).then_some(taper),
    })
}

fn side_has_point(source: &PmDcFeature, slots: ExtrusionSideSlots) -> bool {
    slots.point.is_some_and(|slot| source.slot_is_set(slot))
}

struct ExtentPoint {
    native: String,
    origin: Point3,
}

fn extent_target_point(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    slots: ExtrusionSideSlots,
) -> Option<ExtentPoint> {
    let references = source.properties.references();
    let point = references.get(slots.point?)?.index();
    if point == 0
        || [11, 13, 18].iter().any(|slot| {
            references
                .get(*slot)
                .is_none_or(|reference| reference.index() != 0)
        })
    {
        return None;
    }
    let record = resolve_property(source.identity.segment_token.as_str(), point, index)?;
    if record.identity.type_id.as_str() != type_id_string(WORK_POINT_TYPE) {
        return None;
    }
    let PmDcFeaturePropertyKind::WorkPoint {
        entity_flags: 0,
        values,
        origin,
        references: [first, second],
    } = &record.kind
    else {
        return None;
    };
    if values.len() != if record.save_version_major > 21 { 3 } else { 2 }
        || values.iter().any(|value| *value != 0)
        || first.marker() != 2
        || second.marker() != 2
        || !first.references().is_empty()
        || !second.references().is_empty()
    {
        return None;
    }
    Some(ExtentPoint {
        native: record.id(),
        origin: point_mm(origin),
    })
}

fn require_termination_flag(
    token: &str,
    reference: u32,
    expected: u8,
    index: &ProjectionIndex<'_>,
) -> Option<()> {
    let flag = resolve_property(token, reference, index)?;
    (flag.identity.type_id.as_str() == type_id_string(TERMINATION_FLAG_TYPE)
        && matches!(
            flag.kind,
            PmDcFeaturePropertyKind::TerminationFlag { value } if value == expected
        ))
    .then_some(())
}

fn extent_target_plane(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    plane_slot: usize,
    flag_slot: usize,
    surface_slot: usize,
) -> Option<PlaneTarget> {
    let references = source.properties.references();
    let plane = references.get(plane_slot)?.index();
    let flag = references.get(flag_slot)?.index();
    let surface = references.get(surface_slot)?.index();
    let token = source.identity.segment_token.as_str();
    if plane != 0 {
        if flag != 0 || surface != 0 {
            return None;
        }
        let plane = index
            .work_planes
            .get(&(token, plane.checked_sub(1)?))
            .and_then(Option::as_ref)?;
        let (frame, native) = target_plane(plane.origin, plane.u_axis, plane.v_axis, plane.id())?;
        return Some(PlaneTarget {
            plane: frame,
            native,
            source: PlaneSource::WorkPlane,
        });
    }
    require_termination_flag(token, flag, 1, index)?;
    let surface = resolve_property(token, surface, index)?;
    if surface.identity.type_id.as_str() != type_id_string(SURFACE_TYPE) {
        return None;
    }
    let PmDcFeaturePropertyKind::PlaneSurface {
        origin,
        u_axis,
        v_axis,
        references,
        extension,
        state,
        surface_form,
        value,
    } = surface.kind
    else {
        return None;
    };
    if !extrusion::plane_surface_controls(
        surface.save_version_major,
        references,
        extension,
        state,
        surface_form,
        value,
    ) {
        return None;
    }
    let (plane, native) = target_plane(origin, u_axis, v_axis, surface.id())?;
    Some(PlaneTarget {
        plane,
        native,
        source: PlaneSource::FaceSurface,
    })
}

#[derive(Clone, Copy)]
struct TargetFace<'a> {
    zero_slots: &'a [usize],
    flag_slot: usize,
    expected_flag: u8,
    target_slot: usize,
    expected_type: [u8; 16],
    selection: operation::FaceSelection,
}

fn extent_target_face(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    spec: TargetFace<'_>,
    valid: impl FnOnce(&PmDcFeatureProperty) -> bool,
) -> Option<Termination> {
    let references = source.properties.references();
    if spec
        .zero_slots
        .iter()
        .any(|&slot| references.get(slot).is_none_or(|r| r.index() != 0))
    {
        return None;
    }
    let token = source.identity.segment_token.as_str();
    require_termination_flag(
        token,
        references.get(spec.flag_slot)?.index(),
        spec.expected_flag,
        index,
    )?;
    let target = resolve_property(token, references.get(spec.target_slot)?.index(), index)?;
    if !crate::pmdc::type_id_eq(target.identity.type_id.as_str(), spec.expected_type)
        || !valid(target)
    {
        return None;
    }
    Some(Termination::ToFace {
        native: target.id(),
        source: spec.selection,
    })
}

fn target_plane(
    origin: [cadmpeg_ir::scalar::FiniteReal; 3],
    u_axis: [cadmpeg_ir::scalar::FiniteReal; 3],
    v_axis: [cadmpeg_ir::scalar::FiniteReal; 3],
    native: String,
) -> Option<(
    crate::sketch::read::PlaneFrame,
    cadmpeg_core::text::NonBlankString,
)> {
    let vector = |value: [cadmpeg_ir::scalar::FiniteReal; 3]| {
        Vector3::new(value[0].get(), value[1].get(), value[2].get())
    };
    let u_axis = vector(u_axis);
    let plane = crate::sketch::read::PlaneFrame::new(
        point_mm(&origin),
        u_axis.cross(vector(v_axis)),
        u_axis,
    )?;
    Some((plane, cadmpeg_core::text::NonBlankString::new(native)?))
}

fn project_fillet(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let sets = if source
        .properties
        .references()
        .get(1)
        .is_some_and(|r| r.index() != 0)
    {
        fillet::variable::read(source, index).ok()?
    } else {
        let operands = fillet::operands(
            source,
            label.class_id() == CORNER_ROUND_CLASS_ID,
            |reference| {
                resolve_property(
                    source.identity.segment_token.as_str(),
                    reference.index(),
                    index,
                )
            },
            |reference| {
                length_reference(
                    source.identity.segment_token.as_str(),
                    reference.index(),
                    index,
                )
            },
        )
        .ok()?;
        operands
            .into_iter()
            .map(|operand| FilletSet {
                edges: if operand.direct {
                    edge_selection::resolve(operand.collection, index)
                } else {
                    EdgeRead::Native(operand.set.id())
                },
                radius: operand.radius,
                stations: Vec::new(),
            })
            .collect()
    };
    let operation = Operation::Fillet { sets };
    noted_result(
        ctx,
        source,
        index,
        versioned_result(ctx, source, ResultSlots::FILLET, index),
        operation,
    )
}

fn project_chamfer(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let operands = chamfer::operands(
        source,
        |reference| {
            resolve_property(
                source.identity.segment_token.as_str(),
                reference.index(),
                index,
            )
        },
        |slot| length_parameter(source, slot, index),
        |slot| angle_parameter(source, slot, index),
    )
    .ok()?;
    let chamfer::Operands {
        edges,
        size,
        flip_direction,
        direct,
        ..
    } = operands;
    let operation = Operation::Chamfer {
        edges: if direct {
            edge_selection::resolve(edges, index)
        } else {
            EdgeRead::Native(source.id())
        },
        size,
        flip: flip_direction,
    };
    noted_result(
        ctx,
        source,
        index,
        versioned_result(ctx, source, ResultSlots::CHAMFER, index),
        operation,
    )
}

/// A feature that states its operation, or the first check that its operands
/// fail.
type Admitted = Result<Result<FeatureResult, CodecError>, &'static str>;

const NO_RESULT: &str = "the result slot does not select surface bodies";

fn project_shell(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Admitted {
    let operation = shell_operation(source, index)?;
    let result = feature_result(ctx, source, 9, index);
    noted_result(ctx, source, index, result, operation).ok_or(NO_RESULT)
}

fn shell_operation(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Result<Operation, &'static str> {
    const THICKNESS: &str = "slot 3 is not a positive length";
    const OVERRIDES: &str = "slot 2 does not list face collections with a positive thickness each";
    let slots = source.properties.references();
    if !matches!(slots.len(), 10 | 11) {
        return Err("the property vector has neither 10 nor 11 slots");
    }
    if slots[4].index() != 0 {
        return Err("slot 4 is not null");
    }
    let token = source.identity.segment_token.as_str();
    let face_list = |reference: u32| {
        let collection = resolve_property(token, reference, index)?;
        match &collection.kind {
            PmDcFeaturePropertyKind::References {
                family: PmDcFeatureReferenceFamily::FaceCollection,
                items,
            } => Some((collection.id(), items.references())),
            _ => None,
        }
    };
    let mut distinct = HashSet::new();
    let (removed, items) = face_list(slots[1].index())
        .filter(|(_, items)| {
            items
                .iter()
                .all(|item| item.index() != 0 && distinct.insert(item.index()))
        })
        .ok_or("slot 1 is not a face collection of distinct face items")?;
    let thickness = length_parameter(source, 3, index)
        .and_then(|length| cadmpeg_ir::scalar::PositiveLength::try_from(length).ok())
        .ok_or(THICKNESS)?;
    let overrides = references(source, 2, PmDcFeatureReferenceFamily::SelectionList, index)
        .and_then(|list| {
            list.references()
                .iter()
                .map(|reference| {
                    let selection = resolve_property(token, reference.index(), index)?;
                    let PmDcFeaturePropertyKind::ThickenSelection { faces, parameter } =
                        selection.kind
                    else {
                        return None;
                    };
                    let (collection, items) = face_list(faces.index())?;
                    let value = cadmpeg_ir::scalar::PositiveLength::try_from(length_reference(
                        token,
                        parameter.index(),
                        index,
                    )?)
                    .ok()?;
                    let raw = index.parameter(token, parameter.record_ordinal()?)?;
                    (!items.is_empty()).then(|| (FaceRead::Native(collection), value, raw.id()))
                })
                .collect::<Option<Vec<_>>>()
        })
        .ok_or(OVERRIDES)?;
    Ok(Operation::Shell {
        direction: enum16(source, 0, PmDcFeatureEnumFamily::ShellDirection, index),
        overrides,
        removed: if items.is_empty() {
            FaceRead::Empty
        } else {
            FaceRead::Native(removed)
        },
        thickness,
    })
}

fn project_hole(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Admitted {
    let operation = hole_operation(source, label, index)?;
    let result = versioned_result(ctx, source, ResultSlots::HOLE, index);
    noted_result(ctx, source, index, result, operation).ok_or(NO_RESULT)
}

fn hole_operation(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Result<Operation, &'static str> {
    const HEAD: &str = "slots 3, 4, and 5 do not state the head of the slot-0 form";
    const TIP: &str = "slot 6 is not an angle of a drill tip";
    const TRANSFORM: &str = "slot 8 is not an affine transform";
    let length = |slot| length_parameter(source, slot, index);
    let positive = |value| cadmpeg_ir::scalar::PositiveLength::try_from(value).ok();
    let interior = |value| cadmpeg_ir::scalar::InteriorAngle::try_from(value).ok();
    let hole_form =
        enum16(source, 0, PmDcFeatureEnumFamily::Hole, index).ok_or("slot 0 is not a hole form")?;
    let reversed = boolean(source, 17, index).ok_or("slot 17 is not a Boolean")?;
    let bore = length(1)
        .and_then(positive)
        .ok_or("slot 1 is not a positive diameter")?;
    let head_diameter = || length(3).and_then(positive).ok_or(HEAD);
    let head_depth = || length(4).and_then(positive).ok_or(HEAD);
    let head_angle = || {
        angle_parameter(source, 5, index)
            .and_then(interior)
            .ok_or(HEAD)
    };
    let point_angle = || angle_parameter(source, 6, index).ok_or(TIP);
    let head = match hole_form {
        0 => {
            let point = point_angle()?;
            if point.get() == 0.0 {
                HoleHead::Simple
            } else {
                HoleHead::SimpleDrilled {
                    tip: interior(point).ok_or(TIP)?,
                }
            }
        }
        1 => HoleHead::Countersink {
            diameter: head_diameter()?,
            angle: head_angle()?,
        },
        2 | 3 => {
            let diameter = head_diameter()?;
            let depth = head_depth()?;
            let point = point_angle()?;
            if point.get() == 0.0 {
                HoleHead::Counterbore { diameter, depth }
            } else {
                HoleHead::CounterboreDrilled {
                    diameter,
                    depth,
                    tip: interior(point).ok_or(TIP)?,
                }
            }
        }
        _ => return Err("slot 0 has a hole form without a stated head"),
    };
    let end = hole::termination(source, index, || length(2))
        .ok_or("slots 9 and 13 through 15 do not state the end of the hole")?;
    let transform = source
        .properties
        .references()
        .get(8)
        .and_then(|reference| {
            index
                .transforms
                .get(&(
                    source.identity.segment_token.as_str(),
                    reference.record_ordinal()?,
                ))?
                .as_ref()
        })
        .ok_or(TRANSFORM)?;
    if transform.matrix.rows()[3]
        .iter()
        .zip([0.0, 0.0, 0.0, 1.0])
        .any(|(actual, expected)| (actual - expected).abs() > EPS_FEATURE_PROJECT_HOLE_E10)
    {
        return Err(TRANSFORM);
    }
    // Slot 16 is the owning sketch's direction record: the sketch-plane
    // normal. With the slot-17 Boolean false the hole drills against it;
    // with the Boolean true it drills along it.
    let normal = resolve_direction(source, 16, index)
        .and_then(|record| record.unit())
        .ok_or("slot 16 is not the direction of the sketch normal")?;
    Ok(Operation::Hole(Box::new(Hole {
        head,
        diameter: bore,
        points: hole::centers(source, label, index, transform)
            .ok_or("slots 7, 21, 26, and 27 do not state the hole centers")?,
        direction: if reversed { normal } else { normal.reversed() },
        end,
        thread: thread::hole_fields(source, label, index.thread_definitions, bore),
    })))
}

pub(crate) fn thicken_operand_losses(
    nodes: node::Nodes<'_>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let count = nodes
        .nodes
        .iter()
        .filter(|node| match node.operation(nodes.operations) {
            Some(Operation::Thicken { .. }) => true,
            Some(Operation::OffsetFaces {
                faces,
                unread_controls,
                ..
            }) => *unread_controls || !matches!(faces, FaceRead::Historical { .. }),
            Some(_) => false,
            None => node.native(nodes.operations) == Some("Thicken"),
        })
        .count();
    if count == 0 {
        return Vec::new();
    }
    let mut losses = vec![InventorLossCode::FeatureThickenOperandsNative.note(format!(
        "{count} Inventor Thicken operation(s) retain native face selections or construction operands."
    ))];
    if nodes.nodes.iter().any(|node| {
        matches!(
            node.operation(nodes.operations),
            Some(
                Operation::Thicken {
                    controls: Some(_),
                    ..
                } | Operation::OffsetFaces {
                    unread_controls: true,
                    ..
                }
            )
        )
    }) {
        losses.push(InventorLossCode::FeatureThickenControlsNative.note("Thicken slots 4, 7, 10, 17 and numeric slot 12 and enumeration slots 13, 14 retain native values; their construction meanings are unresolved. Join and cut target-body selections remain unread.".to_owned()));
        losses.push(InventorLossCode::FeatureThickenAutomaticBlendingNative.note("Thicken slot 16 retains automatic blending in native options; the neutral operation has no blending field.".to_owned()));
    }
    if nodes.nodes.iter().any(|node| {
        matches!(
            node.operation(nodes.operations),
            Some(Operation::OffsetFaces {
                unread_controls: true,
                ..
            })
        )
    }) {
        losses.push(InventorLossCode::FeatureThickenSurfaceOutputNative.note("Thicken surface output retains the slot-1 operation value in native options on the neutral face offset.".to_owned()));
    }
    losses
}

fn indexed_thicken_operation(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    inventory: &FeatureInventory,
) -> Result<Operation, thicken::NativeReason> {
    thicken::operation(
        source,
        |reference| {
            index
                .properties
                .get(&(
                    source.identity.segment_token.as_str(),
                    reference.record_ordinal()?,
                ))?
                .as_ref()
                .copied()
        },
        |reference| {
            let ordinal = reference.record_ordinal()?;
            let parameter = index.parameter(source.identity.segment_token.as_str(), ordinal)?;
            let value = index.parameter_values.get(parameter.id().as_str())?;
            Some((parameter, value))
        },
        |reference| {
            index
                .dimensions
                .get(&(
                    source.identity.segment_token.as_str(),
                    reference.record_ordinal()?,
                ))?
                .as_ref()
                .copied()
        },
        |ordinal| {
            inventory
                .record_types
                .get(&source.identity.segment_token)?
                .get(&ordinal)?
                .as_deref()
        },
    )
}

fn project_thicken(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    inventory: &FeatureInventory,
) -> Option<Result<FeatureResult, CodecError>> {
    let operation = indexed_thicken_operation(source, index, inventory).ok()?;
    let projected = if source.properties.references()[15].index() == 0 {
        let body = slot_property(source, 11, index)?;
        charged_result(
            ctx,
            &source.identity,
            vec![cadmpeg_core::text::NonBlankString::new(body.id())?],
            body.id(),
        )
    } else {
        feature_result(ctx, source, 15, index)
    };
    noted_result(ctx, source, index, projected, operation)
}

fn noted_result(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    result: Option<Result<FeatureResult, CodecError>>,
    operation: Operation,
) -> Option<Result<FeatureResult, CodecError>> {
    let result = match result? {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
    index.note_operation(&source.id(), operation);
    Some(Ok(result))
}

#[derive(Clone, Copy)]
struct ResultSlots {
    collection: usize,
    body: usize,
}

impl ResultSlots {
    const EXTRUSION: Self = Self {
        collection: 26,
        body: 14,
    };
    const COMPACT_CUT: Self = Self {
        collection: 19,
        body: 14,
    };
    const HOLE: Self = Self {
        collection: 24,
        body: 18,
    };
    const FILLET: Self = Self {
        collection: 15,
        body: 6,
    };
    const CHAMFER: Self = Self {
        collection: 11,
        body: 7,
    };
}

fn versioned_result(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    slots: ResultSlots,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    if crate::pmdc::class_offsets::stores_class_offsets(source.save_version_major()) {
        if source.properties.references().len() > slots.collection {
            return None;
        }
        body_result(ctx, source, slots.body, index)
    } else {
        feature_result(ctx, source, slots.collection, index)
    }
}

fn feature_result(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    slot: usize,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let collection = slot_property(source, slot, index)?;
    result_from_collection(ctx, &source.identity, collection, index)
}

fn result_from_collection(
    ctx: &DecodeContext<'_>,
    identity: &crate::record_identity::RecordIdentity,
    collection: &PmDcFeatureProperty,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::ObjectCollection,
        items,
    } = &collection.kind
    else {
        return None;
    };
    feature_result_members(ctx, identity, collection, items, index)
}

fn feature_result_members(
    ctx: &DecodeContext<'_>,
    identity: &crate::record_identity::RecordIdentity,
    collection: &PmDcFeatureProperty,
    items: &PmDcReferenceList,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let mut bodies = Vec::new();
    for reference in items.references() {
        let body = resolve_property(identity.segment_token.as_str(), reference.index(), index)?;
        if !matches!(body.kind, PmDcFeaturePropertyKind::SurfaceBody { .. }) {
            return None;
        }
        bodies.push(cadmpeg_core::text::NonBlankString::new(body.id())?);
    }
    charged_result(ctx, identity, bodies, collection.id())
}

pub(super) trait FeatureSlots {
    fn segment_token(&self) -> &str;
    fn property_slots(&self) -> &[crate::pmdc::PmDcReference];
}

impl FeatureSlots for PmDcFeature {
    fn segment_token(&self) -> &str {
        self.identity.segment_token.as_str()
    }

    fn property_slots(&self) -> &[crate::pmdc::PmDcReference] {
        self.properties.references()
    }
}

impl FeatureSlots for PmDcPatternFeature {
    fn segment_token(&self) -> &str {
        self.identity.segment_token.as_str()
    }

    fn property_slots(&self) -> &[crate::pmdc::PmDcReference] {
        &self.property_slots
    }
}

pub(super) fn slot_reference(
    source: &impl FeatureSlots,
    slot: usize,
) -> Option<crate::pmdc::PmDcReference> {
    source.property_slots().get(slot).copied()
}

fn slot_property<'a>(
    source: &impl FeatureSlots,
    slot: usize,
    index: &'a ProjectionIndex<'a>,
) -> Option<&'a PmDcFeatureProperty> {
    index.slot_property(source, slot)
}

fn unique_owner(labels: &[PmDcFeatureLabel], feature: &PmDcFeature) -> bool {
    labels
        .iter()
        .filter(|label| {
            label.identity.segment_token == feature.identity.segment_token
                && label.header.owner.record_ordinal() == Some(feature.identity.record_ordinal)
        })
        .take(2)
        .count()
        == 1
}

fn resolve_property<'a>(
    token: &str,
    reference: u32,
    index: &'a ProjectionIndex<'a>,
) -> Option<&'a PmDcFeatureProperty> {
    index
        .properties
        .get(&(token, reference.checked_sub(1)?))
        .and_then(Option::as_ref)
        .copied()
}

fn references<'a>(
    source: &PmDcFeature,
    slot: usize,
    family: PmDcFeatureReferenceFamily,
    index: &'a ProjectionIndex<'a>,
) -> Option<&'a PmDcReferenceList> {
    match &slot_property(source, slot, index)?.kind {
        PmDcFeaturePropertyKind::References {
            family: actual,
            items,
        } if *actual == family => Some(items),
        _ => None,
    }
}

const EXTENT_TYPE_12_FIRST_MAJOR: u8 = 22;

pub(crate) const fn extent_type_value(major: u8) -> i16 {
    if crate::pmdc::class_offsets::stores_class_offsets(major) {
        10
    } else if major >= EXTENT_TYPE_12_FIRST_MAJOR {
        12
    } else {
        11
    }
}

const fn hole_type_value(major: u8) -> i16 {
    if major == 10 {
        2
    } else {
        3
    }
}

fn enum16(
    source: &PmDcFeature,
    slot: usize,
    family: PmDcFeatureEnumFamily,
    index: &ProjectionIndex<'_>,
) -> Option<u16> {
    let property = slot_property(source, slot, index)?;
    let expected_type = match family {
        PmDcFeatureEnumFamily::Extent => extent_type_value(property.save_version_major),
        PmDcFeatureEnumFamily::Hole => hole_type_value(property.save_version_major),
        PmDcFeatureEnumFamily::Fillet
        | PmDcFeatureEnumFamily::Chamfer
        | PmDcFeatureEnumFamily::PlateSide
        | PmDcFeatureEnumFamily::Motion
        | PmDcFeatureEnumFamily::ShellDirection => 2,
        PmDcFeatureEnumFamily::PartOperation => return property.part_operation(),
        PmDcFeatureEnumFamily::Auxiliary
        | PmDcFeatureEnumFamily::ThickenControl13
        | PmDcFeatureEnumFamily::ThickenControl14 => return None,
    };
    match property.kind {
        PmDcFeaturePropertyKind::Enumeration {
            family: actual,
            type_value,
            value,
        } if actual == family && type_value == expected_type => Some(value),
        _ => None,
    }
}

fn boolean(source: &impl FeatureSlots, slot: usize, index: &ProjectionIndex<'_>) -> Option<bool> {
    index.slot_boolean(source, slot)
}

fn resolve_direction<'a>(
    source: &PmDcFeature,
    slot: usize,
    index: &'a ProjectionIndex<'a>,
) -> Option<&'a crate::sketch::PmDcDirection> {
    let reference = source.properties.references().get(slot)?;
    index
        .directions
        .get(&(
            source.identity.segment_token.as_str(),
            reference.index().checked_sub(1)?,
        ))
        .and_then(Option::as_ref)
        .copied()
}

fn length_parameter(
    source: &impl FeatureSlots,
    slot: usize,
    index: &ProjectionIndex<'_>,
) -> Option<Length> {
    length_reference(
        source.segment_token(),
        slot_reference(source, slot)?.index(),
        index,
    )
}

impl<'a> ProjectionIndex<'a> {
    fn parameter(&self, token: &str, ordinal: u32) -> Option<&'a crate::design::PmDcParameter> {
        self.parameters.get(&(token, ordinal)).copied().flatten()
    }

    fn parameter_value(&self, token: &str, ordinal: u32) -> Option<&ParameterValue> {
        let parameter = self.parameter(token, ordinal)?;
        self.parameter_values.get(parameter.id().as_str())
    }

    fn slot_property(
        &self,
        source: &impl FeatureSlots,
        slot: usize,
    ) -> Option<&'a PmDcFeatureProperty> {
        self.properties
            .get(&(
                source.segment_token(),
                slot_reference(source, slot)?.index().checked_sub(1)?,
            ))
            .and_then(Option::as_ref)
            .copied()
    }

    fn slot_boolean(&self, source: &impl FeatureSlots, slot: usize) -> Option<bool> {
        boolean_value(self.slot_property(source, slot)?)
    }

    fn angle_value(&self, token: &str, ordinal: u32) -> Option<Angle> {
        match self.parameter_value(token, ordinal)? {
            ParameterValue::Angle(value) => Some(*value),
            _ => None,
        }
    }
}

pub(crate) fn boolean_value(property: &PmDcFeatureProperty) -> Option<bool> {
    match property.kind {
        PmDcFeaturePropertyKind::Boolean { value, .. } => Some(value),
        _ => None,
    }
}

fn length_reference(token: &str, reference: u32, index: &ProjectionIndex<'_>) -> Option<Length> {
    match index.parameter_value(token, reference.checked_sub(1)?)? {
        ParameterValue::Length(value) if value.get() >= 0.0 => Some(*value),
        _ => None,
    }
}

fn raw_length_reference(
    token: &str,
    reference: u32,
    index: &ProjectionIndex<'_>,
) -> Option<Length> {
    stitch::millimetres(index.parameter(token, reference.checked_sub(1)?)?)
}

fn angle_parameter(
    source: &impl FeatureSlots,
    slot: usize,
    index: &ProjectionIndex<'_>,
) -> Option<Angle> {
    index.angle_value(
        source.segment_token(),
        slot_reference(source, slot)?.index().checked_sub(1)?,
    )
}

pub(crate) type PmDcFeatureProperty = Located<PmDcFeaturePropertyPayload>;

impl RecordPayload for PmDcFeaturePropertyPayload {
    const KIND: &'static str = "feature-property";
}

pub(crate) type PmDcPatternFeature = Located<PmDcPatternFeaturePayload>;

impl RecordPayload for PmDcPatternFeaturePayload {
    const KIND: &'static str = "pattern-feature";
}

pub(crate) type PmDcEntityStyleLink = Located<PmDcEntityStyleLinkPayload>;

impl RecordPayload for PmDcEntityStyleLinkPayload {
    const KIND: &'static str = "entity-style-link";
}

pub(crate) type PmDcFeature = Located<PmDcFeaturePayload>;

impl PmDcFeaturePayload {
    pub(crate) fn save_version_major(&self) -> u8 {
        self.save_version_major
    }

    fn slot_is_set(&self, slot: usize) -> bool {
        self.properties
            .references()
            .get(slot)
            .is_some_and(|reference| reference.index() != 0)
    }
}

impl RecordPayload for PmDcFeaturePayload {
    const KIND: &'static str = "feature";
}

pub(crate) type PmDcKernelEntityLink = Located<PmDcKernelEntityLinkPayload>;

impl PmDcKernelEntityLink {
    pub(crate) fn targets_carrier(&self, segment_token: &str, record_ordinal: u32) -> bool {
        self.header_value == 0
            && self.identity.segment_token.as_str() == segment_token
            && self.body.qualified()
            && self.body.record_ordinal() == Some(record_ordinal)
    }
}

impl RecordPayload for PmDcKernelEntityLinkPayload {
    const KIND: &'static str = "kernel-entity-link";
}

pub(crate) type PmDcWorkPlane = Located<PmDcWorkPlanePayload>;

impl RecordPayload for PmDcWorkPlanePayload {
    const KIND: &'static str = "work-plane";
}

pub(crate) type PmDcFeatureTerminator = Located<PmDcFeatureTerminatorPayload>;

impl RecordPayload for PmDcFeatureTerminatorPayload {
    const KIND: &'static str = "feature-terminator";
}

#[cfg(test)]
#[cfg(test)]
pub(crate) mod tests {

    mod holes;
    mod sheet_metal;
    mod thicken;

    use super::{
        PmDcEntityStyleLink, PmDcEntityStyleLinkPayload, PmDcFeature, PmDcFeatureEnumFamily,
        PmDcFeaturePayload, PmDcFeatureProperty, PmDcFeaturePropertyKind,
        PmDcFeaturePropertyPayload, PmDcFeatureReferenceFamily, PmDcWorkPlane,
        PmDcWorkPlanePayload, ProjectionIndex, BOOLEAN_TYPE, END_OF_FEATURES_TYPE,
        ENTITY_STYLE_LINK_TYPE, EXTRUSION_CLASS_ID, FEATURE_TYPE, PLANE_SURFACE_FORM,
        SURFACE_EXTRUSION_CLASS_ID, WORK_PLANE_TYPE,
    };
    use crate::label::PmDcFeatureLabelPayloadWire;
    use crate::label::{
        parse_label, ClassId, PmDcFeatureLabel, PmDcFeatureLabelPayload, PmDcLinkedHeader,
        FEATURE_LABEL_TYPE,
    };

    use crate::design::{ParameterValue, PmDcUnitDimension, ReadParameter};
    use crate::pmdc::{PmDcContentHeader, PmDcReferenceList, PmDcU32List};
    use crate::record_identity::Located;
    use crate::rse::SegmentKind;
    use crate::test_support::reference_list::counted_list;
    use crate::test_support::reference_list::reference_list_bytes;
    use crate::test_support::test_fixtures::assert_issue_refused_before_push;
    use crate::test_support::test_fixtures::with_first_record;
    use crate::test_support::test_fixtures::{parse, primary_envelope_fixture};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{Angle, Length};
    use std::collections::BTreeMap;

    fn object_collection_result(items: &[u32]) -> (PmDcFeature, [PmDcFeatureProperty; 2]) {
        let properties = [
            test_property(
                1,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::ObjectCollection,
                    items: reference_list(items),
                },
            ),
            test_property(
                2,
                PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) },
            ),
        ];
        (test_feature(0, 1, &[(0, 1)]), properties)
    }

    #[test]
    fn feature_result_refuses_entity_limit_before_creation() {
        let (source, properties) = object_collection_result(&[3]);
        let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("projection context");
        assert!(matches!(
            super::feature_result(&ctx, &source, 0, &index),
            Some(Err(CodecError::ResourceLimit(limit)))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "project Inventor feature result topology"
        ));
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        assert!(matches!(
            super::feature_result(&ctx, &source, 0, &index),
            Some(Ok(_))
        ));
    }

    #[test]
    fn duplicate_feature_result_members_skip_without_entity_charge() {
        let (source, properties) = object_collection_result(&[3, 3]);
        let index = test_projection_index(&properties, &[], &[], &[], &[], &[], &[], &[]);
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("projection context");
        assert!(super::feature_result(&ctx, &source, 0, &index).is_none());
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        assert!(super::feature_result(&ctx, &source, 0, &index).is_none());
    }

    fn inventory_with_record(
        type_id: [u8; 16],
        payload: &[u8],
        policy: DecodePolicy,
    ) -> Result<super::FeatureInventory, CodecError> {
        with_record(type_id, payload, policy, crate::test_support::features)
    }

    fn with_record<T>(
        type_id: [u8; 16],
        payload: &[u8],
        policy: DecodePolicy,
        read: impl FnOnce(&DecodeContext<'_>, &crate::rse::RseInventory<'_>) -> Result<T, CodecError>,
    ) -> Result<T, CodecError> {
        with_first_record(
            &primary_envelope_fixture(),
            type_id,
            payload,
            policy,
            |segment| segment.kind = SegmentKind::PmDc,
            read,
        )
    }

    #[test]
    fn an_undecodable_profile_body_is_counted_and_is_no_record_issue() {
        let payload = [0u8; 8];
        let kernel = crate::kernel::KERNEL_RECORD_TYPE_ID;
        let inventory = inventory_with_record(kernel, &payload, DecodePolicy::service())
            .expect("feature inventory");
        assert!(inventory.issues.is_empty());
        let bodies = with_record(kernel, &payload, DecodePolicy::service(), |ctx, rse| {
            super::profile::decode_profile_bodies(ctx, rse)
        })
        .expect("profile bodies");
        assert_eq!((bodies.bodies.len(), bodies.undecoded), (0, 1));
    }

    #[test]
    fn an_incomplete_profile_body_emits_profile_body_undecoded_loss() {
        use cadmpeg_asm::kernel_header::RefWidth;
        use cadmpeg_asm::test_support::carrier::{
            put_double, put_fields, put_header, put_int, put_plain, put_state, put_surface,
            put_triple, INT, REF,
        };
        let width = RefWidth::Eight;
        let mut raw = Vec::new();
        put_header(&mut raw, width);
        // Slot 0: asmheader.
        put_plain(&mut raw, width, "asmheader", &[]);
        // Slots 1..=3: body (key 7), lump, shell.
        put_plain(
            &mut raw,
            width,
            "body",
            &[
                (REF, -1),
                (INT, 7),
                (REF, -1),
                (REF, 2),
                (REF, -1),
                (REF, -1),
            ],
        );
        put_plain(
            &mut raw,
            width,
            "lump",
            &[
                (REF, -1),
                (INT, -1),
                (REF, -1),
                (REF, -1),
                (REF, 3),
                (REF, 1),
            ],
        );
        put_plain(
            &mut raw,
            width,
            "shell",
            &[
                (REF, -1),
                (INT, -1),
                (REF, -1),
                (REF, -1),
                (REF, -1),
                (REF, 4),
                (REF, -1),
                (REF, 2),
            ],
        );
        // Slot 4: face pointing at loop 6 and surface 5.
        put_fields(
            &mut raw,
            width,
            "face",
            &[
                (REF, -1),
                (INT, -1),
                (REF, -1),
                (REF, -1),
                (REF, 6),
                (REF, 3),
                (REF, -1),
                (REF, 5),
            ],
        );
        raw.extend_from_slice(&[0x0b, 0x0b, 0x11]);
        // Slot 5: sphere-surface.
        put_surface(&mut raw, width, [0.0; 3]);
        // Slot 6: loop owned by face 4 pointing at coedge 7.
        put_plain(
            &mut raw,
            width,
            "loop",
            &[
                (REF, -1),
                (INT, -1),
                (REF, -1),
                (REF, -1),
                (REF, 7),
                (REF, 4),
            ],
        );
        // Slot 7: coedge pointing at edge 8.
        put_fields(
            &mut raw,
            width,
            "coedge",
            &[
                (REF, -1),
                (INT, -1),
                (REF, -1),
                (REF, 7),
                (REF, 7),
                (REF, 7),
                (REF, 8),
            ],
        );
        raw.push(0x0b);
        put_int(&mut raw, width, REF, 6);
        put_int(&mut raw, width, INT, 0);
        put_int(&mut raw, width, REF, -1);
        raw.push(0x11);
        // Slot 8: closed edge referencing vertex 9 at both ends.
        put_fields(
            &mut raw,
            width,
            "edge",
            &[(REF, -1), (INT, -1), (REF, -1), (REF, 9)],
        );
        put_double(&mut raw, 0.0);
        put_int(&mut raw, width, REF, 9);
        put_double(&mut raw, std::f64::consts::TAU);
        put_int(&mut raw, width, REF, 7);
        put_int(&mut raw, width, REF, 10);
        raw.extend_from_slice(&[0x0b, 0x11]);
        // Slot 9: vertex with missing point reference (-1), so emit_edges_dense
        // keeps edge 8 while emit_vertices_dense drops vertex 9.
        put_plain(
            &mut raw,
            width,
            "vertex",
            &[
                (REF, -1),
                (INT, -1),
                (REF, -1),
                (REF, 8),
                (INT, 0),
                (REF, -1),
            ],
        );
        // Slot 10: closed circle curve.
        put_fields(
            &mut raw,
            width,
            "ellipse-curve",
            &[(REF, -1), (INT, -1), (REF, -1)],
        );
        put_triple(&mut raw, 0x13, [0.0; 3]);
        put_triple(&mut raw, 0x14, [0.0, 0.0, 1.0]);
        put_triple(&mut raw, 0x14, [1.0, 0.0, 0.0]);
        put_double(&mut raw, 1.0);
        raw.extend_from_slice(&[0x0b, 0x0b, 0x11]);
        put_state(&mut raw, width, (13, -1, -1, 0), &[]);
        let payload = crate::test_support::history_carrier::framed_carrier(&raw);
        let bodies = with_record(
            crate::kernel::KERNEL_RECORD_TYPE_ID,
            &payload,
            DecodePolicy::service(),
            super::profile::decode_profile_bodies,
        )
        .expect("profile bodies");
        assert_eq!((bodies.bodies.len(), bodies.undecoded), (1, 0));
        assert_eq!(bodies.bodies[0].wires.len(), 1);
        assert!(bodies.bodies[0].wires[0].edges.is_empty());
        assert_eq!(bodies.bounded.len(), 1);
        let loss = &bodies.bounded[0];
        assert_eq!(
            loss.code,
            crate::loss::InventorLossCode::FeatureProfileBodyUndecoded.kind()
        );
        assert_eq!(loss.severity, cadmpeg_ir::report::Severity::Warning);
        assert_eq!(loss.count, None);
        assert_eq!(loss.entity, None);
    }

    #[test]
    fn feature_parse_issue_refuses_entity_limit_before_push() {
        assert_issue_refused_before_push("admit Inventor PmDc feature issue", |policy| {
            inventory_with_record(END_OF_FEATURES_TYPE, &[], policy).map(|found| found.issues.len())
        });
    }

    pub(in crate::feature) fn straight_edge(
        end: f64,
    ) -> crate::feature::edge_selection::historical::SelectedEdge {
        let point = |x| {
            cadmpeg_ir::scalar::FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, 0.0, 0.0))
                .expect("point")
        };
        crate::feature::edge_selection::historical::SelectedEdge {
            owner: 7,
            owners: 1,
            geometry: crate::feature::edge_selection::geometry::EdgeGeometry {
                start: point(0.0),
                end: point(end),
                interior: point(end / 2.0),
                tangent: cadmpeg_ir::scalar::UnitVector3::X_AXIS,
            },
            faces: None,
            qualifier_assumed: false,
            fitted: false,
        }
    }

    pub(crate) fn work_point(ordinal: u32, origin: [f64; 3]) -> PmDcFeatureProperty {
        crate::record_identity::Located::new(
            PmDcFeaturePropertyPayload {
                save_version_major: 19,
                header: test_header(),
                kind: PmDcFeaturePropertyKind::WorkPoint {
                    entity_flags: 0,
                    values: vec![0; 3],
                    origin: origin
                        .map(|value| cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite")),
                    references: [reference_list(&[]), reference_list(&[])],
                },
            },
            crate::record_identity::RecordTypeId::from_bytes(
                crate::sketch::spatial::WORK_POINT_TYPE,
            ),
            segment(),
            ordinal,
        )
    }

    pub(crate) fn segment() -> cadmpeg_ir::ids::IdentityKey {
        cadmpeg_ir::identity_key!("generated")
    }

    pub(crate) fn reference(index: u32) -> crate::pmdc::PmDcReference {
        crate::pmdc::PmDcReference::new(index, index != 0)
            .expect("test reference index fits 31 bits")
    }

    pub(crate) fn reference_list(values: &[u32]) -> PmDcReferenceList {
        counted_list(2, values.iter().copied().map(reference).collect())
    }

    pub(crate) fn test_header() -> PmDcContentHeader {
        PmDcContentHeader {
            header_value: 0,
            header_id: 0,
            next: reference(0),
            flags: 0,
            flags_extension: None,
            context: reference(0),
            source_index: 0,
            stamps: Vec::new(),
        }
    }

    pub(crate) fn test_property(
        ordinal: u32,
        kind: PmDcFeaturePropertyKind,
    ) -> PmDcFeatureProperty {
        let type_id = match &kind {
            PmDcFeaturePropertyKind::PlaneSurface { .. } => {
                crate::record_identity::RecordTypeId::from_bytes(super::SURFACE_TYPE)
            }
            PmDcFeaturePropertyKind::TerminationFlag { .. } => {
                crate::record_identity::RecordTypeId::from_bytes(super::TERMINATION_FLAG_TYPE)
            }
            PmDcFeaturePropertyKind::FaceItem { .. } => {
                crate::record_identity::RecordTypeId::from_bytes(super::FACE_ITEM_TYPE)
            }
            _ => crate::record_identity::RecordTypeId::try_from(format!("{ordinal:032x}"))
                .expect("test GUID"),
        };
        Located::new(
            PmDcFeaturePropertyPayload {
                save_version_major: 16,
                header: test_header(),
                kind,
            },
            type_id,
            segment().clone(),
            ordinal,
        )
    }

    pub(crate) fn test_feature(
        ordinal: u32,
        slot_count: usize,
        slots: &[(usize, u32)],
    ) -> PmDcFeature {
        test_feature_at(16, ordinal, slot_count, slots)
    }

    pub(crate) fn test_feature_at(
        version: u8,
        ordinal: u32,
        slot_count: usize,
        slots: &[(usize, u32)],
    ) -> PmDcFeature {
        let mut references = vec![reference(0); slot_count];
        for (slot, record_ordinal) in slots {
            references[*slot] = reference(record_ordinal + 1);
        }
        Located::new(
            PmDcFeaturePayload {
                save_version_major: version,
                header: test_header(),
                state: 69,
                outline_value: 0,
                properties: PmDcReferenceList::new(
                    2,
                    (!references.is_empty()).then_some(crate::pmdc::PmDcListMetadata::U32([
                        u32::try_from(slot_count).expect("fixture value fits u32"),
                        0,
                    ])),
                    references,
                )
                .expect("test list metadata matches length"),
                value: 0,
            },
            crate::record_identity::RecordTypeId::from_bytes(FEATURE_TYPE),
            segment().clone(),
            ordinal,
        )
    }

    pub(super) fn label_payload(
        save_version_major: u8,
        owner_ordinal: u32,
        index: u32,
        participants: &[u32],
        name: String,
        class_id: ClassId,
    ) -> PmDcFeatureLabelPayload {
        PmDcFeatureLabelPayload::try_from(PmDcFeatureLabelPayloadWire {
            save_version_major,
            header: PmDcLinkedHeader {
                header_value: 0,
                header_id: 0,
                values: [0; 2],
                flags_extension: None,
                owner: reference(owner_ordinal + 1),
                parent: reference(0),
                next: reference(0),
            },
            index,
            participants: reference_list(participants),
            name,
            name_units: None,
            class_id: class_id.into(),
        })
        .expect("valid label fixture")
    }

    /// The version 18 kernel entity link at `ordinal` that joins body record 1
    /// to the kernel entity `entity_id`.
    pub(super) fn body_entity_link(
        segment: cadmpeg_ir::ids::IdentityKey,
        ordinal: u32,
        entity_id: u32,
    ) -> crate::feature::PmDcKernelEntityLink {
        Located::new(
            crate::feature::PmDcKernelEntityLinkPayload {
                save_version_major: 18,
                header_value: 0,
                header_id: 77,
                selection_source: 0,
                state: 0,
                body: reference(1),
                entity_id,
                entity_type: 42,
            },
            crate::record_identity::RecordTypeId::from_bytes(
                crate::feature::KERNEL_ENTITY_LINK_TYPE,
            ),
            segment,
            ordinal,
        )
    }

    pub(super) fn work_axis(ordinal: u32, origin: [f64; 3], span: [f64; 3]) -> PmDcFeatureProperty {
        let finite = |values: [f64; 3]| {
            values.map(|value| cadmpeg_ir::scalar::FiniteReal::new(value).expect("finite"))
        };
        Located::new(
            crate::feature::PmDcFeaturePropertyPayload {
                save_version_major: 19,
                header: test_header(),
                kind: PmDcFeaturePropertyKind::WorkAxis {
                    entity_flags: 0,
                    values: vec![0; 3],
                    references: reference_list(&[]),
                    marker: false,
                    origin: finite(origin),
                    span: finite(span),
                    state: 0,
                },
            },
            crate::record_identity::RecordTypeId::from_bytes(
                crate::sketch::spatial::WORK_AXIS_TYPE,
            ),
            segment(),
            ordinal,
        )
    }

    pub(crate) fn test_label(
        owner_ordinal: u32,
        index: u32,
        class_id: ClassId,
        participants: &[u32],
    ) -> PmDcFeatureLabel {
        Located::new(
            label_payload(
                16,
                owner_ordinal,
                index,
                participants,
                format!("Feature {index}"),
                class_id,
            ),
            crate::record_identity::RecordTypeId::from_bytes(FEATURE_LABEL_TYPE),
            segment().clone(),
            owner_ordinal + 1000,
        )
    }

    pub(super) fn raw_parameter(ordinal: u32) -> crate::design::PmDcParameter {
        Located::new(
            crate::design::PmDcParameterPayload {
                save_version_major: 16,
                header: crate::pmdc::PmDcContentHeader {
                    header_value: 0,
                    header_id: 0,
                    next: reference(0),
                    flags: 0,
                    flags_extension: None,
                    context: reference(0),
                    source_index: ordinal,
                    stamps: Vec::new(),
                },
                name: format!("p{ordinal}"),
                name_value: 0,
                unit: reference(0),
                formula: reference(0),
                nominal_value: cadmpeg_ir::scalar::FiniteReal::ZERO,
                model_value: cadmpeg_ir::scalar::FiniteReal::ZERO,
                tolerance: 0,
                terminal_value: 0,
            },
            crate::record_identity::RecordTypeId::try_from(
                "264d8790d011f8d10008cabc0663dc09".to_owned(),
            )
            .expect("test GUID"),
            segment().clone(),
            ordinal,
        )
    }

    pub(super) fn neutral_parameter(
        raw: &crate::design::PmDcParameter,
        value: ParameterValue,
    ) -> ReadParameter {
        let mut parameter = ReadParameter {
            id: ParameterId::mint(format!(
                "inventor:design:parameter#{}",
                raw.identity.record_ordinal
            ))
            .expect("identity grammar"),
            owner: None,
            name: raw.name.clone(),
            formula: crate::design::Formula::default(),
            dimension: PmDcUnitDimension::Dimensionless,
            number: None,
            symbol: None,
            native_ref: raw.id(),
        };
        cache(&mut parameter, Some(value));
        parameter
    }

    pub(crate) fn cache(parameter: &mut ReadParameter, value: Option<ParameterValue>) {
        let Some(value) = value else {
            parameter.number = None;
            return;
        };
        let (dimension, number) = match value {
            ParameterValue::Length(value) => (PmDcUnitDimension::Length, value.get()),
            ParameterValue::Angle(value) => (PmDcUnitDimension::Angle, value.get()),
            ParameterValue::Real(value) => (PmDcUnitDimension::Dimensionless, value.get()),
            ParameterValue::Force(value) => (PmDcUnitDimension::Force, value.get()),
        };
        parameter.dimension = dimension;
        parameter.number = cadmpeg_ir::scalar::FiniteReal::new(number);
    }

    fn test_sketch(raw: &crate::sketch::PmDcSketch) -> crate::sketch::read::ReadSketch {
        crate::sketch::read::ReadSketch {
            native_ref: Some(raw.id()),
            ..crate::test_support::origin_plane_sketch(
                SketchId::mint(format!("inventor:design:sketch#{}-50", segment())).expect("id"),
                "inventor:design:feature#sketch-owner",
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn test_projection_index<'a>(
        properties: &'a [PmDcFeatureProperty],
        parameters: &'a [crate::design::PmDcParameter],
        neutral_parameters: &'a [ReadParameter],
        sketches: &'a [crate::sketch::PmDcSketch],
        neutral_sketches: &'a [crate::sketch::read::ReadSketch],
        directions: &'a [crate::sketch::PmDcDirection],
        transforms: &'a [crate::sketch::PmDcTransform],
        entity_style_links: &'a [PmDcEntityStyleLink],
    ) -> ProjectionIndex<'a> {
        ProjectionIndex {
            result_model: None,
            result_states: None,
            thread_definitions: &[],
            edge_names: std::collections::HashMap::new(),
            dimensions: std::collections::HashMap::new(),
            sketch_entities: std::collections::HashMap::new(),
            properties: crate::record_identity::record_index(properties),
            parameters: crate::record_identity::record_index(parameters),
            parameter_values: super::unique_index(
                neutral_parameters
                    .iter()
                    .map(|parameter| (parameter.native_ref.as_str(), parameter)),
            )
            .into_iter()
            .filter_map(|(record, parameter)| Some((record, parameter?.value()?)))
            .collect(),
            sketches: crate::record_identity::record_index(sketches),
            sketch_ids: neutral_sketches
                .iter()
                .filter_map(|sketch| {
                    sketch
                        .native_ref
                        .as_deref()
                        .map(|native| (native, sketch.id.clone()))
                })
                .collect(),
            sketches_by_id: neutral_sketches
                .iter()
                .map(|sketch| (sketch.id.as_str(), sketch))
                .collect(),
            open_sketches: std::collections::HashMap::new(),
            neutral_entities: std::collections::HashMap::new(),
            incomplete_sketches: std::collections::HashSet::new(),
            directions: crate::record_identity::record_index(directions),
            transforms: crate::record_identity::record_index(transforms),
            entity_style_links: entity_style_links
                .iter()
                .map(|record| {
                    (
                        record.identity.segment_token.as_str(),
                        record.identity.record_ordinal,
                    )
                })
                .collect(),
            work_planes: std::collections::HashMap::new(),
            solid_wrappers: std::collections::HashMap::new(),
            positions: std::collections::HashMap::new(),
            profiles: super::profile::ProfileIndex::new(&[], &[], entity_style_links, &[], &[]),
            plate_sketches: std::collections::HashMap::new(),
            operations: std::cell::RefCell::new(BTreeMap::new()),
            selection_reads: std::cell::RefCell::new(BTreeMap::new()),
            plate_operands: std::cell::RefCell::new(std::collections::HashMap::new()),
        }
    }

    fn generated_extrusion(
        selections: &[u32],
        policy: DecodePolicy,
    ) -> Option<Result<(super::operation::Operation, super::result::FeatureResult), CodecError>>
    {
        generated_extrusion_at(16, 27, selections, policy)
    }

    pub(super) fn generated_extrusion_with_class(
        selections: &[u32],
        policy: DecodePolicy,
        class_id: ClassId,
        slot_count: usize,
    ) -> Option<Result<(super::operation::Operation, super::result::FeatureResult), CodecError>>
    {
        generated_extrusion_for(16, slot_count, selections, policy, class_id)
    }

    /// The generated extrusion as a feature record of segment major version
    /// `version` with `slot_count` property slots. From version 15 slot 26 is
    /// the result collection; in versions 10, 11, 12, and 13 slot 14 is the body
    /// reference.
    fn generated_extrusion_at(
        version: u8,
        slot_count: usize,
        selections: &[u32],
        policy: DecodePolicy,
    ) -> Option<Result<(super::operation::Operation, super::result::FeatureResult), CodecError>>
    {
        generated_extrusion_for(version, slot_count, selections, policy, EXTRUSION_CLASS_ID)
    }

    fn generated_extrusion_for(
        version: u8,
        slot_count: usize,
        selections: &[u32],
        policy: DecodePolicy,
        class_id: ClassId,
    ) -> Option<Result<(super::operation::Operation, super::result::FeatureResult), CodecError>>
    {
        let raw_length = raw_parameter(70);
        let raw_taper = raw_parameter(71);
        let neutral_parameters = vec![
            neutral_parameter(
                &raw_length,
                ParameterValue::Length(Length::new(12.0).expect("finite length fixture")),
            ),
            neutral_parameter(
                &raw_taper,
                ParameterValue::Angle(Angle::new(0.1).expect("finite angle fixture")),
            ),
        ];
        let raw_sketch = crate::test_support::sketch_curves::empty_sketch(16, 50, [0, 0]);
        let neutral_sketch = test_sketch(&raw_sketch);
        let direction = Located::new(
            crate::sketch::PmDcDirectionPayload {
                save_version_major: 16,
                header: test_header(),
                entity_flags: 0,
                parameter: cadmpeg_ir::scalar::FiniteReal::ZERO,
                extension: None,
                direction: [
                    cadmpeg_ir::scalar::FiniteReal::ZERO,
                    cadmpeg_ir::scalar::FiniteReal::ZERO,
                    cadmpeg_ir::scalar::FiniteReal::ONE,
                ],
            },
            crate::record_identity::RecordTypeId::try_from(
                "40df52ced011d0d20008ccbc0663dc09".to_owned(),
            )
            .expect("test GUID"),
            segment().clone(),
            60,
        );
        let entity_link = Located::new(
            PmDcEntityStyleLinkPayload {
                save_version_major: 16,
                header: PmDcLinkedHeader {
                    header_value: 0,
                    header_id: 0,
                    values: [0; 2],
                    flags_extension: None,
                    owner: reference(0),
                    parent: reference(0),
                    next: reference(0),
                },
                value: 0,
                associative_id: 1,
                entity_type: 1,
            },
            crate::record_identity::RecordTypeId::from_bytes(ENTITY_STYLE_LINK_TYPE),
            segment().clone(),
            51,
        );
        let properties = vec![
            test_property(
                1,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::PartOperation,
                    type_value: 5,
                    value: if class_id == super::sheet_cut::CLASS_ID {
                        2
                    } else {
                        1
                    },
                },
            ),
            test_property(
                2,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::BoundaryPatch,
                    items: reference_list(selections),
                },
            ),
            test_property(
                3,
                PmDcFeaturePropertyKind::ProfileSelection {
                    entity_link: reference(52),
                    value: 0,
                },
            ),
            test_property(
                4,
                PmDcFeaturePropertyKind::Boolean {
                    name: String::new(),
                    name_value: 0,
                    value: true,
                },
            ),
            test_property(
                5,
                PmDcFeaturePropertyKind::Enumeration {
                    family: PmDcFeatureEnumFamily::Extent,
                    type_value: 11,
                    value: 1,
                },
            ),
            test_property(
                6,
                PmDcFeaturePropertyKind::Boolean {
                    name: String::new(),
                    name_value: 0,
                    value: false,
                },
            ),
            test_property(
                7,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::ObjectCollection,
                    items: reference_list(&[9]),
                },
            ),
            test_property(
                8,
                PmDcFeaturePropertyKind::SurfaceBody {
                    body: reference(30),
                },
            ),
        ];
        let result = if crate::pmdc::class_offsets::stores_class_offsets(version) {
            (14, 8)
        } else {
            (if slot_count == 20 { 19 } else { 26 }, 7)
        };
        let feature = test_feature_at(
            version,
            100,
            slot_count,
            &[
                (0, 1),
                (1, 2),
                (2, 60),
                (3, 4),
                (4, 70),
                (5, 71),
                (6, 5),
                (7, 6),
                (
                    if class_id == super::sheet_cut::CLASS_ID {
                        1
                    } else {
                        23
                    },
                    2,
                ),
                result,
            ],
        );
        let label = test_label(100, 5, class_id, &[51]);
        let raw_parameters = vec![raw_length, raw_taper];
        let index = test_projection_index(
            &properties,
            &raw_parameters,
            &neutral_parameters,
            std::slice::from_ref(&raw_sketch),
            std::slice::from_ref(&neutral_sketch),
            std::slice::from_ref(&direction),
            &[],
            std::slice::from_ref(&entity_link),
        );
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &policy).expect("projection context");
        let result = super::project_extrusion(&ctx, &feature, &label, &index, &mut Vec::new())?;
        Some(result.map(|result| {
            (
                index
                    .operations
                    .borrow()
                    .get(&feature.id())
                    .expect("operation")
                    .clone(),
                result,
            )
        }))
    }

    #[test]
    fn duplicate_extrusion_selections_skip_before_feature_entity_charge() {
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        assert!(generated_extrusion(&[4, 4], policy).is_none());
    }

    #[test]
    fn class_offset_major_extrusions_read_their_body_reference_as_the_result() {
        for (version, slot_count) in [(10, 25), (12, 25), (13, 26)] {
            let (projected, _) =
                generated_extrusion_at(version, slot_count, &[4], DecodePolicy::service())
                    .expect("extrusion candidate")
                    .expect("extrusion projection");
            assert!(
                matches!(projected, super::operation::Operation::Extrude { .. }),
                "version {version}"
            );
        }
        assert!(generated_extrusion_at(13, 27, &[4], DecodePolicy::service()).is_none());
    }

    #[test]
    fn a_label_name_with_an_unpaired_surrogate_keeps_its_code_units() {
        let stored = [0x0059u16, 0xdca5, 0x006b];
        let mut label = Vec::new();
        label.extend_from_slice(&0u32.to_le_bytes());
        label.extend_from_slice(&18u16.to_le_bytes());
        for value in [0u32, 0, 0x8000_000d, 0, 0, 4] {
            label.extend_from_slice(&value.to_le_bytes());
        }
        label.extend_from_slice(&reference_list_bytes(&[0x8000_0013]));
        label.extend_from_slice(&3u32.to_le_bytes());
        for unit in stored {
            label.extend_from_slice(&unit.to_le_bytes());
        }
        label.extend_from_slice(&[0xabu8; 16]);
        let parsed = parse(&label, |ctx, source| {
            parse_label(ctx, source, 16).expect("label")
        });
        assert_eq!(parsed.name, "Y\u{fffd}k");
        assert!(parsed.name_replaced());
        assert_eq!(parsed.name_units.as_deref(), Some(&stored[..]));

        let wire = |name: &str, units: &[u16]| PmDcFeatureLabelPayloadWire {
            save_version_major: 16,
            header: parsed.header.clone(),
            index: 4,
            participants: parsed.participants.clone(),
            name: name.to_owned(),
            name_units: Some(units.to_vec()),
            class_id: "ab".repeat(16),
        };
        assert!(PmDcFeatureLabelPayload::try_from(wire("Y\u{fffd}k", &stored)).is_ok());
        assert!(PmDcFeatureLabelPayload::try_from(wire("Yk", &stored)).is_err());
        assert!(PmDcFeatureLabelPayload::try_from(wire("Yk", &[0x59, 0x6b])).is_err());
    }

    #[test]
    fn class_id_admits_only_the_canonical_lowercase_spelling() {
        let lower = "ab".repeat(16);
        assert_eq!(
            String::from(ClassId::try_from(lower.clone()).expect("lowercase class id")),
            lower
        );
        assert!(ClassId::try_from("AB".repeat(16)).is_err());
    }

    #[test]
    fn duplicate_ordinal_nodes_report_removal_loss() {
        let item = |ordinal: u32, node_ordinal: u64, neutral: bool| {
            let feature = test_feature(ordinal, 0, &[]);
            let mut node =
                super::node::Node::feature(&feature.identity, feature.id(), 0, None).expect("node");
            node.ordinal = node_ordinal;
            super::HistoryItem {
                record: ordinal,
                node,
                label: None,
                result: None,
                neutral,
            }
        };
        let mut projected = vec![item(10, 7, true), item(11, 7, false), item(12, 8, true)];
        let mut neutral = 2_usize;
        let mut losses = Vec::new();
        super::drop_duplicate_ordinals(&mut projected, &mut neutral, &mut losses)
            .expect("drop duplicate ordinals");
        assert_eq!(projected.len(), 1);
        assert_eq!(projected[0].record, 12);
        assert_eq!(neutral, 1);
        assert_eq!(losses.len(), 1);
        assert_eq!(
            losses[0].code.local_code(),
            crate::loss::InventorLossCode::FeatureHistoryStateUnplaced.code()
        );
        assert_eq!(losses[0].count, Some(2));
    }

    mod body_selection;
    mod edge_treatments;
    mod extents;
    mod revolve;
    mod shell;
    mod thread;
}
