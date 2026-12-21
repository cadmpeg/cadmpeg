// SPDX-License-Identifier: Apache-2.0
//! Bounded IGES Fixed ASCII writing.
//!
//! An unchanged decode with a verified document baseline replays its retained
//! source image byte for byte. Otherwise the semantic writer emits the current
//! supported neutral profile and refuses unsupported models or native records.

use crate::entities::affine_parameter_map;
use crate::entities::curve_conversion::ANGULAR_TOLERANCE;
use crate::entities::geometry::{
    classify_control_point_plane, curve_is_line, spline_endpoints_coincide, spline_plane_tolerance,
    ControlPointPlane,
};
use crate::entities::surfaces::surface_boundary_is_closed;
use crate::loss::IgesLossCode;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::write::edge_ranges::open_edge_ranges;
use cadmpeg_ir::codec::write::{
    output_empty, record_invalid, ArenaCoverage, ArenaDisposition, ArenaDispositions, ExportBody,
    NativeDispositions, WritePath,
};
use cadmpeg_ir::eval::finite_or_refusal;
use cadmpeg_ir::eval::model_surface_point;
use cadmpeg_ir::eval::EvaluationFailure;
use cadmpeg_ir::geometry::legacy_cache::FitTolerance;
use cadmpeg_ir::geometry::nurbs::{
    NurbsCurve, NurbsError, NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes, SurfaceParameterAxis,
};
use cadmpeg_ir::geometry::pcurve::{Pcurve, PcurveGeometry};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::sampled::{GeometryLayoutError, PolylineCurve};
use cadmpeg_ir::geometry::{
    CurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{BodyId, CoedgeId, CurveId, FaceId, PointId, ShellId, SurfaceId, VertexId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::{
    export::{CensusBasis, EntityCensus},
    loss::LossNote,
};
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::schema::EntityKind;
use cadmpeg_ir::topology::{
    BodyKind, Coedge, Color, Edge, FaceBoundary, IncreasingParameterInterval, Loop,
    LoopBoundaryRole, PcurveUse, Region, Sense,
};
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::{FinitePoint2, FiniteVector, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::CadIr;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::f64::consts::TAU;
use std::fmt::Write as _;
use std::time::{SystemTime, UNIX_EPOCH};

use records::{ModelRecords, TopologyIndex};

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
}

impl EntityStatus {
    const fn is_physically_dependent(self) -> bool {
        matches!(
            self,
            Self::PhysicallyDependent
                | Self::BothDependent
                | Self::PhysicallyDependentEdgeList
                | Self::ParameterCurve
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

/// States that `value` holds ASCII bytes only.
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
    100, 102, 104, 108, 110, 116, 120, 122, 123, 124, 126, 128, 141, 142, 143, 144, 186, 190, 192,
    194, 196, 198, 314, 406, 502, 504, 508, 510, 514,
];

mod covered_uses;
mod degrade;
mod dispositions;
use degrade::{named, naming, Unwritten};
mod exact;
mod placed_pcurves;
mod placement;
mod rational_support;
mod shell_groups;
mod source_global;
mod subset_carriers;
pub(crate) mod target;
mod turn_cut;
mod unbounded_uses;
mod unjoined;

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
                basis: CensusBasis::TargetRecords,
                counts: cadmpeg_ir::CensusKey::count_map(counts),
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

/// What [`synthesize`] does with each model arena.
///
/// Arenas IGES has no place for are `Omitted`: the file is written without
/// them, and the export wrapper charges each non-empty one. Procedural curves
/// are `Dropped` because only their solved carriers are written and
/// `procedural_reduction_losses` charges for their definitions. Topology and
/// geometry go through the B-rep, trimmed-sheet or free-geometry entity graph.
/// `points`, `curves`, `surfaces`, `edges` and `vertices` are `Reported` because
/// `WriterSupportGeometryNotRepresented`, `WriterSupportEdgeNotRepresented` and
/// `WriterFreeGeometryOmitted` account for withheld support geometry, support edges
/// and free points or vertices, respectively; `procedural_surfaces` is `Reported`
/// because `ProceduralReduced` accounts for definitions reduced to solved carriers.
/// `appearances` and `appearance_bindings` are `Reported` because
/// `WriterAppearanceNotRepresented` names each record the file does not state.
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
        product_definitions: Omitted,
        occurrences: Omitted,
        drawings: Omitted,
        tessellations: Omitted,
        point_clouds: Omitted,
        appearances: Reported,
        appearance_bindings: Reported,
        attributes: Omitted,
        pmi: Omitted,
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

fn counts_for_ir(ir: &CadIr) -> BTreeMap<String, usize> {
    let mut counts = BTreeMap::new();
    if let Some(namespace) = ir.native.namespace("iges") {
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
    /// The entities the file holds, each with the neutral records it states.
    entities: Vec<Entity>,
    /// The colour and blank status the Directory entry of each entity that
    /// carries a body or a face, or of a Type 314 that states a source
    /// colour number, states, by entity index.
    presented: BTreeMap<usize, dispositions::Presented>,
    /// The document body that each sheet body the writer splits from it
    /// restates, by the id of the sheet body.
    split_bodies: BTreeMap<BodyId, BodyId>,
    losses: Vec<LossNote>,
}

impl Synthesis {
    /// The document body that written body `body` states.
    fn source_body<'a>(&'a self, body: &'a BodyId) -> &'a BodyId {
        self.split_bodies.get(body).unwrap_or(body)
    }
}

/// The Directory display fields of an entity that carries a body or a face.
struct Presentation {
    label: Option<String>,
    name: Option<String>,
    color: DirectoryColor,
    /// The text and the restated source of the Type 314 the colour is
    /// written as, when the colour is a source colour definition.
    color_definition: Option<ColorDefinition>,
    visible: Option<bool>,
    /// The body whose colour and blank status the entry states.
    body: Option<BodyId>,
    /// The face whose colour the entry states.
    face: Option<FaceId>,
}

/// The source Type 314 a colour is bound to.
struct ColorDefinition {
    /// The name the written Type 314 states.
    name: Option<String>,
    /// The appearance of the source Type 314, when the written Type 314
    /// states its colour and its name.
    restates: Option<String>,
    /// The percentages and the Directory colour number of the restated
    /// source Type 314, when its colour definition record states the colour.
    source: Option<SourceColor>,
}

/// What a restated source Type 314 states of the colour it defines.
struct SourceColor {
    /// The red, green, and blue percentages the source record states.
    percents: [f64; 3],
    /// The standard Directory colour number the source record states.
    number: Option<i64>,
}

#[derive(Clone, Copy)]
enum DirectoryColor {
    Standard(i64),
    Custom(Color),
    Definition(usize),
}

fn body_presentation(ir: &CadIr, body: &cadmpeg_ir::topology::Body) -> Presentation {
    let name = body.name.as_deref().filter(|name| writable_name(name));
    let label = name.filter(|name| name.len() <= 8 && name.trim() == *name);
    let (color, color_definition) =
        directory_color(ir, &AppearanceTarget::Body(body.id.clone()), body.color);
    Presentation {
        label: label.map(str::to_owned),
        name: name.map(str::to_owned),
        color,
        color_definition,
        visible: body.visible,
        body: Some(body.id.clone()),
        face: None,
    }
}

/// The Directory colour and the name of a face, on the Type 510 that writes
/// it, as [`body_presentation`] states them for a body.
fn face_presentation(ir: &CadIr, face: &cadmpeg_ir::topology::Face) -> Presentation {
    let (color, color_definition) =
        directory_color(ir, &AppearanceTarget::Face(face.id.clone()), face.color);
    let name = face.name.as_deref().filter(|name| writable_name(name));
    let label = name.filter(|name| name.len() <= 8 && name.trim() == *name);
    Presentation {
        label: label.map(str::to_owned),
        name: name.map(str::to_owned),
        color,
        color_definition,
        visible: None,
        body: None,
        face: Some(face.id.clone()),
    }
}

/// The body presentation of the Type 143 or 144 that writes `face` of
/// `body`: its one Directory colour states the colour of the face and of the
/// sheet body that a decode generates for it, so it states the face colour
/// where the face has one.
fn trimmed_face_presentation(
    ir: &CadIr,
    body: &cadmpeg_ir::topology::Body,
    face: &cadmpeg_ir::topology::Face,
) -> Presentation {
    let mut presentation = body_presentation(ir, body);
    if face.color.is_some() {
        let (color, color_definition) =
            directory_color(ir, &AppearanceTarget::Face(face.id.clone()), face.color);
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
    ir: &CadIr,
    target: &AppearanceTarget,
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
    let definition = bound_color_definition(ir, target, color);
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
    ir: &CadIr,
    target: &AppearanceTarget,
    color: Color,
) -> Option<ColorDefinition> {
    let appearance = ir
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| binding.target.path.is_none() && binding.target.entity == *target)
        .filter_map(|binding| {
            ir.model
                .appearances
                .iter()
                .find(|appearance| appearance.id == binding.appearance)
        })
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
            .then(|| source_color(ir, appearance.id.as_str(), color))
            .flatten(),
    })
}

/// The percentages and the standard Directory colour number of the source
/// Type 314 whose appearance is `appearance`, when its colour definition
/// record states the red, green, and blue of `color`.
fn source_color(ir: &CadIr, appearance: &str, color: Color) -> Option<SourceColor> {
    let sequence = dispositions::color_definition_sequence(appearance)?;
    let id = format!("iges:presentation:color#D{sequence}");
    let record = ir
        .native
        .namespace("iges")?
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
    let scaled = component * 100.0;
    (0..17)
        .filter_map(|digits| format!("{scaled:.digits$e}").parse::<f64>().ok())
        .find(|percent| percent / 100.0 == component)
        .unwrap_or(scaled)
}

/// Whether the name field of a Type 314 can state `name`.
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
    let expanded_count = entities
        .iter()
        .try_fold(0_usize, |count, entity| {
            count.checked_add(usize::from(entity.transform.is_some()) + 1)
        })
        .ok_or_else(|| CodecError::NotImplemented("IGES directory count overflows".into()))?;
    let mut next_sequence = u32::try_from(expanded_count)
        .ok()
        .and_then(|count| count.checked_mul(2))
        .and_then(|count| count.checked_add(1))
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

fn synthesize(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    version: crate::IgesVersion,
) -> Result<Synthesis, Unwritten> {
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
    // IGES holds no cage, so a cage body is not written either (§5.6); the
    // `subds` coverage charges the cage.
    let cageless = cadmpeg_ir::codec::write::without_cage_bodies(ir);
    let ir = cageless.as_ref().unwrap_or(ir);
    let (complete, partial_losses) = match cadmpeg_ir::codec::write::without_partial_topology(
        ir,
        "IGES",
        "it is written as shells in no manifold solid",
    )? {
        Some((complete, losses)) => (Some(complete), losses),
        None => (None, Vec::new()),
    };
    let ir = complete.as_ref().unwrap_or(ir);
    let lowering = cadmpeg_ir::codec::write::subset_lowering::lower_subset_curves(ir, |curve| {
        curve
            .geometry
            .solved()
            .is_none_or(|solved| flatten_curve(solved).is_err())
    });
    if let Some(subset) = lowering.unlowered.into_iter().next() {
        return Err(naming(subset.curve.as_str())(subset.error));
    }
    let subset_bounded = subset_carriers::bound_subset_carriers(lowering.ir.as_ref());
    let resolved = placement::resolve_placed_surfaces(subset_bounded.as_ref());
    let mut range_losses = Vec::new();
    let ranged = state_open_edge_ranges(ctx, resolved.as_ref(), &mut range_losses)?;
    let ranged = covered_uses::covered_pcurve_uses(ranged.as_ref());
    let brep = has_brep_topology(ranged.as_ref());
    let dissimilar = placement::dissimilar_supports(ranged.as_ref());
    let reversed = reversed_torus_supports(ranged.as_ref());
    let admitted =
        |surface: &str| !brep || dissimilar.contains(surface) || reversed.contains(surface);
    let stated = exact::state_pcurves(ctx, ranged.as_ref(), admitted)?;
    let (restated, omitted_pcurves, seam_cuts) =
        rational_support::rational_analytic_supports(ctx, stated.as_ref(), admitted)?;
    let (bounded, unbounded_losses) = if brep {
        unbounded_uses::omit_unbounded_uses(restated.as_ref())
    } else {
        (Cow::Borrowed(restated.as_ref()), Vec::new())
    };
    let (placed, placement_losses) = placement::placed_bodies(ctx, bounded.as_ref())?;
    let forward = exact::forward_normals(placed.as_ref());
    let oriented = if brep {
        Cow::Borrowed(forward.as_ref())
    } else {
        exact::forward_supports(forward.as_ref())
    };
    let ir = oriented.as_ref();
    let index = TopologyIndex::new(ir);
    reject_unsupported_model(ir)?;
    reject_owned_wire_topology(ir)?;
    let unbounded_analytic = validate_analytic_surface_context(ir)?;
    let mut losses = partial_losses;
    losses.extend(metadata_losses);
    losses.extend(range_losses);
    losses.extend(omitted_pcurves);
    losses.extend(unbounded_losses);
    losses.extend(placement_losses);
    losses.extend(unbounded_analytic);
    losses.extend(procedural_reduction_losses(ir)?);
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
    if has_brep_topology(ir) || has_trimmed_sheet_topology(ir) {
        let ignored = ignored_carrier_geometry(ctx, ir)?;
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
    }
    let mut presentations = BTreeMap::new();

    let mut entities = if has_brep_topology(ir) {
        brep_entities(
            ctx,
            validate_brep_topology(ctx, &index, version, &mut losses)?,
            &mut presentations,
            &mut losses,
        )?
    } else if has_trimmed_sheet_topology(ir) {
        topology_entities(
            ctx,
            validate_trimmed_sheet_topology(ctx, &index, version, &mut losses)?,
            &seam_cuts,
            &mut presentations,
            &mut losses,
        )?
    } else {
        // This branch writes edges, curves, surfaces and points only. A body
        // other than the decoder's free-geometry wrapper has nothing here that
        // carries it.
        if let Some(body) = ir
            .geometry
            .bodies
            .iter()
            .find(|body| !is_decoder_free_geometry_body(body))
        {
            return Err(naming(body.id.as_str())(CodecError::NotImplemented(
                format!(
                    "IGES semantic writer does not encode faceless body {}",
                    body.id
                ),
            )));
        }
        let ownership = ownership::SourceOwnership::build(ir);
        let mut entities = Vec::new();
        let mut consumed_points = std::collections::BTreeSet::new();
        let mut consumed_curves = BTreeSet::<String>::new();
        let unbounded = unbounded_analytic_surfaces(ir);
        let mut surfaces = ir
            .geometry
            .surfaces
            .iter()
            .filter(|surface| !unbounded.contains(surface.id.as_str()))
            .collect::<Vec<_>>();
        surfaces.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        for surface in surfaces {
            write_free_record(
                &mut entities,
                &mut losses,
                "surface",
                surface.id.as_str(),
                |entities, losses| {
                    append_surface_entities(
                        ctx, entities, ir, surface, version, &ownership, losses,
                    )?;
                    Ok(())
                },
            )?;
        }
        mark_native_construction_curves(
            ir,
            ir.geometry
                .surfaces
                .iter()
                .filter(|surface| ownership.surface_status(surface).is_some()),
            &mut consumed_curves,
        )?;
        let mut edges = ir.geometry.edges.iter().collect::<Vec<_>>();
        edges.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        for edge in edges {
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
            UnownedCurves {
                ir,
                version,
                ownership: &ownership,
                ignored: &BTreeSet::new(),
            },
            &mut entities,
            &mut consumed_curves,
            &mut losses,
        )?;

        let mut points = ir.geometry.points.iter().collect::<Vec<_>>();
        points.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
        for point in points {
            if consumed_points.contains(&point.id) {
                continue;
            }
            append_free_point_entity(&mut entities, point, &ownership, &mut losses);
        }
        entities
    };
    let mut presented = presentations
        .iter()
        .map(|(index, presentation)| (*index, dispositions::Presented::of(presentation)))
        .collect::<BTreeMap<_, _>>();
    for index in append_color_definitions(&mut entities, &mut presentations)? {
        if let Some(presentation) = presentations.get(&index) {
            presented.insert(index, dispositions::Presented::of(presentation));
        }
    }
    ensure_version_support(&entities, version)?;
    resolve_entity_references(&mut entities)?;
    append_name_properties(&mut entities, &presentations)?;
    if entities.is_empty() {
        losses.push(output_empty(
            "the written IGES file holds no entity: the document states no geometry this \
             writer encodes",
        ));
    }

    let minimum_resolution = minimum_resolution_for_output(ctx, &index)?;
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
        &source_global::GlobalRestatement::of(ir, version),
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

/// States the range of each open edge whose curve and vertices fix one
/// (CADIR §3.4): an IGES edge record stores the range its curve runs over.
fn state_open_edge_ranges<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<Cow<'ir, CadIr>, CodecError> {
    let constructions = ir
        .geometry
        .procedural_curves
        .iter()
        .map(|construction| (&construction.id, construction))
        .collect::<HashMap<_, _>>();
    let curves = ir
        .geometry
        .curves
        .iter()
        .map(|curve| (&curve.id, curve))
        .collect::<HashMap<_, _>>();
    let Some(plan) = open_edge_ranges(
        ctx,
        ir,
        |curve| {
            let construction = curves.get(curve)?.geometry.procedural_construction()?;
            constructions
                .get(construction)?
                .cache_fit_tolerance()
                .map(FitTolerance::get)
        },
        |edge| {
            ir.geometry.coedges.iter().any(|coedge| {
                coedge.edge == edge.id && (coedge.use_curve.is_some() || !coedge.pcurves.is_empty())
            })
        },
    )?
    else {
        return Ok(Cow::Borrowed(ir));
    };
    losses.extend(plan.widened.iter().map(|(vertex, tolerance)| {
        IgesLossCode::VertexToleranceWidened.note(format!(
            "vertex {vertex}: tolerance raised to {:.6} model length units, its distance from the end of an edge's curve",
            tolerance.get()
        ))
    }));
    losses.extend(plan.assumed_arcs.iter().map(|(edge, [first, last])| {
        IgesLossCode::WriterEdgeRangeAssumed.note(format!(
            "edge {edge}: its curve passes a vertex of the edge on two arcs; the edge runs \
             from {first:.6} to {last:.6} on it, the shortest arc the writer can state that \
             passes neither vertex between its ends"
        ))
    }));
    if !plan.off_curve.is_empty() {
        losses.push(record_invalid(
            EntityKind::Edge,
            format!(
                "{} open edge(s) are written with a vertex off their curve, ranged between the vertices' feet: {}",
                plan.off_curve.len(),
                plan.off_curve
                    .iter()
                    .map(|(edge, off)| format!(
                        "edge {edge} ({})",
                        off.iter()
                            .map(|(vertex, distance)| format!(
                                "vertex {vertex} lies {distance:.6} off its curve"
                            ))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ))
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        ));
    }
    let mut ranged = ir.clone();
    plan.apply(&mut ranged);
    Ok(Cow::Owned(ranged))
}

fn solved_curve(curve: &cadmpeg_ir::geometry::Curve) -> Result<&SolvedCurveGeometry, CodecError> {
    curve.geometry.solved().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES curve carrier {} has no solved geometry",
            curve.id
        ))
    })
}

/// What [`append_free_edge`] reads.
#[derive(Clone, Copy)]
struct FreeEdge<'a, 'ir> {
    ir: &'ir CadIr,
    index: &'a TopologyIndex<'ir>,
    version: crate::IgesVersion,
    ownership: &'a ownership::SourceOwnership<'ir>,
}

