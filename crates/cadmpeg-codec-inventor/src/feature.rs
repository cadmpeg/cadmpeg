// SPDX-License-Identifier: Apache-2.0
//! Typed `PmDc` feature records and feature-list terminators.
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

use crate::layout::pm_dc_work_point_fields as work_point;
use crate::pmdc::{
    content_header, inventor_id, reference_list, state_content_header, type_id_string, u32_list,
    Cursor, PmDcContentHeader, PmDcReferenceList, PmDcU32List,
};
use crate::record_identity::{push_identity, push_record, Located, RecordPayload};
use crate::record_issue::{RecordIssue, RecordIssueFamily};
use crate::rse::{RecordFrameState, RseInventory, SegmentBulkState, SegmentKind};
use crate::sketch::read::{ReadEntity, ReadSketch};
use crate::{
    design::{DesignInventory, ReadParameter},
    sketch::SketchInventory,
};
use operation::operands::{ChamferSize, EdgeRead, FaceRead, FilletSet, Hole, HoleHead, PlateSide};
use operation::{Operation, PlaneSource, PlaneTarget, Termination};
use result::FeatureResult;
use sheet_metal::refusal::PlateError;

pub(crate) mod base;
mod bend_part;
pub(crate) mod body_selection;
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
pub(crate) mod node;
pub(crate) mod operation;
pub(crate) mod pattern;
pub(crate) mod profile;
pub(crate) mod result;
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

/// Label class name of a flat-pattern definition.
pub(crate) const FLAT_PATTERN_DEFINITION_KIND: &str = "FlatPatternDefinition";
pub(crate) const FEATURE_TYPE: [u8; 16] = [
    0x91, 0x4d, 0x87, 0x90, 0xd0, 0x11, 0xf8, 0xd1, 0x00, 0x08, 0xca, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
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
/// Mode enumeration of a circular pattern, which its tail names.
const CIRCULAR_PATTERN_MODE_TYPE: [u8; 16] = [
    0x2e, 0xe6, 0x2b, 0x8b, 0xd2, 0x11, 0xdc, 0xdb, 0x60, 0x00, 0xa6, 0xab, 0xc8, 0x43, 0x3c, 0xb0,
];
pub(crate) const PROFILE_SELECTION_TYPE: [u8; 16] = [
    0x3b, 0x24, 0x77, 0xa4, 0xd1, 0x11, 0x8f, 0x96, 0x00, 0x08, 0x26, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
/// Profile selection of a sheet-metal plate; it uses the profile-selection layout.
const PLATE_PROFILE_SELECTION_TYPE: [u8; 16] = [
    0x47, 0x3f, 0x20, 0xfc, 0xd1, 0x11, 0x01, 0xcf, 0x00, 0x08, 0x35, 0xbd, 0x06, 0x63, 0xdc, 0x09,
];
pub(crate) const KERNEL_ENTITY_LINK_TYPE: [u8; 16] = [
    0x21, 0x75, 0x0f, 0xcc, 0xd1, 0x11, 0x27, 0x80, 0xe3, 0x86, 0x19, 0x96, 0x22, 0x59, 0x01, 0x7a,
];
pub(crate) const WORK_PLANE_TYPE: [u8; 16] = [
    0x42, 0xdf, 0x52, 0xce, 0xd0, 0x11, 0xd0, 0xd2, 0x00, 0x08, 0xcc, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
const TERMINATION_FLAG_TYPE: [u8; 16] = [
    0xfd, 0x24, 0x89, 0x3d, 0xd2, 0x11, 0xfa, 0x99, 0x00, 0x08, 0x40, 0xab, 0x06, 0x63, 0xdc, 0x09,
];
const SURFACE_TYPE: [u8; 16] = [
    0xf0, 0x80, 0x12, 0x15, 0xd4, 0x11, 0x9e, 0x8e, 0xef, 0x90, 0xa8, 0xac, 0x7f, 0x9a, 0xc3, 0xff,
];
/// Surface-form value of a plane in a surface record.
const PLANE_SURFACE_FORM: u32 = 25;
/// Surface form 29 and the byte length of its class parameters after the value.
const FORM_29_SURFACE_FORM: u32 = 29;
const FORM_29_PARAMETER_BYTES: usize = 116;
/// Surface form 73 and the byte length of its class parameters after the value.
const FORM_73_SURFACE_FORM: u32 = 73;
const FORM_73_PARAMETER_BYTES: usize = 156;
/// First segment major version whose surface records store a u32 extension
/// value after the three references.
const SURFACE_EXTENSION_FIRST_MAJOR: u8 = 22;
pub(crate) const WORK_POINT_TYPE: [u8; 16] = [
    0x3e, 0xdf, 0x52, 0xce, 0xd0, 0x11, 0xd0, 0xd2, 0x00, 0x08, 0xcc, 0xbc, 0x06, 0x63, 0xdc, 0x09,
];
/// Work-plane value that precedes the explicit plane frame in its extended form.
pub(crate) const WORK_PLANE_FRAME_MARKER: u32 = 0x203;
pub(crate) const WORK_AXIS_TYPE: [u8; 16] = [
    0x89, 0x6c, 0xf0, 0x8e, 0xd1, 0x11, 0x3c, 0x04, 0x60, 0x00, 0x7c, 0xb8, 0x01, 0xf3, 0x1b, 0xb0,
];
/// The origin folder that holds a part's own work planes, axes, and point.
pub(crate) const ORIGIN_FOLDER_TYPE: [u8; 16] = [
    0x09, 0x13, 0x24, 0x2b, 0xd2, 0x11, 0xcc, 0x72, 0x60, 0x00, 0x7b, 0xb7, 0x9b, 0x49, 0xeb, 0xb0,
];
/// A user coordinate system. Its label lists three work planes, three work
/// axes, and a work point, in that order.
pub(crate) const USER_COORDINATE_SYSTEM_TYPE: [u8; 16] = [
    0x4d, 0x20, 0xca, 0x4a, 0x7b, 0x40, 0x3e, 0x43, 0x9a, 0x1b, 0x1c, 0x82, 0x46, 0x47, 0xee, 0xc9,
];
/// Revolve extent value of a full revolution.
const REVOLVE_EXTENT_FULL: u16 = 3;
pub(crate) const FEATURE_LABEL_TYPE: [u8; 16] = [
    0x2b, 0xa4, 0x48, 0x2b, 0xd2, 0x11, 0x58, 0x64, 0x60, 0x00, 0x74, 0xb7, 0x9b, 0x49, 0xeb, 0xb0,
];

#[derive(Debug, Default)]
pub(crate) struct FeatureInventory {
    edge_inputs: edge_selection::EdgeInventory,
    record_types: HashMap<cadmpeg_ir::ids::IdentityKey, HashMap<u32, Option<String>>>,
    pub(crate) features: Vec<PmDcFeature>,
    pub(crate) pattern_features: Vec<PmDcPatternFeature>,
    pub(crate) pattern_operands: pattern::Operands,
    /// The left-out copies that a circular pattern's suppression record lists,
    /// by segment and record ordinal.
    pub(crate) circular_suppressions: HashMap<(String, u32), Vec<[u32; 2]>>,
    pub(crate) terminators: Vec<PmDcFeatureTerminator>,
    pub(crate) properties: Vec<PmDcFeatureProperty>,
    pub(crate) sheet_metal_unfold_rules: Vec<sheet_metal::unfold::Rule>,
    pub(crate) sheet_metal_unfold_selections: Vec<sheet_metal::unfold::Selection>,
    pub(crate) sheet_metal_styles: Vec<sheet_metal::style::Style>,
    pub(crate) sheet_metal_flanges: Vec<sheet_metal::flange::Flange>,
    /// Sheet-metal face records that a Mirror lists as participants.
    pub(crate) sheet_metal_faces: Vec<sheet_metal::flange::Flange>,
    /// Segment major versions of sheet-metal style records without a field layout.
    pub(crate) unread_style_versions: std::collections::BTreeSet<u8>,
    pub(crate) dimensions: Vec<revolve::Dimension>,
    pub(crate) labels: Vec<PmDcFeatureLabel>,
    /// The origin folders that hold a part's own work geometry.
    pub(crate) origin_folders: Vec<crate::record_identity::RecordIdentity>,
    /// The user coordinate systems of a part.
    pub(crate) user_coordinate_systems: Vec<crate::record_identity::RecordIdentity>,
    pub(crate) thread_definitions: Vec<thread::Definition>,
    /// Thread-definition records whose payload does not consume exactly under
    /// the stated grammar; they stay native.
    pub(crate) thread_definition_layout_native: usize,
    pub(crate) entity_style_links: Vec<PmDcEntityStyleLink>,
    pub(crate) kernel_entity_links: Vec<PmDcKernelEntityLink>,
    pub(crate) work_planes: Vec<PmDcWorkPlane>,
    /// Wire bodies of `PmDc` kernel-body records, which profile selections name.
    pub(crate) issues: Vec<RecordIssue>,
}

impl FeatureInventory {
    /// The number of labels that store no display name outside the fixed
    /// browser nodes, given by segment and record ordinal in `fixed_owners`.
    /// The root label of a model root and the label of the end-of-features
    /// record are empty by design and charge no loss.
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
    /// Resolved source facts for their corresponding design feature.
    pub(crate) feature_options: BTreeMap<FeatureId, cadmpeg_ir::design::options::NativeOptions>,
    /// The results that the feature records name, in history order.
    pub(crate) results: Vec<FeatureResult>,
    pub(crate) unresolved_features: usize,
    pub(crate) unresolved_states: usize,
    pub(crate) extrusion_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) revolve_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) edge_treatment_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) loft_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// Surface lofts that stay native because an earlier feature names their
    /// result wrapper.
    pub(crate) refused_surface_lofts: std::collections::HashSet<String>,
    pub(crate) split_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) thicken_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) bend_part_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) plate_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) mirror_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// Operation records, before the body map resolves their operands.
    pub(crate) operations: BTreeMap<String, operation::Operation>,
    /// The selections of refused lofts and sweeps that the profile joins
    /// resolved, by the id of the selection record that states each.
    pub(crate) selection_reads: BTreeMap<String, loft_sweep::ResolvedSelection>,
    /// The history nodes, in history order.
    pub(crate) nodes: Vec<node::Node>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct PmDcFeaturePropertyPayload {
    pub(crate) save_version_major: u8,
    pub(crate) header: PmDcContentHeader,
    pub(crate) kind: PmDcFeaturePropertyKind,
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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct PmDcLinkedHeader {
    header_value: u32,
    header_id: u16,
    values: [u32; 2],
    /// The u32 that segment major versions from 28 store after `values`.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_linked_flags_extension"
    )]
    flags_extension: Option<u32>,
    pub(crate) owner: crate::pmdc::PmDcReference,
    pub(crate) parent: crate::pmdc::PmDcReference,
    pub(crate) next: crate::pmdc::PmDcReference,
}

cadmpeg_core::named_optional_field!(deserialize_linked_flags_extension, u32, "flags_extension");
cadmpeg_core::named_optional_field!(deserialize_surface_extension, u32, "extension");
cadmpeg_core::named_optional_field!(
    deserialize_edge_set_option,
    crate::pmdc::PmDcReference,
    "option"
);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "String")]
pub(crate) struct ClassId(NativeBytes<[u8; 16]>);

impl std::fmt::Display for ClassId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.0.fmt(formatter)
    }
}

impl Serialize for ClassId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.0.serialize(serializer)
    }
}

impl TryFrom<String> for ClassId {
    type Error = String;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        if value.len() != 32
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err("class_id must contain 32 lowercase hexadecimal digits".into());
        }
        let mut bytes = [0; 16];
        for (byte, digits) in bytes.iter_mut().zip(value.as_bytes().chunks_exact(2)) {
            let digit = |value: u8| match value {
                b'0'..=b'9' => value - b'0',
                _ => value - b'a' + 10,
            };
            *byte = digit(digits[0]) * 16 + digit(digits[1]);
        }
        Ok(Self(bytes.into()))
    }
}

impl From<ClassId> for String {
    fn from(value: ClassId) -> Self {
        type_id_string(value.0.into_inner())
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "PmDcFeatureLabelPayloadWire")]
pub(crate) struct PmDcFeatureLabelPayload {
    save_version_major: u8,
    pub(crate) header: PmDcLinkedHeader,
    index: u32,
    pub(crate) participants: PmDcReferenceList,
    name: String,
    /// The stored code units, present only when they hold an unpaired
    /// surrogate that `name` replaces with U+FFFD.
    name_units: Option<Vec<u16>>,
    class_id: ClassId,
}

#[derive(Serialize)]
struct PmDcFeatureLabelPayloadRef<'a> {
    save_version_major: u8,
    header: &'a PmDcLinkedHeader,
    index: u32,
    participants: &'a PmDcReferenceList,
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    name_units: Option<&'a [u16]>,
    class_id: &'a ClassId,
}

impl Serialize for PmDcFeatureLabelPayload {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        PmDcFeatureLabelPayloadRef {
            save_version_major: self.save_version_major,
            header: &self.header,
            index: self.index,
            participants: &self.participants,
            name: self.name.as_str(),
            name_units: self.name_units.as_deref(),
            class_id: &self.class_id,
        }
        .serialize(serializer)
    }
}

#[derive(Serialize, Deserialize)]
struct PmDcFeatureLabelPayloadWire {
    save_version_major: u8,
    header: PmDcLinkedHeader,
    index: u32,
    participants: PmDcReferenceList,
    name: String,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_name_units"
    )]
    name_units: Option<Vec<u16>>,
    class_id: String,
}

cadmpeg_core::named_optional_field!(deserialize_name_units, Vec<u16>, "name_units");

impl TryFrom<PmDcFeatureLabelPayloadWire> for PmDcFeatureLabelPayload {
    type Error = String;
    fn try_from(wire: PmDcFeatureLabelPayloadWire) -> Result<Self, Self::Error> {
        // Exact code units accompany a name only when they are not valid
        // UTF-16 and the name is their replacement decoding.
        if let Some(units) = &wire.name_units {
            if String::from_utf16(units).is_ok() || String::from_utf16_lossy(units) != wire.name {
                return Err(
                    "Inventor feature label code units are valid UTF-16 or differ from its name"
                        .into(),
                );
            }
        }
        Ok(Self {
            save_version_major: wire.save_version_major,
            header: wire.header,
            index: wire.index,
            participants: wire.participants,
            name: wire.name,
            name_units: wire.name_units,
            class_id: ClassId::try_from(wire.class_id)?,
        })
    }
}

impl From<PmDcFeatureLabelPayload> for PmDcFeatureLabelPayloadWire {
    fn from(value: PmDcFeatureLabelPayload) -> Self {
        Self {
            save_version_major: value.save_version_major,
            header: value.header,
            index: value.index,
            participants: value.participants,
            name: value.name.as_str().to_owned(),
            name_units: value.name_units,
            class_id: value.class_id.into(),
        }
    }
}

impl PmDcFeatureLabelPayload {
    pub(crate) fn name(&self) -> Option<&str> {
        (!self.name.trim().is_empty()).then_some(self.name.as_str())
    }

    pub(crate) fn class_id(&self) -> ClassId {
        self.class_id
    }

