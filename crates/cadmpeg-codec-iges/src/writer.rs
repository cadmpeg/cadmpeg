// SPDX-License-Identifier: Apache-2.0
//! Bounded IGES Fixed ASCII writing.
//!
//! An unchanged decode with a verified document baseline replays its retained
//! source image byte for byte. Otherwise the semantic writer emits the current
//! supported neutral profile and refuses unsupported models or native records.
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use crate::card::write::CardWriter;
use crate::directory::{integer_field, render_field};
use crate::entities::curve_conversion::{ANGULAR_TOLERANCE, TURN_ARCS};
use crate::entities::geometry::{
    classify_control_point_plane, curve_is_line, distance_coincides, spline_plane_tolerance,
    ControlPointPlane, SourceObjectId,
};
use crate::entities::surfaces::surface_boundary_is_closed;
use crate::entities::{affine_parameter_map, directrix_file_interval};
use crate::ids::DirectoryId;
use crate::loss::IgesLossCode;
use cadmpeg_core::bytes::{splice, Splice};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NamedCount;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::required_edge_ends;
use cadmpeg_ir::codec::write::{
    output_empty, ArenaCoverage, ArenaDisposition, ArenaDispositions, ExportBody,
    NativeDispositions, WritePath,
};
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::eval::end_order::{chain_follows, sense_from_inside, EndOrder};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::model_surface_point;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::nurbs::homogeneous::RANGE_ROUNDING;
use cadmpeg_ir::geometry::nurbs::solved::SplineFormError;
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsError, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes, SurfaceParameterAxis,
};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry, PcurveNurbs};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{
    BodyId, CoedgeId, CurveId, FaceId, Identity, PointId, ShellId, SurfaceId, VertexId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::queries::carrier_display::CarrierRef;
use cadmpeg_ir::report::{
    export::{CensusBasis, EntityCensus},
    loss::LossNote,
};
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::scalar::IncreasingParameterInterval;
use cadmpeg_ir::scalar::{FinitePoint2, FiniteVector, OrthonormalFrame3};
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::schema::EntitySchema;
use cadmpeg_ir::topology::loop_order::open_joints;
use cadmpeg_ir::topology::radial_rings::ring;
use cadmpeg_ir::topology::shell_components::{connected_faces, Join};
use cadmpeg_ir::topology::{
    BodyKind, Coedge, Color, Edge, FaceBoundary, Loop, LoopBoundaryRole, PcurveUse, Region, Sense,
    Shell,
};
use cadmpeg_ir::CadIr;
use cadmpeg_lower::edge_ranges::{edges_with_directed_uses, state_edge_ranges, EdgeRangeNotes};
use cadmpeg_lower::solved_carriers::solved_where;
use cadmpeg_lower::solved_form_pcurves::{undrawn_message, with_redrawn_pcurves};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::f64::consts::TAU;
use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use records::{
    edge_allowance, in_id_order, required, use_allowance, vertex_allowance, ModelRecords,
    TopologyIndex,
};

const EPS_WRITE_POSITION: f64 = 1.0e-8;
const EPS_WRITE_DEGENERATE: f64 = 1.0e-10;

const WRITER_ENDPOINT_RELATIVE_TOLERANCE: f64 = EPS_WRITE_POSITION;
#[derive(Clone, Copy)]
enum EntityStatus {
    Independent,
    Definition,
    PhysicallyDependent,
    LogicallyDependent,
    BothDependent,
    PhysicallyDependentEdgeList,
    ParameterCurve,
    Annotation,
    AnnotationComponent,
}

impl EntityStatus {
    const fn is_physically_dependent(self) -> bool {
        matches!(
            self,
            Self::PhysicallyDependent
                | Self::BothDependent
                | Self::PhysicallyDependentEdgeList
                | Self::ParameterCurve
                | Self::AnnotationComponent
        )
    }

    const fn as_field(self) -> &'static str {
        match self {
            Self::Independent => "00000000",
            Self::Definition => "00000200",
            Self::PhysicallyDependent => "00010000",
            Self::LogicallyDependent => "00020000",
            Self::BothDependent => "00030000",
            Self::PhysicallyDependentEdgeList => "00010001",
            Self::ParameterCurve => "00010500",
            Self::Annotation => "00000100",
            Self::AnnotationComponent => "00010100",
        }
    }
}

const BOUNDARY_PREFERENCE_MODEL_CURVES: i32 = 1;
const CURVE_ON_SURFACE_CREATION_UNSPECIFIED: i32 = 0;
const CURVE_ON_SURFACE_PREFERENCE_MODEL_CURVE: i32 = 2;
const WRITER_SENDER_PRODUCT: &str = "cadmpeg";
const WRITER_NATIVE_FILE_NAME: &str = "generated.igs";
const WRITER_NATIVE_SYSTEM_ID: &str = "cadmpeg";
const WRITER_PREPROCESSOR_VERSION: &str = "0.1";
const WRITER_INTEGER_REPRESENTATION_BITS: i64 = 32;
const WRITER_SINGLE_PRECISION_MAGNITUDE: i64 = 38;
const WRITER_SINGLE_PRECISION_SIGNIFICANCE: i64 = 6;
const WRITER_DOUBLE_PRECISION_MAGNITUDE: i64 = 308;
const WRITER_DOUBLE_PRECISION_SIGNIFICANCE: i64 = 17;
const WRITER_MODEL_SPACE_SCALE: &str = "1.0";
const WRITER_UNITS_FLAG: i64 = 2;
const WRITER_UNITS_NAME: &str = "MM";
const WRITER_MAXIMUM_LINE_WEIGHT_GRADATIONS: i64 = 1;
const WRITER_MAXIMUM_LINE_WIDTH: &str = "1.0";
const WRITER_AUTHOR_NAME: &str = "author";
const WRITER_AUTHOR_ORGANIZATION: &str = "cadmpeg";
const WRITER_DRAFTING_STANDARD_FLAG: i64 = 0;

const fn is_ascii_text(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if !bytes[index].is_ascii() {
            return false;
        }
        index += 1;
    }
    true
}

/// Every writer global string is ASCII. `global_hollerith` states a byte count,
/// and a Hollerith count states characters, so the two agree only for ASCII.
const _: () = assert!(
    is_ascii_text(WRITER_SENDER_PRODUCT)
        && is_ascii_text(WRITER_NATIVE_FILE_NAME)
        && is_ascii_text(WRITER_NATIVE_SYSTEM_ID)
        && is_ascii_text(WRITER_PREPROCESSOR_VERSION)
        && is_ascii_text(WRITER_UNITS_NAME)
        && is_ascii_text(WRITER_AUTHOR_NAME)
        && is_ascii_text(WRITER_AUTHOR_ORGANIZATION)
);

const WRITER_ENTITY_TYPES: &[u32] = &[
    100, 102, 104, 106, 108, 110, 116, 120, 122, 123, 124, 126, 128, 141, 142, 143, 144, 186, 190,
    192, 194, 196, 198, 202, 206, 212, 214, 216, 218, 222, 308, 314, 406, 408, 502, 504, 508, 510,
    514,
];

mod annotations;
mod assemblies;
mod bounded_faces;
mod covered_uses;
mod degrade;
mod dispositions;
use degrade::{named, naming, Unwritten};
mod exact;
mod mixed_shells;
mod open_solids;
mod placement;
mod pole_edges;
mod rational_support;
mod shell_groups;
mod source_global;
mod subset_carriers;
pub(crate) mod target;
mod turn_cut;
mod uneven_pcurves;
mod unjoined;
mod unwritable_uses;
mod vertex_loops;
mod wire_bodies;

fn body(
    bytes: Vec<u8>,
    write_path: WritePath,
    coverage: ArenaCoverage,
    native: NativeDispositions,
    losses: Vec<LossNote>,
    note: &str,
    counts: BTreeMap<String, usize>,
) -> ExportBody {
    {
        let mut body = ExportBody::new(
            bytes,
            EntityCensus {
                counts: cadmpeg_ir::CensusKey::count_map(counts),
                ..EntityCensus::new(CensusBasis::TargetRecords)
            },
            write_path,
            coverage,
            native,
        );
        body.losses = losses;
        body.notes = vec![note.into()];
        body
    }
}

const SYNTHESIS_COVERAGE: ArenaDispositions = {
    use ArenaDisposition::{Dropped, Omitted, Reported, Written};
    ArenaDispositions {
        bodies: Written,
        regions: Written,
        shells: Written,
        faces: Written,
        loops: Written,
        coedges: Written,
        edges: Reported,
        vertices: Reported,
        points: Reported,
        surfaces: Reported,
        curves: Reported,
        subds: Omitted,
        pcurves: Written,
        procedural_surfaces: Reported,
        procedural_curves: Dropped,
        assets: Omitted,
        product_definitions: Reported,
        occurrences: Reported,
        drawings: Omitted,
        tessellations: Omitted,
        point_clouds: Omitted,
        saved_views: Omitted,
        appearances: Reported,
        appearance_bindings: Reported,
        attributes: Omitted,
        pmi: Reported,
        presentation_layers: Omitted,
        physical_materials: Omitted,
        mass_properties: Omitted,
        rigid_bodies: Omitted,
        colliders: Omitted,
        articulations: Omitted,
        physics_scenes: Omitted,
        solver_settings: Omitted,
        declared_measures: Omitted,
        design: cadmpeg_ir::codec::write::DesignArenaDispositions::uniform(Omitted),
        process: cadmpeg_ir::codec::write::ProcessArenaDispositions::uniform(Omitted),
    }
};

fn counts_for_ir(token: NativeToken, ir: &CadIr) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    if let Some(namespace) = ir.native.own(token) {
        if let Some(records) = namespace.arenas().get("entities") {
            for record in records {
                if let Some(entity_type) =
                    record.field("entity_type").and_then(|value| value.as_i64())
                {
                    *counts.entry(format!("{entity_type}_entity")).or_insert(0) += 1;
                }
            }
        }
    }
    if counts.is_empty() {
        counts.insert("116_point".into(), ir.geometry.points.len());
    }
    counts
}

struct Synthesis {
    bytes: Vec<u8>,
    counts: BTreeMap<String, usize>,
    entities: Vec<Entity>,
    /// The colour and blank status the Directory entry of each entity that
    /// carries a body or a face, or of a Type 314 that states a source
    /// colour number, states, by entity index.
    presented: BTreeMap<usize, dispositions::Presented>,
    split_bodies: BTreeMap<BodyId, BodyId>,
    losses: Vec<LossNote>,
}

impl Synthesis {
    fn source_body<'a>(&'a self, body: &'a BodyId) -> &'a BodyId {
        self.split_bodies.get(body).unwrap_or(body)
    }
}

struct Presentation {
    label: Option<String>,
    name: Option<String>,
    color: DirectoryColor,
    /// The text and the restated source of the Type 314 the colour is
    /// written as, when the colour is a source colour definition.
    color_definition: Option<ColorDefinition>,
    visible: Option<bool>,
    body: Option<BodyId>,
    face: Option<FaceId>,
}

struct ColorDefinition {
    name: Option<String>,
    /// The appearance of the source Type 314, when the written Type 314
    /// states its colour and its name.
    restates: Option<String>,
    /// The percentages and the Directory colour number of the restated
    /// source Type 314, when its colour definition record states the colour.
    source: Option<SourceColor>,
}

struct SourceColor {
    percents: [f64; 3],
    number: Option<i64>,
}

#[derive(Clone, Copy)]
enum DirectoryColor {
    Standard(i64),
    Custom(Color),
    Definition(usize),
}

#[derive(Clone, Copy)]
enum PresentationOwner<'a> {
    Body(&'a cadmpeg_ir::topology::Body),
    Face(&'a cadmpeg_ir::topology::Face),
}

/// The presentation of an entity that is known by its name and colour alone.
fn named_presentation(
    name: Option<&str>,
    (color, color_definition): (DirectoryColor, Option<ColorDefinition>),
) -> Presentation {
    let name = name.filter(|name| writable_name(name));
    let label = name.filter(|name| name.len() <= 8 && name.trim() == *name);
    Presentation {
        label: label.map(str::to_owned),
        name: name.map(str::to_owned),
        color,
        color_definition,
        visible: None,
        body: None,
        face: None,
    }
}

fn presentation(
    token: NativeToken,
    ir: &CadIr,
    display: &DisplayIndex<'_>,
    owner: PresentationOwner<'_>,
) -> Presentation {
    let (name, color, visible, body, face) = match owner {
        PresentationOwner::Body(body) => (
            body.name.as_deref(),
            directory_color(token, ir, display, &body.id, body.color),
            body.visible,
            Some(body.id.clone()),
            None,
        ),
        PresentationOwner::Face(face) => (
            face.name.as_deref(),
            directory_color(token, ir, display, &face.id, face.color),
            None,
            None,
            Some(face.id.clone()),
        ),
    };
    Presentation {
        visible,
        body,
        face,
        ..named_presentation(name, color)
    }
}

/// The body presentation of the Type 143 or 144 that writes `face` of
/// `body`: its one Directory colour states the colour of the face and of the
/// sheet body that a decode generates for it, so it states the face colour
/// where the face has one.
fn trimmed_face_presentation(
    token: NativeToken,
    ir: &CadIr,
    display: &DisplayIndex<'_>,
    body: &cadmpeg_ir::topology::Body,
    face: &cadmpeg_ir::topology::Face,
) -> Presentation {
    let mut presentation = presentation(token, ir, display, PresentationOwner::Body(body));
    if face.color.is_some() {
        let (color, color_definition) = directory_color(token, ir, display, &face.id, face.color);
        presentation.color = color;
        presentation.color_definition = color_definition;
    }
    presentation.face = Some(face.id.clone());
    presentation
}

/// The Directory colour of `color` on the entity that writes `target`: a
/// standard colour number, or a Type 314 for every other colour and for a
/// colour that a binding of the whole of `target` names by a source Type 314.
fn directory_color(
    token: NativeToken,
    ir: &CadIr,
    display: &DisplayIndex<'_>,
    target: &impl AsRef<Identity>,
    color: Option<Color>,
) -> (DirectoryColor, Option<ColorDefinition>) {
    let Some(color) = color else {
        return (DirectoryColor::Standard(0), None);
    };
    let number = match (color.r(), color.g(), color.b()) {
        (0.0, 0.0, 0.0) => 1,
        (1.0, 0.0, 0.0) => 2,
        (0.0, 1.0, 0.0) => 3,
        (0.0, 0.0, 1.0) => 4,
        (1.0, 1.0, 0.0) => 5,
        (1.0, 0.0, 1.0) => 6,
        (0.0, 1.0, 1.0) => 7,
        (1.0, 1.0, 1.0) => 8,
        _ => 0,
    };
    let definition = bound_color_definition(token, ir, display, target, color);
    if number == 0 || definition.is_some() {
        (DirectoryColor::Custom(color), definition)
    } else {
        (DirectoryColor::Standard(number), None)
    }
}

/// The appearance that a binding of the whole of `target` names with `color`,
/// when it is a source Type 314 or has a name that a Type 314 can write. Its
/// name is written when every byte is printable ASCII, and the written Type
/// 314 then states the appearance.
fn bound_color_definition(
    token: NativeToken,
    ir: &CadIr,
    display: &DisplayIndex<'_>,
    target: &impl AsRef<Identity>,
    color: Color,
) -> Option<ColorDefinition> {
    let appearance = display
        .bindings(target)
        .iter()
        .filter_map(|binding| display.appearance(binding))
        .find(|appearance| {
            appearance.base_color == Some(color)
                && (dispositions::color_definition_sequence(appearance.id.as_str()).is_some()
                    || appearance.name.as_deref().is_some_and(writable_name))
        })?;
    let name = appearance.name.clone();
    let writable = name.as_deref().is_none_or(writable_name);
    Some(ColorDefinition {
        name: name.filter(|_| writable),
        restates: writable.then(|| appearance.id.as_str().to_owned()),
        source: writable
            .then(|| source_color(token, ir, appearance.id.as_str(), color))
            .flatten(),
    })
}

/// The percentages and the standard Directory colour number of the source
/// Type 314 whose appearance is `appearance`, when its colour definition
/// record states the red, green, and blue of `color`.
fn source_color(
    token: NativeToken,
    ir: &CadIr,
    appearance: &str,
    color: Color,
) -> Option<SourceColor> {
    let sequence = dispositions::color_definition_sequence(appearance)?;
    let id = format!("iges:presentation:color#D{sequence}");
    let record = ir
        .native
        .own(token)?
        .arenas()
        .get("colors")?
        .iter()
        .find(|record| record.id() == id)?;
    let percent = |field: &str| record.field(field).and_then(|value| value.as_f64());
    let percents = [
        percent("red_percent")?,
        percent("green_percent")?,
        percent("blue_percent")?,
    ];
    let [red, green, blue] = percents.map(|percent| percent / 100.0);
    if Color::new(red, green, blue, 1.0) != dispositions::opaque(color) {
        return None;
    }
    let number = record
        .field("fallback_color_number")
        .and_then(|value| value.as_i64())
        .filter(|number| (1..=8).contains(number));
    Some(SourceColor { percents, number })
}

/// The percentage a Type 314 states for a colour component, which the reader
/// divides by 100: the shortest decimal it reads back as `component`, so a
/// component read from a percentage such as 29 writes that percentage and not
/// `0.29 * 100`, 28.999999999999996. Where no percentage reads back as
/// `component`, it is `component * 100`, which reads back within one unit in
/// the last place.
fn color_percent(component: f64) -> f64 {
    cadmpeg_ir::math::shortest_decimal(component * 100.0, |percent| percent / 100.0 == component)
}

fn writable_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_graphic() || byte == b' ')
}

/// Writes a Type 314 for each distinct colour definition the presentations
/// state, and points each presentation at its Type 314. A Type 314 that
/// restates a source Type 314 states its Directory colour number, and its
/// index is returned.
fn append_color_definitions(
    entities: &mut Vec<Entity>,
    presentations: &mut BTreeMap<usize, Presentation>,
) -> Result<Vec<usize>, CodecError> {
    let mut written = BTreeMap::<(String, Option<String>), usize>::new();
    let mut numbered = BTreeMap::new();
    for presentation in presentations.values_mut() {
        let DirectoryColor::Custom(color) = presentation.color else {
            continue;
        };
        let definition = presentation.color_definition.as_ref();
        let percents = definition
            .and_then(|definition| definition.source.as_ref())
            .map_or_else(
                || [color.r(), color.g(), color.b()].map(color_percent),
                |source| source.percents,
            );
        let components = percents
            .map(|percent| finite(percent, "color percentage"))
            .into_iter()
            .collect::<Result<Vec<_>, _>>()?;
        let name = definition
            .and_then(|definition| definition.name.as_deref())
            .map_or_else(String::new, |name| format!("{}H{name}", name.len()));
        let parameters = format!(
            "{},{},{},{name};",
            number(components[0]),
            number(components[1]),
            number(components[2])
        );
        let restates = definition.and_then(|definition| definition.restates.clone());
        let entity_index =
            *written
                .entry((parameters, restates))
                .or_insert_with_key(|(parameters, restates)| {
                    let index = entities.len();
                    entities.push(Entity {
                        type_code: 314,
                        form: 0,
                        label: "COLOR",
                        status: EntityStatus::Definition,
                        parameter_body: parameters.clone().into_bytes(),
                        extent: NO_COORDINATES,
                        transform: None,
                        restates: restates.iter().cloned().collect(),
                        spline_claims: None,
                    });
                    index
                });
        if let Some(number) = definition
            .and_then(|definition| definition.source.as_ref())
            .and_then(|source| source.number)
        {
            numbered.insert(entity_index, number);
        }
        presentation.color = DirectoryColor::Definition(entity_index);
    }
    for (index, number) in &numbered {
        presentations.insert(
            *index,
            Presentation {
                label: None,
                name: None,
                color: DirectoryColor::Standard(*number),
                color_definition: None,
                visible: None,
                body: None,
                face: None,
            },
        );
    }
    Ok(numbered.into_keys().collect())
}

fn append_name_properties(
    entities: &mut Vec<Entity>,
    presentations: &BTreeMap<usize, Presentation>,
) -> Result<(), CodecError> {
    if presentations
        .values()
        .all(|presentation| presentation.name.is_none())
    {
        return Ok(());
    }
    let mut next_sequence = directory_sequences(entities)?
        .last()
        .map_or(Some(1), |last| last.checked_add(2))
        .ok_or_else(|| CodecError::NotImplemented("IGES directory sequence overflows".into()))?;
    for (owner_index, presentation) in presentations {
        let Some(name) = &presentation.name else {
            continue;
        };
        let owner = entities.get_mut(*owner_index).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES body owner index {owner_index} is missing"
            ))
        })?;
        if !owner.parameter_body.ends_with(b";") {
            return Err(CodecError::Malformed(
                "IGES body owner has no Parameter Data terminator".into(),
            ));
        }
        owner.parameter_body.pop();
        owner
            .parameter_body
            .extend_from_slice(format!(",0,1,{next_sequence};").as_bytes());
        let restates = presentation
            .body
            .iter()
            .map(|body| body.as_str().to_owned())
            .chain(
                presentation
                    .face
                    .iter()
                    .filter(|_| presentation.body.is_none())
                    .map(|face| face.as_str().to_owned()),
            )
            .collect();
        entities.push(Entity {
            type_code: 406,
            form: 15,
            label: "NAME",
            status: EntityStatus::PhysicallyDependent,
            parameter_body: format!("1,{}H{name};", name.len()).into_bytes(),
            extent: NO_COORDINATES,
            transform: None,
            restates,
            spline_claims: None,
        });
        next_sequence = next_sequence.checked_add(2).ok_or_else(|| {
            CodecError::NotImplemented("IGES directory sequence overflows".into())
        })?;
    }
    Ok(())
}

/// The entities of one document, before the writer joins them with those of
/// another part of the same file.
struct WrittenPart {
    /// The entities, whose references name an index in this list.
    entities: Vec<Entity>,
    /// The Directory display fields by entity index.
    presentations: BTreeMap<usize, Presentation>,
    minimum_resolution: f64,
    losses: Vec<LossNote>,
}

/// The file that holds `ir` as one part.
fn synthesize(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    version: crate::IgesVersion,
) -> Result<Synthesis, Unwritten> {
    let (complete, mut losses) = complete_topology(ctx, ir, version)?;
    let ir = complete.as_ref();
    let part = written_part(ctx, token, ir, version)?;
    let mut synthesis = joined_parts(ctx, token, ir, vec![part], version)?;
    losses.append(&mut synthesis.losses);
    synthesis.losses = losses;
    Ok(synthesis)
}

/// `ir` with a spline for each carrier that only a construction states, without
/// its cage bodies and its partial topology, with each edge that is one point as
/// a use of its vertex, and with each solid that does not close as a sheet, with
/// the losses of these steps. IGES holds no cage, so a cage body is not written
/// either (§5.6); the `subds` coverage charges the cage.
fn complete_topology<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    version: crate::IgesVersion,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>), CodecError> {
    let is_placed = (ir.geometry.bodies.iter()).any(|body| body.transform.is_some());
    let solved = solved_where(ctx, ir, |surface| {
        is_placed
            || !ir.geometry.procedural_surfaces.iter().any(|procedural| {
                is_native_surface_construction(
                    &surface.geometry,
                    &procedural.id,
                    procedural.definition(),
                )
            })
    });
    let cageless =
        cadmpeg_ir::codec::write::without_cage_bodies(solved.as_ref()).map_or(solved, Cow::Owned);
    let form = if version.defines_open_shells() {
        "it is written as shells in no manifold solid"
    } else {
        "its faces are written as trimmed surfaces"
    };
    let complete =
        cadmpeg_ir::codec::write::without_partial_topology(ctx, cageless.as_ref(), "IGES", form)?;
    let (complete, mut losses) = match complete {
        Some((complete, losses)) => (Cow::Owned(complete), losses),
        None => (cageless, Vec::new()),
    };
    let (complete, omitted) = pole_edges::point_edges_as_vertex_uses(ctx, complete)?;
    losses.extend(omitted);
    if !version.defines_solids() {
        return Ok((complete, losses));
    }
    let (complete, open) = open_solids::as_sheets(complete);
    losses.extend(open);
    Ok((complete, losses))
}

/// The file that holds `parts`, the written parts of `ir`, in their order.
fn joined_parts(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    parts: Vec<WrittenPart>,
    version: crate::IgesVersion,
) -> Result<Synthesis, CodecError> {
    let mut entities = Vec::new();
    let mut presentations = BTreeMap::new();
    let mut losses = Vec::new();
    let mut minimum_resolution = ir.tolerances.linear.get();
    for mut part in parts {
        minimum_resolution = minimum_resolution.max(part.minimum_resolution);
        losses.append(&mut part.losses);
        append_part(&mut entities, &mut presentations, part)?;
    }
    annotations::append(ir, version, &mut entities, &mut presentations, &mut losses)?;
    let mut presented = presentations
        .iter()
        .map(|(index, presentation)| (*index, dispositions::Presented::of(presentation)))
        .collect::<BTreeMap<_, _>>();
    for index in append_color_definitions(&mut entities, &mut presentations)? {
        if let Some(presentation) = presentations.get(&index) {
            presented.insert(index, dispositions::Presented::of(presentation));
        }
    }
    resolve_entity_references(&mut entities)?;
    append_name_properties(&mut entities, &presentations)?;
    if entities.is_empty() {
        losses.push(output_empty(
            "the written IGES file holds no entity: the document states no geometry this \
             writer encodes",
        ));
    }

    if let Some(loss) = minimum_resolution_loss(ir, minimum_resolution) {
        losses.push(loss);
    }
    state_spline_claims(ctx, &mut entities, minimum_resolution, &mut losses)?;
    let counts = entity_counts(&entities);
    let bytes = encode_file(
        &entities,
        &presentations,
        version,
        minimum_resolution,
        &source_global::GlobalRestatement::of(token, ir, version),
        &mut losses,
    )?;
    Ok(Synthesis {
        bytes,
        counts,
        entities,
        presented,
        split_bodies: BTreeMap::new(),
        losses,
    })
}

fn append_part(
    entities: &mut Vec<Entity>,
    presentations: &mut BTreeMap<usize, Presentation>,
    part: WrittenPart,
) -> Result<(), CodecError> {
    let offset = entities.len();
    for mut entity in part.entities {
        if offset != 0 {
            entity.parameter_body = with_references(&entity.parameter_body, |index| {
                index
                    .checked_add(offset)
                    .map(reference_marker)
                    .ok_or_else(|| CodecError::Malformed("IGES entity index overflows".into()))
            })?;
        }
        entities.push(entity);
    }
    presentations.extend(
        part.presentations
            .into_iter()
            .map(|(index, value)| (offset + index, value)),
    );
    Ok(())
}

/// The entities that state `ir`, which holds complete topology only, with the
/// losses of the write.
fn written_part(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &CadIr,
    version: crate::IgesVersion,
) -> Result<WrittenPart, Unwritten> {
    let mut metadata_losses = Vec::new();
    for pcurve in &ir.geometry.pcurves {
        let fields = [
            (pcurve.wrapper_reversed().is_some(), "wrapper reversal"),
            (pcurve.native_tail_flags().is_some(), "native tail flags"),
            (pcurve.uv_offset().is_some(), "source UV offset"),
            (
                pcurve.fit_tolerance().is_some(),
                "parameter-space fit tolerance",
            ),
        ]
        .into_iter()
        .filter_map(|(present, name)| present.then_some(name))
        .collect::<Vec<_>>();
        if !fields.is_empty() {
            metadata_losses.push(
                IgesLossCode::WriterPcurveMetadataNotRepresented.note(format!(
                    "IGES does not encode {} of pcurve {}",
                    fields.join(", "),
                    pcurve.id
                )),
            );
        }
    }
    let mut range_losses = Vec::new();
    let directed = edges_with_directed_uses(&ir.geometry);
    let ranged = state_edge_ranges(
        ctx,
        ir,
        |edge| directed.contains(&edge.id),
        " model length units",
        &EdgeRangeNotes {
            widened: |text| IgesLossCode::VertexToleranceWidened.note(text),
            assumed: |text| IgesLossCode::WriterEdgeRangeAssumed.note(text),
        },
        &mut range_losses,
    )?;
    let lowering = cadmpeg_lower::subset_lowering::lower_subset_curves(ranged.as_ref(), |curve| {
        curve
            .geometry
            .solved()
            .is_none_or(|solved| flatten_curve(solved).is_err())
    });
    let unlowered = lowering
        .unlowered
        .into_iter()
        .map(|subset| naming(subset.curve.as_str())(subset.error))
        .collect();
    if let Some(unwritten) = Unwritten::together(unlowered) {
        return Err(unwritten);
    }
    let subset_bounded = subset_carriers::bound_subset_carriers(lowering.ir.as_ref());
    let even = uneven_pcurves::without_uneven_pcurves(ctx, subset_bounded.as_ref())
        .map_err(CodecError::from)?;
    let resolved = placement::resolve_placed_surfaces(even.as_ref());
    let (poles, pole_losses) =
        pole_edges::pole_edges_as_vertex_uses(ctx, resolved.as_ref()).map_err(CodecError::from)?;
    let brep = has_brep_topology(poles.as_ref());
    let bounded =
        unwritable_uses::bound_or_omit_uses(ctx, poles.as_ref(), brep).map_err(CodecError::from)?;
    let covered = covered_uses::covered_pcurve_uses(bounded.ir.as_ref());
    let (covered, undrawn) =
        with_redrawn_pcurves(EvaluationAdmission::Write(ctx), covered).map_err(CodecError::from)?;
    let formed = unwritable_uses::omit_formless_uses(covered.as_ref(), brep);
    let near = unwritable_uses::omit_apart_uses(ctx, formed.ir.as_ref(), brep)?;
    let dissimilar = placement::dissimilar_supports(near.ir.as_ref());
    let signed = signed_supports(near.ir.as_ref());
    let admitted =
        |surface: &str| !brep || dissimilar.contains(surface) || signed.contains(surface);
    let covered = covered_uses::pcurves_by_chart(near.ir.as_ref(), admitted, !brep);
    let (covered, classification_losses) = if brep {
        (Cow::Borrowed(covered.as_ref()), Vec::new())
    } else {
        bounded_faces::classified_loops(ctx, covered.as_ref(), version)?
    };
    let (stated, band_losses) = exact::state_pcurves(ctx, covered.as_ref(), admitted)?;
    let without_pcurve = stated
        .geometry
        .coedges
        .iter()
        .filter(|coedge| coedge.pcurves.is_empty())
        .map(|coedge| &coedge.id)
        .collect::<BTreeSet<_>>();
    let unwritable_losses = bounded
        .losses
        .into_iter()
        .chain(formed.losses)
        .chain(near.losses)
        .filter(|(coedge, _)| without_pcurve.contains(coedge))
        .map(|(_, loss)| loss)
        .collect::<Vec<_>>();
    let (restated, mut omitted_pcurves, seam_cuts) =
        rational_support::rational_analytic_supports(ctx, stated.as_ref(), admitted)?;
    omitted_pcurves.extend(band_losses);
    let (placed, placement_losses) = placement::placed_bodies(ctx, restated.as_ref())?;
    let wire_bodies::Restated {
        document: unwired,
        kept: restated_curves,
        losses: wire_losses,
    } = wire_bodies::wire_bodies_as_free_records(ctx, token, placed.as_ref())?;
    let forward = exact::forward_normals(unwired.as_ref());
    let oriented = if brep {
        Cow::Borrowed(forward.as_ref())
    } else {
        exact::forward_supports(forward.as_ref())
    };
    // A body transform can widen a gap.
    let placed_near = if brep {
        unwritable_uses::omit_apart_uses(ctx, oriented.as_ref(), brep)?
    } else {
        unwritable_uses::WritableUses::unchanged(oriented.as_ref())
    };
    let ir = placed_near.ir.as_ref();
    let index = TopologyIndex::new(ir);
    reject_unsupported_model(&index)?;
    reject_owned_wire_topology(&index)?;
    let unbounded_analytic = validate_analytic_surface_context(ir)?;
    let mut losses = metadata_losses;
    losses.extend(range_losses);
    losses.extend(
        undrawn_message("IGES", &undrawn)
            .map(|message| IgesLossCode::WriterPcurveOmitted.note(message)),
    );
    losses.extend(classification_losses);
    losses.extend(omitted_pcurves);
    losses.extend(pole_losses);
    losses.extend(unwritable_losses);
    losses.extend(near.vertex_losses);
    losses.extend(
        (ir.geometry.coedges.iter())
            .filter(|coedge| coedge.use_curve.is_some())
            .map(|coedge| {
                IgesLossCode::WriterCoedgeCurveOmitted.note(format!(
                    "IGES states one curve for each edge: the own curve of coedge {} is not written",
                    coedge.id
                ))
            }),
    );
    losses.extend(placed_near.losses.into_iter().map(|(_, loss)| loss));
    losses.extend(placed_near.vertex_losses);
    losses.extend(placement_losses);
    losses.extend(wire_losses);
    losses.extend(unbounded_analytic);
    losses.extend(procedural_reduction_loss(&index)?);
    for body in ir
        .geometry
        .bodies
        .iter()
        .filter(|body| is_decoder_free_geometry_body(body))
    {
        if body.color.is_some() {
            losses.push(IgesLossCode::WriterBodyColorNotRepresented.note(format!(
                "IGES free-geometry body {} has no owning Directory Entry for color",
                body.id
            )));
        }
        if body.visible.is_some() {
            losses.push(
                IgesLossCode::WriterBodyVisibilityNotRepresented.note(format!(
                    "IGES free-geometry body {} has no owning Directory Entry for visibility",
                    body.id
                )),
            );
        }
    }
    let mut ignored = if has_brep_topology(ir) || has_trimmed_sheet_topology(ir) {
        let ignored = ignored_carrier_geometry(ctx, &index)?;
        let used_edges = ir
            .geometry
            .coedges
            .iter()
            .map(|coedge| &coedge.edge)
            .collect::<BTreeSet<_>>();
        let owned = ir
            .geometry
            .edges
            .iter()
            .filter(|edge| used_edges.contains(&edge.id))
            .flat_map(cadmpeg_ir::topology::Edge::vertices)
            .chain(
                ir.geometry
                    .loops
                    .iter()
                    .flat_map(cadmpeg_ir::topology::Loop::vertices),
            )
            .collect::<BTreeSet<_>>();
        let count = ir
            .geometry
            .vertices
            .iter()
            .filter(|vertex| {
                ignored.vertices.contains(vertex.id.as_str()) && !owned.contains(&vertex.id)
            })
            .count();
        if count != 0 {
            losses.push(IgesLossCode::WriterFreeGeometryOmitted.note(format!(
                "{count} free vertex record(s) were not written on the topology path"
            )));
        }
        ignored
    } else {
        IgnoredCarrierGeometry::default()
    };
    ignored.restated = restated_curves;
    let mut presentations = BTreeMap::new();

    let curve_lookup = CurveLookup::new(ir);
    let entities = if has_brep_topology(ir) {
        brep_entities(
            ctx,
            token,
            &validate_brep_topology(ctx, &index, &ignored, &curve_lookup, version, &mut losses)?,
            &ignored,
            &curve_lookup,
            &mut presentations,
            &mut losses,
        )?
    } else if has_trimmed_sheet_topology(ir) {
        topology_entities(
            ctx,
            token,
            &validate_trimmed_sheet_topology(
                ctx,
                &index,
                &ignored,
                &curve_lookup,
                version,
                &mut losses,
            )?,
            (&ignored, &seam_cuts),
            &curve_lookup,
            &mut presentations,
            &mut losses,
        )?
    } else {
        let bodies = ir.geometry.bodies.iter();
        let faceless = bodies.filter(|body| !is_decoder_free_geometry_body(body));
        let refused = faceless.map(|body| {
            naming(body.id.as_str())(CodecError::NotImplemented(format!(
                "IGES semantic writer does not encode faceless body {}",
                body.id
            )))
        });
        if let Some(unwritten) = Unwritten::together(refused.collect()) {
            return Err(unwritten);
        }
        let ownership = ownership::SourceOwnership::build(ctx, token, ir)?;
        let mut entities = Vec::new();
        let mut consumed_points = std::collections::BTreeSet::new();
        let mut consumed_curves = BTreeSet::<String>::new();
        let unbounded = unbounded_analytic_surfaces(ir);
        for surface in in_id_order(&ir.geometry.surfaces) {
            if unbounded.contains(surface.id.as_str()) {
                continue;
            }
            write_free_record(
                &mut entities,
                &mut losses,
                "surface",
                surface.id.as_str(),
                |entities, losses| {
                    append_surface_entities(
                        ctx,
                        entities,
                        ir,
                        &curve_lookup,
                        surface,
                        (version, &ownership),
                        losses,
                    )?;
                    Ok(())
                },
            )?;
        }
        mark_native_construction_curves(
            &curve_lookup,
            ir.geometry
                .surfaces
                .iter()
                .filter(|surface| ownership.surface_status(surface).is_some()),
            &mut consumed_curves,
        )?;
        for edge in in_id_order(&ir.geometry.edges) {
            write_free_record(
                &mut entities,
                &mut losses,
                "edge",
                edge.id.as_str(),
                |entities, losses| {
                    append_free_edge(
                        ctx,
                        FreeEdge {
                            ir,
                            index: &index,
                            lookup: &curve_lookup,
                            version,
                            ownership: &ownership,
                        },
                        edge,
                        entities,
                        &mut consumed_curves,
                        &mut consumed_points,
                        losses,
                    )
                },
            )?;
        }

        append_unowned_curves(
            ctx,
            token,
            UnownedCurves {
                ir,
                lookup: &curve_lookup,
                version,
                ownership: &ownership,
                ignored: &BTreeSet::new(),
                restated: &ignored.restated,
            },
            &mut entities,
            &mut consumed_curves,
            &mut losses,
        )?;

        FreeRecordPlan {
            ir,
            lookup: &curve_lookup,
            ownership: &ownership,
            ignored: &IgnoredCarrierGeometry::default(),
            path: "free-geometry",
        }
        .append_points(&mut entities, &consumed_points, &mut losses);
        for (kind, id) in ir
            .geometry
            .loops
            .iter()
            .map(|r| ("loop", r.id.as_str()))
            .chain(
                ir.geometry
                    .coedges
                    .iter()
                    .map(|r| ("coedge", r.id.as_str())),
            )
            .chain(
                ir.geometry
                    .pcurves
                    .iter()
                    .map(|r| ("pcurve", r.id.as_str())),
            )
        {
            report_unowned_topology_record(kind, id, &mut losses);
        }
        entities
    };
    let unsupported = entities.iter().filter_map(|entity| {
        let error = ensure_version_support(std::slice::from_ref(entity), version).err()?;
        Some(Unwritten::of(
            error,
            entity.restates.iter().cloned().collect(),
        ))
    });
    if let Some(unwritten) = Unwritten::together(unsupported.collect()) {
        return Err(unwritten);
    }
    let minimum_resolution = match &unwired {
        Cow::Borrowed(_) => minimum_resolution_for_output(ctx, &index)?,
        Cow::Owned(_) => minimum_resolution_for_output(ctx, &TopologyIndex::new(placed.as_ref()))?,
    };
    Ok(WrittenPart {
        entities,
        presentations,
        minimum_resolution,
        losses,
    })
}