/// Writes one standalone edge of the free-geometry path as its curve entity.
fn append_free_edge(
    ctx: &DecodeContext<'_>,
    request: FreeEdge<'_, '_>,
    edge: &Edge,
    entities: &mut Vec<Entity>,
    consumed_curves: &mut BTreeSet<String>,
    consumed_points: &mut BTreeSet<PointId>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let FreeEdge {
        ir,
        index,
        version,
        ownership,
    } = request;
    let curve_id = edge.curve().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES semantic writer does not encode carrier-less edge {}",
            edge.id
        ))
    })?;
    let curve = index
        .curves
        .get(curve_id.as_str())
        .copied()
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES edge {} references missing curve {}",
                edge.id, curve_id
            ))
        })?;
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
    let span = edge_span(ctx, index, edge, &geometry)?;
    let curve_index = append_curve_entity(
        ctx,
        entities,
        ir,
        CurveEntityRequest {
            version,
            curve_id,
            geometry: &geometry,
            span: Some(&span),
            sense: Sense::Forward,
            status: EntityStatus::Independent,
            reference_offset: 0,
        },
    )?;
    mark_curve_descendants(ir, curve_id, consumed_curves, &mut BTreeSet::new())?;
    let mut restated = vec![edge.id.as_str().to_owned()];
    for vertex in edge.vertices() {
        let point = vertex_point_id(index, vertex)?;
        consumed_points.insert(point.clone());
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

fn reject_owned_wire_topology(ir: &CadIr) -> Result<(), Unwritten> {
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
            let regions = complete_regions(ir, &body.id)?;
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
                let region_shells = complete_shells(ir, region)?;
                if region_shells.is_empty() {
                    return Err(CodecError::malformed(format_args!(
                        "IGES wire region {} has no shell",
                        region.id
                    ))
                    .into());
                }
                for shell_id in region_shells {
                    let shell = ir
                        .geometry
                        .shells
                        .iter()
                        .find(|shell| shell.id == *shell_id)
                        .ok_or_else(|| {
                            CodecError::malformed(format_args!(
                                "IGES wire region {} references missing shell {}",
                                region.id, shell_id
                            ))
                        })?;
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
                        let edge = ir
                            .geometry
                            .edges
                            .iter()
                            .find(|edge| edge.id == *edge_id)
                            .ok_or_else(|| {
                                CodecError::malformed(format_args!(
                                    "IGES wire shell {} references missing edge {}",
                                    shell.id, edge_id
                                ))
                            })?;
                        for vertex_id in edge.vertices() {
                            if !ir
                                .geometry
                                .vertices
                                .iter()
                                .any(|vertex| vertex.id == *vertex_id)
                            {
                                return Err(CodecError::malformed(format_args!(
                                    "IGES wire edge {} references missing vertex {}",
                                    edge.id, vertex_id
                                ))
                                .into());
                            }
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
            if !ir
                .geometry
                .vertices
                .iter()
                .any(|vertex| vertex.id == *vertex_id)
            {
                return Err(naming(shell.id.as_str())(CodecError::malformed(
                    format_args!(
                        "IGES shell {} references missing free vertex {}",
                        shell.id, vertex_id
                    ),
                )));
            }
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

/// Each torus support whose parameter frame is reversed. Type 198 states
/// the standard frame only, so the writer restates these supports as rational
/// B-spline surfaces in their stated parameters.
fn reversed_torus_supports(ir: &CadIr) -> BTreeSet<&str> {
    ir.geometry
        .surfaces
        .iter()
        .filter(|surface| {
            matches!(
                &surface.geometry,
                SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus))
                    if torus.parameter_frame_reversed()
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

/// Each analytic surface no face bounds. Types 192 through 198 have no
/// bounded form outside a B-rep face, so the writer withholds them.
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
        if let Some(surface) = ir.geometry.surfaces.iter().find(|surface| {
            is_analytic_surface(surface) && !unbounded.contains(surface.id.as_str())
        }) {
            return Err(naming(surface.id.as_str())(CodecError::NotImplemented(format!(
                "IGES analytic surface {} requires B-rep topology for Type 192 through 198 output; the writer restates it as a rational Type 128 only over a finite domain of at most one turn that holds its faces, and a cylinder or cone face that states no loop has no finite domain",
                surface.id
            ))));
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
    /// Whether the version defines the manifold solid B-rep (Type 186).
    const fn defines_solids(self) -> bool {
        !matches!(self, crate::IgesVersion::V4_0 | crate::IgesVersion::V5_0)
    }

    /// Whether the version defines the open shell (Type 514 Form 2).
    const fn defines_open_shells(self) -> bool {
        matches!(self, crate::IgesVersion::V5_3)
    }

    fn admits(self, entity: &Entity) -> bool {
        if !WRITER_ENTITY_TYPES.contains(&entity.type_code) {
            return false;
        }
        match self {
            crate::IgesVersion::V4_0 => matches!(
                (entity.type_code, entity.form),
                (
                    100 | 102 | 108 | 110 | 116 | 120 | 122 | 124 | 126 | 128 | 142 | 144 | 314,
                    0
                ) | (104, 0 | 2 | 3)
                    | (406, 15)
            ),
            crate::IgesVersion::V5_0 => matches!(
                (entity.type_code, entity.form),
                (
                    100 | 102
                        | 108
                        | 110
                        | 116
                        | 120
                        | 122
                        | 124
                        | 126
                        | 128
                        | 141
                        | 142
                        | 143
                        | 144
                        | 314,
                    0
                ) | (104, 1..=3)
                    | (406, 15)
            ),
            crate::IgesVersion::V5_1 | crate::IgesVersion::V5_2 | crate::IgesVersion::V5_3 => {
                match entity.type_code {
                    100 | 102 | 116 | 120 | 122 | 123 | 124 | 126 | 128 | 141 | 142 | 143 | 144
                    | 186 | 314 => entity.form == 0,
                    110 => matches!(entity.form, 0..=2),
                    104 => matches!(entity.form, 0 | 2 | 3),
                    190 | 192 | 194 | 196 | 198 => entity.form == 1,
                    502 | 504 | 508 | 510 => entity.form == 1,
                    406 => entity.form == 15,
                    514 => entity.form == 1 || (entity.form == 2 && self.defines_open_shells()),
                    _ => false,
                }
            }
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
    if version == crate::IgesVersion::V4_0 {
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

/// The shells of `region` where the document states everything it holds.
/// The IGES B-rep and trimmed-sheet paths hold no partial region.
fn complete_shells<'r>(ir: &CadIr, region: &'r Region) -> Result<&'r [ShellId], CodecError> {
    ir.geometry.complete_shells(region).ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES writer does not write region {}, which does not state every shell or face",
            region.id
        ))
    })
}

/// The regions of `body` where the body states every region.
fn complete_regions<'r>(ir: &'r CadIr, body: &BodyId) -> Result<Vec<&'r Region>, CodecError> {
    ir.geometry
        .complete_body_regions(body)
        .map(Iterator::collect)
        .ok_or_else(|| {
            CodecError::NotImplemented(format!(
                "IGES writer does not write body {body}, which does not state every region"
            ))
        })
}

/// The loops of `face` where it states every loop.
fn face_boundary(face: &cadmpeg_ir::topology::Face) -> Result<FaceBoundary<'_>, CodecError> {
    face.loops.boundary().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES writer does not write face {}, which does not state its boundary in full",
            face.id
        ))
    })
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
        || !ir.geometry.loops.is_empty()
        || !ir.geometry.coedges.is_empty()
        || !ir.geometry.pcurves.is_empty()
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
    if ir.geometry.faces.iter().any(|face| {
        face.loops.stated().any(|loop_id| {
            ir.geometry
                .loops
                .iter()
                .find(|loop_| loop_.id == *loop_id)
                .is_some_and(|loop_| loop_.vertices().next().is_some())
        })
    }) {
        return true;
    }
    let mut edge_use_counts = BTreeMap::new();
    for coedge in &ir.geometry.coedges {
        *edge_use_counts
            .entry(coedge.edge.as_str())
            .or_insert(0_usize) += 1;
    }
    if edge_use_counts.values().any(|count| *count > 1) {
        return true;
    }
    if ir.geometry.bodies.iter().any(|body| {
        if is_decoder_free_geometry_body(body) || body.kind != BodyKind::Sheet {
            return false;
        }
        ir.geometry
            .stated_body_regions(&body.id)
            .any(|region| region.stated_shells().count() != 1)
    }) {
        return true;
    }
    let mut shell_face_counts = BTreeMap::new();
    for face in &ir.geometry.faces {
        *shell_face_counts.entry(&face.shell).or_insert(0_usize) += 1;
    }
    shell_face_counts.values().any(|count| *count > 1)
}

/// The two vertices that bound an edge. IGES bounds every edge it writes by
/// two vertices.
fn edge_ends(
    edge: &cadmpeg_ir::topology::Edge,
) -> Result<&cadmpeg_ir::topology::EdgeEnds, CodecError> {
    edge.ends.as_ref().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES writer does not encode edge {} with no vertex",
            edge.id
        ))
    })
}

fn procedural_reduction_losses(ir: &CadIr) -> Result<Vec<LossNote>, CodecError> {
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
        let surface = ir
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == *owner)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES procedural surface {} references missing solved surface {}",
                    procedural.id, owner
                ))
            })?;
        if is_native_surface_construction(
            &surface.geometry,
            &procedural.id,
            procedural.definition(),
        ) {
            continue;
        }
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
            return Err(CodecError::NotImplemented(format!(
                "IGES procedural surface {} has no writable solved carrier",
                procedural.id
            )));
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
        let curve = ir
            .geometry
            .curves
            .iter()
            .find(|curve| curve.id == *owner)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES procedural curve {} references missing solved curve {}",
                    procedural.id, owner
                ))
            })?;
        let geometry = flatten_curve(solved_curve(curve)?)?;
        if !matches!(
            geometry,
            CurveGeometry::Solved(
                SolvedCurveGeometry::Line(_)
                    | SolvedCurveGeometry::Circle(_)
                    | SolvedCurveGeometry::Ellipse(_)
                    | SolvedCurveGeometry::Parabola(_)
                    | SolvedCurveGeometry::Hyperbola(_)
                    | SolvedCurveGeometry::Nurbs(_)
                    | SolvedCurveGeometry::Polyline(_)
            )
        ) {
            return Err(CodecError::NotImplemented(format!(
                "IGES procedural curve {} has no writable solved carrier",
                procedural.id
            )));
        }
    }
    let surface_count = ir
        .geometry
        .procedural_surfaces
        .iter()
        .filter(|procedural| {
            if matches!(
                procedural.definition(),
                ProceduralSurfaceDefinition::CurveBounded { .. }
            ) {
                return false;
            }
            let owner = ir.geometry.procedural_surface_owner(&procedural.id);
            let Some(surface) = owner.and_then(|owner| {
                ir.geometry
                    .surfaces
                    .iter()
                    .find(|surface| surface.id == *owner)
            }) else {
                return true;
            };
            !is_native_surface_construction(
                &surface.geometry,
                &procedural.id,
                procedural.definition(),
            )
        })
        .count();
    let curve_count = ir.geometry.procedural_curves.len();
    if surface_count == 0 && curve_count == 0 {
        return Ok(Vec::new());
    }
    Ok(vec![IgesLossCode::ProceduralReduced.note(format!(
        "{surface_count} procedural surface definition(s) and {curve_count} procedural curve definition(s) were reduced to writable solved carriers"
    ))])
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
    surfaces: BTreeMap<&'a str, &'a cadmpeg_ir::geometry::Surface>,
}

/// The entries of `records` whose ids `used` holds.
fn retain_used<'a, T, U: Ord + std::borrow::Borrow<str>>(
    records: &BTreeMap<&'a str, &'a T>,
    used: &BTreeSet<U>,
) -> BTreeMap<&'a str, &'a T> {
    records
        .iter()
        .filter(|(id, _)| used.contains(**id))
        .map(|(id, record)| (*id, *record))
        .collect()
}

fn validate_brep_topology<'a>(
    ctx: &DecodeContext<'_>,
    index: &'a TopologyIndex<'a>,
    version: crate::IgesVersion,
    losses: &mut Vec<LossNote>,
) -> Result<ValidatedTopology<'a>, Unwritten> {
    let ir = index.ir;
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| !is_decoder_free_geometry_body(body))
        .collect::<Vec<_>>();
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
    let mut used_loops = std::collections::BTreeSet::new();
    let mut used_coedges = std::collections::BTreeSet::new();
    let mut used_edges = std::collections::BTreeSet::new();
    let mut used_vertices = std::collections::BTreeSet::new();
    let mut edge_bodies = BTreeMap::<String, (String, BodyKind)>::new();
    let mut edge_coedges = BTreeMap::<String, Vec<String>>::new();

    for body in &bodies {
        named(body.id.as_str(), || {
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
            let regions = complete_regions(ir, &body.id)?;
            let [region] = regions[..] else {
                return Err(CodecError::NotImplemented(format!(
                    "IGES B-rep writer requires one region per body ({})",
                    body.id
                ))
                .into());
            };
            let region_shells = complete_shells(ir, region)?;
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
            if body.kind == BodyKind::Sheet && region_shells.len() != 1 {
                return Err(CodecError::NotImplemented(format!(
                    "IGES B-rep writer requires one shell for a sheet body ({})",
                    body.id
                ))
                .into());
            }
            if !owned_regions.insert(region.id.as_str().to_owned()) {
                return Err(CodecError::malformed(format_args!(
                    "IGES region {} is owned more than once",
                    region.id
                ))
                .into());
            }
            for shell_id in region_shells {
                let shell = index
                    .shells
                    .get(shell_id.as_str())
                    .copied()
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "IGES region {} references missing shell {}",
                            region.id, shell_id
                        ))
                    })?;
                let shell_faces = ir
                    .geometry
                    .stated_shell_faces(&shell.id)
                    .collect::<Vec<_>>();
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
                    named(face.id.as_str(), || {
                        let boundary = face_boundary(face)?;
                        if boundary.is_empty() {
                            return Err(CodecError::malformed(format_args!(
                                "IGES face {} is not a nonempty face of shell {}",
                                face.id, shell.id
                            ))
                            .into());
                        }
                        let face_loops = face_loop_order(index, face)?;
                        let has_unspecified_loop = face_loops.iter().any(|loop_| {
                            face.loop_role(&loop_.id) == LoopBoundaryRole::Unspecified
                        });
                        let has_outer_loop = face_loops
                            .iter()
                            .any(|loop_| face.loop_role(&loop_.id) == LoopBoundaryRole::Outer);
                        let has_inner_loop = face_loops
                            .iter()
                            .any(|loop_| face.loop_role(&loop_.id) == LoopBoundaryRole::Inner);
                        if has_unspecified_loop && (has_outer_loop || has_inner_loop) {
                            return Err(CodecError::NotImplemented(format!(
                        "IGES B-rep writer cannot mix classified and unspecified boundary loops ({})",
                        face.id
                    )).into());
                        }
                        if has_inner_loop && !has_outer_loop {
                            return Err(CodecError::NotImplemented(format!(
                        "IGES B-rep writer requires an explicit outer loop for inner boundary loops ({})",
                        face.id
                    )).into());
                        }
                        if !owned_faces.insert(face.id.as_str().to_owned()) {
                            return Err(CodecError::malformed(format_args!(
                                "IGES face {} is owned more than once",
                                face.id
                            ))
                            .into());
                        }
                        let surface = index
                            .surfaces
                            .get(face.surface.as_str())
                            .copied()
                            .ok_or_else(|| {
                                CodecError::malformed(format_args!(
                                    "IGES face {} references missing surface {}",
                                    face.id, face.surface
                                ))
                            })?;
                        surface_entities_for_ir(ctx, ir, surface, 0, version)?;
                        if matches!(
                            surface.geometry,
                            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(_))
                        ) && boundary.iter().any(|loop_id| {
                            let Some(loop_) = index.loops.get(loop_id.as_str()).copied() else {
                                return false;
                            };
                            loop_.coedges().len() == 2
                                && loop_
                                    .coedges()
                                    .iter()
                                    .filter_map(|coedge_id| {
                                        index
                                            .coedges
                                            .get(coedge_id.as_str())
                                            .copied()
                                            .map(|coedge| coedge.edge.as_str())
                                    })
                                    .collect::<std::collections::BTreeSet<_>>()
                                    .len()
                                    == 1
                        }) {
                            return Err(CodecError::NotImplemented(format!(
                        "IGES B-rep writer refuses cylindrical face {} with a boundary loop that repeats one seam edge without axial bounds",
                        face.id
                    )).into());
                        }
                        for loop_id in boundary {
                            let loop_ =
                                index.loops.get(loop_id.as_str()).copied().ok_or_else(|| {
                                    CodecError::malformed(format_args!(
                                        "IGES face {} references missing loop {}",
                                        face.id, loop_id
                                    ))
                                })?;
                            if loop_.face != face.id {
                                return Err(CodecError::malformed(format_args!(
                                    "IGES loop {} is not a valid loop of face {}",
                                    loop_.id, face.id
                                ))
                                .into());
                            }
                            if !used_loops.insert(loop_.id.as_str().to_owned()) {
                                return Err(CodecError::malformed(format_args!(
                                    "IGES loop {} is used more than once",
                                    loop_.id
                                ))
                                .into());
                            }
                            for coedge_id in loop_.coedges() {
                                let coedge =
                                    index.coedges.get(coedge_id.as_str()).copied().ok_or_else(
                                        || {
                                            CodecError::malformed(format_args!(
                                                "IGES loop {} references missing coedge {}",
                                                loop_.id, coedge_id
                                            ))
                                        },
                                    )?;
                                if coedge.owner_loop != loop_.id || coedge.use_curve.is_some() {
                                    return Err(CodecError::malformed(format_args!(
                                        "IGES coedge {} is not a valid loop use",
                                        coedge.id
                                    ))
                                    .into());
                                }
                                if !used_coedges.insert(coedge.id.as_str().to_owned()) {
                                    return Err(CodecError::malformed(format_args!(
                                        "IGES coedge {} is used more than once",
                                        coedge.id
                                    ))
                                    .into());
                                }
                                let edge =
                                    index.edges.get(coedge.edge.as_str()).copied().ok_or_else(
                                        || {
                                            CodecError::malformed(format_args!(
                                                "IGES coedge {} references missing edge {}",
                                                coedge.id, coedge.edge
                                            ))
                                        },
                                    )?;
                                if let Some((owner, _)) = edge_bodies.get(edge.id.as_str()) {
                                    if owner != body.id.as_str() {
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
                                used_edges.insert(edge.id.as_str().to_owned());
                                edge_coedges
                                    .entry(edge.id.as_str().to_owned())
                                    .or_default()
                                    .push(coedge.id.as_str().to_owned());
                                let curve_id = edge.curve().ok_or_else(|| {
                                    naming(edge.id.as_str())(CodecError::NotImplemented(format!(
                                        "IGES B-rep writer does not encode carrier-less edge {}",
                                        edge.id
                                    )))
                                })?;
                                let curve =
                                    index.curves.get(curve_id.as_str()).copied().ok_or_else(
                                        || {
                                            CodecError::malformed(format_args!(
                                                "IGES edge {} references missing curve {}",
                                                edge.id, curve_id
                                            ))
                                        },
                                    )?;
                                let span = named(edge.id.as_str(), || {
                                    let geometry = flatten_curve(solved_curve(curve)?)?;
                                    Ok(edge_span(ctx, index, edge, &geometry)?)
                                })?;
                                for vertex_id in edge.vertices() {
                                    let vertex = index
                                        .vertices
                                        .get(vertex_id.as_str())
                                        .copied()
                                        .ok_or_else(|| {
                                            CodecError::malformed(format_args!(
                                                "IGES edge {} references missing vertex {}",
                                                edge.id, vertex_id
                                            ))
                                        })?;
                                    used_vertices.insert(vertex.id.as_str().to_owned());
                                    point_position(index, &vertex.point)?;
                                }
                                let orientation = PcurveOrientationContext {
                                    ctx,
                                    index,
                                    surface: &surface.geometry,
                                    natural_start: span.start,
                                    natural_end: span.end,
                                    direction: UseDirection {
                                        traversal: coedge.sense,
                                        written: edge_use_sense(coedge.sense, face.sense),
                                    },
                                    tolerance: topology_edge_explicit_tolerance(index, edge),
                                    owner: coedge.id.as_str(),
                                    coedge: Some(coedge),
                                };
                                validate_brep_pcurve_uses(&orientation, &coedge.pcurves)?;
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
                                let vertex =
                                    index.vertices.get(vertex_id.as_str()).copied().ok_or_else(
                                        || {
                                            CodecError::malformed(format_args!(
                                                "IGES loop {} references missing vertex {}",
                                                loop_.id, vertex_id
                                            ))
                                        },
                                    )?;
                                used_vertices.insert(vertex.id.as_str().to_owned());
                                let position = point_position(index, &vertex.point)?.get();
                                let orientation = PcurveOrientationContext {
                                    ctx,
                                    index,
                                    surface: &surface.geometry,
                                    natural_start: position,
                                    natural_end: position,
                                    direction: UseDirection::traversed(Sense::Forward),
                                    tolerance: cadmpeg_ir::units::COINCIDENCE_TOLERANCE,
                                    owner: loop_.id.as_str(),
                                    coedge: None,
                                };
                                validate_brep_pcurve_uses(&orientation, pcurves)?;
                            }
                        }
                        Ok(())
                    })?;
                }
            }
            Ok(())
        })?;
    }

    let ignored_carriers = ignored_carrier_geometry(ctx, ir)?;
    let mut admitted_edges = used_edges.clone();
    admitted_edges.extend(ignored_carriers.edges.iter().cloned());
    let mut admitted_vertices = used_vertices.clone();
    admitted_vertices.extend(ignored_carriers.vertices.iter().cloned());
    let supported_region_count = ir
        .geometry
        .regions
        .iter()
        .filter(|region| supported_body_ids.contains(&region.body))
        .count();
    let supported_shell_count = ir
        .geometry
        .shells
        .iter()
        .filter(|shell| {
            ir.geometry.regions.iter().any(|region| {
                supported_body_ids.contains(&region.body)
                    && region.stated_shells().any(|listed| listed == &shell.id)
            })
        })
        .count();
    if owned_regions.len() != supported_region_count
        || owned_shells.len() != supported_shell_count
        || owned_faces.len() != ir.geometry.faces.len()
    {
        return Err(Unwritten {
            records: ir
                .geometry
                .faces
                .iter()
                .filter(|face| !owned_faces.contains(face.id.as_str()))
                .map(|face| face.id.as_str().to_owned())
                .collect(),
            error: CodecError::NotImplemented("IGES B-rep topology ownership is incomplete".into()),
        });
    }
    let used_pcurves = used_brep_pcurve_ids(ir, &used_loops, &used_coedges);
    report_unowned_topology(
        ir,
        &used_loops,
        &used_coedges,
        &admitted_edges,
        &admitted_vertices,
        &used_pcurves,
        losses,
    );

    for (edge_id, uses) in &edge_coedges {
        named(edge_id, || {
            let first = uses.first().ok_or_else(|| {
                CodecError::malformed(format_args!("IGES edge {edge_id} has no coedge uses"))
            })?;
            let mut ring = Vec::new();
            let mut current = first.clone();
            loop {
                if ring.contains(&current) {
                    if current == *first {
                        break;
                    }
                    return Err(CodecError::malformed(format_args!(
                        "IGES edge {edge_id} has an invalid radial ring"
                    ))
                    .into());
                }
                if ring.len() >= uses.len() {
                    return Err(CodecError::malformed(format_args!(
                        "IGES edge {edge_id} has an invalid radial ring"
                    ))
                    .into());
                }
                ring.push(current.clone());
                let coedge = index
                    .coedges
                    .get(current.as_str())
                    .copied()
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "IGES radial ring references missing coedge {current}"
                        ))
                    })?;
                if coedge.edge.as_str() != edge_id {
                    return Err(CodecError::malformed(format_args!(
                        "IGES radial ring for edge {edge_id} names another edge"
                    ))
                    .into());
                }
                current = coedge.radial_next.as_str().to_owned();
            }
            if ring.len() != uses.len() {
                return Err(CodecError::malformed(format_args!(
                    "IGES edge {edge_id} radial ring does not cover every use"
                ))
                .into());
            }
            let senses = ring
                .iter()
                .map(|coedge_id| {
                    index
                        .coedges
                        .get(coedge_id.as_str())
                        .copied()
                        .map(|coedge| coedge.sense)
                        .ok_or_else(|| {
                            CodecError::malformed(format_args!(
                                "IGES radial ring references missing coedge {coedge_id}"
                            ))
                        })
                })
                .collect::<Result<Vec<_>, _>>()?;
            if senses.len() == 2 && senses[0] == senses[1] {
                return Err(CodecError::malformed(format_args!(
                    "IGES edge {edge_id} has two coedges with the same sense"
                ))
                .into());
            }
            if edge_bodies[edge_id].1 == BodyKind::Solid && ring.len() != 2 {
                return Err(CodecError::malformed(format_args!(
                    "IGES solid edge {edge_id} is not used by exactly two coedges"
                ))
                .into());
            }
            Ok(())
        })?;
    }
    let used_surfaces = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.surface.as_str())
        .collect::<BTreeSet<_>>();
    Ok(ValidatedTopology {
        index,
        version,
        loops: retain_used(&index.loops, &used_loops),
        coedges: retain_used(&index.coedges, &used_coedges),
        pcurves: retain_used(&index.pcurves, &used_pcurves),
        surfaces: retain_used(&index.surfaces, &used_surfaces),
    })
}

