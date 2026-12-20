// SPDX-License-Identifier: Apache-2.0
//! The projection of the assembly constraint records into neutral joints.
//!
//! A constraint projects when its kind has a neutral joint mapping, its
//! sides name geometry the reader decodes, and the kind's rule holds on the
//! sides placed in the assembly. A path of one step uses the occurrence
//! transform. An empty path is the assembly's own geometry. A longer path
//! composes that transform with one level matrix per later step. An ordinary
//! angle uses that placement. An explicit angle whose path is longer than
//! one step stays native. A constraint that fails
//! a gate keeps its native record and charges a loss. A suppressed constraint
//! projects with its picks and no resolved values: its rule need not hold on
//! the current placement.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    AxisValue, Construction, ConstructionInput, FrameAxis, FrameValue, InputReference, PlaneValue,
};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::shared::{
    Alignment, Joint, JointConnector, JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{
    Anchor, DefinitionRef, Members, OccurrencePath, OrderedSelection, PathStep, PickContext,
    PickTarget, Picked, Picks, StepRef,
};
use cadmpeg_ir::ids::{Identity, IdentityKey, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_ir::CadIr;

use crate::assembly::constraints::{
    ConstraintNode, ConstraintSide, GeometryCopy, EXPLICIT_REFERENCE_FLAG, JOINT_OPPOSED_BIT,
    KIND_ANGLE, KIND_CYLINDRICAL, KIND_FLUSH, KIND_INSERT, KIND_MATE, KIND_PROJECTED, KIND_RIGID,
    KIND_ROTATIONAL, MM_PER_CM, OPPOSED_OR_UNDIRECTED_FLAG, ROLE_ANGLE, ROLE_LENGTH,
};
use crate::compact_matrix::CompactMatrix;
use crate::loss::InventorLossCode;

/// The most the dot product of two placed normals may differ from the sense
/// the kind's rule states.
const SENSE_TOLERANCE: f64 = 1e-6;
/// The most a placed offset may differ from the stored value, in millimetres.
const OFFSET_TOLERANCE: f64 = 1e-4;
/// The most a stored angle may exceed one half turn.
const ANGLE_TOLERANCE: f64 = 1e-9;
/// The most examples a loss note lists.
// resource-cap: MAX_LOSS_EXAMPLES = 4
const MAX_LOSS_EXAMPLES: usize = 3;

/// One side with its placement and its turn bit, for the rule checks.
type SidePlacement<'a> = (&'a ConstraintSide<'a>, Option<Transform>, bool);

/// A placed frame: origin in millimetres and the three axes.
struct PlacedFrame {
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    z_axis: [f64; 3],
}

/// The occurrences of the root assembly by numeric occurrence id, with their
/// placements. An id more than one occurrence carries selects nothing.
type OccurrenceIndex = HashMap<u32, Option<(OccurrenceId, Option<Transform>)>>;

/// Projects the constraints of `constraints` into joints of the root assembly.
pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    constraints: &[ConstraintNode<'_>],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if constraints.is_empty() {
        return Ok(());
    }
    let Some(root) = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
    else {
        return Ok(());
    };
    let root_id = root.id.clone();
    let occurrences = occurrence_index(ir);
    let mut features = Vec::new();
    let mut rejections: Vec<(InventorLossCode, usize, Vec<String>)> = Vec::new();
    for node in constraints {
        match joint(&occurrences, &root_id, node) {
            Ok(feature) => {
                ctx.charge_entities(1, "project Inventor assembly constraint")?;
                features.push(feature);
            }
            Err(Failure::Error(error)) => {
                return Err(error);
            }
            Err(Failure::Reject(rejection)) => {
                let example = format!(
                    "inventor:assembly:constraint#{}-{} ({})",
                    node.segment_token, node.record_ordinal, rejection.reason
                );
                match rejections
                    .iter_mut()
                    .find(|(code, _, _)| *code == rejection.code)
                {
                    Some((_, count, examples)) => {
                        *count += 1;
                        if examples.len() < MAX_LOSS_EXAMPLES {
                            examples.push(example);
                        }
                    }
                    None => rejections.push((rejection.code, 1, vec![example])),
                }
            }
        }
    }
    for (code, count, examples) in &rejections {
        losses.push((*code).note(format!(
            "{count} assembly constraint(s) keep their native records; first: {}",
            examples.join("; ")
        )));
    }
    if features.is_empty() {
        return Ok(());
    }
    // The scope that holds the group, created when the decode stated none.
    let scope_index = match ir
        .design
        .scopes
        .iter()
        .position(|scope| scope.definition == root_id)
    {
        Some(index) => index,
        None => {
            let Some(scope) = super::scope_for(ir, &BTreeSet::new(), true)? else {
                return Ok(());
            };
            ctx.charge_entities(1, "project Inventor assembly design scope")?;
            ir.design.scopes.push(scope);
            ir.design.scopes.len() - 1
        }
    };
    features.sort_by(|a, b| a.id.cmp(&b.id));
    let group = ContainerId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("inventor", "design", "container"),
        cadmpeg_ir::identity_key!("constraints"),
    ));
    ctx.charge_entities(1, "project Inventor assembly constraint group")?;
    ir.design.containers.push(Container::Unordered {
        name: None,
        id: group.clone(),
        kind: UnorderedKind::Group,
        members: features
            .iter()
            .map(|feature| Member::Feature(feature.id.clone()))
            .collect(),
    });
    ir.design.features.extend(features);
    let roots = &mut ir.design.scopes[scope_index].roots;
    if !roots.contains(&group) {
        roots.push(group);
    }
    Ok(())
}

/// The occurrences of the model by their numeric occurrence id.
fn occurrence_index(ir: &CadIr) -> OccurrenceIndex {
    let mut index = HashMap::new();
    for occurrence in &ir.model.occurrences {
        let Some(key) = occurrence
            .id
            .as_str()
            .strip_prefix("inventor:assembly:instance#")
        else {
            continue;
        };
        let Ok(id) = key.parse::<u32>() else {
            continue;
        };
        index
            .entry(id)
            .and_modify(|entry| *entry = None)
            .or_insert_with(|| Some((occurrence.id.clone(), occurrence.transform)));
    }
    index
}

/// The failure of one constraint: a rejection that charges a loss, or an
/// error that stops the decode.
enum Failure {
    Reject(Rejection),
    Error(CodecError),
}

impl From<CodecError> for Failure {
    fn from(error: CodecError) -> Self {
        Self::Error(error)
    }
}

/// Why a constraint projects no joint.
struct Rejection {
    code: InventorLossCode,
    reason: String,
}

impl Rejection {
    fn new(code: InventorLossCode, reason: impl Into<String>) -> Self {
        Self {
            code,
            reason: reason.into(),
        }
    }
}

/// A constraint kind with a neutral joint mapping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ProjectedKind {
    Mate,
    Flush,
    Angle,
    Insert,
    Rotational,
    Rigid,
    Cylindrical,
}

impl ProjectedKind {
    /// The projected kind of a stored kind byte, when it has a mapping.
    fn of(kind: u8) -> Option<Self> {
        match kind {
            KIND_MATE => Some(Self::Mate),
            KIND_FLUSH => Some(Self::Flush),
            KIND_ANGLE => Some(Self::Angle),
            KIND_INSERT => Some(Self::Insert),
            KIND_ROTATIONAL => Some(Self::Rotational),
            KIND_RIGID => Some(Self::Rigid),
            KIND_CYLINDRICAL => Some(Self::Cylindrical),
            _ => None,
        }
    }

    /// Whether the kind relates two frames.
    fn frames(self) -> bool {
        matches!(self, Self::Rotational | Self::Rigid | Self::Cylindrical)
    }
}

/// The joint of one constraint, or the reason it states none.
fn joint(
    occurrences: &OccurrenceIndex,
    root: &ProductDefinitionId,
    node: &ConstraintNode<'_>,
) -> Result<Feature, Failure> {
    project_joint(occurrences, root, node).map_err(|failure| match failure {
        Failure::Reject(rejection) => retain_prior(node, rejection).into(),
        Failure::Error(error) => Failure::Error(error),
    })
}

/// Keeps a loss that an earlier gate charged before this projection.
///
/// A frame joint charged kind-native before it had a mapping, so a missing
/// length or a copy that is not a unit frame stays there. An empty path or a
/// longer path charged path-native before the pair and copy checks, so an
/// unmapped pair or an undecoded copy stays there. A path of one step, a side
/// count other than two, and an explicit reference keep operands and geometry.
fn retain_prior(node: &ConstraintNode<'_>, rejection: Rejection) -> Rejection {
    let prior = match rejection.code {
        InventorLossCode::AssemblyConstraintOperandsNative
        | InventorLossCode::AssemblyConstraintGeometryNative => prior_gate(node),
        _ => None,
    };
    match prior {
        Some(code) => Rejection::new(code, rejection.reason),
        None => rejection,
    }
}

/// The loss a frame joint or a non-depth-1 path charged before this projection.
///
/// A side count other than two, and an explicit reference, keep the operands
/// or geometry loss this projection charged. Kind-native is only a missing
/// length on a rotational or rigid joint, or a copy that is not a unit
/// right-handed frame.
fn prior_gate(node: &ConstraintNode<'_>) -> Option<InventorLossCode> {
    if node.sides.len() != 2 || node.flags & EXPLICIT_REFERENCE_FLAG != 0 {
        return None;
    }
    if node.sides.iter().any(|side| side.path.len() != 1) {
        return Some(InventorLossCode::AssemblyConstraintPathNative);
    }
    if !matches!(node.kind, KIND_ROTATIONAL | KIND_RIGID | KIND_CYLINDRICAL) {
        return None;
    }
    let missing_length =
        matches!(node.kind, KIND_ROTATIONAL | KIND_RIGID) && node.value(ROLE_LENGTH).is_none();
    if missing_length || node.sides.iter().any(|side| !unit_frame(&side.geometry)) {
        return Some(InventorLossCode::AssemblyConstraintKindNative);
    }
    None
}

/// The joint of one constraint, before an earlier gate is restored.
fn project_joint(
    occurrences: &OccurrenceIndex,
    root: &ProductDefinitionId,
    node: &ConstraintNode<'_>,
) -> Result<Feature, Failure> {
    if node.kind == KIND_PROJECTED {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintProjectionNative,
            "kind 11 is a projected reference",
        )
        .into());
    }
    let Some(kind) = ProjectedKind::of(node.kind) else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintKindNative,
            format!("kind {} has no neutral joint mapping", node.kind),
        )
        .into());
    };
    if node.has_limits() {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintLimitsNative,
            "the constraint stores limit parameters",
        )
        .into());
    }
    if node.flags & EXPLICIT_REFERENCE_FLAG != 0 {
        return explicit_angle(occurrences, root, node);
    }
    if node.sides.len() != 2 {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            format!("the constraint lists {} sides", node.sides.len()),
        )
        .into());
    }
    if kind.frames() {
        return motion_joint(occurrences, root, node, kind);
    }
    let unit = if kind == ProjectedKind::Angle {
        ROLE_ANGLE
    } else {
        ROLE_LENGTH
    };
    let Some(value) = node.value(unit) else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the constraint stores no value parameter of its unit",
        )
        .into());
    };
    let mut connectors = Vec::with_capacity(2);
    let mut placed = Vec::with_capacity(2);
    for (position, side) in node.sides.iter().enumerate() {
        let (context, transform) = placed_side(occurrences, root, side).map_err(Failure::Reject)?;
        let turned = node.turned(position);
        let connector =
            connector(side, &context, turned, node.suppressed()).map_err(Failure::Reject)?;
        connectors.push(connector);
        placed.push((side, transform, turned));
    }
    let [first, second]: [JointConnector; 2] = connectors.try_into().map_err(|_| {
        Failure::Reject(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the constraint does not list two connectors",
        ))
    })?;
    let placed: [SidePlacement<'_>; 2] = placed.try_into().map_err(|_| {
        Failure::Reject(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the constraint does not list two sides",
        ))
    })?;
    let (joint_kind, alignment, swap) = match kind {
        ProjectedKind::Mate => mate_pair(node, &placed, value.value)?,
        ProjectedKind::Flush => {
            let (joint_kind, alignment) = plane_pair(node, &placed, value.value, true)?;
            (joint_kind, alignment, false)
        }
        ProjectedKind::Insert => {
            let (joint_kind, alignment) = insert_pair(node, &placed, value.value)?;
            (joint_kind, alignment, false)
        }
        ProjectedKind::Angle => {
            let (joint_kind, alignment) = angle_pair(node, &placed, value.value)?;
            (joint_kind, alignment, false)
        }
        // Frame kinds return above, before the value-parameter gate.
        ProjectedKind::Rotational | ProjectedKind::Rigid | ProjectedKind::Cylindrical => {
            return Err(Rejection::new(
                InventorLossCode::AssemblyConstraintKindNative,
                "the kind is a frame joint",
            )
            .into());
        }
    };
    let (first, second) = if swap {
        (second, first)
    } else {
        (first, second)
    };
    feature(node, first, second, joint_kind, alignment).map_err(Failure::Error)
}