fn solved_curve(curve: &cadmpeg_ir::geometry::Curve) -> Result<&SolvedCurveGeometry, CodecError> {
    curve.geometry.solved().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES curve carrier {} has no solved geometry",
            curve.id
        ))
    })
}

/// The edge of `coedge` and its curve over its span as a B-spline, in the
/// direction of the edge.
fn coedge_nurbs<'ir>(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'ir>,
    coedge: &Coedge,
) -> Option<(&'ir Edge, NurbsCurve, FiniteVector<2>)> {
    let edge = index.records.edges(coedge.edge.as_str())?;
    let (.., geometry) = edge_carrier(index, edge).ok()?;
    let span = edge_span(ctx, index, index.curve_lookup(), edge, &geometry).ok()?;
    let nurbs = geometry
        .solved()?
        .to_nurbs(span.range.get(), TURN_ARCS)
        .ok()?;
    Some((edge, nurbs, span.range))
}

#[derive(Clone, Copy)]
struct FreeEdge<'a, 'ir> {
    ir: &'ir CadIr,
    index: &'a TopologyIndex<'ir>,
    lookup: &'a CurveLookup<'ir>,
    version: crate::IgesVersion,
    ownership: &'a ownership::SourceOwnership<'ir>,
}

fn append_free_edge(
    ctx: &DecodeContext<'_>,
    request: FreeEdge<'_, '_>,
    edge: &Edge,
    entities: &mut Vec<Entity>,
    consumed_curves: &mut BTreeSet<String>,
    consumed_points: &mut BTreeSet<String>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let FreeEdge {
        ir,
        index,
        lookup,
        version,
        ownership,
    } = request;
    let (curve_id, curve) = edge_curve(index, edge)?;
    if ownership
        .status(curve.source_object.as_ref())
        .is_physically_dependent()
    {
        losses.push(IgesLossCode::WriterSupportEdgeNotRepresented.note(format!(
            "1 standalone edge record ({}) was withheld because its curve {} is support geometry",
            edge.id, curve.id
        )));
        return Ok(());
    }
    let geometry = flatten_curve(solved_curve(curve)?)?;
    let span = edge_span(ctx, index, index.curve_lookup(), edge, &geometry)?;
    let first = entities.len();
    let curve_index = append_curve_entity(
        ctx,
        entities,
        ir,
        CurveEntityRequest {
            lookup,
            version,
            curve_id,
            geometry: &geometry,
            span: Some(&span),
            sense: Sense::Forward,
            status: EntityStatus::Independent,
            reference_offset: 0,
        },
    )?;
    ensure_version_support(&entities[first..], version)?;
    mark_curve_descendants(lookup, curve_id, consumed_curves)?;
    let mut restated = vec![edge.id.as_str().to_owned()];
    for vertex in edge.vertices() {
        let point = vertex_point_id(index, vertex)?;
        consumed_points.insert(point.as_str().to_owned());
        restated.push(point.as_str().to_owned());
    }
    entities[curve_index].restates.extend(restated);
    Ok(())
}

/// Runs `write` for one record of the free-geometry path. Where the record
/// cannot be written, its entities and losses are taken back and it is
/// withheld with `writer.free-geometry-omitted` naming it and why (cadir-v11.md
/// §3.4, Content the target cannot hold).
fn write_free_record(
    entities: &mut Vec<Entity>,
    losses: &mut Vec<LossNote>,
    kind: &str,
    id: &str,
    write: impl FnOnce(&mut Vec<Entity>, &mut Vec<LossNote>) -> Result<(), CodecError>,
) -> Result<(), CodecError> {
    let (written, reported) = (entities.len(), losses.len());
    match write(entities, losses) {
        Err(error) if !degrade::ends_the_write(&error) => {
            entities.truncate(written);
            losses.truncate(reported);
            losses.push(
                IgesLossCode::WriterFreeGeometryOmitted
                    .note(format!("free {kind} {id} was not written: {error}")),
            );
            Ok(())
        }
        outcome => outcome,
    }
}

fn reject_owned_wire_topology(index: &TopologyIndex<'_>) -> Result<(), Unwritten> {
    let ir = index.ir;
    if !ir
        .geometry
        .bodies
        .iter()
        .any(|body| body.kind == BodyKind::Wire)
    {
        return Ok(());
    }
    let mut unsupported_wire = None;
    for body in ir
        .geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Wire)
    {
        named(body.id.as_str(), || {
            let regions = complete_regions(index, &body.id)?;
            if regions.is_empty() {
                return Err(CodecError::malformed(format_args!(
                    "IGES wire body {} has no region",
                    body.id
                ))
                .into());
            }
            let free_geometry = is_decoder_free_geometry_body(body);
            let mut edge_ids = BTreeSet::new();
            let mut vertex_owners = BTreeMap::new();
            for region in regions {
                let region_shells = complete_shells(index, region)?;
                if region_shells.is_empty() {
                    return Err(CodecError::malformed(format_args!(
                        "IGES wire region {} has no shell",
                        region.id
                    ))
                    .into());
                }
                for shell_id in region_shells {
                    let shell = required(
                        |id| index.records.shells(id),
                        "shell",
                        shell_id,
                        format_args!("wire region {}", region.id),
                    )?;
                    if shell.region != region.id {
                        return Err(CodecError::malformed(format_args!(
                            "IGES wire shell {} is not owned by region {}",
                            shell.id, region.id
                        ))
                        .into());
                    }
                    for edge_id in shell.wire_edges() {
                        if !edge_ids.insert(edge_id) {
                            return Err(CodecError::malformed(format_args!(
                                "IGES wire body {} repeats edge {}",
                                body.id, edge_id
                            ))
                            .into());
                        }
                        let edge = required(
                            |id| index.records.edges(id),
                            "edge",
                            edge_id,
                            format_args!("wire shell {}", shell.id),
                        )?;
                        for vertex_id in edge.vertices() {
                            required(
                                |id| index.records.vertices(id),
                                "vertex",
                                vertex_id,
                                format_args!("wire edge {}", edge.id),
                            )?;
                            if let Some(owner) = vertex_owners.insert(vertex_id, edge_id) {
                                if owner != edge_id && free_geometry && unsupported_wire.is_none() {
                                    unsupported_wire = Some((body.id.as_str(), format!(
                                    "IGES semantic writer does not encode shared wire vertex {} in body {}",
                                    vertex_id, body.id
                                )));
                                }
                            }
                        }
                    }
                }
            }
            if !free_geometry && unsupported_wire.is_none() {
                unsupported_wire = Some((
                    body.id.as_str(),
                    format!(
                        "IGES semantic writer does not encode owned wire body {}",
                        body.id
                    ),
                ));
            }
            Ok(())
        })?;
    }
    let edge_vertices = ir
        .geometry
        .edges
        .iter()
        .flat_map(cadmpeg_ir::topology::Edge::vertices)
        .collect::<BTreeSet<_>>();
    let loop_vertices = ir
        .geometry
        .loops
        .iter()
        .flat_map(Loop::vertices)
        .collect::<BTreeSet<_>>();
    let mut free_vertices = BTreeSet::new();
    for shell in &ir.geometry.shells {
        for vertex_id in shell.free_vertices() {
            required(
                |id| index.records.vertices(id),
                "free vertex",
                vertex_id,
                format_args!("shell {}", shell.id),
            )
            .map_err(naming(shell.id.as_str()))?;
            if edge_vertices.contains(vertex_id) || !free_vertices.insert(vertex_id) {
                return Err(naming(vertex_id.as_str())(CodecError::malformed(
                    format_args!("IGES free vertex {vertex_id} has inconsistent ownership"),
                )));
            }
        }
    }
    if let Some(vertex) = ir.geometry.vertices.iter().find(|vertex| {
        !edge_vertices.contains(&vertex.id)
            && !loop_vertices.contains(&vertex.id)
            && !free_vertices.contains(&vertex.id)
    }) {
        return Err(naming(vertex.id.as_str())(CodecError::malformed(
            format_args!("IGES vertex {} has no wire or face owner", vertex.id),
        )));
    }
    if let Some((body, message)) = unsupported_wire {
        return Err(naming(body)(CodecError::NotImplemented(message)));
    }
    Ok(())
}

fn signed_supports(ir: &CadIr) -> BTreeSet<&str> {
    ir.geometry
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                &surface.geometry,
                SurfaceGeometry::Solved(solved) if matches!(solved.unsigned().0, Cow::Owned(_))
            )
        })
        .map(|surface| surface.id.as_str())
        .collect()
}

fn is_analytic_surface(surface: &Surface) -> bool {
    matches!(
        surface.geometry,
        SurfaceGeometry::Solved(
            SolvedSurfaceGeometry::Cylinder(_)
                | SolvedSurfaceGeometry::Cone(_)
                | SolvedSurfaceGeometry::Sphere(_)
                | SolvedSurfaceGeometry::Torus(_)
        )
    )
}

fn unbounded_analytic_surfaces(ir: &CadIr) -> BTreeSet<&str> {
    let bounded = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.surface.as_str())
        .collect::<BTreeSet<_>>();
    ir.geometry
        .surfaces
        .iter()
        .filter(|surface| is_analytic_surface(surface) && !bounded.contains(surface.id.as_str()))
        .map(|surface| surface.id.as_str())
        .collect()
}

/// Refuses an analytic face carrier outside the B-rep path, which has no
/// bounded Type 128 domain, and names the analytic surfaces on no face that
/// the writer withholds.
fn validate_analytic_surface_context(ir: &CadIr) -> Result<Option<LossNote>, Unwritten> {
    let unbounded = unbounded_analytic_surfaces(ir);
    if !has_brep_topology(ir) {
        let failures = ir
            .geometry
            .surfaces
            .iter()
            .filter(|surface| {
                is_analytic_surface(surface) && !unbounded.contains(surface.id.as_str())
            })
            .map(|surface| {
                naming(surface.id.as_str())(CodecError::NotImplemented(format!(
                    "IGES analytic surface {} requires B-rep topology for Type 192 through 198 output; the writer restates it as a rational Type 128 only over a finite domain of at most one turn that holds its faces, and a cylinder or cone face that states no loop has no finite domain",
                    surface.id
                )))
            })
            .collect::<Vec<_>>();
        if let Some(first) = Unwritten::together(failures) {
            return Err(first);
        }
    }
    if unbounded.is_empty() {
        return Ok(None);
    }
    Ok(Some(IgesLossCode::WriterFreeGeometryOmitted.note(format!(
        "{} analytic surface record(s) on no face were withheld: Types 192 through 198 have no bounded form outside a B-rep face: {}",
        unbounded.len(),
        unbounded.into_iter().collect::<Vec<_>>().join(", ")
    ))))
}

impl crate::IgesVersion {
    const fn defines_solids(self) -> bool {
        !matches!(self, crate::IgesVersion::V4_0 | crate::IgesVersion::V5_0)
    }

    const fn defines_open_shells(self) -> bool {
        matches!(self, crate::IgesVersion::V5_3)
    }

    /// Whether the version defines the bounded surface (Type 143) and its
    /// boundary (Type 141).
    const fn defines_bounded_surfaces(self) -> bool {
        !matches!(self, crate::IgesVersion::V4_0)
    }

    /// Whether a Type 102 of the version may hold one constituent.
    const fn admits_single_constituent_composites(self) -> bool {
        !matches!(self, crate::IgesVersion::V4_0)
    }

    /// The status of a Type 102 that a Type 142 references as its parameter
    /// curve. IGES 4.0 Table 3 admits Entity Use Flag 00 only for Type 102.
    const fn composite_parameter_curve_status(self) -> EntityStatus {
        match self {
            crate::IgesVersion::V4_0 => EntityStatus::PhysicallyDependent,
            crate::IgesVersion::V5_0
            | crate::IgesVersion::V5_1
            | crate::IgesVersion::V5_2
            | crate::IgesVersion::V5_3 => EntityStatus::ParameterCurve,
        }
    }

    fn admits(self, entity: &Entity) -> bool {
        if !WRITER_ENTITY_TYPES.contains(&entity.type_code) {
            return false;
        }
        if matches!(
            entity.type_code,
            106 | 202 | 206 | 212 | 214 | 216 | 218 | 222
        ) || (entity.type_code == 406 && matches!(entity.form, 28 | 29 | 31))
        {
            return annotations::version_admits(self, entity.type_code, entity.form);
        }
        let table = crate::version::VersionFlag::from_write_version(self).global_table();
        if !crate::profile::envelope_a_admits(i64::from(entity.type_code), entity.form, table) {
            return false;
        }
        match entity.type_code {
            104 => match self {
                crate::IgesVersion::V5_0 => matches!(entity.form, 1..=3),
                _ => matches!(entity.form, 0 | 2 | 3),
            },
            108 => {
                matches!(self, crate::IgesVersion::V4_0 | crate::IgesVersion::V5_0)
                    && entity.form == 0
            }
            124 | 126 | 128 => entity.form == 0,
            190 | 192 | 194 | 196 | 198 => entity.form == 1,
            406 => entity.form == 15,
            514 => entity.form == 1 || (entity.form == 2 && self.defines_open_shells()),
            _ => true,
        }
    }
}

fn ensure_version_support(
    entities: &[Entity],
    version: crate::IgesVersion,
) -> Result<(), CodecError> {
    if let Some(entity) = entities.iter().find(|entity| !version.admits(entity)) {
        return Err(CodecError::NotImplemented(format!(
            "IGES {} does not define emitted entity Type {} Form {}",
            version.name(),
            entity.type_code,
            entity.form
        )));
    }
    if !version.admits_single_constituent_composites() {
        for entity in entities.iter().filter(|entity| entity.type_code == 102) {
            if composite_entity_references(entity)?.len() < 2 {
                return Err(CodecError::NotImplemented(
                    "IGES 4.0 Type 102 requires at least two constituent entities".into(),
                ));
            }
        }
    }
    Ok(())
}

fn require_complete<T>(
    stated: Option<T>,
    record: impl std::fmt::Display,
    missing: &str,
) -> Result<T, CodecError> {
    stated.ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES writer does not write {record}, which does not state {missing}"
        ))
    })
}

fn complete_shells<'ir>(
    index: &TopologyIndex<'ir>,
    region: &'ir Region,
) -> Result<&'ir [ShellId], CodecError> {
    require_complete(
        index.model.child_lists().complete_shells(region),
        format_args!("region {}", region.id),
        "every shell or face",
    )
}

fn complete_regions<'a, 'ir>(
    index: &'a TopologyIndex<'ir>,
    body: &BodyId,
) -> Result<&'a [&'ir Region], CodecError> {
    require_complete(
        index.model.child_lists().complete_body_regions(body),
        format_args!("body {body}"),
        "every region",
    )
}

fn face_boundary(face: &cadmpeg_ir::topology::Face) -> Result<FaceBoundary<'_>, CodecError> {
    require_complete(
        face.loops.boundary(),
        format_args!("face {}", face.id),
        "its boundary in full",
    )
}

fn solid_shell_roles<'r>(
    region: &Region,
    shells: &'r [ShellId],
) -> Result<(&'r ShellId, &'r [ShellId]), CodecError> {
    let (exterior, voids) = shells.split_first().ok_or_else(|| {
        CodecError::malformed(format_args!(
            "IGES solid region {} has no exterior shell",
            region.id
        ))
    })?;
    let mut distinct = std::collections::BTreeSet::new();
    for shell_id in shells {
        if !distinct.insert(shell_id.as_str()) {
            return Err(CodecError::malformed(format_args!(
                "IGES solid region {} repeats shell {}",
                region.id, shell_id
            )));
        }
    }
    Ok((exterior, voids))
}

fn has_trimmed_sheet_topology(ir: &CadIr) -> bool {
    !ir.geometry.faces.is_empty()
}

fn supported_bodies(ir: &CadIr) -> Vec<&cadmpeg_ir::topology::Body> {
    ir.geometry
        .bodies
        .iter()
        .filter(|body| !is_decoder_free_geometry_body(body))
        .collect()
}

fn has_brep_topology(ir: &CadIr) -> bool {
    if ir
        .geometry
        .bodies
        .iter()
        .any(|body| !is_decoder_free_geometry_body(body) && body.kind == BodyKind::Solid)
    {
        return true;
    }
    let with_vertices: BTreeSet<_> = ir
        .geometry
        .loops
        .iter()
        .filter(|loop_| loop_.vertices().next().is_some())
        .map(|loop_| &loop_.id)
        .collect();
    if ir.geometry.faces.iter().any(|face| {
        face.loops
            .stated()
            .any(|loop_id| with_vertices.contains(loop_id))
    }) {
        return true;
    }
    let used_edges = ir.geometry.coedges.iter().map(|coedge| &coedge.edge);
    if !cadmpeg_core::decode::repeated_keys(used_edges).is_empty() {
        return true;
    }
    let child_lists = ir.geometry.child_lists();
    if ir.geometry.bodies.iter().any(|body| {
        if is_decoder_free_geometry_body(body) || body.kind != BodyKind::Sheet {
            return false;
        }
        child_lists
            .stated_body_regions(&body.id)
            .iter()
            .any(|region| region.stated_shells().count() != 1)
    }) {
        return true;
    }
    let face_shells = ir.geometry.faces.iter().map(|face| &face.shell);
    !cadmpeg_core::decode::repeated_keys(face_shells).is_empty()
}

const NAMED_CARRIERS: usize = 3;

fn procedural_reduction_loss(index: &TopologyIndex<'_>) -> Result<Option<LossNote>, Unwritten> {
    let ir = index.ir;
    let mut unsolved = BTreeSet::<&str>::new();
    let mut unsolved_curves = BTreeSet::<&str>::new();
    let mut native_surfaces = Vec::new();
    let mut reduced = BTreeSet::new();
    for procedural in &ir.geometry.procedural_surfaces {
        if matches!(
            procedural.definition(),
            ProceduralSurfaceDefinition::CurveBounded { .. }
        ) {
            continue;
        }
        let owner = ir
            .geometry
            .procedural_surface_owner(&procedural.id)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES procedural surface {} has no unique carrier",
                    procedural.id
                ))
            })?;
        let surface = required(
            |id| index.records.surfaces(id),
            "solved surface",
            owner,
            format_args!("procedural surface {}", procedural.id),
        )?;
        if is_native_surface_construction(
            &surface.geometry,
            &procedural.id,
            procedural.definition(),
        ) {
            native_surfaces.push(surface);
            continue;
        }
        reduced.insert(procedural.id.as_str());
        if !matches!(
            surface.geometry.solved(),
            Some(
                SolvedSurfaceGeometry::Plane(_)
                    | SolvedSurfaceGeometry::Nurbs(_)
                    | SolvedSurfaceGeometry::Cylinder(_)
                    | SolvedSurfaceGeometry::Cone(_)
                    | SolvedSurfaceGeometry::Sphere(_)
                    | SolvedSurfaceGeometry::Torus(_)
            )
        ) {
            unsolved.insert(owner.as_str());
        }
    }
    for procedural in &ir.geometry.procedural_curves {
        let owner = ir
            .geometry
            .procedural_curve_owner(&procedural.id)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES procedural curve {} has no unique carrier",
                    procedural.id
                ))
            })?;
        let curve = required(
            |id| index.records.curves(id),
            "solved curve",
            owner,
            format_args!("procedural curve {}", procedural.id),
        )?;
        let geometry = match solved_curve(curve).and_then(flatten_curve) {
            Ok(geometry) => Some(geometry),
            Err(error) if degrade::ends_the_write(&error) => return Err(error.into()),
            Err(_) => None,
        };
        if !matches!(
            geometry,
            Some(CurveGeometry::Solved(
                SolvedCurveGeometry::Line(_)
                    | SolvedCurveGeometry::Circle(_)
                    | SolvedCurveGeometry::Ellipse(_)
                    | SolvedCurveGeometry::Parabola(_)
                    | SolvedCurveGeometry::Hyperbola(_)
                    | SolvedCurveGeometry::Nurbs(_)
                    | SolvedCurveGeometry::Polyline(_)
            ))
        ) {
            unsolved_curves.insert(owner.as_str());
        }
    }
    if !unsolved.is_empty() || !unsolved_curves.is_empty() {
        return Err(unsolved_carriers(
            ir,
            unsolved,
            unsolved_curves,
            &native_surfaces,
        ));
    }
    let curves = ir
        .geometry
        .procedural_curves
        .iter()
        .map(|procedural| procedural.id.as_str())
        .collect();
    Ok(reduced_constructions(
        [
            ("procedural surface", &reduced),
            ("procedural curve", &curves),
        ],
        "reduced to writable solved carriers",
    ))
}

/// The loss of the constructions `records`, each kind with its ids, of which
/// the file holds the solved forms.
fn reduced_constructions<const N: usize, S: std::fmt::Display>(
    records: [(&str, &BTreeSet<S>); N],
    outcome: &str,
) -> Option<LossNote> {
    let named = records
        .into_iter()
        .filter(|(_, ids)| !ids.is_empty())
        .map(|(kind, ids)| {
            let named = NamedCount::showing(NAMED_CARRIERS).with(ids);
            format!("{kind} {named}")
        })
        .collect::<Vec<_>>();
    (!named.is_empty())
        .then(|| IgesLossCode::ProceduralReduced.note(format!("{}: {outcome}", named.join(", "))))
}

fn unsolved_carriers(
    ir: &CadIr,
    surfaces: BTreeSet<&str>,
    curves: BTreeSet<&str>,
    native: &[&Surface],
) -> Unwritten {
    let text = NamedCount::showing(NAMED_CARRIERS).with(surfaces.iter().chain(&curves));
    let error = CodecError::NotImplemented(format!(
        "no solved geometry that the IGES writer encodes is stated for {text}"
    ));
    let mut records = surfaces
        .into_iter()
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    let mut restated = BTreeSet::new();
    if !curves.is_empty() {
        let curve_lookup = CurveLookup::new(ir);
        for surface in native {
            match native_construction_curves(&curve_lookup, surface) {
                Ok(used) => {
                    let unsolved = used
                        .into_iter()
                        .filter(|curve| curves.contains(curve.as_str()))
                        .collect::<Vec<_>>();
                    if !unsolved.is_empty() {
                        records.insert(surface.id.as_str().to_owned());
                        restated.extend(unsolved);
                    }
                }
                Err(_) => {
                    records.insert(surface.id.as_str().to_owned());
                }
            }
        }
    }
    records.extend(
        curves
            .into_iter()
            .filter(|curve| !restated.contains(*curve))
            .map(str::to_owned),
    );
    Unwritten::of(error, records)
}

fn is_native_surface_construction(
    geometry: &SurfaceGeometry,
    construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
    definition: &ProceduralSurfaceDefinition,
) -> bool {
    if !matches!(
        geometry,
        SurfaceGeometry::Procedural {
            construction: owner, cache: None,
        } if owner == construction
    ) {
        return false;
    }
    match definition {
        ProceduralSurfaceDefinition::Revolution(matched_payload) => matches!(
            (
                &matched_payload.angular_parameter_interval(),
                &matched_payload.parameter_interval(),
                matched_payload.transposed(),
                matched_payload.revision_form(),
            ),
            (None, Some(_), false, None,)
        ),
        ProceduralSurfaceDefinition::Extrusion(matched_payload) => matches!(
            (
                &matched_payload.parameter_interval(),
                matched_payload.revision_form(),
            ),
            (Some(_), None,)
        ),
        _ => false,
    }
}

struct ValidatedTopology<'a> {
    index: &'a TopologyIndex<'a>,
    version: crate::IgesVersion,
    loops: BTreeMap<&'a str, &'a Loop>,
    coedges: BTreeMap<&'a str, &'a cadmpeg_ir::topology::Coedge>,
    pcurves: BTreeMap<&'a str, &'a Pcurve>,
}

/// The records that the written faces use. A record used twice is a fault only
/// while both of its users stay, so a check ends there.
#[derive(Default)]
struct UsedTopology {
    loops: BTreeSet<String>,
    coedges: BTreeSet<String>,
    edges: BTreeSet<String>,
    vertices: BTreeSet<String>,
    twice: bool,
}

impl UsedTopology {
    fn loop_(&mut self, face: &cadmpeg_ir::topology::Face, loop_: &Loop) -> Result<(), CodecError> {
        if loop_.face != face.id {
            return Err(CodecError::malformed(format_args!(
                "IGES loop {} is not a valid loop of face {}",
                loop_.id, face.id
            )));
        }
        if !self.loops.insert(loop_.id.as_str().to_owned()) {
            self.twice = true;
            return Err(CodecError::malformed(format_args!(
                "IGES loop {} is used more than once",
                loop_.id
            )));
        }
        Ok(())
    }

    fn coedge<'ir>(
        &mut self,
        index: &TopologyIndex<'ir>,
        loop_: &Loop,
        id: &CoedgeId,
    ) -> Result<&'ir Coedge, CodecError> {
        let coedge = required(
            |id| index.records.coedges(id),
            "coedge",
            id,
            format_args!("loop {}", loop_.id),
        )?;
        if coedge.owner_loop != loop_.id {
            return Err(CodecError::malformed(format_args!(
                "IGES coedge {id} is not a valid loop use"
            )));
        }
        if !self.coedges.insert(id.as_str().to_owned()) {
            self.twice = true;
            return Err(CodecError::malformed(format_args!(
                "IGES coedge {id} is used more than once"
            )));
        }
        Ok(coedge)
    }

    fn checked_edge<'a>(
        &mut self,
        ctx: &DecodeContext<'_>,
        index: &'a TopologyIndex<'a>,
        (face, surface): (&cadmpeg_ir::topology::Face, &'a Surface),
        (coedge, edge): (&'a Coedge, &Edge),
        losses: &mut Vec<LossNote>,
    ) -> Result<(), Unwritten> {
        let span = written_edge(ctx, index, edge, &mut self.vertices)?;
        let orientation = coedge_orientation(ctx, index, (face, surface), (coedge, edge), &span);
        Ok(validate_brep_pcurve_uses(
            &orientation,
            &coedge.pcurves,
            losses,
        )?)
    }

    /// Adds `unwritten` to `refused`, so that the check goes on. A record that
    /// is used twice ends it: that fault can go away with the refused records,
    /// so they are reported first.
    fn refuse(&self, refused: &mut Vec<Unwritten>, unwritten: Unwritten) -> Result<(), Unwritten> {
        if degrade::ends_the_write(&unwritten.error) {
            return Err(unwritten);
        }
        if self.twice {
            return Err(Unwritten::together(std::mem::take(refused)).unwrap_or(unwritten));
        }
        refused.push(unwritten);
        Ok(())
    }

    /// The records of `index` in use. Charges those that no written face uses,
    /// that `ignored` does not hold, and that no free point states.
    fn validated<'a>(
        &self,
        index: &'a TopologyIndex<'a>,
        ignored: &IgnoredCarrierGeometry,
        version: crate::IgesVersion,
        losses: &mut Vec<LossNote>,
    ) -> ValidatedTopology<'a> {
        let pcurves = used_brep_pcurve_ids(index.ir, &self.loops, &self.coedges);
        report_unowned_topology(
            index.ir,
            &self.loops,
            &self.coedges,
            &self.edges.union(&ignored.edges).cloned().collect(),
            &index
                .ir
                .geometry
                .bodies
                .iter()
                .filter(|body| is_decoder_free_geometry_body(body))
                .flat_map(|body| {
                    index
                        .model
                        .child_lists()
                        .stated_body_regions(&body.id)
                        .iter()
                        .copied()
                })
                .flat_map(cadmpeg_ir::topology::Region::stated_shells)
                .filter_map(|shell| index.records.shells(shell.as_str()))
                .flat_map(Shell::free_vertices)
                .map(|vertex| vertex.as_str().to_owned())
                .chain(self.vertices.union(&ignored.vertices).cloned())
                .collect(),
            &pcurves,
            losses,
        );
        report_unchained_loops(index, &self.loops, losses);
        ValidatedTopology {
            index,
            version,
            loops: retain_used(&self.loops, |id| index.records.loops(id)),
            coedges: retain_used(&self.coedges, |id| index.records.coedges(id)),
            pcurves: retain_used(&pcurves, |id| index.records.pcurves(id)),
        }
    }
}