fn brep_entities(
    ctx: &DecodeContext<'_>,
    topology: ValidatedTopology<'_>,
    presentations: &mut BTreeMap<usize, Presentation>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Entity>, Unwritten> {
    let index = topology.index;
    let ir = index.ir;
    let ownership = ownership::SourceOwnership::build(ir);
    let version = topology.version;
    let ignored_carriers = ignored_carrier_geometry(ctx, ir)?;
    let mut topology_point_ids = std::collections::BTreeSet::new();
    for coedge in topology.coedges.values() {
        let Some(edge) = index.edges.get(coedge.edge.as_str()).copied() else {
            continue;
        };
        for vertex_id in edge.vertices() {
            if let Some(vertex) = index.vertices.get(vertex_id.as_str()).copied() {
                topology_point_ids.insert(vertex.point.as_str().to_owned());
            }
        }
    }
    for loop_ in topology.loops.values() {
        for vertex_id in loop_.vertices() {
            if let Some(vertex) = index.vertices.get(vertex_id.as_str()).copied() {
                topology_point_ids.insert(vertex.point.as_str().to_owned());
            }
        }
    }
    let bodies = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| !is_decoder_free_geometry_body(body))
        .collect::<Vec<_>>();
    let mut entities = Vec::new();
    let mut surface_indices = BTreeMap::new();
    let unbounded = unbounded_analytic_surfaces(ir);
    let mut surfaces = ir
        .geometry
        .surfaces
        .iter()
        .filter(|surface| !unbounded.contains(surface.id.as_str()))
        .collect::<Vec<_>>();
    surfaces.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    for surface in surfaces {
        if let Some(index) =
            append_surface_entities(ctx, &mut entities, ir, surface, version, &ownership, losses)
                .map_err(naming(surface.id.as_str()))?
        {
            surface_indices.insert(surface.id.as_str().to_owned(), index);
        }
    }

    let mut topology_edge_ids = std::collections::BTreeSet::new();
    for coedge in topology.coedges.values() {
        topology_edge_ids.insert(coedge.edge.as_str().to_owned());
    }
    let mut consumed_curve_ids = ir
        .geometry
        .edges
        .iter()
        .filter(|edge| topology_edge_ids.contains(edge.id.as_str()))
        .filter_map(|edge| edge.curve().map(|curve| curve.as_str().to_owned()))
        .collect::<BTreeSet<_>>();
    let mut edge_curve_indices = BTreeMap::new();
    let mut edges = topology_edge_ids.iter().collect::<Vec<_>>();
    edges.sort_by(Ord::cmp);
    for edge_id in edges {
        named(edge_id, || {
            let edge = index.edges.get(edge_id.as_str()).copied().ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES topology references missing edge {edge_id}"
                ))
            })?;
            let curve_id = edge.curve().ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "IGES B-rep writer does not encode carrier-less edge {}",
                    edge.id
                ))
            })?;
            let curve = index
                .curves
                .get(curve_id.as_str())
                .copied()
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES edge {} references missing curve {}",
                        edge.id, curve_id
                    ))
                })?;
            let geometry = flatten_curve(solved_curve(curve)?)?;
            let span = edge_span(ctx, index, edge, &geometry)?;
            let index = append_curve_entity(
                ctx,
                &mut entities,
                ir,
                CurveEntityRequest {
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
            mark_curve_descendants(ir, curve_id, &mut consumed_curve_ids, &mut BTreeSet::new())?;
            Ok(())
        })?;
    }

    mark_native_construction_curves(
        ir,
        ir.geometry
            .surfaces
            .iter()
            .filter(|surface| surface_indices.contains_key(surface.id.as_str())),
        &mut consumed_curve_ids,
    )?;
    let ignored_curves = append_unowned_curves(
        ctx,
        UnownedCurves {
            ir,
            version,
            ownership: &ownership,
            ignored: &ignored_carriers.curves,
        },
        &mut entities,
        &mut consumed_curve_ids,
        losses,
    )?;
    ignored_carriers.report_omitted(ignored_curves, "B-rep", losses);

    let mut written_pcurves = BTreeMap::new();
    for loop_ in topology.loops.values().copied() {
        named(loop_.id.as_str(), || {
            let face = index
                .faces
                .get(loop_.face.as_str())
                .copied()
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES B-rep loop {} references missing face {}",
                        loop_.id, loop_.face
                    ))
                })?;
            let surface = topology
                .surfaces
                .get(face.surface.as_str())
                .copied()
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES topology emission references unvalidated surface {}",
                        face.surface.as_str()
                    ))
                })?;
            for coedge_id in loop_.coedges() {
                let carrier = boundary_coedge(ctx, index, loop_, coedge_id)?;
                let coedge: &Coedge = carrier.coedge;
                let uses = PcurveOrientationContext {
                    ctx,
                    index,
                    surface: &surface.geometry,
                    natural_start: carrier.span.start,
                    natural_end: carrier.span.end,
                    direction: UseDirection {
                        traversal: coedge.sense,
                        written: edge_use_sense(coedge.sense, face.sense),
                    },
                    tolerance: topology_edge_explicit_tolerance(index, carrier.edge),
                    owner: coedge.id.as_str(),
                    coedge: Some(coedge),
                }
                .written_uses(&coedge.pcurves)?;
                written_pcurves.insert(coedge.id.as_str(), uses);
            }
            Ok(())
        })?;
    }
    // A stored pcurve entity is written only when a use references it; a
    // physically dependent entity without a parent is standalone geometry to
    // an importer.
    let mut stored_pcurves = written_pcurves
        .values()
        .flat_map(stored_pcurve_ids)
        .collect::<BTreeSet<_>>();
    stored_pcurves.extend(topology.loops.values().flat_map(|loop_| {
        let face = index.faces.get(loop_.face.as_str()).map(|face| face.sense);
        loop_
            .vertex_pcurves()
            .filter(move |pcurve_use| {
                face.is_none_or(|face| pole_use_entity(face, pcurve_use) == CarrierEntity::Stored)
            })
            .map(|pcurve_use| pcurve_use.pcurve.as_str())
    }));

    let mut pcurve_indices = BTreeMap::new();
    for (pcurve_id, pcurve) in topology.pcurves {
        if !stored_pcurves.contains(pcurve_id) {
            continue;
        }
        let entity_index = entities.len();
        entities.push(pcurve_entity(ctx, index, pcurve).map_err(naming(pcurve_id))?);
        pcurve_indices.insert(pcurve_id.to_owned(), entity_index);
    }

    let mut body_ids = bodies
        .iter()
        .map(|body| body.id.as_str().to_owned())
        .collect::<Vec<_>>();
    body_ids.sort_by(Ord::cmp);
    for body_id in body_ids {
        named(&body_id, || {
            let body = bodies
                .iter()
                .find(|body| body.id.as_str() == body_id)
                .ok_or_else(|| {
                    CodecError::malformed(format_args!("IGES body {body_id} is missing"))
                })?;
            let region = ir
                .geometry
                .regions
                .iter()
                .find(|region| region.body.as_str() == body_id)
                .ok_or_else(|| {
                    CodecError::malformed(format_args!("IGES body {body_id} has no region"))
                })?;
            let shells = complete_shells(ir, region)?
                .iter()
                .map(|shell_id| {
                    index.shells.get(shell_id.as_str()).copied().ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "IGES region {} references missing shell {}",
                            region.id, shell_id
                        ))
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;

            let mut body_edge_ids = std::collections::BTreeSet::new();
            let mut body_vertex_ids = std::collections::BTreeSet::new();
            let mut body_loop_ids = Vec::new();
            let mut body_face_ids = Vec::new();
            for shell in &shells {
                for face in ir.geometry.stated_shell_faces(&shell.id) {
                    body_face_ids.push(face.id.clone());
                    for loop_id in face_boundary(face)? {
                        let loop_ =
                            topology
                                .loops
                                .get(loop_id.as_str())
                                .copied()
                                .ok_or_else(|| {
                                    CodecError::malformed(format_args!(
                                        "IGES topology emission references unvalidated loop {}",
                                        loop_id.as_str()
                                    ))
                                })?;
                        body_loop_ids.push(loop_.id.clone());
                        for coedge_id in loop_.coedges() {
                            let coedge = topology
                                .coedges
                                .get(coedge_id.as_str())
                                .copied()
                                .ok_or_else(|| {
                                    CodecError::malformed(format_args!(
                                        "IGES topology emission references unvalidated coedge {}",
                                        coedge_id.as_str()
                                    ))
                                })?;
                            body_edge_ids.insert(coedge.edge.as_str().to_owned());
                            let edge = index.edges.get(coedge.edge.as_str()).copied().ok_or_else(
                                || {
                                    CodecError::malformed(format_args!(
                                        "IGES coedge {} references missing edge {}",
                                        coedge.id, coedge.edge
                                    ))
                                },
                            )?;
                            body_vertex_ids
                                .extend(edge.vertices().map(|vertex| vertex.as_str().to_owned()));
                        }
                        for vertex in loop_.vertices() {
                            body_vertex_ids.insert(vertex.as_str().to_owned());
                        }
                    }
                }
            }

            let mut vertex_ids = body_vertex_ids.into_iter().collect::<Vec<_>>();
            vertex_ids.sort_by(Ord::cmp);
            let mut vertex_indices = BTreeMap::new();
            for (index, vertex_id) in vertex_ids.iter().enumerate() {
                vertex_indices.insert(vertex_id.clone(), index);
            }
            let mut parameters = vertex_ids.len().to_string();
            for vertex_id in &vertex_ids {
                let vertex = index
                    .vertices
                    .get(vertex_id.as_str())
                    .copied()
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "IGES B-rep references missing vertex {vertex_id}"
                        ))
                    })?;
                for value in point_position(index, &vertex.point)?.coordinates() {
                    parameters.push(',');
                    parameters.push_str(&number(value));
                }
            }
            parameters.push(';');
            let vertex_list_index = entities.len();
            entities.push(Entity {
                type_code: 502,
                form: 1,
                label: "VERTICES",
                status: EntityStatus::PhysicallyDependent,
                parameter_body: parameters.into_bytes(),
                transform: None,
                restates: vertex_ids.clone(),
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
                    let edge = index.edges.get(edge_id.as_str()).copied().ok_or_else(|| {
                        CodecError::malformed(format_args!("IGES B-rep edge {edge_id} is missing"))
                    })?;
                    let curve_index = edge_curve_indices[edge_id];
                    let ends = edge_ends(edge)?;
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
                    transform: None,
                    restates: edge_ids.clone(),
                    spline_claims: None,
                });
                Some(index)
            };

            let mut loop_indices = BTreeMap::new();
            for loop_id in &body_loop_ids {
                let loop_ = topology
                    .loops
                    .get(loop_id.as_str())
                    .copied()
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "IGES topology emission references unvalidated loop {}",
                            loop_id.as_str()
                        ))
                    })?;
                let face = index
                    .faces
                    .get(loop_.face.as_str())
                    .copied()
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "IGES B-rep loop {} references missing face {}",
                            loop_.id, loop_.face
                        ))
                    })?;
                let use_count = loop_
                    .coedges()
                    .len()
                    .checked_add(loop_.vertices().count())
                    .ok_or_else(|| CodecError::Malformed("IGES loop use count overflows".into()))?;
                let mut parameters = use_count.to_string();
                let ring = loop_.coedges();
                for position in edge_use_positions(ring.len(), face.sense) {
                    let coedge_id = &ring[position];
                    let coedge = topology
                        .coedges
                        .get(coedge_id.as_str())
                        .copied()
                        .ok_or_else(|| {
                            CodecError::malformed(format_args!(
                                "IGES topology emission references unvalidated coedge {}",
                                coedge_id.as_str()
                            ))
                        })?;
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
                    transform: None,
                    restates: vec![loop_id.as_str().to_owned()],
                    spline_claims: None,
                });
                loop_indices.insert(loop_id.as_str().to_owned(), index);
            }

            let mut face_indices = BTreeMap::new();
            for face_id in &body_face_ids {
                let face = index.faces.get(face_id.as_str()).copied().ok_or_else(|| {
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
                    transform: None,
                    restates: vec![face_id.as_str().to_owned()],
                    spline_claims: None,
                });
                presentations.insert(index, face_presentation(ir, face));
                face_indices.insert(face_id.as_str().to_owned(), index);
            }

            let mut shell_indices = BTreeMap::new();
            for shell in &shells {
                let shell_faces = ir
                    .geometry
                    .stated_shell_faces(&shell.id)
                    .collect::<Vec<_>>();
                if body.kind != BodyKind::Solid && !version.defines_open_shells() {
                    return Err(Unwritten {
                        error: CodecError::NotImplemented(format!(
                            "IGES {} does not define emitted entity Type 514 Form 2",
                            version.name()
                        )),
                        records: shell_faces
                            .iter()
                            .map(|face| face.id.as_str().to_owned())
                            .collect(),
                    });
                }
                let groups = if body.kind == BodyKind::Solid {
                    vec![shell_faces]
                } else {
                    shell_groups::joined_groups(ir, &shell_faces)
                };
                if groups.len() > 1 {
                    losses.push(IgesLossCode::WriterShellSplit.note(format!(
                        "shell {} of body {} was written as {} shells, one for each group of faces that shared edges or vertices join; each reads back as a sheet body of its own",
                        shell.id,
                        body.id,
                        groups.len()
                    )));
                }
                for group in groups {
                    let mut parameters = group.len().to_string();
                    for face in group {
                        write!(
                            parameters,
                            ",{},{}",
                            reference_marker(face_indices[face.id.as_str()]),
                            brep_sense(face.sense)
                        )
                        .map_err(CodecError::malformed)?;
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
                        transform: None,
                        restates: vec![shell.id.as_str().to_owned()],
                        spline_claims: None,
                    });
                    if body.kind == BodyKind::Sheet {
                        presentations.insert(index, body_presentation(ir, body));
                    }
                    shell_indices.insert(shell.id.as_str(), index);
                }
            }
            if body.kind == BodyKind::Solid {
                let (exterior_shell, void_shells) =
                    solid_shell_roles(region, complete_shells(ir, region)?)?;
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
                    transform,
                    restates: vec![body.id.as_str().to_owned()],
                    spline_claims: None,
                });
                presentations.insert(index, body_presentation(ir, body));
            }
            Ok(())
        })?;
    }
    let mut points = ir.geometry.points.iter().collect::<Vec<_>>();
    points.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    for point in points {
        if topology_point_ids.contains(point.id.as_str()) {
            continue;
        }
        if ignored_carriers.points.contains(point.id.as_str()) {
            losses.push(IgesLossCode::WriterFreeGeometryOmitted.note(format!(
                "1 free point record ({}) was not written on the B-rep path",
                point.id
            )));
            continue;
        }
        append_free_point_entity(&mut entities, point, &ownership, losses);
    }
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