impl From<Rejection> for Failure {
    fn from(rejection: Rejection) -> Self {
        Self::Reject(rejection)
    }
}

/// The pick context and placement of a side, or the reason the side has none.
///
/// An empty path is the assembly's own geometry. A one-step path uses the
/// occurrence transform and ignores level matrices. A longer path composes
/// that transform with one matrix per later step. The resolved connector
/// value stays in the geometry owner's coordinates; the placement is used
/// only to check the kind's rule.
fn placed_side(
    occurrences: &OccurrenceIndex,
    root: &ProductDefinitionId,
    side: &ConstraintSide<'_>,
) -> Result<(PickContext, Option<Transform>), Rejection> {
    let path_rejection =
        |reason: String| Rejection::new(InventorLossCode::AssemblyConstraintPathNative, reason);
    if side.path.is_empty() {
        return Ok((
            PickContext::Definition(DefinitionRef {
                definition: root.clone(),
                configuration: None,
            }),
            Some(Transform::identity()),
        ));
    }
    let first = side.path[0];
    let (id, transform) = match occurrences.get(&first) {
        Some(Some((id, transform))) => (id, *transform),
        Some(None) => return Err(path_rejection(format!("occurrence {first} is ambiguous"))),
        None => {
            return Err(path_rejection(format!(
                "occurrence {first} is not placed by the decode"
            )))
        }
    };
    if side.path.len() == 1 {
        return Ok((occurrence_context(id), transform));
    }
    let Some(transform) = transform else {
        return Err(path_rejection("the occurrence has no placement".to_owned()));
    };
    let Some(levels) = side.levels.as_ref() else {
        return Err(path_rejection(
            "the side stores no level matrices".to_owned(),
        ));
    };
    if levels.len() != side.path.len() - 1 {
        return Err(path_rejection(format!(
            "the side stores {} level matrices for a path of {} steps",
            levels.len(),
            side.path.len()
        )));
    }
    let placed = compose_levels(transform, levels)?;
    Ok((nested_context(id, &side.path[1..])?, Some(placed)))
}

/// The occurrence pick of a one-step path.
fn occurrence_context(id: &OccurrenceId) -> PickContext {
    PickContext::Occurrence(OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(id.clone()),
        configuration: None,
    }]))
}

/// The pick of a nested path: the placed occurrence, then one native step
/// per later identifier. The decoder does not insert those occurrences.
fn nested_context(id: &OccurrenceId, later: &[u32]) -> Result<PickContext, Rejection> {
    let mut steps = Vec::with_capacity(1 + later.len());
    steps.push(PathStep {
        occurrence: StepRef::Occurrence(id.clone()),
        configuration: None,
    });
    for step in later {
        let text = NonBlankString::new(step.to_string()).ok_or_else(|| {
            Rejection::new(
                InventorLossCode::AssemblyConstraintPathNative,
                "a path step has no identifier",
            )
        })?;
        steps.push(PathStep {
            occurrence: StepRef::Native(NativeName {
                codec: cadmpeg_ir::codec_id!("inventor"),
                value: NativeNameValue::Text(text),
            }),
            configuration: None,
        });
    }
    Ok(PickContext::Occurrence(OccurrencePath(steps)))
}

/// The occurrence transform composed on the right with each level matrix.
/// A level matrix is stored in centimetres; only its translation is scaled
/// to millimetres.
fn compose_levels(mut placed: Transform, levels: &[CompactMatrix]) -> Result<Transform, Rejection> {
    for matrix in levels {
        let level = level_transform(matrix).ok_or_else(|| {
            Rejection::new(
                InventorLossCode::AssemblyConstraintPathNative,
                "a level matrix is not a placement",
            )
        })?;
        placed = placed.compose(level).map_err(|_| {
            Rejection::new(
                InventorLossCode::AssemblyConstraintPathNative,
                "the composed placement is not finite",
            )
        })?;
    }
    Ok(placed)
}

/// A level matrix as a millimetre transform. The bottom row must be
/// `0 0 0 1`.
fn level_transform(matrix: &CompactMatrix) -> Option<Transform> {
    let rows = matrix.rows();
    if rows[3] != [0.0, 0.0, 0.0, 1.0] {
        return None;
    }
    Transform::affine([
        [rows[0][0], rows[0][1], rows[0][2], rows[0][3] * MM_PER_CM],
        [rows[1][0], rows[1][1], rows[1][2], rows[1][3] * MM_PER_CM],
        [rows[2][0], rows[2][1], rows[2][2], rows[2][3] * MM_PER_CM],
    ])
}

/// The pick of a side: a native pick of its geometry copy record.
fn pick_selection(side: &ConstraintSide<'_>, context: &PickContext) -> OrderedSelection {
    let native = format!(
        "inventor:rse:record#{}-{}",
        side.segment_token, side.copy_ordinal
    );
    let pick = Picked {
        target: PickTarget::Native { within: None },
        context: Some(context.clone()),
        native: NonBlankString::new(native).map(|text| NativeName {
            codec: cadmpeg_ir::codec_id!("inventor"),
            value: NativeNameValue::Text(text),
        }),
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    };
    cadmpeg_ir::design::selection::Selection {
        at: Anchor::Current,
        picks: Members::new(vec![pick]).map_or(Picks::Unread, Picks::Named),
        native: None,
    }
}

/// The construction inputs of a connector: one pick of the side's copy.
fn inputs(selection: OrderedSelection) -> Vec<ConstructionInput> {
    vec![ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(selection)),
        value: None,
        reversed: None,
    }]
}

/// The connector of a side: a construction on a pick of the side's geometry
/// copy, with the copy's value as its resolved value in the owner's
/// coordinates, in millimetres. A suppressed constraint states no resolved
/// value.
fn connector(
    side: &ConstraintSide<'_>,
    context: &PickContext,
    turned: bool,
    suppressed: bool,
) -> Result<JointConnector, Rejection> {
    let geometry_rejection =
        |reason: String| Rejection::new(InventorLossCode::AssemblyConstraintGeometryNative, reason);
    match &side.geometry {
        GeometryCopy::Plane { origin, u, v } => {
            let normal = cross(*u, *v);
            let normal = if turned { neg(normal) } else { normal };
            let resolved = if suppressed {
                None
            } else {
                Some(plane_value(*origin, normal, *u).map_err(geometry_rejection)?)
            };
            Ok(JointConnector::Plane(Construction {
                inputs: inputs(pick_selection(side, context)),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved,
                resolved_in: BTreeMap::new(),
            }))
        }
        GeometryCopy::Line { point, direction } => {
            let direction = if turned { neg(*direction) } else { *direction };
            let resolved = if suppressed {
                None
            } else {
                Some(axis_value(*point, direction).map_err(geometry_rejection)?)
            };
            Ok(JointConnector::Axis(Construction {
                inputs: inputs(pick_selection(side, context)),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved,
                resolved_in: BTreeMap::new(),
            }))
        }
        GeometryCopy::Circle { centre, normal, .. } => {
            let normal = if turned { neg(*normal) } else { *normal };
            let resolved = if suppressed {
                None
            } else {
                Some(axis_value(*centre, normal).map_err(geometry_rejection)?)
            };
            Ok(JointConnector::Axis(Construction {
                inputs: inputs(pick_selection(side, context)),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved,
                resolved_in: BTreeMap::new(),
            }))
        }
        GeometryCopy::Direction { direction } => {
            let direction = if turned { neg(*direction) } else { *direction };
            let resolved = if suppressed {
                None
            } else {
                Some(direction_value(direction).map_err(geometry_rejection)?)
            };
            Ok(JointConnector::Direction(Construction {
                inputs: inputs(pick_selection(side, context)),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved,
                resolved_in: BTreeMap::new(),
            }))
        }
        GeometryCopy::Point { .. } | GeometryCopy::Cylinder { .. } | GeometryCopy::Frame { .. } => {
            Err(geometry_rejection(format!(
                "the side's {} copy has no connector mapping",
                geometry_word(&side.geometry)
            )))
        }
        GeometryCopy::Unread => Err(geometry_rejection(
            "the side's geometry copy is not decoded".to_owned(),
        )),
    }
}

/// The word of a geometry copy's kind.
fn geometry_word(geometry: &GeometryCopy) -> &'static str {
    match geometry {
        GeometryCopy::Plane { .. } => "plane",
        GeometryCopy::Line { .. } => "line",
        GeometryCopy::Direction { .. } => "direction",
        GeometryCopy::Point { .. } => "point",
        GeometryCopy::Circle { .. } => "circle",
        GeometryCopy::Cylinder { .. } => "cylinder",
        GeometryCopy::Frame { .. } => "frame",
        GeometryCopy::Unread => "unread",
    }
}

/// The resolved plane of a copy: origin in millimetres, normal and u axis as
/// unit vectors. The stored axes need not be unit; the reader normalizes
/// them and refuses only a zero or non-finite vector.
fn plane_value(origin: [f64; 3], normal: [f64; 3], u: [f64; 3]) -> Result<PlaneValue, String> {
    let origin = FinitePoint3::new(Point3::new(
        origin[0] * MM_PER_CM,
        origin[1] * MM_PER_CM,
        origin[2] * MM_PER_CM,
    ))
    .ok_or_else(|| "the plane origin is not finite".to_owned())?;
    let normal = UnitVector3::normalized(Vector3::new(normal[0], normal[1], normal[2]))
        .ok_or_else(|| "the plane normal is zero or not finite".to_owned())?;
    let x_axis = UnitVector3::normalized(Vector3::new(u[0], u[1], u[2]))
        .ok_or_else(|| "the plane u axis is zero or not finite".to_owned())?;
    Ok(PlaneValue {
        origin,
        normal,
        x_axis,
    })
}

/// The resolved axis of a copy: point in millimetres, direction as a unit
/// vector. The stored direction need not be unit; the reader normalizes it
/// and refuses only a zero or non-finite vector.
fn axis_value(point: [f64; 3], direction: [f64; 3]) -> Result<AxisValue, String> {
    let origin = FinitePoint3::new(Point3::new(
        point[0] * MM_PER_CM,
        point[1] * MM_PER_CM,
        point[2] * MM_PER_CM,
    ))
    .ok_or_else(|| "the axis point is not finite".to_owned())?;
    let direction = UnitVector3::normalized(Vector3::new(direction[0], direction[1], direction[2]))
        .ok_or_else(|| "the axis direction is zero or not finite".to_owned())?;
    Ok(AxisValue { origin, direction })
}

/// The resolved direction of a copy as a unit vector. The stored direction
/// need not be unit; the reader normalizes it and refuses only a zero or
/// non-finite vector.
fn direction_value(direction: [f64; 3]) -> Result<UnitVector3, String> {
    UnitVector3::normalized(Vector3::new(direction[0], direction[1], direction[2]))
        .ok_or_else(|| "the direction is zero or not finite".to_owned())
}

/// The most a line mate's stored offset may differ from zero, in centimetres.
const ZERO_OFFSET_TOLERANCE: f64 = 1e-9;

/// The kind, alignment, and whether the connectors are stored in reverse
/// side order. A plane pair states a coincident joint with opposed planes.
/// A line pair with a zero offset states concentric axes. Only the side-1
/// turn bit, or both turn bits, states opposed alignment when the status
/// byte is zero. A line and a plane state a coincident joint with the plane
/// first.
fn mate_pair(
    node: &ConstraintNode<'_>,
    placed: &[SidePlacement<'_>; 2],
    value: f64,
) -> Result<(JointKind, Option<Alignment>, bool), Failure> {
    let [first, second] = placed;
    match (&first.0.geometry, &second.0.geometry) {
        (GeometryCopy::Plane { .. }, GeometryCopy::Plane { .. }) => {
            let (kind, alignment) = plane_pair(node, placed, value, false)?;
            Ok((kind, alignment, false))
        }
        (GeometryCopy::Line { .. }, GeometryCopy::Line { .. }) => {
            let (kind, alignment) = line_pair(node, placed, value)?;
            Ok((kind, alignment, false))
        }
        (GeometryCopy::Line { .. }, GeometryCopy::Plane { .. })
        | (GeometryCopy::Plane { .. }, GeometryCopy::Line { .. }) => {
            line_plane_pair(node, placed, value)
        }
        _ => Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            format!(
                "a mate lists {} and {} sides",
                geometry_word(&first.0.geometry),
                geometry_word(&second.0.geometry)
            ),
        )
        .into()),
    }
}

/// A mate on a line and a plane: coincident, with the plane connector first.
/// The offset is the stored length along the plane normal. A path longer
/// than one step stays native; only an empty path or a one-step path was
/// checked against the placed geometry.
fn line_plane_pair(
    node: &ConstraintNode<'_>,
    placed: &[SidePlacement<'_>; 2],
    value: f64,
) -> Result<(JointKind, Option<Alignment>, bool), Failure> {
    let [first, second] = placed;
    if first.0.path.len() > 1 || second.0.path.len() > 1 {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "a line and plane mate names a path longer than one step",
        )
        .into());
    }
    let plane_second = matches!(first.0.geometry, GeometryCopy::Line { .. });
    if !node.suppressed() {
        let (plane, line) = if plane_second {
            (*second, *first)
        } else {
            (*first, *second)
        };
        verify_line_plane(plane, line, value)?;
    }
    let offset = Length::new(value * MM_PER_CM).ok_or_else(|| {
        Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the offset is not finite",
        )
    })?;
    Ok((
        JointKind::Coincident {
            offset: Some(Dimension::Literal(offset)),
        },
        None,
        plane_second,
    ))
}