fn coedge_orientation<'a, 'c>(
    ctx: &'c DecodeContext<'c>,
    index: &'a TopologyIndex<'a>,
    (face, surface): (&cadmpeg_ir::topology::Face, &'a Surface),
    (coedge, edge): (&'a Coedge, &Edge),
    span: &CurveSpan,
) -> PcurveOrientationContext<'a, 'c> {
    PcurveOrientationContext {
        ctx,
        index,
        surface: &surface.geometry,
        natural_start: span.start,
        natural_end: span.end,
        direction: UseDirection {
            traversal: coedge.sense,
            written: edge_use_sense(coedge.sense, face.sense),
        },
        tolerance: edge_allowance(index, Some(face), edge),
        owner: coedge.id.as_str(),
        coedge: Some(coedge),
    }
}

/// As [`coedge_orientation`], for a use of `vertex` in `loop_`.
fn vertex_orientation<'a, 'c>(
    ctx: &'c DecodeContext<'c>,
    index: &'a TopologyIndex<'a>,
    (face, surface): (&cadmpeg_ir::topology::Face, &'a Surface),
    loop_: &'a Loop,
    vertex: &cadmpeg_ir::topology::Vertex,
) -> Result<PcurveOrientationContext<'a, 'c>, CodecError> {
    let position = point_position(index, &vertex.point)?.get();
    Ok(PcurveOrientationContext {
        ctx,
        index,
        surface: &surface.geometry,
        natural_start: position,
        natural_end: position,
        direction: UseDirection::traversed(Sense::Forward),
        tolerance: vertex_allowance(index, face, vertex),
        owner: loop_.id.as_str(),
        coedge: None,
    })
}

fn retain_used<'a, T: EntitySchema, U: Ord + std::borrow::Borrow<str>>(
    used: &BTreeSet<U>,
    record: impl Fn(&str) -> Option<&'a T>,
) -> BTreeMap<&'a str, &'a T> {
    used.iter()
        .filter_map(|id| record(id.borrow()))
        .map(|record| (record.identity(), record))
        .collect()
}

fn validate_brep_topology<'a>(
    ctx: &DecodeContext<'_>,
    index: &'a TopologyIndex<'a>,
    ignored_carriers: &IgnoredCarrierGeometry,
    lookup: &CurveLookup<'a>,
    version: crate::IgesVersion,
    losses: &mut Vec<LossNote>,
) -> Result<ValidatedTopology<'a>, Unwritten> {
    let ir = index.ir;
    let bodies = supported_bodies(ir);
    if bodies.is_empty() {
        return Err(CodecError::NotImplemented(
            "IGES B-rep writer requires at least one supported body".into(),
        )
        .into());
    }
    let supported_body_ids = bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let mut owned_regions = std::collections::BTreeSet::new();
    let mut owned_shells = std::collections::BTreeSet::new();
    let mut owned_faces = std::collections::BTreeSet::new();
    let mut used = UsedTopology::default();
    let mut edge_bodies = BTreeMap::<String, (String, BodyKind)>::new();
    let mut edge_coedges = BTreeMap::<String, Vec<String>>::new();
    let mut refused_faces = Vec::<Unwritten>::new();
    let mut refused_bodies = Vec::<Unwritten>::new();

    for body in &bodies {
        let checked = named(body.id.as_str(), || {
            if !matches!(body.kind, BodyKind::Solid | BodyKind::Sheet) {
                return Err(CodecError::NotImplemented(format!(
                    "IGES B-rep writer does not encode body kind {:?} ({})",
                    body.kind, body.id
                ))
                .into());
            }
            if body.kind == BodyKind::Solid && !version.defines_solids() {
                return Err(CodecError::NotImplemented(format!(
                    "IGES {} defines no manifold solid B-rep (Type 186) for body {}",
                    version.name(),
                    body.id
                ))
                .into());
            }
            let regions = complete_regions(index, &body.id)?;
            let [region] = regions[..] else {
                return Err(CodecError::NotImplemented(format!(
                    "IGES B-rep writer requires one region per body ({})",
                    body.id
                ))
                .into());
            };
            let region_shells = complete_shells(index, region)?;
            if region_shells.is_empty() {
                return Err(CodecError::malformed(format_args!(
                    "IGES region {} is not a nonempty region of body {}",
                    region.id, body.id
                ))
                .into());
            }
            if body.kind == BodyKind::Solid {
                // discarded-value: a solid region must state an exterior shell; ? states the refusal and the split has no reader here
                let _ = solid_shell_roles(region, region_shells)?;
            }
            if !owned_regions.insert(region.id.as_str().to_owned()) {
                return Err(CodecError::malformed(format_args!(
                    "IGES region {} is owned more than once",
                    region.id
                ))
                .into());
            }
            for shell_id in region_shells {
                let shell = required(
                    |id| index.records.shells(id),
                    "shell",
                    shell_id,
                    format_args!("region {}", region.id),
                )?;
                let shell_faces = index.model.child_lists().stated_shell_faces(&shell.id);
                if shell.region != region.id || shell_faces.is_empty() {
                    return Err(CodecError::malformed(format_args!(
                        "IGES shell {} is not a nonempty shell of region {}",
                        shell.id, region.id
                    ))
                    .into());
                }
                if !shell.members.is_empty() {
                    return Err(CodecError::NotImplemented(format!(
                        "IGES B-rep writer does not encode wire edges or free vertices in shell {}",
                        shell.id
                    ))
                    .into());
                }
                if !owned_shells.insert(shell.id.as_str().to_owned()) {
                    return Err(CodecError::malformed(format_args!(
                        "IGES shell {} is owned more than once",
                        shell.id
                    ))
                    .into());
                }
                for face in shell_faces {
                    let checked = named(face.id.as_str(), || {
                        let boundary = face_boundary(face)?;
                        if boundary.is_empty() {
                            return Err(CodecError::malformed(format_args!(
                                "IGES face {} is not a nonempty face of shell {}",
                                face.id, shell.id
                            ))
                            .into());
                        }
                        let face_loops = face_loop_order(index, face)?;
                        if !owned_faces.insert(face.id.as_str().to_owned()) {
                            used.twice = true;
                            return Err(CodecError::malformed(format_args!(
                                "IGES face {} is owned more than once",
                                face.id
                            ))
                            .into());
                        }
                        let surface = required(
                            |id| index.records.surfaces(id),
                            "surface",
                            &face.surface,
                            format_args!("face {}", face.id),
                        )?;
                        surface_entities_for_ir(ctx, ir, lookup, surface, 0, version)?;
                        if matches!(
                            surface.geometry,
                            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
                        ) && face_loops.iter().any(|loop_| {
                            loop_.coedges().len() == 2
                                && loop_
                                    .coedges()
                                    .iter()
                                    .filter_map(|coedge_id| {
                                        index.records.coedges(coedge_id.as_str())
                                    })
                                    .map(|coedge| coedge.edge.as_str())
                                    .collect::<BTreeSet<_>>()
                                    .len()
                                    == 1
                        }) {
                            return Err(CodecError::NotImplemented(format!(
                        "IGES B-rep writer refuses cylindrical face {} with a boundary loop that repeats one seam edge without axial bounds",
                        face.id
                    )).into());
                        }
                        for loop_ in face_loops {
                            used.loop_(face, loop_)?;
                            for coedge_id in loop_.coedges() {
                                let coedge = used.coedge(index, loop_, coedge_id)?;
                                let edge = coedge_edge(index, coedge)?;
                                if let Some((owner, _)) = edge_bodies.get(edge.id.as_str()) {
                                    if owner != body.id.as_str() {
                                        used.twice = true;
                                        return Err(CodecError::malformed(format_args!(
                                            "IGES edge {} is used by multiple bodies",
                                            edge.id
                                        ))
                                        .into());
                                    }
                                } else {
                                    edge_bodies.insert(
                                        edge.id.as_str().to_owned(),
                                        (body.id.as_str().to_owned(), body.kind),
                                    );
                                }
                                used.edges.insert(edge.id.as_str().to_owned());
                                edge_coedges
                                    .entry(edge.id.as_str().to_owned())
                                    .or_default()
                                    .push(coedge.id.as_str().to_owned());
                                used.checked_edge(
                                    ctx,
                                    index,
                                    (face, surface),
                                    (coedge, edge),
                                    losses,
                                )?;
                            }
                            for (vertex_id, after, pcurves) in loop_.vertex_occurrences() {
                                if after
                                    .is_some_and(|coedge_id| !loop_.coedges().contains(coedge_id))
                                {
                                    return Err(CodecError::malformed(format_args!(
                                "IGES loop {} vertex use references a coedge outside the loop",
                                loop_.id
                            ))
                                    .into());
                                }
                                let vertex = required(
                                    |id| index.records.vertices(id),
                                    "vertex",
                                    vertex_id,
                                    format_args!("loop {}", loop_.id),
                                )?;
                                used.vertices.insert(vertex.id.as_str().to_owned());
                                let orientation =
                                    vertex_orientation(ctx, index, (face, surface), loop_, vertex)?;
                                validate_brep_pcurve_uses(&orientation, pcurves, losses)?;
                            }
                        }
                        Ok(())
                    });
                    if let Err(unwritten) = checked {
                        used.refuse(&mut refused_faces, unwritten)?;
                    }
                }
            }
            Ok(())
        });
        if let Err(unwritten) = checked {
            used.refuse(&mut refused_bodies, unwritten)?;
        }
    }
    let refused = if refused_faces.is_empty() {
        refused_bodies
    } else {
        refused_faces
    };
    if let Some(unwritten) = Unwritten::together(refused) {
        return Err(unwritten);
    }

    let supported_region_count = ir
        .geometry
        .regions
        .iter()
        .filter(|region| supported_body_ids.contains(&region.body))
        .count();
    let listed_shells = (ir.geometry.regions.iter())
        .filter(|region| supported_body_ids.contains(&region.body))
        .flat_map(Region::stated_shells)
        .collect::<std::collections::BTreeSet<_>>();
    let supported_shell_count = (ir.geometry.shells.iter())
        .filter(|shell| listed_shells.contains(&shell.id))
        .count();
    if owned_regions.len() != supported_region_count
        || owned_shells.len() != supported_shell_count
        || owned_faces.len() != ir.geometry.faces.len()
    {
        return Err(Unwritten::of(
            CodecError::NotImplemented("IGES B-rep topology ownership is incomplete".into()),
            ir.geometry
                .faces
                .iter()
                .filter(|face| !owned_faces.contains(face.id.as_str()))
                .map(|face| face.id.as_str().to_owned())
                .collect(),
        ));
    }
    let topology = used.validated(index, ignored_carriers, version, losses);

    for (edge_id, uses) in &edge_coedges {
        named(edge_id, || {
            let used: Vec<&Coedge> = uses
                .iter()
                .filter_map(|coedge| index.records.coedges(coedge.as_str()))
                .collect();
            let next = |coedge: &str| {
                let coedge = index.records.coedges(coedge)?;
                (coedge.edge.as_str() == edge_id).then(|| coedge.radial_next.as_str())
            };
            if used
                .first()
                .is_none_or(|first| ring(first.id.as_str(), used.len(), next).is_none())
            {
                return Err(CodecError::malformed(format_args!(
                    "IGES edge {edge_id} has a radial ring that does not close over its uses"
                ))
                .into());
            }
            if matches!(used[..], [first, second] if first.sense == second.sense) {
                return Err(CodecError::malformed(format_args!(
                    "IGES edge {edge_id} has two coedges with the same sense"
                ))
                .into());
            }
            if edge_bodies[edge_id].1 == BodyKind::Solid && used.len() != 2 {
                return Err(CodecError::malformed(format_args!(
                    "IGES solid edge {edge_id} is not used by exactly two coedges"
                ))
                .into());
            }
            Ok(())
        })?;
    }
    Ok(topology)
}

/// Writes the surfaces of `ir` that have a finite domain, in the order of
/// their ids. Returns the entity of each surface.
fn append_surfaces(
    ctx: &DecodeContext<'_>,
    entities: &mut Vec<Entity>,
    ir: &CadIr,
    lookup: &CurveLookup<'_>,
    version: crate::IgesVersion,
    ownership: &ownership::SourceOwnership<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<String, usize>, Unwritten> {
    let mut indices = BTreeMap::new();
    let unbounded = unbounded_analytic_surfaces(ir);
    for surface in in_id_order(&ir.geometry.surfaces) {
        let id = surface.id.as_str();
        if unbounded.contains(id) {
            continue;
        }
        if let Some(index) = append_surface_entities(
            ctx,
            entities,
            ir,
            lookup,
            surface,
            (version, ownership),
            losses,
        )
        .map_err(naming(id))?
        {
            indices.insert(id.to_owned(), index);
        }
    }
    Ok(indices)
}

/// The records that the topology of a file states, beside which its free
/// curves and points are written.
struct FreeRecordPlan<'a, 'ir> {
    ir: &'ir CadIr,
    lookup: &'a CurveLookup<'ir>,
    ownership: &'a ownership::SourceOwnership<'ir>,
    ignored: &'a IgnoredCarrierGeometry,
    path: &'a str,
}

impl FreeRecordPlan<'_, '_> {
    /// Writes the curves outside `consumed`, once the curves that the written
    /// surfaces construct from are in it.
    fn append_curves(
        &self,
        ctx: &DecodeContext<'_>,
        (token, version): (NativeToken, crate::IgesVersion),
        surfaces: &BTreeMap<String, usize>,
        entities: &mut Vec<Entity>,
        consumed: &mut BTreeSet<String>,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), Unwritten> {
        mark_native_construction_curves(
            self.lookup,
            self.ir
                .geometry
                .surfaces
                .iter()
                .filter(|surface| surfaces.contains_key(surface.id.as_str())),
            consumed,
        )?;
        let ignored = append_unowned_curves(
            ctx,
            token,
            UnownedCurves {
                ir: self.ir,
                lookup: self.lookup,
                version,
                ownership: self.ownership,
                ignored: &self.ignored.curves,
                restated: &self.ignored.restated,
            },
            entities,
            consumed,
            losses,
        )?;
        self.ignored.report_omitted(ignored, self.path, losses);
        Ok(())
    }

    /// Writes the points that no topology states.
    fn append_points(
        &self,
        entities: &mut Vec<Entity>,
        consumed: &BTreeSet<String>,
        losses: &mut Vec<LossNote>,
    ) {
        for point in in_id_order(&self.ir.geometry.points) {
            if consumed.contains(point.id.as_str()) {
                continue;
            }
            if self.ignored.points.contains(point.id.as_str()) {
                losses.push(IgesLossCode::WriterFreeGeometryOmitted.note(format!(
                    "1 free point record ({}) was not written on the {} path",
                    point.id, self.path
                )));
                continue;
            }
            append_free_point_entity(entities, point, self.ownership, losses);
        }
    }
}

/// Writes the parameter curves of `stored`, each in its own direction.
/// Returns the entity of each curve.
fn append_pcurves(
    ctx: &DecodeContext<'_>,
    topology: &ValidatedTopology<'_>,
    stored: &BTreeSet<&str>,
    entities: &mut Vec<Entity>,
) -> Result<BTreeMap<String, usize>, Unwritten> {
    let mut indices = BTreeMap::new();
    for (id, pcurve) in &topology.pcurves {
        if stored.contains(id) {
            let entity =
                pcurve_entity(ctx, topology.index, pcurve, Sense::Forward).map_err(naming(id))?;
            indices.insert((*id).to_owned(), entities.len());
            entities.push(entity);
        }
    }
    Ok(indices)
}

fn brep_entities<'ir>(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    topology: &ValidatedTopology<'ir>,
    ignored_carriers: &IgnoredCarrierGeometry,
    lookup: &CurveLookup<'ir>,
    presentations: &mut BTreeMap<usize, Presentation>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Entity>, Unwritten> {
    let index = topology.index;
    let ir = index.ir;
    let display = DisplayIndex::of(ir);
    let ownership = ownership::SourceOwnership::build(ctx, token, ir)?;
    let version = topology.version;
    let mut topology_point_ids = std::collections::BTreeSet::new();
    for coedge in topology.coedges.values() {
        for vertex in coedge_edge(index, coedge)?.vertices() {
            topology_point_ids.insert(vertex_point_id(index, vertex)?.as_str().to_owned());
        }
    }
    for loop_ in topology.loops.values() {
        for vertex in loop_.vertices() {
            topology_point_ids.insert(vertex_point_id(index, vertex)?.as_str().to_owned());
        }
    }
    let bodies = supported_bodies(ir);
    let mut entities = Vec::new();
    let surface_indices =
        append_surfaces(ctx, &mut entities, ir, lookup, version, &ownership, losses)?;

    let mut topology_edge_ids = std::collections::BTreeSet::new();
    for coedge in topology.coedges.values() {
        topology_edge_ids.insert(&coedge.edge);
    }
    let mut consumed_curve_ids = ir
        .geometry
        .edges
        .iter()
        .filter(|edge| topology_edge_ids.contains(&edge.id))
        .filter_map(|edge| edge.curve().map(|curve| curve.as_str().to_owned()))
        .collect::<BTreeSet<_>>();
    let mut edge_curve_indices = BTreeMap::new();
    for edge_id in topology_edge_ids {
        named(edge_id.as_str(), || {
            let edge = required(|id| index.records.edges(id), "edge", edge_id, "topology")?;
            let (curve_id, curve, geometry) = edge_carrier(index, edge)?;
            let span = edge_span(ctx, index, index.curve_lookup(), edge, &geometry)?;
            let index = append_curve_entity(
                ctx,
                &mut entities,
                ir,
                CurveEntityRequest {
                    lookup,
                    version,
                    curve_id,
                    geometry: &geometry,
                    span: Some(&span),
                    sense: Sense::Forward,
                    status: ownership.topology_status(curve.source_object.as_ref()),
                    reference_offset: 0,
                },
            )?;
            edge_curve_indices.insert(edge.id.as_str().to_owned(), index);
            mark_curve_descendants(lookup, curve_id, &mut consumed_curve_ids)?;
            Ok(())
        })?;
    }

    let free = FreeRecordPlan {
        ir,
        lookup,
        ownership: &ownership,
        ignored: ignored_carriers,
        path: "B-rep",
    };
    free.append_curves(
        ctx,
        (token, version),
        &surface_indices,
        &mut entities,
        &mut consumed_curve_ids,
        losses,
    )?;

    let mut written_pcurves = BTreeMap::new();
    for loop_ in topology.loops.values().copied() {
        named(loop_.id.as_str(), || {
            let user = || format!("B-rep loop {}", loop_.id);
            let face = required(|id| index.records.faces(id), "face", &loop_.face, user())?;
            let surface = required(
                |id| index.records.surfaces(id),
                "surface",
                &face.surface,
                user(),
            )?;
            for coedge_id in loop_.coedges() {
                let carrier = boundary_coedge(ctx, index, loop_, coedge_id)?;
                let coedge: &Coedge = carrier.coedge;
                let uses = coedge_orientation(
                    ctx,
                    index,
                    (face, surface),
                    (coedge, carrier.edge),
                    &carrier.span,
                )
                .written_uses(&coedge.pcurves)?;
                written_pcurves.insert(coedge.id.as_str(), uses);
            }
            Ok(())
        })?;
    }
    let mut stored_pcurves = written_pcurves
        .values()
        .flat_map(stored_pcurve_ids)
        .collect::<BTreeSet<_>>();
    stored_pcurves.extend(topology.loops.values().flat_map(|loop_| {
        let face = index
            .records
            .faces(loop_.face.as_str())
            .map(|face| face.sense);
        loop_
            .vertex_pcurves()
            .filter(move |pcurve_use| {
                face.is_none_or(|face| pole_use_entity(face, pcurve_use) == CarrierEntity::Stored)
            })
            .map(|pcurve_use| pcurve_use.pcurve.as_str())
    }));

    let pcurve_indices = append_pcurves(ctx, topology, &stored_pcurves, &mut entities)?;

    let mut body_ids = bodies
        .iter()
        .map(|body| body.id.as_str().to_owned())
        .collect::<Vec<_>>();
    body_ids.sort_by(Ord::cmp);
    let face_groups = if bodies.iter().any(|body| body.kind != BodyKind::Solid) {
        connected_faces(
            &shell_groups::one_shell_per_sheet(&ir.geometry),
            &ir.geometry.loops,
            &ir.geometry.coedges,
            &ir.geometry.edges,
            Join::EdgeOrVertex,
        )
    } else {
        Vec::new()
    };
    let bodies_by_id = bodies
        .iter()
        .map(|body| (body.id.as_str(), *body))
        .collect::<BTreeMap<_, _>>();
    let regions_by_body = ir
        .geometry
        .regions
        .iter()
        .map(|region| (region.body.as_str(), region))
        .collect::<BTreeMap<_, _>>();
    let mut faces_by_shell = BTreeMap::<&str, Vec<&cadmpeg_ir::topology::Face>>::new();
    for face in &ir.geometry.faces {
        faces_by_shell
            .entry(face.shell.as_str())
            .or_default()
            .push(face);
    }
    for body_id in body_ids {
        named(&body_id, || {
            let body = bodies_by_id.get(body_id.as_str()).copied().ok_or_else(|| {
                CodecError::malformed(format_args!("IGES body {body_id} is missing"))
            })?;
            let region = regions_by_body
                .get(body_id.as_str())
                .copied()
                .ok_or_else(|| {
                    CodecError::malformed(format_args!("IGES body {body_id} has no region"))
                })?;
            let shells = complete_shells(index, region)?
                .iter()
                .map(|shell_id| {
                    required(
                        |id| index.records.shells(id),
                        "shell",
                        shell_id,
                        format_args!("region {}", region.id),
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;

            let mut body_edge_ids = std::collections::BTreeSet::new();
            let mut body_vertex_ids = std::collections::BTreeSet::new();
            let mut body_loop_ids = Vec::new();
            let mut body_face_ids = Vec::new();
            for shell in &shells {
                for face in faces_by_shell
                    .get(shell.id.as_str())
                    .map_or(&[][..], Vec::as_slice)
                {
                    body_face_ids.push(face.id.clone());
                    for loop_id in face_boundary(face)? {
                        let loop_ = required(
                            |id| topology.loops.get(id).copied(),
                            "loop",
                            loop_id,
                            format_args!("face {}", face.id),
                        )?;
                        body_loop_ids.push(loop_.id.clone());
                        for coedge_id in loop_.coedges() {
                            let coedge = required(
                                |id| topology.coedges.get(id).copied(),
                                "coedge",
                                coedge_id,
                                format_args!("loop {loop_id}"),
                            )?;
                            let edge = coedge_edge(index, coedge)?;
                            body_edge_ids.insert(coedge.edge.as_str().to_owned());
                            body_vertex_ids.extend(edge.vertices());
                        }
                        body_vertex_ids.extend(loop_.vertices());
                    }
                }
            }

            let vertex_indices = body_vertex_ids
                .iter()
                .enumerate()
                .map(|(index, vertex)| (vertex.as_str(), index))
                .collect::<BTreeMap<_, _>>();
            let mut parameters = body_vertex_ids.len().to_string();
            let mut vertex_points = Vec::new();
            for vertex_id in &body_vertex_ids {
                let vertex = required(
                    |id| index.records.vertices(id),
                    "vertex",
                    *vertex_id,
                    "B-rep",
                )?;
                let coordinates = point_position(index, &vertex.point)?.coordinates();
                for value in coordinates {
                    parameters.push(',');
                    parameters.push_str(&number(value));
                }
                vertex_points.push(coordinates.map(FiniteReal::get));
            }
            parameters.push(';');
            let vertex_list_index = entities.len();
            entities.push(Entity {
                type_code: 502,
                form: 1,
                label: "VERTICES",
                status: EntityStatus::PhysicallyDependent,
                parameter_body: parameters.into_bytes(),
                extent: vertex_points,
                transform: None,
                restates: body_vertex_ids
                    .iter()
                    .map(|vertex| vertex.as_str().to_owned())
                    .collect(),
                spline_claims: None,
            });

            let mut edge_ids = body_edge_ids.into_iter().collect::<Vec<_>>();
            edge_ids.sort_by(Ord::cmp);
            let mut edge_indices = BTreeMap::new();
            for (index, edge_id) in edge_ids.iter().enumerate() {
                edge_indices.insert(edge_id.clone(), index);
            }
            let edge_list_index = if edge_ids.is_empty() {
                None
            } else {
                let mut parameters = edge_ids.len().to_string();
                for edge_id in &edge_ids {
                    let edge = index.records.edges(edge_id.as_str()).ok_or_else(|| {
                        CodecError::malformed(format_args!("IGES B-rep edge {edge_id} is missing"))
                    })?;
                    let curve_index = edge_curve_indices[edge_id];
                    let ends = required_edge_ends("IGES", edge)?;
                    let start_index = vertex_indices[ends.start.as_str()];
                    let end_index = vertex_indices[ends.end.as_str()];
                    write!(
                        parameters,
                        ",{},{},{},{},{}",
                        reference_marker(curve_index),
                        reference_marker(vertex_list_index),
                        start_index + 1,
                        reference_marker(vertex_list_index),
                        end_index + 1
                    )
                    .map_err(CodecError::malformed)?;
                }
                parameters.push(';');
                let index = entities.len();
                entities.push(Entity {
                    type_code: 504,
                    form: 1,
                    label: "EDGES",
                    status: EntityStatus::PhysicallyDependentEdgeList,
                    parameter_body: parameters.into_bytes(),
                    extent: NO_COORDINATES,
                    transform: None,
                    restates: edge_ids.clone(),
                    spline_claims: None,
                });
                Some(index)
            };

            let mut loop_indices = BTreeMap::new();
            for loop_id in &body_loop_ids {
                let loop_ = required(
                    |id| topology.loops.get(id).copied(),
                    "loop",
                    loop_id,
                    format_args!("body {body_id}"),
                )?;
                let face = required(
                    |id| index.records.faces(id),
                    "face",
                    &loop_.face,
                    format_args!("B-rep loop {loop_id}"),
                )?;
                let use_count = loop_
                    .coedges()
                    .len()
                    .checked_add(loop_.vertices().count())
                    .ok_or_else(|| CodecError::Malformed("IGES loop use count overflows".into()))?;
                let mut parameters = use_count.to_string();
                let ring = loop_.coedges();
                for position in face_order(0..ring.len(), face.sense) {
                    let coedge_id = &ring[position];
                    let coedge = required(
                        |id| topology.coedges.get(id).copied(),
                        "coedge",
                        coedge_id,
                        format_args!("loop {loop_id}"),
                    )?;
                    let edge_index = edge_indices[coedge.edge.as_str()];
                    let edge_list_index = edge_list_index.ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "IGES loop {} has a coedge but no edge list",
                            loop_.id
                        ))
                    })?;
                    let sense = brep_sense(edge_use_sense(coedge.sense, face.sense));
                    let written = written_pcurves.get(coedge.id.as_str()).ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "IGES topology emission references unplanned coedge {}",
                            coedge.id
                        ))
                    })?;
                    let pcurve_entities =
                        pcurve_use_entities(ctx, index, written, &pcurve_indices, &mut entities)?;
                    write!(
                        parameters,
                        ",0,{},{},{},{}",
                        reference_marker(edge_list_index),
                        edge_index + 1,
                        sense,
                        coedge.pcurves.len()
                    )
                    .map_err(CodecError::malformed)?;
                    for (pcurve_use, pcurve_index) in pcurve_entities {
                        write!(
                            parameters,
                            ",{},{}",
                            isoparametric_flag(pcurve_use, index),
                            reference_marker(pcurve_index)
                        )
                        .map_err(CodecError::malformed)?;
                    }
                    let anchor = match face.sense {
                        Sense::Forward => &coedge.id,
                        Sense::Reversed => &ring[(position + ring.len() - 1) % ring.len()],
                    };
                    let mut following = loop_
                        .anchored_vertex_uses()
                        .iter()
                        .filter(|vertex_use| vertex_use.after == *anchor)
                        .collect::<Vec<_>>();
                    if face.sense == Sense::Reversed {
                        following.reverse();
                    }
                    for vertex_use in following {
                        let vertex_index = vertex_indices[vertex_use.vertex.as_str()];
                        write!(
                            parameters,
                            ",1,{},{},{},{}",
                            reference_marker(vertex_list_index),
                            vertex_index + 1,
                            0,
                            vertex_use.pcurves.len()
                        )
                        .map_err(CodecError::malformed)?;
                        write_pole_uses(
                            ctx,
                            &mut parameters,
                            index,
                            &vertex_use.pcurves,
                            face.sense,
                            &pcurve_indices,
                            &mut entities,
                        )?;
                    }
                }
                if let Some((vertex, pcurves)) = loop_.singular_vertex() {
                    let vertex_index = vertex_indices[vertex.as_str()];
                    write!(
                        parameters,
                        ",1,{},{},{},{}",
                        reference_marker(vertex_list_index),
                        vertex_index + 1,
                        0,
                        pcurves.len()
                    )
                    .map_err(CodecError::malformed)?;
                    write_pole_uses(
                        ctx,
                        &mut parameters,
                        index,
                        pcurves,
                        face.sense,
                        &pcurve_indices,
                        &mut entities,
                    )?;
                }
                parameters.push(';');
                let index = entities.len();
                entities.push(Entity {
                    type_code: 508,
                    form: 1,
                    label: "LOOP",
                    status: EntityStatus::PhysicallyDependent,
                    parameter_body: parameters.into_bytes(),
                    extent: NO_COORDINATES,
                    transform: None,
                    restates: vec![loop_id.as_str().to_owned()],
                    spline_claims: None,
                });
                loop_indices.insert(loop_id.as_str().to_owned(), index);
            }

            let mut face_indices = BTreeMap::new();
            for face_id in &body_face_ids {
                let face = index.records.faces(face_id.as_str()).ok_or_else(|| {
                    CodecError::malformed(format_args!("IGES B-rep face {face_id} is missing"))
                })?;
                let loops = face_loop_order(index, face)?;
                let has_outer = face_outer_loop(face, &loops).is_some();
                let mut parameters = format!(
                    "{},{},{}",
                    reference_marker(surface_indices[face.surface.as_str()]),
                    loops.len(),
                    i32::from(has_outer)
                );
                for loop_ in loops {
                    write!(
                        parameters,
                        ",{}",
                        reference_marker(loop_indices[loop_.id.as_str()])
                    )
                    .map_err(CodecError::malformed)?;
                }
                parameters.push(';');
                let index = entities.len();
                entities.push(Entity {
                    type_code: 510,
                    form: 1,
                    label: "FACE",
                    status: EntityStatus::PhysicallyDependent,
                    parameter_body: parameters.into_bytes(),
                    extent: NO_COORDINATES,
                    transform: None,
                    restates: vec![face_id.as_str().to_owned()],
                    spline_claims: None,
                });
                presentations.insert(
                    index,
                    presentation(token, ir, &display, PresentationOwner::Face(face)),
                );
                face_indices.insert(face_id.as_str().to_owned(), index);
            }

            let parts: Vec<Vec<_>> = if body.kind == BodyKind::Solid {
                shells
                    .iter()
                    .map(|shell| {
                        faces_by_shell
                            .get(shell.id.as_str())
                            .map_or_else(Vec::new, Clone::clone)
                    })
                    .collect()
            } else {
                if !version.defines_open_shells() {
                    return Err(Unwritten::of(
                        CodecError::NotImplemented(format!(
                            "IGES {} does not define emitted entity Type 514 Form 2",
                            version.name()
                        )),
                        body_face_ids
                            .iter()
                            .map(|face| face.as_str().to_owned())
                            .collect(),
                    ));
                }
                let groups = shell_groups::joined_groups(&ir.geometry.faces, &face_groups, &shells);
                if let Some(note) = shell_groups::regrouped(body, &shells, groups.len()) {
                    losses.push(IgesLossCode::WriterShellSplit.note(note));
                }
                groups
            };
            let mut shell_indices = BTreeMap::new();
            for part in parts {
                let mut parameters = part.len().to_string();
                let mut restated = Vec::<&ShellId>::new();
                for face in part {
                    write!(
                        parameters,
                        ",{},{}",
                        reference_marker(face_indices[face.id.as_str()]),
                        brep_sense(face.sense)
                    )
                    .map_err(CodecError::malformed)?;
                    if !restated.contains(&&face.shell) {
                        restated.push(&face.shell);
                    }
                }
                parameters.push(';');
                let index = entities.len();
                entities.push(Entity {
                    type_code: 514,
                    form: if body.kind == BodyKind::Solid { 1 } else { 2 },
                    label: "SHELL",
                    status: if body.kind == BodyKind::Solid {
                        EntityStatus::PhysicallyDependent
                    } else {
                        EntityStatus::Independent
                    },
                    parameter_body: parameters.into_bytes(),
                    extent: NO_COORDINATES,
                    transform: None,
                    restates: restated
                        .iter()
                        .map(|shell| shell.as_str().to_owned())
                        .collect(),
                    spline_claims: None,
                });
                if body.kind == BodyKind::Sheet {
                    presentations.insert(
                        index,
                        presentation(token, ir, &display, PresentationOwner::Body(body)),
                    );
                }
                for shell in restated {
                    shell_indices.insert(shell.as_str(), index);
                }
            }
            if body.kind == BodyKind::Solid {
                let (exterior_shell, void_shells) =
                    solid_shell_roles(region, complete_shells(index, region)?)?;
                let mut parameters = format!(
                    "{},1,{}",
                    reference_marker(shell_indices[exterior_shell.as_str()]),
                    void_shells.len()
                );
                for void_shell in void_shells {
                    write!(
                        parameters,
                        ",{},1",
                        reference_marker(shell_indices[void_shell.as_str()])
                    )
                    .map_err(CodecError::malformed)?;
                }
                parameters.push(';');
                let index = entities.len();
                let transform = body
                    .transform
                    .filter(|transform| *transform != cadmpeg_ir::transform::Transform::identity())
                    .map(|transform| {
                        rigid_placement(transform).ok_or_else(|| {
                            CodecError::NotImplemented(format!(
                                "IGES Type 124 states only a rigid body transform ({})",
                                body.id
                            ))
                        })
                    })
                    .transpose()?;
                entities.push(Entity {
                    type_code: 186,
                    form: 0,
                    label: "SOLID",
                    status: EntityStatus::Independent,
                    parameter_body: parameters.into_bytes(),
                    extent: NO_COORDINATES,
                    transform,
                    restates: vec![body.id.as_str().to_owned()],
                    spline_claims: None,
                });
                presentations.insert(
                    index,
                    presentation(token, ir, &display, PresentationOwner::Body(body)),
                );
            }
            Ok(())
        })?;
    }
    free.append_points(&mut entities, &topology_point_ids, losses);
    Ok(entities)
}

/// The Type 508 edge-use orientation of a coedge. A Type 508 loop keeps its
/// face on the left about the support normal, and a reversed face keeps it on
/// the left about the reversed normal, so a reversed face writes its loops
/// backward.
fn edge_use_sense(coedge: Sense, face: Sense) -> Sense {
    if coedge == face {
        Sense::Forward
    } else {
        Sense::Reversed
    }
}

fn face_order<T>(items: impl DoubleEndedIterator<Item = T>, face: Sense) -> Vec<T> {
    match face {
        Sense::Forward => items.collect(),
        Sense::Reversed => items.rev().collect(),
    }
}

/// The entity that a pole-vertex use on a face of sense `face` references.
/// Type 508 states no direction for a pole use: its parameter curve runs in
/// the written direction of the loop.
fn pole_use_entity(face: Sense, pcurve_use: &PcurveUse) -> CarrierEntity {
    if takes_reversed_copy(Sense::Forward, face, pcurve_use) {
        CarrierEntity::ReversedCopy
    } else {
        CarrierEntity::Stored
    }
}

fn write_pole_uses(
    ctx: &DecodeContext<'_>,
    parameters: &mut String,
    records: &TopologyIndex<'_>,
    uses: &[PcurveUse],
    face: Sense,
    pcurve_indices: &BTreeMap<String, usize>,
    entities: &mut Vec<Entity>,
) -> Result<(), CodecError> {
    for pcurve_use in face_order(uses.iter(), face) {
        let id = pcurve_use.pcurve.as_str();
        let entity = match pole_use_entity(face, pcurve_use) {
            CarrierEntity::Stored => pcurve_indices.get(id).copied(),
            CarrierEntity::ReversedCopy => {
                let pcurve = required(
                    |id| records.records.pcurves(id),
                    "pcurve",
                    &pcurve_use.pcurve,
                    "pole-vertex use",
                )?;
                entities.push(pcurve_entity(ctx, records, pcurve, Sense::Reversed)?);
                Some(entities.len() - 1)
            }
        }
        .ok_or_else(|| {
            CodecError::malformed(format_args!("IGES pcurve {id} has no stored entity"))
        })?;
        write!(
            parameters,
            ",{},{}",
            isoparametric_flag(pcurve_use, records),
            reference_marker(entity)
        )
        .map_err(CodecError::malformed)?;
    }
    Ok(())
}

fn brep_sense(sense: Sense) -> i32 {
    match sense {
        Sense::Forward => 1,
        Sense::Reversed => 0,
    }
}

fn used_brep_pcurve_ids(
    ir: &CadIr,
    loops: &BTreeSet<String>,
    coedges: &BTreeSet<String>,
) -> BTreeSet<String> {
    let mut ids = ir
        .geometry
        .coedges
        .iter()
        .filter(|coedge| coedges.contains(coedge.id.as_str()))
        .flat_map(|coedge| coedge.pcurves.iter())
        .map(|use_| use_.pcurve.as_str().to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    ids.extend(
        ir.geometry
            .loops
            .iter()
            .filter(|loop_| loops.contains(loop_.id.as_str()))
            .flat_map(Loop::vertex_pcurves)
            .map(|use_| use_.pcurve.as_str().to_owned()),
    );
    ids
}

fn report_unowned_topology_record(kind: &str, id: &str, losses: &mut Vec<LossNote>) {
    losses.push(IgesLossCode::WriterUnownedTopologyOmitted.note(format!(
        "IGES does not encode unowned {kind} topology record {id}"
    )));
}

fn report_unowned_topology(
    ir: &CadIr,
    loops: &BTreeSet<String>,
    coedges: &BTreeSet<String>,
    edges: &BTreeSet<String>,
    vertices: &BTreeSet<String>,
    pcurves: &BTreeSet<String>,
    losses: &mut Vec<LossNote>,
) {
    let geometry = &ir.geometry;
    let omitted = geometry
        .loops
        .iter()
        .map(|x| ("loop", x.id.as_str(), loops))
        .chain(
            geometry
                .coedges
                .iter()
                .map(|x| ("coedge", x.id.as_str(), coedges)),
        )
        .chain(
            geometry
                .edges
                .iter()
                .map(|x| ("edge", x.id.as_str(), edges)),
        )
        .chain(
            geometry
                .vertices
                .iter()
                .map(|x| ("vertex", x.id.as_str(), vertices)),
        )
        .chain(
            geometry
                .pcurves
                .iter()
                .map(|x| ("pcurve", x.id.as_str(), pcurves)),
        );
    for (kind, id, _) in omitted.filter(|(_, id, used)| !used.contains(*id)) {
        report_unowned_topology_record(kind, id, losses);
    }
}

/// Charges the written loops whose coedges do not meet end to end. A Type 508
/// loop states its edge uses in the order in which they do, so a reader joins
/// no closed boundary from such a list.
fn report_unchained_loops(
    index: &TopologyIndex<'_>,
    loops: &BTreeSet<String>,
    losses: &mut Vec<LossNote>,
) {
    let unchained: Vec<&str> = loops
        .iter()
        .filter(|id| {
            let ends = index.records.loops(id.as_str()).and_then(|loop_| {
                loop_
                    .coedges()
                    .iter()
                    .map(|coedge| {
                        let coedge = index.records.coedges(coedge.as_str())?;
                        let edge = index.records.edges(coedge.edge.as_str())?;
                        Some(edge.ends.as_ref()?.along(coedge.sense))
                    })
                    .collect::<Option<Vec<_>>>()
            });
            ends.is_some_and(|ends| open_joints(ends.iter().copied()).next().is_some())
        })
        .map(String::as_str)
        .collect();
    if !unchained.is_empty() {
        losses.push(IgesLossCode::WriterFaceLoopsUnchained.note(format!(
            "{} loop(s) are written with coedges that do not meet end to end, in the order the \
             document lists them: {}",
            unchained.len(),
            unchained.join(", ")
        )));
    }
}

#[derive(Default)]
struct IgnoredCarrierGeometry {
    edges: std::collections::BTreeSet<String>,
    curves: std::collections::BTreeSet<String>,
    vertices: std::collections::BTreeSet<String>,
    points: std::collections::BTreeSet<String>,
    /// Curves of wire edges, and curves that those list, of which free copies
    /// state the parts in use.
    restated: std::collections::BTreeSet<CurveId>,
}

impl IgnoredCarrierGeometry {
    fn report_omitted(&self, curves: usize, path: &str, losses: &mut Vec<LossNote>) {
        if !self.edges.is_empty() {
            losses.push(IgesLossCode::WriterDuplicateCarrierOmitted.note(format!(
                "{} free edge record(s) duplicating a written carrier were not written on the {path} path",
                self.edges.len()
            )));
        }
        if curves != 0 {
            losses.push(IgesLossCode::WriterDuplicateCarrierOmitted.note(format!(
                "{curves} free curve record(s) duplicating a written parameter curve were not written on the {path} path"
            )));
        }
    }
}

fn ignored_carrier_geometry(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
) -> Result<IgnoredCarrierGeometry, CodecError> {
    let ir = index.ir;
    let topology_edge_ids = ir
        .geometry
        .coedges
        .iter()
        .map(|coedge| coedge.edge.as_str().to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    let mut by_curve = BTreeMap::<&str, Vec<&Edge>>::new();
    for edge in &ir.geometry.edges {
        if topology_edge_ids.contains(edge.id.as_str()) {
            if let Some(curve) = edge.curve() {
                by_curve.entry(curve.as_str()).or_default().push(edge);
            }
        }
    }
    // The NURBS parameter curves of each degree, form and size, by start.
    let mut pcurves_by_shape = BTreeMap::<_, Vec<(f64, &Pcurve)>>::new();
    for pcurve in &ir.geometry.pcurves {
        let (PcurveGeometry::Nurbs { nurbs }, Some(range)) =
            (&pcurve.geometry, pcurve.parameter_range())
        else {
            continue;
        };
        let shape = (
            nurbs.degree(),
            nurbs.periodic(),
            nurbs.knots().len(),
            nurbs.control_points().len(),
        );
        pcurves_by_shape
            .entry(shape)
            .or_default()
            .push((range.get()[0], pcurve));
    }
    for pcurves in pcurves_by_shape.values_mut() {
        pcurves.sort_by(|left, right| left.0.total_cmp(&right.0));
    }
    let mut ignored = IgnoredCarrierGeometry::default();
    for edge in &ir.geometry.edges {
        if topology_edge_ids.contains(edge.id.as_str()) {
            continue;
        }
        let Some(curve_id) = edge.curve() else {
            continue;
        };
        let topology_edges = by_curve
            .get(curve_id.as_str())
            .map_or(&[][..], Vec::as_slice);
        let Some(curve) = index.records.curves(curve_id.as_str()) else {
            continue;
        };
        let matching_topology_tolerance = topology_edges
            .iter()
            .filter(|topology_edge| {
                topology_edge.curve() == Some(curve_id)
                    && topology_edge
                        .param_range()
                        .zip(edge.param_range())
                        .is_some_and(|(topology_range, edge_range)| {
                            same_range(topology_range.get(), edge_range.get())
                        })
            })
            .map(|topology_edge| edge_allowance(index, None, topology_edge))
            .fold(0.0, f64::max);
        let is_model_carrier = topology_edges.iter().any(|topology_edge| {
            topology_edge.curve() == Some(curve_id)
                && topology_edge
                    .param_range()
                    .zip(edge.param_range())
                    .is_some_and(|(topology_range, edge_range)| {
                        same_range(topology_range.get(), edge_range.get())
                    })
                && topology_edge
                    .start()
                    .and_then(|vertex| vertex_position(index, vertex))
                    .zip(
                        edge.start()
                            .and_then(|vertex| vertex_position(index, vertex)),
                    )
                    .is_some_and(|(topology_start, edge_start)| {
                        same_point(
                            topology_start.get(),
                            edge_start.get(),
                            edge_allowance(index, None, topology_edge),
                        )
                    })
                && topology_edge
                    .end()
                    .and_then(|vertex| vertex_position(index, vertex))
                    .zip(edge.end().and_then(|vertex| vertex_position(index, vertex)))
                    .is_some_and(|(topology_end, edge_end)| {
                        same_point(
                            topology_end.get(),
                            edge_end.get(),
                            edge_allowance(index, None, topology_edge),
                        )
                    })
        });
        let mut is_pcurve_carrier = false;
        // Only a NURBS curve can carry a parameter curve.
        let nurbs = match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => Some(nurbs),
            _ => None,
        };
        if let Some((edge_range, nurbs)) = edge.param_range().zip(nurbs) {
            let edge_range = edge_range.get();
            let shape = (
                nurbs.degree(),
                nurbs.periodic(),
                nurbs.knots().len(),
                nurbs.control_points().len(),
            );
            let pcurves_by_start = pcurves_by_shape.get(&shape).map_or(&[][..], Vec::as_slice);
            let window = edge_range[0].abs().max(1.0) * EPS_WRITE_DEGENERATE * 2.0;
            let first =
                pcurves_by_start.partition_point(|(start, _)| *start < edge_range[0] - window);
            let mut end_cache = BTreeMap::<u64, Option<cadmpeg_ir::scalar::FinitePoint3>>::new();
            let mut end_matches = |param: f64,
                                   vertex: Option<&cadmpeg_ir::ids::VertexId>|
             -> Result<bool, CodecError> {
                let key = param.to_bits();
                let cached = match end_cache.get(&key) {
                    Some(&value) => value,
                    None => {
                        let value = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                            &curve.geometry,
                            param,
                        ))?;
                        end_cache.insert(key, value);
                        value
                    }
                };
                Ok(vertex
                    .and_then(|v| vertex_position(index, v))
                    .zip(cached)
                    .is_some_and(|(point, eval)| {
                        same_point(point.get(), eval.get(), matching_topology_tolerance)
                    }))
            };
            for &(start_param, pcurve) in &pcurves_by_start[first..] {
                if start_param > edge_range[0] + window {
                    break;
                }
                let Some(range) = pcurve.parameter_range() else {
                    continue;
                };
                if !same_range(edge_range, range.get())
                    || !curve_matches_pcurve(&curve.geometry, range.get(), pcurve)
                {
                    continue;
                }
                if end_matches(range[0], edge.start())? && end_matches(range[1], edge.end())? {
                    is_pcurve_carrier = true;
                    break;
                }
            }
        }
        if is_model_carrier || is_pcurve_carrier {
            ignored.edges.insert(edge.id.as_str().to_owned());
            ignored.curves.insert(curve_id.as_str().to_owned());
            ignored
                .vertices
                .extend(edge.vertices().map(|vertex| vertex.as_str().to_owned()));
        }
    }
    for vertex in &ir.geometry.vertices {
        if ignored.vertices.contains(vertex.id.as_str()) {
            ignored.points.insert(vertex.point.as_str().to_owned());
        }
    }
    Ok(ignored)
}