/// The pcurve uses of a pole-vertex use in Type 508 order. A reversed face
/// writes its loops backward, so it writes the uses in reverse order.
fn pole_use_order(uses: &[PcurveUse], face: Sense) -> Vec<&PcurveUse> {
    match face {
        Sense::Forward => uses.iter().collect(),
        Sense::Reversed => uses.iter().rev().collect(),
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

/// Writes the parameter-curve references of one pole-vertex use. A reversed
/// copy is appended to `entities`.
fn write_pole_uses(
    ctx: &DecodeContext<'_>,
    parameters: &mut String,
    records: &TopologyIndex<'_>,
    uses: &[PcurveUse],
    face: Sense,
    pcurve_indices: &BTreeMap<String, usize>,
    entities: &mut Vec<Entity>,
) -> Result<(), CodecError> {
    for pcurve_use in pole_use_order(uses, face) {
        let id = pcurve_use.pcurve.as_str();
        let entity = match pole_use_entity(face, pcurve_use) {
            CarrierEntity::Stored => pcurve_indices.get(id).copied(),
            CarrierEntity::ReversedCopy => {
                let pcurve = records.pcurves.get(id).copied().ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES pole-vertex use references missing pcurve {id}"
                    ))
                })?;
                entities.push(oriented_pcurve_entity(ctx, records, pcurve)?);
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

/// The ring positions of a loop in Type 508 edge-use order.
fn edge_use_positions(count: usize, face: Sense) -> Vec<usize> {
    match face {
        Sense::Forward => (0..count).collect(),
        Sense::Reversed => (0..count).rev().collect(),
    }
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
        losses.push(IgesLossCode::WriterUnownedTopologyOmitted.note(format!(
            "IGES does not encode unowned {kind} topology record {id}"
        )));
    }
}

struct IgnoredCarrierGeometry {
    edges: std::collections::BTreeSet<String>,
    curves: std::collections::BTreeSet<String>,
    vertices: std::collections::BTreeSet<String>,
    points: std::collections::BTreeSet<String>,
}

impl IgnoredCarrierGeometry {
    /// Reports the ignored edges, which no topology path writes, and the
    /// `curves` ignored curves that the `path` writer skipped.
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
    ir: &CadIr,
) -> Result<IgnoredCarrierGeometry, CodecError> {
    let topology_edge_ids = ir
        .geometry
        .coedges
        .iter()
        .map(|coedge| coedge.edge.as_str().to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    let index = TopologyIndex::new(ir);
    let mut by_curve = BTreeMap::<&str, Vec<&Edge>>::new();
    for edge in &ir.geometry.edges {
        if topology_edge_ids.contains(edge.id.as_str()) {
            if let Some(curve) = edge.curve() {
                by_curve.entry(curve.as_str()).or_default().push(edge);
            }
        }
    }
    let mut ignored = IgnoredCarrierGeometry {
        edges: std::collections::BTreeSet::new(),
        curves: std::collections::BTreeSet::new(),
        vertices: std::collections::BTreeSet::new(),
        points: std::collections::BTreeSet::new(),
    };
    for body in &ir.geometry.bodies {
        if !is_decoder_free_geometry_body(body) {
            continue;
        }
        for region in ir.geometry.stated_body_regions(&body.id) {
            for shell_id in region.stated_shells() {
                let Some(shell) = index.shells.get(shell_id.as_str()) else {
                    continue;
                };
                ignored.vertices.extend(
                    shell
                        .free_vertices()
                        .map(|vertex| vertex.as_str().to_owned()),
                );
            }
        }
    }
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
        let Some(curve) = index.curves.get(curve_id.as_str()) else {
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
            .map(|topology_edge| topology_edge_explicit_tolerance(&index, topology_edge))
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
                    .and_then(|vertex| vertex_position(&index, vertex))
                    .zip(
                        edge.start()
                            .and_then(|vertex| vertex_position(&index, vertex)),
                    )
                    .is_some_and(|(topology_start, edge_start)| {
                        same_point_with_tolerance(
                            topology_start.get(),
                            edge_start.get(),
                            topology_edge_explicit_tolerance(&index, topology_edge),
                        )
                    })
                && topology_edge
                    .end()
                    .and_then(|vertex| vertex_position(&index, vertex))
                    .zip(
                        edge.end()
                            .and_then(|vertex| vertex_position(&index, vertex)),
                    )
                    .is_some_and(|(topology_end, edge_end)| {
                        same_point_with_tolerance(
                            topology_end.get(),
                            edge_end.get(),
                            topology_edge_explicit_tolerance(&index, topology_edge),
                        )
                    })
        });
        let mut is_pcurve_carrier = false;
        for pcurve in &ir.geometry.pcurves {
            let Some(range) = pcurve.parameter_range() else {
                continue;
            };
            if !curve_matches_pcurve(&curve.geometry, range.get(), pcurve)
                || !edge
                    .param_range()
                    .is_some_and(|edge_range| same_range(edge_range.get(), range.get()))
            {
                continue;
            }
            let evaluated_start = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                &curve.geometry,
                range[0],
            ))?;
            let (Some(start), Some(evaluated_start)) = (
                edge.start()
                    .and_then(|vertex| vertex_position(&index, vertex)),
                evaluated_start,
            ) else {
                continue;
            };
            if !same_point_with_tolerance(
                start.get(),
                evaluated_start.get(),
                matching_topology_tolerance,
            ) {
                continue;
            }
            let evaluated_end = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                &curve.geometry,
                range[1],
            ))?;
            let (Some(end), Some(evaluated_end)) = (
                edge.end()
                    .and_then(|vertex| vertex_position(&index, vertex)),
                evaluated_end,
            ) else {
                continue;
            };
            if same_point_with_tolerance(
                end.get(),
                evaluated_end.get(),
                matching_topology_tolerance,
            ) {
                is_pcurve_carrier = true;
                break;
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

fn topology_entities(
    ctx: &DecodeContext<'_>,
    topology: ValidatedTopology<'_>,
    seam_cuts: &rational_support::SeamCuts,
    presentations: &mut BTreeMap<usize, Presentation>,
    losses: &mut Vec<LossNote>,
) -> Result<Vec<Entity>, Unwritten> {
    let index = topology.index;
    let ir = index.ir;
    let ownership = ownership::SourceOwnership::build(ir);
    let version = topology.version;
    let ignored_carriers = ignored_carrier_geometry(ctx, ir)?;
    let topology_edge_ids = topology
        .coedges
        .values()
        .map(|coedge| coedge.edge.as_str().to_owned())
        .collect::<std::collections::BTreeSet<_>>();
    let mut entities = Vec::new();
    let mut surface_indices = BTreeMap::new();
    let unbounded = unbounded_analytic_surfaces(ir);
    let mut surfaces = ir
        .geometry
        .surfaces
        .iter()
        .filter(|surface| !unbounded.contains(surface.id.as_str()))
        .collect::<Vec<_>>();
    surfaces.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    for surface in surfaces {
        if let Some(index) =
            append_surface_entities(ctx, &mut entities, ir, surface, version, &ownership, losses)
                .map_err(naming(surface.id.as_str()))?
        {
            surface_indices.insert(surface.id.as_str().to_owned(), index);
        }
    }

    let mut faces = ir.geometry.faces.iter().collect::<Vec<_>>();
    faces.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    let mut boundaries = Vec::new();
    // The faces whose classified loops are written as Type 141 boundaries of
    // a Type 143 face.
    let mut unclassified = BTreeSet::new();
    let model = std::cell::OnceCell::new();
    for face in &faces {
        named(face.id.as_str(), || {
            let surface_index = surface_indices[face.surface.as_str()];
            let surface = topology
                .surfaces
                .get(face.surface.as_str())
                .copied()
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES topology emission references unvalidated surface {}",
                        face.surface.as_str()
                    ))
                })?;
            let loops = face_loop_order(index, face)?;
            let bounded = !loops.is_empty()
                && loops
                    .iter()
                    .all(|loop_| face.loop_role(&loop_.id) == LoopBoundaryRole::Unspecified);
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
    // A stored carrier entity is written only when a boundary references it;
    // a physically dependent entity without a parent is standalone geometry
    // to an importer.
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
    let mut edges = ir.geometry.edges.iter().collect::<Vec<_>>();
    edges.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    for edge in edges {
        if !topology_edge_ids.contains(edge.id.as_str()) {
            continue;
        }
        named(edge.id.as_str(), || {
            let curve_id = edge.curve().ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "IGES semantic writer does not encode carrier-less edge {}",
                    edge.id
                ))
            })?;
            let curve = index
                .curves
                .get(curve_id.as_str())
                .copied()
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES edge {} references missing curve {}",
                        edge.id, curve_id
                    ))
                })?;
            let geometry = flatten_curve(solved_curve(curve)?)?;
            mark_curve_descendants(ir, curve_id, &mut consumed_curves, &mut BTreeSet::new())?;
            let mut restated = vec![edge.id.as_str().to_owned()];
            for vertex in edge.vertices() {
                let point = vertex_point_id(index, vertex)?.as_str().to_owned();
                consumed_points.insert(point.clone());
                restated.push(point);
            }
            let Some(form) = stored_edges.get(edge.id.as_str()) else {
                return Ok(());
            };
            let span = edge_span(ctx, index, edge, &geometry)?;
            let request = CurveEntityRequest {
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

    mark_native_construction_curves(
        ir,
        ir.geometry
            .surfaces
            .iter()
            .filter(|surface| surface_indices.contains_key(surface.id.as_str())),
        &mut consumed_curves,
    )?;
    let ignored_curves = append_unowned_curves(
        ctx,
        UnownedCurves {
            ir,
            version,
            ownership: &ownership,
            ignored: &ignored_carriers.curves,
        },
        &mut entities,
        &mut consumed_curves,
        losses,
    )?;
    ignored_carriers.report_omitted(ignored_curves, "trimmed-sheet", losses);

    let mut pcurve_indices = BTreeMap::new();
    for (pcurve_id, pcurve) in topology.pcurves {
        if !stored_pcurves.contains(pcurve_id) {
            continue;
        }
        let entity_index = entities.len();
        entities.push(pcurve_entity(ctx, index, pcurve).map_err(naming(pcurve_id))?);
        pcurve_indices.insert(pcurve_id.to_owned(), entity_index);
    }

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

    for face in &faces {
        named(face.id.as_str(), || {
            let surface_index = surface_indices[face.surface.as_str()];
            let loops = face_loop_order(index, face)?;
            let bounded = unclassified.contains(face.id.as_str())
                || (!loops.is_empty()
                    && loops
                        .iter()
                        .all(|loop_| face.loop_role(&loop_.id) == LoopBoundaryRole::Unspecified));
            let mut parameters = if bounded {
                let representation = loops
                    .first()
                    .and_then(|loop_| loop_.coedges().first())
                    .map(|coedge_id| {
                        topology
                            .coedges
                            .get(coedge_id.as_str())
                            .copied()
                            .ok_or_else(|| {
                                CodecError::malformed(format_args!(
                                    "IGES topology emission references unvalidated coedge {}",
                                    coedge_id.as_str()
                                ))
                            })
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
            let body = index
                .shells
                .get(face.shell.as_str())
                .and_then(|shell| index.regions.get(shell.region.as_str()))
                .and_then(|region| index.bodies.get(region.body.as_str()))
                .copied()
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
                transform: None,
                restates: vec![face.id.as_str().to_owned()],
                spline_claims: None,
            });
            presentations.insert(index, trimmed_face_presentation(ir, body, face));
            Ok(())
        })?;
    }

    let mut points = ir.geometry.points.iter().collect::<Vec<_>>();
    points.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    for point in points {
        if consumed_points.contains(point.id.as_str()) {
            continue;
        }
        if ignored_carriers.points.contains(point.id.as_str()) {
            losses.push(IgesLossCode::WriterFreeGeometryOmitted.note(format!(
                "1 free point record ({}) was not written on the trimmed-sheet path",
                point.id
            )));
            continue;
        }
        append_free_point_entity(&mut entities, point, &ownership, losses);
    }
    Ok(entities)
}

fn validate_trimmed_sheet_topology<'a>(
    ctx: &DecodeContext<'_>,
    index: &'a TopologyIndex<'a>,
    version: crate::IgesVersion,
    losses: &mut Vec<LossNote>,
) -> Result<ValidatedTopology<'a>, Unwritten> {
    let ir = index.ir;
    if ir.geometry.faces.is_empty() {
        return Err(CodecError::NotImplemented(
            "IGES semantic writer requires at least one face for topology output".into(),
        )
        .into());
    }
    let supported_bodies = ir
        .geometry
        .bodies
        .iter()
        .filter(|body| !is_decoder_free_geometry_body(body))
        .collect::<Vec<_>>();
    let supported_body_ids = supported_bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let supported_region_ids = ir
        .geometry
        .regions
        .iter()
        .filter(|region| supported_body_ids.contains(&region.body))
        .map(|region| region.id.clone())
        .collect::<std::collections::BTreeSet<_>>();
    let supported_shell_count = ir
        .geometry
        .shells
        .iter()
        .filter(|shell| supported_region_ids.contains(&shell.region))
        .count();
    if supported_bodies.len() != ir.geometry.faces.len()
        || supported_region_ids.len() != ir.geometry.faces.len()
        || supported_shell_count != ir.geometry.faces.len()
    {
        let geometry = &ir.geometry;
        let records = supported_bodies
            .iter()
            .filter(|body| {
                let regions = geometry.stated_body_regions(&body.id).collect::<Vec<_>>();
                let [region] = regions[..] else {
                    return true;
                };
                let shells = region.stated_shells().collect::<Vec<_>>();
                let [shell] = shells[..] else {
                    return true;
                };
                geometry.stated_shell_faces(shell).count() != 1
            })
            .map(|body| body.id.as_str())
            .chain(
                geometry
                    .faces
                    .iter()
                    .filter(|face| {
                        !geometry.shells.iter().any(|shell| {
                            shell.id == face.shell && supported_region_ids.contains(&shell.region)
                        })
                    })
                    .map(|face| face.id.as_str()),
            )
            .map(str::to_owned)
            .collect();
        return Err(Unwritten {
            records,
            error: CodecError::NotImplemented(
                "IGES semantic writer currently encodes one trimmed sheet face per body".into(),
            ),
        });
    }
    let mut owned_faces = std::collections::BTreeSet::new();
    for body in &ir.geometry.bodies {
        if is_decoder_free_geometry_body(body) {
            continue;
        }
        named(body.id.as_str(), || {
            let regions = complete_regions(ir, &body.id)?;
            let ([region], BodyKind::Sheet) = (&regions[..], body.kind) else {
                return Err(CodecError::NotImplemented(format!(
                    "IGES semantic writer only encodes single-face sheet body {}",
                    body.id
                ))
                .into());
            };
            let [shell_id] = complete_shells(ir, region)? else {
                return Err(CodecError::malformed(format_args!(
                    "IGES region {} is not owned by body {} with one shell",
                    region.id, body.id
                ))
                .into());
            };
            let shell = index
                .shells
                .get(shell_id.as_str())
                .copied()
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES region {} references missing shell {}",
                        region.id, shell_id
                    ))
                })?;
            let shell_faces = ir
                .geometry
                .stated_shell_faces(&shell.id)
                .collect::<Vec<_>>();
            let ([face], true) = (
                &shell_faces[..],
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

    let mut used_loops = std::collections::BTreeSet::new();
    let mut used_coedges = std::collections::BTreeSet::new();
    let mut used_edges = std::collections::BTreeSet::new();
    let mut used_vertices = std::collections::BTreeSet::new();
    let mut used_pcurves = std::collections::BTreeSet::new();
    let ignored_carriers = ignored_carrier_geometry(ctx, ir)?;
    for face in &ir.geometry.faces {
        named(face.id.as_str(), || {
            if face.sense != Sense::Forward {
                return Err(CodecError::NotImplemented(format!(
                    "IGES Type 144 output cannot encode reversed face sense {}; the writer reverses the sense only by exchanging the parameters of a plane or B-spline support whose parameter curves are lines or B-spline curves",
                    face.id
                ))
                .into());
            }
            let surface = index
                .surfaces
                .get(face.surface.as_str())
                .copied()
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES face {} references missing surface {}",
                        face.id, face.surface
                    ))
                })?;
            surface_entities_for_ir(ctx, ir, surface, 0, version)?;
            let loops = face_loop_order(index, face)?;
            let has_unspecified_loop = loops
                .iter()
                .any(|loop_| face.loop_role(&loop_.id) == LoopBoundaryRole::Unspecified);
            let has_explicit_loop = loops
                .iter()
                .any(|loop_| face.loop_role(&loop_.id) != LoopBoundaryRole::Unspecified);
            if has_unspecified_loop && has_explicit_loop {
                return Err(CodecError::NotImplemented(format!(
                "IGES semantic writer cannot mix classified and unspecified boundary loops ({})",
                face.id
            ))
                .into());
            }
            let trimmed = has_explicit_loop;
            let mut bounded_representation = None;
            for loop_ in loops {
                if !used_loops.insert(loop_.id.as_str().to_owned()) {
                    return Err(CodecError::malformed(format_args!(
                        "IGES face {} uses loop {} more than once",
                        face.id, loop_.id
                    ))
                    .into());
                }
                if loop_.coedges().is_empty() || loop_.vertices().next().is_some() {
                    return Err(CodecError::NotImplemented(format!(
                        "IGES semantic writer only encodes edge loops without pole vertices ({})",
                        loop_.id
                    ))
                    .into());
                }
                let first_pcurve_count = loop_.coedges().first().and_then(|coedge_id| {
                    index
                        .coedges
                        .get(coedge_id.as_str())
                        .copied()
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
                    let coedge =
                        index
                            .coedges
                            .get(coedge_id.as_str())
                            .copied()
                            .ok_or_else(|| {
                                CodecError::malformed(format_args!(
                                    "IGES loop {} references missing coedge {}",
                                    loop_.id, coedge_id
                                ))
                            })?;
                    if !used_coedges.insert(coedge.id.as_str().to_owned()) {
                        return Err(CodecError::malformed(format_args!(
                            "IGES coedge {} is used more than once",
                            coedge.id
                        ))
                        .into());
                    }
                    if coedge.owner_loop != loop_.id
                        || coedge.radial_next != coedge.id
                        || coedge.use_curve.is_some()
                    {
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
                    let edge = index
                        .edges
                        .get(coedge.edge.as_str())
                        .copied()
                        .ok_or_else(|| {
                            CodecError::malformed(format_args!(
                                "IGES coedge {} references missing edge {}",
                                coedge.id, coedge.edge
                            ))
                        })?;
                    if !used_edges.insert(edge.id.as_str().to_owned()) {
                        return Err(CodecError::NotImplemented(format!(
                            "IGES semantic writer does not yet encode a shared or seam edge {}",
                            edge.id
                        ))
                        .into());
                    }
                    let curve_id = edge.curve().ok_or_else(|| {
                        naming(edge.id.as_str())(CodecError::NotImplemented(format!(
                            "IGES semantic writer does not encode carrier-less edge {}",
                            edge.id
                        )))
                    })?;
                    let curve = index
                        .curves
                        .get(curve_id.as_str())
                        .copied()
                        .ok_or_else(|| {
                            CodecError::malformed(format_args!(
                                "IGES edge {} references missing curve {}",
                                edge.id, curve_id
                            ))
                        })?;
                    let span = named(edge.id.as_str(), || {
                        Ok(edge_span(
                            ctx,
                            index,
                            edge,
                            &flatten_curve(solved_curve(curve)?)?,
                        )?)
                    })?;
                    let ends = edge_ends(edge)?;
                    let start_vertex = index
                        .vertices
                        .get(ends.start.as_str())
                        .copied()
                        .ok_or_else(|| {
                            CodecError::malformed(format_args!(
                                "IGES edge {} references missing start vertex {}",
                                edge.id, ends.start
                            ))
                        })?;
                    let end_vertex =
                        index
                            .vertices
                            .get(ends.end.as_str())
                            .copied()
                            .ok_or_else(|| {
                                CodecError::malformed(format_args!(
                                    "IGES edge {} references missing end vertex {}",
                                    edge.id, ends.end
                                ))
                            })?;
                    if !index.points.contains_key(start_vertex.point.as_str())
                        || !index.points.contains_key(end_vertex.point.as_str())
                    {
                        return Err(CodecError::malformed(format_args!(
                            "IGES edge {} references a vertex with a missing point",
                            edge.id
                        ))
                        .into());
                    }
                    used_vertices.insert(ends.start.as_str().to_owned());
                    used_vertices.insert(ends.end.as_str().to_owned());
                    for pcurve_use in &coedge.pcurves {
                        let pcurve = index
                            .pcurves
                            .get(pcurve_use.pcurve.as_str())
                            .copied()
                            .ok_or_else(|| {
                                CodecError::malformed(format_args!(
                                    "IGES coedge {} references missing pcurve {}",
                                    coedge.id, pcurve_use.pcurve
                                ))
                            })?;
                        let Some(parameter_range) = pcurve.parameter_range() else {
                            return Err(CodecError::NotImplemented(format!(
                                "IGES semantic writer requires a parameter range for pcurve {}",
                                pcurve.id
                            ))
                            .into());
                        };
                        if pcurve_use.parameter_range.is_some_and(|range| {
                            let [start, end] = range.endpoints();
                            !same_range([start, end], parameter_range.get())
                                && !same_range([end, start], parameter_range.get())
                        }) {
                            return Err(CodecError::NotImplemented(format!(
                                "IGES semantic writer cannot restrict pcurve use {}",
                                pcurve_use.pcurve
                            ))
                            .into());
                        }
                        pcurve_entity(ctx, index, pcurve)?;
                        used_pcurves.insert(pcurve.id.as_str().to_owned());
                    }
                    let orientation = PcurveOrientationContext {
                        ctx,
                        index,
                        surface: &surface.geometry,
                        natural_start: span.start,
                        natural_end: span.end,
                        direction: UseDirection::traversed(coedge.sense),
                        tolerance: topology_edge_explicit_tolerance(index, edge),
                        owner: coedge.id.as_str(),
                        coedge: Some(coedge),
                    };
                    orientation.validate(&coedge.pcurves)?;
                }
            }
            Ok(())
        })?;
    }
    let mut admitted_edges = used_edges.clone();
    admitted_edges.extend(ignored_carriers.edges.iter().cloned());
    let mut admitted_vertices = used_vertices.clone();
    admitted_vertices.extend(ignored_carriers.vertices.iter().cloned());
    report_unowned_topology(
        ir,
        &used_loops,
        &used_coedges,
        &admitted_edges,
        &admitted_vertices,
        &used_pcurves,
        losses,
    );
    let used_surfaces = ir
        .geometry
        .faces
        .iter()
        .map(|face| face.surface.as_str())
        .collect::<BTreeSet<_>>();
    Ok(ValidatedTopology {
        index,
        version,
        loops: retain_used(&index.loops, &used_loops),
        coedges: retain_used(&index.coedges, &used_coedges),
        pcurves: retain_used(&index.pcurves, &used_pcurves),
        surfaces: retain_used(&index.surfaces, &used_surfaces),
    })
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
        let loop_ = index.loops.get(loop_id.as_str()).copied().ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES face {} references missing loop {}",
                face.id, loop_id
            ))
        })?;
        loops.push(loop_);
    }
    if loops
        .iter()
        .filter(|loop_| face.loop_role(&loop_.id) == LoopBoundaryRole::Outer)
        .count()
        > 1
    {
        return Err(CodecError::NotImplemented(format!(
            "IGES Type 144 supports one explicit outer loop per face ({})",
            face.id
        )));
    }
    loops.sort_by_key(|loop_| match face.loop_role(&loop_.id) {
        LoopBoundaryRole::Outer => 0,
        LoopBoundaryRole::Unspecified => 1,
        LoopBoundaryRole::Inner => 2,
    });
    Ok(loops)
}

fn face_outer_loop<'a>(face: &cadmpeg_ir::topology::Face, loops: &'a [&Loop]) -> Option<&'a Loop> {
    loops
        .first()
        .copied()
        .filter(|loop_| face.loop_role(&loop_.id) == LoopBoundaryRole::Outer)
}

/// A coedge of a boundary loop with its edge carrier and the edge span on it.
struct BoundaryCoedge<'ir> {
    coedge: &'ir Coedge,
    edge: &'ir Edge,
    curve_id: &'ir CurveId,
    geometry: CurveGeometry,
    span: CurveSpan,
}

impl BoundaryCoedge<'_> {
    /// The direction relative to the edge carrier in which a boundary written
    /// in `direction` relative to the loop traversal writes this coedge.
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
    let coedge = index
        .coedges
        .get(coedge_id.as_str())
        .copied()
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES loop {} references missing coedge {}",
                loop_.id, coedge_id
            ))
        })?;
    let edge = index
        .edges
        .get(coedge.edge.as_str())
        .copied()
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES coedge {} references missing edge {}",
                coedge.id, coedge.edge
            ))
        })?;
    let curve_id = edge.curve().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES loop {} does not encode carrier-less edge {}",
            loop_.id, edge.id
        ))
    })?;
    let curve = index
        .curves
        .get(curve_id.as_str())
        .copied()
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES edge {} references missing curve {}",
                edge.id, curve_id
            ))
        })?;
    let geometry = flatten_curve(solved_curve(curve)?)?;
    let span = edge_span(ctx, index, edge, &geometry)?;
    Ok(BoundaryCoedge {
        coedge,
        edge,
        curve_id,
        geometry,
        span,
    })
}