/// The kind of a mate on two line sides: concentric axes.
///
/// Neither turn bit states no alignment. Only the side-1 turn bit, or both
/// turn bits, states opposed alignment when the status byte is zero: the
/// placed directions oppose. An empty path and a longer path use the same
/// placement. A nonzero offset, only the side-2 turn bit, or a nonzero
/// status stays native.
fn line_pair(
    node: &ConstraintNode<'_>,
    placed: &[SidePlacement<'_>; 2],
    value: f64,
) -> Result<(JointKind, Option<Alignment>), Failure> {
    if value.abs() > ZERO_OFFSET_TOLERANCE {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            format!("a line mate states the offset {value}"),
        )
        .into());
    }
    if node.turned(1) && !node.turned(0) {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "a line mate turns only side 2",
        )
        .into());
    }
    let turned = node.turned(0);
    if turned && node.status != 0 {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "a turned line mate has a nonzero status",
        )
        .into());
    }
    if !node.suppressed() {
        verify_lines(placed[0], placed[1])?;
        if turned {
            verify_opposed_lines(placed[0], placed[1])?;
        }
    }
    Ok((JointKind::Concentric, turned.then_some(Alignment::Opposed)))
}

/// An angle with an explicit reference: three direction sides.
///
/// The stored value is the signed angle from the first direction to the
/// second about the third. The joint states that absolute value on the first
/// two directions. Each path is one step. A longer path stays native. An
/// empty path, a turned side, or the opposed-or-undirected flag stays native.
fn explicit_angle(
    occurrences: &OccurrenceIndex,
    root: &ProductDefinitionId,
    node: &ConstraintNode<'_>,
) -> Result<Feature, Failure> {
    if node.kind != KIND_ANGLE || node.sides.len() != 3 {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            format!("an explicit reference lists {} sides", node.sides.len()),
        )
        .into());
    }
    let Some(parameter) = node.value(ROLE_ANGLE) else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the constraint stores no value parameter of its unit",
        )
        .into());
    };
    let value = parameter.value;
    if node.sides.iter().any(|side| side.path.len() > 1) {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintPathNative,
            "an explicit angle names a path longer than one step",
        )
        .into());
    }
    let mut connectors = Vec::with_capacity(2);
    let mut placed = Vec::with_capacity(3);
    for (position, side) in node.sides.iter().enumerate() {
        let (context, transform) = placed_side(occurrences, root, side).map_err(Failure::Reject)?;
        if position < 2 {
            let connector =
                connector(side, &context, false, node.suppressed()).map_err(Failure::Reject)?;
            connectors.push(connector);
        }
        placed.push((side, transform, false));
    }
    if node.sides.iter().any(|side| side.path.len() != 1) {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "an explicit angle names a path other than one step",
        )
        .into());
    }
    if node.turned(0) || node.turned(1) || node.flags & OPPOSED_OR_UNDIRECTED_FLAG != 0 {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "an explicit angle turns a side or states no sense",
        )
        .into());
    }
    if value.abs() > std::f64::consts::PI + ANGLE_TOLERANCE {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            format!("the angle {value} rad exceeds one half turn"),
        )
        .into());
    }
    let [first, second, third]: [SidePlacement<'_>; 3] = placed.try_into().map_err(|_| {
        Failure::Reject(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the constraint does not list three sides",
        ))
    })?;
    for side in [&first, &second, &third] {
        if !matches!(side.0.geometry, GeometryCopy::Direction { .. }) {
            return Err(Rejection::new(
                InventorLossCode::AssemblyConstraintOperandsNative,
                format!(
                    "an explicit angle lists a {} side",
                    geometry_word(&side.0.geometry)
                ),
            )
            .into());
        }
    }
    if !node.suppressed() {
        verify_explicit_angle(first, second, third, value)?;
    }
    let angle = Angle::new(value.abs()).ok_or_else(|| {
        Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the angle is not finite",
        )
    })?;
    let [first, second]: [JointConnector; 2] = connectors.try_into().map_err(|_| {
        Failure::Reject(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the constraint does not list two connectors",
        ))
    })?;
    feature(
        node,
        first,
        second,
        JointKind::Angle {
            angle: Some(Dimension::Literal(angle)),
            limits: None,
        },
        None,
    )
    .map_err(Failure::Error)
}

/// The kind and alignment of a mate or flush on two plane sides.
fn plane_pair(
    node: &ConstraintNode<'_>,
    placed: &[SidePlacement<'_>; 2],
    value: f64,
    flush: bool,
) -> Result<(JointKind, Option<Alignment>), Failure> {
    let [first, second] = placed;
    let (GeometryCopy::Plane { .. }, GeometryCopy::Plane { .. }) =
        (&first.0.geometry, &second.0.geometry)
    else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            format!(
                "a {} lists {} and {} sides",
                if flush { "flush" } else { "mate" },
                geometry_word(&first.0.geometry),
                geometry_word(&second.0.geometry)
            ),
        )
        .into());
    };
    if !node.suppressed() {
        verify_planes(*first, *second, value, flush)?;
    }
    let offset = Length::new(value * MM_PER_CM).ok_or_else(|| {
        Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the offset is not finite",
        )
    })?;
    Ok((
        JointKind::Coincident {
            offset: Some(Dimension::Literal(offset)),
        },
        Some(if flush {
            Alignment::Aligned
        } else {
            Alignment::Opposed
        }),
    ))
}

/// The kind and alignment of an insert on two circle sides.
fn insert_pair(
    node: &ConstraintNode<'_>,
    placed: &[SidePlacement<'_>; 2],
    value: f64,
) -> Result<(JointKind, Option<Alignment>), Failure> {
    let [first, second] = placed;
    let (GeometryCopy::Circle { .. }, GeometryCopy::Circle { .. }) =
        (&first.0.geometry, &second.0.geometry)
    else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            format!(
                "an insert lists {} and {} sides",
                geometry_word(&first.0.geometry),
                geometry_word(&second.0.geometry)
            ),
        )
        .into());
    };
    let opposed = node.flags & OPPOSED_OR_UNDIRECTED_FLAG != 0;
    if !node.suppressed() {
        verify_circles(*first, *second, value, opposed)?;
    }
    let offset = Length::new(value * MM_PER_CM).ok_or_else(|| {
        Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the offset is not finite",
        )
    })?;
    Ok((
        JointKind::Insert {
            offset: Some(Dimension::Literal(offset)),
        },
        Some(if opposed {
            Alignment::Opposed
        } else {
            Alignment::Aligned
        }),
    ))
}

/// The kind of an angle on two direction sides.
fn angle_pair(
    node: &ConstraintNode<'_>,
    placed: &[SidePlacement<'_>; 2],
    value: f64,
) -> Result<(JointKind, Option<Alignment>), Failure> {
    let [first, second] = placed;
    let (GeometryCopy::Direction { .. }, GeometryCopy::Direction { .. }) =
        (&first.0.geometry, &second.0.geometry)
    else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            format!(
                "an angle lists {} and {} sides",
                geometry_word(&first.0.geometry),
                geometry_word(&second.0.geometry)
            ),
        )
        .into());
    };
    if value.abs() > std::f64::consts::PI + ANGLE_TOLERANCE {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            format!("the angle {value} rad exceeds one half turn"),
        )
        .into());
    }
    if !node.suppressed() {
        verify_directions(
            *first,
            *second,
            value,
            node.flags & OPPOSED_OR_UNDIRECTED_FLAG != 0,
        )?;
    }
    let angle = Angle::new(value.abs()).ok_or_else(|| {
        Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the angle is not finite",
        )
    })?;
    Ok((
        JointKind::Angle {
            angle: Some(Dimension::Literal(angle)),
            limits: None,
        },
        None,
    ))
}

/// The feature of a projected constraint.
fn feature(
    node: &ConstraintNode<'_>,
    first: JointConnector,
    second: JointConnector,
    kind: JointKind,
    alignment: Option<Alignment>,
) -> Result<Feature, CodecError> {
    let key = IdentityKey::try_new(format!("{}-{}", node.segment_token, node.record_ordinal))
        .map_err(CodecError::malformed)?;
    Ok(Feature {
        id: FeatureId::compose(
            &cadmpeg_ir::identity_namespace!("inventor", "design", "feature"),
            key,
        ),
        name: None,
        suppressed: node.suppressed().then_some(Dimension::Literal(true)),
        definition: FeatureDefinition {
            operation: FeatureOperation::Joint(Box::new(Joint {
                connectors: [first, second],
                kind,
                alignment,
                native_options: NativeOptions::from([
                    (
                        cadmpeg_ir::codec_name!("inventor:constraint-flags"),
                        NativeOption::Integer(Dimension::Literal(i64::from(node.flags))),
                    ),
                    (
                        cadmpeg_ir::codec_name!("inventor:constraint-bits"),
                        NativeOption::Integer(Dimension::Literal(i64::from(node.bits))),
                    ),
                ]),
                source_settings: NativeOptions::new(),
            })),
            assembly: None,
            refine: None,
            fuzzy_tolerance: None,
        },
        placement: None,
        component: None,
        driven_by: None,
        native_ref: native_record_id(format!(
            "inventor:assembly:constraint#{}-{}",
            node.segment_token, node.record_ordinal
        )),
        unstated: None,
    })
}

// The rule checks on the placed geometry. Each check applies the occurrence
// placement to the copy geometry, in millimetres, and compares the result
// with the sense and the value the constraint states.

/// The placed origin of a copy point, in millimetres.
fn placed_point(transform: &Transform, point: [f64; 3]) -> [f64; 3] {
    let rows = transform.affine_rows();
    let scaled = [
        point[0] * MM_PER_CM,
        point[1] * MM_PER_CM,
        point[2] * MM_PER_CM,
    ];
    [
        rows[0][0] * scaled[0] + rows[0][1] * scaled[1] + rows[0][2] * scaled[2] + rows[0][3],
        rows[1][0] * scaled[0] + rows[1][1] * scaled[1] + rows[1][2] * scaled[2] + rows[1][3],
        rows[2][0] * scaled[0] + rows[2][1] * scaled[1] + rows[2][2] * scaled[2] + rows[2][3],
    ]
}

/// The placed direction of a copy direction.
fn placed_direction(transform: &Transform, direction: [f64; 3]) -> [f64; 3] {
    let rows = transform.affine_rows();
    [
        rows[0][0] * direction[0] + rows[0][1] * direction[1] + rows[0][2] * direction[2],
        rows[1][0] * direction[0] + rows[1][1] * direction[1] + rows[1][2] * direction[2],
        rows[2][0] * direction[0] + rows[2][1] * direction[1] + rows[2][2] * direction[2],
    ]
}

/// The rejection of a side whose occurrence the decode placed without a
/// transform.
fn not_placed() -> Failure {
    Rejection::new(
        InventorLossCode::AssemblyConstraintPathNative,
        "the occurrence has no placement",
    )
    .into()
}

/// The rejection of a rule that the placed geometry does not hold.
fn not_satisfied(reason: String) -> Failure {
    Rejection::new(InventorLossCode::AssemblyConstraintNotSatisfied, reason).into()
}

/// The placed plane of a side: origin and turned normal.
fn placed_plane(side: SidePlacement<'_>) -> Result<([f64; 3], [f64; 3]), Failure> {
    let (side, transform, turned) = side;
    let Some(transform) = transform else {
        return Err(not_placed());
    };
    let GeometryCopy::Plane { origin, u, v } = &side.geometry else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the side is not a plane",
        )
        .into());
    };
    let normal = cross(*u, *v);
    let normal = placed_direction(&transform, normal);
    let normal = if turned { neg(normal) } else { normal };
    Ok((placed_point(&transform, *origin), normal))
}

/// The placed line of a side: point and turned direction.
fn placed_line(side: SidePlacement<'_>) -> Result<([f64; 3], [f64; 3]), Failure> {
    let (side, transform, turned) = side;
    let Some(transform) = transform else {
        return Err(not_placed());
    };
    let GeometryCopy::Line { point, direction } = &side.geometry else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the side is not a line",
        )
        .into());
    };
    let direction = placed_direction(&transform, *direction);
    let direction = if turned { neg(direction) } else { direction };
    Ok((placed_point(&transform, *point), direction))
}

/// The placed circle of a side: centre and turned normal.
fn placed_circle(side: SidePlacement<'_>) -> Result<([f64; 3], [f64; 3]), Failure> {
    let (side, transform, turned) = side;
    let Some(transform) = transform else {
        return Err(not_placed());
    };
    let GeometryCopy::Circle { centre, normal, .. } = &side.geometry else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the side is not a circle",
        )
        .into());
    };
    let normal = placed_direction(&transform, *normal);
    let normal = if turned { neg(normal) } else { normal };
    Ok((placed_point(&transform, *centre), normal))
}