fn curve_matches_pcurve(curve: &CurveGeometry, range: [f64; 2], pcurve: &Pcurve) -> bool {
    let CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(curve)) = curve else {
        return false;
    };
    let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        return false;
    };
    curve.degree() == nurbs.degree()
        && curve.periodic() == nurbs.periodic()
        && curve.knots().len() == nurbs.knots().len()
        && curve
            .knots()
            .iter()
            .zip(nurbs.knots())
            .all(|(left, right)| same_float(*left, *right))
        && curve.control_points().len() == nurbs.control_points().len()
        && curve
            .control_points()
            .iter()
            .zip(nurbs.control_points())
            .all(|(left, right)| {
                same_float(left.x, right.u)
                    && same_float(left.y, right.v)
                    && same_float(left.z, 0.0)
            })
        && match (curve.weights(), nurbs.weights()) {
            (None, None) => true,
            (Some(left), Some(right)) if left.len() == right.len() => left
                .iter()
                .zip(right)
                .all(|(left, right)| same_float(left.get(), right.get())),
            _ => false,
        }
        && pcurve
            .parameter_range()
            .is_some_and(|candidate| same_range(candidate.get(), range))
}

fn same_float(left: f64, right: f64) -> bool {
    (left - right).abs() <= left.abs().max(right.abs()).max(1.0) * EPS_WRITE_DEGENERATE
}

/// The refusal of `face`, which `reason` keeps from a Type 144, where
/// `version` defines no Type 143.
fn undefined_bounded_surface(
    version: crate::IgesVersion,
    face: &cadmpeg_ir::topology::Face,
    reason: &str,
) -> CodecError {
    CodecError::NotImplemented(format!(
        "IGES {} defines no Bounded Surface (Type 143) for face {}: {reason}",
        version.name(),
        face.id
    ))
}

fn topology_entities<'ir>(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    topology: &ValidatedTopology<'ir>,
    (ignored_carriers, seam_cuts): (&IgnoredCarrierGeometry, &rational_support::SeamCuts),
    lookup: &CurveLookup<'ir>,
    presentations: &mut BTreeMap<usize, Presentation>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Entity>, Unwritten> {
    let index = topology.index;
    let ir = index.ir;
    let display = DisplayIndex::of(ir);
    let ownership = ownership::SourceOwnership::build(ctx, token, ir)?;
    let version = topology.version;
    let topology_edge_ids = topology
        .coedges
        .values()
        .map(|coedge| coedge.edge.as_str().to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    let mut entities = Vec::new();
    let surface_indices =
        append_surfaces(ctx, &mut entities, ir, lookup, version, &ownership, losses)?;

    let faces = in_id_order(&ir.geometry.faces);
    let mut boundaries = Vec::new();
    let mut unclassified = BTreeSet::new();
    let model = std::cell::OnceCell::new();
    for face in &faces {
        named(face.id.as_str(), || {
            let surface_index = surface_indices[face.surface.as_str()];
            let surface = required(
                |id| index.records.surfaces(id),
                "surface",
                &face.surface,
                format_args!("face {}", face.id),
            )?;
            let loops = face_loop_order(index, face)?;
            let bounded = is_unclassified(face);
            if bounded && !version.defines_bounded_surfaces() {
                return Err(undefined_bounded_surface(
                    version,
                    face,
                    "the document does not classify its loops",
                )
                .into());
            }
            let written = |trimmed: bool| {
                loops
                    .iter()
                    .map(|loop_| written_boundary(ctx, index, loop_, &surface.geometry, trimmed))
                    .collect::<Result<Vec<_>, _>>()
            };
            let mut face_boundaries = written(!bounded)?;
            let mut unstarted = None;
            if !bounded {
                for boundary in &mut face_boundaries {
                    unstarted = turn_cut::start_at_seam_cut(
                        ctx,
                        index,
                        &model,
                        &surface.geometry,
                        seam_cuts,
                        boundary,
                    )?;
                    if unstarted.is_some() {
                        break;
                    }
                }
            }
            if let Some(reason) = unstarted {
                if !version.defines_bounded_surfaces() {
                    return Err(undefined_bounded_surface(version, face, &reason).into());
                }
                face_boundaries = written(false)?;
                losses.push(IgesLossCode::WriterLoopClassificationOmitted.note(format!(
                    "IGES face {} is written as a Type 143 with Type 141 boundaries, without \
                     its outer and inner loops: {reason}",
                    face.id
                )));
                unclassified.insert(face.id.as_str());
            }
            boundaries.extend(
                face_boundaries
                    .into_iter()
                    .map(|boundary| (surface_index, boundary)),
            );
            Ok(())
        })?;
    }
    let mut stored_edges = BTreeMap::<&str, StoredEdgeForm>::new();
    let mut stored_pcurves = BTreeSet::new();
    for (_, boundary) in &boundaries {
        for written in &boundary.coedges {
            if let Some(form) = boundary.stored_edge_form(written) {
                let stored = stored_edges
                    .entry(written.carrier.edge.id.as_str())
                    .or_insert(form);
                *stored = (*stored).max(form);
            }
            stored_pcurves.extend(stored_pcurve_ids(&written.pcurves));
        }
    }

    let mut edge_indices = BTreeMap::new();
    let mut consumed_curves = std::collections::BTreeSet::new();
    let mut consumed_points = std::collections::BTreeSet::new();
    for edge in in_id_order(&ir.geometry.edges) {
        if !topology_edge_ids.contains(edge.id.as_str()) {
            continue;
        }
        named(edge.id.as_str(), || {
            let (curve_id, _, geometry) = edge_carrier(index, edge)?;
            mark_curve_descendants(lookup, curve_id, &mut consumed_curves)?;
            let mut restated = vec![edge.id.as_str().to_owned()];
            for vertex in edge.vertices() {
                let point = vertex_point_id(index, vertex)?.as_str().to_owned();
                consumed_points.insert(point.clone());
                restated.push(point);
            }
            let Some(form) = stored_edges.get(edge.id.as_str()) else {
                return Ok(());
            };
            let span = edge_span(ctx, index, index.curve_lookup(), edge, &geometry)?;
            let request = CurveEntityRequest {
                lookup,
                version,
                curve_id,
                geometry: &geometry,
                span: Some(&span),
                sense: Sense::Forward,
                status: EntityStatus::PhysicallyDependent,
                reference_offset: 0,
            };
            let stored = match form {
                StoredEdgeForm::Whole => {
                    StoredEdgeCurve::Whole(append_curve_entity(ctx, &mut entities, ir, request)?)
                }
                StoredEdgeForm::Constituents => StoredEdgeCurve::Constituents(
                    append_curve_constituents(ctx, &mut entities, ir, request)?,
                ),
            };
            let stored_indices = match &stored {
                StoredEdgeCurve::Whole(index) => vec![*index],
                StoredEdgeCurve::Constituents(indices) => indices.clone(),
            };
            for stored_index in stored_indices {
                entities[stored_index]
                    .restates
                    .extend(restated.iter().cloned());
            }
            edge_indices.insert(edge.id.as_str().to_owned(), stored);
            Ok(())
        })?;
    }

    let free = FreeRecordPlan {
        ir,
        lookup,
        ownership: &ownership,
        ignored: ignored_carriers,
        path: "trimmed-sheet",
    };
    free.append_curves(
        ctx,
        (token, version),
        &surface_indices,
        &mut entities,
        &mut consumed_curves,
        losses,
    )?;

    let pcurve_indices = append_pcurves(ctx, topology, &stored_pcurves, &mut entities)?;

    let mut boundary_indices = BTreeMap::new();
    let mut curve_on_surface_indices = BTreeMap::new();
    for (surface_index, boundary) in &boundaries {
        let entity = named(boundary.loop_.id.as_str(), || {
            Ok(if boundary.trimmed {
                curve_on_surface_entity(
                    ctx,
                    index,
                    &mut entities,
                    CurveOnSurfaceEntityRequest {
                        lookup,
                        version,
                        boundary,
                        surface_index: *surface_index,
                        edge_indices: &edge_indices,
                        pcurve_indices: &pcurve_indices,
                    },
                )?
            } else {
                boundary_entity(
                    ctx,
                    index,
                    boundary,
                    *surface_index,
                    (&edge_indices, &pcurve_indices),
                    &mut entities,
                )?
            })
        })?;
        let index = entities.len();
        let mut entity = entity;
        entity.restates.push(boundary.loop_.id.as_str().to_owned());
        entities.push(entity);
        let indices = if boundary.trimmed {
            &mut curve_on_surface_indices
        } else {
            &mut boundary_indices
        };
        indices.insert(boundary.loop_.id.as_str().to_owned(), index);
    }

    let owners = ir.geometry.body_owners();
    for face in &faces {
        named(face.id.as_str(), || {
            let surface_index = surface_indices[face.surface.as_str()];
            let loops = face_loop_order(index, face)?;
            let bounded = unclassified.contains(face.id.as_str()) || is_unclassified(face);
            let mut parameters = if bounded {
                let representation = loops
                    .first()
                    .and_then(|loop_| loop_.coedges().first())
                    .map(|coedge_id| {
                        required(
                            |id| topology.coedges.get(id).copied(),
                            "coedge",
                            coedge_id,
                            format_args!("face {}", face.id),
                        )
                    })
                    .transpose()?
                    .map_or(0, |coedge| i32::from(!coedge.pcurves.is_empty()));
                format!(
                    "{representation},{},{}",
                    reference_marker(surface_index),
                    loops.len()
                )
            } else {
                let outer = face_outer_loop(face, &loops);
                let inner = if outer.is_some() {
                    &loops[1..]
                } else {
                    &loops[..]
                };
                let mut parameters = format!(
                    "{},{},{},{}",
                    reference_marker(surface_index),
                    i32::from(outer.is_some()),
                    inner.len(),
                    outer.map_or_else(
                        || "0".into(),
                        |loop_| reference_marker(curve_on_surface_indices[loop_.id.as_str()]),
                    )
                );
                for loop_ in inner {
                    parameters.push(',');
                    parameters.push_str(&reference_marker(
                        curve_on_surface_indices[loop_.id.as_str()],
                    ));
                }
                parameters
            };
            if bounded {
                for loop_ in &loops {
                    parameters.push(',');
                    parameters.push_str(&reference_marker(boundary_indices[loop_.id.as_str()]));
                }
            }
            parameters.push(';');
            let body = owners
                .of_face(face)
                .and_then(|body| index.records.bodies(body.as_str()))
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES sheet face {} has no owning body",
                        face.id
                    ))
                })?;
            let index = entities.len();
            entities.push(Entity {
                type_code: if bounded { 143 } else { 144 },
                form: 0,
                label: if bounded { "BOUNDED" } else { "TRIMMED" },
                status: EntityStatus::Independent,
                parameter_body: parameters.into_bytes(),
                extent: NO_COORDINATES,
                transform: None,
                restates: vec![face.id.as_str().to_owned()],
                spline_claims: None,
            });
            presentations.insert(
                index,
                trimmed_face_presentation(token, ir, &display, body, face),
            );
            Ok(())
        })?;
    }

    free.append_points(&mut entities, &consumed_points, losses);
    Ok(entities)
}

fn coedge_edge<'ir>(index: &TopologyIndex<'ir>, coedge: &Coedge) -> Result<&'ir Edge, CodecError> {
    required(
        |id| index.records.edges(id),
        "edge",
        &coedge.edge,
        format_args!("coedge {}", coedge.id),
    )
}

fn edge_curve<'a, 'ir>(
    index: &TopologyIndex<'ir>,
    edge: &'a Edge,
) -> Result<(&'a CurveId, &'ir cadmpeg_ir::geometry::Curve), CodecError> {
    let curve_id = edge.curve().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES writer does not encode carrier-less edge {}",
            edge.id
        ))
    })?;
    let curve = required(
        |id| index.records.curves(id),
        "curve",
        curve_id,
        format_args!("edge {}", edge.id),
    )?;
    Ok((curve_id, curve))
}

/// The curve of `edge` and its solved geometry in the frame of the file.
fn edge_carrier<'a, 'ir>(
    index: &TopologyIndex<'ir>,
    edge: &'a Edge,
) -> Result<(&'a CurveId, &'ir cadmpeg_ir::geometry::Curve, CurveGeometry), CodecError> {
    let (curve_id, curve) = edge_curve(index, edge)?;
    Ok((curve_id, curve, flatten_curve(solved_curve(curve)?)?))
}

/// The span of the curve of `edge`, once its curve, its vertices, and their
/// points are known to be there. Adds the vertices to `used_vertices`.
fn written_edge(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    edge: &Edge,
    used_vertices: &mut BTreeSet<String>,
) -> Result<CurveSpan, Unwritten> {
    let span = named(edge.id.as_str(), || {
        let (.., geometry) = edge_carrier(index, edge)?;
        Ok(edge_span(
            ctx,
            index,
            index.curve_lookup(),
            edge,
            &geometry,
        )?)
    })?;
    for vertex_id in edge.vertices() {
        let vertex = required(
            |id| index.records.vertices(id),
            "vertex",
            vertex_id,
            format_args!("edge {}", edge.id),
        )?;
        point_position(index, &vertex.point)?;
        used_vertices.insert(vertex.id.as_str().to_owned());
    }
    Ok(span)
}

fn validate_trimmed_sheet_topology<'a>(
    ctx: &DecodeContext<'_>,
    index: &'a TopologyIndex<'a>,
    ignored_carriers: &IgnoredCarrierGeometry,
    lookup: &CurveLookup<'a>,
    version: crate::IgesVersion,
    losses: &mut Vec<LossNote>,
) -> Result<ValidatedTopology<'a>, Unwritten> {
    let ir = index.ir;
    let unjoined = |unwritten: Unwritten| Unwritten {
        unjoined: true,
        ..unwritten
    };
    if ir.geometry.faces.is_empty() {
        return Err(CodecError::NotImplemented(
            "IGES semantic writer requires at least one face for topology output".into(),
        )
        .into());
    }
    let supported_bodies = supported_bodies(ir);
    let supported_body_ids = supported_bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let supported_region_count = ir
        .geometry
        .regions
        .iter()
        .filter(|region| supported_body_ids.contains(&region.body))
        .count();
    let owners = ir.geometry.body_owners();
    let supported_shell_count = ir
        .geometry
        .shells
        .iter()
        .filter_map(|shell| owners.of_shell(&shell.id))
        .filter(|body| supported_body_ids.contains(*body))
        .count();
    if supported_bodies.len() != ir.geometry.faces.len()
        || supported_region_count != ir.geometry.faces.len()
        || supported_shell_count != ir.geometry.faces.len()
    {
        let geometry = &ir.geometry;
        let child_lists = geometry.child_lists();
        let records = supported_bodies
            .iter()
            .filter(|body| {
                let [region] = child_lists.stated_body_regions(&body.id) else {
                    return true;
                };
                let shells = region.stated_shells().collect::<Vec<_>>();
                let [shell] = shells[..] else {
                    return true;
                };
                child_lists.stated_shell_faces(shell).len() != 1
            })
            .map(|body| body.id.as_str())
            .chain(
                geometry
                    .faces
                    .iter()
                    .filter(|face| {
                        !owners
                            .of_face(face)
                            .is_some_and(|body| supported_body_ids.contains(body))
                    })
                    .map(|face| face.id.as_str()),
            )
            .map(str::to_owned)
            .collect();
        return Err(Unwritten::of(
            CodecError::NotImplemented(
                "IGES semantic writer currently encodes one trimmed sheet face per body".into(),
            ),
            records,
        ));
    }
    let mut owned_faces = std::collections::BTreeSet::new();
    for body in &ir.geometry.bodies {
        if is_decoder_free_geometry_body(body) {
            continue;
        }
        named(body.id.as_str(), || {
            let regions = complete_regions(index, &body.id)?;
            let ([region], BodyKind::Sheet) = (regions, body.kind) else {
                return Err(CodecError::NotImplemented(format!(
                    "IGES semantic writer only encodes single-face sheet body {}",
                    body.id
                ))
                .into());
            };
            let [shell_id] = complete_shells(index, region)? else {
                return Err(CodecError::malformed(format_args!(
                    "IGES region {} is not owned by body {} with one shell",
                    region.id, body.id
                ))
                .into());
            };
            let shell = required(
                |id| index.records.shells(id),
                "shell",
                shell_id,
                format_args!("region {}", region.id),
            )?;
            let shell_faces = index.model.child_lists().stated_shell_faces(&shell.id);
            let ([face], true) = (
                shell_faces,
                shell.region == region.id && shell.members.is_empty(),
            ) else {
                return Err(CodecError::NotImplemented(format!(
                    "IGES semantic writer only encodes a single face in shell {}",
                    shell.id
                ))
                .into());
            };
            if !owned_faces.insert(face.id.as_str().to_owned()) {
                return Err(CodecError::malformed(format_args!(
                    "IGES face {} is owned by more than one sheet shell",
                    face.id
                ))
                .into());
            }
            Ok(())
        })?;
    }
    if owned_faces.len() != ir.geometry.faces.len() {
        return Err(CodecError::Malformed(
            "IGES sheet body hierarchy does not own every face exactly once".into(),
        )
        .into());
    }

    let mut used = UsedTopology::default();
    let mut refused_faces = Vec::<Unwritten>::new();
    for face in &ir.geometry.faces {
        let checked = named(face.id.as_str(), || {
            if face.sense != Sense::Forward {
                return Err(CodecError::NotImplemented(format!(
                    "IGES Type 144 output cannot encode reversed face sense {}; the writer reverses the sense only by exchanging the parameters of a plane or B-spline support whose parameter curves are lines or B-spline curves",
                    face.id
                ))
                .into());
            }
            let surface = required(
                |id| index.records.surfaces(id),
                "surface",
                &face.surface,
                format_args!("face {}", face.id),
            )?;
            surface_entities_for_ir(ctx, ir, lookup, surface, 0, version)?;
            let loops = face_loop_order(index, face)?;
            let trimmed = !is_unclassified(face);
            let mut bounded_representation = None;
            for loop_ in loops {
                used.loop_(face, loop_)?;
                if loop_.coedges().is_empty() || loop_.vertices().next().is_some() {
                    return Err(CodecError::NotImplemented(format!(
                        "IGES semantic writer only encodes edge loops without pole vertices ({})",
                        loop_.id
                    ))
                    .into());
                }
                let first_pcurve_count = loop_.coedges().first().and_then(|coedge_id| {
                    index
                        .records
                        .coedges(coedge_id.as_str())
                        .map(|coedge| coedge.pcurves.len())
                });
                let Some(first_pcurve_count) = first_pcurve_count else {
                    return Err(CodecError::malformed(format_args!(
                        "IGES loop {} references a missing first coedge",
                        loop_.id
                    ))
                    .into());
                };
                if !trimmed {
                    let loop_has_pcurves = first_pcurve_count != 0;
                    if bounded_representation.is_some_and(|expected| expected != loop_has_pcurves) {
                        return Err(CodecError::NotImplemented(format!(
                        "IGES Type 143 requires one representation type for every boundary loop ({})",
                        face.id
                    )).into());
                    }
                    bounded_representation = Some(loop_has_pcurves);
                }
                for coedge_id in loop_.coedges() {
                    let coedge = used.coedge(index, loop_, coedge_id)?;
                    if coedge.radial_next != coedge.id {
                        return Err(CodecError::malformed(format_args!(
                            "IGES coedge {} is not a simple laminar loop use",
                            coedge.id
                        ))
                        .into());
                    }
                    if coedge.pcurves.is_empty() != (first_pcurve_count == 0) {
                        return Err(CodecError::NotImplemented(format!(
                            "IGES Type {} requires consistent parameter-curve presence per loop ({})",
                            if trimmed { 142 } else { 141 },
                            loop_.id
                        ))
                        .into());
                    }
                    let edge = coedge_edge(index, coedge)?;
                    if !used.edges.insert(edge.id.as_str().to_owned()) {
                        used.twice = true;
                        return Err(CodecError::NotImplemented(format!(
                            "IGES semantic writer does not yet encode a shared or seam edge {}",
                            edge.id
                        ))
                        .into());
                    }
                    used.checked_edge(ctx, index, (face, surface), (coedge, edge), losses)?;
                }
            }
            Ok(())
        });
        if let Err(unwritten) = checked {
            used.refuse(&mut refused_faces, unwritten)
                .map_err(unjoined)?;
        }
    }
    if let Some(unwritten) = Unwritten::together(refused_faces) {
        return Err(unjoined(unwritten));
    }
    Ok(used.validated(index, ignored_carriers, version, losses))
}

fn is_decoder_free_geometry_body(body: &cadmpeg_ir::topology::Body) -> bool {
    body.id.as_str() == "iges:model:body#free-geometry"
        && body.kind == BodyKind::Wire
        && body.name.as_deref() == Some("IGES free geometry")
}

fn face_loop_order<'a>(
    index: &TopologyIndex<'a>,
    face: &cadmpeg_ir::topology::Face,
) -> Result<Vec<&'a Loop>, CodecError> {
    let mut loops = Vec::new();
    for loop_id in face_boundary(face)? {
        let loop_ = required(
            |id| index.records.loops(id),
            "loop",
            loop_id,
            format_args!("face {}", face.id),
        )?;
        loops.push(loop_);
    }
    Ok(loops)
}

/// Whether `face` states loops without which of them is the outer one.
fn is_unclassified(face: &cadmpeg_ir::topology::Face) -> bool {
    matches!(
        face.loops.boundary(),
        Some(FaceBoundary::Unspecified([_, ..]))
    )
}

fn face_outer_loop<'a>(face: &cadmpeg_ir::topology::Face, loops: &'a [&Loop]) -> Option<&'a Loop> {
    loops
        .first()
        .copied()
        .filter(|loop_| face.loop_role(&loop_.id) == LoopBoundaryRole::Outer)
}

struct BoundaryCoedge<'ir> {
    coedge: &'ir Coedge,
    edge: &'ir Edge,
    curve_id: &'ir CurveId,
    geometry: CurveGeometry,
    span: CurveSpan,
}

impl BoundaryCoedge<'_> {
    fn written(&self, direction: Sense) -> Sense {
        if self.coedge.sense == direction {
            Sense::Forward
        } else {
            Sense::Reversed
        }
    }
}

fn boundary_coedge<'ir>(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'ir>,
    loop_: &Loop,
    coedge_id: &CoedgeId,
) -> Result<BoundaryCoedge<'ir>, CodecError> {
    let coedge = required(
        |id| index.records.coedges(id),
        "coedge",
        coedge_id,
        format_args!("loop {}", loop_.id),
    )?;
    let edge = coedge_edge(index, coedge)?;
    let (curve_id, _, geometry) = edge_carrier(index, edge)?;
    let span = edge_span(ctx, index, index.curve_lookup(), edge, &geometry)?;
    Ok(BoundaryCoedge {
        coedge,
        edge,
        curve_id,
        geometry,
        span,
    })
}

struct WrittenCoedge<'ir> {
    carrier: BoundaryCoedge<'ir>,
    /// The model curve entity. A Type 141 boundary states the coedge sense,
    /// so it references the stored edge curve.
    model: CarrierEntity,
    pcurves: Vec<WrittenPcurveUse<'ir>>,
    /// The cut in the model curve of the coedge where a Type 142 boundary
    /// starts inside it.
    cut: Option<turn_cut::CoedgeCut>,
}

struct WrittenBoundary<'ir> {
    loop_: &'ir Loop,
    /// Whether the boundary is a Type 142 curve on a surface.
    trimmed: bool,
    coedges: Vec<WrittenCoedge<'ir>>,
}

impl WrittenBoundary<'_> {
    /// Whether the boundary writes its model curve as one Type 102 composite
    /// of its coedge curves. A Type 102 entity cannot be a constituent of
    /// another one, so that composite takes the constituents of a composite
    /// edge curve.
    fn composes_model_curve(&self) -> bool {
        self.trimmed && self.coedges.len() > 1
    }

    fn stored_edge_form(&self, coedge: &WrittenCoedge<'_>) -> Option<StoredEdgeForm> {
        (coedge.model == CarrierEntity::Stored && coedge.cut.is_none()).then(|| {
            if self.composes_model_curve()
                && matches!(
                    coedge.carrier.geometry,
                    CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
                )
            {
                StoredEdgeForm::Constituents
            } else {
                StoredEdgeForm::Whole
            }
        })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum StoredEdgeForm {
    Constituents,
    Whole,
}

enum StoredEdgeCurve {
    Whole(usize),
    /// The constituents of a Type 102 composite, without the composite.
    Constituents(Vec<usize>),
}

fn written_boundary<'ir>(
    ctx: &DecodeContext<'_>,
    index: &'ir TopologyIndex<'ir>,
    loop_: &'ir Loop,
    surface: &'ir SurfaceGeometry,
    trimmed: bool,
) -> Result<WrittenBoundary<'ir>, CodecError> {
    let carriers = loop_
        .coedges()
        .iter()
        .map(|coedge_id| boundary_coedge(ctx, index, loop_, coedge_id))
        .collect::<Result<Vec<_>, _>>()?;
    let orientation = |carrier: &BoundaryCoedge<'ir>, written: Sense| PcurveOrientationContext {
        ctx,
        index,
        surface,
        natural_start: carrier.span.start,
        natural_end: carrier.span.end,
        direction: UseDirection {
            traversal: carrier.coedge.sense,
            written,
        },
        tolerance: use_allowance(index, carrier.coedge, carrier.edge),
        owner: carrier.coedge.id.as_str(),
        coedge: Some(carrier.coedge),
    };
    let coedges = if trimmed {
        let mut chained = carriers
            .into_iter()
            .map(|carrier| {
                let coedge: &'ir Coedge = carrier.coedge;
                let chain = orientation(&carrier, coedge.sense).orientation(&coedge.pcurves)?;
                Ok((carrier, chain))
            })
            .collect::<Result<Vec<_>, CodecError>>()?;
        let copies = |direction: Sense| {
            chained
                .iter()
                .map(|(carrier, chain)| {
                    let written = carrier.written(direction);
                    usize::from(written == Sense::Reversed)
                        + reversed_pcurve_copies(*chain, written, &carrier.coedge.pcurves)
                })
                .sum::<usize>()
        };
        let imaged = chained
            .iter()
            .any(|(carrier, _)| !carrier.coedge.pcurves.is_empty());
        let direction = if imaged && copies(Sense::Reversed) < copies(Sense::Forward) {
            chained.reverse();
            Sense::Reversed
        } else {
            Sense::Forward
        };
        chained
            .into_iter()
            .map(|(carrier, chain)| {
                let coedge: &'ir Coedge = carrier.coedge;
                let written = carrier.written(direction);
                let pcurves = orientation(&carrier, written)
                    .written_uses_for_chain(chain, &coedge.pcurves)?;
                Ok(WrittenCoedge {
                    carrier,
                    model: if written == Sense::Forward {
                        CarrierEntity::Stored
                    } else {
                        CarrierEntity::ReversedCopy
                    },
                    pcurves,
                    cut: None,
                })
            })
            .collect::<Result<Vec<_>, CodecError>>()?
    } else {
        carriers
            .into_iter()
            .map(|carrier| {
                let coedge: &'ir Coedge = carrier.coedge;
                let pcurves = orientation(&carrier, coedge.sense).written_uses(&coedge.pcurves)?;
                Ok(WrittenCoedge {
                    carrier,
                    model: CarrierEntity::Stored,
                    pcurves,
                    cut: None,
                })
            })
            .collect::<Result<Vec<_>, CodecError>>()?
    };
    Ok(WrittenBoundary {
        loop_,
        trimmed,
        coedges,
    })
}

fn boundary_entity(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    boundary: &WrittenBoundary<'_>,
    surface_index: usize,
    curve_indices: (&BTreeMap<String, StoredEdgeCurve>, &BTreeMap<String, usize>),
    entities: &mut Vec<Entity>,
) -> Result<Entity, CodecError> {
    let (edge_indices, pcurve_indices) = curve_indices;
    let has_pcurves = boundary
        .coedges
        .first()
        .is_some_and(|written| !written.carrier.coedge.pcurves.is_empty());
    let representation = i32::from(has_pcurves);
    let mut parameters = format!(
        "{representation},{BOUNDARY_PREFERENCE_MODEL_CURVES},{},{}",
        reference_marker(surface_index),
        boundary.coedges.len()
    );
    for written in &boundary.coedges {
        let coedge = written.carrier.coedge;
        let Some(StoredEdgeCurve::Whole(edge_index)) = edge_indices.get(coedge.edge.as_str())
        else {
            return Err(CodecError::malformed(format_args!(
                "IGES boundary loop {} references missing edge entity {}",
                boundary.loop_.id, coedge.edge
            )));
        };
        let sense = match coedge.sense {
            Sense::Forward => 1,
            Sense::Reversed => 2,
        };
        parameters.push(',');
        parameters.push_str(&reference_marker(*edge_index));
        write!(parameters, ",{sense},{}", written.pcurves.len()).map_err(CodecError::malformed)?;
        for (_, pcurve_index) in
            pcurve_use_entities(ctx, index, &written.pcurves, pcurve_indices, entities)?
        {
            parameters.push(',');
            parameters.push_str(&reference_marker(pcurve_index));
        }
    }
    parameters.push(';');
    Ok(Entity {
        type_code: 141,
        form: 0,
        label: "BOUNDARY",
        status: EntityStatus::PhysicallyDependent,
        parameter_body: parameters.into_bytes(),
        extent: NO_COORDINATES,
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    })
}

#[derive(Clone, Copy)]
struct CurveOnSurfaceEntityRequest<'a, 'ir> {
    lookup: &'a CurveLookup<'ir>,
    version: crate::IgesVersion,
    boundary: &'a WrittenBoundary<'ir>,
    surface_index: usize,
    edge_indices: &'a BTreeMap<String, StoredEdgeCurve>,
    pcurve_indices: &'a BTreeMap<String, usize>,
}