/// One coedge of a written Type 141 or Type 142 boundary with the entities
/// that its written use references.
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

/// The Type 141 or Type 142 boundary of one loop with its coedges in
/// written order.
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

    /// The form in which `coedge` references its stored edge curve.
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

/// How the written boundaries reference the stored curve of an edge.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum StoredEdgeForm {
    /// Only through the constituents of its Type 102 composite.
    Constituents,
    /// As one entity.
    Whole,
}

/// The written entities of the stored curve of an edge.
enum StoredEdgeCurve {
    Whole(usize),
    /// The constituents of a Type 102 composite, without the composite.
    Constituents(Vec<usize>),
}

/// The boundary of `loop_` on `surface` with the curve entities that each
/// coedge use references.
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
        tolerance: topology_edge_explicit_tolerance(index, carrier.edge),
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
        // Type 142 and Type 144 give a boundary no direction, so the boundary
        // is written in the direction that takes fewer reversed copies of its
        // curves. A reader keeps the written direction of a boundary that has
        // no parameter curves, so that boundary keeps the loop direction.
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
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    })
}

#[derive(Clone, Copy)]
struct CurveOnSurfaceEntityRequest<'a, 'ir> {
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
        version,
        boundary,
        surface_index,
        edge_indices,
        pcurve_indices,
    } = request;
    let composes = boundary.composes_model_curve();
    let mut model_children = Vec::new();
    let mut pcurve_children = Vec::new();
    // A boundary that starts inside its first coedge writes that coedge in
    // two parts: the part after the cut first, the part before it last.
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
            EntityStatus::ParameterCurve,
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
    if sense == Sense::Forward {
        let mut entity = curve_entity(
            ctx,
            geometry.solved().ok_or_else(|| {
                CodecError::NotImplemented("IGES carrier has no solved geometry".into())
            })?,
            Some(span),
            version,
        )?;
        entity.status = EntityStatus::PhysicallyDependent;
        return Ok(entity);
    }
    let reversed_span = CurveSpan {
        range: span.range,
        start: span.end,
        end: span.start,
    };
    let mut entity = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_)) => curve_entity(
            ctx,
            geometry.solved().ok_or_else(|| {
                CodecError::NotImplemented("IGES carrier has no solved geometry".into())
            })?,
            Some(&reversed_span),
            version,
        )?,
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs)) => {
            let (reversed, range) = reverse_nurbs(nurbs, span.range)?;
            let reversed_span = CurveSpan {
                range,
                ..reversed_span
            };
            curve_entity(
                ctx,
                &SolvedCurveGeometry::Nurbs(reversed),
                Some(&reversed_span),
                version,
            )?
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
            let center = circle_curve.center().get();
            let axis = circle_curve.frame().axis().as_raw();
            let ref_direction = circle_curve.frame().reference().as_raw();
            let radius = circle_curve.radius();
            let reversed = crate::entities::curve_conversion::circular_arc_nurbs(
                center,
                *axis,
                *ref_direction,
                radius,
                span.range.get(),
            )
            .map_err(|error| CodecError::malformed(format_args!("circular: {error}")))?
            .ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "IGES reversed circular edge span is not convertible ({span:?})"
                ))
            })?;
            let (reversed, range) = reverse_nurbs(&reversed, span.range)?;
            let reversed_span = CurveSpan {
                range,
                ..reversed_span
            };
            curve_entity(
                ctx,
                &SolvedCurveGeometry::Nurbs(reversed),
                Some(&reversed_span),
                version,
            )?
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
            let center = ellipse_curve.center().get();
            let axis = ellipse_curve.frame().axis().as_raw();
            let major_direction = ellipse_curve.frame().reference().as_raw();
            let major_radius = ellipse_curve.major_radius();
            let minor_radius = ellipse_curve.minor_radius();
            let reversed = crate::entities::curve_conversion::elliptical_arc_nurbs(
                center,
                *axis,
                *major_direction,
                major_radius,
                minor_radius,
                span.range.get(),
            )
            .map_err(|error| CodecError::malformed(format_args!("elliptical: {error}")))?
            .ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "IGES reversed elliptical edge span is not convertible ({span:?})"
                ))
            })?;
            let (reversed, range) = reverse_nurbs(&reversed, span.range)?;
            let reversed_span = CurveSpan {
                range,
                ..reversed_span
            };
            curve_entity(
                ctx,
                &SolvedCurveGeometry::Nurbs(reversed),
                Some(&reversed_span),
                version,
            )?
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Parabola(parabola_curve)) => {
            let vertex = parabola_curve.vertex().get();
            let axis = parabola_curve.frame().axis().as_raw();
            let major_direction = parabola_curve.frame().reference().as_raw();
            let focal_distance = parabola_curve.focal_distance();
            let reversed = crate::entities::curve_conversion::parabolic_arc_nurbs(
                vertex,
                *axis,
                *major_direction,
                focal_distance,
                span.range.get(),
            )
            .map_err(|error| CodecError::malformed(format_args!("parabolic: {error}")))?
            .ok_or_else(|| {
                CodecError::NotImplemented(format!(
                    "IGES reversed parabolic edge span is not convertible ({span:?})"
                ))
            })?;
            let (reversed, range) = reverse_nurbs(&reversed, span.range)?;
            let reversed_span = CurveSpan {
                range,
                ..reversed_span
            };
            curve_entity(
                ctx,
                &SolvedCurveGeometry::Nurbs(reversed),
                Some(&reversed_span),
                version,
            )?
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline)) => {
            let values = polyline_parameters(polyline)?;
            let original = NurbsCurve::from_lanes(
                1,
                polyline_knots(&values),
                polyline.points().collect(),
                None,
                false,
            )
            .map_err(|error| CodecError::malformed(format_args!("polyline: {error}")))?;
            let (reversed, range) = reverse_nurbs(&original, span.range)?;
            let reversed_span = CurveSpan {
                range,
                ..reversed_span
            };
            curve_entity(
                ctx,
                &SolvedCurveGeometry::Nurbs(reversed),
                Some(&reversed_span),
                version,
            )?
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(hyperbola_curve)) => {
            // Reversing the frame axis maps p(u) to p(-u).
            let mut frame = *hyperbola_curve.frame();
            frame.reverse_axis();
            let reversed_geometry = CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
                cadmpeg_ir::geometry::analytic::HyperbolaCurve::new(
                    hyperbola_curve.center(),
                    frame,
                    hyperbola_curve.major_radius(),
                    hyperbola_curve.minor_radius(),
                ),
            ));
            let reversed_range =
                FiniteVector::new([-span.range[1], -span.range[0]]).ok_or_else(|| {
                    CodecError::Malformed("IGES curve parameter range is invalid".into())
                })?;
            let reversed_span = CurveSpan {
                range: reversed_range,
                start: span.end,
                end: span.start,
            };
            curve_entity(
                ctx,
                reversed_geometry.solved().ok_or_else(|| {
                    CodecError::NotImplemented("IGES carrier has no solved geometry".into())
                })?,
                Some(&reversed_span),
                version,
            )?
        }
        _ => {
            return Err(CodecError::NotImplemented(format!(
                "IGES reversed Type 142 edge carrier is unsupported ({geometry:?})"
            )))
        }
    };
    entity.status = EntityStatus::PhysicallyDependent;
    Ok(entity)
}

fn procedural_pcurve_source_map(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    surface_id: &SurfaceId,
) -> Result<Option<(f64, f64, f64, f64)>, CodecError> {
    let ir = index.ir;
    let Some(construction) = index
        .surfaces
        .get(surface_id.as_str())
        .and_then(|surface| surface.geometry.procedural_construction())
    else {
        return Ok(None);
    };
    let Some(procedural) = ir
        .geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| procedural.id == *construction)
    else {
        return Ok(None);
    };
    let (directrix, fallback_interval) = match procedural.definition() {
        ProceduralSurfaceDefinition::Extrusion(definition_payload) => {
            let directrix = definition_payload.directrix();
            let parameter_interval = definition_payload
                .parameter_interval()
                .map(cadmpeg_ir::units::FiniteVector::get);
            (directrix, parameter_interval.unwrap_or([0.0, 1.0]))
        }
        ProceduralSurfaceDefinition::Revolution(definition_payload) => {
            let directrix = definition_payload.directrix();
            let parameter_interval = definition_payload
                .parameter_interval()
                .map(IncreasingParameterInterval::endpoints);
            (directrix, parameter_interval.unwrap_or([0.0, 1.0]))
        }
        _ => return Ok(None),
    };
    let source_curve = index
        .curves
        .get(directrix.as_str())
        .copied()
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES procedural surface directrix {directrix} is missing"
            ))
        })?;
    let geometry = flatten_curve(solved_curve(source_curve)?)?;
    let carrier_interval = construction_carrier_interval(
        ctx,
        ir,
        directrix,
        &geometry,
        procedural,
        fallback_interval,
    )?;
    let mut u_map;
    let mut v_map = (1.0, 0.0);
    match procedural.definition() {
        ProceduralSurfaceDefinition::Extrusion(definition_payload) => {
            let parameter_interval = definition_payload
                .parameter_interval()
                .map(cadmpeg_ir::units::FiniteVector::get);
            {
                let source_interval = if curve_is_line(source_curve) {
                    parameter_interval.unwrap_or([0.0, 1.0])
                } else {
                    parameter_interval.unwrap_or(carrier_interval)
                };
                u_map =
                    affine_parameter_map(carrier_interval, source_interval).ok_or_else(|| {
                        CodecError::Malformed(
                            "IGES procedural surface parameter domains are invalid".into(),
                        )
                    })?;
            }
        }
        ProceduralSurfaceDefinition::Revolution(definition_payload) => {
            let angular_interval = definition_payload.angular_interval().endpoints();
            let angular_parameter_interval = definition_payload
                .angular_parameter_interval()
                .map(IncreasingParameterInterval::endpoints);
            let parameter_interval = definition_payload
                .parameter_interval()
                .map(IncreasingParameterInterval::endpoints);
            let transposed = definition_payload.transposed();
            {
                let source_interval = if curve_is_line(source_curve) {
                    parameter_interval.unwrap_or([0.0, 1.0])
                } else {
                    parameter_interval.unwrap_or(carrier_interval)
                };
                u_map =
                    affine_parameter_map(carrier_interval, source_interval).ok_or_else(|| {
                        CodecError::Malformed(
                            "IGES procedural surface parameter domains are invalid".into(),
                        )
                    })?;
                if let Some(parameter_interval) = angular_parameter_interval {
                    v_map = affine_parameter_map(angular_interval, parameter_interval).ok_or_else(
                        || {
                            CodecError::Malformed(
                                "IGES procedural surface angular domains are invalid".into(),
                            )
                        },
                    )?;
                }
                if *transposed {
                    std::mem::swap(&mut u_map, &mut v_map);
                }
            }
        }
        _ => return Ok(None),
    }
    Ok(Some((u_map.0, u_map.1, v_map.0, v_map.1)))
}

fn source_pcurve(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    pcurve: &Pcurve,
) -> Result<Pcurve, CodecError> {
    let mut parameter_map = None;
    for surface_id in index.pcurve_support_surfaces(pcurve.id.as_str()) {
        let candidate =
            procedural_pcurve_source_map(ctx, index, surface_id)?.unwrap_or((1.0, 0.0, 1.0, 0.0));
        if parameter_map.is_some_and(|existing| existing != candidate) {
            return Err(CodecError::NotImplemented(format!(
                "IGES pcurve {} is shared by incompatible procedural surface parameterizations",
                pcurve.id
            )));
        }
        parameter_map = Some(candidate);
    }
    let Some((u_factor, u_offset, v_factor, v_offset)) = parameter_map else {
        return Ok(pcurve.clone());
    };
    let mut pcurve = pcurve.clone();
    let PcurveGeometry::Nurbs { nurbs } = &mut pcurve.geometry else {
        if (u_factor, u_offset, v_factor, v_offset) == (1.0, 0.0, 1.0, 0.0) {
            return Ok(pcurve);
        }
        let chart = cadmpeg_ir::transform::Transform2::affine([
            [u_factor, 0.0, u_offset],
            [0.0, v_factor, v_offset],
        ])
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
            cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(
                point.u.mul_add(u_factor, u_offset),
                point.v.mul_add(v_factor, v_offset),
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

fn oriented_pcurve_entity(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    pcurve: &Pcurve,
) -> Result<Entity, CodecError> {
    let id = pcurve.id.as_str();
    let pcurve = source_pcurve(ctx, index, pcurve)?;
    let range = pcurve.parameter_range().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES semantic writer requires a parameter range for pcurve {}",
            pcurve.id
        ))
    })?;
    let nurbs = lifted_pcurve(&pcurve, range)?;
    let (reversed, range) = reverse_nurbs(&nurbs, range)?;
    let mut entity = encode_nurbs(ctx, &reversed, range, "PCURVE")?;
    entity.restates.push(id.to_owned());
    Ok(entity)
}

fn reverse_nurbs(
    nurbs: &NurbsCurve,
    range: FiniteVector<2>,
) -> Result<(NurbsCurve, FiniteVector<2>), CodecError> {
    let [start, end] = nurbs_domain(nurbs)?;
    let invalid =
        || CodecError::Malformed("IGES reversed NURBS domain or parameter range is invalid".into());
    let [range_start, range_end] = range.finite_components();
    if range_start > range_end || range_start < start || range_end > end {
        return Err(invalid());
    }
    let reflect = |parameter| {
        cadmpeg_ir::math::reflect_parameter(parameter, start, end).ok_or_else(|| {
            CodecError::malformed("IGES reversed NURBS knot or parameter is non-finite")
        })
    };
    let knots = nurbs
        .knots()
        .finite_knots()
        .rev()
        .map(|parameter| reflect(parameter).map(FiniteReal::get))
        .collect::<Result<Vec<_>, _>>()?;
    let reversed_range = FiniteVector::from([reflect(range_end)?, reflect(range_start)?]);
    let mut poles = nurbs.pole_rows().clone();
    poles.reverse();
    let reversed = NurbsCurve::new(nurbs.degree(), knots, poles, nurbs.periodic())
        .map_err(|error| CodecError::malformed(format_args!("reversed NURBS: {error}")))?;
    Ok((reversed, reversed_range))
}

fn pcurve_entity(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
    pcurve: &Pcurve,
) -> Result<Entity, CodecError> {
    let id = pcurve.id.as_str();
    let pcurve = source_pcurve(ctx, index, pcurve)?;
    let range = pcurve.parameter_range().ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "IGES semantic writer requires a parameter range for pcurve {}",
            pcurve.id
        ))
    })?;
    let mut entity = encode_nurbs(ctx, &lifted_pcurve(&pcurve, range)?, range, "PCURVE")?;
    entity.restates.push(id.to_owned());
    Ok(entity)
}

/// The pcurve as a NURBS curve in the plane z = 0. A NURBS or a line keeps
/// its parameterization; a line over `range` is the degree-1 curve between
/// its points at the range ends. A circle, an ellipse, or a placement of a
/// pcurve is stated by [`placed_pcurves::lifted`].
fn lifted_pcurve(pcurve: &Pcurve, range: FiniteVector<2>) -> Result<NurbsCurve, CodecError> {
    let malformed =
        |error: NurbsError| CodecError::malformed(format_args!("pcurve {}: {error}", pcurve.id));
    match &pcurve.geometry {
        PcurveGeometry::Nurbs { nurbs } => nurbs
            .lift(|point| Point3::new(point.u, point.v, 0.0))
            .map_err(malformed),
        PcurveGeometry::Line(line) => {
            let origin = line.origin().as_raw();
            let direction = line.direction().as_raw();
            let [start, end] = range.finite_components().map(FiniteReal::get);
            let at = |parameter: f64| {
                Point3::new(
                    origin.u + parameter * direction.u,
                    origin.v + parameter * direction.v,
                    0.0,
                )
            };
            NurbsCurve::from_lanes(
                1,
                vec![start, start, end, end],
                vec![at(start), at(end)],
                None,
                false,
            )
            .map_err(malformed)
        }
        geometry => placed_pcurves::lifted(pcurve.id.as_str(), geometry, range, &|point| point),
    }
}

fn reference_marker(index: usize) -> String {
    format!("@R{index}@")
}

/// The Directory Entry sequence number of each entity, after the Type 124
/// entity that precedes each placed entity.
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

fn resolve_entity_references(entities: &mut [Entity]) -> Result<(), CodecError> {
    let directory_sequences = directory_sequences(entities)?;
    for entity in entities {
        let mut resolved = Vec::new();
        let mut index = 0;
        while index < entity.parameter_body.len() {
            if entity.parameter_body[index] == b'@'
                && entity.parameter_body.get(index + 1) == Some(&b'R')
            {
                let Some(end_offset) = entity.parameter_body[index + 2..]
                    .iter()
                    .position(|byte| *byte == b'@')
                else {
                    return Err(CodecError::Malformed(
                        "IGES entity contains an unterminated pointer reference".into(),
                    ));
                };
                let end = index + 2 + end_offset;
                let target = std::str::from_utf8(&entity.parameter_body[index + 2..end])
                    .ok()
                    .and_then(|value| value.parse::<usize>().ok())
                    .ok_or_else(|| {
                        CodecError::Malformed(
                            "IGES entity contains an invalid pointer reference".into(),
                        )
                    })?;
                let sequence = directory_sequences.get(target).copied().ok_or_else(|| {
                    CodecError::Malformed("IGES pointer reference targets no entity".into())
                })?;
                resolved.extend_from_slice(sequence.to_string().as_bytes());
                index = end + 1;
            } else {
                resolved.push(entity.parameter_body[index]);
                index += 1;
            }
        }
        entity.parameter_body = resolved;
    }
    Ok(())
}

fn same_range(left: [f64; 2], right: [f64; 2]) -> bool {
    left.into_iter().zip(right).all(|(left, right)| {
        (left - right).abs() <= left.abs().max(right.abs()).max(1.0) * EPS_WRITE_DEGENERATE
    })
}

/// The ISOP flag of a pcurve use: the stated flag, else whether the pcurve is
/// a parameter-space line or NURBS of constant u or constant v.
fn isoparametric_flag(pcurve_use: &PcurveUse, index: &TopologyIndex<'_>) -> i32 {
    i32::from(pcurve_use.isoparametric.unwrap_or_else(|| {
        index
            .pcurves
            .get(pcurve_use.pcurve.as_str())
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

/// Whether `points` share one u value or one v value.
fn one_parameter_constant(points: &[Point2]) -> bool {
    points.first().is_some_and(|first| {
        points.iter().all(|point| point.u == first.u)
            || points.iter().all(|point| point.v == first.v)
    })
}

fn validate_brep_pcurve_uses(
    orientation: &PcurveOrientationContext<'_, '_>,
    uses: &[PcurveUse],
) -> Result<(), CodecError> {
    for pcurve_use in uses {
        let pcurve = orientation
            .index
            .pcurves
            .get(pcurve_use.pcurve.as_str())
            .copied()
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "IGES B-rep {} references missing pcurve {}",
                    orientation.owner, pcurve_use.pcurve
                ))
            })?;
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
        pcurve_entity(orientation.ctx, orientation.index, pcurve)?;
    }
    orientation.validate(uses)
}

/// The directions of one coedge's pcurve uses relative to its edge curve.
#[derive(Clone, Copy)]
struct UseDirection {
    /// The coedge's traversal.
    traversal: Sense,
    /// The direction in which the owning entity writes the uses.
    written: Sense,
}

impl UseDirection {
    /// Uses written in the coedge's traversal direction.
    const fn traversed(traversal: Sense) -> Self {
        Self {
            traversal,
            written: traversal,
        }
    }
}

/// The fraction of a range that the steps comparing a closed pcurve chain
/// with its edge take from their starts.
const CLOSED_CHAIN_STEP: f64 = 1.0e-6;

/// The value of an evaluation, `None` where it has none, and the refusal of
/// a resource limit.
fn evaluated<T, P>(result: Result<T, EvaluationFailure<P>>) -> Result<Option<T>, CodecError> {
    match result {
        Ok(value) => Ok(Some(value)),
        Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
        Err(_) => Ok(None),
    }
}

struct PcurveOrientationContext<'a, 'c> {
    ctx: &'c DecodeContext<'c>,
    index: &'a TopologyIndex<'a>,
    surface: &'a SurfaceGeometry,
    natural_start: Point3,
    natural_end: Point3,
    direction: UseDirection,
    tolerance: f64,
    owner: &'a str,
    /// The coedge whose uses the context orients, or `None` for the uses at
    /// a pole vertex.
    coedge: Option<&'a Coedge>,
}