/// The placed turned direction of a direction side.
fn placed_direction_of(side: SidePlacement<'_>) -> Result<[f64; 3], Failure> {
    let (side, transform, turned) = side;
    let Some(transform) = transform else {
        return Err(not_placed());
    };
    let GeometryCopy::Direction { direction } = &side.geometry else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the side is not a direction",
        )
        .into());
    };
    let direction = placed_direction(&transform, *direction);
    Ok(if turned { neg(direction) } else { direction })
}

/// The length of a placed vector, when it is finite and nonzero. A zero or
/// non-finite placed vector states no sense or offset, so every rule check
/// refuses it instead of dividing by its length.
fn placed_norm(vector: [f64; 3]) -> Option<f64> {
    let norm = norm(vector);
    (norm.is_finite() && norm > 0.0).then_some(norm)
}

/// Checks a mate or flush on two placed planes.
fn verify_planes(
    first: SidePlacement<'_>,
    second: SidePlacement<'_>,
    value: f64,
    flush: bool,
) -> Result<(), Failure> {
    let (origin1, normal1) = placed_plane(first)?;
    let (origin2, normal2) = placed_plane(second)?;
    let (Some(norm1), Some(norm2)) = (placed_norm(normal1), placed_norm(normal2)) else {
        return Err(not_satisfied(
            "a placed plane normal is zero or not finite".to_owned(),
        ));
    };
    let sense = dot(normal1, normal2) / (norm1 * norm2);
    let wanted = if flush { 1.0 } else { -1.0 };
    if !sense.is_finite() || (sense - wanted).abs() > SENSE_TOLERANCE {
        return Err(not_satisfied(format!(
            "the placed normals have dot product {sense:.6}, the constraint states {wanted:.1}"
        )));
    }
    let apart = sub(origin2, origin1);
    let offset = dot(apart, normal1) / norm1;
    if !offset.is_finite() || (offset - value * MM_PER_CM).abs() > OFFSET_TOLERANCE {
        return Err(not_satisfied(format!(
            "the placed planes are {offset:.6} mm apart, the constraint states {}",
            value * MM_PER_CM
        )));
    }
    Ok(())
}

/// Checks a mate on a placed plane and a placed line. The line is parallel
/// to the plane, and the signed distance of its point along the plane normal
/// equals the stored length.
fn verify_line_plane(
    plane: SidePlacement<'_>,
    line: SidePlacement<'_>,
    value: f64,
) -> Result<(), Failure> {
    let (origin, normal) = placed_plane(plane)?;
    let (point, direction) = placed_line(line)?;
    let (Some(normal_norm), Some(direction_norm)) = (placed_norm(normal), placed_norm(direction))
    else {
        return Err(not_satisfied(
            "a placed line or plane axis is zero or not finite".to_owned(),
        ));
    };
    let parallel = dot(direction, normal).abs() / (normal_norm * direction_norm);
    if !parallel.is_finite() || parallel > SENSE_TOLERANCE {
        return Err(not_satisfied(
            "the placed line is not parallel to the plane".to_owned(),
        ));
    }
    let signed = dot(sub(point, origin), normal) / normal_norm;
    if !signed.is_finite() || (signed - value * MM_PER_CM).abs() > OFFSET_TOLERANCE {
        return Err(not_satisfied(format!(
            "the placed line is {signed:.6} mm from the plane, the constraint states {}",
            value * MM_PER_CM
        )));
    }
    Ok(())
}

/// Checks a mate on two placed lines: parallel directions and collinear axes.
fn verify_lines(first: SidePlacement<'_>, second: SidePlacement<'_>) -> Result<(), Failure> {
    let (point1, direction1) = placed_line(first)?;
    let (point2, direction2) = placed_line(second)?;
    let (Some(norm1), Some(norm2)) = (placed_norm(direction1), placed_norm(direction2)) else {
        return Err(not_satisfied(
            "a placed line direction is zero or not finite".to_owned(),
        ));
    };
    let parallel = dot(direction1, direction2).abs() / (norm1 * norm2);
    if !parallel.is_finite() || (parallel - 1.0).abs() > SENSE_TOLERANCE {
        return Err(not_satisfied(
            "the placed line directions are not parallel".to_owned(),
        ));
    }
    let apart = sub(point2, point1);
    let along = dot(apart, direction1) / norm1;
    let across = norm(sub(apart, scale(direction1, along / norm1)));
    if !across.is_finite() || across > OFFSET_TOLERANCE {
        return Err(not_satisfied(format!(
            "the placed line axes are {across:.6} mm apart"
        )));
    }
    Ok(())
}

/// Checks that two placed line directions oppose. A turned line mate states
/// this sense after the turn bits negate the stored directions.
fn verify_opposed_lines(
    first: SidePlacement<'_>,
    second: SidePlacement<'_>,
) -> Result<(), Failure> {
    let (_, direction1) = placed_line(first)?;
    let (_, direction2) = placed_line(second)?;
    let (Some(norm1), Some(norm2)) = (placed_norm(direction1), placed_norm(direction2)) else {
        return Err(not_satisfied(
            "a placed line direction is zero or not finite".to_owned(),
        ));
    };
    let sense = dot(direction1, direction2) / (norm1 * norm2);
    if !sense.is_finite() || (sense + 1.0).abs() > SENSE_TOLERANCE {
        return Err(not_satisfied(format!(
            "the placed line directions have dot product {sense:.6}, the constraint states -1.0"
        )));
    }
    Ok(())
}

/// Checks an insert on two placed circles.
fn verify_circles(
    first: SidePlacement<'_>,
    second: SidePlacement<'_>,
    value: f64,
    opposed: bool,
) -> Result<(), Failure> {
    let (centre1, normal1) = placed_circle(first)?;
    let (centre2, normal2) = placed_circle(second)?;
    let (Some(norm1), Some(norm2)) = (placed_norm(normal1), placed_norm(normal2)) else {
        return Err(not_satisfied(
            "a placed circle normal is zero or not finite".to_owned(),
        ));
    };
    let parallel = dot(normal1, normal2).abs() / (norm1 * norm2);
    if !parallel.is_finite() || (parallel - 1.0).abs() > SENSE_TOLERANCE {
        return Err(not_satisfied(
            "the placed circle axes are not parallel".to_owned(),
        ));
    }
    let apart = sub(centre2, centre1);
    let along = dot(apart, normal1) / norm1;
    let across = norm(sub(apart, scale(normal1, along / norm1)));
    if !across.is_finite() || across > OFFSET_TOLERANCE {
        return Err(not_satisfied(format!(
            "the placed circle axes are {across:.6} mm apart"
        )));
    }
    let sense = dot(normal1, normal2) / (norm1 * norm2);
    let wanted = if opposed { -1.0 } else { 1.0 };
    if !sense.is_finite() || (sense - wanted).abs() > SENSE_TOLERANCE {
        return Err(not_satisfied(format!(
            "the placed axes have dot product {sense:.6}, the constraint states {wanted:.1}"
        )));
    }
    if !along.is_finite() || (along - value * MM_PER_CM).abs() > OFFSET_TOLERANCE {
        return Err(not_satisfied(format!(
            "the placed circles are {along:.6} mm apart along the axis, the constraint states {}",
            value * MM_PER_CM
        )));
    }
    Ok(())
}

/// Checks an angle on two placed directions. A directed angle holds when the
/// placed directions make the stored angle; an undirected angle (the
/// opposed-or-undirected flag) also holds when they make its supplement,
/// because the flag states no sense of either direction.
fn verify_directions(
    first: SidePlacement<'_>,
    second: SidePlacement<'_>,
    value: f64,
    undirected: bool,
) -> Result<(), Failure> {
    let direction1 = placed_direction_of(first)?;
    let direction2 = placed_direction_of(second)?;
    let (Some(norm1), Some(norm2)) = (placed_norm(direction1), placed_norm(direction2)) else {
        return Err(not_satisfied(
            "a placed direction is zero or not finite".to_owned(),
        ));
    };
    let cosine = (dot(direction1, direction2) / (norm1 * norm2)).clamp(-1.0, 1.0);
    if !cosine.is_finite() {
        return Err(not_satisfied(
            "the placed directions state no angle".to_owned(),
        ));
    }
    let held = cosine.acos();
    let wanted = value.abs();
    let matched = (held - wanted).abs() <= SENSE_TOLERANCE
        || (undirected && (held - (std::f64::consts::PI - wanted)).abs() <= SENSE_TOLERANCE);
    if !matched {
        return Err(not_satisfied(format!(
            "the placed directions are {held:.6} rad apart, the constraint states {wanted:.6}"
        )));
    }
    Ok(())
}

/// Checks an explicit angle. The stored value is the signed angle from the
/// first direction to the second about the third, with no turn applied.
fn verify_explicit_angle(
    from: SidePlacement<'_>,
    to: SidePlacement<'_>,
    about: SidePlacement<'_>,
    value: f64,
) -> Result<(), Failure> {
    let from = placed_direction_of(from)?;
    let to = placed_direction_of(to)?;
    let about = placed_direction_of(about)?;
    if [from, to, about]
        .into_iter()
        .any(|v| placed_norm(v).is_none())
    {
        return Err(not_satisfied(
            "a placed direction is zero or not finite".to_owned(),
        ));
    }
    let Some(held) = signed_angle(from, to, about) else {
        return Err(not_satisfied(
            "a placed direction is parallel to the reference axis".to_owned(),
        ));
    };
    let gap = circular_gap(held, value);
    if !gap.is_finite() || gap > SENSE_TOLERANCE {
        return Err(not_satisfied(format!(
            "the placed directions make {held:.6} rad about the reference, the constraint states {value:.6}"
        )));
    }
    Ok(())
}

/// The signed angle from `from` to `to` about `about`, in radians, measured
/// between the two directions projected into the plane normal to `about`. A
/// direction within the sense tolerance of the axis has no angle about it.
fn signed_angle(from: [f64; 3], to: [f64; 3], about: [f64; 3]) -> Option<f64> {
    let about = scale(about, 1.0 / placed_norm(about)?);
    let projected = |vector: [f64; 3]| -> Option<[f64; 3]> {
        let unit = scale(vector, 1.0 / placed_norm(vector)?);
        let across = sub(unit, scale(about, dot(unit, about)));
        let length = placed_norm(across)?;
        (length > SENSE_TOLERANCE).then(|| scale(across, 1.0 / length))
    };
    let (from, to) = (projected(from)?, projected(to)?);
    let angle = dot(cross(from, to), about).atan2(dot(from, to));
    angle.is_finite().then_some(angle)
}

/// The shorter circular distance between two angles, in radians.
fn circular_gap(held: f64, wanted: f64) -> f64 {
    let turn = 2.0 * std::f64::consts::PI;
    let mut gap = (held - wanted).rem_euclid(turn);
    if gap > std::f64::consts::PI {
        gap = turn - gap;
    }
    gap
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn scale(a: [f64; 3], factor: f64) -> [f64; 3] {
    [a[0] * factor, a[1] * factor, a[2] * factor]
}

fn neg(a: [f64; 3]) -> [f64; 3] {
    [-a[0], -a[1], -a[2]]
}

/// The joint of a rotational, rigid, or cylindrical constraint.
fn motion_joint(
    occurrences: &OccurrenceIndex,
    root: &ProductDefinitionId,
    node: &ConstraintNode<'_>,
    kind: ProjectedKind,
) -> Result<Feature, Failure> {
    let mut connectors = Vec::with_capacity(2);
    let mut placed = Vec::with_capacity(2);
    for side in &node.sides {
        let (context, transform) = placed_side(occurrences, root, side)?;
        connectors.push(frame_connector(side, &context, node.suppressed())?);
        placed.push((side, transform));
    }
    let [first, second] = two_connectors(connectors)?;
    let [first_side, second_side] = two_sides(placed)?;
    let gap = if matches!(kind, ProjectedKind::Rotational | ProjectedKind::Rigid) {
        Some(required_gap(node)?)
    } else {
        None
    };
    if !node.suppressed() {
        verify_frames(
            kind,
            node.bits & JOINT_OPPOSED_BIT != 0,
            first_side,
            second_side,
            gap,
        )?;
    }
    let (joint_kind, alignment) = motion_kind(kind, node, gap)?;
    feature(node, first, second, joint_kind, alignment).map_err(Failure::Error)
}

/// The two connectors of a joint.
fn two_connectors(connectors: Vec<JointConnector>) -> Result<[JointConnector; 2], Failure> {
    connectors.try_into().map_err(|_| {
        Failure::Reject(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the constraint does not list two connectors",
        ))
    })
}

/// The two placed sides of a joint.
fn two_sides<'a, 'b>(
    placed: Vec<(&'a ConstraintSide<'b>, Option<Transform>)>,
) -> Result<[(&'a ConstraintSide<'b>, Option<Transform>); 2], Failure> {
    placed.try_into().map_err(|_| {
        Failure::Reject(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the constraint does not list two sides",
        ))
    })
}