fn curve_on_surface_entity(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    entities: &mut Vec<Entity>,
    request: CurveOnSurfaceEntityRequest<'_, '_>,
) -> Result<Entity, CodecError> {
    let CurveOnSurfaceEntityRequest {
        lookup,
        version,
        boundary,
        surface_index,
        edge_indices,
        pcurve_indices,
    } = request;
    let composes = boundary.composes_model_curve();
    let mut model_children = Vec::new();
    let mut pcurve_children = Vec::new();
    let mut parts = boundary
        .coedges
        .iter()
        .map(|written| (written, 0..written.pcurves.len(), None))
        .collect::<Vec<_>>();
    if let Some((first, cut)) = boundary
        .coedges
        .first()
        .and_then(|written| Some((written, written.cut.as_ref()?)))
    {
        parts[0] = (
            first,
            cut.first_use..first.pcurves.len(),
            Some(&cut.spans[0]),
        );
        parts.push((first, 0..cut.first_use, Some(&cut.spans[1])));
    }
    for (written, uses, span) in parts {
        let carrier = &written.carrier;
        if let Some(span) = span {
            let request = CurveEntityRequest {
                lookup,
                version,
                curve_id: carrier.curve_id,
                geometry: &carrier.geometry,
                span: Some(span),
                sense: if written.model == CarrierEntity::Stored {
                    Sense::Forward
                } else {
                    Sense::Reversed
                },
                status: EntityStatus::PhysicallyDependent,
                reference_offset: 0,
            };
            model_children.extend(append_curve_constituents(ctx, entities, index.ir, request)?);
        } else {
            match written.model {
                CarrierEntity::Stored => match edge_indices.get(carrier.edge.id.as_str()) {
                    Some(StoredEdgeCurve::Whole(index)) => model_children.push(*index),
                    Some(StoredEdgeCurve::Constituents(indices)) => {
                        model_children.extend(indices.iter().copied());
                    }
                    None => {
                        return Err(CodecError::malformed(format_args!(
                            "IGES Type 142 loop {} references missing edge entity {}",
                            boundary.loop_.id, carrier.edge.id
                        )));
                    }
                },
                CarrierEntity::ReversedCopy => {
                    let request = CurveEntityRequest {
                        lookup,
                        version,
                        curve_id: carrier.curve_id,
                        geometry: &carrier.geometry,
                        span: Some(&carrier.span),
                        sense: Sense::Reversed,
                        status: EntityStatus::PhysicallyDependent,
                        reference_offset: 0,
                    };
                    if composes {
                        model_children
                            .extend(append_curve_constituents(ctx, entities, index.ir, request)?);
                    } else {
                        model_children.push(append_curve_entity(ctx, entities, index.ir, request)?);
                    }
                }
            }
        }
        pcurve_children.extend(
            pcurve_use_entities(ctx, index, &written.pcurves[uses], pcurve_indices, entities)?
                .into_iter()
                .map(|(_, index)| index),
        );
    }
    if model_children.is_empty() {
        return Err(CodecError::NotImplemented(format!(
            "IGES Type 144 loop {} requires model curve carriers",
            boundary.loop_.id
        )));
    }
    let model_curve = if model_children.len() == 1 {
        model_children[0]
    } else {
        push_composite_entity(
            entities,
            &model_children,
            "MODEL",
            EntityStatus::PhysicallyDependent,
        )?
    };
    let parameter_curve = match pcurve_children.as_slice() {
        [] => "0".to_owned(),
        [child] => reference_marker(*child),
        children => reference_marker(push_composite_entity(
            entities,
            children,
            "PCURVE",
            version.composite_parameter_curve_status(),
        )?),
    };
    Ok(Entity {
        type_code: 142,
        form: 0,
        label: "CURVSURF",
        status: EntityStatus::PhysicallyDependent,
        parameter_body: format!(
            "{CURVE_ON_SURFACE_CREATION_UNSPECIFIED},{},{},{},{CURVE_ON_SURFACE_PREFERENCE_MODEL_CURVE};",
            reference_marker(surface_index),
            parameter_curve,
            reference_marker(model_curve)
        )
        .into_bytes(),
        extent: NO_COORDINATES,
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    })
}

fn push_composite_entity(
    entities: &mut Vec<Entity>,
    children: &[usize],
    label: &'static str,
    status: EntityStatus,
) -> Result<usize, CodecError> {
    push_composite_entity_with_reference_offset(entities, children, label, status, 0)
}

fn push_composite_entity_with_reference_offset(
    entities: &mut Vec<Entity>,
    children: &[usize],
    label: &'static str,
    status: EntityStatus,
    reference_offset: usize,
) -> Result<usize, CodecError> {
    let children = flatten_composite_children(entities, children)?;
    if children.is_empty() {
        return Err(CodecError::Malformed(
            "IGES composite curve has no children".into(),
        ));
    }
    let mut parameters = children.len().to_string();
    for child in children {
        let child = child
            .checked_add(reference_offset)
            .ok_or_else(|| CodecError::Malformed("IGES entity index overflows".into()))?;
        parameters.push(',');
        parameters.push_str(&reference_marker(child));
    }
    parameters.push(';');
    let index = entities.len();
    entities.push(Entity {
        type_code: 102,
        form: 0,
        label,
        status,
        parameter_body: parameters.into_bytes(),
        extent: NO_COORDINATES,
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    });
    Ok(index)
}

fn flatten_composite_children(
    entities: &[Entity],
    children: &[usize],
) -> Result<Vec<usize>, CodecError> {
    let mut flattened = Vec::new();
    let mut active = BTreeSet::new();
    for child in children {
        flatten_composite_child(entities, *child, &mut active, &mut flattened)?;
    }
    Ok(flattened)
}

fn flatten_composite_child(
    entities: &[Entity],
    index: usize,
    active: &mut BTreeSet<usize>,
    flattened: &mut Vec<usize>,
) -> Result<(), CodecError> {
    let entity = entities.get(index).ok_or_else(|| {
        CodecError::Malformed("IGES composite curve child index is out of range".into())
    })?;
    if entity.type_code != 102 {
        flattened.push(index);
        return Ok(());
    }
    if !active.insert(index) {
        return Err(CodecError::Malformed(
            "IGES emitted composite curve graph contains a cycle".into(),
        ));
    }
    let references = composite_entity_references(entity)?;
    for child in references {
        flatten_composite_child(entities, child, active, flattened)?;
    }
    active.remove(&index);
    Ok(())
}

fn composite_entity_references(entity: &Entity) -> Result<Vec<usize>, CodecError> {
    if entity.type_code != 102 {
        return Err(CodecError::Malformed(
            "IGES composite reference extraction received a non-composite entity".into(),
        ));
    }
    let text = std::str::from_utf8(&entity.parameter_body).map_err(|_| {
        CodecError::Malformed("IGES emitted composite curve parameters are not UTF-8".into())
    })?;
    let mut fields = text.trim_end_matches(';').split(',');
    let count = fields
        .next()
        .ok_or_else(|| {
            CodecError::Malformed("IGES emitted composite curve has no constituent count".into())
        })?
        .parse::<usize>()
        .map_err(|_| {
            CodecError::Malformed(
                "IGES emitted composite curve has an invalid constituent count".into(),
            )
        })?;
    let references = fields
        .map(|field| {
            field
                .strip_prefix("@R")
                .and_then(|field| field.strip_suffix('@'))
                .ok_or_else(|| {
                    CodecError::Malformed(
                        "IGES emitted composite curve has a non-pointer constituent".into(),
                    )
                })?
                .parse::<usize>()
                .map_err(|_| {
                    CodecError::Malformed(
                        "IGES emitted composite curve has an invalid constituent pointer".into(),
                    )
                })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if references.len() != count {
        return Err(CodecError::Malformed(
            "IGES emitted composite curve constituent count disagrees with its list".into(),
        ));
    }
    Ok(references)
}

fn oriented_curve_entity(
    ctx: &DecodeContext<'_>,
    geometry: &CurveGeometry,
    span: &CurveSpan,
    sense: Sense,
    version: crate::IgesVersion,
) -> Result<Entity, CodecError> {
    let solved = geometry
        .solved()
        .ok_or_else(|| CodecError::NotImplemented("IGES carrier has no solved geometry".into()))?;
    let mut entity = if sense == Sense::Forward {
        curve_entity(ctx, solved, Some(span), version)?
    } else {
        let (reversed, range) = match solved {
            SolvedCurveGeometry::Line(_) => (Cow::Borrowed(solved), span.range),
            SolvedCurveGeometry::Nurbs(nurbs) => {
                let (reversed, range) = reverse_nurbs(nurbs, span.range)?;
                (Cow::Owned(SolvedCurveGeometry::Nurbs(reversed)), range)
            }
            _ => {
                let mut reversed = solved.clone();
                reversed.reverse_parameterization().ok_or_else(|| {
                    CodecError::NotImplemented(format!(
                        "IGES reversed Type 142 edge carrier is unsupported ({geometry:?})"
                    ))
                })?;
                let [start, end] = span.range.finite_components();
                (
                    Cow::Owned(reversed),
                    FiniteVector::from([end.negated(), start.negated()]),
                )
            }
        };
        let reversed_span = CurveSpan {
            range,
            start: span.end,
            end: span.start,
        };
        curve_entity(ctx, &reversed, Some(&reversed_span), version)?
    };
    entity.status = EntityStatus::PhysicallyDependent;
    Ok(entity)
}

fn procedural_pcurve_source_map(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    surface_id: &SurfaceId,
) -> Result<Option<(f64, f64)>, CodecError> {
    let ir = index.ir;
    let Some(construction) = index
        .records
        .surfaces(surface_id.as_str())
        .filter(|surface| surface.geometry.solved().is_none())
        .and_then(|surface| surface.geometry.procedural_construction())
    else {
        return Ok(None);
    };
    let Some(procedural) = index.records.procedural_surfaces(construction.as_str()) else {
        return Ok(None);
    };
    let (directrix, stated) = match procedural.definition() {
        ProceduralSurfaceDefinition::Extrusion(extrusion) => (
            extrusion.directrix(),
            extrusion
                .parameter_interval()
                .map(IncreasingParameterInterval::endpoints),
        ),
        ProceduralSurfaceDefinition::Revolution(revolution) => (
            revolution.directrix(),
            revolution
                .parameter_interval()
                .map(IncreasingParameterInterval::endpoints),
        ),
        _ => return Ok(None),
    };
    let source_curve = index.records.curves(directrix.as_str()).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "IGES procedural surface directrix {directrix} is missing"
        ))
    })?;
    let geometry = flatten_curve(solved_curve(source_curve)?)?;
    let carrier_interval = construction_carrier_interval(
        ctx,
        ir,
        index.curve_lookup(),
        (directrix, &geometry),
        procedural,
        stated.unwrap_or([0.0, 1.0]),
    )?;
    let file_interval =
        directrix_file_interval(curve_is_line(source_curve), stated).unwrap_or(carrier_interval);
    affine_parameter_map(carrier_interval, file_interval)
        .map(Some)
        .ok_or_else(|| {
            CodecError::Malformed("IGES procedural surface parameter domains are invalid".into())
        })
}

fn source_pcurve(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    pcurve: &Pcurve,
) -> Result<Pcurve, CodecError> {
    let Some((u_factor, u_offset)) = index
        .pcurve_supports
        .get(pcurve.id.as_str())
        .map(|surface| procedural_pcurve_source_map(ctx, index, surface))
        .transpose()?
        .flatten()
    else {
        return Ok(pcurve.clone());
    };
    let mut pcurve = pcurve.clone();
    let PcurveGeometry::Nurbs { nurbs } = &mut pcurve.geometry else {
        if (u_factor, u_offset) == (1.0, 0.0) {
            return Ok(pcurve);
        }
        let chart =
            cadmpeg_ir::transform::Transform2::affine([[u_factor, 0.0, u_offset], [0.0, 1.0, 0.0]])
                .ok_or_else(|| {
                    CodecError::NotImplemented(format!(
                        "IGES pcurve {} has no affine source chart",
                        pcurve.id
                    ))
                })?;
        let placed = cadmpeg_ir::geometry::pcurve::PlacedPcurve::try_new(
            Box::new(pcurve.geometry.clone()),
            chart,
        )
        .map_err(|error| {
            CodecError::NotImplemented(format!("IGES pcurve {} chart: {error}", pcurve.id))
        })?;
        pcurve.geometry = PcurveGeometry::Transformed(placed);
        return Ok(pcurve);
    };
    nurbs
        .try_map_control_points(|_, point| {
            let point = point.get();
            cadmpeg_ir::scalar::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                point.u.mul_add(u_factor, u_offset),
                point.v,
            ))
            .ok_or_else(|| {
                NurbsError::Structure("control_points contains a non-finite point".into())
            })
        })
        .map_err(|error| {
            CodecError::malformed(format_args!(
                "pcurve {} parameter mapping: {error}",
                pcurve.id
            ))
        })?;
    Ok(pcurve)
}

fn nurbs_over(
    nurbs: &NurbsCurve,
    range: FiniteVector<2>,
) -> Result<Cow<'_, NurbsCurve>, CodecError> {
    let [start, end] = nurbs_domain(nurbs)?;
    let [range_start, range_end] = range.finite_components();
    if start <= range_start && range_start <= range_end && range_end <= end {
        return Ok(Cow::Borrowed(nurbs));
    }
    nurbs
        .restricted(range.get(), RANGE_ROUNDING)
        .map(Cow::Owned)
        .map_err(|error| {
            CodecError::malformed(format_args!(
                "IGES NURBS parameter range is not on its curve: {error}"
            ))
        })
}

fn reverse_nurbs(
    nurbs: &NurbsCurve,
    range: FiniteVector<2>,
) -> Result<(NurbsCurve, FiniteVector<2>), CodecError> {
    let nurbs = nurbs_over(nurbs, range)?;
    let [start, end] = nurbs_domain(&nurbs)?;
    let [range_start, range_end] = range.finite_components();
    let non_finite =
        || CodecError::malformed("IGES reversed NURBS knot or parameter is non-finite");
    let reflect = |parameter| {
        cadmpeg_ir::scalar::reflect_parameter(parameter, start, end).ok_or_else(non_finite)
    };
    let mut reversed = nurbs.into_owned();
    reversed
        .reverse_parameterization_in_range(start, end)
        .ok_or_else(non_finite)?;
    let reversed_range = FiniteVector::from([reflect(range_end)?, reflect(range_start)?]);
    Ok((reversed, reversed_range))
}

fn pcurve_entity(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    pcurve: &Pcurve,
    sense: Sense,
) -> Result<Entity, CodecError> {
    let (mut nurbs, mut range) = lifted_source_pcurve(ctx, index, pcurve)?;
    if sense == Sense::Reversed {
        (nurbs, range) = reverse_nurbs(&nurbs, range)?;
    }
    let mut entity = encode_nurbs(ctx, &nurbs, range, "PCURVE")?;
    entity.restates.push(pcurve.id.as_str().to_owned());
    Ok(entity)
}

fn lifted_source_pcurve(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    pcurve: &Pcurve,
) -> Result<(NurbsCurve, FiniteVector<2>), CodecError> {
    let pcurve = source_pcurve(ctx, index, pcurve)?;
    let range = pcurve.parameter_range().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES semantic writer requires a parameter range for pcurve {}",
            pcurve.id
        ))
    })?;
    let nurbs = spline_pcurve(&pcurve, range)?
        .lift(|point| Point3::new(point.u, point.v, 0.0))
        .map_err(|error| CodecError::malformed(format_args!("pcurve {}: {error}", pcurve.id)))?;
    Ok((nurbs, range))
}

fn spline_pcurve(
    pcurve: &Pcurve,
    range: FiniteVector<2>,
) -> Result<Cow<'_, PcurveNurbs>, CodecError> {
    if let PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry {
        return Ok(Cow::Borrowed(nurbs));
    }
    pcurve
        .geometry
        .to_nurbs(range.get(), TURN_ARCS)
        .map(Cow::Owned)
        .map_err(|error| {
            let text = format!("pcurve {}: {error}", pcurve.id);
            match error {
                SplineFormError::Kind | SplineFormError::Arcs { .. } => {
                    CodecError::NotImplemented(format!("IGES semantic writer cannot encode {text}"))
                }
                SplineFormError::EmptyRange { .. }
                | SplineFormError::Restriction(_)
                | SplineFormError::Nurbs(_)
                | SplineFormError::Placement => CodecError::malformed(text),
            }
        })
}

fn reference_marker(index: usize) -> String {
    format!("@R{index}@")
}

fn directory_sequences(entities: &[Entity]) -> Result<Vec<u32>, CodecError> {
    let mut directory_sequences = Vec::new();
    let mut expanded_index = 0_u32;
    for entity in entities {
        if entity.transform.is_some() {
            expanded_index = expanded_index
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("IGES entity sequence overflows".into()))?;
        }
        let sequence = expanded_index
            .checked_mul(2)
            .and_then(|value| value.checked_add(1))
            .ok_or_else(|| CodecError::Malformed("IGES entity sequence overflows".into()))?;
        directory_sequences.push(sequence);
        expanded_index = expanded_index
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("IGES entity sequence overflows".into()))?;
    }
    Ok(directory_sequences)
}

/// `parameter_body` with each entity reference replaced by the text that
/// `written` gives for the index it names.
fn with_references(
    parameter_body: &[u8],
    mut written: impl FnMut(usize) -> Result<String, CodecError>,
) -> Result<Vec<u8>, CodecError> {
    let mut references = Vec::new();
    let mut index = 0;
    while index < parameter_body.len() {
        if index == 0 || parameter_body[index - 1] == b',' {
            let mut end = index;
            while parameter_body.get(end).is_some_and(u8::is_ascii_digit) {
                end += 1;
            }
            if end > index && parameter_body.get(end) == Some(&b'H') {
                let count = std::str::from_utf8(&parameter_body[index..end])
                    .ok()
                    .and_then(|value| value.parse::<usize>().ok())
                    .ok_or_else(|| {
                        CodecError::Malformed("IGES Hollerith count overflows".into())
                    })?;
                let payload_end = end
                    .checked_add(1)
                    .and_then(|end| end.checked_add(count))
                    .filter(|end| *end <= parameter_body.len())
                    .ok_or_else(|| {
                        CodecError::Malformed("IGES Hollerith payload is incomplete".into())
                    })?;
                index = payload_end;
                continue;
            }
        }
        if parameter_body[index] == b'@' && parameter_body.get(index + 1) == Some(&b'R') {
            let Some(end_offset) = parameter_body[index + 2..]
                .iter()
                .position(|byte| *byte == b'@')
            else {
                return Err(CodecError::Malformed(
                    "IGES entity contains an unterminated pointer reference".into(),
                ));
            };
            let end = index + 2 + end_offset;
            let target = std::str::from_utf8(&parameter_body[index + 2..end])
                .ok()
                .and_then(|value| value.parse::<usize>().ok())
                .ok_or_else(|| {
                    CodecError::Malformed(
                        "IGES entity contains an invalid pointer reference".into(),
                    )
                })?;
            references.push(Splice {
                range: index..end + 1,
                with: written(target)?.into_bytes().into(),
            });
            index = end + 1;
        } else {
            index += 1;
        }
    }
    splice(parameter_body, &mut references)
        .map_err(|_| CodecError::Malformed("IGES pointer references overlap".into()))
}

fn resolve_entity_references(entities: &mut [Entity]) -> Result<(), CodecError> {
    let directory_sequences = directory_sequences(entities)?;
    for entity in entities {
        entity.parameter_body = with_references(&entity.parameter_body, |target| {
            directory_sequences
                .get(target)
                .map(u32::to_string)
                .ok_or_else(|| {
                    CodecError::Malformed("IGES pointer reference targets no entity".into())
                })
        })?;
    }
    Ok(())
}

fn same_range(left: [f64; 2], right: [f64; 2]) -> bool {
    same_float(left[0], right[0]) && same_float(left[1], right[1])
}

fn isoparametric_flag(pcurve_use: &PcurveUse, index: &TopologyIndex<'_>) -> i32 {
    i32::from(pcurve_use.isoparametric.unwrap_or_else(|| {
        index
            .records
            .pcurves(pcurve_use.pcurve.as_str())
            .is_some_and(|pcurve| holds_one_parameter_constant(&pcurve.geometry))
    }))
}

fn holds_one_parameter_constant(geometry: &PcurveGeometry) -> bool {
    match geometry {
        PcurveGeometry::Line(line) => {
            let direction = line.direction().as_raw();
            direction.u == 0.0 || direction.v == 0.0
        }
        PcurveGeometry::Nurbs { nurbs } => {
            let points = nurbs
                .control_points()
                .into_iter()
                .map(FinitePoint2::get)
                .collect::<Vec<_>>();
            one_parameter_constant(&points)
        }
        PcurveGeometry::Transformed(placed) => {
            let transform = *placed.transform();
            let points = match placed.basis() {
                PcurveGeometry::Line(line) => {
                    let origin = line.origin().get();
                    let direction = line.direction().as_raw();
                    vec![
                        origin,
                        Point2::new(origin.u + direction.u, origin.v + direction.v),
                    ]
                }
                PcurveGeometry::Nurbs { nurbs } => nurbs
                    .control_points()
                    .into_iter()
                    .map(FinitePoint2::get)
                    .collect(),
                _ => return false,
            };
            let placed = points
                .into_iter()
                .map(|point| transform.apply_point(point))
                .collect::<Vec<_>>();
            one_parameter_constant(&placed)
        }
        _ => false,
    }
}

fn one_parameter_constant(points: &[Point2]) -> bool {
    points.first().is_some_and(|first| {
        points.iter().all(|point| point.u == first.u)
            || points.iter().all(|point| point.v == first.v)
    })
}

fn validate_brep_pcurve_uses(
    orientation: &PcurveOrientationContext<'_, '_>,
    uses: &[PcurveUse],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    for pcurve_use in uses {
        let pcurve = required(
            |id| orientation.index.records.pcurves(id),
            "pcurve",
            &pcurve_use.pcurve,
            format_args!("B-rep {}", orientation.owner),
        )?;
        let range = pcurve.parameter_range().ok_or_else(|| {
            CodecError::NotImplemented(format!(
                "IGES B-rep {} requires a parameter range for pcurve {}",
                orientation.owner, pcurve.id
            ))
        })?;
        if pcurve_use.parameter_range.is_some_and(|use_range| {
            let [start, end] = use_range.endpoints();
            !same_range([start, end], range.get()) && !same_range([end, start], range.get())
        }) {
            return Err(CodecError::NotImplemented(format!(
                "IGES B-rep {} cannot restrict pcurve use {}",
                orientation.owner, pcurve_use.pcurve
            )));
        }
        pcurve_entity(orientation.ctx, orientation.index, pcurve, Sense::Forward)?;
    }
    let (_, assumed) = orientation.orientation_checked(uses)?;
    if assumed {
        losses.push(IgesLossCode::WriterPcurveDirectionAssumed.note(format!(
            "closed parameter-curve chain direction for {} could not be decided; traversal direction assumed",
            orientation.owner
        )));
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct UseDirection {
    traversal: Sense,
    written: Sense,
}

impl UseDirection {
    const fn traversed(traversal: Sense) -> Self {
        Self {
            traversal,
            written: traversal,
        }
    }
}

/// The part of an edge at which a closed chain that leaves its start is compared with it.
const EPS_CLOSED_CHAIN_STEP: f64 = 1.0e-6;
/// The parts of an edge at which a closed chain is compared with it. The larger parts serve an edge
/// or a chain that stands still at its start.
const CLOSED_CHAIN_STEPS: [f64; 3] = [EPS_CLOSED_CHAIN_STEP, 1.0 / 64.0, 0.25];

fn evaluated<T, P>(result: Result<T, EvaluationFailure<P>>) -> Result<Option<T>, CodecError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
        Err(_) => Ok(None),
    }
}

/// The distances within which a parameter-curve chain meets its edge.
struct Reach {
    /// The largest tolerance that applies.
    stated: f64,
    /// The part of `stated` that Global field 19 covers. A reader takes points
    /// that lie farther apart as two points.
    written: f64,
}

struct PcurveOrientationContext<'a, 'c> {
    ctx: &'c DecodeContext<'c>,
    index: &'a TopologyIndex<'a>,
    surface: &'a SurfaceGeometry,
    natural_start: Point3,
    natural_end: Point3,
    direction: UseDirection,
    /// The allowance of the face and of the edge or the vertex.
    tolerance: f64,
    owner: &'a str,
    coedge: Option<&'a Coedge>,
}

impl<'a> PcurveOrientationContext<'a, '_> {
    fn orientation(&self, uses: &[PcurveUse]) -> Result<Sense, CodecError> {
        self.orientation_checked(uses).map(|(sense, _)| sense)
    }

    fn orientation_checked(&self, uses: &[PcurveUse]) -> Result<(Sense, bool), CodecError> {
        let traversal = self.direction.traversal;
        if uses.is_empty() {
            return Ok((traversal, false));
        }
        let mapped = self.map(uses)?;
        let reach = self.reach(uses)?;
        match self.end_order(&mapped, reach.written) {
            Some(EndOrder::Along) => Ok((traversal, false)),
            Some(EndOrder::Against) => Ok((traversal.reversed(), false)),
            // A vertex has no edge to compare with. Its chain keeps the stored direction.
            Some(EndOrder::Either) if self.coedge.is_none() => Ok((traversal, false)),
            Some(EndOrder::Either) => match self.closed_chain_direction(uses)? {
                Some(sense) => Ok((sense, false)),
                None => Ok((traversal, true)),
            },
            None => Err(CodecError::malformed(format_args!(
                "IGES {} pcurve chain endpoints disagree with its directed support edge",
                self.owner
            ))),
        }
    }

    /// Whether the chain meets its edge or vertex only within a tolerance that
    /// Global field 19 does not cover.
    fn lies_apart(&self, uses: &[PcurveUse]) -> Result<bool, CodecError> {
        let reach = self.reach(uses)?;
        if reach.written >= reach.stated {
            return Ok(false);
        }
        let mapped = self.map(uses)?;
        Ok(self.end_order(&mapped, reach.written).is_none()
            && self.end_order(&mapped, reach.stated).is_some())
    }

    fn reach(&self, uses: &[PcurveUse]) -> Result<Reach, CodecError> {
        let stated = uses
            .iter()
            .filter_map(|use_| {
                self.index
                    .records
                    .pcurves(use_.pcurve.as_str())?
                    .fit_tolerance()
            })
            .map(cadmpeg_ir::geometry::legacy_cache::FitTolerance::get)
            .fold(self.tolerance, f64::max);
        let written = if stated > least_resolution(self.index.ir) {
            stated.min(minimum_resolution_for_output(self.ctx, self.index)?)
        } else {
            stated
        };
        Ok(Reach { stated, written })
    }

    fn end_order(&self, mapped: &[[Point3; 2]], reach: f64) -> Option<EndOrder> {
        let (start, end) = if self.direction.traversal == Sense::Forward {
            (self.natural_start, self.natural_end)
        } else {
            (self.natural_end, self.natural_start)
        };
        let follows = |ends| {
            chain_follows(mapped, ends, |_, left, right| {
                left.distance(right) <= reach.max(coordinate_rounding(left, right))
            })
        };
        EndOrder::of(follows([start, end]), follows([end, start]))
    }

    fn closed_chain_direction(&self, uses: &[PcurveUse]) -> Result<Option<Sense>, CodecError> {
        let Some(coedge) = self.coedge else {
            return Ok(None);
        };
        let mut moving = Vec::new();
        for pcurve_use in uses {
            let Some(pcurve) = self.index.records.pcurves(pcurve_use.pcurve.as_str()) else {
                return Ok(None);
            };
            let [from, to] = match &pcurve_use.parameter_range {
                Some(range) => range.endpoints(),
                None => match pcurve.parameter_range() {
                    Some(range) => range.finite_components().map(FiniteReal::get),
                    None => return Ok(None),
                },
            };
            if from != to {
                moving.push((pcurve, [from, to]));
            }
        }
        let (Some(&(pcurve, [from, to])), Some(parts)) = (
            moving.first(),
            cadmpeg_core::convert::f64_from_index(moving.len()),
        ) else {
            return Ok(None);
        };
        let edge = coedge_edge(self.index, coedge)?;
        let (.., geometry) = edge_carrier(self.index, edge)?;
        let span = edge_span(
            self.ctx,
            self.index,
            self.index.curve_lookup(),
            edge,
            &geometry,
        )?;
        let [edge_start, edge_end] = span.range.finite_components().map(FiniteReal::get);
        // The first pcurve covers one part of the edge. The parts are taken as equal.
        let edge_part = (edge_end - edge_start) / parts;
        let edge_point = |parameter: f64| {
            evaluated(cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(self.ctx),
                &geometry,
                parameter,
            ))
        };
        for fraction in CLOSED_CHAIN_STEPS {
            let step = edge_part * fraction;
            let (Some(forward), Some(backward)) =
                (edge_point(edge_start + step)?, edge_point(edge_end - step)?)
            else {
                continue;
            };
            let Some(uv) = evaluated(cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(self.ctx),
                &pcurve.geometry,
                from + (to - from) * fraction,
            ))?
            else {
                continue;
            };
            let Some(probe) = evaluated(model_surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(self.ctx),
                &self.index.model,
                self.surface,
                uv.u,
                uv.v,
            ))?
            else {
                continue;
            };
            if let Some(sense) = sense_from_inside(probe.get(), [forward.get(), backward.get()]) {
                return Ok(Some(sense));
            }
        }
        Ok(None)
    }

    fn map(&self, uses: &[PcurveUse]) -> Result<Vec<[Point3; 2]>, CodecError> {
        let mut mapped = Vec::new();
        for pcurve_use in uses {
            let pcurve = required(
                |id| self.index.records.pcurves(id),
                "pcurve",
                &pcurve_use.pcurve,
                self.owner,
            )?;
            let range = pcurve.parameter_range().ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "IGES {} requires a parameter range for pcurve {}",
                    self.owner, pcurve.id
                ))
            })?;
            if range[0] > range[1] {
                return Err(CodecError::malformed(format_args!(
                    "IGES {} pcurve {} has an invalid parameter range",
                    self.owner, pcurve.id
                )));
            }
            let pcurve_point = |parameter, position| match cadmpeg_ir::eval::decode::pcurve_uv(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(self.ctx),
                &pcurve.geometry,
                parameter,
            ) {
                Ok(uv) => Ok(uv.get()),
                Err(failure) => failure.non_finite()?.ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES {} pcurve {} {position} cannot be evaluated",
                        self.owner, pcurve.id
                    ))
                }),
            };
            let start_uv = pcurve_point(range[0], "start")?;
            let end_uv = pcurve_point(range[1], "end")?;
            let start = model_surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(self.ctx),
                &self.index.model,
                self.surface,
                start_uv.u,
                start_uv.v,
            );
            let end = model_surface_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(self.ctx),
                &self.index.model,
                self.surface,
                end_uv.u,
                end_uv.v,
            );
            for (point, position) in [(&start, "start"), (&end, "end")] {
                if matches!(point, Err(EvaluationFailure::NoValue)) {
                    return Err(CodecError::malformed(format_args!(
                        "IGES {} pcurve {} {position} is outside its support",
                        self.owner, pcurve.id
                    )));
                }
            }
            let finite = |point: Result<FinitePoint3, EvaluationFailure<Point3>>,
                          position: &str| {
                point.map_err(|failure| match failure {
                    EvaluationFailure::ResourceLimit(limit) => limit.into(),
                    EvaluationFailure::NoValue
                    | EvaluationFailure::NonFinite(_)
                    | EvaluationFailure::WorkExhausted => CodecError::malformed(format_args!(
                        "IGES point {} pcurve {} {position} has non-finite coordinates",
                        self.owner, pcurve.id
                    )),
                })
            };
            let (start, end) = (finite(start, "start")?.get(), finite(end, "end")?.get());
            mapped.push(if use_runs_backward(pcurve_use) {
                [end, start]
            } else {
                [start, end]
            });
        }
        Ok(mapped)
    }

    fn written_uses(&self, uses: &'a [PcurveUse]) -> Result<Vec<WrittenPcurveUse<'a>>, CodecError> {
        let chain = self.orientation(uses)?;
        self.written_uses_for_chain(chain, uses)
    }

    fn written_uses_for_chain(
        &self,
        chain: Sense,
        uses: &'a [PcurveUse],
    ) -> Result<Vec<WrittenPcurveUse<'a>>, CodecError> {
        let ordered_uses = if chain == self.direction.written {
            uses.iter().collect::<Vec<_>>()
        } else {
            uses.iter().rev().collect::<Vec<_>>()
        };
        ordered_uses
            .into_iter()
            .map(|pcurve_use| {
                let pcurve = required(
                    |id| self.index.records.pcurves(id),
                    "pcurve",
                    &pcurve_use.pcurve,
                    self.owner,
                )?;
                let entity = if takes_reversed_copy(chain, self.direction.written, pcurve_use) {
                    CarrierEntity::ReversedCopy
                } else {
                    CarrierEntity::Stored
                };
                Ok(WrittenPcurveUse {
                    pcurve_use,
                    pcurve,
                    entity,
                })
            })
            .collect()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CarrierEntity {
    Stored,
    ReversedCopy,
}

struct WrittenPcurveUse<'ir> {
    pcurve_use: &'ir PcurveUse,
    pcurve: &'ir Pcurve,
    entity: CarrierEntity,
}

fn stored_pcurve_ids<'ir>(
    uses: impl IntoIterator<Item = &'ir WrittenPcurveUse<'ir>>,
) -> impl Iterator<Item = &'ir str> {
    uses.into_iter()
        .filter(|written| written.entity == CarrierEntity::Stored)
        .map(|written| written.pcurve.id.as_str())
}

fn pcurve_use_entities<'ir>(
    ctx: &DecodeContext<'_>,
    records: &TopologyIndex<'_>,
    uses: &[WrittenPcurveUse<'ir>],
    pcurve_indices: &BTreeMap<String, usize>,
    entities: &mut Vec<Entity>,
) -> Result<Vec<(&'ir PcurveUse, usize)>, CodecError> {
    uses.iter()
        .map(|written| {
            let index = match written.entity {
                CarrierEntity::Stored => *pcurve_indices
                    .get(written.pcurve.id.as_str())
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "IGES pcurve {} has no stored entity",
                            written.pcurve.id
                        ))
                    })?,
                CarrierEntity::ReversedCopy => {
                    let index = entities.len();
                    entities.push(pcurve_entity(
                        ctx,
                        records,
                        written.pcurve,
                        Sense::Reversed,
                    )?);
                    index
                }
            };
            Ok((written.pcurve_use, index))
        })
        .collect()
}

fn reversed_pcurve_copies(chain: Sense, written: Sense, uses: &[PcurveUse]) -> usize {
    uses.iter()
        .filter(|pcurve_use| takes_reversed_copy(chain, written, pcurve_use))
        .count()
}

fn takes_reversed_copy(chain: Sense, written: Sense, pcurve_use: &PcurveUse) -> bool {
    (chain != written) ^ use_runs_backward(pcurve_use)
}

fn use_runs_backward(pcurve_use: &PcurveUse) -> bool {
    pcurve_use.parameter_range.is_some_and(|range| {
        let [start, end] = range.endpoints();
        end < start
    })
}

/// Whether the chain runs from `expected_start` to `expected_end` without a gap
/// wider than `reach` or the rounding of the coordinates. The gap is a
/// distance, as Global field 19 is.
/// The rounding of coordinates of the size of `left` and `right`.
fn coordinate_rounding(left: Point3, right: Point3) -> f64 {
    point_coordinate_scale(left).max(point_coordinate_scale(right))
        * WRITER_ENDPOINT_RELATIVE_TOLERANCE
}

/// Whether two points are one point of the written file: each coordinate
/// agrees within `tolerance`, or within the rounding of coordinates of their
/// size.
fn same_point(left: Point3, right: Point3, tolerance: f64) -> bool {
    let bound = coordinate_rounding(left, right).max(tolerance);
    let agree = |left: f64, right: f64| (left - right).abs() <= bound;
    agree(left.x, right.x) && agree(left.y, right.y) && agree(left.z, right.z)
}

/// The least Global field 19 of a file that states `ir`.
fn least_resolution(ir: &CadIr) -> f64 {
    cadmpeg_ir::units::binding_allowance(ir.tolerances.linear, &[])
}

/// The distance that the ends of all edges need. A face tolerance and a fit
/// tolerance are not part of it: a reader takes points within Global field 19
/// as one point in the whole file, and those tolerances speak of one face.
fn generated_minimum_resolution(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
) -> Result<f64, CodecError> {
    let ir = index.ir;
    let topology_tolerance = ir
        .geometry
        .edges
        .iter()
        .filter_map(|edge| edge.tolerance)
        .chain(
            ir.geometry
                .vertices
                .iter()
                .filter_map(|vertex| vertex.tolerance),
        )
        .map(cadmpeg_ir::scalar::PositiveLength::get)
        .fold(cadmpeg_ir::units::COINCIDENCE_TOLERANCE, f64::max);
    let endpoint_scale = generated_endpoint_coordinate_scale(ctx, index)?;
    Ok(topology_tolerance.max(endpoint_scale * WRITER_ENDPOINT_RELATIVE_TOLERANCE))
}

fn minimum_resolution_for_output(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
) -> Result<f64, CodecError> {
    if let Some(resolution) = index.resolution.get() {
        return Ok(*resolution);
    }
    let resolution = generated_minimum_resolution(ctx, index)?.max(least_resolution(index.ir));
    Ok(*index.resolution.get_or_init(|| resolution))
}

/// The charge for a written field 19 that does not state the source
/// resolution. Where the source states no positive resolution and the
/// document keeps the decoder's default tolerance, the charge names what the
/// source states.
fn minimum_resolution_loss(ir: &CadIr, emitted: f64) -> Option<LossNote> {
    ir.source.as_ref()?;
    let declared = ir.tolerances.linear.get();
    if emitted <= declared {
        return None;
    }
    Some(IgesLossCode::WriterMinimumResolutionAdjusted.note(format!(
        "IGES Global minimum resolution changed from {declared:.17e} mm to {emitted:.17e} mm to cover the emitted geometry"
    )))
}