impl<'a> PcurveOrientationContext<'a, '_> {
    fn validate(&self, uses: &[PcurveUse]) -> Result<(), CodecError> {
        self.orientation(uses).map(|_| ())
    }

    /// The direction of the pcurve chain relative to the edge curve. The
    /// chain runs along the coedge's traversal or against it.
    fn orientation(&self, uses: &[PcurveUse]) -> Result<Sense, CodecError> {
        let traversal = self.direction.traversal;
        if uses.is_empty() {
            return Ok(traversal);
        }
        let tolerance = effective_topology_tolerance(self.tolerance);
        let mapped = self.map(uses)?;
        let (directed_start, directed_end) = if traversal == Sense::Forward {
            (self.natural_start, self.natural_end)
        } else {
            (self.natural_end, self.natural_start)
        };
        let along = pcurve_chain_matches(&mapped, directed_start, directed_end, tolerance);
        let against = pcurve_chain_matches(&mapped, directed_end, directed_start, tolerance);
        if along && against {
            if let Some(natural) = self.closed_chain_runs_along(uses)? {
                return Ok(if natural {
                    Sense::Forward
                } else {
                    Sense::Reversed
                });
            }
        }
        if along {
            return Ok(traversal);
        }
        if against {
            return Ok(match traversal {
                Sense::Forward => Sense::Reversed,
                Sense::Reversed => Sense::Forward,
            });
        }
        Err(CodecError::malformed(format_args!(
            "IGES {} pcurve chain endpoints disagree with its directed support edge",
            self.owner
        )))
    }

    /// Whether the one use of a coedge's chain runs along the natural
    /// direction of its edge, where both ends of the chain meet both ends of
    /// the edge: whether the chain's model-space point a millionth of its
    /// range from its start lies nearer the edge's point a millionth of its
    /// span from its start than the one a millionth of its span from its end.
    /// `None` for the uses at a pole, a chain of another number of uses, a
    /// point that cannot be evaluated, or a point as near both.
    fn closed_chain_runs_along(&self, uses: &[PcurveUse]) -> Result<Option<bool>, CodecError> {
        let ([pcurve_use], Some(coedge)) = (uses, self.coedge) else {
            return Ok(None);
        };
        let Some(edge) = self.index.edges.get(coedge.edge.as_str()).copied() else {
            return Ok(None);
        };
        let Some(curve) = edge
            .curve()
            .and_then(|curve| self.index.curves.get(curve.as_str()))
            .copied()
        else {
            return Ok(None);
        };
        let geometry = flatten_curve(solved_curve(curve)?)?;
        let span = edge_span(self.ctx, self.index, edge, &geometry)?;
        let [edge_start, edge_end] = span.range.finite_components().map(FiniteReal::get);
        let step = (edge_end - edge_start) * CLOSED_CHAIN_STEP;
        let edge_point = |parameter: f64| {
            evaluated(cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(self.ctx),
                &geometry,
                parameter,
            ))
        };
        let (Some(forward), Some(backward)) =
            (edge_point(edge_start + step)?, edge_point(edge_end - step)?)
        else {
            return Ok(None);
        };
        let Some(pcurve) = self.index.pcurves.get(pcurve_use.pcurve.as_str()).copied() else {
            return Ok(None);
        };
        let [from, to] = match &pcurve_use.parameter_range {
            Some(range) => range.endpoints(),
            None => match pcurve.parameter_range() {
                Some(range) => range.finite_components().map(FiniteReal::get),
                None => return Ok(None),
            },
        };
        let Some(uv) = evaluated(cadmpeg_ir::eval::decode::pcurve_uv(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(self.ctx),
            &pcurve.geometry,
            from + (to - from) * CLOSED_CHAIN_STEP,
        ))?
        else {
            return Ok(None);
        };
        let Some(probe) = evaluated(model_surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(self.ctx),
            &self.index.model,
            self.surface,
            uv.u,
            uv.v,
        ))?
        else {
            return Ok(None);
        };
        let (along, against) = (
            probe.distance(forward.get()),
            probe.distance(backward.get()),
        );
        Ok((along != against).then_some(along < against))
    }

    fn map(&self, uses: &[PcurveUse]) -> Result<Vec<(Point3, Point3)>, CodecError> {
        let mut mapped = Vec::new();
        for pcurve_use in uses {
            let pcurve = self
                .index
                .pcurves
                .get(pcurve_use.pcurve.as_str())
                .copied()
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES {} references missing pcurve {}",
                        self.owner, pcurve_use.pcurve
                    ))
                })?;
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
            // A non-finite pcurve point is evaluated on the support as a finite
            // one is.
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
            // Both ends are refused outside the support before either is
            // refused as non-finite.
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
                (end, start)
            } else {
                (start, end)
            });
        }
        Ok(mapped)
    }

    /// The written uses of the chain that `orientation` resolves.
    fn written_uses(&self, uses: &'a [PcurveUse]) -> Result<Vec<WrittenPcurveUse<'a>>, CodecError> {
        let chain = self.orientation(uses)?;
        self.written_uses_for_chain(chain, uses)
    }

    /// The uses of a chain in direction `chain`, in the written order. A use
    /// that the written direction traverses backward references a reversed
    /// copy of its pcurve.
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
                let pcurve = self
                    .index
                    .pcurves
                    .get(pcurve_use.pcurve.as_str())
                    .copied()
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "IGES {} references missing pcurve {}",
                            self.owner, pcurve_use.pcurve
                        ))
                    })?;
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

/// The entity that a written use of a curve or a pcurve references.
#[derive(Clone, Copy, PartialEq, Eq)]
enum CarrierEntity {
    /// The stored entity of the carrier.
    Stored,
    /// A reversed copy of the carrier, written for the use.
    ReversedCopy,
}

/// One pcurve use in written order with the entity that it references.
struct WrittenPcurveUse<'ir> {
    pcurve_use: &'ir PcurveUse,
    pcurve: &'ir Pcurve,
    entity: CarrierEntity,
}

/// The ids of the pcurves whose stored entities `uses` reference.
fn stored_pcurve_ids<'ir>(
    uses: impl IntoIterator<Item = &'ir WrittenPcurveUse<'ir>>,
) -> impl Iterator<Item = &'ir str> {
    uses.into_iter()
        .filter(|written| written.entity == CarrierEntity::Stored)
        .map(|written| written.pcurve.id.as_str())
}

/// The entity of each written pcurve use. A reversed copy is appended to
/// `entities`.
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
                    entities.push(oriented_pcurve_entity(ctx, records, written.pcurve)?);
                    index
                }
            };
            Ok((written.pcurve_use, index))
        })
        .collect()
}

/// The number of reversed pcurve copies that a chain in direction `chain`
/// takes when its uses are written in direction `written`.
fn reversed_pcurve_copies(chain: Sense, written: Sense, uses: &[PcurveUse]) -> usize {
    uses.iter()
        .filter(|pcurve_use| takes_reversed_copy(chain, written, pcurve_use))
        .count()
}

/// Whether a use of a chain in direction `chain`, written in direction
/// `written`, traverses its pcurve backward.
fn takes_reversed_copy(chain: Sense, written: Sense, pcurve_use: &PcurveUse) -> bool {
    (chain != written) ^ use_runs_backward(pcurve_use)
}

/// Whether a coedge traverses its pcurve backward: its use states a
/// decreasing interval.
fn use_runs_backward(pcurve_use: &PcurveUse) -> bool {
    pcurve_use.parameter_range.is_some_and(|range| {
        let [start, end] = range.endpoints();
        end < start
    })
}

fn pcurve_chain_matches(
    mapped: &[(Point3, Point3)],
    expected_start: Point3,
    expected_end: Point3,
    tolerance: f64,
) -> bool {
    mapped
        .first()
        .is_some_and(|(start, _)| same_point_with_tolerance(*start, expected_start, tolerance))
        && mapped
            .last()
            .is_some_and(|(_, end)| same_point_with_tolerance(*end, expected_end, tolerance))
        && mapped
            .windows(2)
            .all(|pair| same_point_with_tolerance(pair[0].1, pair[1].0, tolerance))
}

fn same_point(left: Point3, right: Point3) -> bool {
    same_float(left.x, right.x) && same_float(left.y, right.y) && same_float(left.z, right.z)
}

fn same_point_with_tolerance(left: Point3, right: Point3, explicit_tolerance: f64) -> bool {
    same_point(left, right)
        || (explicit_tolerance.is_finite()
            && explicit_tolerance > 0.0
            && left.distance(right) <= explicit_tolerance)
}

fn topology_edge_explicit_tolerance(records: &impl ModelRecords, edge: &Edge) -> f64 {
    let mut tolerance = edge
        .tolerance
        .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get);
    for vertex_id in edge.vertices() {
        if let Some(vertex) = records.vertex(vertex_id.as_str()) {
            tolerance = tolerance.max(
                vertex
                    .tolerance
                    .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get),
            );
        }
    }
    tolerance
}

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
        .map(effective_topology_tolerance)
        .fold(cadmpeg_ir::units::COINCIDENCE_TOLERANCE, f64::max);
    let endpoint_scale = generated_endpoint_coordinate_scale(ctx, index)?;
    Ok(topology_tolerance.max(endpoint_scale * WRITER_ENDPOINT_RELATIVE_TOLERANCE))
}

fn minimum_resolution_for_output(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
) -> Result<f64, CodecError> {
    let generated = generated_minimum_resolution(ctx, index)?;
    Ok(generated.max(index.ir.tolerances.linear.get()))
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

fn effective_topology_tolerance(explicit_tolerance: f64) -> f64 {
    if explicit_tolerance.is_finite() {
        explicit_tolerance.max(cadmpeg_ir::units::COINCIDENCE_TOLERANCE)
    } else {
        cadmpeg_ir::units::COINCIDENCE_TOLERANCE
    }
}

fn generated_endpoint_coordinate_scale(
    ctx: &DecodeContext<'_>,
    index: &TopologyIndex<'_>,
) -> Result<f64, CodecError> {
    let mut scale = 1.0_f64;
    for edge in &index.ir.geometry.edges {
        for vertex_id in edge.vertices() {
            if let Some(point) = vertex_position(index, vertex_id) {
                scale = scale.max(point_coordinate_scale(point));
            }
        }
        let Some(curve_id) = edge.curve() else {
            continue;
        };
        let Some(range) = edge.param_range() else {
            continue;
        };
        let Some(curve) = index.curves.get(curve_id.as_str()) else {
            continue;
        };
        for parameter in range {
            if let Some(point) = finite_or_refusal(cadmpeg_ir::eval::decode::curve_point(
                cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
                &curve.geometry,
                parameter,
            ))? {
                scale = scale.max(point_coordinate_scale(point));
            }
        }
    }
    Ok(scale)
}

fn point_coordinate_scale(point: FinitePoint3) -> f64 {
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

/// Refuses a body the writer cannot place and a vertex whose point is
/// missing. Model content the file has no place for is not refused: the
/// coverage declares it `Omitted`, and the export wrapper charges it.
fn reject_unsupported_model(ir: &CadIr) -> Result<(), Unwritten> {
    for vertex in &ir.geometry.vertices {
        if !ir
            .geometry
            .points
            .iter()
            .any(|point| point.id == vertex.point)
        {
            return Err(naming(vertex.id.as_str())(CodecError::malformed(
                format_args!(
                    "IGES vertex {} references missing point {}",
                    vertex.id, vertex.point
                ),
            )));
        }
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
    directrix: &CurveId,
    geometry: &CurveGeometry,
    procedural: &cadmpeg_ir::geometry::ProceduralSurface,
    fallback: [f64; 2],
) -> Result<[f64; 2], CodecError> {
    match procedural
        .record_bounds()
        .map(cadmpeg_ir::geometry::RecordBounds::get)
    {
        None | Some([None, None, _, _]) => {
            if let Some(range) = ir
                .geometry
                .curves
                .iter()
                .find(|curve| curve.id == *directrix)
                .and_then(|curve| curve.parameter_range)
            {
                return Ok(range.endpoints());
            }
            if matches!(
                geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
            ) && ir
                .geometry
                .edges
                .iter()
                .any(|edge| edge.curve() == Some(directrix))
            {
                curve_reference_span(ctx, ir, directrix, geometry).map(|span| span.range.get())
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

/// Writes `point` as a Type 116 entity and returns whether it did; a
/// physically dependent point is withheld with a loss.
fn append_free_point_entity(
    entities: &mut Vec<Entity>,
    point: &cadmpeg_ir::topology::Point,
    ownership: &ownership::SourceOwnership<'_>,
    losses: &mut Vec<LossNote>,
) -> bool {
    let status = ownership.status(point.source_object.as_ref());
    if status.is_physically_dependent() {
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
    surface: &Surface,
    version: crate::IgesVersion,
    ownership: &ownership::SourceOwnership<'_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<usize>, CodecError> {
    let Some(status) = ownership.surface_status(surface) else {
        report_unowned_support(losses, surface.id.as_str());
        return Ok(None);
    };
    let base_index = entities.len();
    let mut additions = surface_entities_for_ir(ctx, ir, surface, base_index, version)?;
    restate(&mut additions, surface.id.as_str());
    if let Some(entity) = additions.last_mut() {
        entity.status = status;
        entity
            .restates
            .extend(native_construction_curves(ir, surface)?);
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
    surface: &Surface,
    base_index: usize,
    version: crate::IgesVersion,
) -> Result<Vec<Entity>, CodecError> {
    let geometry = &surface.geometry;
    if let Some(solved) = geometry.solved() {
        if let SolvedSurfaceGeometry::Nurbs(nurbs) = solved {
            let construction = geometry.procedural_construction().and_then(|id| {
                ir.geometry
                    .procedural_surfaces
                    .iter()
                    .find(|row| row.id == *id)
            });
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
            let procedural = ir
                .geometry
                .procedural_surfaces
                .iter()
                .find(|candidate| candidate.id == *construction)
                .ok_or_else(|| {
                    CodecError::malformed(format_args!(
                        "IGES procedural surface construction {construction} is missing"
                    ))
                })?;
            match procedural.definition() {
                ProceduralSurfaceDefinition::Revolution(_) => {
                    revolution_surface_entities(ctx, ir, construction, base_index, version)
                }
                ProceduralSurfaceDefinition::Extrusion(_) => {
                    extrusion_surface_entities(ctx, ir, construction, base_index, version)
                }
                _ => Err(CodecError::NotImplemented(
                    "IGES semantic writer only encodes procedural Revolution and Extrusion surfaces as native entities".into(),
                )),
            }
        }
        SurfaceGeometry::Solved(geometry) => surface_entities(ctx, geometry, base_index, version),
    }
}

fn extrusion_surface_entities(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
    base_index: usize,
    version: crate::IgesVersion,
) -> Result<Vec<Entity>, CodecError> {
    let procedural = ir
        .geometry
        .procedural_surfaces
        .iter()
        .find(|candidate| candidate.id == *construction)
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
    let [start_parameter, terminate_parameter] = parameter_interval.get();
    if start_parameter >= terminate_parameter {
        return Err(CodecError::Malformed(
            "IGES Type 122 directrix parameter interval is invalid".into(),
        ));
    }
    if direction.norm() <= 0.0 {
        return Err(CodecError::Malformed(
            "IGES Type 122 sweep direction must be finite and non-zero".into(),
        ));
    }
    let source_curve = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *directrix)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES Type 122 directrix {directrix} is missing"
            ))
        })?;
    let geometry = flatten_curve(solved_curve(source_curve)?)?;
    let carrier_interval = construction_carrier_interval(
        ctx,
        ir,
        directrix,
        &geometry,
        procedural,
        [start_parameter, terminate_parameter],
    )?;
    let (start, end) = if matches!(
        &geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { .. })
    ) {
        let span = curve_reference_span(ctx, ir, directrix, &geometry)?;
        if !same_range(span.range.get(), [start_parameter, terminate_parameter]) {
            return Err(CodecError::NotImplemented(
                "IGES Type 122 composite directrix range is not its canonical Type 102 range"
                    .into(),
            ));
        }
        (
            admitted_point(span.start, "Type 122 directrix start")?,
            admitted_point(span.end, "Type 122 directrix terminate")?,
        )
    } else {
        let evaluation_interval = if matches!(
            &geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
        ) {
            carrier_interval
        } else {
            [start_parameter, terminate_parameter]
        };
        // A directrix end outside the finite range is refused as the composite
        // directrix's non-finite end is.
        let directrix_end = |parameter, label: &str| match cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
            &geometry,
            parameter,
        ) {
            Ok(point) => Ok(point),
            Err(EvaluationFailure::NonFinite(_)) => Err(non_finite_point(label)),
            Err(EvaluationFailure::NoValue | EvaluationFailure::WorkExhausted) => Err(
                CodecError::malformed(format_args!("IGES {label} cannot be evaluated")),
            ),
            Err(EvaluationFailure::ResourceLimit(limit)) => Err(limit.into()),
        };
        (
            directrix_end(evaluation_interval[0], "Type 122 directrix start")?,
            directrix_end(evaluation_interval[1], "Type 122 directrix terminate")?,
        )
    };
    let inferred_target = admitted_point(
        start.translated(direction.get(), 1.0),
        "Type 122 inferred terminate point",
    )?;
    let target = native_position.unwrap_or(inferred_target);
    if !same_point(target.get(), inferred_target.get()) {
        return Err(CodecError::Malformed(
            "IGES Type 122 native terminate point disagrees with its sweep direction".into(),
        ));
    }

    let directrix_span = CurveSpan {
        range: parameter_interval,
        start: start.get(),
        end: end.get(),
    };
    let mut entities = Vec::new();
    let directrix_local_index = append_curve_entity(
        ctx,
        &mut entities,
        ir,
        CurveEntityRequest {
            version,
            curve_id: directrix,
            geometry: &geometry,
            span: Some(&directrix_span),
            sense: Sense::Forward,
            status: EntityStatus::PhysicallyDependent,
            reference_offset: base_index,
        },
    )?;
    let directrix_index = base_index
        .checked_add(directrix_local_index)
        .ok_or_else(|| CodecError::Malformed("IGES entity index overflows".into()))?;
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
    /// `0 < sweep < TAU`. The writer states this sweep unchanged.
    Partial(f64),
    /// `TAU <= sweep <= TAU + ANGULAR_TOLERANCE`. The writer states `TAU`.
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

    /// Returns the terminate angle that the Type 120 record states.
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
    construction: &cadmpeg_ir::ids::ProceduralSurfaceId,
    base_index: usize,
    version: crate::IgesVersion,
) -> Result<Vec<Entity>, CodecError> {
    let procedural = ir
        .geometry
        .procedural_surfaces
        .iter()
        .find(|candidate| candidate.id == *construction)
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
    let source_curve = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *directrix)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES Type 120 generatrix {directrix} is missing"
            ))
        })?;
    let geometry = flatten_curve(solved_curve(source_curve)?)?;
    let carrier_interval = construction_carrier_interval(
        ctx,
        ir,
        directrix,
        &geometry,
        procedural,
        [start_parameter, terminate_parameter],
    )?;
    let evaluation_interval = if matches!(
        &geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Line(_))
    ) {
        carrier_interval
    } else {
        [start_parameter, terminate_parameter]
    };
    let start = cadmpeg_ir::eval::decode::curve_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
        &geometry,
        evaluation_interval[0],
    )
    .map_err(|failure| match failure {
        EvaluationFailure::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
        EvaluationFailure::NoValue
        | EvaluationFailure::NonFinite(_)
        | EvaluationFailure::WorkExhausted => {
            CodecError::Malformed("IGES Type 120 generatrix start cannot be evaluated".into())
        }
    })?;
    let end = cadmpeg_ir::eval::decode::curve_point(
        cadmpeg_ir::eval::admission::EvaluationAdmission::Write(ctx),
        &geometry,
        evaluation_interval[1],
    )
    .map_err(|failure| match failure {
        EvaluationFailure::ResourceLimit(limit) => CodecError::ResourceLimit(limit),
        EvaluationFailure::NoValue
        | EvaluationFailure::NonFinite(_)
        | EvaluationFailure::WorkExhausted => {
            CodecError::Malformed("IGES Type 120 generatrix terminate cannot be evaluated".into())
        }
    })?;
    let axis_direction = axis_direction.to_unit_length();
    let (axis_geometry, axis_span) =
        match revolution_axis_curve(ir, axis_origin.get(), *axis_direction.as_raw(), None).filter(
            |_| {
                !matches!(
                    source_curve.geometry.solved(),
                    Some(SolvedCurveGeometry::Transformed(_))
                )
            },
        ) {
            Some(axis) => {
                let geometry = flatten_curve(solved_curve(axis)?)?;
                let span = curve_reference_span(ctx, ir, &axis.id, &geometry)?;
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
        range: FiniteVector::from(cadmpeg_ir::topology::ParameterInterval::from(
            parameter_interval,
        )),
        start: start.get(),
        end: end.get(),
    };
    let directrix_index = base_index
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed("IGES entity index overflows".into()))?;
    Ok(vec![
        curve_entity(
            ctx,
            axis_geometry.solved().ok_or_else(|| {
                CodecError::NotImplemented("IGES carrier has no solved geometry".into())
            })?,
            Some(&axis_span),
            version,
        )?,
        curve_entity(
            ctx,
            geometry.solved().ok_or_else(|| {
                CodecError::NotImplemented("IGES carrier has no solved geometry".into())
            })?,
            Some(&generatrix_span),
            version,
        )?,
        Entity {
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
            transform: None,
            restates: Vec::new(),
            spline_claims: None,
        },
    ])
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
    let u_degree = usize::try_from(nurbs.u_degree())
        .map_err(|_| CodecError::Malformed("IGES surface u degree overflows usize".into()))?;
    let v_degree = usize::try_from(nurbs.v_degree())
        .map_err(|_| CodecError::Malformed("IGES surface v degree overflows usize".into()))?;
    let u_knots = nurbs.u_knots().finite_knots().collect::<Vec<_>>();
    let v_knots = nurbs.v_knots().finite_knots().collect::<Vec<_>>();
    let natural = [
        [u_knots[u_degree], u_knots[u_count]],
        [v_knots[v_degree], v_knots[v_count]],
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
            ctx,
            nurbs,
            [u_range.map(FiniteReal::get), v_range.map(FiniteReal::get)],
        )?
        .ok_or_else(|| {
            CodecError::NotImplemented(
                "IGES cannot exactly restrict this NURBS basis to its active surface domain".into(),
            )
        })?;
        return encode_nurbs_surface(ctx, &cropped, None);
    }
    // The admitted rectangular pole grid already contains this many resident
    // elements, so its dimensions cannot overflow the host address space.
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
        transform: None,
        restates: Vec::new(),
        spline_claims: Some(SplineClaims::Surface {
            surface: surface_as_read(nurbs, polynomial)?,
            ranges: [u_range.map(FiniteReal::get), v_range.map(FiniteReal::get)],
        }),
    })
}