/// The frame connector of a side. A copy that is not a frame, and a frame
/// whose axes are not unit and right-handed, stays native, including when
/// the constraint is suppressed. A suppressed constraint states no resolved
/// frame; its placement rule is the only check that need not hold.
fn frame_connector(
    side: &ConstraintSide<'_>,
    context: &PickContext,
    suppressed: bool,
) -> Result<JointConnector, Rejection> {
    let GeometryCopy::Frame {
        origin,
        x_axis,
        y_axis,
        z_axis,
    } = &side.geometry
    else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintGeometryNative,
            format!(
                "the side's {} copy has no frame",
                geometry_word(&side.geometry)
            ),
        ));
    };
    let frame = frame_value(*origin, *x_axis, *y_axis, *z_axis).map_err(|reason| {
        Rejection::new(InventorLossCode::AssemblyConstraintGeometryNative, reason)
    })?;
    let resolved = if suppressed { None } else { Some(frame) };
    Ok(JointConnector::Frame(Construction {
        inputs: inputs(pick_selection(side, context)),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    }))
}

/// Whether a copy is a frame whose axes are unit and right-handed.
fn unit_frame(geometry: &GeometryCopy) -> bool {
    let GeometryCopy::Frame {
        origin,
        x_axis,
        y_axis,
        z_axis,
    } = geometry
    else {
        return false;
    };
    frame_value(*origin, *x_axis, *y_axis, *z_axis).is_ok()
}

/// The resolved frame of a copy, in the owner's coordinates, in millimetres.
/// Each stored axis must already be unit within the sense tolerance; the
/// reader does not treat a short axis as a direction to normalize.
fn frame_value(
    origin: [f64; 3],
    x_axis: [f64; 3],
    y_axis: [f64; 3],
    z_axis: [f64; 3],
) -> Result<FrameValue, String> {
    let origin = FinitePoint3::new(Point3::new(
        origin[0] * MM_PER_CM,
        origin[1] * MM_PER_CM,
        origin[2] * MM_PER_CM,
    ))
    .ok_or_else(|| "the frame origin is not finite".to_owned())?;
    if !orthonormal(x_axis, y_axis, z_axis) {
        return Err("the frame axes are not a right-handed orthonormal frame".to_owned());
    }
    let axis = |vector: [f64; 3]| {
        UnitVector3::normalized(Vector3::new(vector[0], vector[1], vector[2]))
            .ok_or_else(|| "the frame axis is zero or not finite".to_owned())
    };
    Ok(FrameValue {
        origin,
        x_axis: axis(x_axis)?,
        y_axis: axis(y_axis)?,
        z_axis: axis(z_axis)?,
    })
}

/// Whether three axes are unit, pairwise perpendicular, and right-handed.
fn orthonormal(x: [f64; 3], y: [f64; 3], z: [f64; 3]) -> bool {
    let unit = |axis: [f64; 3]| {
        let length = norm(axis);
        length.is_finite() && (length - 1.0).abs() <= SENSE_TOLERANCE
    };
    unit(x)
        && unit(y)
        && unit(z)
        && dot(x, y).abs() <= SENSE_TOLERANCE
        && dot(y, z).abs() <= SENSE_TOLERANCE
        && dot(z, x).abs() <= SENSE_TOLERANCE
        && dot(cross(x, y), z) >= 1.0 - SENSE_TOLERANCE
}

/// The length value of a rotational or rigid joint, role `0x0003`.
fn required_gap(node: &ConstraintNode<'_>) -> Result<f64, Failure> {
    node.value(ROLE_LENGTH)
        .map(|parameter| parameter.value)
        .ok_or_else(|| {
            Rejection::new(
                InventorLossCode::AssemblyConstraintOperandsNative,
                "the joint stores no length value",
            )
            .into()
        })
}

/// The motion, offset, and alignment of a frame joint.
///
/// The stored separation is the first origin measured from the second along
/// the second z axis. The neutral offset states the second origin in the
/// first frame, so its z is that separation negated when the axes are
/// aligned and the separation itself when they are opposed.
fn motion_kind(
    kind: ProjectedKind,
    node: &ConstraintNode<'_>,
    gap: Option<f64>,
) -> Result<(JointKind, Option<Alignment>), Failure> {
    let opposed = node.bits & JOINT_OPPOSED_BIT != 0;
    let alignment = Some(if opposed {
        Alignment::Opposed
    } else {
        Alignment::Aligned
    });
    let zero = || Dimension::Literal(Length::ZERO);
    let separation = match (kind, gap) {
        (ProjectedKind::Cylindrical, _) => None,
        (ProjectedKind::Rotational | ProjectedKind::Rigid, Some(gap)) => {
            Some(signed_separation(gap, opposed)?)
        }
        _ => {
            return Err(Rejection::new(
                InventorLossCode::AssemblyConstraintOperandsNative,
                "the joint stores no length value",
            )
            .into())
        }
    };
    let angle = if kind == ProjectedKind::Rigid {
        Some(Dimension::Literal(Angle::default()))
    } else {
        None
    };
    let motion = match kind {
        ProjectedKind::Rotational => JointMotion::Revolute { axis: FrameAxis::Z },
        ProjectedKind::Rigid => JointMotion::Rigid,
        ProjectedKind::Cylindrical => JointMotion::Cylindrical { axis: FrameAxis::Z },
        _ => {
            return Err(Rejection::new(
                InventorLossCode::AssemblyConstraintKindNative,
                "the kind is not a frame joint",
            )
            .into())
        }
    };
    Ok((
        JointKind::Motion {
            motion,
            axes: None,
            offset: JointOffset {
                x: Some(zero()),
                y: Some(zero()),
                z: separation,
                angle,
            },
            limits: Vec::new(),
            drives: Vec::new(),
        },
        alignment,
    ))
}

/// The neutral z offset of a stored separation, in millimetres.
fn signed_separation(gap: f64, opposed: bool) -> Result<Dimension<Length>, Failure> {
    let millimetres = if opposed {
        gap * MM_PER_CM
    } else {
        -gap * MM_PER_CM
    };
    Length::new(millimetres)
        .map(Dimension::Literal)
        .ok_or_else(|| {
            Rejection::new(
                InventorLossCode::AssemblyConstraintOperandsNative,
                "the separation is not finite",
            )
            .into()
        })
}