fn generated_endpoint_coordinate_scale(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
) -> Result<f64, CodecError> {
    let mut scale = 1.0_f64;
    for edge in &index.ir.geometry.edges {
        for vertex_id in edge.vertices() {
            if let Some(point) = vertex_position(index, vertex_id) {
                scale = scale.max(point_coordinate_scale(point.get()));
            }
        }
        let Some(curve_id) = edge.curve() else {
            continue;
        };
        let Some(range) = edge.param_range() else {
            continue;
        };
        let Some(curve) = index.records.curves(curve_id.as_str()) else {
            continue;
        };
        for parameter in range {
            if let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                &curve.geometry,
                parameter,
            ))? {
                scale = scale.max(point_coordinate_scale(point.get()));
            }
        }
    }
    Ok(scale)
}

fn point_coordinate_scale(point: Point3) -> f64 {
    [point.x, point.y, point.z]
        .into_iter()
        .map(f64::abs)
        .fold(1.0, f64::max)
}

fn entity_counts(entities: &[Entity]) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    for entity in entities {
        let name = match entity.type_code {
            100 => "100_circular_arc",
            104 => "104_conic_arc",
            108 => "108_plane",
            190 => "190_pointer_plane",
            192 => "192_cylinder",
            194 => "194_cone",
            196 => "196_sphere",
            198 => "198_torus",
            110 => "110_line",
            116 => "116_point",
            123 => "123_direction",
            126 => "126_nurbs_curve",
            128 => "128_nurbs_surface",
            124 => "124_transformation",
            106 => "106_copious_data",
            102 => "102_composite_curve",
            141 => "141_boundary",
            142 => "142_curve_on_parametric_surface",
            143 => "143_bounded_surface",
            144 => "144_trimmed_surface",
            186 => "186_manifold_solid_brep",
            314 => "314_color_definition",
            406 => "406_name_property",
            502 => "502_vertex_list",
            504 => "504_edge_list",
            508 => "508_loop",
            510 => "510_face",
            514 => "514_shell",
            _ => "unknown_entity",
        };
        *counts.entry(name.into()).or_insert(0) += 1;
    }
    counts
}

fn reject_unsupported_model(index: &TopologyIndex<'_>) -> Result<(), Unwritten> {
    for vertex in &index.ir.geometry.vertices {
        required(
            |id| index.records.points(id),
            "point",
            &vertex.point,
            format_args!("vertex {}", vertex.id),
        )
        .map_err(naming(vertex.id.as_str()))?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
struct Placement {
    rows: [[FiniteReal; 4]; 3],
    /// Whether the rotation part has determinant -1, which Type 124 states as
    /// Form 1.
    reflected: bool,
}

#[derive(Debug)]
struct CurveSpan {
    range: FiniteVector<2>,
    start: Point3,
    end: Point3,
}

fn construction_carrier_interval(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    lookup: &CurveLookup<'_>,
    (directrix, geometry): (&CurveId, &CurveGeometry),
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    fallback: [f64; 2],
) -> Result<[f64; 2], CodecError> {
    match procedural
        .record_bounds()
        .map(cadmpeg_ir::geometry::RecordBounds::get)
    {
        None | Some([None, None, _, _]) => {
            if let Some(range) = lookup
                .curve(directrix)
                .and_then(|curve| curve.parameter_range)
            {
                return Ok(range.endpoints());
            }
            if matches!(
                geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
            ) && !lookup.edges(directrix).is_empty()
            {
                curve_reference_span(ctx, ir, lookup, directrix, geometry)
                    .map(|span| span.range.get())
            } else {
                Ok(fallback)
            }
        }
        Some([Some(start), Some(end), _, _]) if start < end => Ok([start, end]),
        Some(_) => Err(CodecError::Malformed(
            "IGES procedural surface directrix bounds are invalid".into(),
        )),
    }
}

fn report_unowned_support(losses: &mut Vec<LossNote>, id: &str) {
    let code = IgesLossCode::WriterSupportGeometryNotRepresented;
    let message =
        format!("1 support geometry record ({id}) has no exported owner and was withheld");
    losses.push(code.note(message));
}

fn append_free_point_entity(
    entities: &mut Vec<Entity>,
    point: &cadmpeg_ir::topology::Point,
    ownership: &ownership::SourceOwnership<'_>,
    losses: &mut Vec<LossNote>,
) -> bool {
    let status = ownership.status(point.source_object.as_ref());
    if status.is_physically_dependent() || !ownership.stands_alone(CarrierRef::Point(&point.id)) {
        report_unowned_support(losses, point.id.as_str());
        return false;
    }
    let mut entity = point_entity_with_status(point.position(), status);
    entity.restates.push(point.id.as_str().to_owned());
    entities.push(entity);
    true
}

fn point_entity_with_status(position: FinitePoint3, status: EntityStatus) -> Entity {
    let [x, y, z] = position.coordinates();
    Entity {
        type_code: 116,
        form: 0,
        label: "POINT",
        status,
        parameter_body: format!("{},{},{};", number(x), number(y), number(z)).into_bytes(),
        extent: vec![[x.get(), y.get(), z.get()]],
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    }
}

fn direction_entity(direction: Vector3) -> Result<Entity, CodecError> {
    let [x, y, z] = [
        finite(direction.x, "direction x component")?,
        finite(direction.y, "direction y component")?,
        finite(direction.z, "direction z component")?,
    ];
    Ok(Entity {
        type_code: 123,
        form: 0,
        label: "DIRECTN",
        status: EntityStatus::PhysicallyDependent,
        parameter_body: format!("{},{},{};", number(x), number(y), number(z)).into_bytes(),
        extent: NO_COORDINATES,
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    })
}

fn pointer_surface_support(
    base_index: usize,
    location: FinitePoint3,
    frame: &OrthonormalFrame3,
) -> Result<(Vec<Entity>, usize, usize, usize), CodecError> {
    let (axis, reference) = orthonormal_pair(frame);
    let location_index = base_index;
    let axis_index = base_index
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("IGES entity index overflows".into()))?;
    let reference_index = base_index
        .checked_add(2)
        .ok_or_else(|| CodecError::Malformed("IGES entity index overflows".into()))?;
    Ok((
        vec![
            point_entity_with_status(location, EntityStatus::PhysicallyDependent),
            direction_entity(axis)?,
            direction_entity(reference)?,
        ],
        location_index,
        axis_index,
        reference_index,
    ))
}

#[derive(Clone, Copy)]
enum AnalyticSurfaceFamily {
    Plane,
    Cylinder,
    Cone,
    Sphere,
    Torus,
}

impl AnalyticSurfaceFamily {
    const fn type_code(self) -> u32 {
        match self {
            Self::Plane => 190,
            Self::Cylinder => 192,
            Self::Cone => 194,
            Self::Sphere => 196,
            Self::Torus => 198,
        }
    }
}

fn analytic_surface_family(geometry: &SolvedSurfaceGeometry) -> Option<AnalyticSurfaceFamily> {
    match geometry {
        SolvedSurfaceGeometry::Plane(_) => Some(AnalyticSurfaceFamily::Plane),
        SolvedSurfaceGeometry::Cylinder(_) => Some(AnalyticSurfaceFamily::Cylinder),
        SolvedSurfaceGeometry::Cone(_) => Some(AnalyticSurfaceFamily::Cone),
        SolvedSurfaceGeometry::Sphere(_) => Some(AnalyticSurfaceFamily::Sphere),
        SolvedSurfaceGeometry::Torus(_) => Some(AnalyticSurfaceFamily::Torus),
        SolvedSurfaceGeometry::Nurbs(_) => None,
        _ => None,
    }
}

fn append_surface_entities(
    ctx: &DecodeContext<'_>,
    entities: &mut Vec<Entity>,
    ir: &CadIr,
    lookup: &CurveLookup<'_>,
    surface: &Surface,
    (version, ownership): (crate::IgesVersion, &ownership::SourceOwnership<'_>),
    losses: &mut Vec<LossNote>,
) -> Result<Option<usize>, CodecError> {
    let Some(status) = ownership.surface_status(surface) else {
        report_unowned_support(losses, surface.id.as_str());
        return Ok(None);
    };
    let base_index = entities.len();
    let mut additions = surface_entities_for_ir(ctx, ir, lookup, surface, base_index, version)?;
    restate(&mut additions, surface.id.as_str());
    if let Some(entity) = additions.last_mut() {
        entity.status = status;
        entity
            .restates
            .extend(native_construction_curves(lookup, surface)?);
    }
    let surface_offset = additions
        .len()
        .checked_sub(1)
        .ok_or_else(|| CodecError::Malformed("IGES surface encoder produced no entity".into()))?;
    let surface_index = base_index
        .checked_add(surface_offset)
        .ok_or_else(|| CodecError::Malformed("IGES entity index overflows".into()))?;
    entities.extend(additions);
    Ok(Some(surface_index))
}

fn surface_entities_for_ir(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    lookup: &CurveLookup<'_>,
    surface: &Surface,
    base_index: usize,
    version: crate::IgesVersion,
) -> Result<Vec<Entity>, CodecError> {
    let geometry = &surface.geometry;
    if let Some(solved) = geometry.solved() {
        if let SolvedSurfaceGeometry::Nurbs(nurbs) = solved {
            let construction = geometry
                .procedural_construction()
                .and_then(|id| lookup.records.procedural_surfaces(id.as_str()));
            let ranges = construction.and_then(|row| match row.definition() {
                ProceduralSurfaceDefinition::Exact(payload) => payload.parameter_ranges(),
                _ => None,
            });
            return Ok(vec![encode_nurbs_surface(ctx, nurbs, ranges)?]);
        }
        return surface_entities(ctx, solved, base_index, version);
    }
    match geometry {
        SurfaceGeometry::Procedural { construction, .. } => {
            let procedural = lookup
                .records
                .procedural_surfaces(construction.as_str())
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES procedural surface construction {construction} is missing"
                    ))
                })?;
            match procedural.definition() {
                ProceduralSurfaceDefinition::Revolution(_) => {
                    revolution_surface_entities(ctx, ir, lookup, construction, base_index, version)
                }
                ProceduralSurfaceDefinition::Extrusion(_) => {
                    extrusion_surface_entities(ctx, ir, lookup, construction, base_index, version)
                }
                _ => Err(CodecError::NotImplemented(
                    "IGES semantic writer only encodes procedural Revolution and Extrusion surfaces as native entities".into(),
                )),
            }
        }
        SurfaceGeometry::Solved(geometry) => surface_entities(ctx, geometry, base_index, version),
    }
}

struct SweptDirectrix<'a, 'ir> {
    lookup: &'a CurveLookup<'ir>,
    id: &'a CurveId,
    geometry: &'a CurveGeometry,
    carrier_interval: [f64; 2],
    parameter_interval: IncreasingParameterInterval,
    entity_label: &'a str,
    curve_role: &'a str,
    version: crate::IgesVersion,
    base_index: usize,
}

fn swept_profile_ends(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    profile: &SweptDirectrix<'_, '_>,
) -> Result<
    (
        cadmpeg_ir::scalar::FinitePoint3,
        cadmpeg_ir::scalar::FinitePoint3,
    ),
    CodecError,
> {
    let start_label = format!("{} {} start", profile.entity_label, profile.curve_role);
    let end_label = format!("{} {} terminate", profile.entity_label, profile.curve_role);
    if matches!(
        profile.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
    ) {
        let span = curve_reference_span(ctx, ir, profile.lookup, profile.id, profile.geometry)?;
        if !same_range(span.range.get(), profile.parameter_interval.endpoints()) {
            return Err(CodecError::NotImplemented(format!(
                "IGES {} composite {} range is not its canonical Type 102 range",
                profile.entity_label, profile.curve_role
            )));
        }
        return Ok((
            admitted_point(span.start, &start_label)?,
            admitted_point(span.end, &end_label)?,
        ));
    }
    let evaluation_interval = if matches!(
        profile.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    ) {
        profile.carrier_interval
    } else {
        profile.parameter_interval.endpoints()
    };
    let end_point = |parameter, label: &str| match cadmpeg_ir::eval::decode::curve_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
        profile.geometry,
        parameter,
    ) {
        Ok(point) => Ok(point),
        Err(EvaluationFailure::NonFinite(_)) => Err(non_finite_point(label)),
        Err(EvaluationFailure::NoValue | EvaluationFailure::WorkExhausted) => Err(
            CodecError::malformed(format_args!("IGES {label} cannot be evaluated")),
        ),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
    };
    Ok((
        end_point(evaluation_interval[0], &start_label)?,
        end_point(evaluation_interval[1], &end_label)?,
    ))
}

fn append_directrix_entity(
    ctx: &DecodeContext<'_>,
    entities: &mut Vec<Entity>,
    ir: &CadIr,
    profile: &SweptDirectrix<'_, '_>,
    span: &CurveSpan,
) -> Result<usize, CodecError> {
    let local_index = append_curve_entity(
        ctx,
        entities,
        ir,
        CurveEntityRequest {
            lookup: profile.lookup,
            version: profile.version,
            curve_id: profile.id,
            geometry: profile.geometry,
            span: Some(span),
            sense: Sense::Forward,
            status: EntityStatus::PhysicallyDependent,
            reference_offset: profile.base_index,
        },
    )?;
    if matches!(
        profile.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
    ) && entities[local_index].type_code != 102
    {
        return Err(CodecError::NotImplemented(format!(
            "IGES {} Type 102 requires at least two constituent entities, so the {} \
             composite {} {} of one constituent has no entity with its \
             parameter range",
            profile.version.name(),
            profile.entity_label,
            profile.curve_role,
            profile.id
        )));
    }
    profile
        .base_index
        .checked_add(local_index)
        .ok_or_else(|| CodecError::Malformed("IGES entity index overflows".into()))
}

fn extrusion_surface_entities(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    lookup: &CurveLookup<'_>,
    construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
    base_index: usize,
    version: crate::IgesVersion,
) -> Result<Vec<Entity>, CodecError> {
    let procedural = lookup
        .records
        .procedural_surfaces(construction.as_str())
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES procedural surface construction {construction} is missing"
            ))
        })?;
    let ProceduralSurfaceDefinition::Extrusion(definition_payload) = procedural.definition() else {
        return Err(CodecError::NotImplemented(
            "IGES semantic writer only encodes Extrusion surfaces as Type 122".into(),
        ));
    };
    let directrix = definition_payload.directrix();
    let parameter_interval = definition_payload.parameter_interval();
    let direction = definition_payload.direction();
    let native_position = definition_payload.native_position();
    let revision_form = definition_payload.revision_form();
    if revision_form.is_some() {
        return Err(CodecError::NotImplemented(
            "IGES Type 122 output does not encode revision-gated extrusion fields".into(),
        ));
    }
    let parameter_interval = parameter_interval.ok_or_else(|| {
        CodecError::NotImplemented(
            "IGES Type 122 output requires a bounded directrix parameter interval".into(),
        )
    })?;
    let [start_parameter, terminate_parameter] = parameter_interval.endpoints();
    if direction.norm() <= 0.0 {
        return Err(CodecError::Malformed(
            "IGES Type 122 sweep direction must be finite and non-zero".into(),
        ));
    }
    let source_curve = lookup.records.curves(directrix.as_str()).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "IGES Type 122 directrix {directrix} is missing"
        ))
    })?;
    let geometry = flatten_curve(solved_curve(source_curve)?)?;
    let carrier_interval = construction_carrier_interval(
        ctx,
        ir,
        lookup,
        (directrix, &geometry),
        procedural,
        [start_parameter, terminate_parameter],
    )?;
    let profile = SweptDirectrix {
        lookup,
        id: directrix,
        geometry: &geometry,
        carrier_interval,
        parameter_interval,
        entity_label: "Type 122",
        curve_role: "directrix",
        version,
        base_index,
    };
    let (start, end) = swept_profile_ends(ctx, ir, &profile)?;
    let inferred_target = admitted_point(
        start.translated(direction.get(), 1.0),
        "Type 122 inferred terminate point",
    )?;
    let target = native_position.unwrap_or(inferred_target);
    if !same_point(target.get(), inferred_target.get(), 0.0) {
        return Err(CodecError::Malformed(
            "IGES Type 122 native terminate point disagrees with its sweep direction".into(),
        ));
    }

    let directrix_span = CurveSpan {
        range: parameter_interval.into(),
        start: start.get(),
        end: end.get(),
    };
    let mut entities = Vec::new();
    let directrix_index =
        append_directrix_entity(ctx, &mut entities, ir, &profile, &directrix_span)?;
    let [target_x, target_y, target_z] = target.coordinates();
    entities.push(Entity {
        type_code: 122,
        form: 0,
        label: "TABULATE",
        status: EntityStatus::Independent,
        parameter_body: format!(
            "{},{},{},{};",
            reference_marker(directrix_index),
            number(target_x),
            number(target_y),
            number(target_z)
        )
        .into_bytes(),
        extent: vec![[target_x.get(), target_y.get(), target_z.get()]],
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    });
    Ok(entities)
}

/// Class of the revolution angular interval that IGES Type 120 output carries.
///
/// A sweep within [`ANGULAR_TOLERANCE`] of a full turn is a full turn, and the
/// writer states it as `TAU`. Every other sweep is written as declared. A sweep
/// outside `(0, TAU + ANGULAR_TOLERANCE]` is not a Type 120 revolution.
enum RevolutionSweep {
    Partial(f64),
    Full,
}

impl RevolutionSweep {
    /// Classifies one `angular_interval`, or refuses it. The admitted interval
    /// is finite and strictly increasing, so its sweep is positive; the sweep
    /// overflows only when the endpoints lie far apart.
    fn classify(angular_interval: IncreasingParameterInterval) -> Result<Self, CodecError> {
        let [start_angle, terminate_angle] = angular_interval.endpoints();
        let sweep = terminate_angle - start_angle;
        if !sweep.is_finite() {
            return Err(CodecError::InvalidInput(format!(
                "IGES Type 120 angular_interval [{start_angle}, {terminate_angle}] sweep overflows"
            )));
        }
        if sweep > TAU + ANGULAR_TOLERANCE {
            return Err(CodecError::InvalidInput(format!(
                "IGES Type 120 angular_interval sweep {sweep} is outside (0, {TAU} + {ANGULAR_TOLERANCE}]"
            )));
        }
        if sweep < TAU {
            Ok(Self::Partial(sweep))
        } else {
            Ok(Self::Full)
        }
    }

    fn terminate_angle(&self, start_angle: f64) -> f64 {
        match self {
            Self::Partial(sweep) => start_angle + sweep,
            Self::Full => start_angle + TAU,
        }
    }
}

fn revolution_surface_entities(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    lookup: &CurveLookup<'_>,
    construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
    base_index: usize,
    version: crate::IgesVersion,
) -> Result<Vec<Entity>, CodecError> {
    let procedural = lookup
        .records
        .procedural_surfaces(construction.as_str())
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES procedural surface construction {construction} is missing"
            ))
        })?;
    let ProceduralSurfaceDefinition::Revolution(definition_payload) = procedural.definition()
    else {
        return Err(CodecError::NotImplemented(
            "IGES semantic writer only encodes procedural Revolution surfaces as Type 120".into(),
        ));
    };
    let directrix = definition_payload.directrix();
    let axis_origin = definition_payload.axis_origin();
    let axis_direction = definition_payload.axis_direction();
    let angular_interval = definition_payload.angular_interval();
    let angular_parameter_interval = definition_payload.angular_parameter_interval();
    let parameter_interval = definition_payload.parameter_interval();
    let transposed = definition_payload.transposed();
    let revision_form = definition_payload.revision_form();
    if angular_parameter_interval.is_some() || *transposed || revision_form.is_some() {
        return Err(CodecError::NotImplemented(
            "IGES Type 120 output requires the default revolution parameterization".into(),
        ));
    }
    let start_angle = angular_interval.lower();
    let terminate_angle = RevolutionSweep::classify(angular_interval)?.terminate_angle(start_angle);
    let parameter_interval = parameter_interval.ok_or_else(|| {
        CodecError::NotImplemented(
            "IGES Type 120 output requires a bounded generatrix parameter interval".into(),
        )
    })?;
    let [start_parameter, terminate_parameter] = parameter_interval.endpoints();
    let source_curve = lookup.records.curves(directrix.as_str()).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "IGES Type 120 generatrix {directrix} is missing"
        ))
    })?;
    let geometry = flatten_curve(solved_curve(source_curve)?)?;
    let carrier_interval = construction_carrier_interval(
        ctx,
        ir,
        lookup,
        (directrix, &geometry),
        procedural,
        [start_parameter, terminate_parameter],
    )?;
    let profile = SweptDirectrix {
        lookup,
        id: directrix,
        geometry: &geometry,
        carrier_interval,
        parameter_interval,
        entity_label: "Type 120",
        curve_role: "generatrix",
        version,
        base_index,
    };
    let (start, end) = swept_profile_ends(ctx, ir, &profile)?;
    let axis_direction = axis_direction.to_unit_length();
    let (axis_geometry, axis_span) = match (!matches!(
        source_curve.geometry.solved(),
        Some(SolvedCurveGeometry::Transformed(_))
    ))
    .then(|| {
        revolution_axis_curve(
            &lookup.construction.lines,
            axis_origin.get(),
            *axis_direction.as_raw(),
            None,
        )
    })
    .flatten()
    {
        Some(axis) => {
            let geometry = flatten_curve(solved_curve(axis)?)?;
            let span = curve_reference_span(ctx, ir, lookup, &axis.id, &geometry)?;
            (geometry, span)
        }
        None => (
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::new(axis_origin, axis_direction),
            )),
            CurveSpan {
                range: FiniteVector::from([FiniteReal::ZERO, FiniteReal::ONE]),
                start: *axis_origin,
                end: axis_origin.translated(*axis_direction.as_raw(), 1.0),
            },
        ),
    };
    let generatrix_span = CurveSpan {
        range: FiniteVector::from(cadmpeg_ir::scalar::ParameterInterval::from(
            parameter_interval,
        )),
        start: start.get(),
        end: end.get(),
    };
    let mut entities = vec![curve_entity(
        ctx,
        axis_geometry.solved().ok_or_else(|| {
            CodecError::NotImplemented("IGES carrier has no solved geometry".into())
        })?,
        Some(&axis_span),
        version,
    )?];
    let directrix_index =
        append_directrix_entity(ctx, &mut entities, ir, &profile, &generatrix_span)?;
    entities.push(Entity {
        type_code: 120,
        form: 0,
        label: "REVOLVE",
        status: EntityStatus::Independent,
        parameter_body: format!(
            "{},{},{},{};",
            reference_marker(base_index),
            reference_marker(directrix_index),
            number(finite(start_angle, "Type 120 start angle")?),
            number(finite(terminate_angle, "Type 120 terminate angle")?)
        )
        .into_bytes(),
        extent: NO_COORDINATES,
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    });
    Ok(entities)
}

fn surface_entities(
    ctx: &DecodeContext<'_>,
    geometry: &SolvedSurfaceGeometry,
    base_index: usize,
    version: crate::IgesVersion,
) -> Result<Vec<Entity>, CodecError> {
    let analytic_type_code =
        analytic_surface_family(geometry).map(AnalyticSurfaceFamily::type_code);
    match geometry {
        SolvedSurfaceGeometry::Plane(plane_surface) => {
            let origin = plane_surface.origin().get();
            if matches!(version, crate::IgesVersion::V4_0 | crate::IgesVersion::V5_0) {
                let (normal, u_axis) = orthonormal_pair(plane_surface.frame());
                let v_axis = normal.cross(u_axis);
                return Ok(vec![Entity {
                    // Type 108 Form 0 is the unbounded plane carrier in the
                    // V4.0 and V5.0 profiles.  Keep the neutral plane frame
                    // in its exact local Z=0 form and apply the frame through
                    // the standard rigid Directory transformation.
                    type_code: 108,
                    form: 0,
                    label: "PLANE",
                    status: EntityStatus::Independent,
                    parameter_body: b"0,0,1,0,0,0,0,0,0;".to_vec(),
                    extent: vec![[0.0; 3]],
                    transform: Some(placement(origin, u_axis, v_axis)?),
                    restates: Vec::new(),
                    spline_claims: None,
                }]);
            }
            let (mut entities, location, axis, reference) =
                pointer_surface_support(base_index, plane_surface.origin(), plane_surface.frame())?;
            entities.push(Entity {
                type_code: analytic_type_code.ok_or_else(|| {
                    CodecError::Malformed("IGES plane has no analytic surface family".into())
                })?,
                form: 1,
                label: "PLANE",
                status: EntityStatus::PhysicallyDependent,
                parameter_body: format!(
                    "{},{},{};",
                    reference_marker(location),
                    reference_marker(axis),
                    reference_marker(reference)
                )
                .into_bytes(),
                extent: NO_COORDINATES,
                transform: None,
                restates: Vec::new(),
                spline_claims: None,
            });
            Ok(entities)
        }
        SolvedSurfaceGeometry::Nurbs(nurbs) => Ok(vec![encode_nurbs_surface(ctx, nurbs, None)?]),
        SolvedSurfaceGeometry::Cylinder(cylinder_surface) => {
            let radius = cylinder_surface.radius().magnitude();
            let (mut entities, location, axis, reference) = pointer_surface_support(
                base_index,
                cylinder_surface.origin(),
                cylinder_surface.frame(),
            )?;
            let surface = Entity {
                type_code: analytic_type_code.ok_or_else(|| {
                    CodecError::Malformed("IGES cylinder has no analytic surface family".into())
                })?,
                form: 1,
                label: "CYLINDER",
                status: EntityStatus::Independent,
                parameter_body: format!(
                    "{},{},{},{};",
                    reference_marker(location),
                    reference_marker(axis),
                    number(radius),
                    reference_marker(reference)
                )
                .into_bytes(),
                extent: NO_COORDINATES,
                transform: None,
                restates: Vec::new(),
                spline_claims: None,
            };
            entities.push(surface);
            Ok(entities)
        }
        SolvedSurfaceGeometry::Cone(cone_surface) => {
            let radius = cone_surface.radius().get();
            let ratio = cone_surface.ratio().get();
            let half_angle = cone_surface.half_angle().get();
            if !same_float(ratio, 1.0) {
                return Err(CodecError::NotImplemented(
                    "IGES analytic cone writer only encodes circular cones".into(),
                ));
            }
            if half_angle <= 0.0 || half_angle >= std::f64::consts::FRAC_PI_2 {
                return Err(CodecError::NotImplemented(
                    "IGES cone semi-angle must be in (0, 90) degrees".into(),
                ));
            }
            let (mut entities, location, axis, reference) =
                pointer_surface_support(base_index, cone_surface.origin(), cone_surface.frame())?;
            let surface = Entity {
                type_code: analytic_type_code.ok_or_else(|| {
                    CodecError::Malformed("IGES cone has no analytic surface family".into())
                })?,
                form: 1,
                label: "CONE",
                status: EntityStatus::Independent,
                parameter_body: format!(
                    "{},{},{},{},{};",
                    reference_marker(location),
                    reference_marker(axis),
                    number(finite(radius, "cone radius")?),
                    number(finite(
                        half_angle.to_degrees(),
                        "cone semi-angle in degrees"
                    )?),
                    reference_marker(reference)
                )
                .into_bytes(),
                extent: NO_COORDINATES,
                transform: None,
                restates: Vec::new(),
                spline_claims: None,
            };
            entities.push(surface);
            Ok(entities)
        }
        SolvedSurfaceGeometry::Sphere(sphere_surface) => {
            let radius = sphere_surface.radius().get();
            if radius <= 0.0 {
                return Err(CodecError::NotImplemented(
                    "IGES sphere radius must be positive".into(),
                ));
            }
            let (mut entities, location, axis, reference) = pointer_surface_support(
                base_index,
                sphere_surface.center(),
                sphere_surface.frame(),
            )?;
            let surface = Entity {
                type_code: analytic_type_code.ok_or_else(|| {
                    CodecError::Malformed("IGES sphere has no analytic surface family".into())
                })?,
                form: 1,
                label: "SPHERE",
                status: EntityStatus::Independent,
                parameter_body: format!(
                    "{},{},{},{};",
                    reference_marker(location),
                    number(finite(radius, "sphere radius")?),
                    reference_marker(axis),
                    reference_marker(reference)
                )
                .into_bytes(),
                extent: NO_COORDINATES,
                transform: None,
                restates: Vec::new(),
                spline_claims: None,
            };
            entities.push(surface);
            Ok(entities)
        }
        SolvedSurfaceGeometry::Torus(torus_surface) => {
            let major_radius = torus_surface.major_radius().get();
            let minor_radius = torus_surface.minor_radius().get();
            if minor_radius <= 0.0 || minor_radius >= major_radius {
                return Err(CodecError::NotImplemented(
                    "IGES torus radii must satisfy 0 < minor < major".into(),
                ));
            }
            if torus_surface.parameter_frame_reversed() {
                return Err(CodecError::NotImplemented(
                    "IGES Type 198 states no reversed torus parameter frame".into(),
                ));
            }
            let (mut entities, location, axis, reference) =
                pointer_surface_support(base_index, torus_surface.center(), torus_surface.frame())?;
            let surface = Entity {
                type_code: analytic_type_code.ok_or_else(|| {
                    CodecError::Malformed("IGES torus has no analytic surface family".into())
                })?,
                form: 1,
                label: "TORUS",
                status: EntityStatus::Independent,
                parameter_body: format!(
                    "{},{},{},{},{};",
                    reference_marker(location),
                    reference_marker(axis),
                    number(finite(major_radius, "torus major radius")?),
                    number(finite(minor_radius, "torus minor radius")?),
                    reference_marker(reference)
                )
                .into_bytes(),
                extent: NO_COORDINATES,
                transform: None,
                restates: Vec::new(),
                spline_claims: None,
            };
            entities.push(surface);
            Ok(entities)
        }
        SolvedSurfaceGeometry::Transformed(placed) => {
            let reason = placement::restated_placed_surface(placed.basis(), *placed.transform())
                .err()
                .unwrap_or("is not restated before encoding");
            Err(CodecError::NotImplemented(format!(
                "IGES semantic writer does not encode a placed surface that {reason}"
            )))
        }
        other => Err(CodecError::NotImplemented(format!(
            "IGES semantic writer does not encode surface geometry {other:?}"
        ))),
    }
}

fn encode_nurbs_surface(
    ctx: &DecodeContext<'_>,
    nurbs: &NurbsSurface,
    active_ranges: Option<[[FiniteReal; 2]; 2]>,
) -> Result<Entity, CodecError> {
    let u_count = nurbs.u_count();
    let v_count = nurbs.v_count();
    let u_knots = nurbs.u_knots().finite_knots().collect::<Vec<_>>();
    let v_knots = nurbs.v_knots().finite_knots().collect::<Vec<_>>();
    let domain_of = |degree, knots: &[FiniteReal], count, axis| {
        let raw: Vec<f64> = knots.iter().map(|knot| knot.get()).collect();
        let [start, end] = cadmpeg_ir::geometry::nurbs::nurbs_domain_knots(degree, &raw, count)
            .ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "IGES NURBS surface has no active {axis} knot domain"
                ))
            })?;
        Ok::<_, CodecError>([
            FiniteReal::new(start).ok_or_else(|| {
                CodecError::Malformed(format!("IGES surface {axis} domain start is non-finite"))
            })?,
            FiniteReal::new(end).ok_or_else(|| {
                CodecError::Malformed(format!("IGES surface {axis} domain end is non-finite"))
            })?,
        ])
    };
    let natural = [
        domain_of(nurbs.u_degree(), &u_knots, u_count, "u")?,
        domain_of(nurbs.v_degree(), &v_knots, v_count, "v")?,
    ];
    let [u_range, v_range] = active_ranges.unwrap_or(natural);
    if [u_range, v_range]
        .iter()
        .zip(natural)
        .any(|(active, basis)| active[0] < basis[0] || active[1] > basis[1])
    {
        return Err(CodecError::NotImplemented(
            "IGES active surface domain exceeds its NURBS basis".into(),
        ));
    }
    if u_range[0] >= u_range[1] || v_range[0] >= v_range[1] {
        return Err(CodecError::NotImplemented(
            "IGES NURBS surface has an empty parameter domain".into(),
        ));
    }
    if [u_range, v_range] != natural {
        let cropped = crate::entities::nurbs_controls::trim_surface(
            nurbs,
            [u_range.map(FiniteReal::get), v_range.map(FiniteReal::get)],
        )
        .ok_or_else(|| {
            CodecError::NotImplemented(
                "IGES cannot exactly restrict this NURBS basis to its active surface domain".into(),
            )
        })?;
        return encode_nurbs_surface(ctx, &cropped, None);
    }
    let pole_count = u_count * v_count;
    let weights = match nurbs.pole_weights() {
        Some(values) => {
            if values.iter().any(|weight| weight.get() <= 0.0) {
                return Err(CodecError::NotImplemented(
                    "IGES NURBS surface weights must be finite and positive".into(),
                ));
            }
            values.into_iter().map(FiniteReal::from).collect()
        }
        None => ctx.alloc_filled(pole_count, FiniteReal::ONE, "iges NURBS surface weights")?,
    };
    let polynomial = weights
        .first()
        .is_some_and(|first| weights.iter().all(|weight| weight == first));
    let mut parameters = format!(
        "{},{},{},{},{CLOSED_U_CLAIM},{CLOSED_V_CLAIM},{},{},{}",
        u_count - 1,
        v_count - 1,
        nurbs.u_degree(),
        nurbs.v_degree(),
        i32::from(polynomial),
        i32::from(nurbs.u_periodic()),
        i32::from(nurbs.v_periodic())
    );
    for value in u_knots.into_iter().chain(v_knots) {
        parameters.push(',');
        parameters.push_str(&number(value));
    }
    for v in 0..v_count {
        for u in 0..u_count {
            parameters.push(',');
            parameters.push_str(&number(weights[u * v_count + v]));
        }
    }
    for v in 0..v_count {
        for u in 0..u_count {
            for value in nurbs.control_grid()[u][v].coordinates() {
                parameters.push(',');
                parameters.push_str(&number(value));
            }
        }
    }
    for value in u_range.into_iter().chain(v_range) {
        parameters.push(',');
        parameters.push_str(&number(value));
    }
    parameters.push(';');
    Ok(Entity {
        type_code: 128,
        form: 0,
        label: "NURBS",
        status: EntityStatus::Independent,
        parameter_body: parameters.into_bytes(),
        extent: nurbs
            .control_grid()
            .iter()
            .flatten()
            .map(|point| point.coordinates().map(FiniteReal::get))
            .collect(),
        transform: None,
        restates: Vec::new(),
        spline_claims: Some(SplineClaims::Surface {
            surface: surface_as_read(nurbs, polynomial)?,
            ranges: [u_range.map(FiniteReal::get), v_range.map(FiniteReal::get)],
        }),
    })
}

fn surface_as_read(nurbs: &NurbsSurface, polynomial: bool) -> Result<NurbsSurface, CodecError> {
    if !polynomial || nurbs.weights().is_none() {
        return Ok(nurbs.clone());
    }
    NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(
            nurbs.u_degree(),
            nurbs.u_knots().clone(),
            nurbs.u_periodic(),
        ),
        NurbsSurfaceAxis::new(
            nurbs.v_degree(),
            nurbs.v_knots().clone(),
            nurbs.v_periodic(),
        ),
        NurbsSurfaceLanes::<FinitePoint3, f64>::new(nurbs.control_grid(), None),
        false,
    )
    .map_err(|error| CodecError::malformed(format_args!("IGES NURBS surface: {error}")))
}

fn nurbs_surface_boundaries_meet_at_samples(
    ctx: &DecodeContext<'_>,
    nurbs: &NurbsSurface,
    fixed_axis: SurfaceParameterAxis,
    fixed_range: [f64; 2],
    varying_range: [f64; 2],
    tolerance: f64,
) -> Result<Option<bool>, CodecError> {
    let point = |fixed: f64, varying: f64| {
        let (u, v) = match fixed_axis {
            SurfaceParameterAxis::U => (fixed, varying),
            SurfaceParameterAxis::V => (varying, fixed),
        };
        finite_or_refusal(cadmpeg_ir::eval::decode::nurbs_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
            nurbs,
            u,
            v,
        ))
    };
    let mut unsampled = false;
    for varying in [
        varying_range[0],
        varying_range[0].midpoint(varying_range[1]),
        varying_range[1],
    ] {
        match (
            point(fixed_range[0], varying)?,
            point(fixed_range[1], varying)?,
        ) {
            (Some(start), Some(end)) => {
                if start.get().distance(end.get()) > tolerance {
                    return Ok(Some(false));
                }
            }
            _ => unsampled = true,
        }
    }
    Ok((!unsampled).then_some(true))
}

