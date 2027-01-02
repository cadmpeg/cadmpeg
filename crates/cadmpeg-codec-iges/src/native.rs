// SPDX-License-Identifier: Apache-2.0
//! Versioned `native.iges` physical cards and entity records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use cadmpeg_core::text::write_separated;
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::native::NativeToken;

use crate::card::{CardScan, ScannedLine, Section};
use crate::depth::delivers_native_arenas;
use crate::parameter::attribute_table::{self, UnstatableAttributeTable};

use crate::directory::{stated_sequence, DirectoryEntry, SourceStatus};
use crate::entities::geometry::{entry_transform, BoundaryEndpoint, BoundaryVertexDerivation};
use crate::entities::properties::{attached_properties, attached_property, PropertyRead};
use crate::entities::structure::{
    array_base_type, flow_join_target_valid, placement_affine, signal_string_geometry_target,
    PlacementRejection,
};
use crate::global::{MatrixContext, ResolvedGlobal};
use crate::graph::expectation::{ExpectationLabel, ReferenceExpectation};
use crate::graph::{ParameterResolver, Pointer, ReferenceEdge, ReferenceKind};
use crate::ids::{directory_entity, DirectoryId};
use crate::parameter::{
    connect_node_layout, signal_string_layout, text_node_layout, trailing_groups, two_list_counts,
    CountedList, DefaultTailCount, MacroDataError, OverdeclaredCount, ParameterRecord,
    ResolvedGroups, TextNodeLayout, Token, TokenValue, TrailingPointerAnalysis, TrailingPointers,
};
use crate::profile::{
    assembly_item_type, boolean_operand_type, color_definition_type, dimension_type,
    general_note_type, group_type, line_font_definition_type, primitive_solid_type,
    solid_instance_target_type,
};
use annotations::subordinate_annotation;
use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::graph::keyed_cycles;
use cadmpeg_core::parallelism::Schedule;
use cadmpeg_core::CodecError;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use serde::{Serialize, Serializer};
use std::collections::{BTreeMap, BTreeSet};

mod annotations;
mod fem;

#[inline]
fn field_at(base: usize, offset: usize) -> Option<usize> {
    base.checked_add(offset)
}

#[inline]
fn stride_at(base: usize, index: usize, width: usize) -> Option<usize> {
    index.checked_mul(width)?.checked_add(base)
}

// resource-cap: MAX_PRODUCT_OCCURRENCES = 4
pub(crate) const MAX_PRODUCT_OCCURRENCES: usize = 100_000;
// resource-cap: MAX_PRODUCT_OCCURRENCE_DEPTH = 4
pub(crate) const MAX_PRODUCT_OCCURRENCE_DEPTH: usize = 64;
const DEFAULT_DIMENSION_DISPLAY_CHARACTER_SET: i64 = 1;
const DEFAULT_DIMENSION_DISPLAY_WITNESS_LINE_ANGLE_RAD: f64 = std::f64::consts::FRAC_PI_2;
const DEFAULT_DIMENSION_TOLERANCE_PLACEMENT: i64 = 2;
const DEFAULT_DIMENSION_UNITS_CHARACTER_SET: i64 = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ProductOccurrenceLimits {
    output: usize,
    depth: usize,
}

impl ProductOccurrenceLimits {
    pub(crate) const fn new(output: usize, depth: usize) -> Self {
        Self { output, depth }
    }
}

struct NativeCard<'a> {
    index: usize,
    line: &'a ScannedLine<'a>,
}

struct CardId(usize);

impl std::fmt::Display for CardId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "iges:physical:card#{}", self.0)
    }
}