    /// Whether the neutral name replaces unpaired surrogates of the stored name.
    pub(crate) fn name_replaced(&self) -> bool {
        self.name_units.is_some()
    }
}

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
) -> Result<FeatureInventory, CodecError> {
    let mut inventory = FeatureInventory {
        edge_inputs: edge_selection::inventory(ctx, document)?,
        record_types: HashMap::new(),
        features: Vec::new(),
        pattern_features: Vec::new(),
        pattern_operands: pattern::Operands::default(),
        terminators: Vec::new(),
        properties: Vec::new(),
        dimensions: Vec::new(),
        labels: Vec::new(),
        entity_style_links: Vec::new(),
        kernel_entity_links: Vec::new(),
        work_planes: Vec::new(),
        issues: Vec::new(),
        ..Default::default()
    };
    for segment in &document.segments {
        if !matches!(segment.kind, SegmentKind::PmDc | SegmentKind::PmBRep) {
            continue;
        }
        let Some(version) = segment.registry.map(|join| join.version_major) else {
            continue;
        };
        // The record framing removes the class-offset words of `PmDc` and
        // `PmBRep` records of the versions that store them. The records of
        // the other segment kinds of those versions keep their stored bytes
        // and are not read.
        if !crate::pmdc::record_version_supported(version)
            || (segment.kind != SegmentKind::PmDc
                && segment.kind != SegmentKind::PmBRep
                && crate::pmdc::class_offsets::stores_class_offsets(version))
        {
            continue;
        }
        let SegmentBulkState::Framed(bulk) = &segment.bulk else {
            continue;
        };
        let RecordFrameState::Framed(table) = &bulk.records else {
            continue;
        };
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
        for record in &table.records {
            record_types
                .entry(record.ordinal)
                .and_modify(|previous| *previous = None)
                .or_insert_with(|| Some(type_id_string(record.type_id)));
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
                            record.type_id,
                            segment.pair.token.key(),
                            record.ordinal,
                            "admit Inventor sheet-metal style",
                        )
                    }),
                sheet_metal::flange::TYPE | sheet_metal::flange::CONTOUR_TYPE => {
                    sheet_metal::flange::parse(ctx, record.payload, version).and_then(|flange| {
                        push_record(
                            ctx,
                            &mut inventory.sheet_metal_flanges,
                            flange,
                            record.type_id,
                            segment.pair.token.key(),
                            record.ordinal,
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
                            record.type_id,
                            segment.pair.token.key(),
                            record.ordinal,
                            "admit Inventor feature dimension",
                        )
                    })
                }
                FEATURE_TYPE => parse_feature(record.payload, version).and_then(|feature| {
                    push_record(
                        ctx,
                        &mut inventory.features,
                        feature,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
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
                            record.type_id,
                            segment.pair.token.key(),
                            record.ordinal,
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
                            record.type_id,
                            segment.pair.token.key(),
                            record.ordinal,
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
                            record.type_id,
                            segment.pair.token.key(),
                            record.ordinal,
                            "admit Inventor thread definition",
                        ),
                        Err(error) if matches!(error, CodecError::ResourceLimit(_)) => Err(error),
                        Err(_) => {
                            // A payload that does not consume exactly is a
                            // layout the grammar does not state, not a
                            // malformed record; it stays native.
                            ctx.charge_entities(1, "admit Inventor thread definition")?;
                            inventory.thread_definition_layout_native += 1;
                            Ok(())
                        }
                    }
                }
                FEATURE_LABEL_TYPE => parse_label(ctx, record.payload, version).and_then(|label| {
                    push_record(
                        ctx,
                        &mut inventory.labels,
                        label,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc feature label record",
                    )
                }),
                ENTITY_STYLE_LINK_TYPE => parse_entity_style_link(record.payload, version)
                    .and_then(|link| {
                        push_record(
                            ctx,
                            &mut inventory.entity_style_links,
                            link,
                            record.type_id,
                            segment.pair.token.key(),
                            record.ordinal,
                            "admit Inventor PmDc entity style link record",
                        )
                    }),
                KERNEL_ENTITY_LINK_TYPE => parse_kernel_entity_link(record.payload, version)
                    .and_then(|link| {
                        push_record(
                            ctx,
                            &mut inventory.kernel_entity_links,
                            link,
                            record.type_id,
                            segment.pair.token.key(),
                            record.ordinal,
                            "admit Inventor PmDc kernel entity link record",
                        )
                    }),
                WORK_PLANE_TYPE => parse_work_plane(record.payload, version).and_then(|plane| {
                    push_record(
                        ctx,
                        &mut inventory.work_planes,
                        plane,
                        record.type_id,
                        segment.pair.token.key(),
                        record.ordinal,
                        "admit Inventor PmDc work plane record",
                    )
                }),
                ORIGIN_FOLDER_TYPE => push_identity(
                    ctx,
                    &mut inventory.origin_folders,
                    record.type_id,
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor PmDc origin folder record",
                ),
                USER_COORDINATE_SYSTEM_TYPE => push_identity(
                    ctx,
                    &mut inventory.user_coordinate_systems,
                    record.type_id,
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor PmDc user coordinate system record",
                ),
                SURFACE_TYPE => parse_surface(record.payload, version).and_then(|surface| {
                    surface.map_or(Ok(()), |surface| {
                        push_record(
                            ctx,
                            &mut inventory.properties,
                            surface,
                            record.type_id,
                            segment.pair.token.key(),
                            record.ordinal,
                            "admit Inventor PmDc surface record",
                        )
                    })
                }),
                type_id => feature_property_parser(type_id)
                    .or_else(|| derived::parser(type_id, record.payload, version))
                    .map_or_else(
                        || Ok(()),
                        |parser| {
                            parser(ctx, record.payload, version).and_then(|property| {
                                push_record(
                                    ctx,
                                    &mut inventory.properties,
                                    property,
                                    record.type_id,
                                    segment.pair.token.key(),
                                    record.ordinal,
                                    "admit Inventor PmDc feature property record",
                                )
                            })
                        },
                    ),
            };
            if let Err(error) = parsed {
                if matches!(error, CodecError::ResourceLimit(_)) {
                    return Err(error);
                }
                ctx.charge_entities(1, "admit Inventor PmDc feature issue")?;
                inventory.issues.push(RecordIssue {
                    family: RecordIssueFamily::Feature {
                        type_id: crate::record_identity::RecordTypeId::from_bytes(record.type_id),
                    },
                    segment_token: segment.pair.token.key().clone(),
                    record_ordinal: record.ordinal,
                    detail: crate::issue_detail(error)?,
                });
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
                    if matches!(error, CodecError::ResourceLimit(_)) {
                        return Err(error);
                    }
                    ctx.charge_entities(1, "admit Inventor PmDc feature issue")?;
                    inventory.issues.push(RecordIssue {
                        family: RecordIssueFamily::Feature {
                            type_id: crate::record_identity::RecordTypeId::from_bytes(
                                record.type_id,
                            ),
                        },
                        segment_token: segment.pair.token.key().clone(),
                        record_ordinal: record.ordinal,
                        detail: crate::issue_detail(error)?,
                    });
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
            if record.type_id == pattern::COUNT_BINDING_TYPE {
                if let Err(error) = inventory.pattern_operands.read_count_binding(
                    ctx,
                    segment.pair.token.as_str(),
                    record.payload,
                    version,
                ) {
                    if matches!(error, CodecError::ResourceLimit(_)) {
                        return Err(error);
                    }
                    ctx.charge_entities(1, "admit Inventor PmDc feature issue")?;
                    inventory.issues.push(RecordIssue {
                        family: RecordIssueFamily::Feature {
                            type_id: crate::record_identity::RecordTypeId::from_bytes(
                                record.type_id,
                            ),
                        },
                        segment_token: segment.pair.token.key().clone(),
                        record_ordinal: record.ordinal,
                        detail: crate::issue_detail(error)?,
                    });
                }
                continue;
            }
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
                if matches!(error, CodecError::ResourceLimit(_)) {
                    return Err(error);
                }
                ctx.charge_entities(1, "admit Inventor PmDc feature issue")?;
                inventory.issues.push(RecordIssue {
                    family: RecordIssueFamily::Feature {
                        type_id: crate::record_identity::RecordTypeId::from_bytes(record.type_id),
                    },
                    segment_token: segment.pair.token.key().clone(),
                    record_ordinal: record.ordinal,
                    detail: crate::issue_detail(error)?,
                });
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
                ctx.charge_entities(1, "admit Inventor PmDc feature issue")?;
                inventory.issues.push(RecordIssue {
                    family: RecordIssueFamily::Feature {
                        type_id: pattern.identity.type_id.clone(),
                    },
                    segment_token: pattern.identity.segment_token.clone(),
                    record_ordinal: pattern.identity.record_ordinal,
                    detail: crate::issue_detail(error)?,
                });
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
    sheet_metal::contour::read_attachments(ctx, document, &mut inventory)?;
    sheet_metal::plate_inputs::read(ctx, document, &mut inventory)?;
    Ok(inventory)
}

fn pattern_slots(
    cursor: &mut Cursor<'_>,
    count: usize,
    slots: &mut Vec<crate::pmdc::PmDcReference>,
) -> Result<(), CodecError> {
    for _ in 0..count {
        slots.push(cursor.reference("pattern-feature property slot")?);
    }
    Ok(())
}

fn pattern_values(
    cursor: &mut Cursor<'_>,
    count: usize,
    values: &mut Vec<u32>,
) -> Result<(), CodecError> {
    for _ in 0..count {
        values.push(cursor.u32("pattern-feature extension value")?);
    }
    Ok(())
}

fn parse_pattern_feature(
    source: View<'_>,
    version: u8,
    family: PmDcPatternFamily,
) -> Result<PmDcPatternFeaturePayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = state_content_header(&mut cursor, version)?;
    let state = cursor.u32("pattern-feature state")?.cast_signed();
    let outline_value = cursor.u32("pattern-feature outline value")?;
    let properties = reference_list(&mut cursor, 2, "pattern-feature properties")?;
    let value = cursor.u32("pattern-feature value")?;
    let participants = reference_list(&mut cursor, 2, "pattern-feature participants")?;
    let mut property_slots = Vec::new();
    for _ in 0..6 {
        property_slots.push(cursor.reference("pattern-feature property slot")?);
    }
    let control = cursor.u8("pattern-feature control")?;
    let mut extension_values = Vec::new();
    // Read the version-specific suffix in stored order, keeping its reference
    // words with the slots and its u32 values as extension values.
    match family {
        PmDcPatternFamily::Rectangular if version >= 29 => {
            pattern_slots(&mut cursor, 12, &mut property_slots)?;
            pattern_values(&mut cursor, 8, &mut extension_values)?;
            pattern_slots(&mut cursor, 14, &mut property_slots)?;
            if version >= 30 {
                pattern_values(&mut cursor, 6, &mut extension_values)?;
            }
        }
        PmDcPatternFamily::Rectangular => {
            let remaining = if version > 20 { 26 } else { 20 };
            pattern_slots(&mut cursor, remaining, &mut property_slots)?;
        }
        PmDcPatternFamily::Circular => {
            let slots = cursor.remaining() / 4;
            pattern_slots(&mut cursor, slots, &mut property_slots)?;
        }
        PmDcPatternFamily::Mirror => {
            pattern_slots(&mut cursor, 5, &mut property_slots)?;
            if version > 20 {
                pattern_values(&mut cursor, 6, &mut extension_values)?;
            }
            if version >= 29 {
                pattern_slots(&mut cursor, 1, &mut property_slots)?;
                pattern_values(&mut cursor, 8, &mut extension_values)?;
                pattern_slots(&mut cursor, 1, &mut property_slots)?;
            } else {
                pattern_slots(&mut cursor, 2, &mut property_slots)?;
            }
        }
    }
    cursor.finish("pattern feature")?;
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
}

pub(crate) fn parse_feature(
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = state_content_header(&mut cursor, version)?;
    let state = cursor.u32("feature state")?.cast_signed();
    let outline_value = cursor.u32("feature outline value")?;
    let properties = reference_list(&mut cursor, 2, "feature property list")?;
    let value = cursor.u32("feature value")?;
    cursor.finish("feature")?;
    Ok(PmDcFeaturePayload {
        save_version_major: version,
        header,
        state,
        outline_value,
        properties,
        value,
    })
}

fn parse_terminator(
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeatureTerminatorPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = state_content_header(&mut cursor, version)?;
    let state = cursor.u32("feature terminator state")?.cast_signed();
    cursor.finish("feature terminator")?;
    Ok(PmDcFeatureTerminatorPayload {
        save_version_major: version,
        header,
        state,
    })
}

type PropertyParser =
    for<'a> fn(&DecodeContext<'a>, View<'a>, u8) -> Result<PmDcFeaturePropertyPayload, CodecError>;

fn feature_property_parser(type_id: [u8; 16]) -> Option<PropertyParser> {
    match type_id {
        loft_sweep::SECTION_LIST_TYPE => Some(loft_sweep::parse_sections),
        loft_sweep::SECTION_TYPE => Some(loft_sweep::parse_section),
        loft_sweep::POINT_MAP_TYPE => Some(loft_sweep::parse_point_map),
        loft_sweep::MAPPED_POINT_TYPE => Some(loft_sweep::parse_mapped_point),
        loft_sweep::LOFT_MODE_TYPE
        | loft_sweep::SECTION_CONDITION_TYPE
        | loft_sweep::SWEEP_MODE_TYPE
        | loft_sweep::SWEEP_ORIENTATION_TYPE
        | loft_sweep::SWEEP_SCALING_TYPE => Some(parse_auxiliary_enum),
        PART_OPERATION_TYPE => Some(parse_part_operation),
        EXTENT_TYPE => Some(parse_extent),
        HOLE_TYPE => Some(parse_hole),
        [0x50, 0xa8, 0x7a, 0xca, 0xd2, 0x11, 0x52, 0x2d, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09] => {
            Some(fillet::variable::parse_sets)
        }
        [0xb2, 0xe9, 0x99, 0xb7, 0xd2, 0x11, 0x52, 0x2d, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09] => {
            Some(fillet::variable::parse_set)
        }
        [0x12, 0x31, 0x6e, 0xba, 0xd2, 0x11, 0xde, 0x2c, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09] => {
            Some(fillet::variable::parse_stations)
        }
        [0x2c, 0x9a, 0xb9, 0x91, 0xd2, 0x11, 0xde, 0x2c, 0x00, 0x08, 0x3e, 0xab, 0x1b, 0x14, 0xdc, 0x09] => {
            Some(fillet::variable::parse_station)
        }
        FILLET_TYPE => Some(parse_fillet),
        CHAMFER_TYPE => Some(parse_chamfer),
        FILLET_EDGE_SELECTION_TYPE => Some(parse_fillet_edge_selection),
        AUXILIARY_ENUM_TYPE => Some(parse_auxiliary_enum),
        PLATE_SIDE_TYPE => Some(parse_plate_side),
        BOOLEAN_TYPE => Some(parse_boolean),
        coil::EXTENT_TYPE => Some(coil::parse_extent),
        BOUNDARY_PATCH_TYPE => Some(parse_boundary_patch),
        SELECTION_LIST_TYPE => Some(parse_selection_list),
        hole::CENTERS_TYPE => Some(parse_hole_centers),
        FEATURE_DIMENSIONS_TYPE => Some(parse_feature_dimensions),
        OBJECT_COLLECTION_TYPE => Some(parse_object_collection),
        BODY_SET_TYPE => Some(parse_body_set),
        FILLET_EDGE_SETS_TYPE => Some(parse_fillet_edge_sets),
        [0xe4, 0x69, 0xa1, 0xb3, 0xd1, 0x11, 0x38, 0x29, 0x60, 0x00, 0x8c, 0xb8, 0x01, 0xf3, 0x1b, 0xb0] => {
            Some(parse_shell_direction)
        }
        RDX_VARIABLE_TYPE => Some(parse_rdx_variable),
        SURFACE_BODY_TYPE => Some(parse_surface_body),
        PROFILE_SELECTION_TYPE | PLATE_PROFILE_SELECTION_TYPE => Some(parse_profile_selection),
        PLACEMENT_TYPE => Some(parse_placement),
        FILLET_EDGE_SET_TYPE => Some(parse_fillet_edge_set),
        EDGE_COLLECTION_TYPE => Some(parse_edge_collection),
        FACE_COLLECTION_TYPE => Some(parse_face_collection),
        EDGE_ITEM_TYPE => Some(parse_edge_item),
        FACE_ITEM_TYPE => Some(parse_face_item),
        TERMINATION_FLAG_TYPE => Some(parse_termination_flag),
        WORK_AXIS_TYPE => Some(parse_work_axis),
        WORK_POINT_TYPE => Some(parse_work_point),
        CIRCULAR_PATTERN_MODE_TYPE => Some(parse_circular_pattern_mode),
        revolve::CONTROL_TYPE => Some(parse_auxiliary_enum),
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

fn parse_shell_direction(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    parse_enumeration(source, version, PmDcFeatureEnumFamily::ShellDirection)
}

fn parse_enumeration(
    source: View<'_>,
    version: u8,
    family: PmDcFeatureEnumFamily,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let type_value = cursor.i16("feature enumeration type value")?;
    let value = cursor.u16("feature enumeration value")?;
    cursor.finish("feature enumeration")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::Enumeration {
            family,
            type_value,
            value,
        },
    ))
}

macro_rules! enum_parser {
    ($name:ident, $family:ident) => {
        fn $name(
            _: &DecodeContext<'_>,
            source: View<'_>,
            version: u8,
        ) -> Result<PmDcFeaturePropertyPayload, CodecError> {
            parse_enumeration(source, version, PmDcFeatureEnumFamily::$family)
        }
    };
}

enum_parser!(parse_part_operation, PartOperation);
enum_parser!(parse_extent, Extent);
enum_parser!(parse_hole, Hole);
enum_parser!(parse_fillet, Fillet);
enum_parser!(parse_auxiliary_enum, Auxiliary);
enum_parser!(parse_plate_side, PlateSide);

/// A circular pattern's mode enumeration: an enumeration followed by up to
/// three u32 values that the releases add.
fn parse_circular_pattern_mode(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let type_value = cursor.i16("circular-pattern mode type value")?;
    let value = cursor.u16("circular-pattern mode value")?;
    let mut values = Vec::new();
    for _ in 0..cursor.remaining() / 4 {
        values.push(cursor.u32("circular-pattern mode extension value")?);
    }
    cursor.finish("circular-pattern mode")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::CircularPatternMode {
            type_value,
            value,
            values,
        },
    ))
}

fn parse_chamfer(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let type_value = cursor.i16("chamfer enumeration type value")?;
    let value = cursor.u16("chamfer enumeration value")?;
    let terminal = cursor.u32("chamfer enumeration terminal")?;
    if terminal != 0 {
        return Err(CodecError::malformed(format_args!(
            "Inventor PmDc chamfer enumeration terminal value is {terminal}"
        )));
    }
    cursor.finish("chamfer enumeration")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::Chamfer,
            type_value,
            value,
        },
    ))
}

fn parse_fillet_edge_selection(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let type_value = cursor.u32("fillet edge-selection type value")?;
    let value = cursor.u32("fillet edge-selection value")?;
    cursor.finish("fillet edge-selection enumeration")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::WideEnumeration { type_value, value },
    ))
}

fn parse_boolean(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    // Segment major versions with class-offset words store no name and no
    // name value.
    let (name, name_value) = if crate::pmdc::class_offsets::stores_class_offsets(version) {
        (String::new(), 0)
    } else {
        (
            cursor.utf16(ctx, "feature Boolean name")?,
            cursor.u32("feature Boolean name value")?,
        )
    };
    let raw = cursor.u8("feature Boolean raw value")?;
    if raw > 1 {
        return Err(CodecError::malformed(format_args!(
            "Inventor PmDc feature Boolean value is {raw}"
        )));
    }
    cursor.finish("feature Boolean")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::Boolean {
            name,
            name_value,
            value: raw != 0,
        },
    ))
}