fn vertex_point_id(
    records: &impl ModelRecords,
    vertex_id: &VertexId,
) -> Result<PointId, CodecError> {
    let vertex = records.vertex(vertex_id.as_str()).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "IGES edge references missing vertex {vertex_id}"
        ))
    })?;
    Ok(vertex.point.clone())
}

fn point_position(
    records: &impl ModelRecords,
    point_id: &PointId,
) -> Result<FinitePoint3, CodecError> {
    records
        .point(point_id.as_str())
        .map(cadmpeg_ir::topology::Point::position)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES topology references missing point {point_id}"
            ))
        })
}

fn vertex_position(records: &impl ModelRecords, vertex_id: &VertexId) -> Option<FinitePoint3> {
    let point_id = records.vertex(vertex_id.as_str())?.point.as_str();
    records
        .point(point_id)
        .map(cadmpeg_ir::topology::Point::position)
}

const NESTED_COMPOSITE: &str = "IGES writer composite curve";

#[derive(Clone, Copy)]
struct CurveEntityRequest<'a, 'ir> {
    lookup: &'a CurveLookup<'ir>,
    version: crate::IgesVersion,
    curve_id: &'a CurveId,
    geometry: &'a CurveGeometry,
    span: Option<&'a CurveSpan>,
    sense: Sense,
    status: EntityStatus,
    reference_offset: usize,
}

struct CurveLookup<'ir> {
    records: cadmpeg_ir::index::records::TopologyRecords<'ir>,
    edges_by_curve: BTreeMap<&'ir str, Vec<&'ir Edge>>,
    construction: ConstructionCurveIndex<'ir>,
}

impl<'ir> CurveLookup<'ir> {
    fn new(ir: &'ir CadIr) -> Self {
        let mut edges_by_curve = BTreeMap::<&'ir str, Vec<&'ir Edge>>::new();
        for edge in &ir.geometry.edges {
            if let Some(curve) = edge.curve() {
                edges_by_curve.entry(curve.as_str()).or_default().push(edge);
            }
        }
        Self {
            records: cadmpeg_ir::index::records::TopologyRecords::new(&ir.geometry),
            edges_by_curve,
            construction: ConstructionCurveIndex::build(ir),
        }
    }

    fn curve(&self, id: &CurveId) -> Option<&'ir cadmpeg_ir::geometry::Curve> {
        self.records.curves(id.as_str())
    }

    fn edges(&self, id: &CurveId) -> &[&'ir Edge] {
        self.edges_by_curve
            .get(id.as_str())
            .map_or(&[][..], Vec::as_slice)
    }
}

fn append_curve_entity(
    ctx: &DecodeContext<'_>,
    entities: &mut Vec<Entity>,
    ir: &CadIr,
    request: CurveEntityRequest<'_, '_>,
) -> Result<usize, CodecError> {
    let mut emitter = CurveEntityEmitter {
        ctx,
        entities,
        ir,
        lookup: request.lookup,
        active: BTreeSet::new(),
        version: request.version,
        reference_offset: request.reference_offset,
    };
    emitter.append(
        request.curve_id,
        request.geometry,
        request.span,
        request.sense,
        request.status,
    )
}

fn append_curve_constituents(
    ctx: &DecodeContext<'_>,
    entities: &mut Vec<Entity>,
    ir: &CadIr,
    request: CurveEntityRequest<'_, '_>,
) -> Result<Vec<usize>, CodecError> {
    let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) = request.geometry
    else {
        return append_curve_entity(ctx, entities, ir, request).map(|index| vec![index]);
    };
    let mut emitter = CurveEntityEmitter {
        ctx,
        entities,
        ir,
        lookup: request.lookup,
        active: BTreeSet::from([request.curve_id.clone()]),
        version: request.version,
        reference_offset: request.reference_offset,
    };
    emitter.append_composite_constituents(segments, request.sense)
}

struct CurveEntityEmitter<'a, 'c, 'ir> {
    ctx: &'a DecodeContext<'c>,
    entities: &'a mut Vec<Entity>,
    ir: &'a CadIr,
    lookup: &'a CurveLookup<'ir>,
    active: BTreeSet<CurveId>,
    version: crate::IgesVersion,
    reference_offset: usize,
}

impl CurveEntityEmitter<'_, '_, '_> {
    fn append(
        &mut self,
        curve_id: &CurveId,
        geometry: &CurveGeometry,
        span: Option<&CurveSpan>,
        sense: Sense,
        status: EntityStatus,
    ) -> Result<usize, CodecError> {
        if !self.active.insert(curve_id.clone()) {
            return Err(CodecError::malformed(format_args!(
                "IGES composite curve graph contains a cycle at {curve_id}"
            )));
        }
        let start = self.entities.len();
        let result = match geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) => {
                let children = self.append_composite_constituents(segments, sense)?;
                match children[..] {
                    [only] if !self.version.admits_single_constituent_composites() => {
                        let entity = &mut self.entities[only];
                        entity.status = status;
                        entity.restates.push(curve_id.as_str().to_owned());
                        Ok(only)
                    }
                    _ => push_composite_entity_with_reference_offset(
                        self.entities,
                        &children,
                        "COMPOSIT",
                        status,
                        self.reference_offset,
                    ),
                }
            }
            _ => {
                let mut entity = match sense {
                    Sense::Forward => curve_entity(
                        self.ctx,
                        geometry.solved().ok_or_else(|| {
                            CodecError::NotImplemented("IGES carrier has no solved geometry".into())
                        })?,
                        span,
                        self.version,
                    )?,
                    Sense::Reversed => {
                        let span = span.ok_or_else(|| {
                            CodecError::NotImplemented(format!(
                                "IGES reversed curve {curve_id} requires a parameter range"
                            ))
                        })?;
                        oriented_curve_entity(
                            self.ctx,
                            geometry,
                            span,
                            Sense::Reversed,
                            self.version,
                        )?
                    }
                };
                entity.status = status;
                let index = self.entities.len();
                self.entities.push(entity);
                Ok(index)
            }
        };
        self.active.remove(curve_id);
        if result.is_ok() {
            restate(&mut self.entities[start..], curve_id.as_str());
        }
        result
    }

    fn append_composite_constituents(
        &mut self,
        segments: &[cadmpeg_ir::geometry::CompositeCurveSegment],
        sense: Sense,
    ) -> Result<Vec<usize>, CodecError> {
        let ctx = self.ctx;
        let _nested = ctx.enter_nested(NESTED_COMPOSITE)?;
        let ordered = if sense == Sense::Forward {
            segments.iter().collect::<Vec<_>>()
        } else {
            segments.iter().rev().collect::<Vec<_>>()
        };
        let mut children = Vec::new();
        for segment in ordered {
            let child = self.lookup.curve(&segment.curve).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES composite curve references missing child {}",
                    segment.curve
                ))
            })?;
            let child_geometry = flatten_curve(solved_curve(child)?)?;
            let child_sense = match (sense, segment.same_sense) {
                (Sense::Forward, true) | (Sense::Reversed, false) => Sense::Forward,
                (Sense::Forward, false) | (Sense::Reversed, true) => Sense::Reversed,
            };
            if let CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                segments: nested, ..
            }) = &child_geometry
            {
                if !self.active.insert(segment.curve.clone()) {
                    return Err(CodecError::malformed(format_args!(
                        "IGES composite curve graph contains a cycle at {}",
                        segment.curve
                    )));
                }
                let nested_children = self.append_composite_constituents(nested, child_sense);
                self.active.remove(&segment.curve);
                children.extend(nested_children?);
            } else {
                let child_span = curve_reference_span_inner(
                    self.ctx,
                    self.ir,
                    self.lookup,
                    &segment.curve,
                    &child_geometry,
                    &mut self.active,
                )?;
                children.push(self.append(
                    &segment.curve,
                    &child_geometry,
                    Some(&child_span),
                    child_sense,
                    EntityStatus::PhysicallyDependent,
                )?);
            }
        }
        if children.is_empty() {
            return Err(CodecError::NotImplemented(
                "IGES Type 102 composite has no writable curve constituents".into(),
            ));
        }
        Ok(children)
    }
}

fn curve_reference_span(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    lookup: &CurveLookup<'_>,
    curve_id: &CurveId,
    geometry: &CurveGeometry,
) -> Result<CurveSpan, CodecError> {
    curve_reference_span_inner(ctx, ir, lookup, curve_id, geometry, &mut BTreeSet::new())
}

fn curve_reference_span_inner(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    lookup: &CurveLookup<'_>,
    curve_id: &CurveId,
    geometry: &CurveGeometry,
    active: &mut BTreeSet<CurveId>,
) -> Result<CurveSpan, CodecError> {
    if !active.insert(curve_id.clone()) {
        return Err(CodecError::malformed(format_args!(
            "IGES composite curve graph contains a cycle at {curve_id}"
        )));
    }
    let _nested = ctx.enter_nested(NESTED_COMPOSITE)?;
    let result = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) => {
            let mut child_spans = Vec::new();
            let mut total = 0.0;
            for segment in segments {
                let child = lookup.curve(&segment.curve).ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES composite curve {curve_id} references missing child {}",
                        segment.curve
                    ))
                })?;
                let child_geometry = flatten_curve(solved_curve(child)?)?;
                let child_span = curve_reference_span_inner(
                    ctx,
                    ir,
                    lookup,
                    &segment.curve,
                    &child_geometry,
                    active,
                )?;
                let width = child_span.range[1] - child_span.range[0];
                if !width.is_finite() || width <= 0.0 {
                    return Err(CodecError::malformed(format_args!(
                            "IGES composite curve {curve_id} has a child with an invalid parameter span"
                        )));
                }
                total += width;
                if !total.is_finite() {
                    return Err(CodecError::malformed(format_args!(
                        "IGES composite curve {curve_id} parameter span overflows"
                    )));
                }
                child_spans.push(child_span);
            }
            let first = &child_spans[0];
            let last = &child_spans[child_spans.len() - 1];
            let derived_start = if segments[0].same_sense {
                first.start
            } else {
                first.end
            };
            let derived_end = if segments[segments.len() - 1].same_sense {
                last.end
            } else {
                last.start
            };
            let derived_range = FiniteVector::new([0.0, total]).ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES composite curve {curve_id} parameter span overflows"
                ))
            })?;
            let matching_edges = lookup.edges(curve_id);
            match matching_edges.split_first() {
                None => Ok(CurveSpan {
                    range: derived_range,
                    start: derived_start,
                    end: derived_end,
                }),
                Some((first_edge, rest_edges)) => {
                    let endpoints = |edge: &Edge| -> Result<(Point3, Point3, f64), CodecError> {
                        if let Some(range) = edge.param_range() {
                            if !same_range(range.get(), derived_range.get()) {
                                return Err(CodecError::NotImplemented(format!(
                                    "IGES composite curve {curve_id} has an edge parameter range that cannot be represented by Type 102"
                                )));
                            }
                        }
                        let ends = required_edge_ends("IGES", edge)?;
                        let start = point_position(ir, &vertex_point_id(ir, &ends.start)?)?.get();
                        let end = point_position(ir, &vertex_point_id(ir, &ends.end)?)?.get();
                        let edge_tolerance = edge_allowance(ir, None, edge);
                        if !same_point(start, derived_start, edge_tolerance)
                            || !same_point(end, derived_end, edge_tolerance)
                        {
                            return Err(CodecError::malformed(format_args!(
                                "IGES composite curve {curve_id} endpoints disagree with its child sequence"
                            )));
                        }
                        Ok((start, end, edge_tolerance))
                    };
                    let (start, end, mut tolerance) = endpoints(first_edge)?;
                    for edge in rest_edges {
                        let (edge_start, edge_end, edge_tolerance) = endpoints(edge)?;
                        tolerance = tolerance.max(edge_tolerance);
                        if !same_point(edge_start, start, tolerance)
                            || !same_point(edge_end, end, tolerance)
                        {
                            return Err(CodecError::NotImplemented(format!(
                                "IGES composite curve {curve_id} has ambiguous edge endpoints"
                            )));
                        }
                    }
                    Ok(CurveSpan {
                        range: derived_range,
                        start,
                        end,
                    })
                }
            }
        }
        _ => {
            let matching_edges = lookup.edges(curve_id);
            match matching_edges.split_first() {
                None => {
                    let range = match lookup
                        .curve(curve_id)
                        .and_then(|curve| curve.parameter_range)
                    {
                        Some(range) => range.into(),
                        None => default_range(geometry.solved().ok_or_else(|| {
                            CodecError::NotImplemented("IGES carrier has no solved geometry".into())
                        })?)?,
                    };
                    let start = cadmpeg_ir::eval::decode::curve_point(
                        cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                        geometry,
                        range[0],
                    )
                    .map_err(|failure| match failure {
                        EvaluationFailure::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
                        EvaluationFailure::NoValue
                        | EvaluationFailure::NonFinite(_)
                        | EvaluationFailure::WorkExhausted => CodecError::NotImplemented(format!(
                            "IGES composite child curve {curve_id} has no evaluable start"
                        )),
                    })?;
                    let end = cadmpeg_ir::eval::decode::curve_point(
                        cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                        geometry,
                        range[1],
                    )
                    .map_err(|failure| match failure {
                        EvaluationFailure::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
                        EvaluationFailure::NoValue
                        | EvaluationFailure::NonFinite(_)
                        | EvaluationFailure::WorkExhausted => CodecError::NotImplemented(format!(
                            "IGES composite child curve {curve_id} has no evaluable end"
                        )),
                    })?;
                    Ok(CurveSpan {
                        range,
                        start: start.get(),
                        end: end.get(),
                    })
                }
                Some((first_edge, rest_edges)) => {
                    if matching_edges
                        .iter()
                        .any(|edge| edge.param_range().is_none())
                    {
                        return Err(CodecError::NotImplemented(format!(
                            "IGES composite child curve {curve_id} requires a parameter range"
                        )));
                    }
                    let first = edge_span(ctx, ir, lookup, first_edge, geometry)?;
                    let rest_spans = rest_edges
                        .iter()
                        .map(|edge| edge_span(ctx, ir, lookup, edge, geometry))
                        .collect::<Result<Vec<_>, _>>()?;
                    let tolerance = matching_edges
                        .iter()
                        .map(|edge| edge_allowance(ir, None, edge))
                        .fold(0.0, f64::max);
                    if rest_spans.iter().any(|span| {
                        !same_range(span.range.get(), first.range.get())
                            || !same_point(span.start, first.start, tolerance)
                            || !same_point(span.end, first.end, tolerance)
                    }) {
                        return Err(CodecError::NotImplemented(format!(
                            "IGES composite child curve {curve_id} has ambiguous edge parameter ranges"
                        )));
                    }
                    Ok(CurveSpan {
                        range: first.range,
                        start: first.start,
                        end: first.end,
                    })
                }
            }
        }
    };
    active.remove(curve_id);
    result
}

struct ConstructionCurveIndex<'ir> {
    /// The support curves, each under the key of its geometry.
    by_geometry: BTreeMap<String, Vec<&'ir cadmpeg_ir::geometry::Curve>>,
    /// The support curves that flatten to a line, with that line.
    lines: Vec<(
        &'ir cadmpeg_ir::geometry::Curve,
        cadmpeg_ir::geometry::analytic::LineCurve,
    )>,
}

/// A key that equal geometries share. Zero has one sign in it.
fn geometry_key(geometry: &SolvedCurveGeometry) -> String {
    fn one_zero(value: &mut serde_json::Value) {
        match value {
            serde_json::Value::Number(number) => {
                if number.as_f64() == Some(0.0) {
                    *number = 0.into();
                }
            }
            serde_json::Value::Array(values) => values.iter_mut().for_each(one_zero),
            serde_json::Value::Object(fields) => fields.values_mut().for_each(one_zero),
            serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::String(_) => {
            }
        }
    }
    let mut value = cadmpeg_core::serde_erase::json::to_value(geometry).unwrap_or_default();
    one_zero(&mut value);
    value.to_string()
}

impl<'ir> ConstructionCurveIndex<'ir> {
    fn build(ir: &'ir CadIr) -> Self {
        let mut by_geometry = BTreeMap::<_, Vec<_>>::new();
        let mut lines = Vec::new();
        for curve in ir.geometry.curves.iter().filter(|c| is_support_curve(c)) {
            let Some(solved) = curve.geometry.solved() else {
                continue;
            };
            by_geometry
                .entry(geometry_key(solved))
                .or_default()
                .push(curve);
            if let Ok(CurveGeometry::Solved(SolvedCurveGeometry::Line(line))) =
                flatten_curve(solved)
            {
                lines.push((curve, line));
            }
        }
        Self { by_geometry, lines }
    }

    fn mark_curves(
        &self,
        lookup: &CurveLookup<'ir>,
        surface: &Surface,
        consumed: &mut BTreeSet<String>,
    ) -> Result<(), CodecError> {
        let SurfaceGeometry::Procedural {
            construction,
            cache: None,
        } = &surface.geometry
        else {
            return Ok(());
        };
        let Some(procedural) = lookup.records.procedural_surfaces(construction.as_str()) else {
            return Ok(());
        };
        let directrix = match procedural.definition() {
            ProceduralSurfaceDefinition::Revolution(definition_payload) => {
                definition_payload.directrix()
            }
            ProceduralSurfaceDefinition::Extrusion(definition_payload) => {
                definition_payload.directrix()
            }
            _ => return Ok(()),
        };
        let placement = lookup
            .curve(directrix)
            .and_then(|curve| match curve.geometry.solved() {
                Some(SolvedCurveGeometry::Transformed(placed)) => Some(placed),
                _ => None,
            });
        let mut curves = vec![directrix];
        if let Some(placed) = placement {
            curves.extend(
                self.by_geometry
                    .get(&geometry_key(placed.basis()))
                    .into_iter()
                    .flatten()
                    .filter(|curve| curve.geometry.solved() == Some(placed.basis()))
                    .map(|curve| &curve.id),
            );
        }
        if let ProceduralSurfaceDefinition::Revolution(definition_payload) = procedural.definition()
        {
            if let Some(axis) = revolution_axis_curve(
                &self.lines,
                definition_payload.axis_origin().get(),
                *definition_payload.axis_direction().as_raw(),
                placement.map(cadmpeg_ir::geometry::PlacedCurve::transform),
            ) {
                curves.push(&axis.id);
            }
        }
        for curve in curves {
            mark_curve_descendants(lookup, curve, consumed)?;
        }
        Ok(())
    }
}

fn mark_native_construction_curves<'ir>(
    lookup: &CurveLookup<'ir>,
    surfaces: impl Iterator<Item = &'ir Surface>,
    consumed: &mut BTreeSet<String>,
) -> Result<(), CodecError> {
    for surface in surfaces {
        lookup.construction.mark_curves(lookup, surface, consumed)?;
    }
    Ok(())
}

fn native_construction_curves(
    lookup: &CurveLookup<'_>,
    surface: &Surface,
) -> Result<BTreeSet<String>, CodecError> {
    let mut found = BTreeSet::new();
    if matches!(
        &surface.geometry,
        SurfaceGeometry::Procedural { cache: None, .. }
    ) {
        lookup
            .construction
            .mark_curves(lookup, surface, &mut found)?;
    }
    Ok(found)
}

fn is_support_curve(curve: &cadmpeg_ir::geometry::Curve) -> bool {
    curve
        .source_object
        .as_ref()
        .and_then(|source| source.geometry_role)
        == Some(cadmpeg_ir::SourceGeometryRole::Support)
}

/// The one support line that, under `placement`, starts at the axis origin
/// of a revolution and runs along its axis direction. That line is the axis
/// of revolution of the source Type 120 entity.
fn revolution_axis_curve<'ir>(
    support_lines: &[(
        &'ir cadmpeg_ir::geometry::Curve,
        cadmpeg_ir::geometry::analytic::LineCurve,
    )],
    origin: Point3,
    direction: Vector3,
    placement: Option<&cadmpeg_ir::transform::Transform>,
) -> Option<&'ir cadmpeg_ir::geometry::Curve> {
    let placed_axis = |line: &cadmpeg_ir::geometry::analytic::LineCurve| {
        let line_origin = line.origin().get();
        let line_direction = *line.direction().as_raw();
        match placement {
            None => Some((line_origin, line_direction)),
            Some(transform) => Some((
                transform.apply_point(line_origin)?.get(),
                transform.apply_vector(line_direction)?.get().unit()?,
            )),
        }
    };
    let mut lines = support_lines.iter().filter(|(_, line)| {
        placed_axis(line).is_some_and(|(line_origin, line_direction)| {
            same_point(line_origin, origin, 0.0)
                && same_float(line_direction.x, direction.x)
                && same_float(line_direction.y, direction.y)
                && same_float(line_direction.z, direction.z)
        })
    });
    let (curve, _) = lines.next()?;
    lines.next().is_none().then_some(*curve)
}

#[derive(Clone, Copy)]
struct UnownedCurves<'a, 'ir> {
    ir: &'ir CadIr,
    lookup: &'a CurveLookup<'ir>,
    version: crate::IgesVersion,
    ownership: &'a ownership::SourceOwnership<'ir>,
    ignored: &'a BTreeSet<String>,
    restated: &'a BTreeSet<CurveId>,
}

/// A `restated` curve is not written: free curves state the parts of it in use.
fn append_unowned_curves(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    request: UnownedCurves<'_, '_>,
    entities: &mut Vec<Entity>,
    consumed: &mut BTreeSet<String>,
    losses: &mut Vec<LossNote>,
) -> Result<usize, CodecError> {
    let UnownedCurves {
        ir,
        lookup,
        version,
        ownership,
        ignored,
        restated,
    } = request;
    // A curve that a composite lists comes after the composites: a composite
    // that is written consumes it.
    let listed = ir
        .geometry
        .curves
        .iter()
        .flat_map(wire_bodies::listed)
        .collect::<BTreeSet<_>>();
    let mut curves = ir.geometry.curves.iter().collect::<Vec<_>>();
    curves.sort_by_key(|curve| (listed.contains(&curve.id), curve.id.as_str()));
    let line_forms = source_line_forms(token, ir);
    let mut standing = curves
        .iter()
        .map(|curve| &curve.id)
        .filter(|curve| ownership.stands_alone(CarrierRef::Curve(curve)))
        .cloned()
        .collect::<BTreeSet<_>>();
    let mut composites = standing.iter().cloned().collect::<Vec<_>>();
    while let Some(composite) = composites.pop() {
        let parts = lookup.curve(&composite).map(wire_bodies::listed);
        composites
            .extend((parts.into_iter().flatten()).filter(|part| standing.insert(part.clone())));
    }
    let mut ignored_curves = 0_usize;
    let mut dependent = Vec::new();
    for curve in curves {
        if consumed.contains(curve.id.as_str()) || restated.contains(&curve.id) {
            continue;
        }
        if ignored.contains(curve.id.as_str()) {
            ignored_curves += 1;
            continue;
        }
        let status = ownership.status(curve.source_object.as_ref());
        if status.is_physically_dependent() || !standing.contains(&curve.id) {
            dependent.push((curve, status));
            continue;
        }
        write_free_record(
            entities,
            losses,
            "curve",
            curve.id.as_str(),
            |entities, _| {
                let first = entities.len();
                let geometry = flatten_curve(solved_curve(curve)?)?;
                let form = match source_sequence(curve.source_object.as_ref())
                    .and_then(|sequence| line_forms.get(&sequence))
                {
                    Some(0) => None,
                    Some(1) => Some(1),
                    _ => Some(2),
                };
                if let (None, CurveGeometry::Solved(SolvedCurveGeometry::Line(line)), Some(form)) =
                    (curve.parameter_range, &geometry, form)
                {
                    append_unbounded_line(entities, &curve.id, line, form, status, version)?;
                    mark_curve_descendants(lookup, &curve.id, consumed)?;
                    return Ok(());
                }
                let span = curve
                    .parameter_range
                    .map(|_| curve_reference_span(ctx, ir, lookup, &curve.id, &geometry))
                    .transpose()?;
                append_curve_entity(
                    ctx,
                    entities,
                    ir,
                    CurveEntityRequest {
                        lookup,
                        version,
                        curve_id: &curve.id,
                        geometry: &geometry,
                        span: span.as_ref(),
                        sense: Sense::Forward,
                        status,
                        reference_offset: 0,
                    },
                )?;
                ensure_version_support(&entities[first..], version)?;
                mark_curve_descendants(lookup, &curve.id, consumed)?;
                Ok(())
            },
        )?;
    }
    for (curve, status) in dependent {
        if consumed.contains(curve.id.as_str()) {
            continue;
        }
        if matches!(status, EntityStatus::ParameterCurve) {
            losses.push(IgesLossCode::WriterSupportGeometryNotRepresented.note(format!(
                "1 support geometry record ({}) was withheld because its parameter-space carrier has no exported owner",
                curve.id
            )));
        } else {
            report_unowned_support(losses, curve.id.as_str());
        }
    }
    Ok(ignored_curves)
}

const UNBOUNDED_LINE_DIRECTION: f64 = 8.0 * f64::EPSILON;

fn source_sequence(source: Option<&cadmpeg_ir::SourceObjectAssociation>) -> Option<u32> {
    source
        .filter(|source| source.format == cadmpeg_ir::codec_id!("iges"))
        .and_then(|source| SourceObjectId::parse(source.object_id.as_str()))
        .map(SourceObjectId::sequence)
}

fn source_line_forms(token: NativeToken, ir: &CadIr) -> BTreeMap<u32, i64> {
    ir.native
        .own(token)
        .and_then(|namespace| namespace.arenas().get("entities"))
        .into_iter()
        .flatten()
        .filter(|record| record.field("entity_type").and_then(|value| value.as_i64()) == Some(110))
        .filter_map(|record| {
            let sequence = DirectoryId::sequence(record.id())?;
            let form = record.field("form").and_then(|value| value.as_i64())?;
            Some((sequence, form))
        })
        .collect()
}

/// Appends the free line `line`, which states no parameter range, as the
/// Type 110 of `form` through its origin and the point `step` along its unit
/// direction, where `step` is the least power of two that is at least 1 and
/// at least the largest absolute coordinate of the origin: the unbounded
/// line (Form 2), or the line from its origin (Form 1) where its source is
/// that semi-bounded line.
fn append_unbounded_line(
    entities: &mut Vec<Entity>,
    curve_id: &CurveId,
    line: &cadmpeg_ir::geometry::analytic::LineCurve,
    form: i64,
    status: EntityStatus,
    version: crate::IgesVersion,
) -> Result<usize, CodecError> {
    if matches!(version, crate::IgesVersion::V4_0 | crate::IgesVersion::V5_0) {
        return Err(CodecError::NotImplemented(format!(
            "IGES {} defines no Type 110 Form {form} for a line without a parameter range",
            version.name()
        )));
    }
    let origin = line.origin().get();
    let direction = cadmpeg_ir::scalar::UnitVector3::normalized(*line.direction().as_raw())
        .map(|direction| *direction.as_raw())
        .ok_or_else(|| CodecError::NotImplemented("IGES line direction has no unit form".into()))?;
    let magnitude = point_coordinate_scale(origin);
    let mut step = 1.0_f64;
    while step < magnitude {
        step *= 2.0;
    }
    let through = origin.translated(direction, step);
    let stated = cadmpeg_ir::scalar::UnitVector3::normalized(through.vector_from(origin))
        .map(|stated| *stated.as_raw());
    if !stated.is_some_and(|stated| (stated - direction).norm() <= UNBOUNDED_LINE_DIRECTION) {
        return Err(CodecError::NotImplemented(
            "IGES Type 110 points do not state the direction of the line".into(),
        ));
    }
    let [start_x, start_y, start_z] = admitted_point(origin, "line origin")?.coordinates();
    let [end_x, end_y, end_z] = admitted_point(through, "line direction point")?.coordinates();
    let index = entities.len();
    entities.push(Entity {
        type_code: 110,
        form,
        label: "LINE",
        status,
        parameter_body: format!(
            "{},{},{},{},{},{};",
            number(start_x),
            number(start_y),
            number(start_z),
            number(end_x),
            number(end_y),
            number(end_z)
        )
        .into_bytes(),
        extent: vec![
            [start_x.get(), start_y.get(), start_z.get()],
            [end_x.get(), end_y.get(), end_z.get()],
        ],
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    });
    restate(&mut entities[index..], curve_id.as_str());
    Ok(index)
}

fn mark_curve_descendants(
    lookup: &CurveLookup<'_>,
    curve_id: &CurveId,
    consumed: &mut BTreeSet<String>,
) -> Result<(), CodecError> {
    let mut active = BTreeSet::new();
    let mut pending = vec![(curve_id, true)];
    while let Some((curve_id, enters)) = pending.pop() {
        if !enters {
            active.remove(curve_id);
            continue;
        }
        if active.contains(curve_id) {
            return Err(CodecError::malformed(format_args!(
                "IGES composite curve graph contains a cycle at {curve_id}"
            )));
        }
        if !consumed.insert(curve_id.as_str().to_owned()) {
            continue;
        }
        let curve = lookup.curve(curve_id).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES curve reference points to missing curve {curve_id}"
            ))
        })?;
        if let Some(SolvedCurveGeometry::Composite { segments, .. }) = curve.geometry.solved() {
            active.insert(curve_id);
            pending.push((curve_id, false));
            pending.extend(segments.iter().rev().map(|segment| (&segment.curve, true)));
        }
    }
    Ok(())
}

fn edge_span(
    ctx: &DecodeContext<'_>,
    records: &impl ModelRecords,
    lookup: &CurveLookup<'_>,
    edge: &Edge,
    geometry: &CurveGeometry,
) -> Result<CurveSpan, CodecError> {
    if matches!(
        geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
    ) {
        let curve_id = edge.curve().ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES composite edge {} has no curve reference",
                edge.id
            ))
        })?;
        return curve_reference_span(ctx, records.ir(), lookup, curve_id, geometry);
    }
    let range = edge.param_range().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES semantic writer requires a parameter range for edge {}",
            edge.id
        ))
    })?;
    if range[0] >= range[1] {
        return Err(CodecError::malformed(format_args!(
            "IGES edge {} requires a finite non-zero parameter span",
            edge.id
        )));
    }
    let ends = required_edge_ends("IGES", edge)?;
    let start = point_position(records, &vertex_point_id(records, &ends.start)?)?.get();
    let end = point_position(records, &vertex_point_id(records, &ends.end)?)?.get();
    if matches!(
        geometry,
        CurveGeometry::Solved(
            SolvedCurveGeometry::Circle(_)
                | SolvedCurveGeometry::Ellipse(_)
                | SolvedCurveGeometry::Parabola(_)
                | SolvedCurveGeometry::Hyperbola(_)
                | SolvedCurveGeometry::Nurbs(_)
                | SolvedCurveGeometry::Polyline(_)
        )
    ) {
        let evaluated_start = cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
            geometry,
            range[0],
        )
        .map_err(|failure| match failure {
            EvaluationFailure::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
            EvaluationFailure::NoValue
            | EvaluationFailure::NonFinite(_)
            | EvaluationFailure::WorkExhausted => CodecError::malformed(format_args!(
                "IGES edge {} start cannot be evaluated on its curve",
                edge.id
            )),
        })?;
        let evaluated_end = cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
            geometry,
            range[1],
        )
        .map_err(|failure| match failure {
            EvaluationFailure::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
            EvaluationFailure::NoValue
            | EvaluationFailure::NonFinite(_)
            | EvaluationFailure::WorkExhausted => CodecError::malformed(format_args!(
                "IGES edge {} end cannot be evaluated on its curve",
                edge.id
            )),
        })?;
        let tolerance = edge_allowance(records, None, edge);
        if !same_point(start, evaluated_start.get(), tolerance)
            || !same_point(end, evaluated_end.get(), tolerance)
        {
            return Err(CodecError::malformed(format_args!(
                "IGES edge {} endpoints disagree with its curve parameter range",
                edge.id
            )));
        }
    }
    Ok(CurveSpan { range, start, end })
}

fn default_range(geometry: &SolvedCurveGeometry) -> Result<FiniteVector<2>, CodecError> {
    let checked = |range| {
        FiniteVector::new(range)
            .ok_or_else(|| CodecError::Malformed("IGES curve parameter range is invalid".into()))
    };
    match geometry {
        SolvedCurveGeometry::Circle(_)
        | SolvedCurveGeometry::Ellipse(_)
        | SolvedCurveGeometry::Nurbs(_) => geometry
            .closed_traversal_range()
            .ok_or_else(|| CodecError::Malformed("IGES curve parameter range is invalid".into()))
            .and_then(|domain| checked(domain.endpoints())),
        SolvedCurveGeometry::Polyline(polyline) => {
            let last = polyline.point_count() - 1;
            let ends = [0, last].map(|index| polyline.parameter_at(index));
            let [Some(first), Some(last)] = ends else {
                return Err(CodecError::NotImplemented(
                    "IGES polyline point index is not exactly representable as a parameter".into(),
                ));
            };
            Ok(FiniteVector::from([first, last]))
        }
        SolvedCurveGeometry::Line(_) => Err(CodecError::NotImplemented(
            "IGES semantic writer requires a finite curve parameter range".into(),
        )),
        SolvedCurveGeometry::Parabola(_) => Err(CodecError::NotImplemented(
            "IGES semantic writer requires a finite curve parameter range".into(),
        )),
        SolvedCurveGeometry::Hyperbola(_) => Err(CodecError::NotImplemented(
            "IGES semantic writer requires a finite curve parameter range".into(),
        )),
        SolvedCurveGeometry::Degenerate(_) => Err(CodecError::NotImplemented(
            "IGES semantic writer requires a finite curve parameter range".into(),
        )),
        SolvedCurveGeometry::Composite { .. } => Err(CodecError::NotImplemented(
            "IGES semantic writer requires a finite curve parameter range".into(),
        )),
        SolvedCurveGeometry::Unknown { .. } => Err(CodecError::NotImplemented(
            "IGES semantic writer requires a finite curve parameter range".into(),
        )),
        SolvedCurveGeometry::Transformed(_) => Err(CodecError::Malformed(
            "IGES transformed curve was not flattened before encoding".into(),
        )),
    }
}

fn conic_coefficients(major: f64, minor: f64) -> Result<[FiniteReal; 3], CodecError> {
    let nonzero = |value: Option<FiniteReal>| value.filter(|value| value.get() != 0.0);
    let ordinary = [1.0 / (major * major), 1.0 / (minor * minor), -1.0]
        .map(|value| nonzero(FiniteReal::new(value)));
    if let [Some(a), Some(c), Some(f)] = ordinary {
        return Ok([a, c, f]);
    }
    let split = |radius: f64| -> Result<(f64, i32), CodecError> {
        let exponent = cadmpeg_core::convert::truncate_f64_to_i32(radius.log2().floor())
            .ok_or_else(|| CodecError::Malformed("IGES conic exponent is out of range".into()))?;
        let half = exponent / 2;
        let mantissa = (radius * 2.0_f64.powi(-half)) * 2.0_f64.powi(half - exponent);
        Ok((mantissa, exponent))
    };
    let (a, a_exponent) = split(major)?;
    let (b, b_exponent) = split(minor)?;
    let exponents = [-2 * a_exponent, -2 * b_exponent, 0];
    let minimum = exponents.into_iter().min().unwrap_or(0);
    let maximum = exponents.into_iter().max().unwrap_or(0);
    let normal_bounds = (-1022 - minimum, 1023 - maximum);
    let (lower, upper) = if normal_bounds.0 <= normal_bounds.1 {
        normal_bounds
    } else {
        (-1074 - minimum, 1023 - maximum)
    };
    if lower > upper {
        return Err(CodecError::NotImplemented(
            "IGES conic coefficient range is not representable".into(),
        ));
    }
    let shift = (-(minimum + maximum) / 2).clamp(lower, upper);
    let scale = cadmpeg_ir::scalar::scale_power_of_two;
    let coefficients = [
        scale(1.0 / (a * a), shift + exponents[0]),
        scale(1.0 / (b * b), shift + exponents[1]),
        scale(-1.0, shift),
    ];
    let [Some(a), Some(c), Some(f)] = coefficients.map(nonzero) else {
        return Err(CodecError::NotImplemented(
            "IGES conic coefficient range is not representable".into(),
        ));
    };
    Ok([a, c, f])
}