impl Serialize for CardId {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl Serialize for NativeCard<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            id: CardId,
            line_ending: NativeBytes<&'a [u8]>,
            offset: u64,
            payload: NativeBytes<&'a [u8]>,
            section: Option<Section>,
            sequence: Option<u32>,
        }
        let (section, sequence) = match self.line {
            ScannedLine::Card {
                section, sequence, ..
            } => (Some(*section), Some(*sequence)),
            ScannedLine::Trailing(_) | ScannedLine::DroppedFinal(_) => (None, None),
        };
        let line = self.line.physical();
        Wire {
            id: CardId(
                self.index
                    .checked_add(1)
                    .ok_or_else(|| serde::ser::Error::custom("IGES card index exceeds usize"))?,
            ),
            offset: line.offset,
            payload: NativeBytes::from(line.payload),
            line_ending: NativeBytes::from(line.line_ending()),
            section,
            sequence,
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeDirection {
    id: String,
    source_entity: String,
    components: Vec<Option<f64>>,
    physically_dependent: bool,
    has_transform: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeFlash {
    id: String,
    source_entity: String,
    form: i64,
    reference_point: [Option<f64>; 2],
    dimension_1: Option<f64>,
    dimension_2: Option<f64>,
    rotation: Option<f64>,
    reference_entity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeTransformation {
    id: String,
    source_entity: String,
    form: i64,
    coefficients: Vec<Option<f64>>,
    parent: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeCopiousData {
    id: String,
    source_entity: String,
    form: i64,
    interpretation: Option<i64>,
    declared_tuple_count: Option<i64>,
    common_z: Option<f64>,
    tuples: Vec<Vec<Option<f64>>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeBoundaryVertexEndpoint {
    edge: String,
    endpoint: BoundaryEndpoint,
    position: [f64; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeBoundaryVertex {
    id: String,
    source_entity: String,
    vertex: String,
    representative: [f64; 3],
    tolerance: f64,
    sewn: bool,
    source_endpoints: Vec<NativeBoundaryVertexEndpoint>,
}

fn copious_tuple_layout(form: i64, interpretation: Option<i64>) -> Option<(usize, usize)> {
    let expected = match form {
        1 | 11 | 20 | 21 | 31..=38 | 40 | 63 => 1,
        2 | 12 => 2,
        3 | 13 => 3,
        _ => return None,
    };
    match (expected, interpretation) {
        (1, Some(1)) => Some((4, 2)),
        (2, Some(2)) => Some((3, 3)),
        (3, Some(3)) => Some((3, 6)),
        _ => None,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeColorDefinition {
    id: String,
    source_entity: String,
    red_percent: Option<f64>,
    green_percent: Option<f64>,
    blue_percent: Option<f64>,
    name: Option<NativeBytes<Vec<u8>>>,
    fallback_color_number: Option<i64>,
}

#[derive(Debug, Clone, PartialEq)]
struct NativeDisplayAttributes {
    id: String,
    source_entity: String,
    visible: bool,
    line_font: DisplayRef,
    level: DisplayRef,
    view: Option<i64>,
    line_weight_number: Option<i64>,
    line_weight_mm: Option<f64>,
    color: DisplayRef,
}

#[derive(Debug, Clone, PartialEq)]
enum DisplayRef {
    Unreadable,
    Number(u64),
    Definition {
        pointer: i64,
        target: Option<String>,
    },
}

impl DisplayRef {
    fn definition(&self) -> Option<&str> {
        match self {
            Self::Unreadable | Self::Number(_) => None,
            Self::Definition { target, .. } => target.as_deref(),
        }
    }
}

impl Serialize for DisplayRef {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Unreadable => serializer.serialize_none(),
            Self::Number(number) => serializer.serialize_u64(*number),
            Self::Definition { pointer, .. } => serializer.serialize_i64(*pointer),
        }
    }
}

impl Serialize for NativeDisplayAttributes {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            id: &'a str,
            source_entity: &'a str,
            visible: bool,
            line_font_number: &'a DisplayRef,
            line_font_definition: Option<&'a str>,
            level_number: &'a DisplayRef,
            level_definition: Option<&'a str>,
            view: Option<i64>,
            line_weight_number: Option<i64>,
            line_weight_mm: Option<f64>,
            color_number: &'a DisplayRef,
            color_definition: Option<&'a str>,
        }
        Wire {
            id: &self.id,
            source_entity: &self.source_entity,
            visible: self.visible,
            line_font_number: &self.line_font,
            line_font_definition: self.line_font.definition(),
            level_number: &self.level,
            level_definition: self.level.definition(),
            view: self.view,
            line_weight_number: self.line_weight_number,
            line_weight_mm: self.line_weight_mm,
            color_number: &self.color,
            color_definition: self.color.definition(),
        }
        .serialize(serializer)
    }
}

fn resolve_display_ref(
    references: &BTreeMap<u32, Vec<ReferenceEdge>>,
    source_sequence: u32,
    pointer: Option<i64>,
    kind: ReferenceKind,
    arena: &str,
) -> DisplayRef {
    let Some(pointer) = pointer else {
        return DisplayRef::Unreadable;
    };
    if pointer >= 0 {
        return DisplayRef::Number(pointer.unsigned_abs());
    }
    let target = references
        .get(&source_sequence)
        .and_then(|references| {
            references
                .iter()
                .find_map(|reference| reference.resolved_target_sequence_for(kind))
        })
        .map(|sequence| format!("iges:presentation:{arena}#D{sequence}"));
    DisplayRef::Definition { pointer, target }
}

fn resolved_label_display_definition(
    references: &BTreeMap<u32, Vec<ReferenceEdge>>,
    source_sequence: u32,
    pointer: Option<i64>,
) -> Option<String> {
    let pointer = pointer?;
    (pointer > 0)
        .then(|| {
            references
                .get(&source_sequence)?
                .iter()
                .find_map(|reference| {
                    reference.resolved_target_sequence_for(ReferenceKind::LabelDisplay)
                })
        })
        .flatten()
        .map(|sequence| format!("iges:structure:associativity#D{sequence}"))
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum NativeLineFontDefinition {
    Template {
        id: String,
        source_entity: String,
        fallback_line_font_number: Option<i64>,
        tangent_oriented: Option<bool>,
        template: Option<String>,
        spacing: Option<f64>,
        scale: Option<f64>,
    },
    VisibleBlankPattern {
        id: String,
        source_entity: String,
        fallback_line_font_number: Option<i64>,
        segment_count: Option<i64>,
        lengths: Vec<Option<f64>>,
        hexadecimal_pattern: Option<NativeBytes<Vec<u8>>>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeTextDisplayTemplate {
    id: String,
    source_entity: String,
    form: i64,
    character_box: [Option<f64>; 2],
    font_code: Option<i64>,
    font_definition: Option<String>,
    slant_angle: Option<f64>,
    rotation_angle: Option<f64>,
    mirror: Option<i64>,
    vertical: Option<i64>,
    origin_or_increment: [Option<f64>; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeGlyphMotion {
    pen_up: Option<bool>,
    point: [Option<i64>; 2],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeGlyph {
    character_code: Option<i64>,
    next_origin: [Option<i64>; 2],
    declared_motion_count: Option<i64>,
    motions: Vec<NativeGlyphMotion>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeTextFontDefinition {
    id: String,
    source_entity: String,
    font_code: Option<i64>,
    name: Option<NativeBytes<Vec<u8>>>,
    supersedes_code: Option<i64>,
    supersedes_definition: Option<String>,
    grid_units_per_text_height: Option<i64>,
    declared_character_count: Option<i64>,
    characters: Vec<NativeGlyph>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeDefinitionLevels {
    id: String,
    source_entity: String,
    declared_count: Option<i64>,
    levels: Vec<Option<i64>>,
}

use crate::entities::csg::{primitive_layout, PrimitiveLayout, PrimitiveSolidKind};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ProceduralSolidKind {
    Revolution,
    LinearExtrusion,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ExternalReferenceKind {
    ExternalDefinition,
    ExternalFileDefinition,
    ExternalLogical,
    NativeDefinition,
    NativeLibraryDefinition,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ProductPropertyKind {
    ReferenceDesignator,
    Name,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ViewProjection {
    OrthographicParallel,
    Perspective,
}

impl ExternalReferenceKind {
    const fn form(self) -> i64 {
        match self {
            Self::ExternalDefinition => 0,
            Self::ExternalFileDefinition => 1,
            Self::ExternalLogical => 2,
            Self::NativeDefinition => 3,
            Self::NativeLibraryDefinition => 4,
        }
    }
}

impl ProductPropertyKind {
    const fn form(self) -> i64 {
        match self {
            Self::ReferenceDesignator => 7,
            Self::Name => 15,
        }
    }
}

impl ViewProjection {
    const fn form(self) -> i64 {
        match self {
            Self::OrthographicParallel => 0,
            Self::Perspective => 1,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativePrimitiveSolid {
    id: String,
    source_entity: String,
    kind: PrimitiveSolidKind,
    dimensions: BTreeMap<String, Option<f64>>,
    origin: [Option<f64>; 3],
    x_axis: Option<[Option<f64>; 3]>,
    z_axis: Option<[Option<f64>; 3]>,
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeProceduralSolid {
    id: String,
    source_entity: String,
    kind: ProceduralSolidKind,
    form: i64,
    profile: Option<String>,
    amount: Option<f64>,
    origin: Option<[Option<f64>; 3]>,
    direction: [Option<f64>; 3],
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum NativeBooleanTerm {
    Operand { entity: Option<String>, raw: i64 },
    Operation { operation: i64 },
    Unreadable,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeBooleanTree {
    id: String,
    source_entity: String,
    form: i64,
    declared_length: Option<i64>,
    terms: Vec<NativeBooleanTerm>,
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeSelectedComponent {
    id: String,
    source_entity: String,
    boolean_tree: Option<String>,
    selection_point: [Option<f64>; 3],
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeAssemblyItem {
    item: Option<String>,
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeSolidAssembly {
    id: String,
    source_entity: String,
    form: i64,
    declared_count: Option<i64>,
    items: Vec<NativeAssemblyItem>,
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeVoidShell {
    shell: Option<String>,
    orientation: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeManifoldSolid {
    id: String,
    source_entity: String,
    shell: Option<String>,
    shell_orientation: Option<i64>,
    declared_void_count: Option<i64>,
    voids: Vec<NativeVoidShell>,
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeSolidInstance {
    id: String,
    source_entity: String,
    form: i64,
    solid: Option<String>,
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeSubfigureDefinition {
    id: String,
    source_entity: String,
    depth: Option<i64>,
    name: Option<NativeBytes<Vec<u8>>>,
    declared_member_count: Option<i64>,
    members: Vec<Option<String>>,
    transformation: Option<String>,
    label_display: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeSubfigureInstance {
    id: String,
    source_entity: String,
    definition: Option<String>,
    translation: [Option<f64>; 3],
    scale: Option<f64>,
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeNetworkDefinition {
    id: String,
    source_entity: String,
    depth: Option<i64>,
    name: Option<NativeBytes<Vec<u8>>>,
    declared_member_count: Option<i64>,
    members: Vec<Option<String>>,
    type_flag: Option<i64>,
    primary_reference_designator: Option<NativeBytes<Vec<u8>>>,
    display_template: Option<String>,
    declared_connect_point_count: Option<i64>,
    connect_points: Vec<Option<String>>,
    transformation: Option<String>,
    label_display: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeNetworkInstance {
    id: String,
    source_entity: String,
    definition: Option<String>,
    translation: [Option<f64>; 3],
    scale: [Option<f64>; 3],
    type_flag: Option<i64>,
    primary_reference_designator: Option<NativeBytes<Vec<u8>>>,
    display_template: Option<String>,
    declared_connect_point_count: Option<i64>,
    connect_points: Vec<Option<String>>,
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeConnectPoint {
    id: String,
    source_entity: String,
    position: [Option<f64>; 3],
    display_geometry: Option<String>,
    type_flag: Option<i64>,
    function_flag: Option<i64>,
    function_identifier: Option<NativeBytes<Vec<u8>>>,
    identifier_display_template: Option<String>,
    function_name: Option<NativeBytes<Vec<u8>>>,
    name_display_template: Option<String>,
    identifier: Option<i64>,
    function_code: Option<i64>,
    swap_flag: Option<i64>,
    owner: Option<String>,
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeRectangularArray {
    id: String,
    source_entity: String,
    base: Option<String>,
    scale: Option<f64>,
    origin: [Option<f64>; 3],
    columns: Option<i64>,
    rows: Option<i64>,
    column_spacing: Option<f64>,
    row_spacing: Option<f64>,
    rotation: Option<f64>,
    do_dont_flag: Option<i64>,
    positions: Vec<Option<i64>>,
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeCircularArray {
    id: String,
    source_entity: String,
    base: Option<String>,
    location_count: Option<i64>,
    center: [Option<f64>; 3],
    radius: Option<f64>,
    start_angle: Option<f64>,
    delta_angle: Option<f64>,
    do_dont_flag: Option<i64>,
    positions: Vec<Option<i64>>,
    transformation: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
struct NativeExternalReference {
    id: String,
    source_entity: String,
    reference_kind: ExternalReferenceKind,
    file_identifier: Option<cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>>,
    symbolic_name: Option<cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>>,
    library_name: Option<cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>>,
}

impl Serialize for NativeExternalReference {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            id: &'a str,
            source_entity: &'a str,
            form: i64,
            reference_kind: &'a ExternalReferenceKind,
            file_identifier: &'a Option<NativeBytes<Vec<u8>>>,
            symbolic_name: &'a Option<NativeBytes<Vec<u8>>>,
            library_name: &'a Option<NativeBytes<Vec<u8>>>,
            resolution_state: &'static str,
        }
        Wire {
            id: &self.id,
            source_entity: &self.source_entity,
            form: self.reference_kind.form(),
            reference_kind: &self.reference_kind,
            file_identifier: &self.file_identifier,
            symbolic_name: &self.symbolic_name,
            library_name: &self.library_name,
            resolution_state: "not_attempted",
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeGroup {
    id: String,
    source_entity: String,
    ordered: bool,
    back_pointers_required: bool,
    declared_member_count: Option<i64>,
    members: Vec<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeAssociativityClassDefinition {
    back_pointers_required: Option<bool>,
    ordered: Option<bool>,
    declared_item_count: Option<i64>,
    item_types: Vec<Option<i64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeLabelPlacement {
    view: Option<String>,
    text_location: [Option<f64>; 3],
    leader: Option<String>,
    label_level: Option<i64>,
    entity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeExternalIndexEntry {
    symbolic_name: Option<NativeBytes<Vec<u8>>>,
    entity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeDimensionGeometryItem {
    geometry: Option<String>,
    location_flag: Option<i64>,
    point: [Option<f64>; 3],
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum NativeAssociativity {
    Definition {
        id: String,
        source_entity: String,
        associativity_form: i64,
        declared_class_count: Option<i64>,
        classes: Vec<NativeAssociativityClassDefinition>,
    },
    LabelDisplay {
        id: String,
        source_entity: String,
        declared_count: Option<i64>,
        placements: Vec<NativeLabelPlacement>,
    },
    ViewList {
        id: String,
        source_entity: String,
        declared_visible_count: Option<i64>,
        view: Option<String>,
        visible_entities: Vec<Option<String>>,
    },
    SingleParent {
        id: String,
        source_entity: String,
        declared_child_count: Option<i64>,
        parent: Option<String>,
        children: Vec<Option<String>>,
    },
    ExternalReferenceIndex {
        id: String,
        source_entity: String,
        declared_count: Option<i64>,
        entries: Vec<NativeExternalIndexEntry>,
    },
    LegacySignalString {
        id: String,
        source_entity: String,
        declared_signal_name_count: Option<i64>,
        declared_connection_count: Option<i64>,
        declared_schematic_count: Option<i64>,
        declared_physical_count: Option<i64>,
        signal_names: Vec<Option<NativeBytes<Vec<u8>>>>,
        connections: Vec<Option<String>>,
        schematic_entities: Vec<Option<String>>,
        physical_entities: Vec<Option<String>>,
    },
    LegacyTextNode {
        id: String,
        source_entity: String,
        declared_geometry_count: Option<i64>,
        declared_text_description_count: Option<i64>,
        geometry: Vec<Option<String>>,
        box_width: Option<f64>,
        box_height: Option<f64>,
        font_characteristic: Option<i64>,
        font_definition: Option<String>,
        slant_angle: Option<f64>,
        rotation_angle: Option<f64>,
        mirror_flag: Option<i64>,
        rotate_internal_flag: Option<i64>,
    },
    LegacyConnectNode {
        id: String,
        source_entity: String,
        declared_point_count: Option<i64>,
        declared_data_count: Option<i64>,
        points: Vec<Option<String>>,
        data: Vec<TokenValue>,
    },
    DimensionedGeometry {
        id: String,
        source_entity: String,
        declared_geometry_count: Option<i64>,
        dimension: Option<String>,
        geometry: Vec<Option<String>>,
    },
    Planar {
        id: String,
        source_entity: String,
        declared_entity_count: Option<i64>,
        plane_transform: Option<String>,
        entities: Vec<Option<String>>,
    },
    Flow {
        id: String,
        source_entity: String,
        form: i64,
        declared_associated_flow_count: Option<i64>,
        declared_connection_count: Option<i64>,
        declared_join_count: Option<i64>,
        declared_name_count: Option<i64>,
        declared_name_display_count: Option<i64>,
        declared_continuation_count: Option<i64>,
        type_flag: Option<i64>,
        function_flag: Option<i64>,
        associated_flows: Vec<Option<String>>,
        connections: Vec<Option<String>>,
        joins: Vec<Option<String>>,
        names: Vec<Option<NativeBytes<Vec<u8>>>>,
        name_displays: Vec<Option<String>>,
        continuations: Vec<Option<String>>,
    },
    RecalculableDimension {
        id: String,
        source_entity: String,
        declared_geometry_count: Option<i64>,
        dimension: Option<String>,
        orientation_flag: Option<i64>,
        angle: Option<f64>,
        geometry: Vec<NativeDimensionGeometryItem>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeAttributeValue {
    value: TokenValue,
    display_template: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeAttributeDefinition {
    attribute_type: Option<i64>,
    value_data_type: Option<i64>,
    declared_value_count: Option<i64>,
    values: Vec<NativeAttributeValue>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeAttributeTableDefinition {
    id: String,
    source_entity: String,
    form: i64,
    name: Option<NativeBytes<Vec<u8>>>,
    attribute_list_type: Option<i64>,
    declared_attribute_count: Option<i64>,
    attributes: Vec<NativeAttributeDefinition>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeAttributeTableInstance {
    id: String,
    source_entity: String,
    form: i64,
    definition: Option<String>,
    declared_row_count: Option<i64>,
    rows: Vec<Vec<TokenValue>>,
}

#[derive(Debug, Clone, PartialEq)]
struct NativeProductProperty {
    id: String,
    source_entity: String,
    property_kind: ProductPropertyKind,
    value: Option<cadmpeg_ir::native::bytes::NativeBytes<Vec<u8>>>,
    owners: Vec<String>,
}

impl Serialize for NativeProductProperty {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            id: &'a String,
            source_entity: &'a String,
            form: i64,
            property_kind: &'a ProductPropertyKind,
            value: &'a Option<NativeBytes<Vec<u8>>>,
            owners: &'a Vec<String>,
        }
        Wire {
            id: &self.id,
            source_entity: &self.source_entity,
            form: self.property_kind.form(),
            property_kind: &self.property_kind,
            value: &self.value,
            owners: &self.owners,
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "property_kind", rename_all = "snake_case")]
enum NativePropertyValue {
    RegionRestriction {
        electrical_vias: Option<i64>,
        electrical_components: Option<i64>,
        electrical_circuitry: Option<i64>,
    },
    LevelFunction {
        function_code: Option<i64>,
        description: Option<NativeBytes<Vec<u8>>>,
    },
    RegionFill {
        fill_code: Option<i64>,
        obsolete_pointer: Option<i64>,
    },
    LineWidening {
        width: Option<f64>,
        cornering: Option<i64>,
        extension_flag: Option<i64>,
        justification: Option<i64>,
        extension: Option<f64>,
    },
    DrilledHole {
        drill_diameter: Option<f64>,
        finished_diameter: Option<f64>,
        plated: Option<i64>,
        lower_layer: Option<i64>,
        upper_layer: Option<i64>,
    },
    ReferenceDesignator {
        value: Option<NativeBytes<Vec<u8>>>,
    },
    PinNumber {
        value: Option<NativeBytes<Vec<u8>>>,
    },
    PartNumber {
        generic: Option<NativeBytes<Vec<u8>>>,
        military: Option<NativeBytes<Vec<u8>>>,
        vendor: Option<NativeBytes<Vec<u8>>>,
        internal: Option<NativeBytes<Vec<u8>>>,
    },
    Hierarchy {
        line_font: Option<i64>,
        view: Option<i64>,
        level: Option<i64>,
        blank: Option<i64>,
        line_weight: Option<i64>,
        color: Option<i64>,
    },
    ExternalReferenceFileList {
        names: Vec<Option<NativeBytes<Vec<u8>>>>,
    },
    NominalSize {
        size: Option<f64>,
        name: Option<NativeBytes<Vec<u8>>>,
        standard: Option<NativeBytes<Vec<u8>>>,
    },
    FlowLineSpecification {
        values: Vec<Option<NativeBytes<Vec<u8>>>>,
    },
    Name {
        value: Option<NativeBytes<Vec<u8>>>,
    },
    IntercharacterSpacing {
        percent: Option<f64>,
    },
    LineFont {
        pattern_code: Option<i64>,
    },
    Highlight {
        highlighted: Option<bool>,
    },
    Pick {
        pickable: Option<bool>,
    },
    UniformRectangularGrid {
        finite: Option<bool>,
        lines: Option<bool>,
        weighted: Option<bool>,
        origin: [Option<f64>; 2],
        spacing: [Option<f64>; 2],
        counts: [Option<i64>; 2],
    },
    AssociativityGroupType {
        associativity_type: Option<i64>,
        name: Option<NativeBytes<Vec<u8>>>,
    },
    LevelToLepLayerMap {
        definitions: Vec<NativeLepLayerDefinition>,
    },
    LepArtworkStackup {
        identification: Option<NativeBytes<Vec<u8>>>,
        levels: Vec<Option<i64>>,
    },
    LepDrilledHole {
        drill_diameter: Option<f64>,
        finished_diameter: Option<f64>,
        function_code: Option<i64>,
    },
    TabularData {
        property_type: Option<i64>,
        declared_dependent_count: Option<i64>,
        independent_variables: Vec<NativeIndependentVariable>,
        dependent_values: Vec<Option<f64>>,
    },
    GenericData {
        name: Option<NativeBytes<Vec<u8>>>,
        values: Vec<NativeGenericPropertyValue>,
    },
    DimensionUnits {
        secondary_position: Option<i64>,
        units_indicator: Option<i64>,
        character_set: Option<i64>,
        suffix: Option<NativeBytes<Vec<u8>>>,
        fraction_flag: Option<i64>,
        precision: Option<i64>,
    },
    DimensionTolerance {
        secondary_flag: Option<i64>,
        tolerance_type: Option<i64>,
        placement: Option<i64>,
        upper: Option<f64>,
        lower: Option<f64>,
        suppress_plus: Option<bool>,
        fraction_flag: Option<i64>,
        precision: Option<i64>,
    },
    DimensionDisplayData {
        dimension_type: Option<i64>,
        label_position: Option<i64>,
        declared_character_set: Option<i64>,
        character_set: Option<i64>,
        label: Option<NativeBytes<Vec<u8>>>,
        decimal_symbol: Option<i64>,
        declared_witness_line_angle: Option<f64>,
        witness_line_angle: Option<f64>,
        text_alignment: Option<i64>,
        text_level: Option<i64>,
        text_placement: Option<i64>,
        arrow_orientation: Option<i64>,
        initial_value: Option<f64>,
        supplemental_notes: Vec<NativeSupplementalNote>,
    },
    BasicDimension {
        corners: Vec<[Option<f64>; 2]>,
    },
    DrawingSheetApproval {
        name: Option<NativeBytes<Vec<u8>>>,
        organization: Option<NativeBytes<Vec<u8>>>,
        date: Option<NativeBytes<Vec<u8>>>,
    },
    DrawingSheetId {
        sheet_number: Option<i64>,
        revision: Option<NativeBytes<Vec<u8>>>,
    },
    Underscore {
        ranges: Vec<NativeTextScoreRange>,
    },
    Overscore {
        ranges: Vec<NativeTextScoreRange>,
    },
    Closure {
        u: Option<i64>,
        v: Option<i64>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeTextScoreRange {
    text_index: Option<i64>,
    first_character: Option<i64>,
    last_character: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeSupplementalNote {
    position: Option<i64>,
    first_text: Option<i64>,
    last_text: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeIndependentVariable {
    variable_type: Option<i64>,
    declared_value_count: Option<i64>,
    values: Vec<Option<f64>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeGenericPropertyValue {
    data_type: Option<i64>,
    value: TokenValue,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeLepLayerDefinition {
    exchange_level: Option<i64>,
    native_identifier: Option<NativeBytes<Vec<u8>>>,
    physical_layer: Option<i64>,
    functional_identifier: Option<NativeBytes<Vec<u8>>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeProperty {
    id: String,
    source_entity: String,
    form: i64,
    declared_value_count: Option<i64>,
    owners: Vec<String>,
    #[serde(flatten)]
    value: NativePropertyValue,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeUnitDefinition {
    unit_type: Option<NativeBytes<Vec<u8>>>,
    unit_value: Option<NativeBytes<Vec<u8>>>,
    scale_factor: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeUnitsData {
    id: String,
    source_entity: String,
    declared_count: Option<i64>,
    units: Vec<NativeUnitDefinition>,
    owners: Vec<String>,
}

mod occurrence {
    use super::directory_entity;
    use cadmpeg_core::text::write_separated;
    use serde::{Serialize, Serializer};

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum OccurrenceRole {
        Root,
        Nested,
        Member(String),
    }

    impl OccurrenceRole {
        const fn is_root(&self) -> bool {
            matches!(self, Self::Root)
        }

        fn member(&self) -> Option<&str> {
            match self {
                Self::Root | Self::Nested => None,
                Self::Member(member) => Some(member),
            }
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub(super) struct NativeProductOccurrence {
        id: String,
        role: OccurrenceRole,
        source_instance: String,
        definition: String,
        neutral_links: Vec<String>,
        instance_path: Vec<String>,
        local_transform: [[f64; 4]; 3],
        world_transform: [[f64; 4]; 3],
    }

    struct OccurrencePath<'a>(&'a [u32]);

    impl std::fmt::Display for OccurrencePath<'_> {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write_separated(formatter, self.0, "/", |formatter, sequence| {
                write!(formatter, "{sequence}")
            })
        }
    }

    impl NativeProductOccurrence {
        pub(super) fn new(
            path: &[u32],
            member: Option<u32>,
            instance_sequence: u32,
            definition_sequence: u32,
            neutral_links: Vec<String>,
            frames: ([[f64; 4]; 3], [[f64; 4]; 3]),
        ) -> Self {
            let (local_transform, world_transform) = frames;
            let path_key = OccurrencePath(path);
            let (id, role) = match member {
                Some(member) => (
                    format!("iges:product:occurrence#{path_key}/D{member}"),
                    OccurrenceRole::Member(directory_entity(member)),
                ),
                None if path.len() == 1 => (
                    format!("iges:product:occurrence#{path_key}"),
                    OccurrenceRole::Root,
                ),
                None => (
                    format!("iges:product:occurrence#{path_key}"),
                    OccurrenceRole::Nested,
                ),
            };
            Self {
                id,
                role,
                source_instance: directory_entity(instance_sequence),
                definition: directory_entity(definition_sequence),
                neutral_links,
                instance_path: path.iter().copied().map(directory_entity).collect(),
                local_transform,
                world_transform,
            }
        }
    }

    impl Serialize for NativeProductOccurrence {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            #[derive(Serialize)]
            struct Wire<'a> {
                id: &'a str,
                root: bool,
                source_instance: &'a str,
                definition: &'a str,
                member: Option<&'a str>,
                neutral_links: &'a [String],
                instance_path: &'a [String],
                local_transform: [[f64; 4]; 3],
                world_transform: [[f64; 4]; 3],
            }
            Wire {
                id: &self.id,
                root: self.role.is_root(),
                source_instance: &self.source_instance,
                definition: &self.definition,
                member: self.role.member(),
                neutral_links: &self.neutral_links,
                instance_path: &self.instance_path,
                local_transform: self.local_transform,
                world_transform: self.world_transform,
            }
            .serialize(serializer)
        }
    }
}

use occurrence::NativeProductOccurrence;

#[derive(Debug, Clone, PartialEq, Eq)]
struct NativeProductOccurrenceExpansion {
    id: String,
    output_limit: usize,
    depth_limit: usize,
    emitted: usize,
    issues: Vec<ProductOccurrenceIssue>,
}

impl Serialize for NativeProductOccurrenceExpansion {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            id: &'a str,
            output_limit: usize,
            depth_limit: usize,
            emitted: usize,
            truncated: bool,
            issues: &'a [ProductOccurrenceIssue],
        }
        Wire {
            id: &self.id,
            output_limit: self.output_limit,
            depth_limit: self.depth_limit,
            emitted: self.emitted,
            truncated: !self.issues.is_empty(),
            issues: &self.issues,
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum ProductOccurrenceIssue {
    OutputLimit,
    DepthLimit,
    Cycle,
    MalformedDefinition,
    MalformedPlacement,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ProductOccurrenceExpansion {
    pub(crate) output_truncated_at: Option<u32>,
    pub(crate) depth_truncated_at: Option<u32>,
    pub(crate) cyclic_sequences: Vec<u32>,
    pub(crate) malformed_definition_sequences: Vec<u32>,
    pub(crate) malformed_placement_sequences: Vec<u32>,
}

pub(crate) struct AmbiguousParameterBoundary {
    pub(crate) sequence: u32,
    pub(crate) ambiguity: ParameterBoundaryAmbiguity,
}

pub(crate) enum ParameterBoundaryAmbiguity {
    EquallyValid(usize),
    Structural(usize),
}

/// The admitted value grid of one Type 422 attribute-table instance.
///
/// `values` holds exactly `rows * values_per_row` tokens of the instance
/// record's primary parameters.
struct AttributeTableRows<'a> {
    values: &'a [crate::parameter::Token],
    values_per_row: std::num::NonZeroUsize,
}

/// The value grid one Type 422 attribute-table instance states.
///
/// Every count on this route is read from the file: the attribute count and
/// the per-attribute value counts from the Type 322 definition record, the row
/// count from the instance record itself. A count the record does not state,
/// states as a negative integer, a real or a string, or states past what the
/// record holds is refused by name, never read as a zero count standing for an
/// empty table. `Ok(None)` states the two tables the format itself says hold no
/// value: one that resolves to no attribute-table definition, and one whose
/// attributes together state no value.
fn attribute_table_rows<'a>(
    form: i64,
    record: &'a ParameterRecord,
    instance_end: usize,
    definition: Option<(&ParameterRecord, usize)>,
) -> Result<Option<AttributeTableRows<'a>>, UnstatableAttributeTable> {
    let Some((definition_record, definition_end)) = definition else {
        return Ok(None);
    };
    let values_per_row = attribute_table::values_per_row(definition_record, definition_end)?;
    let Some(values_per_row) = std::num::NonZeroUsize::new(values_per_row) else {
        return Ok(None);
    };
    let values =
        attribute_table::instance_values(record, form, values_per_row.get(), instance_end)?;
    Ok(Some(AttributeTableRows {
        values: record.tokens().get(values).unwrap_or(&[]),
        values_per_row,
    }))
}

fn resolve_named(
    resolver: &ParameterResolver<'_>,
    source: u32,
    index: usize,
    raw_pointer: Option<impl Into<Pointer>>,
    label: ExpectationLabel,
    accepts: impl FnOnce(&DirectoryEntry) -> bool,
) -> Option<u32> {
    resolver.resolve(
        source,
        index,
        raw_pointer?,
        ReferenceExpectation::Named(label),
        accepts,
    )
}

#[derive(Default)]
struct OverdeclaredCounts(BTreeMap<u32, OverdeclaredCount>);

impl OverdeclaredCounts {
    /// The number of items of `list` before `end`, or none where the count is
    /// not readable or the record does not hold the items.
    fn held(
        &mut self,
        sequence: u32,
        record: Option<&ParameterRecord>,
        end: usize,
        list: CountedList,
    ) -> Option<usize> {
        match record?.counted(list, end) {
            DefaultTailCount::Held(count) => Some(count),
            DefaultTailCount::Overdeclared(count) => {
                self.charge(sequence, count);
                None
            }
            DefaultTailCount::Unreadable => None,
        }
    }

    fn counted(
        &mut self,
        sequence: u32,
        record: Option<&ParameterRecord>,
        end: usize,
        list: CountedList,
    ) -> usize {
        self.held(sequence, record, end, list).unwrap_or_default()
    }

    /// The number of items of `list` in one item of an outer list. A record
    /// that ends before the count holds only the outer items before it.
    fn nested(
        &mut self,
        sequence: u32,
        record: &ParameterRecord,
        end: usize,
        list: CountedList,
        outer: OverdeclaredCount,
    ) -> Option<usize> {
        if list.count >= end {
            self.charge(sequence, outer);
            return None;
        }
        self.held(sequence, Some(record), end, list)
    }

    /// The declared number of one-field items where `present` fields hold them.
    fn within(&mut self, sequence: u32, declared: Option<usize>, present: usize) -> Option<usize> {
        let declared = declared?;
        if declared > present {
            self.charge(sequence, OverdeclaredCount { declared, present });
            return None;
        }
        Some(declared)
    }

    fn charge(&mut self, sequence: u32, count: OverdeclaredCount) {
        self.0.entry(sequence).or_insert(count);
    }

    fn charge_short(&mut self, sequence: u32) -> impl FnMut(usize, usize) + '_ {
        move |declared, present| self.charge(sequence, OverdeclaredCount { declared, present })
    }
}

pub(crate) struct NativeStoreResult {
    pub(crate) occurrence_expansion: ProductOccurrenceExpansion,
    pub(crate) ambiguous_parameter_boundaries: Vec<AmbiguousParameterBoundary>,
    pub(crate) overdeclared_counts: BTreeMap<u32, OverdeclaredCount>,
    pub(crate) unstatable_attribute_tables: BTreeMap<u32, UnstatableAttributeTable>,
}

#[derive(Debug, Clone, PartialEq)]
struct NativeView {
    id: String,
    source_entity: String,
    view_number: Option<i64>,
    scale: Option<f64>,
    geometry: ViewGeometry,
}

#[derive(Debug, Clone, PartialEq)]
enum ViewGeometry {
    Orthographic {
        model_to_view: Option<String>,
        clipping_planes: Vec<Option<String>>,
    },
    Perspective(Box<PerspectiveViewGeometry>),
}

#[derive(Debug, Clone, PartialEq)]
struct PerspectiveViewGeometry {
    view_plane_normal: [Option<f64>; 3],
    view_reference_point: [Option<f64>; 3],
    center_of_projection: [Option<f64>; 3],
    view_up: [Option<f64>; 3],
    view_plane_distance: Option<f64>,
    clipping_window: [Option<f64>; 4],
    depth_clipping: Option<i64>,
    depth_range: [Option<f64>; 2],
}

impl ViewGeometry {
    fn projection(&self) -> ViewProjection {
        match self {
            Self::Orthographic { .. } => ViewProjection::OrthographicParallel,
            Self::Perspective(_) => ViewProjection::Perspective,
        }
    }
}

impl Serialize for NativeView {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct OrthographicWire<'a> {
            id: &'a str,
            source_entity: &'a str,
            form: i64,
            projection: ViewProjection,
            view_number: Option<i64>,
            scale: Option<f64>,
            model_to_view: &'a Option<String>,
            clipping_planes: &'a [Option<String>],
            view_plane_normal: Option<[Option<f64>; 3]>,
            view_reference_point: Option<[Option<f64>; 3]>,
            center_of_projection: Option<[Option<f64>; 3]>,
            view_up: Option<[Option<f64>; 3]>,
            view_plane_distance: Option<f64>,
            clipping_window: Option<[Option<f64>; 4]>,
            depth_clipping: Option<i64>,
            depth_range: Option<[Option<f64>; 2]>,
        }
        #[derive(Serialize)]
        struct PerspectiveWire<'a> {
            id: &'a str,
            source_entity: &'a str,
            form: i64,
            projection: ViewProjection,
            view_number: Option<i64>,
            scale: Option<f64>,
            model_to_view: Option<&'a str>,
            clipping_planes: &'a [Option<String>],
            view_plane_normal: [Option<f64>; 3],
            view_reference_point: [Option<f64>; 3],
            center_of_projection: [Option<f64>; 3],
            view_up: [Option<f64>; 3],
            view_plane_distance: Option<f64>,
            clipping_window: [Option<f64>; 4],
            depth_clipping: Option<i64>,
            depth_range: [Option<f64>; 2],
        }
        let projection = self.geometry.projection();
        match &self.geometry {
            ViewGeometry::Orthographic {
                model_to_view,
                clipping_planes,
            } => OrthographicWire {
                id: &self.id,
                source_entity: &self.source_entity,
                form: projection.form(),
                projection,
                view_number: self.view_number,
                scale: self.scale,
                model_to_view,
                clipping_planes,
                view_plane_normal: None,
                view_reference_point: None,
                center_of_projection: None,
                view_up: None,
                view_plane_distance: None,
                clipping_window: None,
                depth_clipping: None,
                depth_range: None,
            }
            .serialize(serializer),
            ViewGeometry::Perspective(geometry) => PerspectiveWire {
                id: &self.id,
                source_entity: &self.source_entity,
                form: projection.form(),
                projection,
                view_number: self.view_number,
                scale: self.scale,
                model_to_view: None,
                clipping_planes: &[],
                view_plane_normal: geometry.view_plane_normal,
                view_reference_point: geometry.view_reference_point,
                center_of_projection: geometry.center_of_projection,
                view_up: geometry.view_up,
                view_plane_distance: geometry.view_plane_distance,
                clipping_window: geometry.clipping_window,
                depth_clipping: geometry.depth_clipping,
                depth_range: geometry.depth_range,
            }
            .serialize(serializer),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeViewDisplay {
    view: Option<String>,
    #[serde(flatten)]
    style: ViewDisplayStyle,
}

#[derive(Debug, Clone, PartialEq)]
enum ViewDisplayStyle {
    Inherited,
    Overrides {
        line_font: Option<i64>,
        line_font_definition: Option<String>,
        color: Option<i64>,
        line_weight: Option<i64>,
    },
}

impl Serialize for ViewDisplayStyle {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            line_font: Option<i64>,
            line_font_definition: Option<&'a str>,
            color: Option<i64>,
            line_weight: Option<i64>,
        }
        let wire = match self {
            Self::Inherited => Wire {
                line_font: None,
                line_font_definition: None,
                color: None,
                line_weight: None,
            },
            Self::Overrides {
                line_font,
                line_font_definition,
                color,
                line_weight,
            } => Wire {
                line_font: *line_font,
                line_font_definition: line_font_definition.as_deref(),
                color: *color,
                line_weight: *line_weight,
            },
        };
        wire.serialize(serializer)
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeViewVisibility {
    id: String,
    source_entity: String,
    form: i64,
    declared_view_count: Option<i64>,
    displays: Vec<NativeViewDisplay>,
    declared_entity_count: Option<i64>,
    entities: Vec<Option<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeSegmentDisplay {
    view: Option<String>,
    breakpoint: Option<f64>,
    display_flag: Option<i64>,
    color: TokenValue,
    line_font: TokenValue,
    line_weight: TokenValue,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeSegmentedVisibility {
    id: String,
    source_entity: String,
    declared_block_count: Option<i64>,
    blocks: Vec<NativeSegmentDisplay>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeDrawingView {
    view: Option<String>,
    origin: [Option<f64>; 2],
    rotation: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
struct NativeDrawing {
    id: String,
    source_entity: String,
    form: i64,
    declared_view_count: Option<i64>,
    views: Vec<NativeDrawingView>,
    declared_annotation_count: Option<i64>,
    annotations: Vec<Option<String>>,
    name_property: Option<String>,
    name: Option<NativeBytes<Vec<u8>>>,
    size: Option<[Option<f64>; 2]>,
    units_flag: Option<i64>,
    units_name: Option<NativeBytes<Vec<u8>>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    ambiguous_property_forms: Vec<i64>,
}

#[derive(Clone)]
struct OccurrenceDefinition {
    members: Vec<u32>,
    transform: Option<Transform>,
}

struct NativeEntity<'a> {
    id: String,
    directory_sequence: u32,
    entity_type: i64,
    form: i64,
    parameter_start: i64,
    parameter_line_count: i64,
    structure: i64,
    line_font: Option<i64>,
    level: Option<i64>,
    view: Option<i64>,
    transform: i64,
    label_display: Option<i64>,
    status: SourceStatus,
    line_weight: Option<i64>,
    color: Option<i64>,
    reserved: [NativeBytes<[u8; 8]>; 2],
    label: NativeBytes<[u8; 8]>,
    subscript: Option<i64>,
    parameter_record: Option<&'a ParameterRecord>,
    association_links: Vec<DirectoryId>,
    property_links: Vec<DirectoryId>,
    links: Vec<DirectoryId>,
    references: Vec<ReferenceEdge>,
}

impl Serialize for NativeEntity<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        struct Wire<'a> {
            id: &'a str,
            association_links: &'a [DirectoryId],
            blank_status: u8,
            color: Option<i64>,
            comment: NativeBytes<&'a [u8]>,
            directory_sequence: u32,
            entity_type: i64,
            form: i64,
            hierarchy_status: u8,
            label: &'a NativeBytes<[u8; 8]>,
            label_display: Option<i64>,
            level: Option<i64>,
            line_font: Option<i64>,
            line_weight: Option<i64>,
            links: &'a [DirectoryId],
            parameter_bytes: NativeBytes<&'a [u8]>,
            parameter_line_count: i64,
            parameter_line_end: Option<u32>,
            parameter_line_start: Option<u32>,
            parameter_start: i64,
            property_links: &'a [DirectoryId],
            references: &'a [ReferenceEdge],
            reserved: &'a [NativeBytes<[u8; 8]>; 2],
            structure: i64,
            subordinate_status: u8,
            subscript: Option<i64>,
            transform: i64,
            use_flag: u8,
            view: Option<i64>,
        }
        let record = self.parameter_record;
        let [blank_status, subordinate_status, use_flag, hierarchy_status] = self.status.codes();
        Wire {
            id: &self.id,
            association_links: &self.association_links,
            blank_status,
            color: self.color,
            comment: NativeBytes::from(record.map_or(&[][..], |record| record.comment.as_slice())),
            directory_sequence: self.directory_sequence,
            entity_type: self.entity_type,
            form: self.form,
            hierarchy_status,
            label: &self.label,
            label_display: self.label_display,
            level: self.level,
            line_font: self.line_font,
            line_weight: self.line_weight,
            links: &self.links,
            parameter_bytes: NativeBytes::from(
                record.map_or(&[][..], |record| record.bytes.as_slice()),
            ),
            parameter_line_count: self.parameter_line_count,
            parameter_line_end: record.map(|record| record.line_range.end),
            parameter_line_start: record.map(|record| record.line_range.start),
            parameter_start: self.parameter_start,
            property_links: &self.property_links,
            references: &self.references,
            reserved: &self.reserved,
            structure: self.structure,
            subordinate_status,
            subscript: self.subscript,
            transform: self.transform,
            use_flag,
            view: self.view,
        }
        .serialize(serializer)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
struct NativeMacroDefinition {
    id: String,
    source_entity: String,
    defined_entity_type: i64,
    macro_statement: NativeBytes<Vec<u8>>,
    language_statements: Vec<NativeBytes<Vec<u8>>>,
    end_statement: NativeBytes<Vec<u8>>,
}

#[derive(Serialize)]
struct NativeMacroInstance<'a> {
    id: String,
    source_entity: String,
    entity_type: i64,
    form: i64,
    macro_definition: Option<String>,
    macro_library: Option<String>,
    parameters: &'a [Token],
}

fn binary_integer(value: Option<i64>) -> Option<bool> {
    match value? {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

struct OccurrenceExpansion<'a, 'ctx> {
    entries: &'a crate::directory::SeqIndex<&'a DirectoryEntry>,
    records: &'a BTreeMap<u32, &'a ParameterRecord>,
    definitions: &'a BTreeMap<u32, OccurrenceDefinition>,
    neutral_links: &'a BTreeMap<u32, Vec<String>>,
    matrices: MatrixContext,
    output_limit: usize,
    depth_limit: usize,
    ctx: &'a DecodeContext<'ctx>,
}

impl OccurrenceExpansion<'_, '_> {
    fn expand(
        &self,
        instance_sequence: u32,
        parent: Transform,
        path: &mut Vec<u32>,
        occurrences: &mut Vec<NativeProductOccurrence>,
        depth_truncated_at: &mut Option<u32>,
        malformed_placement_sequences: &mut std::collections::BTreeSet<u32>,
    ) -> Result<Option<u32>, CodecError> {
        let _depth = self.ctx.enter_nested("iges_product_occurrence")?;
        if occurrences.len() >= self.output_limit {
            return Ok(Some(instance_sequence));
        }
        if path.len() >= self.depth_limit {
            if depth_truncated_at.is_none() {
                *depth_truncated_at = Some(instance_sequence);
            }
            return Ok(None);
        }
        if path.contains(&instance_sequence) {
            return Ok(None);
        }
        let (Some(instance), Some(record)) = (
            self.entries.get(instance_sequence).copied(),
            self.records.get(&instance_sequence).copied(),
        ) else {
            malformed_placement_sequences.insert(instance_sequence);
            return Ok(None);
        };
        let (definition_sequence, local) = match placement_affine(
            instance,
            record,
            self.entries,
            self.records,
            self.matrices,
            self.ctx,
        ) {
            Ok(placement) => placement,
            Err(error) => {
                error.non_resource()?;
                malformed_placement_sequences.insert(instance_sequence);
                return Ok(None);
            }
        };
        let Some(definition) = self.definitions.get(&definition_sequence) else {
            malformed_placement_sequences.insert(instance_sequence);
            return Ok(None);
        };
        let Some(definition_transform) = definition.transform else {
            malformed_placement_sequences.insert(instance_sequence);
            return Ok(None);
        };
        let Ok(definition_world) = parent
            .compose(local)
            .and_then(|world| world.compose(definition_transform))
        else {
            malformed_placement_sequences.insert(instance_sequence);
            return Ok(None);
        };

        path.push(instance_sequence);

        occurrences.push(NativeProductOccurrence::new(
            path,
            None,
            instance_sequence,
            definition_sequence,
            Vec::new(),
            (local.affine_rows(), definition_world.affine_rows()),
        ));
        for member in &definition.members {
            if occurrences.len() >= self.output_limit {
                path.pop();
                return Ok(Some(instance_sequence));
            }
            if self
                .entries
                .get(*member)
                .is_some_and(|entry| matches!(entry.entity_type, 408 | 420))
            {
                if let Some(source_sequence) = self.expand(
                    *member,
                    definition_world,
                    path,
                    occurrences,
                    depth_truncated_at,
                    malformed_placement_sequences,
                )? {
                    path.pop();
                    return Ok(Some(source_sequence));
                }
                continue;
            }
            let Some(member_entry) = self.entries.get(*member).copied() else {
                malformed_placement_sequences.insert(instance_sequence);
                continue;
            };
            let member_local = match entry_transform(
                member_entry,
                self.entries,
                self.records,
                self.matrices,
                self.ctx,
            ) {
                Ok(transform) => transform,
                Err(error) => {
                    error.non_resource()?;
                    malformed_placement_sequences.insert(*member);
                    continue;
                }
            };
            let Ok(member_world) = definition_world.compose(member_local) else {
                malformed_placement_sequences.insert(*member);
                continue;
            };

            let neutral_links = self.neutral_links.get(member).cloned().unwrap_or_default();
            occurrences.push(NativeProductOccurrence::new(
                path,
                Some(*member),
                instance_sequence,
                definition_sequence,
                neutral_links,
                (member_local.affine_rows(), member_world.affine_rows()),
            ));
        }
        path.pop();
        Ok(None)
    }
}

fn native_directory_ids(sequences: impl IntoIterator<Item = u32>) -> Vec<DirectoryId> {
    sequences.into_iter().map(DirectoryId).collect()
}

fn native_entity_ids(sequences: impl IntoIterator<Item = u32>) -> Vec<String> {
    let mut ids = Vec::new();
    for sequence in sequences {
        ids.push(directory_entity(sequence));
    }
    ids
}

fn push_occurrence_neutral_link(links: &mut BTreeMap<u32, Vec<String>>, sequence: u32, id: &str) {
    links.entry(sequence).or_default();
    if let Some(group) = links.get_mut(&sequence) {
        group.push(id.to_string());
    }
}

struct ColonsAsUnderscores<'a>(&'a str);

impl std::fmt::Display for ColonsAsUnderscores<'_> {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write_separated(formatter, self.0.split(':'), "_", |formatter, part| {
            formatter.write_str(part)
        })
    }
}

const SERIALIZE_CHUNK: usize = 1024;

fn collect_native_items<I, T>(
    entries: I,
    mut build: impl FnMut(I::Item) -> Result<T, CodecError>,
) -> Result<Vec<T>, CodecError>
where
    I: Iterator + Clone,
{
    let mut values = Vec::new();
    for entry in entries {
        values.push(build(entry)?);
    }
    Ok(values)
}

fn native_cards<'a>(scan: &'a CardScan<'_>) -> Vec<NativeCard<'a>> {
    scan.lines
        .iter()
        .enumerate()
        .filter(|(_, line)| {
            !matches!(
                line,
                ScannedLine::Card {
                    section: Section::Directory | Section::Parameter,
                    ..
                }
            )
        })
        .map(|(index, line)| NativeCard { index, line })
        .collect()
}

struct NativeInputIndexes<'a> {
    cards: Vec<NativeCard<'a>>,
    by_directory: BTreeMap<u32, &'a ParameterRecord>,
    entries: crate::directory::SeqIndex<&'a DirectoryEntry>,
}

fn index_native_inputs<'a>(
    scan: &'a CardScan<'_>,
    directory: &'a [DirectoryEntry],
    parameters: &'a [ParameterRecord],
) -> NativeInputIndexes<'a> {
    let cards = native_cards(scan);
    let by_directory = crate::parameter::by_directory(parameters);
    let entries = crate::directory::seq_index(directory);
    NativeInputIndexes {
        cards,
        by_directory,
        entries,
    }
}

#[derive(Clone, Copy)]
pub(crate) struct NativeStoreInputs<'a, 'b> {
    pub(crate) scan: &'a CardScan<'b>,
    pub(crate) directory: &'a [DirectoryEntry],
    pub(crate) parameters: &'a [ParameterRecord],
    pub(crate) trailing: &'a TrailingPointers,
    pub(crate) structure_admitted: Option<&'a crate::entities::geometry::Projection>,
    pub(crate) sequences: &'a crate::entities::geometry::SourceSequences,
    pub(crate) boundary_vertex_derivations: &'a [BoundaryVertexDerivation],
}

pub(crate) fn store_physical_cards(
    ir: &mut CadIr,
    scan: &CardScan<'_>,
    ctx: &DecodeContext<'_>,
    token: NativeToken,
) -> Result<NativeStoreResult, CodecError> {
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(scan.lines.len()),
        "iges_native_entities",
    )?;
    if delivers_native_arenas(ctx) {
        ir.native
            .own_mut(token)
            .set_arena_from(ctx, "cards", native_cards(scan))?;
    }
    Ok(NativeStoreResult {
        occurrence_expansion: ProductOccurrenceExpansion {
            output_truncated_at: None,
            depth_truncated_at: None,
            cyclic_sequences: Vec::new(),
            malformed_definition_sequences: Vec::new(),
            malformed_placement_sequences: Vec::new(),
        },
        ambiguous_parameter_boundaries: Vec::new(),
        overdeclared_counts: BTreeMap::new(),
        unstatable_attribute_tables: BTreeMap::new(),
    })
}

const NATIVE_ITEM_CHUNK: usize = 512;

pub(crate) fn store(
    ir: &mut CadIr,
    inputs: NativeStoreInputs<'_, '_>,
    references: &mut BTreeMap<u32, Vec<ReferenceEdge>>,
    global: &ResolvedGlobal,
    limits: ProductOccurrenceLimits,
    ctx: &DecodeContext<'_>,
    token: NativeToken,
) -> Result<NativeStoreResult, CodecError> {
    let NativeStoreInputs {
        scan,
        directory,
        parameters,
        trailing,
        structure_admitted,
        sequences,
        boundary_vertex_derivations,
    } = inputs;
    let trailing_pointer_analysis = &trailing.analysis;
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(scan.lines.len()),
        "iges_native_entities",
    )?;
    let NativeInputIndexes {
        cards,
        by_directory,
        entries,
    } = index_native_inputs(scan, directory, parameters);
    let mut macro_definitions = Vec::new();
    for entry in directory.iter().filter(|entry| entry.entity_type == 306) {
        let Some(record) = by_directory.get(&entry.sequence).copied() else {
            continue;
        };
        let data = match crate::parameter::macro_parameter_data(
            &record.bytes,
            global.parameter_delimiter,
            global.record_delimiter,
        ) {
            Ok(data) => data,
            Err(MacroDataError::Defect(_, _)) => continue,
            Err(MacroDataError::Error(error)) => return Err(error),
        };
        let Some(first) = data.statement_spans.first() else {
            continue;
        };
        let Some(last) = data.statement_spans.last() else {
            continue;
        };
        let Some(language_end) = data.statement_spans.len().checked_sub(1) else {
            continue;
        };
        let Some(language_spans) = data.statement_spans.get(1..language_end) else {
            continue;
        };
        let mut language_statements = Vec::new();
        for span in language_spans {
            language_statements.push(NativeBytes::from(record.bytes[span.clone()].to_vec()));
        }

        macro_definitions.push(NativeMacroDefinition {
            id: format!("iges:native:macro-definition#D{}", entry.sequence),
            source_entity: directory_entity(entry.sequence),
            defined_entity_type: data.defined_entity_type,
            macro_statement: NativeBytes::from(record.bytes[first.clone()].to_vec()),
            language_statements: (language_statements).into_iter().collect(),
            end_statement: NativeBytes::from(record.bytes[last.clone()].to_vec()),
        });
    }
    let mut macro_instances = Vec::new();
    for entry in directory
        .iter()
        .filter(|entry| crate::profile::macro_instance_type(entry.entity_type))
    {
        let Some(record) = by_directory.get(&entry.sequence).copied() else {
            continue;
        };

        let structure_sequence =
            crate::graph::resolved_structure_sequence(references, entry.sequence);
        let macro_definition = structure_sequence
            .filter(|sequence| {
                entries
                    .get(*sequence)
                    .is_some_and(|target| target.entity_type == 306)
            })
            .map(directory_entity);
        let macro_library = structure_sequence
            .filter(|sequence| {
                entries
                    .get(*sequence)
                    .is_some_and(|target| target.entity_type == 416)
            })
            .map(directory_entity);
        macro_instances.push(NativeMacroInstance {
            id: format!("iges:native:macro-instance#D{}", entry.sequence),
            source_entity: directory_entity(entry.sequence),
            entity_type: entry.entity_type,
            form: entry.form,
            macro_definition,
            macro_library,
            parameters: record.tokens().get(1..).unwrap_or(&[]),
        });
    }
    let clamped_primary_end = |sequence: u32, record: &ParameterRecord| {
        trailing_groups(trailing_pointer_analysis, sequence)
            .map_or(record.parameter_end(), |groups| groups.token_start)
            .min(
                crate::parameter::entity_primary_end_for_global_table(
                    record,
                    &entries,
                    global.global_table(),
                )
                .unwrap_or(record.parameter_end()),
            )
    };
    let parameter_resolver = ParameterResolver::new(directory);
    let mut overdeclared_counts = OverdeclaredCounts::default();
    let mut unstatable_attribute_tables = BTreeMap::new();
    let mut required_back_pointer_members = std::collections::BTreeSet::new();
    for group in directory
        .iter()
        .filter(|entry| entry.entity_type == 402 && matches!(entry.form, 1 | 14))
    {
        let record = by_directory.get(&group.sequence).copied();
        let count = record
            .and_then(|record| {
                record.count_with_stride_before(1, 1, clamped_primary_end(group.sequence, record))
            })
            .unwrap_or_default();
        for index in 0..count {
            if let Some(sequence) = field_at(2_usize, index)
                .zip(record)
                .and_then(|(token_index, record)| record.integer(token_index))
                .and_then(stated_sequence)
                .filter(|sequence| entries.contains_key(*sequence))
            {
                required_back_pointer_members.insert(sequence);
            }
        }
    }
    let mut ambiguous_parameter_boundaries = Vec::new();
    for sequence in by_directory.keys() {
        let Some(analysis) = trailing_pointer_analysis.get(sequence) else {
            continue;
        };
        let TrailingPointerAnalysis::Ambiguous { candidates, valid } = analysis else {
            continue;
        };
        let ambiguity = if *valid > 1 {
            ParameterBoundaryAmbiguity::EquallyValid(*valid)
        } else if required_back_pointer_members.contains(sequence) && *candidates > 1 {
            ParameterBoundaryAmbiguity::Structural(*candidates)
        } else {
            continue;
        };

        ambiguous_parameter_boundaries.push(AmbiguousParameterBoundary {
            sequence: *sequence,
            ambiguity,
        });
    }
    ctx.charge_entities(
        cadmpeg_core::decode::u64_from_index(directory.len()),
        "iges_native_entities",
    )?;
    let resolver_directory = parameter_resolver.directory();
    let build_entity =
        |entry: &DirectoryEntry| -> Result<(NativeEntity<'_>, Vec<ReferenceEdge>), CodecError> {
            let parameters = by_directory.get(&entry.sequence).copied();
            let trailing = trailing_groups(trailing_pointer_analysis, entry.sequence);
            let invalid_trailing = (trailing.is_none()
                && required_back_pointer_members.contains(&entry.sequence))
            .then(|| {
                trailing_pointer_analysis
                    .get(&entry.sequence)
                    .and_then(|analysis| match analysis {
                        TrailingPointerAnalysis::SingleInvalid(groups) => Some(groups),
                        _ => None,
                    })
            })
            .flatten();
            let mut entry_edges = Vec::new();
            if let Some(groups) = trailing {
                let assoc_start = field_at(groups.token_start, 1).ok_or_else(|| {
                    CodecError::malformed("IGES association pointer index overflow")
                })?;
                for (index, sequence) in groups.associations().iter().enumerate() {
                    let token_index = field_at(assoc_start, index).ok_or_else(|| {
                        CodecError::malformed("IGES association pointer index overflow")
                    })?;
                    if let Some(edge) = ParameterResolver::classify_any_of(
                        resolver_directory,
                        token_index,
                        i64::from(*sequence),
                        (212, 312, &[402]),
                    ) {
                        entry_edges.push(edge);
                    }
                }
                let prop_start = field_at(groups.token_start, groups.associations().len())
                    .and_then(|start| field_at(start, 2))
                    .ok_or_else(|| CodecError::malformed("IGES property pointer index overflow"))?;
                for (index, sequence) in groups.properties().iter().enumerate() {
                    let token_index = field_at(prop_start, index).ok_or_else(|| {
                        CodecError::malformed("IGES property pointer index overflow")
                    })?;
                    if let Some(edge) = ParameterResolver::classify_any_of(
                        resolver_directory,
                        token_index,
                        i64::from(*sequence),
                        (316, 322, &[406, 422]),
                    ) {
                        entry_edges.push(edge);
                    }
                }
            } else if let Some(groups) = invalid_trailing {
                for pointer in &groups.association_pointers {
                    if let Some(edge) = ParameterResolver::classify_any_of(
                        resolver_directory,
                        pointer.token_index,
                        pointer.raw_pointer,
                        (212, 312, &[402]),
                    ) {
                        entry_edges.push(edge);
                    }
                }
                for pointer in &groups.property_pointers {
                    if let Some(edge) = ParameterResolver::classify_any_of(
                        resolver_directory,
                        pointer.token_index,
                        pointer.raw_pointer,
                        (316, 322, &[406, 422]),
                    ) {
                        entry_edges.push(edge);
                    }
                }
            }
            let association_links = native_directory_ids(
                trailing
                    .into_iter()
                    .flat_map(ResolvedGroups::associations)
                    .copied(),
            );
            let property_links = native_directory_ids(
                trailing
                    .into_iter()
                    .flat_map(ResolvedGroups::properties)
                    .copied(),
            );
            let entity = NativeEntity {
                id: directory_entity(entry.sequence),
                directory_sequence: entry.sequence,
                entity_type: entry.entity_type,
                form: entry.form,
                parameter_start: entry.parameter_start,
                parameter_line_count: entry.parameter_line_count,
                structure: entry.structure,
                line_font: entry.line_font,
                level: entry.level,
                view: entry.view,
                transform: entry.transform,
                label_display: entry.label_display,
                status: entry.status,
                line_weight: entry.line_weight,
                color: entry.color,
                reserved: entry.reserved.map(NativeBytes::from),
                label: NativeBytes::from(entry.label),
                subscript: entry.subscript,
                parameter_record: parameters,
                association_links,
                property_links,
                links: Vec::new(),
                references: Vec::new(),
            };
            Ok((entity, entry_edges))
        };
    let native_schedule =
        Schedule::at_once(cadmpeg_core::parallelism()).when(directory.len() >= 1024);
    let built = native_schedule.map_chunks(directory, NATIVE_ITEM_CHUNK, build_entity);
    let mut entities = Vec::new();
    for item in built {
        let (entity, entry_edges) = item?;
        parameter_resolver.push_edges(entity.directory_sequence, entry_edges);
        entities.push(entity);
    }
    let directions = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 123 && entry.form == 0),
        |entry| {
            let parameters = by_directory.get(&entry.sequence).copied();
            Ok(NativeDirection {
                id: format!("iges:native:direction#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                components: (1..=3_usize)
                    .map(|index| parameters.and_then(|record| record.number(index)))
                    .collect(),
                physically_dependent: entry.status.is_physically_dependent(),
                has_transform: entry.transform != 0,
            })
        },
    )?;
    let flashes = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 125 && matches!(entry.form, 0..=4)),
        |entry| {
            let parameters = by_directory.get(&entry.sequence).copied();
            let reference_entity = parameters
                .and_then(|record| record.integer_or(6, 0))
                .and_then(|sequence| parameter_resolver.resolve_any(entry.sequence, 6, sequence))
                .map(directory_entity);
            Ok(NativeFlash {
                id: format!("iges:native:flash#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                form: entry.form,
                reference_point: [
                    parameters.and_then(|record| record.number(1)),
                    parameters.and_then(|record| record.number(2)),
                ],
                dimension_1: parameters.and_then(|record| record.number_or(3, 0.0)),
                dimension_2: parameters.and_then(|record| record.number_or(4, 0.0)),
                rotation: parameters.and_then(|record| record.number_or(5, 0.0)),
                reference_entity,
            })
        },
    )?;
    let transforms = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 124 && matches!(entry.form, 0 | 1 | 10 | 11 | 12)),
        |entry| {
            let parameters = by_directory.get(&entry.sequence).copied();
            Ok(NativeTransformation {
                id: format!("iges:native:transformation#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                form: entry.form,
                coefficients: (1..=12_usize)
                    .map(|index| parameters.and_then(|record| record.number(index)))
                    .collect(),
                parent: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    let copious_data = collect_native_items(
        directory.iter().filter(|entry| entry.entity_type == 106),
        |entry| {
            let parameters = by_directory.get(&entry.sequence).copied();
            let interpretation = parameters.and_then(|record| record.integer(1));
            let declared_tuple_count = parameters.and_then(|record| record.integer(2));
            let layout = copious_tuple_layout(entry.form, interpretation);
            let common_z = (layout == Some((4, 2)))
                .then(|| parameters.and_then(|record| record.number(3)))
                .flatten();
            let tuples = match (layout, parameters) {
                (Some((start, width)), Some(record)) => {
                    let end = clamped_primary_end(entry.sequence, record);
                    let count = overdeclared_counts.counted(
                        entry.sequence,
                        Some(record),
                        end,
                        CountedList::after(2, width).at(start),
                    );
                    (0..count)
                        .map(|tuple| {
                            (0..width)
                                .map(|component| {
                                    tuple
                                        .checked_mul(width)
                                        .and_then(|offset| offset.checked_add(start))
                                        .and_then(|offset| offset.checked_add(component))
                                        .and_then(|index| record.number(index))
                                })
                                .collect::<Vec<_>>()
                        })
                        .collect()
                }
                _ => Vec::new(),
            };
            Ok(NativeCopiousData {
                id: format!("iges:native:copious-data#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                form: entry.form,
                interpretation,
                declared_tuple_count,
                common_z,
                tuples,
            })
        },
    )?;
    let colors = collect_native_items(
        directory
            .iter()
            .filter(|entry| color_definition_type(entry.entity_type, entry.form)),
        |entry| {
            let parameters = by_directory.get(&entry.sequence).copied();
            Ok(NativeColorDefinition {
                id: format!("iges:presentation:color#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                red_percent: parameters.and_then(|record| record.number(1)),
                green_percent: parameters.and_then(|record| record.number(2)),
                blue_percent: parameters.and_then(|record| record.number(3)),
                name: parameters
                    .and_then(|record| record.string(4))
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                fallback_color_number: entry.color,
            })
        },
    )?;
    let build_display_attributes = |entry: &DirectoryEntry| NativeDisplayAttributes {
        id: format!("iges:presentation:display-attributes#D{}", entry.sequence),
        source_entity: directory_entity(entry.sequence),
        visible: entry.status.is_visible(),
        line_font: resolve_display_ref(
            references,
            entry.sequence,
            entry.line_font,
            ReferenceKind::LineFont,
            "line-font",
        ),
        level: resolve_display_ref(
            references,
            entry.sequence,
            entry.level,
            ReferenceKind::Level,
            "definition-levels",
        ),
        view: entry.view,
        line_weight_number: entry.line_weight,
        line_weight_mm: global.length_context().and_then(|context| {
            entry
                .line_weight
                .and_then(|number| context.line_weight_mm(number))
        }),
        color: resolve_display_ref(
            references,
            entry.sequence,
            entry.color,
            ReferenceKind::Color,
            "color",
        ),
    };
    let mut display_attributes = Vec::new();
    display_attributes.extend(native_schedule.map_chunks(
        directory,
        NATIVE_ITEM_CHUNK,
        build_display_attributes,
    ));
    let line_fonts = collect_native_items(
        directory
            .iter()
            .filter(|entry| line_font_definition_type(entry.entity_type, entry.form)),
        |entry| {
            let parameters = by_directory.get(&entry.sequence).copied();
            Ok(if entry.form == 1 {
                NativeLineFontDefinition::Template {
                    id: format!("iges:presentation:line-font#D{}", entry.sequence),
                    source_entity: directory_entity(entry.sequence),
                    fallback_line_font_number: entry.line_font,
                    tangent_oriented: binary_integer(
                        parameters.and_then(|record| record.integer(1)),
                    ),
                    template: parameters
                        .and_then(|record| record.integer(2))
                        .and_then(|sequence| {
                            parameter_resolver.resolve_type(entry.sequence, 2, sequence, 308, &[0])
                        })
                        .map(directory_entity),
                    spacing: parameters.and_then(|record| record.number(3)),
                    scale: parameters.and_then(|record| record.number(4)),
                }
            } else {
                let pattern_end = parameters
                    .map(|record| clamped_primary_end(entry.sequence, record))
                    .map_or(0, |end| if end >= 1 { end.abs_diff(1) } else { 0 });
                let count = overdeclared_counts.counted(
                    entry.sequence,
                    parameters,
                    pattern_end,
                    CountedList::after(1, 1),
                );
                let declared = parameters.and_then(|record| record.integer(1));
                let held = declared.and_then(|value| usize::try_from(value).ok()) == Some(count);
                NativeLineFontDefinition::VisibleBlankPattern {
                    id: format!("iges:presentation:line-font#D{}", entry.sequence),
                    source_entity: directory_entity(entry.sequence),
                    fallback_line_font_number: entry.line_font,
                    segment_count: declared,
                    lengths: (0..count)
                        .map(|index| {
                            field_at(2_usize, index)
                                .zip(parameters)
                                .and_then(|(i, record)| record.number(i))
                        })
                        .collect(),
                    hexadecimal_pattern: held
                        .then(|| {
                            field_at(2_usize, count)
                                .zip(parameters)
                                .and_then(|(i, record)| record.string(i))
                        })
                        .flatten()
                        .map(|bytes| NativeBytes::from(bytes.to_vec())),
                }
            })
        },
    )?;
    let text_templates = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 312 && matches!(entry.form, 0..=1)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let font_code = record.and_then(|record| record.integer(3));
            Ok(NativeTextDisplayTemplate {
                id: format!("iges:presentation:text-template#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                form: entry.form,
                character_box: [
                    record.and_then(|record| record.number(1)),
                    record.and_then(|record| record.number(2)),
                ],
                font_code,
                font_definition: font_code
                    .filter(|value| *value < 0)
                    .and_then(|value| {
                        parameter_resolver.resolve_type(
                            entry.sequence,
                            3,
                            Pointer::Negated(value),
                            310,
                            &[0],
                        )
                    })
                    .map(|sequence| format!("iges:presentation:text-font#D{sequence}")),
                slant_angle: record.and_then(|record| record.number(4)),
                rotation_angle: record.and_then(|record| record.number(5)),
                mirror: record.and_then(|record| record.integer(6)),
                vertical: record.and_then(|record| record.integer(7)),
                origin_or_increment: [
                    record.and_then(|record| record.number(8)),
                    record.and_then(|record| record.number(9)),
                    record.and_then(|record| record.number(10)),
                ],
            })
        },
    )?;
    let text_fonts = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 310 && entry.form == 0),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let count =
                overdeclared_counts.counted(entry.sequence, record, end, CountedList::after(5, 1));
            let supersedes_code = record.and_then(|record| record.integer(3));
            let mut cursor = 6_usize;
            let mut characters = Vec::new();
            let mut malformed = false;
            for _ in 0..count {
                let Some(record) = record else {
                    malformed = true;
                    break;
                };
                let Some(count_index) = cursor.checked_add(3) else {
                    malformed = true;
                    break;
                };
                let declared_motion_count = record.integer(count_index);
                let motion_count = overdeclared_counts.nested(
                    entry.sequence,
                    record,
                    end,
                    CountedList::after(count_index, 3).whole(),
                    OverdeclaredCount {
                        declared: count,
                        present: characters.len(),
                    },
                );
                let Some(motion_count) = motion_count else {
                    malformed = true;
                    break;
                };
                let Some(motions_base) = field_at(cursor, 4) else {
                    malformed = true;
                    break;
                };
                let Some(next) = motion_count
                    .checked_mul(3)
                    .and_then(|width| motions_base.checked_add(width))
                else {
                    malformed = true;
                    break;
                };
                let motions = (0..motion_count)
                    .map(|offset| {
                        let start = stride_at(motions_base, offset, 3_usize).ok_or_else(|| {
                            CodecError::malformed("IGES text font motion index overflow")
                        })?;
                        Ok(NativeGlyphMotion {
                            pen_up: record.integer(start).map(|value| value == 1),
                            point: [
                                field_at(start, 1).and_then(|index| record.integer(index)),
                                field_at(start, 2).and_then(|index| record.integer(index)),
                            ],
                        })
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?;
                characters.push(NativeGlyph {
                    character_code: record.integer(cursor),
                    next_origin: [
                        field_at(cursor, 1).and_then(|index| record.integer(index)),
                        field_at(cursor, 2).and_then(|index| record.integer(index)),
                    ],
                    declared_motion_count,
                    motions,
                });
                cursor = next;
            }
            if malformed {
                characters.clear();
            }
            Ok(NativeTextFontDefinition {
                id: format!("iges:presentation:text-font#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                font_code: record.and_then(|record| record.integer(1)),
                name: record
                    .and_then(|record| record.string(2))
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                supersedes_code,
                supersedes_definition: supersedes_code
                    .filter(|value| *value < 0)
                    .and_then(|value| {
                        parameter_resolver.resolve_type(
                            entry.sequence,
                            3,
                            Pointer::Negated(value),
                            310,
                            &[0],
                        )
                    })
                    .map(|sequence| format!("iges:presentation:text-font#D{sequence}")),
                grid_units_per_text_height: record.and_then(|record| record.integer(4)),
                declared_character_count: record.and_then(|record| record.integer(5)),
                characters,
            })
        },
    )?;
    let definition_levels = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 406 && entry.form == 1),
        |entry| {
            let parameters = by_directory.get(&entry.sequence).copied();
            let end = parameters.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let count = overdeclared_counts.counted(
                entry.sequence,
                parameters,
                end,
                CountedList::after(1, 1),
            );
            Ok(NativeDefinitionLevels {
                id: format!("iges:presentation:definition-levels#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                declared_count: parameters.and_then(|record| record.integer(1)),
                levels: (0..count)
                    .map(|index| {
                        field_at(2_usize, index)
                            .zip(parameters)
                            .and_then(|(i, record)| record.integer(i))
                    })
                    .collect(),
            })
        },
    )?;
    let mut primitive_solids = Vec::new();
    for entry in directory
        .iter()
        .filter(|entry| primitive_solid_type(entry.entity_type))
    {
        let record = by_directory.get(&entry.sequence).copied();
        let number = |index| record.and_then(|record| record.number(index));
        let Some(PrimitiveLayout {
            kind,
            dimension_names,
            origin_start,
            x_axis_start,
            z_axis_start,
            ..
        }) = primitive_layout(entry.entity_type)
        else {
            continue;
        };

        let mut dimensions = BTreeMap::new();
        for (index, name) in dimension_names.iter().enumerate() {
            let key = name.to_string();
            dimensions.insert(key, field_at(index, 1).and_then(number));
        }
        let axis = |start: usize| {
            [
                number(start),
                field_at(start, 1).and_then(number),
                field_at(start, 2).and_then(number),
            ]
        };
        primitive_solids.push(NativePrimitiveSolid {
            id: format!("iges:solid:primitive#D{}", entry.sequence),
            source_entity: directory_entity(entry.sequence),
            kind,
            dimensions,
            origin: axis(origin_start),
            x_axis: x_axis_start.map(axis),
            z_axis: z_axis_start.map(axis),
            transformation: (entry.transform > 0)
                .then(|| format!("iges:native:transformation#D{}", entry.transform)),
        });
    }
    let procedural_solids = collect_native_items(
        directory
            .iter()
            .filter(|entry| matches!(entry.entity_type, 162 | 164)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let number = |index| record.and_then(|record| record.number(index));
            let axis = |start: usize| {
                [
                    number(start),
                    field_at(start, 1).and_then(number),
                    field_at(start, 2).and_then(number),
                ]
            };
            let revolution = entry.entity_type == 162;
            Ok(NativeProceduralSolid {
                id: format!("iges:solid:procedural#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                kind: if revolution {
                    ProceduralSolidKind::Revolution
                } else {
                    ProceduralSolidKind::LinearExtrusion
                },
                form: entry.form,
                profile: resolve_named(
                    &parameter_resolver,
                    entry.sequence,
                    1,
                    record.and_then(|record| record.integer(1)),
                    ExpectationLabel::CurveEntity,
                    |target| {
                        matches!(
                            target.entity_type,
                            100 | 102 | 104 | 106 | 110 | 112 | 126 | 130
                        )
                    },
                )
                .map(directory_entity),
                amount: number(2),
                origin: revolution.then(|| axis(3)),
                direction: axis(if revolution { 6 } else { 3 }),
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    let boolean_trees = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 180 && matches!(entry.form, 0 | 1)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let count =
                overdeclared_counts.counted(entry.sequence, record, end, CountedList::after(1, 1));
            let terms = (0..count)
                .map(|index| {
                    let term_index = field_at(2_usize, index)
                        .ok_or_else(|| CodecError::malformed("IGES boolean tree index overflow"))?;
                    Ok(match record.and_then(|record| record.integer(term_index)) {
                        Some(value) if value < 0 => NativeBooleanTerm::Operand {
                            entity: resolve_named(
                                &parameter_resolver,
                                entry.sequence,
                                term_index,
                                Some(Pointer::Negated(value)),
                                if entry.form == 1 {
                                    ExpectationLabel::ConstructiveSolidOrType186
                                } else {
                                    ExpectationLabel::ConstructiveSolid
                                },
                                |target| boolean_operand_type(entry.form, target.entity_type),
                            )
                            .map(directory_entity),
                            raw: value,
                        },
                        Some(value) => NativeBooleanTerm::Operation { operation: value },
                        None => NativeBooleanTerm::Unreadable,
                    })
                })
                .collect::<Result<Vec<_>, CodecError>>()?;
            Ok(NativeBooleanTree {
                id: format!("iges:solid:boolean-tree#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                form: entry.form,
                declared_length: record.and_then(|record| record.integer(1)),
                terms,
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    let selected_components = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 182 && entry.form == 0),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            Ok(NativeSelectedComponent {
                id: format!("iges:solid:selected-component#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                boolean_tree: record
                    .and_then(|record| record.integer(1))
                    .and_then(|sequence| {
                        parameter_resolver.resolve_type(entry.sequence, 1, sequence, 180, &[0, 1])
                    })
                    .map(|sequence| format!("iges:solid:boolean-tree#D{sequence}")),
                selection_point: [
                    record.and_then(|record| record.number(2)),
                    record.and_then(|record| record.number(3)),
                    record.and_then(|record| record.number(4)),
                ],
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    let solid_assemblies = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 184 && matches!(entry.form, 0 | 1)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let count = overdeclared_counts.counted(
                entry.sequence,
                record,
                end,
                CountedList::after(1, 2).whole(),
            );
            Ok(NativeSolidAssembly {
                id: format!("iges:product:solid-assembly#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                form: entry.form,
                declared_count: record.and_then(|record| record.integer(1)),
                items: (0..count)
                    .map(|index| {
                        let item_index = field_at(2_usize, index).ok_or_else(|| {
                            CodecError::malformed("IGES solid assembly item index overflow")
                        })?;
                        let transform_index = field_at(item_index, count).ok_or_else(|| {
                            CodecError::malformed("IGES solid assembly transform index overflow")
                        })?;
                        Ok(NativeAssemblyItem {
                            item: resolve_named(
                                &parameter_resolver,
                                entry.sequence,
                                item_index,
                                record.and_then(|record| record.integer(item_index)),
                                if entry.form == 1 {
                                    ExpectationLabel::ConstructiveSolidOrType186
                                } else {
                                    ExpectationLabel::ConstructiveSolid
                                },
                                |target| assembly_item_type(entry.form, target.entity_type),
                            )
                            .map(directory_entity),
                            transformation: record
                                .and_then(|record| record.integer(transform_index))
                                .filter(|sequence| *sequence != 0)
                                .and_then(|sequence| {
                                    parameter_resolver.resolve_type(
                                        entry.sequence,
                                        transform_index,
                                        sequence,
                                        124,
                                        &[],
                                    )
                                })
                                .map(|sequence| format!("iges:native:transformation#D{sequence}")),
                        })
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?,
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    // IGES 5.3 §4.49 lays out Type 186 as SHELL at parameter index 1, the
    // orientation flag at 2, the void count N at 3, and one (VOID, VOF) pair
    // per void shell from index 4. §4.147 forbids an MSBO from pointing at a
    // Form 2 open shell, so the outer shell and every void resolve strictly
    // against Type 514 Form 1.
    let manifold_solids = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 186 && entry.form == 0),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let count =
                overdeclared_counts.counted(entry.sequence, record, end, CountedList::after(3, 2));
            let closed_shell = |index: usize| -> Option<String> {
                record
                    .and_then(|record| record.integer(index))
                    .and_then(|sequence| {
                        parameter_resolver.resolve_type(entry.sequence, index, sequence, 514, &[1])
                    })
                    .map(directory_entity)
            };
            Ok(NativeManifoldSolid {
                id: format!("iges:solid:manifold-brep#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                shell: closed_shell(1),
                shell_orientation: record.and_then(|record| record.integer(2)),
                declared_void_count: record.and_then(|record| record.integer(3)),
                voids: (0..count)
                    .map(|index| {
                        let shell_index = stride_at(4_usize, index, 2_usize).ok_or_else(|| {
                            CodecError::malformed("IGES manifold solid void index overflow")
                        })?;
                        let orientation_index = field_at(shell_index, 1).ok_or_else(|| {
                            CodecError::malformed("IGES manifold solid void index overflow")
                        })?;
                        Ok(NativeVoidShell {
                            shell: closed_shell(shell_index),
                            orientation: record
                                .and_then(|record| record.integer(orientation_index)),
                        })
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?,
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    let solid_instances = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 430 && matches!(entry.form, 0 | 1)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            Ok(NativeSolidInstance {
                id: format!("iges:product:solid-instance#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                form: entry.form,
                solid: record
                    .and_then(|record| record.integer(1))
                    .and_then(|sequence| {
                        if entry.form == 1 {
                            parameter_resolver.resolve_type(entry.sequence, 1, sequence, 186, &[])
                        } else {
                            resolve_named(
                                &parameter_resolver,
                                entry.sequence,
                                1,
                                Some(sequence),
                                ExpectationLabel::ConstructiveSolid,
                                |target| solid_instance_target_type(entry.form, target.entity_type),
                            )
                        }
                    })
                    .map(directory_entity),
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    let subfigure_definitions = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 308 && entry.form == 0),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let count =
                overdeclared_counts.counted(entry.sequence, record, end, CountedList::after(3, 1));
            Ok(NativeSubfigureDefinition {
                id: format!("iges:product:subfigure-definition#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                depth: record.and_then(|record| record.integer(1)),
                name: record
                    .and_then(|record| record.string(2))
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                declared_member_count: record.and_then(|record| record.integer(3)),
                members: (0..count)
                    .map(|index| {
                        let member_index = field_at(4_usize, index).ok_or_else(|| {
                            CodecError::malformed("IGES subfigure definition member index overflow")
                        })?;
                        Ok(record
                            .and_then(|record| record.integer(member_index))
                            .and_then(|sequence| {
                                parameter_resolver.resolve_any(
                                    entry.sequence,
                                    member_index,
                                    sequence,
                                )
                            })
                            .map(directory_entity))
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?,
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
                label_display: resolved_label_display_definition(
                    references,
                    entry.sequence,
                    entry.label_display,
                ),
            })
        },
    )?;
    let subfigure_instances = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 408 && entry.form == 0),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            Ok(NativeSubfigureInstance {
                id: format!("iges:product:subfigure-instance#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                definition: record
                    .and_then(|record| record.integer(1))
                    .and_then(|sequence| {
                        parameter_resolver.resolve_type(entry.sequence, 1, sequence, 308, &[0])
                    })
                    .map(|sequence| format!("iges:product:subfigure-definition#D{sequence}")),
                translation: [
                    record.and_then(|record| record.number(2)),
                    record.and_then(|record| record.number(3)),
                    record.and_then(|record| record.number(4)),
                ],
                scale: record.and_then(|record| record.number(5)),
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    let network_definitions = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 320 && entry.form == 0),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let counts = record.and_then(|record| {
                let mut on_short = overdeclared_counts.charge_short(entry.sequence);
                two_list_counts(record, 3, false, 3, false, end, &mut on_short)
            });
            let member_count = record.zip(counts).and_then(|(record, (count, _, _, _))| {
                let type_flag = field_at(4_usize, count)?;
                let primary_reference_designator = field_at(type_flag, 1)?;
                let display_template = field_at(type_flag, 2)?;
                let connect_count = field_at(type_flag, 3)?;
                (record.integer(type_flag).is_some()
                    && record
                        .string_or_empty(primary_reference_designator)
                        .is_some()
                    && record.integer_or(display_template, 0).is_some()
                    && record.integer(connect_count).is_some())
                .then_some(count)
            });
            let (connect_count_index, connect_count) = match (member_count, counts) {
                (Some(_), Some((_, index, connect_count, _))) => (Some(index), connect_count),
                _ => (None, None),
            };
            Ok(NativeNetworkDefinition {
                id: format!("iges:product:network-definition#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                depth: record.and_then(|record| record.integer(1)),
                name: record
                    .and_then(|record| record.string(2))
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                declared_member_count: record.and_then(|record| record.integer(3)),
                members: if let Some(member_count) = member_count {
                    (0..member_count)
                        .map(|index| {
                            let member_index = field_at(4_usize, index).ok_or_else(|| {
                                CodecError::malformed(
                                    "IGES network definition member index overflow",
                                )
                            })?;
                            Ok(record
                                .and_then(|record| record.integer(member_index))
                                .and_then(|sequence| {
                                    parameter_resolver.resolve_any(
                                        entry.sequence,
                                        member_index,
                                        sequence,
                                    )
                                })
                                .map(directory_entity))
                        })
                        .collect::<Result<Vec<_>, CodecError>>()?
                } else {
                    Vec::new()
                },
                type_flag: member_count
                    .and_then(|member_count| field_at(4_usize, member_count))
                    .zip(record)
                    .and_then(|(index, record)| record.integer(index)),
                primary_reference_designator: member_count
                    .and_then(|member_count| field_at(5_usize, member_count))
                    .zip(record)
                    .and_then(|(index, record)| record.string_or_empty(index))
                    .filter(|value| !value.is_empty())
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                display_template: member_count
                    .and_then(|member_count| field_at(6_usize, member_count))
                    .and_then(|index| {
                        record
                            .and_then(|record| record.integer_or(index, 0))
                            .filter(|sequence| *sequence != 0)
                            .map(|sequence| (index, sequence))
                    })
                    .and_then(|(index, sequence)| {
                        parameter_resolver.resolve_type(
                            entry.sequence,
                            index,
                            sequence,
                            312,
                            &[0, 1],
                        )
                    })
                    .map(directory_entity),
                declared_connect_point_count: connect_count_index
                    .zip(record)
                    .and_then(|(index, record)| record.integer(index)),
                connect_points: if let Some((count_index, connect_count)) =
                    connect_count_index.zip(connect_count)
                {
                    let points_base = field_at(count_index, 1).ok_or_else(|| {
                        CodecError::malformed("IGES network definition connect index overflow")
                    })?;
                    (0..connect_count)
                        .map(|index| {
                            let point_index = field_at(points_base, index).ok_or_else(|| {
                                CodecError::malformed(
                                    "IGES network definition connect index overflow",
                                )
                            })?;
                            Ok(record
                                .and_then(|record| record.integer(point_index))
                                .filter(|sequence| *sequence != 0)
                                .and_then(|sequence| {
                                    parameter_resolver.resolve_type(
                                        entry.sequence,
                                        point_index,
                                        sequence,
                                        132,
                                        &[0],
                                    )
                                })
                                .map(directory_entity))
                        })
                        .collect::<Result<Vec<_>, CodecError>>()?
                } else {
                    Vec::new()
                },
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
                label_display: resolved_label_display_definition(
                    references,
                    entry.sequence,
                    entry.label_display,
                ),
            })
        },
    )?;
    let network_instances = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 420 && entry.form == 0),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let connect_count =
                overdeclared_counts.counted(entry.sequence, record, end, CountedList::after(11, 1));
            Ok(NativeNetworkInstance {
                id: format!("iges:product:network-instance#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                definition: record
                    .and_then(|record| record.integer(1))
                    .and_then(|sequence| {
                        parameter_resolver.resolve_type(entry.sequence, 1, sequence, 320, &[0])
                    })
                    .map(|sequence| format!("iges:product:network-definition#D{sequence}")),
                translation: [
                    record.and_then(|record| record.number(2)),
                    record.and_then(|record| record.number(3)),
                    record.and_then(|record| record.number(4)),
                ],
                scale: [
                    record.and_then(|record| record.number(5)),
                    record.and_then(|record| record.number(6)),
                    record.and_then(|record| record.number(7)),
                ],
                type_flag: record.and_then(|record| record.integer(8)),
                primary_reference_designator: record
                    .and_then(|record| record.string_or_empty(9))
                    .filter(|value| !value.is_empty())
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                display_template: record
                    .and_then(|record| record.integer_or(10, 0))
                    .filter(|sequence| *sequence != 0)
                    .and_then(|sequence| {
                        parameter_resolver.resolve_type(entry.sequence, 10, sequence, 312, &[0, 1])
                    })
                    .map(directory_entity),
                declared_connect_point_count: record.and_then(|record| record.integer(11)),
                connect_points: (0..connect_count)
                    .map(|index| {
                        let point_index = field_at(12_usize, index).ok_or_else(|| {
                            CodecError::malformed("IGES network instance connect index overflow")
                        })?;
                        Ok(record
                            .and_then(|record| record.integer(point_index))
                            .filter(|sequence| *sequence != 0)
                            .and_then(|sequence| {
                                parameter_resolver.resolve_type(
                                    entry.sequence,
                                    point_index,
                                    sequence,
                                    132,
                                    &[0],
                                )
                            })
                            .map(directory_entity))
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?,
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    let connect_points = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 132 && entry.form == 0),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let optional_entity_link = |index| -> Option<String> {
                record
                    .and_then(|record| record.integer(index))
                    .filter(|sequence| *sequence != 0)
                    .and_then(|sequence| {
                        parameter_resolver.resolve_any(entry.sequence, index, sequence)
                    })
                    .map(directory_entity)
            };
            let optional_template_link = |index| -> Option<String> {
                record
                    .and_then(|record| record.integer(index))
                    .filter(|sequence| *sequence != 0)
                    .and_then(|sequence| {
                        parameter_resolver.resolve_type(
                            entry.sequence,
                            index,
                            sequence,
                            312,
                            &[0, 1],
                        )
                    })
                    .map(directory_entity)
            };
            Ok(NativeConnectPoint {
                id: format!("iges:product:connect-point#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                position: [
                    record.and_then(|record| record.number(1)),
                    record.and_then(|record| record.number(2)),
                    record.and_then(|record| record.number(3)),
                ],
                display_geometry: optional_entity_link(4),
                type_flag: record.and_then(|record| record.integer(5)),
                function_flag: record.and_then(|record| record.integer(6)),
                function_identifier: record
                    .and_then(|record| record.string(7))
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                identifier_display_template: optional_template_link(8),
                function_name: record
                    .and_then(|record| record.string(9))
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                name_display_template: optional_template_link(10),
                identifier: record.and_then(|record| record.integer(11)),
                function_code: record.and_then(|record| record.integer(12)),
                swap_flag: record.and_then(|record| record.integer(13)),
                owner: record
                    .and_then(|record| record.integer(14))
                    .filter(|sequence| *sequence != 0)
                    .and_then(|sequence| {
                        parameter_resolver.resolve_named(
                            entry.sequence,
                            14,
                            sequence,
                            ReferenceExpectation::AnyOf {
                                first: 320,
                                second: 420,
                                rest: vec![],
                            },
                        )
                    })
                    .map(directory_entity),
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    let rectangular_arrays = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 412 && entry.form == 0),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let count = overdeclared_counts.counted(
                entry.sequence,
                record,
                end,
                CountedList::after(11, 1).at(13),
            );
            Ok(NativeRectangularArray {
                id: format!("iges:product:rectangular-array#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                base: resolve_named(
                    &parameter_resolver,
                    entry.sequence,
                    1,
                    record.and_then(|record| record.integer(1)),
                    ExpectationLabel::ArrayBaseEntity,
                    |target| array_base_type(target.entity_type, target.form),
                )
                .map(directory_entity),
                scale: record.and_then(|record| record.number(2)),
                origin: [
                    record.and_then(|record| record.number(3)),
                    record.and_then(|record| record.number(4)),
                    record.and_then(|record| record.number(5)),
                ],
                columns: record.and_then(|record| record.integer(6)),
                rows: record.and_then(|record| record.integer(7)),
                column_spacing: record.and_then(|record| record.number(8)),
                row_spacing: record.and_then(|record| record.number(9)),
                rotation: record.and_then(|record| record.number(10)),
                do_dont_flag: record.and_then(|record| record.integer(12)),
                positions: (0..count)
                    .map(|index| {
                        field_at(13_usize, index)
                            .zip(record)
                            .and_then(|(i, record)| record.integer(i))
                    })
                    .collect(),
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    let circular_arrays = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 414 && entry.form == 0),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let count = overdeclared_counts.counted(
                entry.sequence,
                record,
                end,
                CountedList::after(9, 1).at(11),
            );
            Ok(NativeCircularArray {
                id: format!("iges:product:circular-array#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                base: resolve_named(
                    &parameter_resolver,
                    entry.sequence,
                    1,
                    record.and_then(|record| record.integer(1)),
                    ExpectationLabel::ArrayBaseEntity,
                    |target| array_base_type(target.entity_type, target.form),
                )
                .map(directory_entity),
                location_count: record.and_then(|record| record.integer(2)),
                center: [
                    record.and_then(|record| record.number(3)),
                    record.and_then(|record| record.number(4)),
                    record.and_then(|record| record.number(5)),
                ],
                radius: record.and_then(|record| record.number(6)),
                start_angle: record.and_then(|record| record.number(7)),
                delta_angle: record.and_then(|record| record.number(8)),
                do_dont_flag: record.and_then(|record| record.integer(10)),
                positions: (0..count)
                    .map(|index| {
                        field_at(11_usize, index)
                            .zip(record)
                            .and_then(|(i, record)| record.integer(i))
                    })
                    .collect(),
                transformation: (entry.transform > 0)
                    .then(|| format!("iges:native:transformation#D{}", entry.transform)),
            })
        },
    )?;
    let mut external_references = Vec::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 416 && matches!(entry.form, 0..=4))
    {
        let record = by_directory.get(&entry.sequence).copied();
        let (reference_kind, file_index, symbolic_index, library_index) = match entry.form {
            0 => (
                ExternalReferenceKind::ExternalDefinition,
                Some(1),
                Some(2),
                None,
            ),
            1 => (
                ExternalReferenceKind::ExternalFileDefinition,
                Some(1),
                None,
                None,
            ),
            2 => (
                ExternalReferenceKind::ExternalLogical,
                Some(1),
                Some(2),
                None,
            ),
            3 => (ExternalReferenceKind::NativeDefinition, None, Some(1), None),
            4 => (
                ExternalReferenceKind::NativeLibraryDefinition,
                None,
                Some(2),
                Some(1),
            ),
            _ => continue,
        };

        external_references.push(NativeExternalReference {
            id: format!("iges:product:external-reference#D{}", entry.sequence),
            source_entity: directory_entity(entry.sequence),
            reference_kind,
            file_identifier: file_index
                .and_then(|index| {
                    record
                        .and_then(|record| record.string(index))
                        .map(|bytes| Ok::<_, CodecError>(NativeBytes::from(bytes.to_vec())))
                })
                .transpose()?,
            symbolic_name: symbolic_index
                .and_then(|index| {
                    record
                        .and_then(|record| record.string(index))
                        .map(|bytes| Ok::<_, CodecError>(NativeBytes::from(bytes.to_vec())))
                })
                .transpose()?,
            library_name: library_index
                .and_then(|index| {
                    record
                        .and_then(|record| record.string(index))
                        .map(|bytes| Ok::<_, CodecError>(NativeBytes::from(bytes.to_vec())))
                })
                .transpose()?,
        });
    }
    let groups = collect_native_items(
        directory
            .iter()
            .filter(|entry| group_type(entry.entity_type, entry.form)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let count =
                overdeclared_counts.counted(entry.sequence, record, end, CountedList::after(1, 1));
            Ok(NativeGroup {
                id: format!("iges:product:group#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                ordered: matches!(entry.form, 14 | 15),
                back_pointers_required: matches!(entry.form, 1 | 14),
                declared_member_count: record.and_then(|record| record.integer(1)),
                members: (0..count)
                    .map(|index| {
                        let member_index = field_at(2_usize, index).ok_or_else(|| {
                            CodecError::malformed("IGES group member index overflow")
                        })?;
                        Ok(record
                            .and_then(|record| record.integer(member_index))
                            .and_then(|sequence| {
                                parameter_resolver.resolve_any(
                                    entry.sequence,
                                    member_index,
                                    sequence,
                                )
                            })
                            .map(directory_entity))
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?,
            })
        },
    )?;
    let mut associativities = collect_native_items(
        directory.iter().filter(|entry| entry.entity_type == 302),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let classes = CountedList::after(1, 1);
            let class_count = overdeclared_counts.held(entry.sequence, record, end, classes);
            let mut cursor = 2_usize;
            let classes = if let Some(class_count) = class_count {
                let mut classes = Vec::new();
                let mut complete = true;
                for _ in 0..class_count {
                    let Some(record) = record else {
                        complete = false;
                        break;
                    };
                    let Some(count_index) = cursor.checked_add(2) else {
                        complete = false;
                        break;
                    };
                    let Some(item_count) = overdeclared_counts.nested(
                        entry.sequence,
                        record,
                        end,
                        CountedList::after(count_index, 1),
                        OverdeclaredCount {
                            declared: class_count,
                            present: classes.len(),
                        },
                    ) else {
                        complete = false;
                        break;
                    };
                    let Some(items_base) = field_at(cursor, 3) else {
                        complete = false;
                        break;
                    };
                    let Some(next) = items_base.checked_add(item_count) else {
                        complete = false;
                        break;
                    };
                    classes.push(NativeAssociativityClassDefinition {
                        back_pointers_required: record.integer(cursor).map(|value| value == 1),
                        ordered: field_at(cursor, 1)
                            .and_then(|index| record.integer(index))
                            .map(|value| value == 1),
                        declared_item_count: record.integer(count_index),
                        item_types: (0..item_count)
                            .map(|offset| {
                                field_at(items_base, offset).and_then(|index| record.integer(index))
                            })
                            .collect(),
                    });
                    cursor = next;
                }
                if complete {
                    classes
                } else {
                    Vec::new()
                }
            } else {
                Vec::new()
            };
            Ok(NativeAssociativity::Definition {
                id: format!("iges:structure:associativity#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                associativity_form: entry.form,
                declared_class_count: record.and_then(|record| record.integer(1)),
                classes,
            })
        },
    )?;
    directory
        .iter()
        .filter(|entry| {
            entry.entity_type == 402
                && matches!(
                    entry.form,
                    2 | 5 | 6 | 8 | 9 | 10 | 11 | 12 | 13 | 16 | 18 | 20 | 21
                )
        })
        .try_for_each(|entry| -> Result<(), CodecError> {
            let record = by_directory.get(&entry.sequence).copied();
            let id = format!("iges:structure:associativity#D{}", entry.sequence);
            let source_entity = directory_entity(entry.sequence);
            let entity_link = |index| -> Option<String> {
                record
                    .and_then(|record| record.integer(index))
                    .filter(|sequence| *sequence != 0)
                    .and_then(|sequence| {
                        parameter_resolver.resolve_any(entry.sequence, index, sequence)
                    })
                    .map(directory_entity)
            };
            let dimension_link = || {
                resolve_named(
                    &parameter_resolver,
                    entry.sequence,
                    3,
                    record.and_then(|record| record.integer(3)),
                    ExpectationLabel::DimensionEntity,
                    |target| dimension_type(target.entity_type),
                )
                .map(directory_entity)
            };
            let association = match entry.form {
                5 => {
                    let end =
                        record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
                    let count = overdeclared_counts.counted(
                        entry.sequence,
                        record,
                        end,
                        CountedList::after(1, 7),
                    );
                    NativeAssociativity::LabelDisplay {
                        id,
                        source_entity,
                        declared_count: record.and_then(|record| record.integer(1)),
                        placements: (0..count)
                            .map(|offset| {
                                let start =
                                    stride_at(2_usize, offset, 7_usize).ok_or_else(|| {
                                        CodecError::malformed("IGES label display index overflow")
                                    })?;
                                let leader_index = field_at(start, 4).ok_or_else(|| {
                                    CodecError::malformed("IGES label display index overflow")
                                })?;
                                let integer = |field_offset| {
                                    field_at(start, field_offset)
                                        .zip(record)
                                        .and_then(|(index, record)| record.integer(index))
                                };
                                let number = |field_offset| {
                                    field_at(start, field_offset)
                                        .zip(record)
                                        .and_then(|(index, record)| record.number(index))
                                };
                                Ok(NativeLabelPlacement {
                                    view: record
                                        .and_then(|record| record.integer(start))
                                        .and_then(|sequence| {
                                            parameter_resolver.resolve_type(
                                                entry.sequence,
                                                start,
                                                sequence,
                                                410,
                                                &[0, 1],
                                            )
                                        })
                                        .map(directory_entity),
                                    text_location: [number(1), number(2), number(3)],
                                    leader: record
                                        .and_then(|record| record.integer(leader_index))
                                        .and_then(|sequence| {
                                            parameter_resolver.resolve_type(
                                                entry.sequence,
                                                leader_index,
                                                sequence,
                                                214,
                                                &[],
                                            )
                                        })
                                        .map(directory_entity),
                                    label_level: integer(5),
                                    entity: field_at(start, 6).and_then(entity_link),
                                })
                            })
                            .collect::<Result<Vec<_>, CodecError>>()?,
                    }
                }
                6 => {
                    let end =
                        record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
                    let count = overdeclared_counts.counted(
                        entry.sequence,
                        record,
                        end,
                        CountedList::after(2, 1).at(4),
                    );
                    NativeAssociativity::ViewList {
                        id,
                        source_entity,
                        declared_visible_count: record.and_then(|record| record.integer(2)),
                        view: record
                            .and_then(|record| record.integer(3))
                            .and_then(|sequence| {
                                parameter_resolver.resolve_type(
                                    entry.sequence,
                                    3,
                                    sequence,
                                    410,
                                    &[0, 1],
                                )
                            })
                            .map(directory_entity),
                        visible_entities: (0..count)
                            .map(|offset| field_at(4_usize, offset).and_then(entity_link))
                            .collect::<Vec<_>>(),
                    }
                }
                9 => {
                    let end =
                        record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
                    let count = overdeclared_counts.counted(
                        entry.sequence,
                        record,
                        end,
                        CountedList::after(2, 1).at(4),
                    );
                    NativeAssociativity::SingleParent {
                        id,
                        source_entity,
                        declared_child_count: record.and_then(|record| record.integer(2)),
                        parent: entity_link(3),
                        children: (0..count)
                            .map(|offset| field_at(4_usize, offset).and_then(entity_link))
                            .collect::<Vec<_>>(),
                    }
                }
                2 | 12 => {
                    let end =
                        record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
                    let count = overdeclared_counts.counted(
                        entry.sequence,
                        record,
                        end,
                        CountedList::after(1, 2),
                    );
                    NativeAssociativity::ExternalReferenceIndex {
                        id,
                        source_entity,
                        declared_count: record.and_then(|record| record.integer(1)),
                        entries: (0..count)
                            .map(|offset| {
                                let start =
                                    stride_at(2_usize, offset, 2_usize).ok_or_else(|| {
                                        CodecError::malformed(
                                            "IGES external reference index overflow",
                                        )
                                    })?;
                                Ok(NativeExternalIndexEntry {
                                    symbolic_name: record
                                        .and_then(|record| record.string(start))
                                        .map(|bytes| NativeBytes::from(bytes.to_vec())),
                                    entity: field_at(start, 1).and_then(entity_link),
                                })
                            })
                            .collect::<Result<Vec<_>, CodecError>>()?,
                    }
                }
                8 => {
                    let fields = record.and_then(|record| {
                        let mut on_short = overdeclared_counts.charge_short(entry.sequence);
                        signal_string_layout(record, &mut on_short).map(|layout| (record, layout))
                    });
                    let (signal_names, connections, schematic_entities, physical_entities) =
                        match fields {
                            Some((record, layout)) => {
                                let connection_indices = layout.connections();
                                let connections = connection_indices
                                    .map(|index| {
                                        record
                                            .integer(index)
                                            .and_then(|sequence| {
                                                parameter_resolver.resolve_type(
                                                    entry.sequence,
                                                    index,
                                                    sequence,
                                                    402,
                                                    &[11],
                                                )
                                            })
                                            .map(directory_entity)
                                    })
                                    .collect::<Vec<_>>();
                                let geometry_links =
                                    |indices: std::ops::Range<usize>| -> Vec<Option<String>> {
                                        indices
                                            .map(|index| {
                                                resolve_named(
                                                    &parameter_resolver,
                                                    entry.sequence,
                                                    index,
                                                    record.integer(index),
                                                    ExpectationLabel::SignalStringGeometry,
                                                    |target| {
                                                        signal_string_geometry_target(
                                                            target.entity_type,
                                                            target.form,
                                                        )
                                                    },
                                                )
                                                .map(directory_entity)
                                            })
                                            .collect::<Vec<_>>()
                                    };
                                let name_indices = layout.signal_names();
                                (
                                    name_indices
                                        .map(|index| {
                                            record
                                                .string(index)
                                                .map(|bytes| NativeBytes::from(bytes.to_vec()))
                                        })
                                        .collect::<Vec<_>>(),
                                    connections,
                                    geometry_links(layout.schematic()),
                                    geometry_links(layout.physical()),
                                )
                            }
                            None => (Vec::new(), Vec::new(), Vec::new(), Vec::new()),
                        };
                    NativeAssociativity::LegacySignalString {
                        id,
                        source_entity,
                        declared_signal_name_count: record.and_then(|record| record.integer(1)),
                        declared_connection_count: record.and_then(|record| record.integer(2)),
                        declared_schematic_count: record.and_then(|record| record.integer(3)),
                        declared_physical_count: record.and_then(|record| record.integer(4)),
                        signal_names,
                        connections,
                        schematic_entities,
                        physical_entities,
                    }
                }
                10 => {
                    let layout = record.and_then(|record| {
                        let mut on_short = overdeclared_counts.charge_short(entry.sequence);
                        text_node_layout(record, &mut on_short)
                    });
                    let description_start = layout.as_ref().map(TextNodeLayout::description_start);
                    let font_index = description_start.and_then(|index| field_at(index, 2));
                    let font_characteristic = font_index
                        .zip(record)
                        .and_then(|(index, record)| record.integer_or(index, 1));
                    let font_definition = font_index
                        .zip(font_characteristic)
                        .filter(|(_, value)| *value < 0)
                        .and_then(|(index, value)| {
                            resolve_named(
                                &parameter_resolver,
                                entry.sequence,
                                index,
                                Some(Pointer::Negated(value)),
                                ExpectationLabel::Type310Form0FontDefinition,
                                |target| target.entity_type == 310 && target.form == 0,
                            )
                        })
                        .map(directory_entity);
                    let geometry_indices = layout
                        .as_ref()
                        .map(TextNodeLayout::geometry)
                        .unwrap_or(0..0);
                    NativeAssociativity::LegacyTextNode {
                        id,
                        source_entity,
                        declared_geometry_count: record.and_then(|record| record.integer(1)),
                        declared_text_description_count: record
                            .and_then(|record| record.integer(2)),
                        geometry: geometry_indices
                            .map(|index| {
                                record
                                    .and_then(|record| record.integer(index))
                                    .and_then(|sequence| {
                                        parameter_resolver.resolve_type(
                                            entry.sequence,
                                            index,
                                            sequence,
                                            116,
                                            &[0],
                                        )
                                    })
                                    .map(directory_entity)
                            })
                            .collect::<Vec<_>>(),
                        box_width: description_start.and_then(|index| {
                            record.and_then(|record| record.number_or(index, 0.0))
                        }),
                        box_height: description_start
                            .and_then(|index| field_at(index, 1))
                            .zip(record)
                            .and_then(|(index, record)| record.number_or(index, 0.0)),
                        font_characteristic,
                        font_definition,
                        slant_angle: description_start
                            .and_then(|index| field_at(index, 3))
                            .zip(record)
                            .and_then(|(index, record)| {
                                record.number_or(index, std::f64::consts::FRAC_PI_2)
                            }),
                        rotation_angle: description_start
                            .and_then(|index| field_at(index, 4))
                            .zip(record)
                            .and_then(|(index, record)| record.number_or(index, 0.0)),
                        mirror_flag: description_start
                            .and_then(|index| field_at(index, 5))
                            .zip(record)
                            .and_then(|(index, record)| record.integer_or(index, 0)),
                        rotate_internal_flag: description_start
                            .and_then(|index| field_at(index, 6))
                            .zip(record)
                            .and_then(|(index, record)| record.integer_or(index, 0)),
                    }
                }
                11 => {
                    let fields = record.and_then(|record| {
                        let mut on_short = overdeclared_counts.charge_short(entry.sequence);
                        connect_node_layout(record, &mut on_short).map(|layout| (record, layout))
                    });
                    let (points, data) = match fields {
                        Some((record, layout)) => {
                            let point_indices = layout.points();
                            let points = point_indices
                                .map(|index| {
                                    record
                                        .integer(index)
                                        .and_then(|sequence| {
                                            parameter_resolver.resolve_type(
                                                entry.sequence,
                                                index,
                                                sequence,
                                                116,
                                                &[0],
                                            )
                                        })
                                        .map(directory_entity)
                                })
                                .collect::<Vec<_>>();
                            let data_indices = layout.data();
                            let data = data_indices
                                .map(|index| {
                                    record
                                        .token(index)
                                        .map_or(TokenValue::Omitted, |item| item.value.clone())
                                })
                                .collect::<Vec<_>>();
                            (points, data)
                        }
                        None => (Vec::new(), Vec::new()),
                    };
                    NativeAssociativity::LegacyConnectNode {
                        id,
                        source_entity,
                        declared_point_count: record.and_then(|record| record.integer(1)),
                        declared_data_count: record.and_then(|record| record.integer(2)),
                        points,
                        data,
                    }
                }
                13 => {
                    let end =
                        record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
                    let count = overdeclared_counts.counted(
                        entry.sequence,
                        record,
                        end,
                        CountedList::after(2, 1).at(4),
                    );
                    NativeAssociativity::DimensionedGeometry {
                        id,
                        source_entity,
                        declared_geometry_count: record.and_then(|record| record.integer(2)),
                        dimension: dimension_link(),
                        geometry: (0..count)
                            .map(|offset| field_at(4_usize, offset).and_then(entity_link))
                            .collect::<Vec<_>>(),
                    }
                }
                16 => {
                    let end =
                        record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
                    let count = overdeclared_counts.counted(
                        entry.sequence,
                        record,
                        end,
                        CountedList::after(2, 1).at(4),
                    );
                    NativeAssociativity::Planar {
                        id,
                        source_entity,
                        declared_entity_count: record.and_then(|record| record.integer(2)),
                        plane_transform: record
                            .and_then(|record| record.integer(3))
                            .filter(|sequence| *sequence != 0)
                            .and_then(|sequence| {
                                parameter_resolver.resolve_type(
                                    entry.sequence,
                                    3,
                                    sequence,
                                    124,
                                    &[0],
                                )
                            })
                            .map(|sequence| format!("iges:native:transformation#D{sequence}")),
                        entities: (0..count)
                            .map(|offset| field_at(4_usize, offset).and_then(entity_link))
                            .collect::<Vec<_>>(),
                    }
                }
                18 | 20 => {
                    let end =
                        record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
                    let first_list_index = if entry.form == 18 { 10 } else { 9 };
                    let count_options: [Option<usize>; 6] = std::array::from_fn(|offset| {
                        let count_index = field_at(offset, 2)?;
                        let list = CountedList::after(count_index, 1).at(first_list_index);
                        overdeclared_counts.held(entry.sequence, record, end, list)
                    });
                    let declared = count_options
                        .iter()
                        .try_fold(0_usize, |total, count| total.checked_add((*count)?));
                    let present = (first_list_index..end).len();
                    let counts = overdeclared_counts
                        .within(entry.sequence, declared, present)
                        .map_or([0; 6], |_| count_options.map(Option::unwrap_or_default));
                    let targets = |indices: std::ops::Range<usize>,
                                   resolve: &dyn Fn(usize, i64) -> Option<u32>|
                     -> Vec<Option<String>> {
                        indices
                            .map(|index| {
                                let sequence = record?.integer(index)?;
                                Some(directory_entity(resolve(index, sequence)?))
                            })
                            .collect()
                    };
                    let mut cursor = first_list_index;
                    let mut next = |count: usize| -> Result<std::ops::Range<usize>, CodecError> {
                        let start = cursor;
                        cursor = cursor.checked_add(count).ok_or_else(|| {
                            CodecError::malformed("IGES flow associativity index overflow")
                        })?;
                        Ok(start..cursor)
                    };
                    let associated_flows = targets(next(counts[0])?, &|index, sequence| {
                        resolve_named(
                            &parameter_resolver,
                            entry.sequence,
                            index,
                            Some(sequence),
                            ExpectationLabel::MatchingFlowAssociativity,
                            |target| target.entity_type == 402 && target.form == entry.form,
                        )
                    });
                    let connections = targets(next(counts[1])?, &|index, sequence| {
                        if entry.form == 18 {
                            resolve_named(
                                &parameter_resolver,
                                entry.sequence,
                                index,
                                Some(sequence),
                                ExpectationLabel::Type132OrGroup,
                                |target| {
                                    target.entity_type == 132
                                        || group_type(target.entity_type, target.form)
                                },
                            )
                        } else {
                            parameter_resolver.resolve_type(
                                entry.sequence,
                                index,
                                sequence,
                                132,
                                &[],
                            )
                        }
                    });
                    let joins = targets(next(counts[2])?, &|index, sequence| {
                        resolve_named(
                            &parameter_resolver,
                            entry.sequence,
                            index,
                            Some(sequence),
                            ExpectationLabel::NonAssociativityOrType402Form7,
                            |target| flow_join_target_valid(target, global.global_table()),
                        )
                    });
                    let names = next(counts[3])?
                        .map(|index| {
                            record
                                .and_then(|record| record.string(index))
                                .map(|bytes| NativeBytes::from(bytes.to_vec()))
                        })
                        .collect::<Vec<_>>();
                    let name_displays = targets(next(counts[4])?, &|index, sequence| {
                        if entry.form == 18 {
                            resolve_named(
                                &parameter_resolver,
                                entry.sequence,
                                index,
                                Some(sequence),
                                ExpectationLabel::Type312OrType212GeneralNote,
                                |target| {
                                    target.entity_type == 312
                                        || general_note_type(target.entity_type, target.form)
                                },
                            )
                        } else {
                            parameter_resolver.resolve_type(
                                entry.sequence,
                                index,
                                sequence,
                                312,
                                &[],
                            )
                        }
                    });
                    let continuations = targets(next(counts[5])?, &|index, sequence| {
                        let forms: &[i64] = if entry.form == 18 { &[11, 18] } else { &[20] };
                        parameter_resolver.resolve_type(entry.sequence, index, sequence, 402, forms)
                    });
                    NativeAssociativity::Flow {
                        id,
                        source_entity,
                        form: entry.form,
                        declared_associated_flow_count: record.and_then(|record| record.integer(2)),
                        declared_connection_count: record.and_then(|record| record.integer(3)),
                        declared_join_count: record.and_then(|record| record.integer(4)),
                        declared_name_count: record.and_then(|record| record.integer(5)),
                        declared_name_display_count: record.and_then(|record| record.integer(6)),
                        declared_continuation_count: record.and_then(|record| record.integer(7)),
                        type_flag: record.and_then(|record| record.integer(8)),
                        function_flag: (entry.form == 18)
                            .then(|| record.and_then(|record| record.integer(9)))
                            .flatten(),
                        associated_flows,
                        connections,
                        joins,
                        names,
                        name_displays,
                        continuations,
                    }
                }
                21 => {
                    let end =
                        record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
                    let count = overdeclared_counts.counted(
                        entry.sequence,
                        record,
                        end,
                        CountedList::after(2, 5).at(6),
                    );
                    NativeAssociativity::RecalculableDimension {
                        id,
                        source_entity,
                        declared_geometry_count: record.and_then(|record| record.integer(2)),
                        dimension: dimension_link(),
                        orientation_flag: record.and_then(|record| record.integer(4)),
                        angle: record.and_then(|record| record.number(5)),
                        geometry: (0..count)
                            .map(|offset| {
                                let start =
                                    stride_at(6_usize, offset, 5_usize).ok_or_else(|| {
                                        CodecError::malformed(
                                            "IGES recalculable dimension index overflow",
                                        )
                                    })?;
                                let integer = |field_offset| {
                                    field_at(start, field_offset)
                                        .zip(record)
                                        .and_then(|(index, record)| record.integer(index))
                                };
                                let number = |field_offset| {
                                    field_at(start, field_offset)
                                        .zip(record)
                                        .and_then(|(index, record)| record.number(index))
                                };
                                Ok(NativeDimensionGeometryItem {
                                    geometry: entity_link(start),
                                    location_flag: integer(1),
                                    point: [number(2), number(3), number(4)],
                                })
                            })
                            .collect::<Result<Vec<_>, CodecError>>()?,
                    }
                }
                _ => return Ok(()),
            };
            associativities.push(association);
            Ok(())
        })?;
    let attribute_table_definitions = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 322 && matches!(entry.form, 0..=2)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            if entry.form == 0 {
                overdeclared_counts.counted(entry.sequence, record, end, CountedList::after(3, 3));
            }
            let attributes = record.and_then(|record| {
                let (attributes, _) = attribute_table::attributes(record, entry.form, end)?;
                let native = |attribute: &attribute_table::Attribute| NativeAttributeDefinition {
                    attribute_type: record.integer(attribute.at),
                    value_data_type: field_at(attribute.at, 1)
                        .and_then(|index| record.integer(index)),
                    declared_value_count: field_at(attribute.at, 2)
                        .and_then(|index| record.integer(index)),
                    values: attribute
                        .values(entry.form)
                        .map(|index| {
                            let template_index = field_at(index, 1);
                            NativeAttributeValue {
                                value: record
                                    .tokens()
                                    .get(index)
                                    .map_or(TokenValue::Omitted, |token| token.value.clone()),
                                display_template: (entry.form == 2)
                                    .then_some(template_index)
                                    .flatten()
                                    .and_then(|template_index| {
                                        let sequence = record.integer(template_index)?;
                                        (sequence != 0).then_some((template_index, sequence))
                                    })
                                    .and_then(|(template_index, sequence)| {
                                        parameter_resolver.resolve_type(
                                            entry.sequence,
                                            template_index,
                                            sequence,
                                            312,
                                            &[0, 1],
                                        )
                                    })
                                    .map(directory_entity),
                            }
                        })
                        .collect(),
                };
                Some(attributes.iter().map(native).collect())
            });
            Ok(NativeAttributeTableDefinition {
                id: format!("iges:product:attribute-definition#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                form: entry.form,
                name: record
                    .and_then(|record| record.string(1))
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                attribute_list_type: record.and_then(|record| record.integer(2)),
                declared_attribute_count: record.and_then(|record| record.integer(3)),
                attributes: attributes.unwrap_or_default(),
            })
        },
    )?;
    let attribute_table_instances = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 422 && matches!(entry.form, 0..=1)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let definition_sequence =
                crate::graph::resolved_structure_sequence(references, entry.sequence);
            let definition_record =
                definition_sequence.and_then(|sequence| by_directory.get(&sequence).copied());
            let definition = definition_sequence
                .zip(definition_record)
                .map(|(sequence, record)| (record, clamped_primary_end(sequence, record)));
            let grid = match record {
                Some(record) => attribute_table_rows(
                    entry.form,
                    record,
                    clamped_primary_end(entry.sequence, record),
                    definition,
                ),
                None => Ok(None),
            };
            let rows = match grid {
                Ok(Some(grid)) => {
                    let row_width = grid.values_per_row.get();
                    grid.values
                        .chunks_exact(row_width)
                        .map(|row| row.iter().map(|item| item.value.clone()).collect())
                        .collect()
                }
                Ok(None) => Vec::new(),
                Err(refusal) => {
                    unstatable_attribute_tables.insert(entry.sequence, refusal);
                    Vec::new()
                }
            };
            Ok(NativeAttributeTableInstance {
                id: format!("iges:product:attribute-instance#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                form: entry.form,
                definition: definition_sequence
                    .map(|sequence| format!("iges:product:attribute-definition#D{sequence}")),
                declared_row_count: (entry.form == 1)
                    .then(|| record.and_then(|record| record.integer(1)))
                    .flatten(),
                rows,
            })
        },
    )?;
    let product_properties = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 406 && matches!(entry.form, 7 | 15)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            Ok(NativeProductProperty {
                id: format!("iges:product:property#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                property_kind: if entry.form == 7 {
                    ProductPropertyKind::ReferenceDesignator
                } else {
                    ProductPropertyKind::Name
                },
                value: record
                    .and_then(|record| record.string(2))
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                owners: native_entity_ids(
                    trailing
                        .property_owners
                        .get(&entry.sequence)
                        .into_iter()
                        .flatten()
                        .copied()
                        .filter(|owner| *owner != entry.sequence),
                ),
            })
        },
    )?;
    let mut properties = Vec::new();
    for entry in directory
        .iter()
        .filter(|entry| entry.entity_type == 406 && matches!(entry.form, 2..=15 | 18..=36))
    {
        let Some(record) = by_directory.get(&entry.sequence).copied() else {
            continue;
        };

        let end = clamped_primary_end(entry.sequence, record);
        let mut counted = |index, stride| {
            overdeclared_counts.counted(
                entry.sequence,
                Some(record),
                end,
                CountedList::after(index, stride),
            )
        };
        let string = |index| {
            record
                .string(index)
                .map(|bytes| NativeBytes::from(bytes.to_vec()))
        };
        let strings = |start: usize, count: usize| -> Vec<Option<NativeBytes<Vec<u8>>>> {
            (0..count)
                .map(|offset| field_at(start, offset).and_then(string))
                .collect::<Vec<_>>()
        };
        let value = match entry.form {
            2 => NativePropertyValue::RegionRestriction {
                electrical_vias: record.integer(2),
                electrical_components: record.integer(3),
                electrical_circuitry: record.integer(4),
            },
            3 => NativePropertyValue::LevelFunction {
                function_code: record.integer(2),
                description: string(3),
            },
            4 => NativePropertyValue::RegionFill {
                fill_code: record.integer(2),
                obsolete_pointer: record.integer(3),
            },
            5 => NativePropertyValue::LineWidening {
                width: record.number(2),
                cornering: record.integer(3),
                extension_flag: record.integer(4),
                justification: record.integer(5),
                extension: record.number(6),
            },
            6 => NativePropertyValue::DrilledHole {
                drill_diameter: record.number(2),
                finished_diameter: record.number(3),
                plated: record.integer(4),
                lower_layer: record.integer(5),
                upper_layer: record.integer(6),
            },
            7 => NativePropertyValue::ReferenceDesignator { value: string(2) },
            8 => NativePropertyValue::PinNumber { value: string(2) },
            9 => NativePropertyValue::PartNumber {
                generic: string(2),
                military: string(3),
                vendor: string(4),
                internal: string(5),
            },
            10 => NativePropertyValue::Hierarchy {
                line_font: record.integer(2),
                view: record.integer(3),
                level: record.integer(4),
                blank: record.integer(5),
                line_weight: record.integer(6),
                color: record.integer(7),
            },
            11 => {
                let dependent_count = record
                    .integer(3)
                    .and_then(|value| usize::try_from(value).ok());
                let independent_count = record
                    .integer(4)
                    .and_then(|value| usize::try_from(value).ok());
                let (independent_variables, dependent_values) =
                    match (dependent_count, independent_count) {
                        (Some(dependent_count), Some(independent_count)) if dependent_count > 0 => {
                            let header_end = independent_count
                                .checked_mul(2)
                                .and_then(|width| 5_usize.checked_add(width))
                                .filter(|header_end| *header_end <= end);
                            let count_start = field_at(5_usize, independent_count);
                            match header_end.zip(count_start) {
                                Some((header_end, count_start)) => {
                                    let mut cursor = header_end;
                                    let mut point_count = 1_usize;
                                    let mut independent_variables = Vec::new();
                                    let mut valid = true;
                                    for offset in 0..independent_count {
                                        let declared_value_count = field_at(count_start, offset)
                                            .and_then(|index| record.integer(index));
                                        let Some(value_count) = declared_value_count
                                            .and_then(|value| usize::try_from(value).ok())
                                            .filter(|value_count| *value_count > 0)
                                        else {
                                            valid = false;
                                            break;
                                        };
                                        let Some(next) = cursor
                                            .checked_add(value_count)
                                            .filter(|next| *next <= end)
                                        else {
                                            if let Some(present) = end.checked_sub(cursor) {
                                                overdeclared_counts.charge(
                                                    entry.sequence,
                                                    OverdeclaredCount {
                                                        declared: value_count,
                                                        present,
                                                    },
                                                );
                                            }
                                            valid = false;
                                            break;
                                        };
                                        point_count = match point_count.checked_mul(value_count) {
                                            Some(point_count) => point_count,
                                            None => {
                                                valid = false;
                                                break;
                                            }
                                        };
                                        independent_variables.push(NativeIndependentVariable {
                                            variable_type: field_at(5_usize, offset)
                                                .and_then(|index| record.integer(index)),
                                            declared_value_count,
                                            values: (0..value_count)
                                                .map(|index| {
                                                    field_at(cursor, index)
                                                        .and_then(|i| record.number(i))
                                                })
                                                .collect(),
                                        });
                                        cursor = next;
                                    }
                                    let dependent_needed = valid
                                        .then(|| dependent_count.checked_mul(point_count))
                                        .flatten();
                                    let dependent_available = end.checked_sub(cursor);
                                    let dependent_value_count =
                                        match (dependent_needed, dependent_available) {
                                            (Some(needed), Some(available))
                                                if needed <= available =>
                                            {
                                                Some(needed)
                                            }
                                            (Some(needed), Some(available)) => {
                                                overdeclared_counts.charge(
                                                    entry.sequence,
                                                    OverdeclaredCount {
                                                        declared: needed,
                                                        present: available,
                                                    },
                                                );
                                                None
                                            }
                                            _ => None,
                                        };
                                    match dependent_value_count {
                                        Some(count) => (
                                            independent_variables,
                                            (0..count)
                                                .map(|offset| {
                                                    field_at(cursor, offset)
                                                        .and_then(|i| record.number(i))
                                                })
                                                .collect(),
                                        ),
                                        None => (Vec::new(), Vec::new()),
                                    }
                                }
                                None => {
                                    if header_end.is_none() {
                                        if let Some(present) = end
                                            .checked_sub(5)
                                            .and_then(|available| available.checked_div(2))
                                        {
                                            overdeclared_counts.charge(
                                                entry.sequence,
                                                OverdeclaredCount {
                                                    declared: independent_count,
                                                    present,
                                                },
                                            );
                                        }
                                    }
                                    (Vec::new(), Vec::new())
                                }
                            }
                        }
                        _ => (Vec::new(), Vec::new()),
                    };
                NativePropertyValue::TabularData {
                    property_type: record.integer(2),
                    declared_dependent_count: record.integer(3),
                    independent_variables,
                    dependent_values,
                }
            }
            12 => NativePropertyValue::ExternalReferenceFileList {
                names: strings(2, counted(1, 1)),
            },
            13 => NativePropertyValue::NominalSize {
                size: record.number(2),
                name: string(3),
                standard: string(4),
            },
            14 => NativePropertyValue::FlowLineSpecification {
                values: strings(2, counted(1, 1)),
            },
            15 => NativePropertyValue::Name { value: string(2) },
            18 => NativePropertyValue::IntercharacterSpacing {
                percent: record.number(2),
            },
            19 => NativePropertyValue::LineFont {
                pattern_code: record.integer(2),
            },
            20 => NativePropertyValue::Highlight {
                highlighted: binary_integer(record.integer(2)),
            },
            21 => NativePropertyValue::Pick {
                pickable: binary_integer(record.integer(2)).map(|value| !value),
            },
            22 => NativePropertyValue::UniformRectangularGrid {
                finite: binary_integer(record.integer(2)),
                lines: binary_integer(record.integer(3)),
                weighted: binary_integer(record.integer(4)).map(|value| !value),
                origin: [record.number(5), record.number(6)],
                spacing: [record.number(7), record.number(8)],
                counts: [record.integer(9), record.integer(10)],
            },
            23 => NativePropertyValue::AssociativityGroupType {
                associativity_type: record.integer(2),
                name: string(3),
            },
            24 => {
                let definition_count = counted(2, 4);
                NativePropertyValue::LevelToLepLayerMap {
                    definitions: (0..definition_count)
                        .map(|offset| {
                            let start = stride_at(3_usize, offset, 4_usize).ok_or_else(|| {
                                CodecError::malformed("IGES LEP layer map index overflow")
                            })?;
                            Ok(NativeLepLayerDefinition {
                                exchange_level: record.integer(start),
                                native_identifier: field_at(start, 1).and_then(string),
                                physical_layer: field_at(start, 2)
                                    .and_then(|index| record.integer(index)),
                                functional_identifier: field_at(start, 3).and_then(string),
                            })
                        })
                        .collect::<Result<Vec<_>, CodecError>>()?,
                }
            }
            25 => {
                let level_count = counted(3, 1);
                NativePropertyValue::LepArtworkStackup {
                    identification: string(2),
                    levels: (0..level_count)
                        .map(|offset| {
                            field_at(4_usize, offset).and_then(|index| record.integer(index))
                        })
                        .collect(),
                }
            }
            26 => NativePropertyValue::LepDrilledHole {
                drill_diameter: record.number(2),
                finished_diameter: record.number(3),
                function_code: record.integer(4),
            },
            27 => {
                let value_count = counted(3, 2);
                NativePropertyValue::GenericData {
                    name: string(2),
                    values: (0..value_count)
                        .map(|offset| {
                            let index = stride_at(4_usize, offset, 2_usize).ok_or_else(|| {
                                CodecError::malformed("IGES generic property index overflow")
                            })?;
                            let value_index = field_at(index, 1).ok_or_else(|| {
                                CodecError::malformed("IGES generic property index overflow")
                            })?;
                            Ok(NativeGenericPropertyValue {
                                data_type: record.integer(index),
                                value: record
                                    .tokens()
                                    .get(value_index)
                                    .map_or(TokenValue::Omitted, |token| token.value.clone()),
                            })
                        })
                        .collect::<Result<Vec<_>, CodecError>>()?,
                }
            }
            28 => NativePropertyValue::DimensionUnits {
                secondary_position: record.integer(2),
                units_indicator: record.integer(3),
                character_set: record.integer_or(4, DEFAULT_DIMENSION_UNITS_CHARACTER_SET),
                suffix: string(5),
                fraction_flag: record.integer(6),
                precision: record.integer(7),
            },
            29 => NativePropertyValue::DimensionTolerance {
                secondary_flag: record.integer(2),
                tolerance_type: record.integer(3),
                placement: record.integer_or(4, DEFAULT_DIMENSION_TOLERANCE_PLACEMENT),
                upper: record.number(5),
                lower: record.number(6),
                suppress_plus: binary_integer(record.integer(7)),
                fraction_flag: record.integer(8),
                precision: record.integer(9),
            },
            30 => {
                let note_count = counted(13, 3);
                NativePropertyValue::DimensionDisplayData {
                    dimension_type: record.integer(2),
                    label_position: record.integer(3),
                    declared_character_set: record.integer(4),
                    character_set: record.integer_or(4, DEFAULT_DIMENSION_DISPLAY_CHARACTER_SET),
                    label: string(5),
                    decimal_symbol: record.integer(6),
                    declared_witness_line_angle: record.number(7),
                    witness_line_angle: record
                        .number_or(7, DEFAULT_DIMENSION_DISPLAY_WITNESS_LINE_ANGLE_RAD),
                    text_alignment: record.integer(8),
                    text_level: record.integer(9),
                    text_placement: record.integer(10),
                    arrow_orientation: record.integer(11),
                    initial_value: record.number(12),
                    supplemental_notes: (0..note_count)
                        .map(|offset| {
                            let start = stride_at(14_usize, offset, 3_usize).ok_or_else(|| {
                                CodecError::malformed("IGES supplemental note index overflow")
                            })?;
                            Ok(NativeSupplementalNote {
                                position: record.integer(start),
                                first_text: field_at(start, 1)
                                    .and_then(|index| record.integer(index)),
                                last_text: field_at(start, 2)
                                    .and_then(|index| record.integer(index)),
                            })
                        })
                        .collect::<Result<Vec<_>, CodecError>>()?,
                }
            }
            31 => NativePropertyValue::BasicDimension {
                corners: [[2_usize, 3], [4, 5], [6, 7], [8, 9]]
                    .into_iter()
                    .map(|[x, y]| [record.number(x), record.number(y)])
                    .collect::<Vec<_>>(),
            },
            32 => NativePropertyValue::DrawingSheetApproval {
                name: string(2),
                organization: string(3),
                date: string(4),
            },
            33 => NativePropertyValue::DrawingSheetId {
                sheet_number: record.integer(2),
                revision: string(3),
            },
            34 | 35 => {
                let range_count = counted(2, 3);
                let ranges = (0..range_count)
                    .map(|offset| {
                        let start = stride_at(3_usize, offset, 3_usize).ok_or_else(|| {
                            CodecError::malformed("IGES text score range index overflow")
                        })?;
                        Ok(NativeTextScoreRange {
                            text_index: record.integer(start),
                            first_character: field_at(start, 1)
                                .and_then(|index| record.integer(index)),
                            last_character: field_at(start, 2)
                                .and_then(|index| record.integer(index)),
                        })
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?;
                if entry.form == 34 {
                    NativePropertyValue::Underscore { ranges }
                } else {
                    NativePropertyValue::Overscore { ranges }
                }
            }
            36 => NativePropertyValue::Closure {
                u: record.integer(2),
                v: record.integer(3),
            },
            _ => continue,
        };
        properties.push(NativeProperty {
            id: format!("iges:application:property#D{}", entry.sequence),
            source_entity: directory_entity(entry.sequence),
            form: entry.form,
            declared_value_count: record.integer(1),
            owners: native_entity_ids(
                trailing
                    .property_owners
                    .get(&entry.sequence)
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|owner| *owner != entry.sequence),
            ),
            value,
        });
    }
    let units_data = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 316 && entry.form == 0),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let count =
                overdeclared_counts.counted(entry.sequence, record, end, CountedList::after(1, 3));
            let owners = native_entity_ids(
                trailing
                    .property_owners
                    .get(&entry.sequence)
                    .into_iter()
                    .flatten()
                    .copied(),
            );
            Ok(NativeUnitsData {
                id: format!("iges:metadata:units-data#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                declared_count: record.and_then(|record| record.integer(1)),
                units: (0..count)
                    .map(|offset| {
                        let start = stride_at(2_usize, offset, 3_usize).ok_or_else(|| {
                            CodecError::malformed("IGES units data index overflow")
                        })?;
                        Ok(NativeUnitDefinition {
                            unit_type: record
                                .and_then(|record| record.string(start))
                                .map(|bytes| NativeBytes::from(bytes.to_vec())),
                            unit_value: field_at(start, 1)
                                .zip(record)
                                .and_then(|(index, record)| record.string(index))
                                .map(|bytes| NativeBytes::from(bytes.to_vec())),
                            scale_factor: field_at(start, 2)
                                .zip(record)
                                .and_then(|(index, record)| record.number(index)),
                        })
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?,
                owners,
            })
        },
    )?;
    let views = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 410 && matches!(entry.form, 0 | 1)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let vector = |start: usize| {
                let number = |offset| {
                    field_at(start, offset)
                        .zip(record)
                        .and_then(|(index, record)| record.number(index))
                };
                [
                    record.and_then(|record| record.number(start)),
                    number(1),
                    number(2),
                ]
            };
            Ok(NativeView {
                id: format!("iges:presentation:view#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                view_number: record.and_then(|record| record.integer(1)),
                scale: record.and_then(|record| record.number(2)),
                geometry: if entry.form == 0 {
                    ViewGeometry::Orthographic {
                        model_to_view: (entry.transform > 0)
                            .then(|| format!("iges:native:transformation#D{}", entry.transform)),
                        clipping_planes: (3..9_usize)
                            .map(|index| {
                                record
                                    .and_then(|record| record.integer(index))
                                    .filter(|sequence| *sequence != 0)
                                    .and_then(|sequence| {
                                        parameter_resolver.resolve_type(
                                            entry.sequence,
                                            index,
                                            sequence,
                                            108,
                                            &[],
                                        )
                                    })
                                    .map(directory_entity)
                            })
                            .collect::<Vec<_>>(),
                    }
                } else {
                    ViewGeometry::Perspective(Box::new(PerspectiveViewGeometry {
                        view_plane_normal: vector(3),
                        view_reference_point: vector(6),
                        center_of_projection: vector(9),
                        view_up: vector(12),
                        view_plane_distance: record.and_then(|record| record.number(15)),
                        clipping_window: std::array::from_fn(|index| {
                            field_at(16_usize, index)
                                .zip(record)
                                .and_then(|(i, record)| record.number(i))
                        }),
                        depth_clipping: record.and_then(|record| record.integer(20)),
                        depth_range: std::array::from_fn(|index| {
                            field_at(21_usize, index)
                                .zip(record)
                                .and_then(|(i, record)| record.number(i))
                        }),
                    }))
                },
            })
        },
    )?;
    let view_visibility = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 402 && matches!(entry.form, 3 | 4)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let width = if entry.form == 3 { 1_usize } else { 5_usize };
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let views = CountedList::after(1, width).at(3).whole();
            let held_views = overdeclared_counts.held(entry.sequence, record, end, views);
            let view_count = held_views.unwrap_or_default();
            let entity_start = stride_at(3_usize, view_count, width);
            let declared = record.filter(|_| held_views.is_some()).and_then(|record| {
                crate::parameter::view_visibility_entity_count(record, global.global_table())
            });
            let (entity_start, entity_count) = match entity_start {
                Some(start) => (
                    Some(start),
                    overdeclared_counts
                        .within(entry.sequence, declared, (start..end).len())
                        .unwrap_or_default(),
                ),
                None => (None, 0),
            };
            Ok(NativeViewVisibility {
                id: format!("iges:presentation:view-visibility#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                form: entry.form,
                declared_view_count: record.and_then(|record| record.integer(1)),
                displays: (0..view_count)
                    .map(|index| {
                        let start = stride_at(3_usize, index, width).ok_or_else(|| {
                            CodecError::malformed("IGES view visibility index overflow")
                        })?;
                        let line_font_def_index = field_at(start, 2).ok_or_else(|| {
                            CodecError::malformed("IGES view visibility index overflow")
                        })?;
                        let color_index = field_at(start, 3).ok_or_else(|| {
                            CodecError::malformed("IGES view visibility index overflow")
                        })?;
                        let integer = |offset| {
                            field_at(start, offset)
                                .zip(record)
                                .and_then(|(i, record)| record.integer(i))
                        };
                        if let Some(color) = (entry.form == 4)
                            .then(|| record.and_then(|record| record.integer(color_index)))
                            .flatten()
                            .filter(|value| *value < 0)
                        {
                            let _color_reference = parameter_resolver.resolve_type(
                                entry.sequence,
                                color_index,
                                Pointer::Negated(color),
                                crate::profile::COLOR_DEFINITION.0,
                                crate::profile::COLOR_DEFINITION.1,
                            );
                        }
                        Ok(NativeViewDisplay {
                            view: record
                                .and_then(|record| record.integer(start))
                                .and_then(|sequence| {
                                    parameter_resolver.resolve_type(
                                        entry.sequence,
                                        start,
                                        sequence,
                                        410,
                                        &[0, 1],
                                    )
                                })
                                .map(|sequence| format!("iges:presentation:view#D{sequence}")),
                            style: if entry.form == 4 {
                                ViewDisplayStyle::Overrides {
                                    line_font: integer(1),
                                    line_font_definition: record
                                        .and_then(|record| record.integer(line_font_def_index))
                                        .filter(|sequence| *sequence != 0)
                                        .and_then(|sequence| {
                                            parameter_resolver.resolve_type(
                                                entry.sequence,
                                                line_font_def_index,
                                                sequence,
                                                crate::profile::LINE_FONT_DEFINITION.0,
                                                crate::profile::LINE_FONT_DEFINITION.1,
                                            )
                                        })
                                        .map(|sequence| {
                                            format!("iges:presentation:line-font#D{sequence}")
                                        }),
                                    color: record.and_then(|record| record.integer(color_index)),
                                    line_weight: integer(4),
                                }
                            } else {
                                ViewDisplayStyle::Inherited
                            },
                        })
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?,
                declared_entity_count: record.and_then(|record| record.integer(2)),
                entities: if let Some(entity_start) = entity_start {
                    (0..entity_count)
                        .map(|index| {
                            let token_index = field_at(entity_start, index).ok_or_else(|| {
                                CodecError::malformed("IGES view visibility index overflow")
                            })?;
                            Ok(record
                                .and_then(|record| record.integer(token_index))
                                .and_then(|sequence| {
                                    parameter_resolver.resolve_any(
                                        entry.sequence,
                                        token_index,
                                        sequence,
                                    )
                                })
                                .map(directory_entity))
                        })
                        .collect::<Result<Vec<_>, CodecError>>()?
                } else {
                    Vec::new()
                },
            })
        },
    )?;
    let segmented_visibility = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 402 && entry.form == 19),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let count =
                overdeclared_counts.counted(entry.sequence, record, end, CountedList::after(1, 6));
            let value = |index| -> Result<TokenValue, CodecError> {
                record
                    .and_then(|record| record.token(index))
                    .map_or(Ok(TokenValue::Omitted), |token| Ok(token.value.clone()))
            };
            Ok(NativeSegmentedVisibility {
                id: format!("iges:presentation:segmented-visibility#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                declared_block_count: record.and_then(|record| record.integer(1)),
                blocks: (0..count)
                    .map(|index| {
                        let start = stride_at(2_usize, index, 6_usize).ok_or_else(|| {
                            CodecError::malformed("IGES segmented visibility index overflow")
                        })?;
                        let color_index = field_at(start, 3).ok_or_else(|| {
                            CodecError::malformed("IGES segmented visibility index overflow")
                        })?;
                        let line_font_index = field_at(start, 4).ok_or_else(|| {
                            CodecError::malformed("IGES segmented visibility index overflow")
                        })?;
                        let line_weight_index = field_at(start, 5).ok_or_else(|| {
                            CodecError::malformed("IGES segmented visibility index overflow")
                        })?;
                        if let Some(color) = record
                            .and_then(|record| record.integer(color_index))
                            .filter(|value| *value < 0)
                        {
                            let _color_reference = parameter_resolver.resolve_type(
                                entry.sequence,
                                color_index,
                                Pointer::Negated(color),
                                crate::profile::COLOR_DEFINITION.0,
                                crate::profile::COLOR_DEFINITION.1,
                            );
                        }
                        if let Some(line_font) = record
                            .and_then(|record| record.integer(line_font_index))
                            .filter(|value| *value < 0)
                        {
                            let _line_font_reference = parameter_resolver.resolve_type(
                                entry.sequence,
                                line_font_index,
                                Pointer::Negated(line_font),
                                crate::profile::LINE_FONT_DEFINITION.0,
                                crate::profile::LINE_FONT_DEFINITION.1,
                            );
                        }
                        Ok(NativeSegmentDisplay {
                            view: record
                                .and_then(|record| record.integer(start))
                                .and_then(|sequence| {
                                    parameter_resolver.resolve_type(
                                        entry.sequence,
                                        start,
                                        sequence,
                                        410,
                                        &[0, 1],
                                    )
                                })
                                .map(|sequence| format!("iges:presentation:view#D{sequence}")),
                            breakpoint: field_at(start, 1)
                                .zip(record)
                                .and_then(|(i, record)| record.number(i)),
                            display_flag: field_at(start, 2)
                                .zip(record)
                                .and_then(|(i, record)| record.integer(i)),
                            color: value(color_index)?,
                            line_font: value(line_font_index)?,
                            line_weight: value(line_weight_index)?,
                        })
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?,
            })
        },
    )?;
    let drawings = collect_native_items(
        directory
            .iter()
            .filter(|entry| entry.entity_type == 404 && matches!(entry.form, 0 | 1)),
        |entry| {
            let record = by_directory.get(&entry.sequence).copied();
            let width = if entry.form == 0 { 3_usize } else { 4_usize };
            let end = record.map_or(0, |record| clamped_primary_end(entry.sequence, record));
            let views = CountedList::after(1, width).whole();
            let held_views = overdeclared_counts.held(entry.sequence, record, end, views);
            let view_count = held_views.unwrap_or_default();
            let annotation_count_index = if held_views.is_some() {
                stride_at(2_usize, view_count, width)
            } else {
                None
            };
            let annotations_start = annotation_count_index.and_then(|index| field_at(index, 1));
            let annotation_count = match annotation_count_index {
                Some(index) => overdeclared_counts.counted(
                    entry.sequence,
                    record,
                    end,
                    CountedList::after(index, 1),
                ),
                None => 0,
            };
            let declared_view_count = record.and_then(|record| record.integer(1));
            let declared_annotation_count = declared_view_count
                .and_then(|count| usize::try_from(count).ok())
                .and_then(|count| count.checked_mul(width))
                .and_then(|span| span.checked_add(2))
                .zip(record)
                .and_then(|(index, record)| record.integer(index));
            let properties = attached_properties(trailing_pointer_analysis, entry.sequence);
            let property = |form| match attached_property(properties, form, &entries, &by_directory)
            {
                PropertyRead::Value { sequence, .. } => (Some(sequence), false),
                PropertyRead::Conflicting => (None, true),
                PropertyRead::Absent | PropertyRead::Unreadable => (None, false),
            };
            let (name_property, name_ambiguous) = property(15);
            let (size_property, size_ambiguous) = property(16);
            let (units_property, units_ambiguous) = property(17);
            let ambiguous_property_forms = collect_native_items(
                [
                    (15, name_ambiguous),
                    (16, size_ambiguous),
                    (17, units_ambiguous),
                ]
                .into_iter()
                .filter_map(|(form, ambiguous)| ambiguous.then_some(form)),
                Ok,
            )?;
            Ok(NativeDrawing {
                id: format!("iges:presentation:drawing#D{}", entry.sequence),
                source_entity: directory_entity(entry.sequence),
                form: entry.form,
                declared_view_count,
                views: (0..view_count)
                    .map(|index| {
                        let start = stride_at(2_usize, index, width).ok_or_else(|| {
                            CodecError::malformed("IGES drawing view index overflow")
                        })?;
                        let number = |offset| {
                            field_at(start, offset)
                                .zip(record)
                                .and_then(|(i, record)| record.number(i))
                        };
                        Ok(NativeDrawingView {
                            view: record
                                .and_then(|record| record.integer(start))
                                .and_then(|sequence| {
                                    parameter_resolver.resolve_type(
                                        entry.sequence,
                                        start,
                                        sequence,
                                        410,
                                        &[0, 1],
                                    )
                                })
                                .map(|sequence| format!("iges:presentation:view#D{sequence}")),
                            origin: [number(1), number(2)],
                            rotation: (entry.form == 1).then(|| number(3)).flatten(),
                        })
                    })
                    .collect::<Result<Vec<_>, CodecError>>()?,
                declared_annotation_count,
                annotations: if let Some(start) = annotations_start {
                    (0..annotation_count)
                        .map(|index| {
                            let token_index = field_at(start, index).ok_or_else(|| {
                                CodecError::malformed("IGES drawing annotation index overflow")
                            })?;
                            Ok(resolve_named(
                                &parameter_resolver,
                                entry.sequence,
                                token_index,
                                record.and_then(|record| record.integer(token_index)),
                                ExpectationLabel::DrawingSpaceAnnotation,
                                |target| subordinate_annotation(target, global.global_table()),
                            )
                            .map(directory_entity))
                        })
                        .collect::<Result<Vec<_>, CodecError>>()?
                } else {
                    Vec::new()
                },
                name_property: name_property
                    .map(|sequence| format!("iges:product:property#D{sequence}")),
                name: name_property
                    .and_then(|sequence| by_directory.get(&sequence))
                    .and_then(|record| record.string(2))
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                size: size_property.and_then(|sequence| {
                    let record = by_directory.get(&sequence)?;
                    Some([record.number(2), record.number(3)])
                }),
                units_flag: units_property
                    .and_then(|sequence| by_directory.get(&sequence))
                    .and_then(|record| record.integer(2)),
                units_name: units_property
                    .and_then(|sequence| by_directory.get(&sequence))
                    .and_then(|record| record.string(3))
                    .map(|bytes| NativeBytes::from(bytes.to_vec())),
                ambiguous_property_forms,
            })
        },
    )?;
    let annotations = annotations::build(
        directory,
        (&by_directory, &entries),
        &parameter_resolver,
        &clamped_primary_end,
        &mut overdeclared_counts,
        global.global_table(),
    )?;
    let fem_entities = fem::build(
        directory,
        &by_directory,
        &parameter_resolver,
        &mut overdeclared_counts,
    )?;
    let occurrence_matrices = global
        .length_context()
        .map(|context| context.matrix_context());
    let mut malformed_definition_sequences = Vec::new();
    let mut malformed_placement_sequences = std::collections::BTreeSet::new();
    let mut all_occurrence_definitions = BTreeMap::new();
    for entry in directory
        .iter()
        .filter(|entry| matches!(entry.entity_type, 308 | 320) && entry.form == 0)
    {
        let Some(record) = by_directory.get(&entry.sequence).copied() else {
            malformed_definition_sequences.push(entry.sequence);
            continue;
        };
        let Some(count) =
            record.count_with_stride_before(3, 1, clamped_primary_end(entry.sequence, record))
        else {
            malformed_definition_sequences.push(entry.sequence);
            all_occurrence_definitions.insert(
                entry.sequence,
                OccurrenceDefinition {
                    members: Vec::new(),
                    transform: Some(Transform::identity()),
                },
            );
            continue;
        };
        let mut malformed_members = false;
        let mut members = Vec::new();
        for member in crate::entities::structure::definition_member_pointers(record, count) {
            match member.filter(|sequence| entries.contains_key(*sequence)) {
                Some(member) => members.push(member),
                None => malformed_members = true,
            }
        }
        let transform = if let Some(matrices) = occurrence_matrices {
            match entry_transform(entry, &entries, &by_directory, matrices, ctx) {
                Ok(transform) => Some(transform),
                Err(error) => {
                    error.non_resource()?;
                    malformed_placement_sequences.insert(entry.sequence);
                    None
                }
            }
        } else {
            Some(Transform::identity())
        };
        if malformed_members {
            malformed_definition_sequences.push(entry.sequence);
        }
        all_occurrence_definitions
            .insert(entry.sequence, OccurrenceDefinition { members, transform });
    }
    let mut contained_instances = BTreeSet::new();
    for sequence in all_occurrence_definitions
        .values()
        .flat_map(|definition| definition.members.iter().copied())
        .filter(|sequence| {
            entries
                .get(*sequence)
                .is_some_and(|entry| matches!(entry.entity_type, 408 | 420))
        })
    {
        contained_instances.insert(sequence);
    }
    let mut occurrence_definitions = BTreeMap::new();
    for (sequence, definition) in all_occurrence_definitions
        .into_iter()
        .filter(|(sequence, _)| {
            structure_admitted.is_none_or(|admitted| admitted.decoded.contains(sequence))
        })
    {
        occurrence_definitions.insert(sequence, definition);
    }
    let nested = directory
        .iter()
        .filter(|entry| matches!(entry.entity_type, 408 | 420) && entry.form == 0)
        .filter_map(|entry| {
            let definition = by_directory.get(&entry.sequence)?.integer(1)?;
            let definition = occurrence_definitions.get(&stated_sequence(definition)?)?;
            Some((entry.sequence, definition.members.iter().copied()))
        });
    let mut cyclic_sequences = keyed_cycles(nested).sets.concat();
    cyclic_sequences.sort_unstable();
    let mut occurrence_neutral_links = BTreeMap::<u32, Vec<String>>::new();
    for curve in &ir.geometry.curves {
        if let Some(sequence) = curve
            .source_object
            .as_ref()
            .filter(|source| source.format == cadmpeg_ir::codec_id!("iges"))
            .and_then(|_| sequences.curve(&curve.id))
        {
            push_occurrence_neutral_link(
                &mut occurrence_neutral_links,
                sequence,
                curve.id.as_str(),
            );
        }
    }
    for surface in &ir.geometry.surfaces {
        if let Some(sequence) = surface
            .source_object
            .as_ref()
            .filter(|source| source.format == cadmpeg_ir::codec_id!("iges"))
            .and_then(|_| sequences.surface(&surface.id))
        {
            push_occurrence_neutral_link(
                &mut occurrence_neutral_links,
                sequence,
                surface.id.as_str(),
            );
        }
    }
    for body in &ir.geometry.bodies {
        if let Some(sequence) = sequences.body_neutral_form(&body.id) {
            push_occurrence_neutral_link(&mut occurrence_neutral_links, sequence, body.id.as_str());
        }
    }
    for point in &ir.geometry.points {
        if let Some(sequence) = sequences.point(&point.id) {
            push_occurrence_neutral_link(
                &mut occurrence_neutral_links,
                sequence,
                point.id.as_str(),
            );
        }
    }
    let mut product_occurrences = Vec::new();
    let mut output_truncated_at = None;
    let mut depth_truncated_at = None;
    if let Some(matrices) = occurrence_matrices {
        if let Some(admission) = structure_admitted {
            for sequence in admission.placement_rejections.iter().filter_map(
                |(sequence, reason)| match reason {
                    PlacementRejection::MissingRecord
                    | PlacementRejection::InvalidDefinition
                    | PlacementRejection::InvalidPlacement => Some(*sequence),
                    PlacementRejection::InvalidMetadata { definition } => {
                        (!occurrence_definitions.contains_key(definition)).then_some(*sequence)
                    }
                },
            ) {
                malformed_placement_sequences.insert(sequence);
            }
        }
        let expansion = OccurrenceExpansion {
            entries: &entries,
            records: &by_directory,
            definitions: &occurrence_definitions,
            neutral_links: &occurrence_neutral_links,
            matrices,
            output_limit: limits.output,
            depth_limit: limits.depth,
            ctx,
        };
        if malformed_definition_sequences.is_empty() {
            for root in directory.iter().filter(|entry| {
                matches!(entry.entity_type, 408 | 420)
                    && entry.form == 0
                    && structure_admitted
                        .is_none_or(|admitted| admitted.decoded.contains(&entry.sequence))
                    && !contained_instances.contains(&entry.sequence)
            }) {
                if let Some(source_sequence) = expansion.expand(
                    root.sequence,
                    Transform::identity(),
                    &mut Vec::new(),
                    &mut product_occurrences,
                    &mut depth_truncated_at,
                    &mut malformed_placement_sequences,
                )? {
                    output_truncated_at = Some(source_sequence);
                    break;
                }
            }
        }
    }
    let issues = collect_native_items(
        [
            output_truncated_at
                .is_some()
                .then_some(ProductOccurrenceIssue::OutputLimit),
            depth_truncated_at
                .is_some()
                .then_some(ProductOccurrenceIssue::DepthLimit),
            (!cyclic_sequences.is_empty()).then_some(ProductOccurrenceIssue::Cycle),
            (!malformed_definition_sequences.is_empty())
                .then_some(ProductOccurrenceIssue::MalformedDefinition),
            (!malformed_placement_sequences.is_empty())
                .then_some(ProductOccurrenceIssue::MalformedPlacement),
        ]
        .into_iter()
        .flatten(),
        Ok,
    )?;
    let product_occurrence_expansion = [NativeProductOccurrenceExpansion {
        id: "iges:product:occurrence-expansion#state".to_string(),
        output_limit: limits.output,
        depth_limit: limits.depth,
        emitted: product_occurrences.len(),
        issues,
    }];
    let boundary_vertex_sewing =
        collect_native_items(boundary_vertex_derivations.iter(), |derivation| {
            Ok(NativeBoundaryVertex {
                id: format!(
                    "iges:topology:boundary-vertex#{}",
                    ColonsAsUnderscores(
                        derivation
                            .vertex
                            .as_str()
                            .strip_prefix("iges:model:vertex#")
                            .unwrap_or(derivation.vertex.as_str())
                    )
                ),
                source_entity: derivation.source_entity.clone(),
                vertex: derivation.vertex.as_str().to_string(),
                representative: [
                    derivation.representative.x,
                    derivation.representative.y,
                    derivation.representative.z,
                ],
                tolerance: derivation.tolerance,
                sewn: derivation
                    .source_endpoints
                    .iter()
                    .any(|endpoint| endpoint.position != derivation.representative),
                source_endpoints: collect_native_items(
                    derivation.source_endpoints.iter(),
                    |endpoint| {
                        Ok(NativeBoundaryVertexEndpoint {
                            edge: endpoint.edge.clone(),
                            endpoint: endpoint.endpoint,
                            position: [
                                endpoint.position.x,
                                endpoint.position.y,
                                endpoint.position.z,
                            ],
                        })
                    },
                )?,
            })
        })?;
    parameter_resolver.append_to(references);
    let linked = native_schedule.map_chunks(&entities, NATIVE_ITEM_CHUNK, |entity| {
        let edges = references
            .get(&entity.directory_sequence)
            .cloned()
            .unwrap_or_default();
        let links = native_directory_ids(edges.iter().filter_map(ReferenceEdge::target_sequence));
        (links, edges)
    });
    for (entity, (links, edges)) in entities.iter_mut().zip(linked) {
        entity.links = links;
        entity.references = edges;
    }
    let Some(native_entity_count) = [
        directions.len(),
        flashes.len(),
        transforms.len(),
        copious_data.len(),
        colors.len(),
        display_attributes.len(),
        line_fonts.len(),
        text_templates.len(),
        text_fonts.len(),
        definition_levels.len(),
        primitive_solids.len(),
        procedural_solids.len(),
        boolean_trees.len(),
        selected_components.len(),
        solid_assemblies.len(),
        manifold_solids.len(),
        solid_instances.len(),
        subfigure_definitions.len(),
        subfigure_instances.len(),
        network_definitions.len(),
        network_instances.len(),
        connect_points.len(),
        rectangular_arrays.len(),
        circular_arrays.len(),
        external_references.len(),
        groups.len(),
        associativities.len(),
        attribute_table_definitions.len(),
        attribute_table_instances.len(),
        product_properties.len(),
        properties.len(),
        units_data.len(),
        views.len(),
        view_visibility.len(),
        segmented_visibility.len(),
        drawings.len(),
        annotations.len(),
        fem_entities.len(),
        boundary_vertex_sewing.len(),
        product_occurrences.len(),
        product_occurrence_expansion.len(),
        macro_definitions.len(),
        macro_instances.len(),
    ]
    .into_iter()
    .map(u64_from_index)
    .try_fold(0_u64, u64::checked_add) else {
        return Err(CodecError::malformed(
            "IGES native entity count exceeds u64",
        ));
    };
    ctx.charge_entities(native_entity_count, "iges_native_entities")?;
    let result = NativeStoreResult {
        occurrence_expansion: ProductOccurrenceExpansion {
            output_truncated_at,
            depth_truncated_at,
            cyclic_sequences,
            malformed_definition_sequences,
            malformed_placement_sequences: {
                let mut sequences = Vec::new();
                sequences.extend(malformed_placement_sequences);
                sequences
            },
        },
        ambiguous_parameter_boundaries,
        overdeclared_counts: overdeclared_counts.0,
        unstatable_attribute_tables,
    };
    if !delivers_native_arenas(ctx) {
        return Ok(result);
    }
    let namespace = ir.native.own_mut(token);
    let arena_schedule = Schedule::at_once(cadmpeg_core::parallelism());
    if cards.len() > SERIALIZE_CHUNK {
        namespace.set_arena_forked(ctx, arena_schedule, "cards", &cards, SERIALIZE_CHUNK)?;
        drop(cards);
    } else {
        namespace.set_arena_from(ctx, "cards", cards)?;
    }
    namespace.set_arena_forked(ctx, native_schedule, "entities", &entities, SERIALIZE_CHUNK)?;
    drop(entities);
    namespace.set_arena_from(ctx, "directions", directions)?;
    namespace.set_arena_from(ctx, "flashes", flashes)?;
    if transforms.len() > SERIALIZE_CHUNK {
        namespace.set_arena_forked(
            ctx,
            arena_schedule,
            "transformations",
            &transforms,
            SERIALIZE_CHUNK,
        )?;
        drop(transforms);
    } else {
        namespace.set_arena_from(ctx, "transformations", transforms)?;
    }
    if copious_data.len() > SERIALIZE_CHUNK {
        namespace.set_arena_forked(
            ctx,
            arena_schedule,
            "copious_data",
            &copious_data,
            SERIALIZE_CHUNK,
        )?;
        drop(copious_data);
    } else {
        namespace.set_arena_from(ctx, "copious_data", copious_data)?;
    }
    namespace.set_arena_from(ctx, "colors", colors)?;
    namespace.set_arena_forked(
        ctx,
        native_schedule,
        "display_attributes",
        &display_attributes,
        SERIALIZE_CHUNK,
    )?;
    drop(display_attributes);
    namespace.set_arena_from(ctx, "line_fonts", line_fonts)?;
    namespace.set_arena_from(ctx, "text_templates", text_templates)?;
    namespace.set_arena_from(ctx, "text_fonts", text_fonts)?;
    namespace.set_arena_from(ctx, "definition_levels", definition_levels)?;
    namespace.set_arena_from(ctx, "primitive_solids", primitive_solids)?;
    namespace.set_arena_from(ctx, "procedural_solids", procedural_solids)?;
    namespace.set_arena_from(ctx, "boolean_trees", boolean_trees)?;
    namespace.set_arena_from(ctx, "selected_components", selected_components)?;
    namespace.set_arena_from(ctx, "solid_assemblies", solid_assemblies)?;
    namespace.set_arena_from(ctx, "manifold_solids", manifold_solids)?;
    namespace.set_arena_from(ctx, "solid_instances", solid_instances)?;
    namespace.set_arena_from(ctx, "subfigure_definitions", subfigure_definitions)?;
    namespace.set_arena_from(ctx, "subfigure_instances", subfigure_instances)?;
    namespace.set_arena_from(ctx, "network_definitions", network_definitions)?;
    namespace.set_arena_from(ctx, "network_instances", network_instances)?;
    namespace.set_arena_from(ctx, "connect_points", connect_points)?;
    namespace.set_arena_from(ctx, "rectangular_arrays", rectangular_arrays)?;
    namespace.set_arena_from(ctx, "circular_arrays", circular_arrays)?;
    namespace.set_arena_from(ctx, "external_references", external_references)?;
    namespace.set_arena_from(ctx, "groups", groups)?;
    namespace.set_arena_from(ctx, "associativities", associativities)?;
    namespace.set_arena_from(
        ctx,
        "attribute_table_definitions",
        attribute_table_definitions,
    )?;
    namespace.set_arena_from(ctx, "attribute_table_instances", attribute_table_instances)?;
    namespace.set_arena_from(ctx, "product_properties", product_properties)?;
    if properties.len() > SERIALIZE_CHUNK {
        namespace.set_arena_forked(
            ctx,
            arena_schedule,
            "properties",
            &properties,
            SERIALIZE_CHUNK,
        )?;
        drop(properties);
    } else {
        namespace.set_arena_from(ctx, "properties", properties)?;
    }
    namespace.set_arena_from(ctx, "units_data", units_data)?;
    namespace.set_arena_from(ctx, "views", views)?;
    namespace.set_arena_from(ctx, "view_visibility", view_visibility)?;
    namespace.set_arena_from(ctx, "segmented_visibility", segmented_visibility)?;
    namespace.set_arena_from(ctx, "drawings", drawings)?;
    if annotations.len() > SERIALIZE_CHUNK {
        namespace.set_arena_forked(
            ctx,
            arena_schedule,
            "annotations",
            &annotations,
            SERIALIZE_CHUNK,
        )?;
        drop(annotations);
    } else {
        namespace.set_arena_from(ctx, "annotations", annotations)?;
    }
    namespace.set_arena_from(ctx, "fem_entities", fem_entities)?;
    if !boundary_vertex_sewing.is_empty() {
        if boundary_vertex_sewing.len() > SERIALIZE_CHUNK {
            namespace.set_arena_forked(
                ctx,
                arena_schedule,
                "boundary_vertex_sewing",
                &boundary_vertex_sewing,
                SERIALIZE_CHUNK,
            )?;
            drop(boundary_vertex_sewing);
        } else {
            namespace.set_arena_from(ctx, "boundary_vertex_sewing", boundary_vertex_sewing)?;
        }
    }
    if product_occurrences.len() > SERIALIZE_CHUNK {
        namespace.set_arena_forked(
            ctx,
            arena_schedule,
            "product_occurrences",
            &product_occurrences,
            SERIALIZE_CHUNK,
        )?;
        drop(product_occurrences);
    } else {
        namespace.set_arena_from(ctx, "product_occurrences", product_occurrences)?;
    }
    namespace.set_arena_from(
        ctx,
        "product_occurrence_expansion",
        product_occurrence_expansion,
    )?;
    if !macro_definitions.is_empty() {
        namespace.set_arena_from(ctx, "macro_definitions", macro_definitions)?;
    }
    if !macro_instances.is_empty() {
        namespace.set_arena_from(ctx, "macro_instances", macro_instances)?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests;