/// The surface that the reader builds from the Type 128 entity of `nurbs`:
/// without weights when they are equal.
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

/// Whether the boundaries at the ends of `fixed_range` lie within the
/// distance `tolerance` of each other at both ends and the midpoint of
/// `varying_range`; `None` where no sample parts and a sample has no
/// evaluated finite point.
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

#[derive(Clone, Copy)]
struct CurveEntityRequest<'a> {
    version: crate::IgesVersion,
    curve_id: &'a CurveId,
    geometry: &'a CurveGeometry,
    span: Option<&'a CurveSpan>,
    sense: Sense,
    status: EntityStatus,
    reference_offset: usize,
}

fn append_curve_entity(
    ctx: &DecodeContext<'_>,
    entities: &mut Vec<Entity>,
    ir: &CadIr,
    request: CurveEntityRequest<'_>,
) -> Result<usize, CodecError> {
    let mut emitter = CurveEntityEmitter {
        ctx,
        entities,
        ir,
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

/// The entities of the constituents of a Type 102 composite curve, without
/// an entity for the composite, or the one entity of any other curve.
fn append_curve_constituents(
    ctx: &DecodeContext<'_>,
    entities: &mut Vec<Entity>,
    ir: &CadIr,
    request: CurveEntityRequest<'_>,
) -> Result<Vec<usize>, CodecError> {
    let CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) = request.geometry
    else {
        return append_curve_entity(ctx, entities, ir, request).map(|index| vec![index]);
    };
    let mut emitter = CurveEntityEmitter {
        ctx,
        entities,
        ir,
        active: BTreeSet::from([request.curve_id.clone()]),
        version: request.version,
        reference_offset: request.reference_offset,
    };
    emitter.append_composite_constituents(segments, request.sense)
}

struct CurveEntityEmitter<'a> {
    ctx: &'a DecodeContext<'a>,
    entities: &'a mut Vec<Entity>,
    ir: &'a CadIr,
    active: BTreeSet<CurveId>,
    version: crate::IgesVersion,
    reference_offset: usize,
}

impl CurveEntityEmitter<'_> {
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
                push_composite_entity_with_reference_offset(
                    self.entities,
                    &children,
                    "COMPOSIT",
                    status,
                    self.reference_offset,
                )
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
        let ordered = if sense == Sense::Forward {
            segments.iter().collect::<Vec<_>>()
        } else {
            segments.iter().rev().collect::<Vec<_>>()
        };
        let mut children = Vec::new();
        for segment in ordered {
            let child = self
                .ir
                .geometry
                .curves
                .iter()
                .find(|curve| curve.id == segment.curve)
                .ok_or_else(|| {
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
    curve_id: &CurveId,
    geometry: &CurveGeometry,
) -> Result<CurveSpan, CodecError> {
    curve_reference_span_inner(ctx, ir, curve_id, geometry, &mut BTreeSet::new())
}

fn curve_reference_span_inner(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    curve_id: &CurveId,
    geometry: &CurveGeometry,
    active: &mut BTreeSet<CurveId>,
) -> Result<CurveSpan, CodecError> {
    if !active.insert(curve_id.clone()) {
        return Err(CodecError::malformed(format_args!(
            "IGES composite curve graph contains a cycle at {curve_id}"
        )));
    }
    let result = match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) => {
            let mut child_spans = Vec::new();
            let mut total = 0.0;
            for segment in segments {
                let child = ir
                    .geometry
                    .curves
                    .iter()
                    .find(|curve| curve.id == segment.curve)
                    .ok_or_else(|| {
                        CodecError::malformed(format_args!(
                            "IGES composite curve {curve_id} references missing child {}",
                            segment.curve
                        ))
                    })?;
                let child_geometry = flatten_curve(solved_curve(child)?)?;
                let child_span =
                    curve_reference_span_inner(ctx, ir, &segment.curve, &child_geometry, active)?;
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
            let matching_edges = ir
                .geometry
                .edges
                .iter()
                .filter(|edge| edge.curve() == Some(curve_id))
                .collect::<Vec<_>>();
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
                        let ends = edge_ends(edge)?;
                        let start = point_position(ir, &vertex_point_id(ir, &ends.start)?)?.get();
                        let end = point_position(ir, &vertex_point_id(ir, &ends.end)?)?.get();
                        let edge_tolerance = edge_topology_tolerance(ir, edge)?;
                        if !close_point_with_tolerance(start, derived_start, edge_tolerance)
                            || !close_point_with_tolerance(end, derived_end, edge_tolerance)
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
                        if !close_point_with_tolerance(edge_start, start, tolerance)
                            || !close_point_with_tolerance(edge_end, end, tolerance)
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
            let matching_edges = ir
                .geometry
                .edges
                .iter()
                .filter(|edge| edge.curve() == Some(curve_id))
                .collect::<Vec<_>>();
            match matching_edges.split_first() {
                None => {
                    let range = match ir
                        .geometry
                        .curves
                        .iter()
                        .find(|curve| curve.id == *curve_id)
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
                    let first = edge_span(ctx, ir, first_edge, geometry)?;
                    let rest_spans = rest_edges
                        .iter()
                        .map(|edge| edge_span(ctx, ir, edge, geometry))
                        .collect::<Result<Vec<_>, _>>()?;
                    let tolerance = matching_edges
                        .iter()
                        .map(|edge| edge_topology_tolerance(ir, edge))
                        .collect::<Result<Vec<_>, _>>()?
                        .into_iter()
                        .fold(0.0, f64::max);
                    if rest_spans.iter().any(|span| {
                        !same_range(span.range.get(), first.range.get())
                            || !close_point_with_tolerance(span.start, first.start, tolerance)
                            || !close_point_with_tolerance(span.end, first.end, tolerance)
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

/// Marks as consumed the stored curves that the native Type 120 or Type 122
/// entity of each of `surfaces` writes as its own constituents.
fn mark_native_construction_curves<'ir>(
    ir: &'ir CadIr,
    surfaces: impl Iterator<Item = &'ir Surface>,
    consumed: &mut BTreeSet<String>,
) -> Result<(), CodecError> {
    for surface in surfaces {
        consumed.extend(native_construction_curves(ir, surface)?);
    }
    Ok(())
}

/// The curves a written procedural surface states again, with every curve
/// their composite segments name: the directrix of a revolution or
/// extrusion, the support curves of its placed basis, and the support line
/// that is the axis of a revolution.
fn native_construction_curves(
    ir: &CadIr,
    surface: &Surface,
) -> Result<BTreeSet<String>, CodecError> {
    let mut found = BTreeSet::new();
    let SurfaceGeometry::Procedural {
        construction,
        cache: None,
    } = &surface.geometry
    else {
        return Ok(found);
    };
    let Some(procedural) = ir
        .geometry
        .procedural_surfaces
        .iter()
        .find(|procedural| procedural.id == *construction)
    else {
        return Ok(found);
    };
    let directrix = match procedural.definition() {
        ProceduralSurfaceDefinition::Revolution(definition_payload) => {
            definition_payload.directrix()
        }
        ProceduralSurfaceDefinition::Extrusion(definition_payload) => {
            definition_payload.directrix()
        }
        _ => return Ok(found),
    };
    let placement = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *directrix)
        .and_then(|curve| match curve.geometry.solved() {
            Some(SolvedCurveGeometry::Transformed(placed)) => Some(placed),
            _ => None,
        });
    let mut curves = vec![directrix];
    if let Some(placed) = placement {
        curves.extend(
            ir.geometry
                .curves
                .iter()
                .filter(|curve| {
                    is_support_curve(curve) && curve.geometry.solved() == Some(placed.basis())
                })
                .map(|curve| &curve.id),
        );
    }
    if let ProceduralSurfaceDefinition::Revolution(definition_payload) = procedural.definition() {
        if let Some(axis) = revolution_axis_curve(
            ir,
            definition_payload.axis_origin().get(),
            *definition_payload.axis_direction().as_raw(),
            placement.map(cadmpeg_ir::geometry::PlacedCurve::transform),
        ) {
            curves.push(&axis.id);
        }
    }
    for curve in curves {
        mark_curve_descendants(ir, curve, &mut found, &mut BTreeSet::new())?;
    }
    Ok(found)
}

/// Whether the source states `curve` as support geometry.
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
    ir: &'ir CadIr,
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
    let mut lines = ir.geometry.curves.iter().filter(|curve| {
        is_support_curve(curve)
            && curve
                .geometry
                .solved()
                .and_then(|solved| flatten_curve(solved).ok())
                .is_some_and(|geometry| match geometry {
                    CurveGeometry::Solved(SolvedCurveGeometry::Line(line)) => placed_axis(&line)
                        .is_some_and(|(line_origin, line_direction)| {
                            same_point(line_origin, origin)
                                && same_float(line_direction.x, direction.x)
                                && same_float(line_direction.y, direction.y)
                                && same_float(line_direction.z, direction.z)
                        }),
                    _ => false,
                })
    });
    let line = lines.next()?;
    lines.next().is_none().then_some(line)
}

/// The writer state for curves that no written entity has consumed.
#[derive(Clone, Copy)]
struct UnownedCurves<'a, 'ir> {
    ir: &'ir CadIr,
    version: crate::IgesVersion,
    ownership: &'a ownership::SourceOwnership<'ir>,
    ignored: &'a BTreeSet<String>,
}

/// Writes each curve that no written entity has consumed, in identity order,
/// adds each curve it writes to `written`, and returns the number of
/// `ignored` curves skipped. A physically dependent entity is valid only
/// under a written parent, so a physically dependent curve that no written
/// curve consumes is withheld with a loss.
fn append_unowned_curves(
    ctx: &DecodeContext<'_>,
    request: UnownedCurves<'_, '_>,
    entities: &mut Vec<Entity>,
    consumed: &mut BTreeSet<String>,
    losses: &mut Vec<LossNote>,
) -> Result<usize, CodecError> {
    let UnownedCurves {
        ir,
        version,
        ownership,
        ignored,
    } = request;
    let mut curves = ir.geometry.curves.iter().collect::<Vec<_>>();
    curves.sort_by(|left, right| left.id.as_str().cmp(right.id.as_str()));
    let line_forms = source_line_forms(ir);
    let mut ignored_curves = 0_usize;
    let mut dependent = Vec::new();
    for curve in curves {
        if consumed.contains(curve.id.as_str()) {
            continue;
        }
        if ignored.contains(curve.id.as_str()) {
            ignored_curves += 1;
            continue;
        }
        let status = ownership.status(curve.source_object.as_ref());
        if status.is_physically_dependent() {
            dependent.push((curve, status));
            continue;
        }
        write_free_record(
            entities,
            losses,
            "curve",
            curve.id.as_str(),
            |entities, _| {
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
                    mark_curve_descendants(ir, &curve.id, consumed, &mut BTreeSet::new())?;
                    return Ok(());
                }
                let span = curve
                    .parameter_range
                    .map(|_| curve_reference_span(ctx, ir, &curve.id, &geometry))
                    .transpose()?;
                append_curve_entity(
                    ctx,
                    entities,
                    ir,
                    CurveEntityRequest {
                        version,
                        curve_id: &curve.id,
                        geometry: &geometry,
                        span: span.as_ref(),
                        sense: Sense::Forward,
                        status,
                        reference_offset: 0,
                    },
                )?;
                mark_curve_descendants(ir, &curve.id, consumed, &mut BTreeSet::new())?;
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

/// The largest distance between the unit direction of a written line and the
/// unit direction that its two written points state: the rounding of its
/// step.
const UNBOUNDED_LINE_DIRECTION: f64 = 8.0 * f64::EPSILON;

/// The Directory sequence of the IGES entity that `source` names.
fn source_sequence(source: Option<&cadmpeg_ir::SourceObjectAssociation>) -> Option<u32> {
    source
        .filter(|source| source.format == cadmpeg_ir::codec_id!("iges"))
        .and_then(|source| source.object_id.as_str().strip_prefix('D'))
        .and_then(|sequence| sequence.parse::<u32>().ok())
}

/// The form of each native Type 110 entity, by Directory sequence.
fn source_line_forms(ir: &CadIr) -> BTreeMap<u32, i64> {
    ir.native
        .namespace("iges")
        .and_then(|namespace| namespace.arenas().get("entities"))
        .into_iter()
        .flatten()
        .filter(|record| record.field("entity_type").and_then(|value| value.as_i64()) == Some(110))
        .filter_map(|record| {
            let sequence = record
                .id()
                .strip_prefix("iges:entity:directory#")?
                .parse::<u32>()
                .ok()?;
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
    let direction = cadmpeg_ir::units::UnitVector3::normalized(*line.direction().as_raw())
        .map(|direction| *direction.as_raw())
        .ok_or_else(|| CodecError::NotImplemented("IGES line direction has no unit form".into()))?;
    let magnitude = origin.x.abs().max(origin.y.abs()).max(origin.z.abs());
    let mut step = 1.0_f64;
    while step < magnitude {
        step *= 2.0;
    }
    let through = origin.translated(direction, step);
    let stated = cadmpeg_ir::units::UnitVector3::normalized(through.vector_from(origin))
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
        transform: None,
        restates: Vec::new(),
        spline_claims: None,
    });
    restate(&mut entities[index..], curve_id.as_str());
    Ok(index)
}

fn mark_curve_descendants(
    ir: &CadIr,
    curve_id: &CurveId,
    consumed: &mut BTreeSet<String>,
    active: &mut BTreeSet<CurveId>,
) -> Result<(), CodecError> {
    if !active.insert(curve_id.clone()) {
        return Err(CodecError::malformed(format_args!(
            "IGES composite curve graph contains a cycle at {curve_id}"
        )));
    }
    if !consumed.insert(curve_id.as_str().to_owned()) {
        active.remove(curve_id);
        return Ok(());
    }
    let curve = ir
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *curve_id)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES curve reference points to missing curve {curve_id}"
            ))
        })?;
    if let Some(SolvedCurveGeometry::Composite { segments, .. }) = curve.geometry.solved() {
        for segment in segments {
            mark_curve_descendants(ir, &segment.curve, consumed, active)?;
        }
    }
    active.remove(curve_id);
    Ok(())
}

fn edge_span(
    ctx: &DecodeContext<'_>,
    records: &impl ModelRecords,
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
        return curve_reference_span(ctx, records.ir(), curve_id, geometry);
    }
    let missing_range = || {
        CodecError::NotImplemented(format!(
            "IGES semantic writer requires a parameter range for edge {}",
            edge.id
        ))
    };
    let (range, full_period) = match edge.param_range() {
        Some(range) => (range, false),
        None => (
            closed_edge_full_period(edge, geometry)?.ok_or_else(missing_range)?,
            true,
        ),
    };
    if range[0] >= range[1] {
        return Err(CodecError::malformed(format_args!(
            "IGES edge {} requires a finite non-zero parameter span",
            edge.id
        )));
    }
    let ends = edge_ends(edge)?;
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
        let tolerance = edge_topology_tolerance(records, edge)?;
        if !close_point_with_tolerance(start, evaluated_start.get(), tolerance)
            || !close_point_with_tolerance(end, evaluated_end.get(), tolerance)
        {
            if full_period {
                return Err(missing_range());
            }
            return Err(CodecError::malformed(format_args!(
                "IGES edge {} endpoints disagree with its curve parameter range",
                edge.id
            )));
        }
    }
    Ok(CurveSpan { range, start, end })
}

/// The canonical closed-traversal interval of a closed edge that stores no
/// parameter range. The caller requires the edge vertex at both interval ends.
/// `None` means the carrier has no closed traversal.
fn closed_edge_full_period(
    edge: &Edge,
    geometry: &CurveGeometry,
) -> Result<Option<FiniteVector<2>>, CodecError> {
    if edge
        .ends
        .as_ref()
        .is_some_and(|ends| ends.start != ends.end)
    {
        return Ok(None);
    }
    geometry
        .solved()
        .and_then(SolvedCurveGeometry::closed_traversal_range)
        .map(|range| {
            FiniteVector::new(range.endpoints()).ok_or_else(|| {
                CodecError::Malformed("IGES curve parameter range is invalid".into())
            })
        })
        .transpose()
}

fn edge_topology_tolerance(records: &impl ModelRecords, edge: &Edge) -> Result<f64, CodecError> {
    let mut tolerance = edge
        .tolerance
        .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get);
    for vertex_id in edge.vertices() {
        let vertex = records.vertex(vertex_id.as_str()).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "IGES edge {} references missing vertex {}",
                edge.id, vertex_id
            ))
        })?;
        tolerance = tolerance.max(
            vertex
                .tolerance
                .map_or(0.0, cadmpeg_ir::scalar::PositiveLength::get),
        );
    }
    Ok(tolerance)
}