/// The Type 104 of an ellipse or a hyperbola in its own frame, with the
/// coefficients of x², y² and 1.
fn central_conic_entity(
    form: i64,
    [xx, yy, constant]: [FiniteReal; 3],
    [start, end]: [[FiniteReal; 2]; 2],
    transform: Placement,
) -> Entity {
    let constant_value = constant;
    let constant = if constant.get() == -1.0 {
        "-1".to_owned()
    } else {
        number(constant)
    };
    Entity {
        type_code: 104,
        form,
        label: "CONIC",
        status: EntityStatus::Independent,
        parameter_body: format!(
            "{},0,{},0,0,{constant},0,{},{},{},{};",
            number(xx),
            number(yy),
            number(start[0]),
            number(start[1]),
            number(end[0]),
            number(end[1])
        )
        .into_bytes(),
        extent: conic_extent(
            [xx, yy, constant_value].map(FiniteReal::get),
            [start, end].map(|point| point.map(FiniteReal::get)),
        ),
        transform: Some(transform),
        restates: Vec::new(),
        spline_claims: None,
    }
}

fn curve_entity(
    ctx: &DecodeContext<'_>,
    geometry: &SolvedCurveGeometry,
    span: Option<&CurveSpan>,
    version: crate::IgesVersion,
) -> Result<Entity, CodecError> {
    let range = span.map_or_else(|| default_range(geometry), |span| Ok(span.range))?;
    if range[0] > range[1] {
        return Err(CodecError::Malformed(
            "IGES curve parameter range is invalid".into(),
        ));
    }
    match geometry {
        SolvedCurveGeometry::Line(_) => {
            let span = span.ok_or_else(|| {
                CodecError::NotImplemented(
                    "IGES semantic writer cannot bound an unreferenced line".into(),
                )
            })?;
            let [start_x, start_y, start_z] =
                admitted_point(span.start, "line start")?.coordinates();
            let [end_x, end_y, end_z] = admitted_point(span.end, "line end")?.coordinates();
            Ok(Entity {
                type_code: 110,
                form: 0,
                label: "LINE",
                status: EntityStatus::Independent,
                parameter_body: format!(
                    "{},{},{},{},{},{};",
                    number(start_x),
                    number(start_y),
                    number(start_z),
                    number(end_x),
                    number(end_y),
                    number(end_z)
                )
                .into_bytes(),
                extent: vec![
                    [start_x.get(), start_y.get(), start_z.get()],
                    [end_x.get(), end_y.get(), end_z.get()],
                ],
                transform: None,
                restates: Vec::new(),
                spline_claims: None,
            })
        }
        SolvedCurveGeometry::Circle(circle_curve) => {
            let center = circle_curve.center().get();
            let radius = circle_curve.radius().get();
            let (axis, reference) = orthonormal_pair(circle_curve.frame());
            let y_axis = axis.cross(reference);
            validate_arc_sweep(range.get())?;
            let start_xy = [
                finite(radius * range[0].cos(), "arc start x")?,
                finite(radius * range[0].sin(), "arc start y")?,
            ];
            let end_xy = if is_full_arc(span) {
                start_xy
            } else {
                [
                    finite(radius * range[1].cos(), "arc terminate x")?,
                    finite(radius * range[1].sin(), "arc terminate y")?,
                ]
            };
            Ok(Entity {
                type_code: 100,
                form: 0,
                label: "ARC",
                status: EntityStatus::Independent,
                parameter_body: format!(
                    "0,0,0,{},{},{},{};",
                    number(start_xy[0]),
                    number(start_xy[1]),
                    number(end_xy[0]),
                    number(end_xy[1])
                )
                .into_bytes(),
                extent: arc_extent(start_xy.map(FiniteReal::get)),
                transform: Some(placement(center, reference, y_axis)?),
                restates: Vec::new(),
                spline_claims: None,
            })
        }
        SolvedCurveGeometry::Ellipse(ellipse_curve) => {
            let center = ellipse_curve.center().get();
            let major_radius = ellipse_curve.major_radius().get();
            let minor_radius = ellipse_curve.minor_radius().get();
            let (axis, major) = orthonormal_pair(ellipse_curve.frame());
            let y_axis = axis.cross(major);
            validate_arc_sweep(range.get())?;
            let start_xy = [
                finite(major_radius * range[0].cos(), "ellipse start x")?,
                finite(minor_radius * range[0].sin(), "ellipse start y")?,
            ];
            let end_xy = if is_full_arc(span) {
                start_xy
            } else {
                [
                    finite(major_radius * range[1].cos(), "ellipse terminate x")?,
                    finite(minor_radius * range[1].sin(), "ellipse terminate y")?,
                ]
            };
            // V5.0 identifies the coefficient-defined ellipse as Form 1.  The
            // Parameter Data is identical to the compatibility Form 0 used by
            // V4.0 and V5.1 through V5.3.
            let form = i64::from(version == crate::IgesVersion::V5_0);
            Ok(central_conic_entity(
                form,
                conic_coefficients(major_radius, minor_radius)?,
                [start_xy, end_xy],
                placement(center, major, y_axis)?,
            ))
        }
        SolvedCurveGeometry::Parabola(parabola_curve) => {
            let vertex = parabola_curve.vertex().get();
            let focal_distance = parabola_curve.focal_distance().get();
            if range[0] == range[1] {
                return Err(CodecError::NotImplemented(
                    "IGES parabola requires a finite non-zero parameter span".into(),
                ));
            }
            let (axis, major) = orthonormal_pair(parabola_curve.frame());
            let x_axis = major.cross(axis);
            let start_xy = parabola_point(focal_distance, range[0])?;
            let end_xy = parabola_point(focal_distance, range[1])?;
            Ok(Entity {
                type_code: 104,
                form: 3,
                label: "CONIC",
                status: EntityStatus::Independent,
                parameter_body: format!(
                    "1,0,0,0,{},0,0,{},{},{},{};",
                    number(finite(-4.0 * focal_distance, "parabola coefficient -4f")?),
                    number(start_xy[0]),
                    number(start_xy[1]),
                    number(end_xy[0]),
                    number(end_xy[1])
                )
                .into_bytes(),
                extent: conic_extent(
                    [1.0, 0.0, 0.0],
                    [start_xy, end_xy].map(|point| point.map(FiniteReal::get)),
                ),
                transform: Some(placement(vertex, x_axis, major)?),
                restates: Vec::new(),
                spline_claims: None,
            })
        }
        SolvedCurveGeometry::Hyperbola(hyperbola_curve) => {
            let center = hyperbola_curve.center().get();
            let major_radius = hyperbola_curve.major_radius().get();
            let minor_radius = hyperbola_curve.minor_radius().get();
            if range[0] == range[1] {
                return Err(CodecError::NotImplemented(
                    "IGES hyperbola requires a finite non-zero parameter span".into(),
                ));
            }
            let (axis, major) = orthonormal_pair(hyperbola_curve.frame());
            let y_axis = axis.cross(major);
            let radius_scales = [
                hyperbola_curve.major_radius().magnitude(),
                Length::from(hyperbola_curve.minor_radius()).magnitude(),
            ];
            let start_xy = hyperbola_point(radius_scales[0], radius_scales[1], range[0])?;
            let end_xy = hyperbola_point(radius_scales[0], radius_scales[1], range[1])?;
            let [xx, yy, constant] = conic_coefficients(major_radius, minor_radius)?;
            Ok(central_conic_entity(
                2,
                [xx, yy.negated(), constant],
                [start_xy, end_xy],
                placement(center, major, y_axis)?,
            ))
        }
        SolvedCurveGeometry::Nurbs(nurbs) => encode_nurbs(ctx, nurbs, range, "NURBS"),
        SolvedCurveGeometry::Polyline(_) => {
            let nurbs = geometry.to_nurbs(range.get(), TURN_ARCS).map_err(|error| {
                CodecError::NotImplemented(format!("IGES polyline is not convertible: {error}"))
            })?;
            encode_nurbs(ctx, &nurbs, range, "POLYLINE")
        }
        SolvedCurveGeometry::Degenerate(_) => Err(CodecError::NotImplemented(
            "IGES semantic writer does not encode this curve geometry".into(),
        )),
        SolvedCurveGeometry::Composite { .. } => Err(CodecError::NotImplemented(
            "IGES semantic writer does not encode this curve geometry".into(),
        )),
        SolvedCurveGeometry::Unknown { .. } => Err(CodecError::NotImplemented(
            "IGES semantic writer does not encode this curve geometry".into(),
        )),
        SolvedCurveGeometry::Transformed(_) => Err(CodecError::NotImplemented(
            "IGES semantic writer does not encode this curve geometry".into(),
        )),
    }
}

fn encode_nurbs(
    ctx: &DecodeContext<'_>,
    nurbs: &NurbsCurve,
    range: FiniteVector<2>,
    label: &'static str,
) -> Result<Entity, CodecError> {
    let part = nurbs_over(nurbs, range)?;
    let nurbs = part.as_ref();
    let control_count = nurbs.control_points().len();
    let weights: Vec<FiniteReal> = match nurbs.weights() {
        Some(weights) => {
            if weights.iter().any(|weight| weight.get() <= 0.0) {
                return Err(CodecError::NotImplemented(
                    "IGES NURBS weights must be finite and positive".into(),
                ));
            }
            weights.into_iter().map(FiniteReal::from).collect()
        }
        None => {
            let poles = nurbs.control_points();
            poles.iter().map(|_| FiniteReal::ONE).collect()
        }
    };
    let polynomial = weights
        .first()
        .is_some_and(|first| weights.iter().all(|weight| weight == first));
    let endpoint_distance = nurbs_endpoint_distance(ctx, nurbs, polynomial, range.get())?;
    let k = control_count - 1;
    let mut parameters = format!(
        "{k},{},{PLANAR_CLAIM},{CLOSED_CLAIM},{},{}",
        nurbs.degree(),
        i32::from(polynomial),
        i32::from(nurbs.periodic())
    );
    for value in nurbs.knots().finite_knots() {
        parameters.push(',');
        parameters.push_str(&number(value));
    }
    for weight in weights {
        parameters.push(',');
        parameters.push_str(&number(weight));
    }
    for point in nurbs.control_points() {
        for value in point.coordinates() {
            parameters.push(',');
            parameters.push_str(&number(value));
        }
    }
    for value in range.finite_components() {
        parameters.push(',');
        parameters.push_str(&number(value));
    }
    parameters.push(',');
    parameters.push_str(PLANE_NORMAL_CLAIM);
    parameters.push(';');
    let status = if label == "PCURVE" {
        EntityStatus::ParameterCurve
    } else {
        EntityStatus::Independent
    };
    Ok(Entity {
        type_code: 126,
        form: 0,
        label,
        status,
        parameter_body: parameters.into_bytes(),
        extent: nurbs
            .control_points()
            .into_iter()
            .map(|point| point.coordinates().map(FiniteReal::get))
            .collect(),
        transform: None,
        restates: Vec::new(),
        spline_claims: Some(SplineClaims::Curve {
            control_points: nurbs.pole_rows().raw_points(),
            endpoint_distance,
        }),
    })
}

/// States the planarity and closure claims of each Type 126 entity and the
/// closure claims of each Type 128 entity by the rules the reader checks them
/// with, under the Global minimum resolution of the file.
fn state_spline_claims(
    ctx: &DecodeContext<'_>,
    entities: &mut [Entity],
    minimum_resolution: f64,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let sequences = directory_sequences(entities)?;
    for (entity, sequence) in entities.iter_mut().zip(sequences) {
        let Some(claims) = entity.spline_claims.take() else {
            continue;
        };
        let stated = match claims {
            SplineClaims::Curve {
                control_points,
                endpoint_distance,
            } => {
                let normal = spline_plane_tolerance(&control_points, minimum_resolution).and_then(
                    |tolerance| match classify_control_point_plane(&control_points, tolerance) {
                        ControlPointPlane::Unique(normal) => Some(normal),
                        ControlPointPlane::NonPlanar | ControlPointPlane::NoUniquePlane => None,
                    },
                );
                let closed = endpoint_distance
                    .is_some_and(|distance| distance_coincides(distance, minimum_resolution));
                let normal_fields = normal
                    .map_or([0.0; 3], |normal| [normal.x, normal.y, normal.z])
                    .into_iter()
                    .map(|value| finite(value, "NURBS plane normal component").map(number))
                    .collect::<Result<Vec<_>, _>>()?
                    .join(",");
                vec![
                    (PLANAR_CLAIM, flag(normal.is_some())),
                    (CLOSED_CLAIM, flag(closed)),
                    (PLANE_NORMAL_CLAIM, normal_fields),
                ]
            }
            SplineClaims::Surface {
                surface,
                ranges: [u_range, v_range],
            } => {
                let mut stated = Vec::new();
                for (claim, direction, fixed_axis, fixed_range, varying_range) in [
                    (
                        CLOSED_U_CLAIM,
                        "U",
                        SurfaceParameterAxis::U,
                        u_range,
                        v_range,
                    ),
                    (
                        CLOSED_V_CLAIM,
                        "V",
                        SurfaceParameterAxis::V,
                        v_range,
                        u_range,
                    ),
                ] {
                    let closed = match surface_boundary_is_closed(
                        cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                        &surface,
                        fixed_axis,
                        fixed_range,
                        varying_range,
                        minimum_resolution,
                    )? {
                        Some(closed) => closed,
                        None => {
                            let sampled = nurbs_surface_boundaries_meet_at_samples(
                                ctx,
                                &surface,
                                fixed_axis,
                                fixed_range,
                                varying_range,
                                minimum_resolution,
                            )?;
                            let (closed, code, basis) =
                                undecided_closure(sampled, &surface, fixed_axis);
                            losses.push(code.note(format!(
                                "IGES Type 128 entity at Directory Entry {sequence}: the \
                                 boundary controls do not decide the {direction}-closed flag; \
                                 it is stated {} {basis}",
                                if closed { "closed" } else { "open" }
                            )));
                            closed
                        }
                    };
                    stated.push((claim, flag(closed)));
                }
                stated
            }
        };
        let mut body = std::str::from_utf8(&entity.parameter_body)
            .map_err(|_| {
                CodecError::malformed(format_args!(
                    "IGES Type {} parameters are not ASCII",
                    entity.type_code
                ))
            })?
            .to_owned();
        for (claim, value) in stated {
            if body.matches(claim).count() != 1 {
                return Err(CodecError::malformed(format_args!(
                    "IGES Type {} parameters do not hold each spline claim once",
                    entity.type_code
                )));
            }
            body = body.replacen(claim, &value, 1);
        }
        entity.parameter_body = body.into_bytes();
    }
    let claim_left = |entity: &Entity| {
        [
            PLANAR_CLAIM,
            CLOSED_CLAIM,
            PLANE_NORMAL_CLAIM,
            CLOSED_U_CLAIM,
            CLOSED_V_CLAIM,
        ]
        .iter()
        .any(|claim| {
            entity
                .parameter_body
                .windows(claim.len())
                .any(|window| window == claim.as_bytes())
        })
    };
    if entities.iter().any(claim_left) {
        return Err(CodecError::Malformed(
            "an IGES entity holds a spline claim the writer did not state".into(),
        ));
    }
    Ok(())
}

/// The distance between the ends of the parameter `range` that a Type 126
/// entity states, on the curve that the reader builds from that entity:
/// without weights when they are equal, and without periodic wrapping.
/// `None` where either end is not finite.
fn nurbs_endpoint_distance(
    ctx: &DecodeContext<'_>,
    nurbs: &NurbsCurve,
    polynomial: bool,
    range: [f64; 2],
) -> Result<Option<f64>, CodecError> {
    let nurbs = NurbsCurve::from_checked_lanes(
        nurbs.degree(),
        nurbs.knots().clone(),
        nurbs.control_points(),
        if polynomial { None } else { nurbs.weights() },
        false,
    )
    .map_err(|error| CodecError::malformed(format_args!("IGES NURBS: {error}")))?;
    let nurbs = &nurbs;
    let Some(start) = finite_or_refusal(cadmpeg_ir::eval::decode::nurbs_curve_point_at(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
        nurbs,
        range[0],
    ))?
    else {
        return Ok(None);
    };
    let Some(end) = finite_or_refusal(cadmpeg_ir::eval::decode::nurbs_curve_point_at(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
        nurbs,
        range[1],
    ))?
    else {
        return Ok(None);
    };
    Ok(Some(start.distance(end.get())))
}

fn flatten_curve(geometry: &SolvedCurveGeometry) -> Result<CurveGeometry, CodecError> {
    if let Some(flattened) = geometry.flattened() {
        return Ok(CurveGeometry::Solved(flattened.into_owned()));
    }
    Err(match geometry.unplaced() {
        SolvedCurveGeometry::Line(_)
        | SolvedCurveGeometry::Circle(_)
        | SolvedCurveGeometry::Ellipse(_)
        | SolvedCurveGeometry::Parabola(_)
        | SolvedCurveGeometry::Hyperbola(_) => CodecError::NotImplemented(
            "IGES semantic writer only applies proper-rigid transforms with a finite image to \
             analytic curves"
                .into(),
        ),
        SolvedCurveGeometry::Nurbs(_)
        | SolvedCurveGeometry::Polyline(_)
        | SolvedCurveGeometry::Degenerate(_) => {
            CodecError::malformed("transformed curve point has a non-finite coordinate")
        }
        basis @ (SolvedCurveGeometry::Composite { .. }
        | SolvedCurveGeometry::Unknown { .. }
        | SolvedCurveGeometry::Transformed(_)) => CodecError::NotImplemented(format!(
            "IGES semantic writer cannot flatten curve geometry {basis:?}"
        )),
    })
}

/// The axis of `frame` at unit length, and the reference minus its component
/// along that axis, divided by its length.
///
/// IGES reads a Type 124 matrix at its printed precision of 17 significant
/// digits, which is finer than the `1e-9` unit-length and perpendicularity
/// tolerance of the frame. The projected reference has a length within about
/// `2e-9` of one, so the division is by a finite nonzero length, and the two
/// results are unit length and perpendicular to rounding.
fn orthonormal_pair(frame: &OrthonormalFrame3) -> (Vector3, Vector3) {
    let primary = *frame.axis().to_unit_length().as_raw();
    let reference = *frame.reference().as_raw();
    let projected = reference - primary.scale(primary.dot(reference));
    let length = projected.norm();
    (
        primary,
        Vector3::new(
            projected.x / length,
            projected.y / length,
            projected.z / length,
        ),
    )
}

/// The Type 124 matrix of a right-handed frame placed at `origin`: the x axis
/// divided by its length, the y axis minus its component along x divided by
/// its length, and their cross product divided by its length.
///
/// Every caller passes perpendicular directions of unit length to rounding,
/// one of them a cross product, so each length is within rounding of one. The
/// divisions give the unit columns that a reader checks at the printed
/// precision of 17 significant digits.
fn placement(origin: Point3, x_axis: Vector3, y_axis: Vector3) -> Result<Placement, CodecError> {
    let origin = admitted_point(origin, "placement origin")?.coordinates();
    let divided = |vector: Vector3| {
        let length = vector.norm();
        Vector3::new(vector.x / length, vector.y / length, vector.z / length)
    };
    let x_axis = divided(x_axis);
    let y_axis = divided(y_axis - x_axis.scale(x_axis.dot(y_axis)));
    let z_axis = divided(x_axis.cross(y_axis));
    let column = |axis: Vector3, field: &str| {
        cadmpeg_ir::scalar::FiniteVector3::new(axis)
            .map(cadmpeg_ir::scalar::FiniteVector3::components)
            .ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "IGES writer computed the non-finite placement {field} {axis:?}, which \
                     IGES cannot state"
                ))
            })
    };
    let [x_axis, y_axis, z_axis] = [
        column(x_axis, "x axis")?,
        column(y_axis, "y axis")?,
        column(z_axis, "z axis")?,
    ];
    Ok(Placement {
        rows: std::array::from_fn(|row| [x_axis[row], y_axis[row], z_axis[row], origin[row]]),
        reflected: false,
    })
}

fn rigid_placement(transform: cadmpeg_ir::transform::Transform) -> Option<Placement> {
    const EPS_RIGID_PLACEMENT: f64 = 1.0e-9;
    let reflected = transform.rigid_mirrored(EPS_RIGID_PLACEMENT)?;
    let raw = transform.affine_rows();
    let mut rows = [[FiniteReal::ZERO; 4]; 3];
    for (dst, src) in rows.iter_mut().zip(raw) {
        for (slot, value) in dst.iter_mut().zip(src) {
            *slot = FiniteReal::new(value)?;
        }
    }
    Some(Placement { rows, reflected })
}

fn validate_arc_sweep(range: [f64; 2]) -> Result<(), CodecError> {
    let sweep = range[1] - range[0];
    if !(0.0..=TAU + ANGULAR_TOLERANCE).contains(&sweep) || sweep == 0.0 {
        return Err(CodecError::NotImplemented(
            "IGES conic writer requires a non-zero ordered span no larger than one revolution"
                .into(),
        ));
    }
    Ok(())
}

fn is_full_arc(span: Option<&CurveSpan>) -> bool {
    span.is_none_or(|span| span.start == span.end)
}

fn parabola_point(focal_distance: f64, parameter: f64) -> Result<[FiniteReal; 2], CodecError> {
    let point = [
        FiniteReal::new(-2.0 * focal_distance * parameter),
        FiniteReal::new(focal_distance * parameter * parameter),
    ];
    let [Some(x), Some(y)] = point else {
        return Err(CodecError::NotImplemented(
            "IGES parabola endpoint is non-finite".into(),
        ));
    };
    Ok([x, y])
}

fn hyperbola_point(
    major_radius: FiniteReal,
    minor_radius: FiniteReal,
    parameter: f64,
) -> Result<[FiniteReal; 2], CodecError> {
    (|| {
        let parameter = FiniteReal::new(parameter)?;
        let (_, major_cosh) = cadmpeg_ir::scalar::scaled_sinh_cosh(major_radius, parameter).ok()?;
        let minor_sinh = match cadmpeg_ir::scalar::scaled_sinh_cosh(minor_radius, parameter) {
            Ok((sinh, _)) => Some(sinh),
            Err((sinh, _)) => FiniteReal::new(sinh),
        }?;
        Some([major_cosh, minor_sinh])
    })()
    .ok_or_else(|| CodecError::NotImplemented("IGES hyperbola endpoint is non-finite".into()))
}

fn nurbs_domain(nurbs: &NurbsCurve) -> Result<[FiniteReal; 2], CodecError> {
    let degree = usize::try_from(nurbs.degree())
        .map_err(|_| CodecError::Malformed("IGES NURBS degree overflows usize".into()))?;
    let end = nurbs.control_points().len();
    let knots = nurbs.knots().finite_knots().collect::<Vec<_>>();
    Ok([knots[degree], knots[end]])
}

fn admitted_point(point: Point3, label: &str) -> Result<FinitePoint3, CodecError> {
    FinitePoint3::new(point).ok_or_else(|| non_finite_point(label))
}

fn non_finite_point(label: &str) -> CodecError {
    CodecError::malformed(format_args!(
        "IGES point {label} has non-finite coordinates"
    ))
}

/// The extent of an entity whose parameters are pointers, flags, counts,
/// names, colours, directions, angles, radii or matrix terms only.
const NO_COORDINATES: Vec<[f64; 3]> = Vec::new();

#[derive(Clone)]
struct Entity {
    type_code: u32,
    form: i64,
    label: &'static str,
    status: EntityStatus,
    parameter_body: Vec<u8>,
    /// Points in the definition space of the entity whose hull holds it, for
    /// the Global maximum coordinate. [`NO_COORDINATES`] for an entity that
    /// states none.
    extent: Vec<[f64; 3]>,
    transform: Option<Placement>,
    restates: Vec<String>,
    /// What the planarity and closure claims of a Type 126 or Type 128
    /// entity rest on, until [`state_spline_claims`] states them.
    spline_claims: Option<SplineClaims>,
}

#[derive(Clone)]
enum SplineClaims {
    /// The control points and the active-range endpoint distance of a Type
    /// 126 entity, for its `PROP1`, `PROP2` and plane normal.
    Curve {
        control_points: Vec<Point3>,
        endpoint_distance: Option<f64>,
    },
    /// The surface that the reader builds from a Type 128 entity and its
    /// stated `[u, v]` ranges, for `PROP1` and `PROP2`.
    Surface {
        surface: NurbsSurface,
        ranges: [[f64; 2]; 2],
    },
}

const PLANAR_CLAIM: &str = "@PLANAR@";
const CLOSED_CLAIM: &str = "@CLOSED@";
const PLANE_NORMAL_CLAIM: &str = "@NORMAL@";
const CLOSED_U_CLAIM: &str = "@CLOSED-U@";
const CLOSED_V_CLAIM: &str = "@CLOSED-V@";

/// The Type 128 closure flag across `fixed_axis` where the boundary controls
/// do not decide it: the three boundary samples where one parts or each has
/// a finite point, else the periodic flag of `surface` along `fixed_axis`.
fn undecided_closure(
    sampled: Option<bool>,
    surface: &NurbsSurface,
    fixed_axis: SurfaceParameterAxis,
) -> (bool, IgesLossCode, &'static str) {
    let periodic = match fixed_axis {
        SurfaceParameterAxis::U => surface.u_periodic(),
        SurfaceParameterAxis::V => surface.v_periodic(),
    };
    match sampled {
        Some(closed) => (
            closed,
            IgesLossCode::WriterSplineClaimSampled,
            "from three boundary samples within the Global minimum resolution",
        ),
        None => (
            periodic,
            IgesLossCode::WriterSplineClaimAssumed,
            "from the periodic flag: a boundary sample has no evaluated finite point",
        ),
    }
}

fn flag(value: bool) -> String {
    String::from(if value { "1" } else { "0" })
}

impl Entity {
    fn parameter_text(&self) -> Vec<u8> {
        let mut text = format!("{},", self.type_code).into_bytes();
        text.extend_from_slice(&self.parameter_body);
        text
    }
}

fn restate(entities: &mut [Entity], id: &str) {
    for entity in entities {
        if entity.restates.is_empty() {
            entity.restates.push(id.to_owned());
        }
    }
}

fn transform_entity(placement: Placement) -> Entity {
    let parameters = placement
        .rows
        .iter()
        .flatten()
        .map(|value| number(*value))
        .collect::<Vec<_>>()
        .join(",");
    Entity {
        type_code: 124,
        form: i64::from(placement.reflected),
        label: "XFORM",
        status: EntityStatus::Independent,
        parameter_body: format!("{parameters};").into_bytes(),
        extent: NO_COORDINATES,
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    }
}

fn encode_file(
    entities: &[Entity],
    presentations: &BTreeMap<usize, Presentation>,
    version: crate::IgesVersion,
    minimum_resolution: f64,
    restated: &source_global::GlobalRestatement,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<u8>, CodecError> {
    let generation_timestamp = generation_timestamp(SystemTime::now(), version)?;
    let maximum_coordinate = generated_maximum_coordinate(entities);
    let global = generated_global(
        version,
        &generation_timestamp,
        finite(minimum_resolution, "Global minimum resolution")?,
        finite(maximum_coordinate, "Global maximum coordinate")?,
        restated,
        losses,
    );
    let sequences = directory_sequences(entities)?;
    let records =
        entities
            .iter()
            .zip(&sequences)
            .enumerate()
            .flat_map(|(index, (entity, sequence))| {
                let transform = entity.transform.map(transform_entity);
                let transform_sequence = transform.as_ref().map_or(0, |_| sequence - 2);
                transform
                    .map(|transform| (Cow::Owned(transform), 0, None))
                    .into_iter()
                    .chain([(
                        Cow::Borrowed(entity),
                        transform_sequence,
                        presentations.get(&index),
                    )])
            });
    let mut cards = CardWriter::new(|fault| CodecError::NotImplemented(format!("IGES {fault}")));
    cards.start_line(b"Generated by cadmpeg")?;
    cards.global(&global)?;
    for (entity, transform_sequence, presentation) in records {
        let parameter_start = cards.next_parameter();
        cards.parameters(&entity.parameter_text(), cards.next_directory())?;
        let parameter_count = cards.next_parameter() - parameter_start;
        let color_number = match presentation.map(|presentation| presentation.color) {
            None | Some(DirectoryColor::Standard(0)) => 0,
            Some(DirectoryColor::Standard(number)) => number,
            Some(DirectoryColor::Custom(_)) => {
                return Err(CodecError::NotImplemented(
                    "IGES color definition was not emitted".into(),
                ));
            }
            Some(DirectoryColor::Definition(entity_index)) => {
                let sequence = sequences.get(entity_index).ok_or_else(|| {
                    CodecError::NotImplemented(
                        "IGES color definition reference is outside emitted entities".into(),
                    )
                })?;
                -i64::from(*sequence)
            }
        };
        let entity_type = integer_field(i64::from(entity.type_code))?;
        let zero = integer_field(0)?;
        let status = match presentation.and_then(|presentation| presentation.visible) {
            Some(false) => render_field(format!("01{}", &entity.status.as_field()[2..]).as_bytes()),
            _ => render_field(entity.status.as_field().as_bytes()),
        }?;
        let label = presentation
            .and_then(|presentation| presentation.label.as_deref())
            .unwrap_or(entity.label);
        cards.directory(&[
            entity_type,
            integer_field(i64::from(parameter_start))?,
            zero,
            integer_field(generated_line_font(version, entity.type_code, entity.form))?,
            zero,
            zero,
            integer_field(i64::from(transform_sequence))?,
            zero,
            status,
            entity_type,
            zero,
            integer_field(color_number)?,
            integer_field(i64::from(parameter_count))?,
            integer_field(entity.form)?,
            render_field(&[])?,
            render_field(&[])?,
            render_field(label.as_bytes())?,
            zero,
        ])?;
    }
    cards.finish()
}

fn generated_line_font(version: crate::IgesVersion, entity_type: u32, form: i64) -> i64 {
    if version != crate::IgesVersion::V4_0 {
        return 0;
    }
    match entity_type {
        106 => i64::from(!matches!(form, 1..=3)),
        116 | 124 => 0,
        100 | 102 | 104 | 108 | 110 | 112 | 114 | 118 | 120 | 122 | 126 | 128 | 130 | 140 | 142
        | 144 | 308 | 408 => 1,
        _ => 0,
    }
}

/// Renders one IGES global Hollerith field.
///
/// Each caller passes an ASCII writer constant, an empty string, or the
/// generated timestamp, which holds digits and one period. The byte count of
/// each is therefore the character count that the Hollerith prefix states.
fn global_hollerith(value: &str) -> String {
    format!("{}H{value}", value.len())
}

fn generated_global(
    version: crate::IgesVersion,
    generation_timestamp: &str,
    minimum_resolution: FiniteReal,
    maximum_coordinate: FiniteReal,
    restated: &source_global::GlobalRestatement,
    losses: &mut Vec<LossNote>,
) -> Vec<u8> {
    let mut fields = vec![
        "1H,".to_owned(),
        "1H;".to_owned(),
        global_hollerith(WRITER_SENDER_PRODUCT),
        global_hollerith(WRITER_NATIVE_FILE_NAME),
        global_hollerith(WRITER_NATIVE_SYSTEM_ID),
        global_hollerith(WRITER_PREPROCESSOR_VERSION),
        WRITER_INTEGER_REPRESENTATION_BITS.to_string(),
        WRITER_SINGLE_PRECISION_MAGNITUDE.to_string(),
        WRITER_SINGLE_PRECISION_SIGNIFICANCE.to_string(),
        WRITER_DOUBLE_PRECISION_MAGNITUDE.to_string(),
        WRITER_DOUBLE_PRECISION_SIGNIFICANCE.to_string(),
        global_hollerith(match version {
            crate::IgesVersion::V4_0 => WRITER_SENDER_PRODUCT,
            crate::IgesVersion::V5_0
            | crate::IgesVersion::V5_1
            | crate::IgesVersion::V5_2
            | crate::IgesVersion::V5_3 => "",
        }),
        WRITER_MODEL_SPACE_SCALE.to_owned(),
        WRITER_UNITS_FLAG.to_string(),
        global_hollerith(WRITER_UNITS_NAME),
        WRITER_MAXIMUM_LINE_WEIGHT_GRADATIONS.to_string(),
        WRITER_MAXIMUM_LINE_WIDTH.to_owned(),
        global_hollerith(generation_timestamp),
        number(minimum_resolution),
        number(maximum_coordinate),
        global_hollerith(WRITER_AUTHOR_NAME),
        global_hollerith(WRITER_AUTHOR_ORGANIZATION),
        version.global_flag().to_string(),
        WRITER_DRAFTING_STANDARD_FLAG.to_string(),
    ];
    let table = crate::version::VersionFlag::from_write_version(version).global_table();
    while fields.len() < table.global_field_count() {
        fields.push(global_hollerith(""));
    }
    for (number, text) in restated.fields() {
        if let Some(field) = number
            .checked_sub(1)
            .and_then(|index| fields.get_mut(index))
        {
            text.clone_into(field);
        }
    }
    losses.extend(restated.losses(&fields));
    let mut global = fields.join(",");
    global.push(';');
    global.into_bytes()
}

fn generated_maximum_coordinate(entities: &[Entity]) -> f64 {
    entities
        .iter()
        .flat_map(|entity| {
            entity.extent.iter().flat_map(|point| {
                entity.transform.map_or(*point, |placement| {
                    placement.rows.map(|row| {
                        row[0].get() * point[0]
                            + row[1].get() * point[1]
                            + row[2].get() * point[2]
                            + row[3].get()
                    })
                })
            })
        })
        .map(f64::abs)
        .filter(|value| value.is_finite())
        .fold(0.0_f64, f64::max)
}

/// The box of the circle of an arc about the origin of its definition space.
fn arc_extent([x, y]: [f64; 2]) -> Vec<[f64; 3]> {
    let radius = x.hypot(y);
    box_corners([-radius, radius], [-radius, radius])
}

/// The box of a conic arc. Each coordinate is largest at an end, at the origin
/// or, for an ellipse, at a semi-axis.
fn conic_extent([a, c, f]: [f64; 3], [[x1, y1], [x2, y2]]: [[f64; 2]; 2]) -> Vec<[f64; 3]> {
    let [width, height] = if a * c > 0.0 {
        [(-f / a).sqrt(), (-f / c).sqrt()]
    } else {
        [0.0, 0.0]
    };
    let range = |of: [f64; 5]| {
        [
            of.into_iter().fold(0.0, f64::min),
            of.into_iter().fold(0.0, f64::max),
        ]
    };
    box_corners(
        range([x1, x2, width, -width, 0.0]),
        range([y1, y2, height, -height, 0.0]),
    )
}

fn box_corners(across: [f64; 2], up: [f64; 2]) -> Vec<[f64; 3]> {
    across
        .into_iter()
        .flat_map(|x| up.map(|y| [x, y, 0.0]))
        .collect()
}

fn generation_timestamp(
    now: SystemTime,
    version: crate::IgesVersion,
) -> Result<String, CodecError> {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_err(|_| CodecError::Malformed("IGES generation time precedes 1970".into()))?
        .as_secs();
    let days = i64::try_from(seconds / 86_400)
        .map_err(|_| CodecError::Malformed("IGES generation time is out of range".into()))?;
    let seconds_of_day = seconds % 86_400;
    let (year, month, day) = civil_date_from_unix_days(days);
    let hour = seconds_of_day / 3_600;
    let minute = seconds_of_day % 3_600 / 60;
    let second = seconds_of_day % 60;
    if !(0..=9999).contains(&year) {
        return Err(CodecError::Malformed(
            "IGES generation year is outside the four-digit timestamp range".into(),
        ));
    }
    let year = match version {
        crate::IgesVersion::V4_0 | crate::IgesVersion::V5_0 => year % 100,
        crate::IgesVersion::V5_1 | crate::IgesVersion::V5_2 | crate::IgesVersion::V5_3 => year,
    };
    let width = match version {
        crate::IgesVersion::V4_0 | crate::IgesVersion::V5_0 => 2,
        crate::IgesVersion::V5_1 | crate::IgesVersion::V5_2 | crate::IgesVersion::V5_3 => 4,
    };
    Ok(format!(
        "{year:0width$}{month:02}{day:02}.{hour:02}{minute:02}{second:02}"
    ))
}

fn civil_date_from_unix_days(days: i64) -> (i64, i64, i64) {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    (year, month, day)
}

fn number(value: FiniteReal) -> String {
    let value = value.get();
    if value == 0.0 {
        "0".into()
    } else {
        format!("{value:.16e}").replace('e', "D")
    }
}

fn finite(value: f64, field: &str) -> Result<FiniteReal, CodecError> {
    FiniteReal::new(value).ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES writer computed the non-finite {field} {value}, which IGES cannot state"
        ))
    })
}

#[cfg(test)]
mod tests;

mod ownership;
mod records;