fn parse_references(
    source: View<'_>,
    version: u8,
    family: PmDcFeatureReferenceFamily,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let items = reference_list(&mut cursor, 2, "feature-property references")?;
    cursor.finish("feature-property references")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::References { family, items },
    ))
}

macro_rules! reference_parser {
    ($name:ident, $family:ident) => {
        fn $name(
            _: &DecodeContext<'_>,
            source: View<'_>,
            version: u8,
        ) -> Result<PmDcFeaturePropertyPayload, CodecError> {
            parse_references(source, version, PmDcFeatureReferenceFamily::$family)
        }
    };
}

reference_parser!(parse_boundary_patch, BoundaryPatch);
reference_parser!(parse_selection_list, SelectionList);
reference_parser!(parse_hole_centers, HoleCenters);
reference_parser!(parse_feature_dimensions, FeatureDimensions);
reference_parser!(parse_object_collection, ObjectCollection);
reference_parser!(parse_fillet_edge_sets, FilletEdgeSets);
reference_parser!(parse_edge_collection, EdgeCollection);
reference_parser!(parse_face_collection, FaceCollection);

fn parse_body_set(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let value = cursor.u32("body-set value")?;
    let items = reference_list(&mut cursor, 2, "body-set members")?;
    cursor.finish("body set")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::BodySet { value, items },
    ))
}

fn parse_rdx_variable(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let name = cursor.utf16(ctx, "feature RDx variable name")?;
    // Segment major versions with class-offset words store no name value.
    let name_value = if crate::pmdc::class_offsets::stores_class_offsets(version) {
        0
    } else {
        cursor.u32("feature RDx variable name value")?
    };
    let nominal_value = cursor.u32("feature RDx variable nominal value")?;
    let model_value = cursor.u32("feature RDx variable model value")?;
    cursor.finish("feature RDx variable")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::RdxVariable {
            name,
            name_value,
            nominal_value,
            model_value,
        },
    ))
}

fn parse_surface_body(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let body = cursor.reference("feature surface body reference")?;
    cursor.finish("feature surface body")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::SurfaceBody { body },
    ))
}

fn parse_profile_selection(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_link = cursor.reference("profile selection entity link")?;
    let value = cursor.u8("profile selection value")?;
    cursor.finish("profile selection")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::ProfileSelection { entity_link, value },
    ))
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

fn f64_triple(
    cursor: &mut Cursor<'_>,
    field: &'static str,
) -> Result<[cadmpeg_ir::scalar::FiniteReal; 3], CodecError> {
    Ok([cursor.f64(field)?, cursor.f64(field)?, cursor.f64(field)?])
}

pub(crate) fn parse_work_plane(
    source: View<'_>,
    version: u8,
) -> Result<PmDcWorkPlanePayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("work plane entity flags")?;
    let mut values = vec![
        cursor.u32("work plane value")?,
        cursor.u32("work plane value")?,
    ];
    if version > 21 {
        values.push(cursor.u32("work plane value")?);
    }
    let marker = cursor.peek_u32("work plane frame marker")? == WORK_PLANE_FRAME_MARKER;
    if marker {
        cursor.u32("work plane frame marker")?;
    }
    values.push(cursor.u32("work plane value")?);
    let origin = f64_triple(&mut cursor, "work plane origin")?;
    let u_axis = f64_triple(&mut cursor, "work plane u axis")?;
    let v_axis = f64_triple(&mut cursor, "work plane v axis")?;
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
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let entity_flags = cursor.u32("work axis entity flags")?;
    let mut values = vec![
        cursor.u32("work axis value")?,
        cursor.u32("work axis value")?,
    ];
    if version > 21 {
        values.push(cursor.u32("work axis value")?);
    }
    let references = reference_list(&mut cursor, 2, "work axis references")?;
    let marker = cursor.peek_u32("work axis frame marker")? == WORK_PLANE_FRAME_MARKER;
    if marker {
        cursor.u32("work axis frame marker")?;
    }
    let origin = f64_triple(&mut cursor, "work axis origin")?;
    let span = f64_triple(&mut cursor, "work axis span")?;
    let state = cursor.u8("work axis state")?;
    cursor.finish("work axis")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::WorkAxis {
            entity_flags,
            values,
            references,
            marker,
            origin,
            span,
            state,
        },
    ))
}

pub(crate) fn parse_work_point(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let extension_len = if version > 21 { 4 } else { 0 };
    if cursor.remaining() < work_point::LEN + extension_len {
        return Err(CodecError::malformed(format_args!(
            "Inventor PmDc work point body has {} bytes before its reference lists",
            cursor.remaining()
        )));
    }
    let entity_flags = cursor.u32("work point entity flags")?;
    let mut values = vec![
        cursor.u32("work point value")?,
        cursor.u32("work point value")?,
    ];
    if version > 21 {
        values.push(cursor.u32("work point value")?);
    }
    let origin = f64_triple(&mut cursor, "work point origin")?;
    let references = [
        reference_list(&mut cursor, 2, "work point references")?,
        reference_list(&mut cursor, 2, "work point references")?,
    ];
    cursor.finish("work point")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::WorkPoint {
            entity_flags,
            values,
            origin,
            references,
        },
    ))
}

fn parse_termination_flag(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let value = cursor.u8("termination flag value")?;
    cursor.finish("termination flag")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::TerminationFlag { value },
    ))
}

/// Parse a surface record. Only the plane form is typed; other forms are not
/// admitted.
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
    let origin = f64_triple(&mut cursor, "surface plane origin")?;
    let u_axis = f64_triple(&mut cursor, "surface plane u axis")?;
    let v_axis = f64_triple(&mut cursor, "surface plane v axis")?;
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

/// The segment major version whose entity-style links store their value and
/// associative identifier as u16 values.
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

fn parse_placement(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let transform = cursor.reference("feature placement transform reference")?;
    let point = cursor.reference("feature placement point reference")?;
    let value = cursor.reference("feature placement value reference")?;
    cursor.finish("feature placement")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::Placement {
            transform,
            point,
            value,
        },
    ))
}

/// The segment major version whose fillet edge sets store no continuity
/// reference and whose fillets store no fillet-form property.
pub(crate) const FILLET_EDGE_SET_NO_CONTINUITY_MAJOR: u8 = 10;

fn parse_fillet_edge_set(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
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
    cursor.finish("fillet edge set")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::FilletEdgeSet {
            edges,
            radius,
            selection,
            continuity,
            option,
        },
    ))
}

fn parse_edge_item(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let index_references = u32_list(&mut cursor, 2, "edge-item index references")?;
    let index_reference_value = if index_references.values().is_empty() {
        -1
    } else {
        cursor.i32("edge-item index reference value")?
    };
    let value = cursor.u32("edge-item value")?;
    cursor.finish("edge item")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::EdgeItem {
            index_references,
            index_reference_value,
            value,
        },
    ))
}

fn parse_face_item(
    _: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeaturePropertyPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = content_header(&mut cursor, version)?;
    let index_references = u32_list(&mut cursor, 2, "face-item index references")?;
    if !index_references.values().is_empty() && cursor.i32("face-item terminal value")? != -1 {
        return Err(CodecError::malformed(
            "Inventor PmDc face item has an invalid terminal value",
        ));
    }
    cursor.finish("face item")?;
    Ok(property(
        version,
        header,
        PmDcFeaturePropertyKind::FaceItem { index_references },
    ))
}

fn linked_header(cursor: &mut Cursor<'_>, version: u8) -> Result<PmDcLinkedHeader, CodecError> {
    Ok(PmDcLinkedHeader {
        header_value: cursor.u32("linked header value")?,
        header_id: cursor.u16("linked header id")?,
        values: [
            cursor.u32("linked header value 0")?,
            cursor.u32("linked header value 1")?,
        ],
        flags_extension: crate::pmdc::flags_extension(cursor, version)?,
        owner: cursor.reference("linked header owner reference")?,
        parent: cursor.reference("linked header parent reference")?,
        next: cursor.reference("linked header next reference")?,
    })
}

pub(crate) fn parse_label(
    ctx: &DecodeContext<'_>,
    source: View<'_>,
    version: u8,
) -> Result<PmDcFeatureLabelPayload, CodecError> {
    let mut cursor = Cursor::new(source);
    let header = linked_header(&mut cursor, version)?;
    let index = cursor.u32("feature label index")?;
    let participants = reference_list(&mut cursor, 2, "feature-label participants")?;
    let (name, name_units) = cursor.utf16_units(ctx, "feature label")?;
    let class_id_bytes = cursor.take_array("feature-label class id")?;
    let class_id = type_id_string(class_id_bytes);
    cursor.finish("feature label")?;
    PmDcFeatureLabelPayload::try_from(PmDcFeatureLabelPayloadWire {
        save_version_major: version,
        header,
        index,
        participants,
        name,
        name_units,
        class_id,
    })
    .map_err(CodecError::malformed)
}

const BASE_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x2d, 0x11, 0xa9, 0x0c, 0xd0, 0x11, 0x8b, 0x83, 0x00, 0x08, 0x19, 0xb0, 0x05, 0x24, 0xdc, 0x09,
]));
const EXTRUSION_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x31, 0x11, 0xa9, 0x0c, 0xd0, 0x11, 0x8b, 0x83, 0x00, 0x08, 0x19, 0xb0, 0x05, 0x24, 0xdc, 0x09,
]));
/// Feature-label class of a surface extrusion.
const SURFACE_EXTRUSION_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xf0, 0xa4, 0x97, 0xe5, 0xd4, 0x11, 0xd8, 0x84, 0x10, 0x00, 0xfa, 0xa5, 0xbb, 0xa6, 0x47, 0xb5,
]));
/// Feature-label class of a rectangular pattern.
const RECTANGULAR_PATTERN_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xda, 0xc2, 0x7a, 0x76, 0xd2, 0x11, 0x0d, 0x2e, 0x60, 0x00, 0x2a, 0xab, 0x01, 0xf3, 0x1b, 0xb0,
]));
const FILLET_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xdc, 0x15, 0xf7, 0xf1, 0xd1, 0x11, 0x42, 0x05, 0x00, 0x08, 0x30, 0xb0, 0x05, 0x24, 0xdc, 0x09,
]));
/// Sheet-metal corner round: the constant-radius fillet record layout.
pub(crate) const CORNER_ROUND_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xb5, 0x4d, 0xd6, 0xf6, 0xd3, 0x11, 0xc4, 0x96, 0x60, 0x00, 0xf2, 0xb2, 0x1d, 0x6e, 0xef, 0xb0,
]));
const REVOLVE_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x5f, 0x01, 0x54, 0x00, 0xd2, 0x11, 0x25, 0x1c, 0x60, 0x00, 0x67, 0xb7, 0x9b, 0x49, 0xeb, 0xb0,
]));
/// Sheet-metal plate: the solid of one sheet-metal face.
const PLATE_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0xc6, 0x5f, 0x58, 0x55, 0xd3, 0x11, 0x73, 0x0c, 0x60, 0x00, 0x3a, 0xa9, 0x9d, 0xcc, 0xef, 0xb0,
]));
const CHAMFER_CLASS_ID: ClassId = ClassId(NativeBytes::new([
    0x3f, 0x71, 0x00, 0xf9, 0xd2, 0x11, 0x8b, 0x6f, 0x60, 0x00, 0xf0, 0xa8, 0x9d, 0xcc, 0xef, 0xb0,
]));
/// Sheet-metal corner chamfer: the chamfer record layout.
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

/// Native family names of feature-label classes outside the neutral families.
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
}

impl FeatureFamily {
    /// The feature-label classes whose records use this family's layout.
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
        ]
        .into_iter()
        .find(|family| family.class_ids().contains(&class_id))
    }
}