fn default_range(geometry: &SolvedCurveGeometry) -> Result<FiniteVector<2>, CodecError> {
    let checked = |range| {
        FiniteVector::new(range)
            .ok_or_else(|| CodecError::Malformed("IGES curve parameter range is invalid".into()))
    };
    match geometry {
        SolvedCurveGeometry::Circle(_) => checked([0.0, TAU]),
        SolvedCurveGeometry::Ellipse(_) => checked([0.0, TAU]),
        SolvedCurveGeometry::Nurbs(nurbs) => nurbs_domain(nurbs).map(FiniteVector::from),
        SolvedCurveGeometry::Polyline(polyline) => {
            let values = polyline_parameters(polyline)?;
            checked([values.first, values.last])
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

// A common power-of-two factor leaves the conic equation unchanged.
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
    // Center the coefficient exponents so subnormal rounding cannot discard
    // the radius significand merely because zero was the preferred shift.
    // `lower..=upper` states every shift that keeps all three coefficients
    // inside the `f64` exponent range, and the refusal above states that it is
    // not empty. A centered shift outside that interval is not an error: the
    // nearest admitted shift is then the one that leaves the most significand.
    let shift = (-(minimum + maximum) / 2).clamp(lower, upper);
    let scale = cadmpeg_ir::math::scale_power_of_two;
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
            let coefficients = conic_coefficients(major_radius, minor_radius)?;
            Ok(Entity {
                type_code: 104,
                form,
                label: "CONIC",
                status: EntityStatus::Independent,
                parameter_body: format!(
                    "{},0,{},0,0,{},0,{},{},{},{};",
                    number(coefficients[0]),
                    number(coefficients[1]),
                    if coefficients[2].get() == -1.0 {
                        "-1".to_owned()
                    } else {
                        number(coefficients[2])
                    },
                    number(start_xy[0]),
                    number(start_xy[1]),
                    number(end_xy[0]),
                    number(end_xy[1])
                )
                .into_bytes(),
                transform: Some(placement(center, major, y_axis)?),
                restates: Vec::new(),
                spline_claims: None,
            })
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
            let coefficients = conic_coefficients(major_radius, minor_radius)?;
            Ok(Entity {
                type_code: 104,
                form: 2,
                label: "CONIC",
                status: EntityStatus::Independent,
                parameter_body: format!(
                    "{},0,{},0,0,{},0,{},{},{},{};",
                    number(coefficients[0]),
                    number(coefficients[1].negated()),
                    if coefficients[2].get() == -1.0 {
                        "-1".to_owned()
                    } else {
                        number(coefficients[2])
                    },
                    number(start_xy[0]),
                    number(start_xy[1]),
                    number(end_xy[0]),
                    number(end_xy[1])
                )
                .into_bytes(),
                transform: Some(placement(center, major, y_axis)?),
                restates: Vec::new(),
                spline_claims: None,
            })
        }
        SolvedCurveGeometry::Nurbs(nurbs) => encode_nurbs(ctx, nurbs, range, "NURBS"),
        SolvedCurveGeometry::Polyline(polyline) => {
            let values = polyline_parameters(polyline)?;
            let nurbs = NurbsCurve::from_lanes(
                1,
                polyline_knots(&values),
                polyline.points().collect(),
                None,
                false,
            )
            .map_err(|error| CodecError::malformed(format_args!("polyline: {error}")))?;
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
    let control_count = nurbs.control_points().len();
    let degree = usize::try_from(nurbs.degree())
        .map_err(|_| CodecError::Malformed("IGES NURBS degree overflows usize".into()))?;
    if range[0] > range[1] {
        return Err(CodecError::Malformed(
            "IGES NURBS parameter range is invalid".into(),
        ));
    }
    let domain = [nurbs.knots()[degree], nurbs.knots()[control_count]];
    if range[0] < domain[0] || range[1] > domain[1] {
        return Err(CodecError::Malformed(
            "IGES NURBS parameter range lies outside its knot domain".into(),
        ));
    }
    let weights = match nurbs.weights() {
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
            vec![FiniteReal::ONE; poles.len()]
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
                let closed = endpoint_distance.is_some_and(|distance| {
                    spline_endpoints_coincide(distance, minimum_resolution)
                });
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
                        ctx,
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
    match geometry {
        SolvedCurveGeometry::Transformed(placed) => {
            let transform = placed.transform();
            if !transform.is_proper_rigid() {
                return Err(CodecError::NotImplemented(
                    "IGES semantic writer only applies proper-rigid curve transforms".into(),
                ));
            }
            let basis = flatten_curve(placed.basis())?;
            apply_rigid_transform(basis, *transform)
        }
        _ => Ok(CurveGeometry::Solved(geometry.clone())),
    }
}

fn apply_rigid_transform(
    geometry: CurveGeometry,
    transform: cadmpeg_ir::transform::Transform,
) -> Result<CurveGeometry, CodecError> {
    let point = |value: FinitePoint3| -> Result<FinitePoint3, CodecError> {
        transform.apply_point(value.get()).ok_or_else(|| {
            CodecError::malformed("transformed curve point has a non-finite coordinate")
        })
    };
    let vector = |value: Vector3, label: &str| -> Result<UnitVector3, CodecError> {
        let placed = transform.apply_vector(value).ok_or_else(|| {
            CodecError::malformed(format_args!("IGES {label} has a non-finite component"))
        })?;
        UnitVector3::normalized(placed.get())
            .ok_or_else(|| CodecError::malformed(format_args!("IGES {label} is degenerate")))
    };
    Ok(match geometry {
        CurveGeometry::Solved(SolvedCurveGeometry::Line(line_curve)) => {
            let direction = *line_curve.direction().as_raw();
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::new(
                    point(line_curve.origin())?,
                    vector(direction, "transformed line direction")?,
                ),
            ))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle_curve)) => {
            let center = point(circle_curve.center())?;
            let frame = OrthonormalFrame3::from_units(
                vector(
                    *circle_curve.frame().axis().as_raw(),
                    "transformed circle axis",
                )?,
                vector(
                    *circle_curve.frame().reference().as_raw(),
                    "transformed circle reference",
                )?,
            )
            .ok_or_else(|| {
                CodecError::malformed(
                    "CircleCurve.axis/ref_direction must form an orthonormal frame",
                )
            })?;
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::new(
                    center,
                    frame,
                    circle_curve.radius(),
                ),
            ))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(ellipse_curve)) => {
            let center = point(ellipse_curve.center())?;
            let frame = OrthonormalFrame3::from_units(
                vector(
                    *ellipse_curve.frame().axis().as_raw(),
                    "transformed ellipse axis",
                )?,
                vector(
                    *ellipse_curve.frame().reference().as_raw(),
                    "transformed ellipse major",
                )?,
            )
            .ok_or_else(|| {
                CodecError::malformed(
                    "EllipseCurve.axis/major_direction must form an orthonormal frame",
                )
            })?;
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
                cadmpeg_ir::geometry::analytic::EllipseCurve::try_from_parts(
                    center,
                    frame,
                    ellipse_curve.major_radius(),
                    ellipse_curve.minor_radius(),
                )
                .map_err(CodecError::malformed)?,
            ))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Parabola(parabola_curve)) => {
            let vertex = point(parabola_curve.vertex())?;
            let frame = OrthonormalFrame3::from_units(
                vector(
                    *parabola_curve.frame().axis().as_raw(),
                    "transformed parabola axis",
                )?,
                vector(
                    *parabola_curve.frame().reference().as_raw(),
                    "transformed parabola major",
                )?,
            )
            .ok_or_else(|| {
                CodecError::malformed(
                    "ParabolaCurve.axis/major_direction must form an orthonormal frame",
                )
            })?;
            CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
                cadmpeg_ir::geometry::analytic::ParabolaCurve::new(
                    vertex,
                    frame,
                    parabola_curve.focal_distance(),
                ),
            ))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(hyperbola_curve)) => {
            let center = point(hyperbola_curve.center())?;
            let frame = OrthonormalFrame3::from_units(
                vector(
                    *hyperbola_curve.frame().axis().as_raw(),
                    "transformed hyperbola axis",
                )?,
                vector(
                    *hyperbola_curve.frame().reference().as_raw(),
                    "transformed hyperbola major",
                )?,
            )
            .ok_or_else(|| {
                CodecError::malformed(
                    "HyperbolaCurve.axis/major_direction must form an orthonormal frame",
                )
            })?;
            CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
                cadmpeg_ir::geometry::analytic::HyperbolaCurve::new(
                    center,
                    frame,
                    hyperbola_curve.major_radius(),
                    hyperbola_curve.minor_radius(),
                ),
            ))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(degenerate_curve)) => {
            CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
                cadmpeg_ir::geometry::analytic::DegenerateCurve::new(point(
                    degenerate_curve.point(),
                )?),
            ))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(mut nurbs)) => {
            nurbs
                .try_map_control_points(|_, control_point| {
                    transform.apply_point(control_point.get()).ok_or_else(|| {
                        NurbsError::EditRefused(
                            "transformed NURBS curve control point has a non-finite coordinate"
                                .to_string(),
                        )
                    })
                })
                .map_err(|error| match error {
                    NurbsError::EditRefused(message) => CodecError::malformed(message),
                    error => {
                        CodecError::malformed(format_args!("transformed NURBS curve: {error}"))
                    }
                })?;
            CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs))
        }
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(mut polyline)) => {
            polyline
                .edit_samples(|samples| {
                    samples.edit_points(|sample| {
                        *sample = transform
                            .apply_point(*sample)
                            .ok_or_else(|| {
                                GeometryLayoutError::EditRefused(
                                    "transformed polyline sample has a non-finite coordinate"
                                        .to_string(),
                                )
                            })?
                            .get();
                        Ok(())
                    })
                })
                .map_err(|error| CodecError::malformed(error.to_string()))?;
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(polyline))
        }
        other => {
            return Err(CodecError::NotImplemented(format!(
                "IGES semantic writer cannot flatten curve geometry {other:?}"
            )))
        }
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
        cadmpeg_ir::units::FiniteVector3::new(axis)
            .map(cadmpeg_ir::units::FiniteVector3::components)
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

/// The Type 124 placement that states `transform` exactly: Form 0 for a proper
/// rigid motion, Form 1 for a rigid motion with a reflection.
fn rigid_placement(transform: cadmpeg_ir::transform::Transform) -> Option<Placement> {
    let rows = transform.affine_rows();
    let reflected = if transform.is_proper_rigid() {
        false
    } else {
        let mut mirrored = rows;
        for row in &mut mirrored {
            row[2] = -row[2];
        }
        if !cadmpeg_ir::transform::Transform::affine(mirrored)?.is_proper_rigid() {
            return None;
        }
        true
    };
    let rows = rows
        .iter()
        .map(|row| {
            row.iter()
                .map(|value| FiniteReal::new(*value))
                .collect::<Option<Vec<_>>>()?
                .try_into()
                .ok()
        })
        .collect::<Option<Vec<[FiniteReal; 4]>>>()?
        .try_into()
        .ok()?;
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
        let (_, major_cosh) = cadmpeg_ir::math::scaled_sinh_cosh(major_radius, parameter).ok()?;
        let minor_sinh = match cadmpeg_ir::math::scaled_sinh_cosh(minor_radius, parameter) {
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

struct PolylineParameters {
    first: f64,
    interior: Vec<f64>,
    last: f64,
}

fn polyline_parameters(polyline: &PolylineCurve) -> Result<PolylineParameters, CodecError> {
    let count = polyline.point_count();
    let values: Vec<f64> = polyline.parameters().map_or_else(
        || {
            (0..count)
                .map(|value| {
                    cadmpeg_core::convert::f64_from_index(value).ok_or_else(|| {
                        CodecError::NotImplemented(
                            "IGES polyline point index is not exactly representable as a parameter"
                                .into(),
                        )
                    })
                })
                .collect::<Result<Vec<_>, _>>()
        },
        |parameters| {
            Ok(parameters
                .map(cadmpeg_ir::scalar::FiniteReal::get)
                .collect())
        },
    )?;
    if !values.windows(2).all(|pair| pair[0] < pair[1]) {
        return Err(CodecError::NotImplemented(
            "IGES polyline parameters must be finite and strictly increasing".into(),
        ));
    }
    Ok(PolylineParameters {
        first: values[0],
        interior: values[1..count - 1].to_vec(),
        last: values[count - 1],
    })
}

fn polyline_knots(parameters: &PolylineParameters) -> Vec<f64> {
    let mut knots = vec![parameters.first; 2];
    knots.extend_from_slice(&parameters.interior);
    knots.extend([parameters.last; 2]);
    knots
}

fn close_point_with_tolerance(left: Point3, right: Point3, explicit_tolerance: f64) -> bool {
    let scale = left
        .x
        .abs()
        .max(left.y.abs())
        .max(left.z.abs())
        .max(right.x.abs())
        .max(right.y.abs())
        .max(right.z.abs())
        .max(1.0);
    let tolerance = (scale * WRITER_ENDPOINT_RELATIVE_TOLERANCE).max(explicit_tolerance);
    (left.x - right.x).abs() <= tolerance
        && (left.y - right.y).abs() <= tolerance
        && (left.z - right.z).abs() <= tolerance
}

fn admitted_point(point: Point3, label: &str) -> Result<FinitePoint3, CodecError> {
    FinitePoint3::new(point).ok_or_else(|| non_finite_point(label))
}

/// The refusal of a point `label` whose coordinates are not finite.
fn non_finite_point(label: &str) -> CodecError {
    CodecError::malformed(format_args!(
        "IGES point {label} has non-finite coordinates"
    ))
}

#[derive(Clone)]
struct Entity {
    type_code: u32,
    form: i64,
    label: &'static str,
    status: EntityStatus,
    parameter_body: Vec<u8>,
    transform: Option<Placement>,
    /// The ids of the neutral records this entity states.
    restates: Vec<String>,
    /// What the planarity and closure claims of a Type 126 or Type 128
    /// entity rest on, until [`state_spline_claims`] states them.
    spline_claims: Option<SplineClaims>,
}

/// What the claims of a spline entity rest on. They depend on the Global
/// minimum resolution, which the writer fixes after it encodes the entities.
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

/// Adds `id` to the statements of each entity in `entities` that states no
/// neutral record yet.
fn restate(entities: &mut [Entity], id: &str) {
    for entity in entities {
        if entity.restates.is_empty() {
            entity.restates.push(id.to_owned());
        }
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
    let global_cards = crate::global::layout_global_cards(&global)?;
    let global_count = global_cards.len();
    let mut expanded = Vec::new();
    let mut expanded_index_by_entity = Vec::new();
    for (index, entity) in entities.iter().enumerate() {
        if let Some(placement) = entity.transform {
            let transform_parameters = placement
                .rows
                .iter()
                .flatten()
                .map(|value| number(*value))
                .collect::<Vec<_>>()
                .join(",");
            expanded.push((
                Entity {
                    type_code: 124,
                    form: i64::from(placement.reflected),
                    label: "XFORM",
                    status: EntityStatus::Independent,
                    parameter_body: format!("{transform_parameters};").into_bytes(),
                    transform: None,
                    restates: Vec::new(),
                    spline_claims: None,
                },
                0_u32,
                None,
            ));
            let transform_sequence = u32::try_from(expanded.len())
                .ok()
                .and_then(|value| value.checked_mul(2).and_then(|value| value.checked_sub(1)))
                .ok_or_else(|| {
                    CodecError::NotImplemented("IGES transformation sequence overflows".into())
                })?;
            let mut entity = entity.clone();
            entity.transform = None;
            expanded_index_by_entity.push(expanded.len());
            expanded.push((entity, transform_sequence, presentations.get(&index)));
        } else {
            expanded_index_by_entity.push(expanded.len());
            expanded.push((entity.clone(), 0, presentations.get(&index)));
        }
    }
    let mut parameter_sequence = 1_u32;
    let directory_capacity = expanded
        .len()
        .checked_mul(2)
        .ok_or_else(|| CodecError::NotImplemented("IGES directory count overflows".into()))?;
    let directory_count = u32::try_from(directory_capacity)
        .map_err(|_| CodecError::NotImplemented("IGES directory count overflows".into()))?;
    let mut directory = Vec::new();
    let mut parameters = Vec::new();
    for (index, (entity, transform_sequence, presentation)) in expanded.iter().enumerate() {
        let directory_sequence = u32::try_from(index)
            .ok()
            .and_then(|value| value.checked_mul(2))
            .and_then(|value| value.checked_add(1))
            .ok_or_else(|| {
                CodecError::NotImplemented("IGES directory sequence overflows".into())
            })?;
        let parameter_text = entity.parameter_text();
        let parameter_start = parameter_sequence;
        let mut parameter_count = 0_usize;
        parameters.reserve(81 * (parameter_text.len() / 64 + 1));
        crate::parameter::for_each_parameter_card(&parameter_text, |chunk| {
            push_parameter_card(
                &mut parameters,
                chunk,
                directory_sequence,
                parameter_sequence,
            )?;
            parameter_count += 1;
            parameter_sequence = parameter_sequence.checked_add(1).ok_or_else(|| {
                CodecError::NotImplemented("IGES parameter sequence overflows".into())
            })?;
            Ok(())
        })?;
        let parameter_count = u32::try_from(parameter_count)
            .map_err(|_| CodecError::NotImplemented("IGES parameter count overflows".into()))?;
        let color_number = match presentation.map(|presentation| presentation.color) {
            None | Some(DirectoryColor::Standard(0)) => 0,
            Some(DirectoryColor::Standard(number)) => number,
            Some(DirectoryColor::Custom(_)) => {
                return Err(CodecError::NotImplemented(
                    "IGES color definition was not emitted".into(),
                ));
            }
            Some(DirectoryColor::Definition(entity_index)) => {
                let expanded_index =
                    expanded_index_by_entity.get(entity_index).ok_or_else(|| {
                        CodecError::NotImplemented(
                            "IGES color definition reference is outside emitted entities".into(),
                        )
                    })?;
                let sequence = u32::try_from(*expanded_index)
                    .ok()
                    .and_then(|index| index.checked_mul(2))
                    .and_then(|index| index.checked_add(1))
                    .ok_or_else(|| {
                        CodecError::NotImplemented(
                            "IGES color definition sequence overflows".into(),
                        )
                    })?;
                -i64::from(sequence)
            }
        };
        directory.push(directory_card(
            [
                entity.type_code.to_string(),
                parameter_start.to_string(),
                "0".into(),
                generated_line_font(version, entity.type_code, entity.form).to_string(),
                "0".into(),
                "0".into(),
                transform_sequence.to_string(),
                "0".into(),
                match presentation.and_then(|presentation| presentation.visible) {
                    Some(false) => format!("01{}", &entity.status.as_field()[2..]),
                    _ => entity.status.as_field().into(),
                },
            ],
            directory_sequence,
        )?);
        directory.push(directory_card(
            [
                entity.type_code.to_string(),
                "0".into(),
                color_number.to_string(),
                parameter_count.to_string(),
                entity.form.to_string(),
                String::new(),
                String::new(),
                presentation
                    .and_then(|presentation| presentation.label.as_deref())
                    .unwrap_or(entity.label)
                    .to_owned(),
                "0".into(),
            ],
            directory_sequence + 1,
        )?);
    }
    let mut bytes =
        Vec::with_capacity(81 * (2 + global_cards.len() + directory.len()) + parameters.len());
    bytes.extend(card(b"Generated by cadmpeg", b'S', 1)?);
    for (index, chunk) in global_cards.iter().enumerate() {
        let sequence = u32::try_from(index + 1)
            .map_err(|_| CodecError::NotImplemented("IGES global sequence overflows".into()))?;
        bytes.extend(card(chunk, b'G', sequence)?);
    }
    for card_bytes in directory {
        bytes.extend(card_bytes);
    }
    bytes.extend_from_slice(&parameters);
    let parameter_count = parameter_sequence - 1;
    let terminate = format!(
        "S{start_count:07}G{global_count:07}D{directory_count:07}P{parameter_count:07}",
        start_count = 1
    );
    bytes.extend(card(terminate.as_bytes(), b'T', 1)?);
    Ok(bytes)
}

fn generated_line_font(version: crate::IgesVersion, entity_type: u32, form: i64) -> i64 {
    if version != crate::IgesVersion::V4_0 {
        return 0;
    }
    match entity_type {
        106 => i64::from(!matches!(form, 1..=3)),
        116 | 124 => 0,
        100 | 102 | 104 | 108 | 110 | 112 | 114 | 118 | 120 | 122 | 126 | 128 | 130 | 140 | 142
        | 144 => 1,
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
    match version {
        crate::IgesVersion::V4_0 => {}
        crate::IgesVersion::V5_0 => fields.push(global_hollerith("")),
        crate::IgesVersion::V5_1 | crate::IgesVersion::V5_2 | crate::IgesVersion::V5_3 => {
            fields.push(global_hollerith(""));
            fields.push(global_hollerith(""));
        }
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
    // A partial maximum cannot bound the full file. Use the Global field's
    // default zero when any entity has no bound.
    entities
        .iter()
        .try_fold(0.0_f64, |bound, entity| {
            generated_entity_coordinate_bound(entity).map(|value| bound.max(value))
        })
        .unwrap_or(0.0)
}

fn generated_entity_coordinate_bound(entity: &Entity) -> Option<f64> {
    if matches!(entity.type_code, 314 | 406) {
        return Some(0.0);
    }
    if entity.transform.is_some() {
        return None;
    }
    let values = entity
        .parameter_body
        .split(|byte| matches!(byte, b',' | b';'))
        .filter(|token| !token.is_empty())
        .map(|token| {
            std::str::from_utf8(token)
                .ok()?
                .replace(['D', 'd'], "E")
                .parse::<f64>()
                .ok()
        })
        .collect::<Option<Vec<_>>>()?;
    let coordinates: &[f64] = match entity.type_code {
        110 => values.get(0..6)?,
        116 => values.get(0..3)?,
        502 => values.get(1..)?,
        123 | 141 | 142 | 143 | 144 | 186 | 190 | 192 | 194 | 196 | 198 | 504 | 508 | 510 | 514 => {
            &[]
        }
        _ => return None,
    };
    coordinates
        .iter()
        .map(|value| value.abs())
        .filter(|value| value.is_finite())
        .max_by(f64::total_cmp)
        .or(Some(0.0))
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

fn directory_card(fields: [String; 9], sequence: u32) -> Result<Vec<u8>, CodecError> {
    let mut payload = Vec::new();
    for field in fields {
        payload.extend_from_slice(&crate::directory::render_field(field.as_bytes())?);
    }
    card(&payload, b'D', sequence)
}

fn write_right_aligned_u32(dst: &mut [u8], mut value: u32) -> bool {
    let mut at = dst.len();
    loop {
        if at == 0 {
            return false;
        }
        at -= 1;
        let digit = u8::try_from(value % 10).unwrap_or(0);
        dst[at] = b'0' + digit;
        value /= 10;
        if value == 0 {
            return true;
        }
    }
}

fn push_parameter_card(
    out: &mut Vec<u8>,
    data: &[u8],
    directory_sequence: u32,
    sequence: u32,
) -> Result<(), CodecError> {
    if data.len() > 64 {
        return Err(CodecError::Malformed(
            "IGES Parameter Data payload exceeds 64 bytes".into(),
        ));
    }
    let mut line = [b' '; 81];
    line[..data.len()].copy_from_slice(data);
    if !write_right_aligned_u32(&mut line[64..72], directory_sequence) {
        return Err(CodecError::NotImplemented(
            "IGES directory sequence overflows".into(),
        ));
    }
    line[72] = b'P';
    if !write_right_aligned_u32(&mut line[73..80], sequence) {
        return Err(CodecError::NotImplemented(
            "IGES card sequence exceeds seven digits".into(),
        ));
    }
    line[80] = b'\n';
    out.extend_from_slice(&line);
    Ok(())
}

fn card(data: &[u8], section: u8, sequence: u32) -> Result<Vec<u8>, CodecError> {
    let width = 72;
    if data.len() > width {
        return Err(CodecError::NotImplemented(
            "IGES card payload exceeds 72 bytes".into(),
        ));
    }
    let mut payload = vec![b' '; 80];
    payload[..data.len()].copy_from_slice(data);
    payload[72] = section;
    let sequence = format!("{sequence:>7}");
    if sequence.len() > 7 {
        return Err(CodecError::NotImplemented(
            "IGES card sequence exceeds seven digits".into(),
        ));
    }
    payload[73..].copy_from_slice(sequence.as_bytes());
    payload.push(b'\n');
    Ok(payload)
}

/// An IGES real literal. The value is finite, so the literal is an IGES
/// real.
fn number(value: FiniteReal) -> String {
    let value = value.get();
    if value == 0.0 {
        "0".into()
    } else {
        format!("{value:.16e}").replace('e', "D")
    }
}

/// Admit the value the writer read or computed for `field`. IGES states no
/// non-finite real.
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