/// Checks a rotational, rigid, or cylindrical pair on the placed frames.
/// `opposed` is bit `0x200` of the node bits: the z axes point against each
/// other.
fn verify_frames(
    kind: ProjectedKind,
    opposed: bool,
    first: (&ConstraintSide<'_>, Option<Transform>),
    second: (&ConstraintSide<'_>, Option<Transform>),
    gap: Option<f64>,
) -> Result<(), Failure> {
    let first = placed_frame(first)?;
    let second = placed_frame(second)?;
    if !orthonormal(first.x_axis, first.y_axis, first.z_axis)
        || !orthonormal(second.x_axis, second.y_axis, second.z_axis)
    {
        return Err(not_satisfied(
            "a placed frame is not a right-handed orthonormal frame".to_owned(),
        ));
    }
    let wanted = if opposed { -1.0 } else { 1.0 };
    let sense = dot(first.z_axis, second.z_axis);
    if !sense.is_finite() || (sense - wanted).abs() > SENSE_TOLERANCE {
        return Err(not_satisfied(format!(
            "the placed z axes have dot product {sense:.6}, the joint states {wanted:.1}"
        )));
    }
    let apart = sub(first.origin, second.origin);
    let at = [
        dot(apart, second.x_axis),
        dot(apart, second.y_axis),
        dot(apart, second.z_axis),
    ];
    if !at[0].is_finite()
        || !at[1].is_finite()
        || at[0].abs() > OFFSET_TOLERANCE
        || at[1].abs() > OFFSET_TOLERANCE
    {
        return Err(not_satisfied(
            "the placed frames are apart across the motion axis".to_owned(),
        ));
    }
    if matches!(kind, ProjectedKind::Rotational | ProjectedKind::Rigid) {
        let Some(gap) = gap else {
            return Err(Rejection::new(
                InventorLossCode::AssemblyConstraintOperandsNative,
                "the joint stores no length value",
            )
            .into());
        };
        let along = at[2];
        let stated = gap * MM_PER_CM;
        if !along.is_finite() || (along - stated).abs() > OFFSET_TOLERANCE {
            return Err(not_satisfied(format!(
                "the placed frames are {along:.6} mm apart along z, the joint states {stated}"
            )));
        }
    }
    if kind == ProjectedKind::Rigid {
        let turn = dot(cross(second.x_axis, first.x_axis), second.z_axis)
            .atan2(dot(second.x_axis, first.x_axis));
        if !turn.is_finite()
            || (turn.abs() > SENSE_TOLERANCE
                && (turn.abs() - std::f64::consts::TAU).abs() > SENSE_TOLERANCE)
        {
            return Err(not_satisfied(
                "the placed frames are turned about z".to_owned(),
            ));
        }
    }
    Ok(())
}

/// The placed frame of a side: origin in millimetres and the three axes.
fn placed_frame(side: (&ConstraintSide<'_>, Option<Transform>)) -> Result<PlacedFrame, Failure> {
    let (side, transform) = side;
    let Some(transform) = transform else {
        return Err(not_placed());
    };
    let GeometryCopy::Frame {
        origin,
        x_axis,
        y_axis,
        z_axis,
    } = &side.geometry
    else {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "the side is not a frame",
        )
        .into());
    };
    Ok(PlacedFrame {
        origin: placed_point(&transform, *origin),
        x_axis: placed_direction(&transform, *x_axis),
        y_axis: placed_direction(&transform, *y_axis),
        z_axis: placed_direction(&transform, *z_axis),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assembly::constraints::{
        AssemblyParameter, ParameterHolder, SUPPRESSED_FLAG, TURNED_FIRST_FLAG, TURNED_SECOND_FLAG,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy, View};
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};

    #[test]
    fn an_explicit_angle_is_measured_across_its_reference_axis() {
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let quarter = std::f64::consts::FRAC_PI_2;
        let held = signed_angle([half, 0.0, half], [0.0, half, half], [0.0, 0.0, 1.0])
            .expect("both directions leave the axis");
        assert!((held - quarter).abs() < 1e-12, "{held}");
        assert!(signed_angle([0.0, 0.0, 1.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]).is_none());
        assert!(signed_angle([0.0, 0.0, 1.0], [0.0, 0.0, -1.0], [0.0, 0.0, 1.0]).is_none());
    }

    /// The root assembly with two placed occurrences of one embedded part.
    fn assembly_ir() -> CadIr {
        let mut ir = crate::test_support::root_part_ir();
        crate::test_support::hold_native_record(&mut ir, "inventor:assembly:constraint#t-13");
        ir.model.product_definitions[0].kind = Some(ProductDefinitionKind::Assembly);
        let prototype =
            ProductDefinitionId::mint("inventor:product:definition#part").expect("prototype");
        ir.model
            .product_definitions
            .push(ProductDefinition::new(prototype.clone(), Storage::Embedded));
        for id in [1u32, 2] {
            let occurrence = OccurrenceId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "assembly", "instance"),
                id,
            );
            ir.model.product_definitions[0]
                .occurrences
                .push(occurrence.clone());
            ir.model.occurrences.push(Occurrence::new(
                occurrence,
                prototype.clone(),
                Some(Transform::identity()),
            ));
        }
        ir
    }

    /// A side whose plane copy lies at the origin with the z normal, on the
    /// occurrence `path`.
    fn plane_side(path: u32) -> ConstraintSide<'static> {
        ConstraintSide {
            segment_token: "t".to_owned(),
            type_id: crate::assembly::constraints::CONSTRAINT_SIDE_TYPE,
            header_value: 0,
            header_id: 7,
            occurrence_reference: 0,
            occurrence_ordinal: None,
            copy_reference: 0,
            copy_ordinal: 5,
            copy_type_id: crate::assembly::constraints::COPY_PLANE_TYPE,
            copy_payload: View::over_retained(&[]),
            path: vec![path],
            levels: None,
            geometry: GeometryCopy::Plane {
                origin: [0.0, 0.0, 0.0],
                u: [1.0, 0.0, 0.0],
                v: [0.0, 1.0, 0.0],
            },
            suffix: View::over_retained(&[]),
        }
    }

    /// A node of `kind` on two plane sides with a value parameter of `value`.
    fn node(kind: u8, flags: u32, value: f64) -> ConstraintNode<'static> {
        ConstraintNode {
            segment_token: "t".to_owned(),
            record_ordinal: 13,
            type_id: crate::assembly::constraints::CONSTRAINT_NODE_TYPE,
            header_value: 0,
            header_id: 9,
            label_reference: 0,
            flags,
            owner_reference: 0,
            index: 0,
            invariant: 0xFFFF_FFFF,
            group_reference: 0,
            kind,
            sides: vec![plane_side(1), plane_side(2)],
            holders: vec![ParameterHolder {
                role: ROLE_LENGTH,
                parameter: AssemblyParameter {
                    name: "V".to_owned(),
                    nominal: value,
                    value,
                    unit_reference: 0,
                    formula_reference: 0,
                },
            }],
            status: 0,
            number: 1,
            bits: 0,
            suffix: View::over_retained(&[]),
        }
    }

    /// A side whose line copy lies on the z axis, on the occurrence `path`.
    fn line_side(path: u32) -> ConstraintSide<'static> {
        ConstraintSide {
            segment_token: "t".to_owned(),
            type_id: crate::assembly::constraints::CONSTRAINT_SIDE_TYPE,
            header_value: 0,
            header_id: 7,
            occurrence_reference: 0,
            occurrence_ordinal: None,
            copy_reference: 0,
            copy_ordinal: 5,
            copy_type_id: crate::assembly::constraints::COPY_LINE_TYPE,
            copy_payload: View::over_retained(&[]),
            path: vec![path],
            levels: None,
            geometry: GeometryCopy::Line {
                point: [0.0, 0.0, 0.0],
                direction: [0.0, 0.0, 1.0],
            },
            suffix: View::over_retained(&[]),
        }
    }

    /// A side whose direction copy stores `direction`, on the occurrence
    /// `path`.
    fn direction_side(path: u32, direction: [f64; 3]) -> ConstraintSide<'static> {
        ConstraintSide {
            segment_token: "t".to_owned(),
            type_id: crate::assembly::constraints::CONSTRAINT_SIDE_TYPE,
            header_value: 0,
            header_id: 7,
            occurrence_reference: 0,
            occurrence_ordinal: None,
            copy_reference: 0,
            copy_ordinal: 5,
            copy_type_id: crate::assembly::constraints::COPY_DIRECTION_TYPE,
            copy_payload: View::over_retained(&[]),
            path: vec![path],
            levels: None,
            geometry: GeometryCopy::Direction { direction },
            suffix: View::over_retained(&[]),
        }
    }

    /// A side whose plane copy stores the axes `u` and `v`, on the occurrence
    /// `path`.
    fn plane_side_axes(path: u32, u: [f64; 3], v: [f64; 3]) -> ConstraintSide<'static> {
        let mut side = plane_side(path);
        side.geometry = GeometryCopy::Plane {
            origin: [0.0, 0.0, 0.0],
            u,
            v,
        };
        side
    }

    /// An angle node on two direction sides with an angle parameter.
    fn angle_node(
        flags: u32,
        value: f64,
        first: [f64; 3],
        second: [f64; 3],
    ) -> ConstraintNode<'static> {
        let mut node = node(KIND_ANGLE, flags, value);
        node.sides = vec![direction_side(1, first), direction_side(2, second)];
        node.holders = vec![ParameterHolder {
            role: ROLE_ANGLE,
            parameter: AssemblyParameter {
                name: "A".to_owned(),
                nominal: value,
                value,
                unit_reference: 0,
                formula_reference: 0,
            },
        }];
        node
    }

    /// A node of `kind` on two line sides with a value parameter of `value`.
    fn line_node(kind: u8, flags: u32, value: f64) -> ConstraintNode<'static> {
        let mut node = node(kind, flags, value);
        node.sides = vec![line_side(1), line_side(2)];
        node
    }

    fn design_errors(ir: &CadIr) -> Vec<String> {
        cadmpeg_ir::validate::validate_neutral(ir)
            .expect("validation")
            .findings
            .into_iter()
            .filter(|finding| {
                finding.check == cadmpeg_ir::report::check::Check::Design
                    && finding.severity == cadmpeg_ir::report::Severity::Error
            })
            .map(|finding| finding.message)
            .collect()
    }

    #[test]
    fn a_turned_mate_projects_a_coincident_joint_with_opposed_planes() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut ir = assembly_ir();
        let nodes = [node(KIND_MATE, TURNED_SECOND_FLAG, 0.0)];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features.len(), 1);
        let feature = &ir.design.features[0];
        assert_eq!(feature.suppressed, None);
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            panic!("joint operation expected")
        };
        assert!(matches!(
            joint.kind,
            JointKind::Coincident {
                offset: Some(Dimension::Literal(_))
            }
        ));
        assert_eq!(joint.alignment, Some(Alignment::Opposed));
        // The turned side states its negated normal as its resolved value.
        let JointConnector::Plane(second) = &joint.connectors[1] else {
            panic!("plane connector expected")
        };
        let resolved = second.resolved.as_ref().expect("resolved plane");
        assert_eq!(
            resolved.normal,
            UnitVector3::new(Vector3::new(0.0, 0.0, -1.0)).expect("unit")
        );
        assert_eq!(ir.design.containers.len(), 1);
        assert_eq!(ir.design.scopes.len(), 1);
        assert_eq!(ir.design.scopes[0].roots.len(), 1);
        assert!(design_errors(&ir).is_empty());
    }

    #[test]
    fn an_unknown_kind_and_an_unheld_rule_keep_the_native_records() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        // A tangent has no neutral joint mapping in this projection.
        let mut ir = assembly_ir();
        let nodes = [node(4, 0, 0.0)];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-kind-native"));
        // A mate whose placed planes have the same sense holds no rule.
        let mut ir = assembly_ir();
        let nodes = [node(KIND_MATE, 0, 0.0)];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-not-satisfied"));
    }

    #[test]
    fn a_line_mate_with_a_zero_offset_projects_concentric_axes() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut ir = assembly_ir();
        let nodes = [line_node(KIND_MATE, 0, 0.0)];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features.len(), 1);
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        assert_eq!(joint.kind, JointKind::Concentric);
        assert_eq!(joint.alignment, None);
        for connector in &joint.connectors {
            let JointConnector::Axis(construction) = connector else {
                panic!("axis connector expected")
            };
            assert!(construction.resolved.is_some());
        }
        assert!(design_errors(&ir).is_empty());
        // A nonzero offset states a relation with no neutral mapping.
        let mut ir = assembly_ir();
        let nodes = [line_node(KIND_MATE, 0, 0.5)];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-operands-native"));
        // Only side 2 turned stays native.
        let mut ir = assembly_ir();
        let nodes = [line_node(KIND_MATE, TURNED_SECOND_FLAG, 0.0)];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-operands-native"));
    }

    #[test]
    fn a_turned_line_mate_projects_opposed_concentric_axes() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        // Side 1 turned on two agreeing directions: the placed directions oppose.
        let mut ir = assembly_ir();
        let nodes = [line_node(KIND_MATE, TURNED_FIRST_FLAG, 0.0)];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        assert_eq!(joint.kind, JointKind::Concentric);
        assert_eq!(joint.alignment, Some(Alignment::Opposed));
        let JointConnector::Axis(first) = &joint.connectors[0] else {
            panic!("axis connector expected")
        };
        assert_eq!(
            first.resolved.as_ref().expect("resolved").direction,
            UnitVector3::new(Vector3::new(0.0, 0.0, -1.0)).expect("unit")
        );
        let JointConnector::Axis(second) = &joint.connectors[1] else {
            panic!("axis connector expected")
        };
        assert_eq!(
            second.resolved.as_ref().expect("resolved").direction,
            UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("unit")
        );
        assert!(design_errors(&ir).is_empty());
        // Both turn bits on opposing raw directions also oppose once turned.
        let mut ir = assembly_ir();
        let mut opposed = line_node(KIND_MATE, TURNED_FIRST_FLAG | TURNED_SECOND_FLAG, 0.0);
        opposed.sides[1].geometry = GeometryCopy::Line {
            point: [0.0, 0.0, 1.0],
            direction: [0.0, 0.0, -1.0],
        };
        let nodes = [opposed];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        assert_eq!(joint.alignment, Some(Alignment::Opposed));
        // A nonzero status stays native even when the placed lines would hold.
        let mut ir = assembly_ir();
        let mut unsolved = line_node(KIND_MATE, TURNED_FIRST_FLAG, 0.0);
        unsolved.status = 3;
        let nodes = [unsolved];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-operands-native"));
        // A longer path composes its level matrix. An identity level leaves
        // the agreeing lines opposed after the side-1 turn.
        let mut ir = assembly_ir();
        let mut deep = line_node(KIND_MATE, TURNED_FIRST_FLAG, 0.0);
        deep.sides[1].path = vec![2, 9];
        deep.sides[1].levels = Some(vec![x_shift_cm(0.0)]);
        let nodes = [deep];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        assert_eq!(joint.kind, JointKind::Concentric);
        assert_eq!(joint.alignment, Some(Alignment::Opposed));
        assert!(design_errors(&ir).is_empty(), "{:?}", design_errors(&ir));
        // A level shift that separates the axes holds no rule.
        let mut ir = assembly_ir();
        let mut apart = line_node(KIND_MATE, TURNED_FIRST_FLAG, 0.0);
        apart.sides[1].path = vec![2, 9];
        apart.sides[1].levels = Some(vec![x_shift_cm(1.0)]);
        let nodes = [apart];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-not-satisfied"));
        // An empty path is the assembly's own geometry and uses the same rule.
        let mut ir = assembly_ir();
        let mut rooted = line_node(KIND_MATE, TURNED_FIRST_FLAG, 0.0);
        rooted.sides[0].path.clear();
        let nodes = [rooted];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features.len(), 1);
    }

    #[test]
    fn a_line_and_plane_mate_projects_a_coincident_joint() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let line = ConstraintSide {
            geometry: GeometryCopy::Line {
                point: [0.0, 0.0, 0.2],
                direction: [1.0, 0.0, 0.0],
            },
            ..line_side(2)
        };
        let mut ir = assembly_ir();
        let mut node = line_node(KIND_MATE, 0, 0.2);
        node.sides = vec![plane_side(1), line.clone()];
        let nodes = [node];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointKind::Coincident {
            offset: Some(Dimension::Literal(length)),
        } = joint.kind
        else {
            panic!("coincident joint expected")
        };
        assert!((length.get() - 2.0).abs() < 1e-6);
        assert_eq!(joint.alignment, None);
        assert!(matches!(joint.connectors[0], JointConnector::Plane(_)));
        assert!(matches!(joint.connectors[1], JointConnector::Axis(_)));
        assert!(design_errors(&ir).is_empty());
        // The plane is the first connector when the line side is stored first.
        let mut ir = assembly_ir();
        let mut node = line_node(KIND_MATE, 0, 0.2);
        node.sides = vec![line.clone(), plane_side(1)];
        let nodes = [node];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        assert!(matches!(joint.connectors[0], JointConnector::Plane(_)));
        assert!(matches!(joint.connectors[1], JointConnector::Axis(_)));
        // An empty path is the assembly's own geometry and projects the same way.
        let mut ir = assembly_ir();
        let mut node = line_node(KIND_MATE, 0, 0.2);
        let mut plane = plane_side(1);
        plane.path.clear();
        node.sides = vec![plane, line];
        let nodes = [node];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        // A line normal to the plane holds no rule.
        let mut ir = assembly_ir();
        let mut node = line_node(KIND_MATE, 0, 0.0);
        node.sides = vec![
            plane_side(1),
            ConstraintSide {
                geometry: GeometryCopy::Line {
                    point: [0.0, 0.0, 0.0],
                    direction: [0.0, 0.0, 1.0],
                },
                ..line_side(2)
            },
        ];
        let nodes = [node];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-not-satisfied"));
        // A path longer than one step stays native even when the placed
        // geometry would hold.
        let mut ir = assembly_ir();
        let mut node = line_node(KIND_MATE, 0, 0.0);
        let mut deep = line_side(1);
        deep.geometry = GeometryCopy::Line {
            point: [0.0, 0.0, 0.0],
            direction: [1.0, 0.0, 0.0],
        };
        deep.path = vec![1, 9];
        deep.levels = Some(vec![CompactMatrix::try_from_rows(
            0x8421,
            0x7bde,
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        )
        .expect("identity level")]);
        node.sides = vec![plane_side(2), deep];
        let nodes = [node];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-path-native"));
        // A suppressed mate projects with no resolved values, and its rule
        // need not hold.
        let mut ir = assembly_ir();
        let mut node = line_node(KIND_MATE, SUPPRESSED_FLAG, 0.0);
        node.sides = vec![
            plane_side(1),
            ConstraintSide {
                geometry: GeometryCopy::Line {
                    point: [0.0, 0.0, 0.0],
                    direction: [0.0, 0.0, 1.0],
                },
                ..line_side(2)
            },
        ];
        let nodes = [node];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointConnector::Plane(plane) = &joint.connectors[0] else {
            panic!("plane connector expected")
        };
        assert!(plane.resolved.is_none());
    }

    #[test]
    fn a_projected_reference_keeps_a_native_record() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut ir = assembly_ir();
        let nodes = [node(11, 0, 0.0)];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-projection-native"));
    }

    #[test]
    fn a_directed_angle_requires_the_stored_angle() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        // A directed angle of 0 with anti-parallel placed directions holds no
        // rule: the supplement is accepted only for an undirected angle.
        let mut ir = assembly_ir();
        let nodes = [angle_node(0, 0.0, [0.0, 0.0, 1.0], [0.0, 0.0, -1.0])];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert_eq!(losses.len(), 1);
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-not-satisfied"));
        // The same placement satisfies an undirected angle of 0.
        let mut ir = assembly_ir();
        let nodes = [angle_node(
            OPPOSED_OR_UNDIRECTED_FLAG,
            0.0,
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        )];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features.len(), 1);
        // A directed angle holds when the placed directions make it.
        let mut ir = assembly_ir();
        let nodes = [angle_node(
            0,
            std::f64::consts::FRAC_PI_2,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        )];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features.len(), 1);
    }

    /// Three direction sides. The stored value is the signed angle from the
    /// first direction to the second about the third.
    fn explicit_node(
        value: f64,
        from: [f64; 3],
        to: [f64; 3],
        about: [f64; 3],
    ) -> ConstraintNode<'static> {
        let mut node = angle_node(EXPLICIT_REFERENCE_FLAG, value, from, to);
        node.sides.push(direction_side(1, about));
        node
    }

    #[test]
    fn an_explicit_angle_projects_the_unsigned_angle_about_the_third_side() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        // From +x to +y about +z is a positive quarter turn.
        let mut ir = assembly_ir();
        let nodes = [explicit_node(
            std::f64::consts::FRAC_PI_2,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        )];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointKind::Angle {
            angle: Some(Dimension::Literal(angle)),
            limits: None,
        } = joint.kind
        else {
            panic!("angle joint expected")
        };
        assert!((angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        assert_eq!(joint.alignment, None);
        let JointConnector::Direction(first) = &joint.connectors[0] else {
            panic!("direction connector expected")
        };
        assert_eq!(
            first.resolved,
            Some(UnitVector3::new(Vector3::new(1.0, 0.0, 0.0)).expect("unit"))
        );
        let JointConnector::Direction(second) = &joint.connectors[1] else {
            panic!("direction connector expected")
        };
        assert_eq!(
            second.resolved,
            Some(UnitVector3::new(Vector3::new(0.0, 1.0, 0.0)).expect("unit"))
        );
        assert!(design_errors(&ir).is_empty());
        // The opposite sign does not hold on the same placement.
        let mut ir = assembly_ir();
        let nodes = [explicit_node(
            -std::f64::consts::FRAC_PI_2,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        )];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-not-satisfied"));
        // A negative stored angle projects as its absolute value when it holds.
        let mut ir = assembly_ir();
        let nodes = [explicit_node(
            -std::f64::consts::FRAC_PI_2,
            [0.0, 1.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
        )];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointKind::Angle {
            angle: Some(Dimension::Literal(angle)),
            limits: None,
        } = joint.kind
        else {
            panic!("angle joint expected")
        };
        assert!((angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
        // An empty path stays native and does not charge an unsatisfied rule.
        let mut ir = assembly_ir();
        let mut empty = explicit_node(
            std::f64::consts::FRAC_PI_2,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        );
        empty.sides[2].path.clear();
        let nodes = [empty];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-operands-native"));
        // A path longer than one step stays native.
        let mut ir = assembly_ir();
        let mut deep = explicit_node(
            std::f64::consts::FRAC_PI_2,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        );
        deep.sides[2].path = vec![1, 9];
        deep.sides[2].levels = Some(vec![CompactMatrix::try_from_rows(
            0x8421,
            0x7bde,
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        )
        .expect("identity level")]);
        let nodes = [deep];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-path-native"));
    }

    #[test]
    fn a_direction_side_states_its_turned_direction() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        // A directed half turn on two +z directions with side 2 turned.
        let mut ir = assembly_ir();
        let nodes = [angle_node(
            TURNED_SECOND_FLAG,
            std::f64::consts::PI,
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 2.0],
        )];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features.len(), 1);
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        // The turned side states its negated, normalized direction, the way a
        // plane connector states its turned normal.
        let JointConnector::Direction(second) = &joint.connectors[1] else {
            panic!("direction connector expected")
        };
        assert_eq!(
            second.resolved,
            Some(UnitVector3::new(Vector3::new(0.0, 0.0, -1.0)).expect("unit"))
        );
        let JointConnector::Direction(first) = &joint.connectors[0] else {
            panic!("direction connector expected")
        };
        assert_eq!(
            first.resolved,
            Some(UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("unit"))
        );
        assert!(design_errors(&ir).is_empty());
        // A suppressed angle states no resolved direction.
        let mut ir = assembly_ir();
        let nodes = [angle_node(
            SUPPRESSED_FLAG,
            std::f64::consts::PI,
            [0.0, 0.0, 1.0],
            [0.0, 0.0, -1.0],
        )];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert_eq!(ir.design.features.len(), 1);
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        for connector in &joint.connectors {
            let JointConnector::Direction(construction) = connector else {
                panic!("direction connector expected")
            };
            assert!(construction.resolved.is_none());
        }
    }

    #[test]
    fn a_non_unit_copy_axis_projects_normalized() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        // A mate on two plane copies whose axes are not unit: the cross
        // product has length 6, and the reader normalizes it.
        let mut ir = assembly_ir();
        let first = plane_side_axes(1, [2.0, 0.0, 0.0], [0.0, 3.0, 0.0]);
        let second = plane_side_axes(2, [2.0, 0.0, 0.0], [0.0, 3.0, 0.0]);
        let mut node = node(KIND_MATE, TURNED_SECOND_FLAG, 0.0);
        node.sides = vec![first, second];
        let nodes = [node];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features.len(), 1);
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointConnector::Plane(construction) = &joint.connectors[0] else {
            panic!("plane connector expected")
        };
        let resolved = construction.resolved.as_ref().expect("resolved plane");
        assert_eq!(
            resolved.normal,
            UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("unit")
        );
        assert_eq!(
            resolved.x_axis,
            UnitVector3::new(Vector3::new(1.0, 0.0, 0.0)).expect("unit")
        );
        // A line mate on non-unit directions projects concentric axes.
        let mut ir = assembly_ir();
        let mut node = line_node(KIND_MATE, 0, 0.0);
        node.sides = vec![
            ConstraintSide {
                geometry: GeometryCopy::Line {
                    point: [0.0, 0.0, 0.0],
                    direction: [0.0, 0.0, 4.0],
                },
                ..line_side(1)
            },
            ConstraintSide {
                geometry: GeometryCopy::Line {
                    point: [0.0, 0.0, 0.0],
                    direction: [0.0, 0.0, 4.0],
                },
                ..line_side(2)
            },
        ];
        let nodes = [node];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features.len(), 1);
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        for connector in &joint.connectors {
            let JointConnector::Axis(construction) = connector else {
                panic!("axis connector expected")
            };
            assert_eq!(
                construction
                    .resolved
                    .as_ref()
                    .expect("resolved axis")
                    .direction,
                UnitVector3::new(Vector3::new(0.0, 0.0, 1.0)).expect("unit")
            );
        }
    }

    #[test]
    fn a_zero_or_non_finite_placed_vector_is_not_satisfied() {
        let zero_direction = direction_side(1, [0.0, 0.0, 0.0]);
        let unit_direction = direction_side(2, [0.0, 0.0, 1.0]);
        let identity = Some(Transform::identity());
        // A zero placed direction states no angle; every tolerance comparison
        // against a NaN sense would otherwise pass.
        assert!(verify_directions(
            (&zero_direction, identity, false),
            (&unit_direction, identity, false),
            0.0,
            false,
        )
        .is_err());
        assert!(verify_directions(
            (&zero_direction, identity, false),
            (&unit_direction, identity, false),
            0.0,
            true,
        )
        .is_err());
        // A zero placed plane normal states no sense and no offset.
        let flat = plane_side_axes(1, [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        let plane = plane_side(2);
        assert!(verify_planes(
            (&flat, identity, false),
            (&plane, identity, false),
            0.0,
            false
        )
        .is_err());
        // A zero placed line direction states no parallel sense.
        let zero_line = ConstraintSide {
            geometry: GeometryCopy::Line {
                point: [0.0, 0.0, 0.0],
                direction: [0.0, 0.0, 0.0],
            },
            ..line_side(1)
        };
        assert!(verify_lines(
            (&zero_line, identity, false),
            (&line_side(2), identity, false)
        )
        .is_err());
        // A zero placed circle normal states no sense.
        let zero_circle = ConstraintSide {
            geometry: GeometryCopy::Circle {
                centre: [0.0, 0.0, 0.0],
                normal: [0.0, 0.0, 0.0],
                major: [1.0, 0.0, 0.0],
                radius: 1.0,
            },
            ..direction_side(1, [0.0, 0.0, 1.0])
        };
        let circle = ConstraintSide {
            geometry: GeometryCopy::Circle {
                centre: [0.0, 0.0, 0.0],
                normal: [0.0, 0.0, 1.0],
                major: [1.0, 0.0, 0.0],
                radius: 1.0,
            },
            ..direction_side(2, [0.0, 0.0, 1.0])
        };
        assert!(verify_circles(
            (&zero_circle, identity, false),
            (&circle, identity, false),
            0.0,
            false
        )
        .is_err());
    }

    #[test]
    fn a_suppressed_mate_projects_its_picks_without_resolved_values() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut ir = assembly_ir();
        // The suppressed mate's planes have the same sense: its rule need not
        // hold on the current placement.
        let nodes = [node(KIND_MATE, SUPPRESSED_FLAG, 0.0)];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features.len(), 1);
        let feature = &ir.design.features[0];
        assert_eq!(feature.suppressed, Some(Dimension::Literal(true)));
        let FeatureOperation::Joint(joint) = &feature.definition.operation else {
            panic!("joint operation expected")
        };
        for connector in &joint.connectors {
            let JointConnector::Plane(construction) = connector else {
                panic!("plane connector expected")
            };
            assert!(construction.resolved.is_none());
            assert_eq!(construction.inputs.len(), 1);
        }
        assert!(design_errors(&ir).is_empty());
    }

    /// Projects `nodes` into a fresh assembly.
    fn project_nodes(nodes: &[ConstraintNode<'static>]) -> (CadIr, Vec<LossNote>) {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
        let mut ir = assembly_ir();
        let mut losses = Vec::new();
        project(&ctx, &mut ir, nodes, &mut losses).expect("projection");
        (ir, losses)
    }

    /// A compact matrix that rotates a quarter turn about z, taking +x to +y.
    fn z_quarter_turn() -> CompactMatrix {
        CompactMatrix::try_from_rows(
            0,
            0,
            [
                [0.0, -1.0, 0.0, 0.0],
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        )
        .expect("quarter turn")
    }

    /// A compact matrix that translates by `centimetres` along x.
    fn x_shift_cm(centimetres: f64) -> CompactMatrix {
        CompactMatrix::try_from_rows(
            0x8421,
            0x7bd6,
            [
                [1.0, 0.0, 0.0, centimetres],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        )
        .expect("level matrix")
    }

    /// The first pick of a connector.
    fn first_pick(inputs: &[ConstructionInput]) -> &Picked {
        let Some(InputReference::Picks(selection)) = inputs[0].reference.as_ref() else {
            panic!("pick expected");
        };
        let Picks::Named(members) = &selection.picks else {
            panic!("named picks expected");
        };
        &members.as_slice()[0]
    }

    /// A right-handed frame at `origin`, in centimetres.
    fn frame_geometry(origin: [f64; 3]) -> GeometryCopy {
        GeometryCopy::Frame {
            origin,
            x_axis: [1.0, 0.0, 0.0],
            y_axis: [0.0, 1.0, 0.0],
            z_axis: [0.0, 0.0, 1.0],
        }
    }

    /// A frame side on `path`.
    fn frame_side(path: Vec<u32>, origin: [f64; 3]) -> ConstraintSide<'static> {
        let mut side = plane_side(path.first().copied().unwrap_or(1));
        side.path = path;
        side.geometry = frame_geometry(origin);
        side
    }

    /// A frame joint of `kind` with separation `gap` centimetres.
    fn frame_node(
        kind: u8,
        gap: f64,
        sides: Vec<ConstraintSide<'static>>,
    ) -> ConstraintNode<'static> {
        let mut node = node(kind, 0, gap);
        node.sides = sides;
        node.bits = 0;
        node
    }

    #[test]
    fn a_nested_path_composes_its_level_matrix() {
        // The leaf plane sits 1 cm before the level shift, so the placed
        // origins coincide and the turned mate holds with offset 0.
        let mut deep = plane_side(1);
        deep.path = vec![1, 9];
        deep.levels = Some(vec![x_shift_cm(1.0)]);
        deep.geometry = GeometryCopy::Plane {
            origin: [-1.0, 0.0, 0.0],
            u: [1.0, 0.0, 0.0],
            v: [0.0, 1.0, 0.0],
        };
        let held = {
            let mut node = node(KIND_MATE, TURNED_SECOND_FLAG, 0.0);
            node.sides = vec![deep, plane_side(2)];
            node
        };
        let (ir, losses) = project_nodes(&[held]);
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features.len(), 1);
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointConnector::Plane(plane) = &joint.connectors[0] else {
            panic!("plane connector expected")
        };
        let PickContext::Occurrence(path) = first_pick(&plane.inputs).context.as_ref().unwrap()
        else {
            panic!("occurrence path expected")
        };
        assert!(matches!(path.0[1].occurrence, StepRef::Native(_)));
        assert!(design_errors(&ir).is_empty(), "{:?}", design_errors(&ir));
        // A one-step path ignores a level matrix. Applying this shift would
        // separate the planes and fail the mate.
        let mut shifted = plane_side(1);
        shifted.levels = Some(vec![x_shift_cm(5.0)]);
        let mut ignored = node(KIND_MATE, TURNED_SECOND_FLAG, 0.0);
        ignored.sides = vec![shifted, plane_side(2)];
        let (ir, losses) = project_nodes(&[ignored]);
        assert!(losses.is_empty(), "{losses:?}");
        assert_eq!(ir.design.features.len(), 1);
        // A longer path with no level matrices stays native, even when the
        // occurrence transforms alone would satisfy the mate.
        let mut bare = plane_side(1);
        bare.path = vec![1, 9];
        bare.levels = None;
        let mut missing = node(KIND_MATE, TURNED_SECOND_FLAG, 0.0);
        missing.sides = vec![bare, plane_side(2)];
        let (ir, losses) = project_nodes(&[missing]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-path-native"));
    }

    #[test]
    fn an_empty_path_projects_a_definition_pick() {
        let mut first = plane_side(1);
        first.path.clear();
        let mut second = plane_side(2);
        second.path.clear();
        let mut node = node(KIND_MATE, TURNED_SECOND_FLAG, 0.0);
        node.sides = vec![first, second];
        let (ir, losses) = project_nodes(&[node]);
        assert!(losses.is_empty(), "{losses:?}");
        let root = ir.model.product_definitions[0].id.clone();
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointConnector::Plane(plane) = &joint.connectors[0] else {
            panic!("plane connector expected")
        };
        assert!(matches!(
            first_pick(&plane.inputs).context.as_ref(),
            Some(PickContext::Definition(DefinitionRef {
                definition,
                configuration: None,
            })) if definition == &root
        ));
        assert!(design_errors(&ir).is_empty(), "{:?}", design_errors(&ir));
    }

    #[test]
    fn a_longer_angle_path_uses_the_composed_placement() {
        // A quarter turn about z takes +x to +y, so a stored angle of 0 holds
        // only when the level matrix is applied.
        let mut held = angle_node(0, 0.0, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        held.sides[0].path = vec![1, 9];
        held.sides[0].levels = Some(vec![z_quarter_turn()]);
        let (ir, losses) = project_nodes(&[held]);
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointKind::Angle {
            angle: Some(Dimension::Literal(angle)),
            limits: None,
        } = joint.kind
        else {
            panic!("angle joint expected")
        };
        assert!(angle.get().abs() < 1e-12);
        let JointConnector::Direction(first) = &joint.connectors[0] else {
            panic!("direction connector expected")
        };
        let PickContext::Occurrence(path) = first_pick(&first.inputs).context.as_ref().unwrap()
        else {
            panic!("occurrence path expected")
        };
        assert!(matches!(path.0[1].occurrence, StepRef::Native(_)));
        assert!(design_errors(&ir).is_empty(), "{:?}", design_errors(&ir));
        // The same turn against a second +x does not make a stored angle of 0.
        let mut missed = angle_node(0, 0.0, [1.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
        missed.sides[0].path = vec![1, 9];
        missed.sides[0].levels = Some(vec![z_quarter_turn()]);
        let (ir, losses) = project_nodes(&[missed]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-not-satisfied"));
        // An angle outside one half turn stays native on a longer path.
        let mut wide = angle_node(
            0,
            3.0 * std::f64::consts::FRAC_PI_2,
            [0.0, 0.0, 1.0],
            [0.0, 0.0, 1.0],
        );
        wide.sides[0].path = vec![1, 9];
        wide.sides[0].levels = Some(vec![x_shift_cm(0.0)]);
        let (ir, losses) = project_nodes(&[wide]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-path-native"));
    }

    #[test]
    fn a_rigid_joint_projects_when_the_frames_hold() {
        let node = frame_node(
            KIND_RIGID,
            0.0,
            vec![
                frame_side(Vec::new(), [0.0, 0.0, 0.0]),
                frame_side(Vec::new(), [0.0, 0.0, 0.0]),
            ],
        );
        let (ir, losses) = project_nodes(&[node]);
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointKind::Motion {
            motion: JointMotion::Rigid,
            offset,
            ..
        } = &joint.kind
        else {
            panic!("rigid motion expected")
        };
        assert_eq!(joint.alignment, Some(Alignment::Aligned));
        assert_eq!(offset.x, Some(Dimension::Literal(Length::ZERO)));
        assert_eq!(offset.y, Some(Dimension::Literal(Length::ZERO)));
        assert_eq!(offset.z, Some(Dimension::Literal(Length::ZERO)));
        assert_eq!(offset.angle, Some(Dimension::Literal(Angle::default())));
        assert!(design_errors(&ir).is_empty(), "{:?}", design_errors(&ir));
        // A 1 cm level shift cancels a leaf origin of −1 cm.
        let mut deep = frame_side(vec![1, 9], [0.0, 0.0, -1.0]);
        deep.levels = Some(vec![CompactMatrix::try_from_rows(
            0x8421,
            0x7bde_u16 & !(1_u16 << 11),
            [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 1.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
        )
        .expect("z shift")]);
        let nested = frame_node(
            KIND_RIGID,
            0.0,
            vec![deep, frame_side(vec![2], [0.0, 0.0, 0.0])],
        );
        let (ir, losses) = project_nodes(&[nested]);
        assert!(losses.is_empty(), "{losses:?}");
        assert!(design_errors(&ir).is_empty(), "{:?}", design_errors(&ir));
        // Origins 1 cm apart across x do not hold a zero separation.
        let apart = frame_node(
            KIND_RIGID,
            0.0,
            vec![
                frame_side(vec![1], [1.0, 0.0, 0.0]),
                frame_side(vec![2], [0.0, 0.0, 0.0]),
            ],
        );
        let (ir, losses) = project_nodes(&[apart]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-not-satisfied"));
        // A quarter turn about z does not hold a rigid joint.
        let mut turned = frame_side(vec![2], [0.0, 0.0, 0.0]);
        turned.geometry = GeometryCopy::Frame {
            origin: [0.0, 0.0, 0.0],
            x_axis: [0.0, 1.0, 0.0],
            y_axis: [-1.0, 0.0, 0.0],
            z_axis: [0.0, 0.0, 1.0],
        };
        let spun = frame_node(
            KIND_RIGID,
            0.0,
            vec![frame_side(vec![1], [0.0, 0.0, 0.0]), turned],
        );
        let (ir, losses) = project_nodes(&[spun]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-not-satisfied"));
    }

    #[test]
    fn a_rotational_joint_states_the_signed_separation() {
        // The first origin is 1 cm along the shared +z. Aligned frames state
        // the second origin in the first frame, so the offset z is −10 mm.
        let node = frame_node(
            KIND_ROTATIONAL,
            1.0,
            vec![
                frame_side(vec![1], [0.0, 0.0, 1.0]),
                frame_side(vec![2], [0.0, 0.0, 0.0]),
            ],
        );
        let (ir, losses) = project_nodes(&[node]);
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointKind::Motion {
            motion: JointMotion::Revolute { axis: FrameAxis::Z },
            offset,
            ..
        } = &joint.kind
        else {
            panic!("revolute motion expected")
        };
        assert_eq!(
            offset.z,
            Some(Dimension::Literal(Length::new(-10.0).expect("length")))
        );
        assert_eq!(offset.angle, None);
        assert!(design_errors(&ir).is_empty(), "{:?}", design_errors(&ir));
    }

    #[test]
    fn a_cylindrical_joint_leaves_the_separation_free() {
        let mut node = frame_node(
            KIND_CYLINDRICAL,
            0.0,
            vec![
                frame_side(vec![1], [0.0, 0.0, 0.0]),
                frame_side(vec![2], [0.0, 0.0, 4.0]),
            ],
        );
        node.holders.clear();
        let (ir, losses) = project_nodes(&[node]);
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointKind::Motion {
            motion: JointMotion::Cylindrical { axis: FrameAxis::Z },
            offset,
            ..
        } = &joint.kind
        else {
            panic!("cylindrical motion expected")
        };
        assert_eq!(offset.z, None);
        assert_eq!(offset.angle, None);
        assert!(design_errors(&ir).is_empty(), "{:?}", design_errors(&ir));
        // A stored length is not the cylindrical separation.
        let stated = frame_node(
            KIND_CYLINDRICAL,
            5.0,
            vec![
                frame_side(vec![1], [0.0, 0.0, 0.0]),
                frame_side(vec![2], [0.0, 0.0, 4.0]),
            ],
        );
        let (ir, losses) = project_nodes(&[stated]);
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected")
        };
        let JointKind::Motion { offset, .. } = &joint.kind else {
            panic!("motion expected")
        };
        assert_eq!(offset.z, None);
        assert_eq!(offset.angle, None);
    }

    #[test]
    fn a_nested_line_mate_with_an_offset_stays_on_the_path_loss() {
        let mut deep = line_side(1);
        deep.path = vec![1, 9];
        deep.levels = Some(vec![x_shift_cm(0.0)]);
        let mut nested = line_node(KIND_MATE, 0, 0.5);
        nested.sides = vec![deep, line_side(2)];
        let (ir, losses) = project_nodes(&[nested]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-path-native"));
        let (ir, losses) = project_nodes(&[line_node(KIND_MATE, 0, 0.5)]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-operands-native"));
    }

    #[test]
    fn a_rigid_joint_without_a_length_or_a_frame_stays_kind_native() {
        let mut bare = frame_node(
            KIND_RIGID,
            0.0,
            vec![
                frame_side(vec![1], [0.0, 0.0, 0.0]),
                frame_side(vec![2], [0.0, 0.0, 0.0]),
            ],
        );
        bare.holders.clear();
        let (ir, losses) = project_nodes(&[bare]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-kind-native"));
        let plane = frame_node(
            KIND_RIGID,
            0.0,
            vec![plane_side(1), frame_side(vec![2], [0.0, 0.0, 0.0])],
        );
        let (ir, losses) = project_nodes(&[plane]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-kind-native"));
    }

    #[test]
    fn a_frame_joint_with_one_side_or_an_explicit_reference_stays_operands_native() {
        let one = frame_node(
            KIND_ROTATIONAL,
            1.0,
            vec![frame_side(vec![1], [0.0, 0.0, 0.0])],
        );
        let (ir, losses) = project_nodes(&[one]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-operands-native"));
        let mut flagged = frame_node(
            KIND_ROTATIONAL,
            1.0,
            vec![
                frame_side(vec![1], [0.0, 0.0, 0.0]),
                frame_side(vec![2], [0.0, 0.0, 0.0]),
            ],
        );
        flagged.flags |= EXPLICIT_REFERENCE_FLAG;
        let (ir, losses) = project_nodes(&[flagged]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-operands-native"));
        // An empty path charged path-native before the copy check.
        let mut rooted = frame_node(
            KIND_RIGID,
            0.0,
            vec![plane_side(1), frame_side(vec![2], [0.0, 0.0, 0.0])],
        );
        rooted.sides[0].path.clear();
        let (ir, losses) = project_nodes(&[rooted]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-path-native"));
    }

    #[test]
    fn a_suppressed_frame_joint_rejects_a_frame_that_is_not_unit() {
        let mut skewed = frame_node(
            KIND_ROTATIONAL,
            1.0,
            vec![
                frame_side(vec![1], [0.0, 0.0, 0.0]),
                frame_side(vec![2], [0.0, 0.0, 0.0]),
            ],
        );
        skewed.flags |= SUPPRESSED_FLAG;
        let GeometryCopy::Frame { x_axis, .. } = &mut skewed.sides[0].geometry else {
            panic!("frame copy expected");
        };
        *x_axis = [2.0, 0.0, 0.0];
        let (ir, losses) = project_nodes(&[skewed]);
        assert!(ir.design.features.is_empty());
        assert!(losses[0]
            .code
            .to_string()
            .contains("constraint-kind-native"));
        // The origins disagree with the stored length. Suppression skips that
        // placement check and still states no resolved frame.
        let mut held = frame_node(
            KIND_ROTATIONAL,
            0.0,
            vec![
                frame_side(vec![1], [1.0, 0.0, 0.0]),
                frame_side(vec![2], [0.0, 0.0, 0.0]),
            ],
        );
        held.flags |= SUPPRESSED_FLAG;
        let (ir, losses) = project_nodes(&[held]);
        assert!(losses.is_empty(), "{losses:?}");
        let FeatureOperation::Joint(joint) = &ir.design.features[0].definition.operation else {
            panic!("joint operation expected");
        };
        for connector in &joint.connectors {
            let JointConnector::Frame(frame) = connector else {
                panic!("frame connector expected");
            };
            assert!(frame.resolved.is_none());
            assert_eq!(frame.inputs.len(), 1);
        }
        assert!(design_errors(&ir).is_empty(), "{:?}", design_errors(&ir));
    }
}