#[derive(Default)]
pub(crate) struct ProjectionIndex<'a> {
    result_model: Option<&'a CadIr>,
    /// Models of history states, which a loft result check reads when the
    /// final model no longer holds the faces of the loft.
    result_states: Option<&'a dyn history_views::ResultStates>,
    thread_definitions: &'a [thread::Definition],
    edge_names: HashMap<(String, u32), Option<operation::operands::GeneratedEdge>>,
    dimensions: HashMap<(&'a str, u32), Option<&'a revolve::Dimension>>,
    sketch_entities: HashMap<(&'a str, u32), Option<&'a crate::sketch::PmDcSketchEntity>>,
    properties: HashMap<(&'a str, u32), Option<&'a PmDcFeatureProperty>>,
    parameters: HashMap<(&'a str, u32), Option<&'a crate::design::PmDcParameter>>,
    /// The values of the parameters that one read states, by record id.
    parameter_values: HashMap<&'a str, ParameterValue>,
    sketches: HashMap<(&'a str, u32), Option<&'a crate::sketch::PmDcSketch>>,
    sketch_ids: HashMap<&'a str, cadmpeg_ir::design::ids::SketchId>,
    sketches_by_id: HashMap<&'a str, &'a ReadSketch>,
    /// Open sketches keyed by the native sketch record id.
    open_sketches: HashMap<&'a str, &'a ReadSketch>,
    neutral_entities: HashMap<&'a str, &'a ReadEntity>,
    /// Sketches with a record that has no neutral entity.
    incomplete_sketches: HashSet<(&'a str, u32)>,
    directions: HashMap<(&'a str, u32), Option<&'a crate::sketch::PmDcDirection>>,
    transforms: HashMap<(&'a str, u32), Option<&'a crate::sketch::PmDcTransform>>,
    entity_style_links: HashSet<(&'a str, u32)>,
    work_planes: HashMap<(&'a str, u32), Option<&'a PmDcWorkPlane>>,
    /// Surface-body wrappers that a new-body solid extrusion stores as its
    /// result.
    solid_wrappers: HashMap<(&'a str, u32), u64>,
    /// History position of each feature record.
    positions: HashMap<(&'a str, u32), u64>,
    profiles: profile::ProfileIndex<'a>,
    /// Profile sketch ordinal of each sheet-metal plate, from the face label
    /// whose participants are that sketch and that plate.
    plate_sketches: HashMap<(&'a str, u32), u32>,
    /// Operation records, before the body map resolves their operands.
    operations: std::cell::RefCell<BTreeMap<String, operation::Operation>>,
    /// The selections of refused lofts and sweeps that the profile joins
    /// resolved, by the id of the selection record that states each.
    selection_reads: std::cell::RefCell<BTreeMap<String, loft_sweep::ResolvedSelection>>,
}

/// The sketch reads that features consume.
#[derive(Default)]
pub(crate) struct ProjectedSketches<'a> {
    pub(crate) sketches: &'a [ReadSketch],
    pub(crate) entities: &'a [ReadEntity],
    /// Sketches whose member list is not a closed neutral graph, and the
    /// curves that did project on them.
    pub(crate) open_sketches: &'a [ReadSketch],
    pub(crate) open_entities: &'a [ReadEntity],
    /// The decoded profile bodies that extrusion profiles resolve through.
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
    let total = inventory.features.len() + inventory.pattern_features.len();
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
            refused_surface_lofts: std::collections::HashSet::new(),
            split_losses: Vec::new(),
            thicken_losses: Vec::new(),
            bend_part_losses: Vec::new(),
            plate_losses: (!inventory.sheet_metal_flanges.is_empty())
                .then(|| {
                    crate::loss::InventorLossCode::FeatureSheetMetalNativeUnexplained.note(format!(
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
            nodes: Vec::new(),
            operations: BTreeMap::new(),
            selection_reads: BTreeMap::new(),
        });
    }

    let unique_properties = unique_index(inventory.properties.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let unique_parameters = unique_index(design.parameters.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let unique_sketches = unique_index(sketch.sketches.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let unique_directions = unique_index(sketch.directions.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let unique_work_planes = unique_index(inventory.work_planes.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let unique_transforms = unique_index(sketch.transforms.iter().map(|record| {
        (
            (
                record.identity.segment_token.as_str(),
                record.identity.record_ordinal,
            ),
            record,
        )
    }));
    let profile_entities = {
        let mut all = Vec::with_capacity(sketch_entities.len() + open_entities.len());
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
        dimensions: unique_index(inventory.dimensions.iter().map(|record| {
            (
                (
                    record.identity.segment_token.as_str(),
                    record.identity.record_ordinal,
                ),
                record,
            )
        })),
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
    };
    // The label owner is a one-based reference. Keying on the optional record
    // ordinal keeps the null reference out of the ordinal space, so a label
    // with no owner never claims the feature at ordinal 0.
    let labels = unique_index(inventory.labels.iter().map(|label| {
        (
            (
                label.identity.segment_token.as_str(),
                label.header.owner.record_ordinal(),
            ),
            label,
        )
    }));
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
                .get(&(token, Some(ordinal)))
                .and_then(Option::as_ref)
                .copied()
        })?;
    let consumed = contours.consumed();
    index.edge_names = edge_selection::generated_names(inventory, &history, sketch, &consumed);
    let label_of = |ordinal: u32| {
        token.and_then(|token| {
            labels
                .get(&(token, Some(ordinal)))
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
    let mut refused_surface_lofts = std::collections::HashSet::new();
    let mut split_losses = Vec::new();
    let mut thicken_losses = Vec::new();
    let mut bend_part_losses = Vec::new();
    let mut plate_refusals = sheet_metal::projection::Refusals::default();
    let mut contour_refusals = sheet_metal::contour::Refusals::default();
    let mut fold_refusals = sheet_metal::fold::Refusals::default();
    let mut face_refusals = BTreeMap::<String, &'static str>::new();
    let mut neutral = 0_usize;
    for feature in &inventory.features {
        let token = feature.identity.segment_token.as_str();
        if consumed.contains_key(&(token.to_owned(), feature.identity.record_ordinal)) {
            // The projected contour flange represents its bend and corner.
            continue;
        }
        let mut label = label_of(feature.identity.record_ordinal);
        // A generated instance of a rectangular surface-extrusion pattern is
        // not a browser node. The pattern states the operation.
        if history.placement(feature.identity.record_ordinal).is_none()
            && surface_extrusion_occurrence(feature, label, inventory, &label_of, &index)
        {
            neutral += 1;
            continue;
        }
        if label.is_some_and(|label| native_kind(Some(label.class_id())) == "BendPart") {
            match bend_part::options(feature, &index)? {
                Ok(options) => {
                    feature_options.insert(history_feature_id(&feature.identity)?, options);
                }
                Err(reason) => bend_part_losses.push(bend_part::refusal_note(&reason)),
            }
        }
        let revolve_loss_count = revolve_losses.len();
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
        } else {
            match label.and_then(|label| {
                FeatureFamily::from_class_id(label.class_id()).map(|family| (label, family))
            }) {
                Some((label, family)) => {
                    match family {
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
                        FeatureFamily::Hole => project_hole(ctx, feature, label, &index),
                        FeatureFamily::Plate => project_plate(ctx, feature, &index).or_else(|| {
                            match sheet_metal::projection::project_plate(
                                ctx, feature, &index, inventory,
                            ) {
                                Ok(value) => Some(Ok(value)),
                                Err(PlateError::Codec(error)) => Some(Err(error)),
                                Err(PlateError::Refused(refusal)) => {
                                    if let Some(result) =
                                        sheet_metal::projection::project_partial_plate(
                                            ctx, feature, &index, inventory,
                                        )
                                    {
                                        plate_refusals.insert(feature.id(), refusal);
                                        return Some(result);
                                    }
                                    if is_bent_plate(feature) {
                                        plate_refusals.insert(feature.id(), refusal);
                                    } else {
                                        face_refusals
                                            .insert(feature.id(), face_refusal(feature, &index));
                                    }
                                    None
                                }
                            }
                        }),
                        FeatureFamily::Bend => None,
                        FeatureFamily::Thicken => project_thicken(ctx, feature, &index, inventory),
                        FeatureFamily::Shell => project_shell(ctx, feature, &index),
                        FeatureFamily::Sweep | FeatureFamily::Loft | FeatureFamily::SurfaceLoft => {
                            if matches!(family, FeatureFamily::SurfaceLoft)
                                && loft_sweep::projection::refuse_used_wrapper(
                                    feature,
                                    &inventory.features,
                                    &index.positions,
                                    &mut loft_losses,
                                )
                            {
                                refused_surface_lofts.insert(feature.id());
                                None
                            } else {
                                loft_sweep::projection::project(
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
                                )
                            }
                        }
                        FeatureFamily::Coil => {
                            coil::project(ctx, feature, label, &index, &mut revolve_losses)
                        }
                        FeatureFamily::Revolve => {
                            project_revolve(ctx, feature, label, &index, &mut revolve_losses)
                        }
                        FeatureFamily::Motion => motion::project(ctx, feature, label, &index),
                        FeatureFamily::Combine => combine::project(ctx, feature, &index),
                        FeatureFamily::Split => split::project(
                            ctx,
                            feature,
                            Some(label),
                            &index,
                            &history,
                            &mut split_losses,
                        ),
                        FeatureFamily::Stitch => stitch::project(ctx, feature, &index),
                    }
                    .transpose()?
                    .map(Some)
                }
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
                neutral += 1;
                let mut node = node::Node::feature(
                    &feature.identity,
                    feature.id(),
                    feature.header.flags,
                    label,
                )?;
                // A contour flange without a name takes the name of its plate.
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
            None if history.placement(feature.identity.record_ordinal).is_some() => {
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
                    thicken_losses.push(reason.note());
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
                let mut node = node::Node::feature(
                    &feature.identity,
                    feature.id(),
                    feature.header.flags,
                    label,
                )?;
                if let Some(kind) = face_draft::node_kind(label, feature) {
                    node.kind = kind;
                }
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
            }
            PmDcPatternFamily::Circular => circpat::project(
                ctx,
                pattern,
                &index,
                &history,
                &inventory.circular_suppressions,
            ),
        }
        .transpose()?;
        match value {
            Some(_) => neutral += 1,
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
            result: value,
        });
    }
    for record in &sketch.sketches {
        let Some(placement) = history.placement(record.identity.record_ordinal) else {
            continue;
        };
        if placement.kind != history::HistoryNodeKind::Sketch {
            continue;
        }
        let label = label_of(record.identity.record_ordinal);
        charge_history_feature(ctx)?;
        projected.push(HistoryItem {
            record: record.identity.record_ordinal,

            node: node::Node::new(
                &record.identity,
                record.id(),
                record.header.flags,
                label,
                node::NodeKind::Sketch,
            )?,
            label,
            result: None,
            neutral: false,
        });
    }
    for record in &spatial.records {
        let Some(placement) = history.placement(record.identity.record_ordinal) else {
            continue;
        };
        if placement.kind != history::HistoryNodeKind::Sketch {
            continue;
        }
        let label = label_of(record.identity.record_ordinal);
        charge_history_feature(ctx)?;
        projected.push(HistoryItem {
            record: record.identity.record_ordinal,

            node: node::Node::new(
                &record.identity,
                record.id(),
                record.header.flags,
                label,
                node::NodeKind::Sketch,
            )?,
            label,
            result: None,
            neutral: false,
        });
    }
    for record in &inventory.work_planes {
        if history
            .placement(record.identity.record_ordinal)
            .is_none_or(|placement| placement.kind != history::HistoryNodeKind::WorkPlane)
        {
            continue;
        }
        let label = label_of(record.identity.record_ordinal);
        charge_history_feature(ctx)?;
        projected.push(HistoryItem {
            record: record.identity.record_ordinal,

            node: node::Node::new(
                &record.identity,
                record.id(),
                record.header.flags,
                label,
                node::NodeKind::WorkPlane(work_plane::plane(record)),
            )?,
            label,
            result: None,
            neutral: false,
        });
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
        if history
            .placement(record.identity.record_ordinal)
            .is_none_or(|placement| {
                !matches!(
                    placement.kind,
                    history::HistoryNodeKind::WorkAxis | history::HistoryNodeKind::WorkPoint
                )
            })
        {
            continue;
        }
        let label = label_of(record.identity.record_ordinal);
        charge_history_feature(ctx)?;
        projected.push(HistoryItem {
            record: record.identity.record_ordinal,
            node: node::Node::new(
                &record.identity,
                record.id(),
                record.header.flags,
                label,
                kind,
            )?,
            label,
            result: None,
            neutral: false,
        });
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
        // The record body is not read, so its suppression flag is unknown.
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
    // The datum feature of each placed work-geometry record of the history
    // segment, by record ordinal.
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
    let ordinal_counts = projected.iter().map(|item| item.node.ordinal).fold(
        HashMap::<u64, usize>::new(),
        |mut counts, ordinal| {
            *counts.entry(ordinal).or_default() += 1;
            counts
        },
    );
    let duplicate_ordinals = ordinal_counts
        .into_iter()
        .filter_map(|(ordinal, count)| (count > 1).then_some(ordinal))
        .collect::<HashSet<_>>();
    projected.retain(|item| {
        let keep = !duplicate_ordinals.contains(&item.node.ordinal);
        if !keep && item.neutral {
            neutral -= 1;
        }
        keep
    });
    // Each projected contour flange also stands for its bend and corner.
    neutral += 2 * projected
        .iter()
        .filter(|item| {
            item.neutral && matches!(item.operation(&operations), Some(Operation::Contour { .. }))
        })
        .count();
    neutral += sheet_metal::projection::project_bends(
        ctx,
        &mut projected,
        &mut operations,
        &index,
        inventory,
    )?;
    loop {
        let rejected = sheet_metal::projection::reject_incomplete_pairs(
            ctx,
            &mut projected,
            &mut operations,
            inventory,
            &mut plate_refusals,
        )? + sheet_metal::projection::reject_unresolved_inputs(
            ctx,
            &mut projected,
            &mut operations,
            inventory,
            &mut plate_refusals,
        )?;
        neutral -= rejected;
        if rejected == 0 {
            break;
        }
    }
    let mut corner_losses = Vec::new();
    neutral += sheet_metal::corner::project(
        &mut projected,
        &mut operations,
        &index,
        inventory,
        &mut corner_losses,
        &mut feature_options,
    )?;
    let source_features = unique_index(
        inventory
            .features
            .iter()
            .map(|source| (source.id(), source)),
    );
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
        neutral += 1;
        unresolved_states += usize::from(history.placement(item.record).is_none());
    }
    operations.extend(index.operations.take());
    let mut selection_reads = selection_reads;
    selection_reads.extend(index.selection_reads.take());
    projected.sort_unstable_by_key(|item| item.node.ordinal);
    // A record counts only where its feature is still the one it states.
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
    // The orientation notes follow the final sizes, after the joins above.
    let read = node::Nodes {
        nodes: &nodes,
        operations: &operations,
    };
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
        refused_surface_lofts,
        split_losses,
        thicken_losses,
        bend_part_losses,
        plate_losses: plate_refusals
            .losses(read)
            .into_iter()
            .chain(contour_refusals.losses(read))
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
        results,
        operations,
        selection_reads,
        nodes,
    })
}

/// One projected history node and the record that supplies it.
struct HistoryItem<'a> {
    record: u32,
    node: node::Node,
    label: Option<&'a PmDcFeatureLabel>,
    result: Option<FeatureResult>,
    neutral: bool,
}

impl HistoryItem<'_> {
    /// The operation record of the item's feature.
    fn operation<'a>(&self, operations: &'a operation::Operations) -> Option<&'a Operation> {
        self.node.operation(operations)
    }
}

fn charge_history_feature(ctx: &DecodeContext<'_>) -> Result<(), CodecError> {
    ctx.charge_entities(1, "project Inventor history feature")
}

/// Apply browser order, suppression, and end-of-part state to the projected
/// history nodes.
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

/// The datum features a user work item's label lists as the work geometry it
/// is built from, in label order, without repeats and without the item itself.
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

pub(crate) fn history_feature_id(
    identity: &crate::record_identity::RecordIdentity,
) -> Result<FeatureId, CodecError> {
    Ok(FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "design", "feature"),
        identity.key()?,
    ))
}

/// One note for each feature-label class with no recognized family, with the
/// number of its native features.
pub(crate) fn unrecognized_class_losses(
    nodes: node::Nodes<'_>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let derived = format!("InventorClass:{}", derived::CLASS_ID);
    let mut classes = BTreeMap::<&str, usize>::new();
    for (_, family) in nodes.native() {
        if let Some(class) = family.strip_prefix("InventorClass:") {
            if family != derived && family != face_draft::KIND {
                *classes.entry(class).or_default() += 1;
            }
        }
    }
    let bends = nodes
        .native()
        .filter(|(_, family)| *family == "BendPart")
        .count();
    let bend_loss = (bends != 0).then(|| {
        crate::loss::InventorLossCode::FeatureBendPartOperandsNative.note(format!(
            "Retained {bends} solid Bend Part feature(s) natively: native options retain radius, size mode, size, side, and selection records; model-space bend line, bend plane, fixed region, radius reference surface, and controls 4, 6, and 7 remain unresolved."
        ))
    });
    classes
        .into_iter()
        .map(|(class, count)| {
            crate::loss::InventorLossCode::FeatureNativeClassUnrecognized.note(format!(
                "Retained {count} feature(s) of unrecognized feature-label class {class} as native."
            ))
        })
        .chain(bend_loss)
        .collect()
}

/// Native family of a feature-label class identifier.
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

/// Admit Thread annotations with nine typed slots and a closed, nonempty face selection.
/// Edge members must resolve to edge items; both numeric parameters must be decoded.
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
                .and_then(|ordinal| index.parameters.get(&(token, ordinal)))
                .is_some_and(Option::is_some)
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
    };
    index.note_operation(&source.id(), operation);
    Some(Ok(()))
}

/// Content-header flag of a profile selection that starts a region. A
/// selection without it is an inner loop of the region selection before it.
const PROFILE_SELECTION_REGION: u32 = 0x8000_0000;

/// The profile selections of a boundary patch and the one planar sketch that
/// the feature label names.
struct BoundaryProfile<'a> {
    selections: Vec<String>,
    links: Vec<u32>,
    /// Per selection: whether it is an inner loop of the region before it.
    inner: Vec<bool>,
    sketch: &'a crate::sketch::PmDcSketch,
    sketch_id: cadmpeg_ir::design::ids::SketchId,
}

impl<'a> BoundaryProfile<'a> {
    fn new(
        source: &PmDcFeature,
        label: &PmDcFeatureLabel,
        slot: usize,
        index: &ProjectionIndex<'a>,
    ) -> Option<Self> {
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
        let mut selections = Vec::new();
        let mut links = Vec::new();
        let mut inner = Vec::new();
        for reference in boundary.references() {
            let property = resolve_property(
                source.identity.segment_token.as_str(),
                reference.index(),
                index,
            )?;
            let PmDcFeaturePropertyKind::ProfileSelection { entity_link, .. } = &property.kind
            else {
                return None;
            };
            let ordinal = entity_link.index().checked_sub(1)?;
            if !index
                .entity_style_links
                .contains(&(source.identity.segment_token.as_str(), ordinal))
            {
                return None;
            }
            selections.push(property.id());
            links.push(ordinal);
            inner.push(property.header.flags & PROFILE_SELECTION_REGION == 0);
        }
        if selections.is_empty() || label.participants.references().len() != 1 {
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

    /// The native selection of the profile curves. A surface extrusion keeps
    /// it for a closed ring: it does not state whether the ring is filled.
    fn selection(self) -> maps::ProfileRead {
        maps::ProfileRead::Selection {
            sketch: self.sketch_id,
            names: self.selections,
        }
    }

    /// The sketch curves of the one selected wire, when it is an open path
    /// whose edges each cover a whole curve.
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

    /// The selected sketch regions, or the native selection when they do not
    /// resolve. Resolution can append loops to the sketch profile table, so a
    /// projection resolves its profile after every other check.
    fn resolve(self, index: &ProjectionIndex<'_>) -> maps::ProfileRead {
        index
            .sketches_by_id
            .get(self.sketch_id.as_str())
            .and_then(|neutral| {
                let token = self.sketch.identity.segment_token.as_str();
                let ordinal = self.sketch.identity.record_ordinal;
                let marked = if self.inner.first() == Some(&false) {
                    index.profiles.material_marked(
                        token,
                        ordinal,
                        neutral,
                        &self.links,
                        &self.inner,
                    )
                } else {
                    None
                };
                marked.or_else(|| {
                    index
                        .profiles
                        .material(token, ordinal, neutral, &self.links)
                })
            })
            .unwrap_or_else(|| self.selection())
    }
}

/// Rings of a zero-value boundary patch on a sketch that has no closed
/// neutral graph, when every selected wire joins a curve that did project.
fn open_sketch_regions(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<maps::ProfileRead> {
    let [participant] = label.participants.references() else {
        return None;
    };
    let token = source.identity.segment_token.as_str();
    let raw = index
        .sketches
        .get(&(token, participant.record_ordinal()?))?
        .as_ref()?;
    let neutral = *index.open_sketches.get(raw.id().as_str())?;
    let boundary = references(source, 1, PmDcFeatureReferenceFamily::BoundaryPatch, index)?;
    let mut distinct = HashSet::new();
    if !boundary
        .references()
        .iter()
        .all(|selection| distinct.insert(selection.index()))
    {
        return None;
    }
    let mut links = Vec::new();
    let mut inner = Vec::new();
    for reference in boundary.references() {
        let property = resolve_property(token, reference.index(), index)?;
        let PmDcFeaturePropertyKind::ProfileSelection {
            entity_link,
            value: 0,
        } = &property.kind
        else {
            return None;
        };
        let ordinal = entity_link.index().checked_sub(1)?;
        if !index.entity_style_links.contains(&(token, ordinal)) {
            return None;
        }
        links.push(ordinal);
        inner.push(property.header.flags & PROFILE_SELECTION_REGION == 0);
    }
    if links.is_empty() {
        return None;
    }
    let ordinal = raw.identity.record_ordinal;
    let marked = if inner.first() == Some(&false) {
        index
            .profiles
            .material_marked(token, ordinal, neutral, &links, &inner)
    } else {
        None
    };
    let read = marked.or_else(|| index.profiles.material(token, ordinal, neutral, &links))?;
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
    let boundary = BoundaryProfile::new(source, label, 1, index);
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
    if plane_side_assumed {
        losses.push(plane_side_loss());
    }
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

/// The bodies of the result collection, for an operation that changes existing
/// bodies. The versions whose result is one body-reference record store no
/// collection.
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
    crate::loss::InventorLossCode::FeatureExtrusionPlaneSideAssumed.note(
        "An extrusion to a plane keeps the stored reverse direction: the records state no side of the profile plane for the terminating plane.",
    )
}

/// Slots of a surface extrusion that hold no operand. Slot 14 is null or
/// selects the solid body wrapper; slot 26 is the solid result collection.
const SURFACE_EXTRUSION_NULL_SLOTS: [usize; 4] = [8, 9, 12, 26];

/// Slots that hold the start face of a from-to surface extrusion. Every other
/// extent leaves them null.
const SURFACE_EXTRUSION_START_FACE_SLOTS: [usize; 2] = [10, 17];

/// Content-header flags of a generated surface-extrusion instance.
/// `0x6604` is `0x6200` with the suppression bit and one further bit set.
/// Those extra bits have no separate reading.
const SURFACE_EXTRUSION_OCCURRENCE_FLAGS: [u32; 2] = [0x0000_6200, 0x0000_6604];

/// A generated instance of a rectangular pattern of a surface extrusion.
///
/// The pattern label lists the record, slot 1 names a seed's source index,
/// and slot 2 names the pattern's source index. The record is not itself a
/// history feature. A browser-placed copy and a mirror-owned copy do not match.
fn surface_extrusion_occurrence<'a>(
    feature: &PmDcFeature,
    label: Option<&PmDcFeatureLabel>,
    inventory: &FeatureInventory,
    label_of: &impl Fn(u32) -> Option<&'a PmDcFeatureLabel>,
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
    inventory.pattern_features.iter().any(|pattern| {
        pattern.identity.segment_token.as_str() == token
            && pattern.header.source_index == owner_index
            && pattern.header.source_index != 0
            && label_of(pattern.identity.record_ordinal).is_some_and(|pattern_label| {
                pattern_label.class_id() == RECTANGULAR_PATTERN_CLASS_ID
                    && pattern_label
                        .participants
                        .references()
                        .iter()
                        .any(|reference| {
                            reference.record_ordinal() == Some(feature.identity.record_ordinal)
                        })
            })
            && pattern.participants.references().iter().any(|reference| {
                reference.record_ordinal().is_some_and(|ordinal| {
                    record_source_index(inventory, token, ordinal) == Some(seed_index)
                })
            })
    })
}

/// Source index of a feature or pattern-feature record in `token`.
fn record_source_index(inventory: &FeatureInventory, token: &str, ordinal: u32) -> Option<u32> {
    if let Some(record) = inventory.features.iter().find(|record| {
        record.identity.segment_token.as_str() == token && record.identity.record_ordinal == ordinal
    }) {
        return Some(record.header.source_index);
    }
    inventory
        .pattern_features
        .iter()
        .find(|record| {
            record.identity.segment_token.as_str() == token
                && record.identity.record_ordinal == ordinal
        })
        .map(|record| record.header.source_index)
}

/// The profile of a surface extrusion: the curves of a selected open path,
/// else the native selection of the boundary patch, or the native patch record
/// when no neutral sketch exists.
fn surface_extrusion_profile(
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<maps::ProfileRead> {
    let slots = source.properties.references();
    let from_to = enum16(source, 6, PmDcFeatureEnumFamily::Extent, index) == Some(EXTENT_FROM_TO);
    // The form stores 30 slots, or 31 whose last slot is null.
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
    let boundary = references(source, 1, PmDcFeatureReferenceFamily::BoundaryPatch, index)?;
    let token = source.identity.segment_token.as_str();
    let zero_control = !boundary.references().is_empty()
        && boundary.references().iter().all(|reference| {
            resolve_property(token, reference.index(), index).is_some_and(|property| {
                matches!(
                    property.kind,
                    PmDcFeaturePropertyKind::ProfileSelection { value: 0, .. }
                )
            })
        });
    if !zero_control {
        return None;
    }
    match BoundaryProfile::new(source, label, 1, index) {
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
    let result = match body_result(ctx, source, 16, index)? {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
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
    let boundary = BoundaryProfile::new(source, label, 1, index)?;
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
        losses.push(crate::loss::InventorLossCode::FeatureRevolveControlUnresolved.note(
            "Projected Inventor revolve with its true slot-16 control retained natively with unresolved meaning.",
        ));
    }
    if direction_assumed {
        losses.push(crate::loss::InventorLossCode::FeatureRevolveDirectionAssumed.note(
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
    let classes = unique_index(inventory.labels.iter().filter_map(|label| {
        Some((
            (
                label.identity.segment_token.as_str(),
                label.header.owner.record_ordinal()?,
            ),
            label.class_id(),
        ))
    }));
    let mut bent_faces = Vec::new();
    for label in &inventory.labels {
        let token = label.identity.segment_token.as_str();
        let Some((sketch_ordinal, plate_ordinal)) =
            face_profile_pair(label.participants.references(), |bend| {
                bend.record_ordinal().is_some_and(|ordinal| {
                    features.contains(&(token, ordinal))
                        && matches!(
                            classes.get(&(token, ordinal)),
                            Some(Some(class)) if *class == sheet_metal::BEND_CLASS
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

/// Plate slots that hold a bend to an existing face or relief options.
const PLATE_BEND_SLOTS: [usize; 6] = [4, 9, 10, 11, 12, 13];

/// Whether a plate names a bend or relief option, so the attached-plate form
/// owns it.
fn is_bent_plate(source: &PmDcFeature) -> bool {
    PLATE_BEND_SLOTS.iter().any(|slot| {
        source
            .properties
            .references()
            .get(*slot)
            .is_some_and(|reference| reference.index() != 0)
    })
}

/// The first check that keeps a sheet-metal plate without a bend native, in
/// the order [`project_plate`] evaluates them. The string is the pinned
/// `detail` of the loss note.
fn face_refusal(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> &'static str {
    let Some((_, normal)) = plate_profile(source, index) else {
        return "profile";
    };
    let Some(direction) = resolve_direction(source, 1, index).and_then(|record| {
        cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(
            record.direction[0].get(),
            record.direction[1].get(),
            record.direction[2].get(),
        ))
    }) else {
        return "direction";
    };
    if direction.as_raw().dot(*normal.as_raw()) < 1.0 - EPS_FEATURE_PROJECT_HOLE_E10 {
        return "direction-normal";
    }
    if plate_side(source, index).is_none() {
        return "side";
    }
    if length_parameter(source, 3, index)
        .and_then(|length| cadmpeg_ir::scalar::PositiveLength::try_from(length).ok())
        .is_none()
    {
        return "thickness";
    }
    "result"
}

/// A sheet-metal plate without a bend: the profile of its face sketch,
/// thickened by the slot-3 parameter from the sketch plane along the sketch
/// normal, or against it when the slot-2 Boolean is true.
fn project_plate(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let references = source.properties.references();
    if PLATE_BEND_SLOTS.iter().any(|slot| {
        references
            .get(*slot)
            .is_some_and(|reference| reference.index() != 0)
    }) {
        return None;
    }
    let (profile, normal) = plate_profile(source, index)?;
    let direction_record = resolve_direction(source, 1, index)?;
    let stored = Vector3::new(
        direction_record.direction[0].get(),
        direction_record.direction[1].get(),
        direction_record.direction[2].get(),
    );
    let direction = cadmpeg_ir::units::UnitVector3::normalized(stored)?;
    if direction.as_raw().dot(*normal.as_raw()) < 1.0 - EPS_FEATURE_PROJECT_HOLE_E10 {
        return None;
    }
    let operation = Operation::Wall {
        profile,
        thickness: cadmpeg_ir::scalar::PositiveLength::try_from(length_parameter(
            source, 3, index,
        )?)
        .ok()?,
        side: plate_side(source, index)?,
    };
    let result = match plate_result(ctx, source, index)? {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
    index.note_operation(&source.id(), operation);
    Some(Ok(result))
}

fn plate_profile(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Option<(maps::ProfileRead, cadmpeg_ir::units::FiniteVector3)> {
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
    let profile = index
        .profiles
        .material(token, sketch_ordinal, neutral_sketch, &[link])?;
    Some((profile, neutral_sketch.axes.normal))
}

fn plate_side(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> Option<PlateSide> {
    Some(match slot_property(source, 2, index)?.kind {
        PmDcFeaturePropertyKind::Boolean { value, .. } => {
            if value {
                PlateSide::Reverse
            } else {
                PlateSide::Forward
            }
        }
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PlateSide,
            type_value: 2,
            value: 0,
        } => PlateSide::Forward,
        PmDcFeaturePropertyKind::Enumeration {
            family: PmDcFeatureEnumFamily::PlateSide,
            type_value: 2,
            value: 1,
        } => PlateSide::Reverse,
        _ => return None,
    })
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
        if [15, 16].iter().any(|slot| {
            source
                .properties
                .references()
                .get(*slot)
                .is_some_and(|reference| reference.index() != 0)
        }) {
            return None;
        }
        body_result(ctx, source, output_slot, index)
    }
}

/// The result of a feature whose output slot holds one surface-body record.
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

/// The result of the feature record `source`, charged to `ctx`.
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

/// Extent value of a distance from a start plane: the side runs the slot-4
/// length along the travel direction from the plane in slot 8 or the face in
/// slot 17.
const EXTENT_FROM_PLANE_DISTANCE: u16 = 12;

/// Property slots of one extrusion side.
#[derive(Clone, Copy)]
struct ExtrusionSideSlots {
    length: usize,
    taper: usize,
    point: Option<usize>,
    /// The body-selection slot that holds a To Next terminator. The second
    /// side has none that a stored file settles.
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

/// A To Next side ends on the first face along the travel only where its
/// terminator slot is null or selects the bodies the feature acts on. A
/// terminator on another body, a selection that does not read, and a side
/// with no terminator slot keep the termination unresolved.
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
    direction: &cadmpeg_ir::units::UnitVector3,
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
            } else if let Some(target) = extent_target_parametric_face(source, index, 11, 13, 18) {
                target
            } else if extent == EXTENT_TO {
                extent_target_face_item(source, index, 11, 12, 13, 18)?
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
    slots.point.is_some_and(|slot| {
        source
            .properties
            .references()
            .get(slot)
            .is_some_and(|reference| reference.index() != 0)
    })
}

/// The work point that ends an extent-7 extrusion: its position in
/// millimetres and its native record.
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
        origin: Point3::new(
            origin[0].get() * 10.0,
            origin[1].get() * 10.0,
            origin[2].get() * 10.0,
        ),
    })
}

/// Resolve an extent target: a work plane, or a model face recorded as a
/// termination flag with value 1 and its plane surface. Both store a plane
/// in centimetres and no face identity.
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
    let flag = resolve_property(token, flag, index)?;
    if flag.identity.type_id.as_str() != type_id_string(TERMINATION_FLAG_TYPE)
        || !matches!(
            flag.kind,
            PmDcFeaturePropertyKind::TerminationFlag { value: 1 }
        )
    {
        return None;
    }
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

/// The termination target that is a model face whose surface record has form 29
/// or 73. The record stores no carrier that selects the face, so the
/// termination names the surface record as a native face selection.
fn extent_target_parametric_face(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    plane_slot: usize,
    flag_slot: usize,
    surface_slot: usize,
) -> Option<Termination> {
    let references = source.properties.references();
    if references.get(plane_slot)?.index() != 0 {
        return None;
    }
    let token = source.identity.segment_token.as_str();
    let flag = resolve_property(token, references.get(flag_slot)?.index(), index)?;
    if flag.identity.type_id.as_str() != type_id_string(TERMINATION_FLAG_TYPE)
        || !matches!(
            flag.kind,
            PmDcFeaturePropertyKind::TerminationFlag { value: 1 }
        )
    {
        return None;
    }
    let surface = resolve_property(token, references.get(surface_slot)?.index(), index)?;
    if surface.identity.type_id.as_str() != type_id_string(SURFACE_TYPE) {
        return None;
    }
    let PmDcFeaturePropertyKind::ParametricSurface {
        references: surface_references,
        extension,
        state,
        value,
        ..
    } = surface.kind
    else {
        return None;
    };
    if !extrusion::zero_surface_controls(
        surface.save_version_major,
        surface_references,
        extension,
        state,
    ) || value != 1
    {
        return None;
    }
    Some(Termination::ToFace {
        native: surface.id(),
        source: operation::FaceSelection::Surface,
    })
}

/// The termination target that is a model face whose record names it by a face
/// item: a value-0 termination flag at `flag_slot`, a face item at
/// `item_slot`, and no surface. The face item stores one nonzero index value
/// and no carrier, so the record states no face that the reader can place.
fn extent_target_face_item(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
    plane_slot: usize,
    item_slot: usize,
    flag_slot: usize,
    surface_slot: usize,
) -> Option<Termination> {
    let references = source.properties.references();
    if references.get(plane_slot)?.index() != 0 || references.get(surface_slot)?.index() != 0 {
        return None;
    }
    let token = source.identity.segment_token.as_str();
    let flag = resolve_property(token, references.get(flag_slot)?.index(), index)?;
    if flag.identity.type_id.as_str() != type_id_string(TERMINATION_FLAG_TYPE)
        || !matches!(
            flag.kind,
            PmDcFeaturePropertyKind::TerminationFlag { value: 0 }
        )
    {
        return None;
    }
    let item = resolve_property(token, references.get(item_slot)?.index(), index)?;
    if item.identity.type_id.as_str() != type_id_string(FACE_ITEM_TYPE) {
        return None;
    }
    let PmDcFeaturePropertyKind::FaceItem { index_references } = &item.kind else {
        return None;
    };
    if !matches!(index_references.values(), [value] if *value != 0) {
        return None;
    }
    Some(Termination::ToFace {
        native: item.id(),
        source: operation::FaceSelection::Item,
    })
}

/// Build a model-space plane frame from an origin in centimetres and two
/// in-plane axes. The normal is the cross product of the axes.
fn target_plane(
    origin: [cadmpeg_ir::scalar::FiniteReal; 3],
    u_axis: [cadmpeg_ir::scalar::FiniteReal; 3],
    v_axis: [cadmpeg_ir::scalar::FiniteReal; 3],
    native: String,
) -> Option<(operation::PlaneFrame, cadmpeg_core::text::NonBlankString)> {
    let vector = |value: [cadmpeg_ir::scalar::FiniteReal; 3]| {
        Vector3::new(value[0].get(), value[1].get(), value[2].get())
    };
    let u_axis = vector(u_axis);
    let plane = operation::PlaneFrame::new(
        Point3::new(
            origin[0].get() * 10.0,
            origin[1].get() * 10.0,
            origin[2].get() * 10.0,
        ),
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
    let result = match versioned_result(ctx, source, ResultSlots::FILLET, index)? {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
    index.note_operation(&source.id(), operation);
    Some(Ok(result))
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
    let result = match versioned_result(ctx, source, ResultSlots::CHAMFER, index)? {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
    index.note_operation(&source.id(), operation);
    Some(Ok(result))
}

fn project_shell(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let slots = source.properties.references();
    if !matches!(slots.len(), 10 | 11) || slots.get(4)?.index() != 0 {
        return None;
    }
    let faces = slot_property(source, 1, index)?;
    let PmDcFeaturePropertyKind::References {
        family: PmDcFeatureReferenceFamily::FaceCollection,
        items,
    } = &faces.kind
    else {
        return None;
    };
    let mut distinct = HashSet::new();
    if !items
        .references()
        .iter()
        .all(|reference| reference.index() != 0 && distinct.insert(reference.index()))
    {
        return None;
    }
    let thickness =
        cadmpeg_ir::scalar::PositiveLength::try_from(length_parameter(source, 3, index)?).ok()?;
    let direction = enum16(source, 0, PmDcFeatureEnumFamily::ShellDirection, index);
    let mut overrides = Vec::new();
    for reference in
        references(source, 2, PmDcFeatureReferenceFamily::SelectionList, index)?.references()
    {
        let selection = resolve_property(
            source.identity.segment_token.as_str(),
            reference.index(),
            index,
        )?;
        let PmDcFeaturePropertyKind::ThickenSelection { faces, parameter } = selection.kind else {
            return None;
        };
        let collection =
            resolve_property(source.identity.segment_token.as_str(), faces.index(), index)?;
        let PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::FaceCollection,
            items,
        } = &collection.kind
        else {
            return None;
        };
        if items.references().is_empty() {
            return None;
        }
        let value = cadmpeg_ir::scalar::PositiveLength::try_from(length_reference(
            source.identity.segment_token.as_str(),
            parameter.index(),
            index,
        )?)
        .ok()?;
        let raw = index
            .parameters
            .get(&(
                source.identity.segment_token.as_str(),
                parameter.index().checked_sub(1)?,
            ))?
            .as_ref()?;
        overrides.push((FaceRead::Native(collection.id()), value, raw.id()));
    }
    let operation = Operation::Shell {
        direction,
        overrides,
        removed: if items.references().is_empty() {
            FaceRead::Empty
        } else {
            FaceRead::Native(faces.id())
        },
        thickness,
    };
    let result = match feature_result(ctx, source, 9, index)? {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
    index.note_operation(&source.id(), operation);
    Some(Ok(result))
}

fn project_hole(
    ctx: &DecodeContext<'_>,
    source: &PmDcFeature,
    label: &PmDcFeatureLabel,
    index: &ProjectionIndex<'_>,
) -> Option<Result<FeatureResult, CodecError>> {
    let hole_form = enum16(source, 0, PmDcFeatureEnumFamily::Hole, index)?;
    let reversed = boolean(source, 17, index)?;
    let diameter = length_parameter(source, 1, index)?;
    let depth = length_parameter(source, 2, index)?;
    let head_diameter = length_parameter(source, 3, index)?;
    let head_depth = length_parameter(source, 4, index)?;
    let head_angle = angle_parameter(source, 5, index)?;
    let point_angle = angle_parameter(source, 6, index)?;
    let head = match hole_form {
        0 if point_angle.get() == 0.0 => HoleHead::Simple,
        0 => HoleHead::SimpleDrilled {
            tip: cadmpeg_ir::scalar::InteriorAngle::try_from(point_angle).ok()?,
        },
        1 => HoleHead::Countersink {
            diameter: cadmpeg_ir::scalar::PositiveLength::try_from(head_diameter).ok()?,
            angle: cadmpeg_ir::scalar::InteriorAngle::try_from(head_angle).ok()?,
        },
        2 | 3 if point_angle.get() == 0.0 => HoleHead::Counterbore {
            diameter: cadmpeg_ir::scalar::PositiveLength::try_from(head_diameter).ok()?,
            depth: cadmpeg_ir::scalar::PositiveLength::try_from(head_depth).ok()?,
        },
        2 | 3 => HoleHead::CounterboreDrilled {
            diameter: cadmpeg_ir::scalar::PositiveLength::try_from(head_diameter).ok()?,
            depth: cadmpeg_ir::scalar::PositiveLength::try_from(head_depth).ok()?,
            tip: cadmpeg_ir::scalar::InteriorAngle::try_from(point_angle).ok()?,
        },
        _ => return None,
    };
    let end = hole::termination(source, index, depth)?;
    let transform_reference = source.properties.references().get(8)?;
    let transform = index
        .transforms
        .get(&(
            source.identity.segment_token.as_str(),
            transform_reference.index().checked_sub(1)?,
        ))
        .and_then(Option::as_ref)?;
    if transform.matrix.rows()[3]
        .iter()
        .zip([0.0, 0.0, 0.0, 1.0])
        .any(|(actual, expected)| (actual - expected).abs() > EPS_FEATURE_PROJECT_HOLE_E10)
    {
        return None;
    }
    // Slot 16 is the owning sketch's direction record: the sketch-plane
    // normal. With the slot-17 Boolean false the hole drills against it;
    // with the Boolean true it drills along it.
    let direction_record = resolve_direction(source, 16, index)?;
    let normal = cadmpeg_ir::units::UnitVector3::normalized(Vector3::new(
        direction_record.direction[0].get(),
        direction_record.direction[1].get(),
        direction_record.direction[2].get(),
    ))?;
    let direction = if reversed { normal } else { normal.reversed() };
    let bore = cadmpeg_ir::scalar::PositiveLength::try_from(diameter).ok()?;
    let thread = thread::hole_fields(source, label, index.thread_definitions, bore);
    let operation = Operation::Hole(Box::new(Hole {
        head,
        diameter: bore,
        points: hole::centers(source, label, index, transform)?,
        direction,
        end,
        thread,
    }));
    let result = match versioned_result(ctx, source, ResultSlots::HOLE, index)? {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
    index.note_operation(&source.id(), operation);
    Some(Ok(result))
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
    let mut losses = vec![crate::loss::InventorLossCode::FeatureThickenOperandsNative.note(format!(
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
        losses.push(crate::loss::InventorLossCode::FeatureThickenControlsNative.note("Thicken slots 4, 7, 10, 17 and numeric slot 12 and enumeration slots 13, 14 retain native values; their construction meanings are unresolved. Join and cut target-body selections remain unread.".to_owned()));
        losses.push(crate::loss::InventorLossCode::FeatureThickenAutomaticBlendingNative.note("Thicken slot 16 retains automatic blending in native options; the neutral operation has no blending field.".to_owned()));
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
        losses.push(crate::loss::InventorLossCode::FeatureThickenSurfaceOutputNative.note("Thicken surface output retains the slot-1 operation value in native options on the neutral face offset.".to_owned()));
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
            let parameter = index
                .parameters
                .get(&(source.identity.segment_token.as_str(), ordinal))?
                .as_ref()?;
            let value = index.parameter_values.get(parameter.id().as_str())?;
            Some((*parameter, value))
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
    let result = match projected? {
        Ok(value) => value,
        Err(error) => return Some(Err(error)),
    };
    if let Err(error) = ctx.charge_entities(1, "project Inventor feature") {
        return Some(Err(error));
    }
    index.note_operation(&source.id(), operation);
    Some(Ok(result))
}

/// The result slots of one feature class: the object collection of segment
/// major versions from 15, and the body reference that segment major versions
/// 10, 11, 12, and 13 store in its place.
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

/// The result of `source`. In segment major versions 10, 11, 12, and 13 the property
/// vector ends before the result collection, and the body-reference slot
/// selects the one surface body that the feature changes.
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

fn slot_property<'a>(
    source: &PmDcFeature,
    slot: usize,
    index: &'a ProjectionIndex<'a>,
) -> Option<&'a PmDcFeatureProperty> {
    resolve_property(
        source.identity.segment_token.as_str(),
        source.properties.references().get(slot)?.index(),
        index,
    )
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

/// First segment major version whose extent enumerations use type value 12.
const EXTENT_TYPE_12_FIRST_MAJOR: u8 = 22;

/// The type value of an extent enumeration in segment major version `major`.
pub(crate) const fn extent_type_value(major: u8) -> i16 {
    if crate::pmdc::class_offsets::stores_class_offsets(major) {
        10
    } else if major >= EXTENT_TYPE_12_FIRST_MAJOR {
        12
    } else {
        11
    }
}

/// The type value of a hole-form enumeration in segment major version
/// `major`.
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
        PmDcFeatureEnumFamily::PartOperation => 5,
        PmDcFeatureEnumFamily::Extent => extent_type_value(property.save_version_major),
        PmDcFeatureEnumFamily::Hole => hole_type_value(property.save_version_major),
        PmDcFeatureEnumFamily::Fillet
        | PmDcFeatureEnumFamily::Chamfer
        | PmDcFeatureEnumFamily::PlateSide
        | PmDcFeatureEnumFamily::Motion
        | PmDcFeatureEnumFamily::ShellDirection => 2,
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

fn boolean(source: &PmDcFeature, slot: usize, index: &ProjectionIndex<'_>) -> Option<bool> {
    match slot_property(source, slot, index)?.kind {
        PmDcFeaturePropertyKind::Boolean { value, .. } => Some(value),
        _ => None,
    }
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
    source: &PmDcFeature,
    slot: usize,
    index: &ProjectionIndex<'_>,
) -> Option<Length> {
    length_reference(
        source.identity.segment_token.as_str(),
        source.properties.references().get(slot)?.index(),
        index,
    )
}

fn length_reference(token: &str, reference: u32, index: &ProjectionIndex<'_>) -> Option<Length> {
    let parameter = index
        .parameters
        .get(&(token, reference.checked_sub(1)?))
        .and_then(Option::as_ref)?;
    match index.parameter_values.get(parameter.id().as_str())? {
        ParameterValue::Length(value) if value.get() >= 0.0 => Some(*value),
        _ => None,
    }
}

/// The model value of a parameter record as a length in millimetres. The
/// record stores centimetres.
fn raw_length_reference(
    token: &str,
    reference: u32,
    index: &ProjectionIndex<'_>,
) -> Option<Length> {
    let parameter = index
        .parameters
        .get(&(token, reference.checked_sub(1)?))
        .and_then(Option::as_ref)?;
    stitch::millimetres(parameter)
}

fn angle_parameter(
    source: &PmDcFeature,
    slot: usize,
    index: &ProjectionIndex<'_>,
) -> Option<Angle> {
    let reference = source.properties.references().get(slot)?;
    let parameter = index
        .parameters
        .get(&(
            source.identity.segment_token.as_str(),
            reference.index().checked_sub(1)?,
        ))
        .and_then(Option::as_ref)?;
    match index.parameter_values.get(parameter.id().as_str())? {
        ParameterValue::Angle(value) => Some(*value),
        _ => None,
    }
}

pub(crate) type PmDcFeatureProperty = Located<PmDcFeaturePropertyPayload>;

impl RecordPayload for PmDcFeaturePropertyPayload {
    const KIND: &'static str = "feature-property";
}

pub(crate) type PmDcPatternFeature = Located<PmDcPatternFeaturePayload>;

impl RecordPayload for PmDcPatternFeaturePayload {
    const KIND: &'static str = "pattern-feature";
}

pub(crate) type PmDcFeatureLabel = Located<PmDcFeatureLabelPayload>;

impl RecordPayload for PmDcFeatureLabelPayload {
    const KIND: &'static str = "feature-label";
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
}

impl RecordPayload for PmDcFeaturePayload {
    const KIND: &'static str = "feature";
}

pub(crate) type PmDcKernelEntityLink = Located<PmDcKernelEntityLinkPayload>;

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
use cadmpeg_core::serde_erase::json as json_wire;

#[cfg(test)]
pub(crate) mod tests {
    #[test]
    fn solid_bend_part_class_has_a_distinct_native_family() {
        let class = super::ClassId::try_from("07bf96d3344d4745cb00a48531198cd7".to_owned())
            .expect("class id");
        assert_eq!(super::native_kind(Some(class)), "BendPart");
        assert!(super::FeatureFamily::from_class_id(class).is_none());
    }

    mod holes;
    mod sheet_metal;
    mod surface_extrusion;
    mod thicken;

    use super::{
        inventory, json_wire, parse_boolean, parse_boundary_patch, parse_chamfer, parse_edge_item,
        parse_entity_style_link, parse_feature, parse_fillet_edge_selection, parse_fillet_edge_set,
        parse_label, parse_part_operation, parse_pattern_feature, parse_placement,
        parse_profile_selection, parse_rdx_variable, parse_surface_body, parse_terminator, ClassId,
        FeatureInventory, PmDcEntityStyleLink, PmDcEntityStyleLinkPayload, PmDcFeature,
        PmDcFeatureEnumFamily, PmDcFeatureLabel, PmDcFeatureLabelPayload,
        PmDcFeatureLabelPayloadWire, PmDcFeaturePayload, PmDcFeatureProperty,
        PmDcFeaturePropertyKind, PmDcFeaturePropertyPayload, PmDcFeatureReferenceFamily,
        PmDcLinkedHeader, PmDcPatternFamily, PmDcWorkPlane, PmDcWorkPlanePayload, ProjectionIndex,
        BOOLEAN_TYPE, CHAMFER_CLASS_ID, END_OF_FEATURES_TYPE, ENTITY_STYLE_LINK_TYPE,
        EXTRUSION_CLASS_ID, FEATURE_LABEL_TYPE, FEATURE_TYPE, FILLET_CLASS_ID,
        FILLET_EDGE_SET_NO_CONTINUITY_MAJOR, MIRROR_FEATURE_TYPE, PLANE_SURFACE_FORM,
        RECTANGULAR_PATTERN_FEATURE_TYPE, SURFACE_EXTRUSION_CLASS_ID, WORK_PLANE_TYPE,
    };
    fn read_fillet(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        source: &PmDcFeature,
        label: &PmDcFeatureLabel,
        index: &ProjectionIndex<'_>,
    ) -> Option<
        Result<
            (super::operation::Operation, super::result::FeatureResult),
            cadmpeg_core::CodecError,
        >,
    > {
        let result = super::project_fillet(ctx, source, label, index)?;
        Some(result.map(|result| {
            (
                index
                    .operations
                    .borrow()
                    .get(&source.id())
                    .expect("operation")
                    .clone(),
                result,
            )
        }))
    }

    fn read_chamfer(
        ctx: &cadmpeg_core::decode::DecodeContext<'_>,
        source: &PmDcFeature,
        _: &PmDcFeatureLabel,
        index: &ProjectionIndex<'_>,
    ) -> Option<
        Result<
            (super::operation::Operation, super::result::FeatureResult),
            cadmpeg_core::CodecError,
        >,
    > {
        let result = super::project_chamfer(ctx, source, index)?;
        Some(result.map(|result| {
            (
                index
                    .operations
                    .borrow()
                    .get(&source.id())
                    .expect("operation")
                    .clone(),
                result,
            )
        }))
    }

    use crate::container::InventorContainer;
    use crate::design::{ParameterValue, PmDcUnitDimension, ReadParameter};
    use crate::pmdc::{PmDcContentHeader, PmDcReferenceList, PmDcU32List};
    use crate::record_identity::Located;
    use crate::rse::{RecordFrameState, SegmentBulkState, SegmentKind};
    use crate::test_support::test_fixtures::{
        content, content_at, parse, primary_envelope_fixture,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension, View};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{Angle, Length};
    use std::collections::BTreeMap;

    #[test]
    fn a_sheet_metal_corner_round_uses_the_fillet_family() {
        assert!(matches!(
            super::FeatureFamily::from_class_id(super::CORNER_ROUND_CLASS_ID),
            Some(super::FeatureFamily::Fillet)
        ));
        assert!(super::FeatureFamily::Fillet
            .class_ids()
            .contains(&super::CORNER_ROUND_CLASS_ID));
    }

    #[test]
    fn a_sheet_metal_corner_chamfer_uses_the_chamfer_family() {
        assert!(matches!(
            super::FeatureFamily::from_class_id(super::CORNER_CHAMFER_CLASS_ID),
            Some(super::FeatureFamily::Chamfer)
        ));
        assert!(super::FeatureFamily::Chamfer
            .class_ids()
            .contains(&super::CORNER_CHAMFER_CLASS_ID));
    }

    #[test]
    fn a_face_profile_can_have_a_separate_bend_participant() {
        use crate::test_support::sheet_metal::reference;
        let participants = [reference(1), reference(2), reference(3)];
        assert_eq!(
            super::face_profile_pair(&participants, |bend| bend == reference(3)),
            Some((0, 1))
        );
        assert_eq!(super::face_profile_pair(&participants, |_| false), None);
        assert_eq!(
            super::face_profile_pair(&participants[..2], |_| false),
            Some((0, 1))
        );
        assert_eq!(
            super::face_profile_pair(&[reference(0), reference(2)], |_| true),
            None
        );
        assert_eq!(
            super::face_profile_pair(&[reference(1), reference(0)], |_| true),
            None
        );
    }

    #[test]
    fn a_sheet_metal_plate_with_a_bend_stays_native() {
        let family = super::FeatureFamily::from_class_id(super::PLATE_CLASS_ID);
        assert!(matches!(family, Some(super::FeatureFamily::Plate)));
        assert_eq!(
            super::FeatureFamily::Plate.output_slot(&test_feature(100, 15, &[])),
            6
        );
        // A plate with a bend to an existing face stays native.
        let bent = test_feature(100, 15, &[(4, 7)]);
        let index = test_projection_index(&[], &[], &[], &[], &[], &[], &[], &[]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        assert!(super::project_plate(&ctx, &bent, &index).is_none());
    }

    #[test]
    fn feature_projection_reports_an_unlabelled_feature() {
        let inventory = super::FeatureInventory {
            edge_inputs: crate::feature::edge_selection::EdgeInventory::default(),
            record_types: std::collections::HashMap::new(),
            features: vec![test_feature(0, 0, &[])],
            pattern_features: Vec::new(),
            pattern_operands: super::pattern::Operands::default(),
            terminators: Vec::new(),
            properties: Vec::new(),
            dimensions: Vec::new(),
            labels: Vec::new(),
            entity_style_links: Vec::new(),
            kernel_entity_links: Vec::new(),
            work_planes: Vec::new(),
            issues: Vec::new(),
            ..Default::default()
        };
        let design = crate::design::DesignInventory {
            parameters: Vec::new(),
            expressions: Vec::new(),
            units: Vec::new(),
            parameter_tables: Vec::new(),
            model_roots: Vec::new(),
            brep_segments: Vec::new(),
            issues: Vec::new(),
            opaque_base_units: std::collections::HashMap::default(),
            assembly: crate::design::AssemblyDesignRecords::default(),
            display_units: crate::design::DocumentDisplayUnits::default(),
        };
        let sketch = crate::sketch::SketchInventory {
            projection_links: Vec::new(),
            edge_items: Vec::new(),
            selector_sources: Vec::new(),
            sketches: Vec::new(),
            entities: Vec::new(),
            transforms: Vec::new(),
            directions: Vec::new(),
            constraints: Vec::new(),
            text_members: Vec::new(),
            issues: Vec::new(),
        };
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        assert_eq!(
            super::project(
                &ctx,
                &inventory,
                &design,
                &sketch,
                &crate::sketch::spatial::Inventory::default(),
                &[],
                &super::ProjectedSketches {
                    sketches: &[],
                    entities: &[],
                    profile_bodies: &[],
                    ..Default::default()
                },
            )
            .expect("feature projection")
            .unresolved_features,
            1
        );
    }

    #[test]
    fn feature_result_refuses_entity_limit_before_creation() {
        let source = test_feature(0, 1, &[(0, 1)]);
        let properties = [
            test_property(
                1,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::ObjectCollection,
                    items: reference_list(&[3]),
                },
            ),
            test_property(
                2,
                PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) },
            ),
        ];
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
        let source = test_feature(0, 1, &[(0, 1)]);
        let properties = [
            test_property(
                1,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::ObjectCollection,
                    items: reference_list(&[3, 3]),
                },
            ),
            test_property(
                2,
                PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) },
            ),
        ];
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
        with_record(type_id, payload, policy, inventory)
    }

    /// Run `read` over a `PmDc` segment whose first record has `type_id` and
    /// `payload`.
    fn with_record<T>(
        type_id: [u8; 16],
        payload: &[u8],
        policy: DecodePolicy,
        read: impl FnOnce(&DecodeContext<'_>, &crate::rse::RseInventory<'_>) -> Result<T, CodecError>,
    ) -> Result<T, CodecError> {
        let bytes = primary_envelope_fixture();
        let payload = payload.to_vec();
        let arena = DecodeArena::new();
        let (setup_ctx, source) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("envelope view");
        let mut container = InventorContainer::open(&setup_ctx, source).expect("framed envelope");
        let segment = &mut container.rse.segments[0];
        segment.kind = SegmentKind::PmDc;
        let SegmentBulkState::Framed(bulk) = &mut segment.bulk else {
            panic!("framed bulk fixture");
        };
        let RecordFrameState::Framed(table) = &mut bulk.records else {
            panic!("framed record fixture");
        };
        table.records[0].type_id = type_id;
        table.records[0].payload = View::over_retained(&payload);
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("input view");
        read(&ctx, &container.rse)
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
    fn unreferenced_mirror_operand_types_keep_their_native_record_grammar() {
        for (type_id, tail_len) in [
            (super::mirror::SELECTION_TYPE, 24),
            (super::mirror::OPTIONS_TYPE, 9),
        ] {
            let mut payload = content(0);
            payload.resize(payload.len() + tail_len, 0);
            let inventory = inventory_with_record(type_id, &payload, DecodePolicy::service())
                .expect("unreferenced operand record");
            assert!(inventory.properties.is_empty());
            assert!(inventory.issues.is_empty());
        }
    }

    #[test]
    fn feature_terminator_is_admitted() {
        let mut payload = content(0);
        payload.extend_from_slice(&0u32.to_le_bytes());
        assert_eq!(
            inventory_with_record(END_OF_FEATURES_TYPE, &payload, DecodePolicy::service())
                .expect("terminator is admitted")
                .terminators
                .len(),
            1
        );
    }

    #[test]
    fn feature_parse_issue_is_recorded() {
        assert_eq!(
            inventory_with_record(END_OF_FEATURES_TYPE, &[], DecodePolicy::service())
                .expect("truncated terminator becomes an issue")
                .issues
                .len(),
            1
        );
    }

    #[test]
    fn feature_parse_issue_refuses_entity_limit_before_push() {
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        assert!(matches!(
            inventory_with_record(END_OF_FEATURES_TYPE, &[], policy),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "admit Inventor PmDc feature issue"
        ));
        assert_eq!(
            inventory_with_record(END_OF_FEATURES_TYPE, &[], DecodePolicy::service())
                .expect("build the record inventory")
                .issues
                .len(),
            1
        );
    }

    pub(crate) fn segment() -> cadmpeg_ir::ids::IdentityKey {
        cadmpeg_ir::identity_key!("generated")
    }

    fn references(values: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend_from_slice(&2u16.to_le_bytes());
        bytes.extend_from_slice(&0x3000u16.to_le_bytes());
        bytes.extend_from_slice(
            &(u32::try_from(values.len()).expect("fixture value fits u32")).to_le_bytes(),
        );
        if !values.is_empty() {
            bytes.extend_from_slice(
                &(u32::try_from(values.len()).expect("fixture value fits u32")).to_le_bytes(),
            );
            bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        for value in values {
            bytes.extend_from_slice(&value.to_le_bytes());
        }
        bytes
    }

    fn utf16(value: &str) -> Vec<u8> {
        let units = value.encode_utf16().collect::<Vec<_>>();
        let mut bytes = (u32::try_from(units.len()).expect("fixture value fits u32"))
            .to_le_bytes()
            .to_vec();
        for unit in units {
            bytes.extend_from_slice(&unit.to_le_bytes());
        }
        bytes
    }

    pub(crate) fn reference(index: u32) -> crate::pmdc::PmDcReference {
        crate::pmdc::PmDcReference::new(index, index != 0)
            .expect("test reference index fits 31 bits")
    }

    pub(crate) fn reference_list(values: &[u32]) -> PmDcReferenceList {
        PmDcReferenceList::new(
            2,
            (!values.is_empty()).then_some(crate::pmdc::PmDcListMetadata::U32([
                u32::try_from(values.len()).expect("fixture value fits u32"),
                0,
            ])),
            values.iter().copied().map(reference).collect(),
        )
        .expect("test list metadata matches length")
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

    #[test]
    fn a_fillet_edge_set_option_is_null_or_a_boolean_record() {
        let edge_set = |option| PmDcFeaturePropertyKind::FilletEdgeSet {
            edges: reference(5),
            radius: reference(21),
            selection: reference(6),
            continuity: reference(7),
            option,
        };
        let boolean = crate::pmdc::type_id_string(BOOLEAN_TYPE);
        let types = |ordinal: u32| match ordinal {
            8 => Some(boolean.as_str()),
            9 => Some("00000000000000000000000000000009"),
            _ => None,
        };
        let admitted = crate::validate::fillet_option_is_admitted;
        assert!(admitted(&edge_set(None), types));
        assert!(admitted(&edge_set(Some(reference(0))), types));
        assert!(admitted(&edge_set(Some(reference(9))), types));
        assert!(!admitted(&edge_set(Some(reference(10))), types));
        // An unresolved reference is the reference check's single finding.
        assert!(admitted(&edge_set(Some(reference(11))), types));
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

    /// A feature record of segment major version `version`.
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

    #[test]
    fn located_label_retains_empty_name_and_rejects_wrong_class_width() {
        let label = test_label(0, 1, EXTRUSION_CLASS_ID, &[]);
        let valid = json_wire::to_value(&label).expect("valid label fixture");
        let admitted: PmDcFeatureLabel =
            json_wire::from_value(valid.clone()).expect("valid label fixture");
        assert_eq!(
            json_wire::to_value(admitted).expect("valid label fixture"),
            valid
        );
        for (field, value) in [("class_id", "a".repeat(31)), ("class_id", "a".repeat(33))] {
            let mut wire = valid.clone();
            wire[field] = cadmpeg_core::json!(value);
            assert!(json_wire::from_value::<PmDcFeatureLabel>(wire)
                .expect_err("invalid label")
                .to_string()
                .contains(field));
        }
        let mut unnamed = valid.clone();
        unnamed["name"] = cadmpeg_core::json!("");
        let label: PmDcFeatureLabel =
            json_wire::from_value(unnamed.clone()).expect("optional label");
        assert!(label.name().is_none());
        assert_eq!(json_wire::to_value(label).expect("label JSON"), unnamed);
        let mut wire = valid;
        wire["class_id"] = cadmpeg_core::json!("z".repeat(32));
        assert!(json_wire::from_value::<PmDcFeatureLabel>(wire).is_err());
    }

    #[test]
    fn unnamed_optional_labels_skip_the_fixed_browser_nodes() {
        let empty_label = |owner_ordinal: u32| {
            let label = test_label(owner_ordinal, 2, EXTRUSION_CLASS_ID, &[]);
            let mut wire = json_wire::to_value(&label).expect("label JSON");
            wire["name"] = cadmpeg_core::json!("");
            json_wire::from_value::<PmDcFeatureLabel>(wire).expect("empty label")
        };
        let inventory = FeatureInventory {
            labels: vec![
                empty_label(0),
                empty_label(23),
                empty_label(7),
                test_label(9, 3, EXTRUSION_CLASS_ID, &[]),
            ],
            ..Default::default()
        };
        let fixed_owners = [(segment(), 0u32), (segment(), 23u32)]
            .into_iter()
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(inventory.unnamed_optional_label_count(&fixed_owners), 1);
    }

    pub(crate) fn test_label(
        owner_ordinal: u32,
        index: u32,
        class_id: ClassId,
        participants: &[u32],
    ) -> PmDcFeatureLabel {
        Located::new(
            PmDcFeatureLabelPayload::try_from(PmDcFeatureLabelPayloadWire {
                save_version_major: 16,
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
                name: format!("Feature {index}"),
                name_units: None,
                class_id: class_id.into(),
            })
            .expect("valid label fixture"),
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
            source_ordinal: raw.identity.record_ordinal,
            closure_ordinal: raw.identity.record_ordinal,
            name: raw.name.clone(),
            expression: String::new(),
            dependencies: Vec::new(),
            dimension: PmDcUnitDimension::Dimensionless,
            number: None,
            symbol: None,
            native_ref: raw.id(),
        };
        cache(&mut parameter, Some(value));
        parameter
    }

    /// Set the cached value of `parameter`. `None` removes the cache.
    pub(crate) fn cache(parameter: &mut ReadParameter, value: Option<ParameterValue>) {
        let Some(value) = value else {
            parameter.number = None;
            return;
        };
        let (dimension, number) = match value {
            ParameterValue::Length(value) => (PmDcUnitDimension::Length, value.get()),
            ParameterValue::Angle(value) => (PmDcUnitDimension::Angle, value.get()),
            ParameterValue::Real(value) => (PmDcUnitDimension::Dimensionless, value.get()),
        };
        parameter.dimension = dimension;
        parameter.number = cadmpeg_ir::scalar::FiniteReal::new(number);
    }

    fn test_sketch(raw: &crate::sketch::PmDcSketch) -> crate::sketch::read::ReadSketch {
        use crate::sketch::read::{frame_value, ReadSketch, SketchAxes};
        let axes = SketchAxes::new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("placement");
        ReadSketch {
            id: SketchId::mint(format!("inventor:design:sketch#{}-50", segment())).expect("id"),
            owner: cadmpeg_ir::design::ids::FeatureId::mint("inventor:design:feature#sketch-owner")
                .expect("owner"),
            name: None,
            frame: frame_value(axes.origin, axes.normal, axes.u_axis),
            axes,
            profiles: Vec::new(),
            native_ref: Some(raw.id()),
        }
    }

    // The fixture builder keeps each independently indexed record family explicit.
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
            properties: super::unique_index(properties.iter().map(|record| {
                (
                    (
                        record.identity.segment_token.as_str(),
                        record.identity.record_ordinal,
                    ),
                    record,
                )
            })),
            parameters: super::unique_index(parameters.iter().map(|record| {
                (
                    (
                        record.identity.segment_token.as_str(),
                        record.identity.record_ordinal,
                    ),
                    record,
                )
            })),
            parameter_values: super::unique_index(
                neutral_parameters
                    .iter()
                    .map(|parameter| (parameter.native_ref.as_str(), parameter)),
            )
            .into_iter()
            .filter_map(|(record, parameter)| Some((record, parameter?.value()?)))
            .collect(),
            sketches: sketches
                .iter()
                .map(|record| {
                    (
                        (
                            record.identity.segment_token.as_str(),
                            record.identity.record_ordinal,
                        ),
                        Some(record),
                    )
                })
                .collect(),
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
            directions: directions
                .iter()
                .map(|record| {
                    (
                        (
                            record.identity.segment_token.as_str(),
                            record.identity.record_ordinal,
                        ),
                        Some(record),
                    )
                })
                .collect(),
            transforms: transforms
                .iter()
                .map(|record| {
                    (
                        (
                            record.identity.segment_token.as_str(),
                            record.identity.record_ordinal,
                        ),
                        Some(record),
                    )
                })
                .collect(),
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
        }
    }

    #[test]
    fn parses_generated_feature_and_terminator() {
        let mut feature = content(7);
        feature.extend_from_slice(&(-1i32).to_le_bytes());
        feature.extend_from_slice(&42u32.to_le_bytes());
        feature.extend_from_slice(&2u16.to_le_bytes());
        feature.extend_from_slice(&0x3000u16.to_le_bytes());
        feature.extend_from_slice(&2u32.to_le_bytes());
        feature.extend_from_slice(&[0; 8]);
        feature.extend_from_slice(&0x8000_0004u32.to_le_bytes());
        feature.extend_from_slice(&5u32.to_le_bytes());
        feature.extend_from_slice(&9u32.to_le_bytes());
        let parsed = parse(&feature, |_, source| {
            parse_feature(source, 16).expect("feature")
        });
        assert_eq!(parsed.state, -1);
        assert_eq!(parsed.outline_value, 42);
        assert_eq!(parsed.properties.references().len(), 2);
        assert!(parsed.properties.references()[0].qualified());
        assert_eq!(parsed.value, 9);

        let mut terminator = content(8);
        terminator.extend_from_slice(&(-1i32).to_le_bytes());
        let parsed = parse(&terminator, |_, source| {
            parse_terminator(source, 16).expect("terminator")
        });
        assert_eq!(parsed.state, -1);
    }

    pub(super) fn pattern_feature_bytes(version: u8, family: PmDcPatternFamily) -> Vec<u8> {
        let mut bytes = if version >= 23 {
            content_at(21, version, &[])
        } else {
            content(21)
        };
        bytes.extend_from_slice(&69u32.to_le_bytes());
        bytes.extend_from_slice(&3u32.to_le_bytes());
        bytes.extend_from_slice(&references(&[]));
        bytes.extend_from_slice(&7u32.to_le_bytes());
        bytes.extend_from_slice(&references(&[0x8000_0010, 0x8000_0011]));
        for index in 0..6 {
            bytes.extend_from_slice(&(0x8000_0020u32 + index).to_le_bytes());
        }
        bytes.push(1);
        let slots = |bytes: &mut Vec<u8>, base: u32, count: u32| {
            for index in 0..count {
                bytes.extend_from_slice(&(base + index).to_le_bytes());
            }
        };
        let values = |bytes: &mut Vec<u8>, count: u32| {
            for index in 0..count {
                bytes.extend_from_slice(&(0x100u32 + index).to_le_bytes());
            }
        };
        match family {
            PmDcPatternFamily::Rectangular if version >= 29 => {
                slots(&mut bytes, 0x8000_0040, 12);
                values(&mut bytes, 8);
                slots(&mut bytes, 0x8000_004c, 14);
                if version >= 30 {
                    values(&mut bytes, 6);
                }
            }
            PmDcPatternFamily::Rectangular => {
                slots(&mut bytes, 0x8000_0040, if version > 20 { 26 } else { 20 });
            }
            PmDcPatternFamily::Circular => {
                slots(&mut bytes, 0x8000_0040, 3);
            }
            PmDcPatternFamily::Mirror => {
                slots(&mut bytes, 0x8000_0040, 5);
                if version > 20 {
                    values(&mut bytes, 6);
                }
                if version >= 29 {
                    slots(&mut bytes, 0x8000_0050, 1);
                    values(&mut bytes, 8);
                    slots(&mut bytes, 0x8000_0051, 1);
                } else {
                    slots(&mut bytes, 0x8000_0050, 2);
                }
            }
        }
        bytes
    }

    fn feature_label_bytes() -> Vec<u8> {
        let mut label = Vec::new();
        label.extend_from_slice(&0u32.to_le_bytes());
        label.extend_from_slice(&18u16.to_le_bytes());
        label.extend_from_slice(&[0; 20]);
        label.extend_from_slice(&0u32.to_le_bytes());
        label.extend(references(&[]));
        label.extend(utf16("a"));
        label.extend_from_slice(&[0xab; 16]);
        label
    }

    #[test]
    fn feature_label_parses_its_name() {
        let bytes = feature_label_bytes();
        let arena = DecodeArena::new();
        let (ctx, source) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("label view");
        assert_eq!(
            parse_label(&ctx, source, 22)
                .expect("label is admitted")
                .name
                .as_str(),
            "a"
        );
    }

    #[test]
    fn feature_record_forms_are_admitted() {
        let mut feature = content(0);
        feature.extend_from_slice(&[0; 8]);
        feature.extend(references(&[]));
        feature.extend_from_slice(&0u32.to_le_bytes());
        let mut property = content(0);
        property.extend(utf16("a"));
        property.extend_from_slice(&0u32.to_le_bytes());
        property.push(1);
        let mut entity_link = Vec::new();
        entity_link.extend_from_slice(&0u32.to_le_bytes());
        entity_link.extend_from_slice(&16u16.to_le_bytes());
        entity_link.extend_from_slice(&[0; 32]);
        let cases = [
            (FEATURE_TYPE, feature, "admit Inventor PmDc feature record"),
            (
                RECTANGULAR_PATTERN_FEATURE_TYPE,
                pattern_feature_bytes(16, PmDcPatternFamily::Rectangular),
                "admit Inventor PmDc pattern feature record",
            ),
            (
                MIRROR_FEATURE_TYPE,
                pattern_feature_bytes(16, PmDcPatternFamily::Mirror),
                "admit Inventor PmDc pattern feature record",
            ),
            (
                FEATURE_LABEL_TYPE,
                feature_label_bytes(),
                "admit Inventor PmDc feature label record",
            ),
            (
                ENTITY_STYLE_LINK_TYPE,
                entity_link,
                "admit Inventor PmDc entity style link record",
            ),
            (
                BOOLEAN_TYPE,
                property,
                "admit Inventor PmDc feature property record",
            ),
        ];
        for (type_id, payload, operation) in cases {
            let admitted = inventory_with_record(type_id, &payload, DecodePolicy::service())
                .expect("feature record is admitted");
            assert_eq!(
                admitted.features.len()
                    + admitted.pattern_features.len()
                    + admitted.labels.len()
                    + admitted.entity_style_links.len()
                    + admitted.properties.len(),
                1,
                "{operation}"
            );
            assert!(admitted.issues.is_empty());
        }
    }

    #[test]
    fn parses_generated_pattern_feature_branches() {
        for (version, family, slots, extensions) in [
            (16, PmDcPatternFamily::Rectangular, 26, 0),
            (21, PmDcPatternFamily::Rectangular, 32, 0),
            (16, PmDcPatternFamily::Mirror, 13, 0),
            (21, PmDcPatternFamily::Mirror, 13, 6),
            (29, PmDcPatternFamily::Rectangular, 32, 8),
            (30, PmDcPatternFamily::Rectangular, 32, 14),
            (29, PmDcPatternFamily::Mirror, 13, 14),
        ] {
            let bytes = pattern_feature_bytes(version, family);
            let parsed = parse(&bytes, |_, source| {
                parse_pattern_feature(source, version, family).expect("pattern feature")
            });
            assert_eq!(parsed.family, family);
            assert_eq!(parsed.participants.references().len(), 2);
            assert_eq!(parsed.property_slots.len(), slots);
            assert_eq!(parsed.extension_values.len(), extensions);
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
        let raw_sketch = Located::new(
            crate::sketch::PmDcSketchPayload {
                save_version_major: 16,
                header: test_header(),
                state: 0,
                count_value: 0,
                entities: PmDcReferenceList::new(8, None, Vec::new()).expect("empty entity list"),
                transform: reference(0),
                direction: reference(0),
                values: [0; 2],
                auxiliary: None,
            },
            crate::record_identity::RecordTypeId::try_from(
                "114d8790d011f8d10008cabc0663dc09".to_owned(),
            )
            .expect("test GUID"),
            segment().clone(),
            50,
        );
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
    fn projects_generated_extrusion() {
        let (projected, _) = generated_extrusion(&[4], DecodePolicy::service())
            .expect("extrusion candidate")
            .expect("extrusion projection");
        let super::operation::Operation::Extrude {
            direction,
            extent,
            op: super::operation::BodyBoolean::NewBody,
            ..
        } = projected
        else {
            panic!("extrude")
        };
        let super::operation::Extent::One(side) = *extent else {
            panic!("one side")
        };
        assert!(
            matches!(side.termination, super::operation::Termination::Blind(length) if length.get() == 12.0)
        );
        assert!(matches!(side.draft, Some(draft) if draft.get() == 0.1));
        assert_eq!(*direction.as_raw(), Vector3::new(0.0, 0.0, -1.0));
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
        // A vector long enough to hold a result collection is not the
        // body-reference form.
        assert!(generated_extrusion_at(13, 27, &[4], DecodePolicy::service()).is_none());
    }

    #[test]
    fn parses_generated_feature_properties_and_label() {
        let mut enumeration = content(10);
        enumeration.extend_from_slice(&5i16.to_le_bytes());
        enumeration.extend_from_slice(&3u16.to_le_bytes());
        let parsed = parse(&enumeration, |ctx, source| {
            parse_part_operation(ctx, source, 16).expect("enumeration")
        });
        assert!(matches!(
            parsed.kind,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::PartOperation,
                type_value: 5,
                value: 3
            }
        ));

        let mut chamfer = content(10);
        chamfer.extend_from_slice(&2i16.to_le_bytes());
        chamfer.extend_from_slice(&0u16.to_le_bytes());
        chamfer.extend_from_slice(&0u32.to_le_bytes());
        let parsed = parse(&chamfer, |ctx, source| {
            parse_chamfer(ctx, source, 16).expect("chamfer enumeration")
        });
        assert!(matches!(
            parsed.kind,
            PmDcFeaturePropertyKind::Enumeration {
                family: PmDcFeatureEnumFamily::Chamfer,
                type_value: 2,
                value: 0
            }
        ));

        let mut fillet_selection = content(10);
        fillet_selection.extend_from_slice(&4u32.to_le_bytes());
        fillet_selection.extend_from_slice(&0u32.to_le_bytes());
        let parsed = parse(&fillet_selection, |ctx, source| {
            parse_fillet_edge_selection(ctx, source, 16).expect("fillet edge selection")
        });
        assert!(matches!(
            parsed.kind,
            PmDcFeaturePropertyKind::WideEnumeration {
                type_value: 4,
                value: 0
            }
        ));

        let mut boolean = content(11);
        boolean.extend_from_slice(&utf16("solid"));
        boolean.extend_from_slice(&7u32.to_le_bytes());
        boolean.push(1);
        let parsed = parse(&boolean, |ctx, source| {
            parse_boolean(ctx, source, 16).expect("Boolean")
        });
        assert!(matches!(
            parsed.kind,
            PmDcFeaturePropertyKind::Boolean { value: true, .. }
        ));

        let mut collection = content(12);
        collection.extend_from_slice(&references(&[0x8000_0004, 0x8000_0005]));
        let parsed = parse(&collection, |ctx, source| {
            parse_boundary_patch(ctx, source, 16).expect("boundary patch")
        });
        assert!(matches!(
            parsed.kind,
            PmDcFeaturePropertyKind::References { items, .. }
                if items.references().len() == 2
        ));

        let mut rdx = content(13);
        rdx.extend_from_slice(&utf16("RDxVar1"));
        rdx.extend_from_slice(&0u32.to_le_bytes());
        rdx.extend_from_slice(&2u32.to_le_bytes());
        rdx.extend_from_slice(&3u32.to_le_bytes());
        parse(&rdx, |ctx, source| {
            parse_rdx_variable(ctx, source, 16).expect("RDx variable")
        });

        let mut surface = content(14);
        surface.extend_from_slice(&0x8000_0006u32.to_le_bytes());
        parse(&surface, |ctx, source| {
            parse_surface_body(ctx, source, 16).expect("surface body")
        });

        let mut selection = content(15);
        selection.extend_from_slice(&0x8000_0007u32.to_le_bytes());
        selection.push(0);
        parse(&selection, |ctx, source| {
            parse_profile_selection(ctx, source, 16).expect("profile selection")
        });

        let mut entity_link = Vec::new();
        entity_link.extend_from_slice(&0u32.to_le_bytes());
        entity_link.extend_from_slice(&16u16.to_le_bytes());
        entity_link.extend_from_slice(&0u32.to_le_bytes());
        entity_link.extend_from_slice(&0u32.to_le_bytes());
        entity_link.extend_from_slice(&0x8000_0008u32.to_le_bytes());
        entity_link.extend_from_slice(&0u32.to_le_bytes());
        entity_link.extend_from_slice(&0x8000_0009u32.to_le_bytes());
        entity_link.extend_from_slice(&1u32.to_le_bytes());
        entity_link.extend_from_slice(&2u32.to_le_bytes());
        entity_link.extend_from_slice(&3u32.to_le_bytes());
        let parsed = parse(&entity_link, |_, source| {
            parse_entity_style_link(source, 16).expect("entity-style link")
        });
        assert_eq!(parsed.header.owner.index(), 8);
        assert_eq!(parsed.header.next.index(), 9);
        assert_eq!(parsed.associative_id, 2);

        // Segment major version 10 stores the value and the associative
        // identifier as u16 values.
        let mut narrow = entity_link[..26].to_vec();
        narrow.extend_from_slice(&0u16.to_le_bytes());
        narrow.extend_from_slice(&5u16.to_le_bytes());
        narrow.extend_from_slice(&2u32.to_le_bytes());
        let parsed = parse(&narrow, |_, source| {
            parse_entity_style_link(source, 10).expect("segment-major-10 entity-style link")
        });
        assert_eq!(parsed.value, 0);
        assert_eq!(parsed.associative_id, 5);
        assert_eq!(parsed.entity_type, 2);
        parse(&narrow, |_, source| {
            assert!(parse_entity_style_link(source, 13).is_err());
        });

        let mut placement = content(17);
        placement.extend_from_slice(&0x8000_0009u32.to_le_bytes());
        placement.extend_from_slice(&0x8000_000au32.to_le_bytes());
        placement.extend_from_slice(&0x8000_000bu32.to_le_bytes());
        parse(&placement, |ctx, source| {
            parse_placement(ctx, source, 16).expect("placement")
        });

        let mut fillet_set = content(18);
        fillet_set.extend_from_slice(&0x8000_0010u32.to_le_bytes());
        fillet_set.extend_from_slice(&0x8000_0011u32.to_le_bytes());
        fillet_set.extend_from_slice(&0x8000_0012u32.to_le_bytes());
        fillet_set.extend_from_slice(&0x8000_0013u32.to_le_bytes());
        let parsed = parse(&fillet_set, |ctx, source| {
            parse_fillet_edge_set(ctx, source, 16).expect("fillet edge set")
        });
        assert!(matches!(
            parsed.kind,
            PmDcFeaturePropertyKind::FilletEdgeSet { radius, .. } if radius.index() == 17
        ));
        // Segment major version 10 stores edges, radius, and selection and no
        // continuity reference.
        let three = &fillet_set[..fillet_set.len() - 4];
        let parsed = parse(three, |ctx, source| {
            parse_fillet_edge_set(ctx, source, FILLET_EDGE_SET_NO_CONTINUITY_MAJOR)
                .expect("segment-major-10 fillet edge set")
        });
        assert!(matches!(
            parsed.kind,
            PmDcFeaturePropertyKind::FilletEdgeSet { edges, radius, selection, continuity, option: None }
                if edges.index() == 16
                    && radius.index() == 17
                    && selection.index() == 18
                    && continuity.index() == 0
        ));
        parse(three, |ctx, source| {
            assert!(parse_fillet_edge_set(ctx, source, 13).is_err());
        });

        let mut edge_item = content(18);
        edge_item.extend_from_slice(&2u16.to_le_bytes());
        edge_item.extend_from_slice(&0x3000u16.to_le_bytes());
        edge_item.extend_from_slice(&1u32.to_le_bytes());
        edge_item.extend_from_slice(&[1u32.to_le_bytes(), 0u32.to_le_bytes()].concat());
        edge_item.extend_from_slice(&42u32.to_le_bytes());
        edge_item.extend_from_slice(&0i32.to_le_bytes());
        edge_item.extend_from_slice(&7u32.to_le_bytes());
        let parsed = parse(&edge_item, |ctx, source| {
            parse_edge_item(ctx, source, 16).expect("edge item")
        });
        assert!(matches!(
            parsed.kind,
            PmDcFeaturePropertyKind::EdgeItem {
                index_reference_value: 0,
                value: 7,
                ..
            }
        ));

        let mut label = Vec::new();
        label.extend_from_slice(&0u32.to_le_bytes());
        label.extend_from_slice(&18u16.to_le_bytes());
        label.extend_from_slice(&0u32.to_le_bytes());
        label.extend_from_slice(&0u32.to_le_bytes());
        label.extend_from_slice(&0x8000_000du32.to_le_bytes());
        label.extend_from_slice(&0u32.to_le_bytes());
        label.extend_from_slice(&0u32.to_le_bytes());
        label.extend_from_slice(&4u32.to_le_bytes());
        label.extend_from_slice(&references(&[0x8000_0013]));
        label.extend_from_slice(&utf16("Extrude1"));
        label.extend_from_slice(&[0xabu8; 16]);
        let parsed = parse(&label, |ctx, source| {
            parse_label(ctx, source, 16).expect("label")
        });
        assert_eq!(parsed.name, "Extrude1");
        assert_eq!(parsed.participants.references().len(), 1);
        assert_eq!(
            parsed.class_id,
            ClassId(cadmpeg_ir::native::bytes::NativeBytes::new([0xab; 16]))
        );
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
        label.extend_from_slice(&references(&[0x8000_0013]));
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

        // The wire admits code units only beside their replacement decoding.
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
    fn parses_newer_segment_version_record_forms() {
        // A feature body starts with its state, so its header has no stamps.
        let mut feature = content_at(7, 29, &[]);
        feature.extend_from_slice(&2908i32.to_le_bytes());
        feature.extend_from_slice(&0u32.to_le_bytes());
        feature.extend_from_slice(&references(&[0x8000_0004]));
        feature.extend_from_slice(&9u32.to_le_bytes());
        let parsed = parse(&feature, |_, source| {
            parse_feature(source, 29).expect("feature")
        });
        assert_eq!(parsed.header.flags_extension, Some(0));
        assert!(parsed.header.stamps.is_empty());
        assert_eq!(parsed.state, 2908);
        assert_eq!(parsed.properties.references().len(), 1);

        // Other content records store one stamp in versions 23 and 24, two from
        // 25, and a fillet edge set adds a fifth reference from version 23.
        let edge_set = |version: u8, stamps: &[i32], option: u32| {
            let mut bytes = content_at(18, version, stamps);
            for reference in [
                0x8000_0010u32,
                0x8000_0011,
                0x8000_0012,
                0x8000_0013,
                option,
            ] {
                bytes.extend_from_slice(&reference.to_le_bytes());
            }
            bytes
        };
        let parsed = parse(&edge_set(23, &[-1], 0x8000_0014), |ctx, source| {
            parse_fillet_edge_set(ctx, source, 23).expect("fillet edge set")
        });
        assert_eq!(parsed.header.stamps, [-1]);
        assert!(matches!(
            parsed.kind,
            PmDcFeaturePropertyKind::FilletEdgeSet { option: Some(option), .. } if option.index() == 20
        ));
        let parsed = parse(&edge_set(25, &[-1, 2502], 0), |ctx, source| {
            parse_fillet_edge_set(ctx, source, 25).expect("fillet edge set")
        });
        assert_eq!(parsed.header.stamps, [-1, 2502]);
        assert!(matches!(
            parsed.kind,
            PmDcFeaturePropertyKind::FilletEdgeSet { option: Some(option), .. } if option.index() == 0
        ));
        // Without its stamp, a version 23 record is short.
        parse(&edge_set(23, &[], 0x8000_0014), |ctx, source| {
            assert!(parse_fillet_edge_set(ctx, source, 23).is_err());
        });

        // Version 29 adds a zero u32 to the linked header after its values.
        let mut entity_link = Vec::new();
        entity_link.extend_from_slice(&0u32.to_le_bytes());
        entity_link.extend_from_slice(&16u16.to_le_bytes());
        for value in [0u32, 0, 0, 0x8000_0008, 0, 0x8000_0009, 1, 2, 3] {
            entity_link.extend_from_slice(&value.to_le_bytes());
        }
        let parsed = parse(&entity_link, |_, source| {
            parse_entity_style_link(source, 29).expect("entity-style link")
        });
        assert_eq!(parsed.header.owner.index(), 8);
        assert_eq!(parsed.header.next.index(), 9);
        assert_eq!(parsed.associative_id, 2);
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
    fn class_id_native_writer_streams_the_existing_hex_bytes() {
        #[derive(serde::Serialize)]
        struct Record<'a> {
            id: &'static str,
            value: &'a ClassId,
        }
        let class_id = ClassId(cadmpeg_ir::native::bytes::NativeBytes::new([0xab; 16]));
        let owned = String::from(class_id);
        assert_eq!(
            json_wire::to_vec(&class_id).expect("borrowed class id"),
            json_wire::to_vec(&owned).expect("owned class id")
        );
        let record = Record {
            id: "inventor:pmdc:class-id#1",
            value: &class_id,
        };
        cadmpeg_test_support::native_serialization::assert_native_limit(
            &record,
            cadmpeg_core::json!({"id": record.id, "value": owned}),
        );
    }

    #[test]
    fn feature_label_native_writer_refuses_retained_limit_before_clone() {
        #[derive(serde::Serialize)]
        struct Record<'a> {
            id: &'static str,
            value: &'a PmDcFeatureLabelPayload,
        }
        let reference =
            crate::pmdc::PmDcReference::new(1, false).expect("test reference index fits 31 bits");
        let label = PmDcFeatureLabelPayload::try_from(PmDcFeatureLabelPayloadWire {
            save_version_major: 16,
            header: PmDcLinkedHeader {
                header_value: 0,
                header_id: 18,
                values: [0, 0],
                flags_extension: None,
                owner: reference,
                parent: reference,
                next: reference,
            },
            index: 3,
            participants: crate::pmdc::PmDcReferenceList::new(
                8,
                Some(crate::pmdc::PmDcListMetadata::U16([1, 2])),
                vec![reference],
            )
            .expect("paired participants"),
            name: "Extrude1".to_owned(),
            name_units: None,
            class_id: "ab".repeat(16),
        })
        .expect("feature label");
        let owned = PmDcFeatureLabelPayloadWire::from(label.clone());
        assert_eq!(
            json_wire::to_vec(&label).expect("borrowed feature label"),
            json_wire::to_vec(&owned).expect("owned feature label")
        );
        let record = Record {
            id: "inventor:pmdc:feature-label#1",
            value: &label,
        };
        crate::pmdc::PMDC_LIST_CLONE_COUNT.with(|count| count.set(0));
        cadmpeg_test_support::native_serialization::assert_native_limit(
            &record,
            cadmpeg_core::json!({"id": record.id, "value": owned}),
        );
        crate::pmdc::PMDC_LIST_CLONE_COUNT.with(|count| assert_eq!(count.get(), 0));
    }

    mod body_selection;
    mod edge_treatments;
    mod extents;
    mod fillet;
    mod revolve;
    mod shell;
    mod thread;

    /// The inputs of a work item are the work-geometry records its label
    /// lists, in label order, without repeats, without the item itself, and
    /// without records that are no history node.
    #[test]
    fn work_item_inputs_take_the_label_work_geometry_in_order() {
        let id = |ordinal: u32| {
            cadmpeg_ir::design::ids::FeatureId::mint(format!(
                "inventor:design:feature#work-{ordinal}"
            ))
            .expect("id")
        };
        let label = test_label(
            5,
            7,
            ClassId::try_from("0".repeat(32)).expect("class id"),
            &[2, 3, 3, 6, 9],
        );
        let node = super::node::Node::new(
            &test_feature(5, 0, &[]).identity,
            "inventor:pmdc:feature#generated-5".to_owned(),
            0,
            Some(&label),
            super::node::NodeKind::WorkPlane(None),
        )
        .expect("node");
        let item = super::HistoryItem {
            record: 5,
            node,
            label: Some(&label),
            result: None,
            neutral: false,
        };
        let work_ids = std::collections::HashMap::from([(1, id(1)), (2, id(2))]);
        // Participants one-based 2, 3, 3, 6, 9 name ordinals 1, 2, 2, 5, 8:
        // ordinal 5 is the item itself, ordinal 8 is no history node.
        assert_eq!(
            super::work_item_inputs(&item, &work_ids),
            vec![id(1), id(2)]
        );
    }
}
