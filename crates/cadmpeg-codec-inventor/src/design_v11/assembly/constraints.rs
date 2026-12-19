// SPDX-License-Identifier: Apache-2.0
//! The projection of the assembly constraint records into neutral joints.
//!
//! A constraint projects when its kind has a neutral joint mapping, its two
//! sides name geometry the reader decodes, each side's occurrence path is one
//! step and names an occurrence the decode placed, and the kind's rule holds
//! on the sides placed by those occurrences. A constraint that fails a gate
//! keeps its native record and charges a loss. A suppressed constraint
//! projects with its picks and no resolved values: its rule need not hold on
//! the current placement.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    AxisValue, Construction, ConstructionInput, InputReference, PlaneValue,
};
use cadmpeg_ir::design::container::{Container, UnorderedKind};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::shared::{Alignment, Joint, JointConnector, JointKind};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, OrderedSelection, PathStep, PickContext, PickTarget, Picked,
    Picks, StepRef,
};
use cadmpeg_ir::ids::{Identity, IdentityKey, OccurrenceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use cadmpeg_ir::CadIr;

use crate::assembly::constraints::{
    ConstraintNode, ConstraintSide, GeometryCopy, EXPLICIT_REFERENCE_FLAG, KIND_ANGLE, KIND_FLUSH,
    KIND_INSERT, KIND_MATE, MM_PER_CM, OPPOSED_OR_UNDIRECTED_FLAG, ROLE_ANGLE, ROLE_LENGTH,
};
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
        match joint(&occurrences, node) {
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
}

impl ProjectedKind {
    /// The projected kind of a stored kind byte, when it has a mapping.
    fn of(kind: u8) -> Option<Self> {
        match kind {
            KIND_MATE => Some(Self::Mate),
            KIND_FLUSH => Some(Self::Flush),
            KIND_ANGLE => Some(Self::Angle),
            KIND_INSERT => Some(Self::Insert),
            _ => None,
        }
    }
}

/// The joint of one constraint, or the reason it states none.
fn joint(occurrences: &OccurrenceIndex, node: &ConstraintNode<'_>) -> Result<Feature, Failure> {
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
    if node.sides.len() != 2 || node.flags & EXPLICIT_REFERENCE_FLAG != 0 {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            format!("the constraint lists {} sides", node.sides.len()),
        )
        .into());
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
        let (occurrence, transform) = placed_side(occurrences, side).map_err(Failure::Reject)?;
        let turned = node.turned(position);
        let connector =
            connector(side, &occurrence, turned, node.suppressed()).map_err(Failure::Reject)?;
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
    let (joint_kind, alignment) = match kind {
        ProjectedKind::Mate => mate_pair(node, &placed, value.value),
        ProjectedKind::Flush => plane_pair(node, &placed, value.value, true),
        ProjectedKind::Insert => insert_pair(node, &placed, value.value),
        ProjectedKind::Angle => angle_pair(node, &placed, value.value),
    }?;
    feature(node, first, second, joint_kind, alignment).map_err(Failure::Error)
}

impl From<Rejection> for Failure {
    fn from(rejection: Rejection) -> Self {
        Self::Reject(rejection)
    }
}

/// The occurrence and placement of a side, or the reason the side has none.
fn placed_side(
    occurrences: &OccurrenceIndex,
    side: &ConstraintSide<'_>,
) -> Result<(OccurrenceId, Option<Transform>), Rejection> {
    let path_rejection =
        |reason: String| Rejection::new(InventorLossCode::AssemblyConstraintPathNative, reason);
    let [step] = side.path.as_slice() else {
        return Err(path_rejection(if side.path.is_empty() {
            "the side names the assembly's own geometry".to_owned()
        } else {
            format!("the side names a path of {} steps", side.path.len())
        }));
    };
    match occurrences.get(step) {
        Some(Some((id, transform))) => Ok((id.clone(), *transform)),
        Some(None) => Err(path_rejection(format!("occurrence {step} is ambiguous"))),
        None => Err(path_rejection(format!(
            "occurrence {step} is not placed by the decode"
        ))),
    }
}

/// The pick of a side: a native pick of its geometry copy record in the
/// occurrence its path names.
fn pick_selection(side: &ConstraintSide<'_>, occurrence: &OccurrenceId) -> OrderedSelection {
    let path = OccurrencePath(vec![PathStep {
        occurrence: StepRef::Occurrence(occurrence.clone()),
        configuration: None,
    }]);
    let native = format!(
        "inventor:rse:record#{}-{}",
        side.segment_token, side.copy_ordinal
    );
    let pick = Picked {
        target: PickTarget::Native { within: None },
        context: Some(PickContext::Occurrence(path)),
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
    occurrence: &OccurrenceId,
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
                inputs: inputs(pick_selection(side, occurrence)),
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
                inputs: inputs(pick_selection(side, occurrence)),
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
                inputs: inputs(pick_selection(side, occurrence)),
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
                inputs: inputs(pick_selection(side, occurrence)),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved,
                resolved_in: BTreeMap::new(),
            }))
        }
        GeometryCopy::Point { .. } | GeometryCopy::Cylinder { .. } => {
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

/// The kind and alignment of a mate: a plane pair states a coincident joint
/// with opposed planes, a line pair with a zero offset and no turned side
/// states concentric axes.
fn mate_pair(
    node: &ConstraintNode<'_>,
    placed: &[SidePlacement<'_>; 2],
    value: f64,
) -> Result<(JointKind, Option<Alignment>), Failure> {
    let [first, second] = placed;
    match (&first.0.geometry, &second.0.geometry) {
        (GeometryCopy::Plane { .. }, GeometryCopy::Plane { .. }) => {
            plane_pair(node, placed, value, false)
        }
        (GeometryCopy::Line { .. }, GeometryCopy::Line { .. }) => line_pair(node, placed, value),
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

/// The kind of a mate on two line sides: concentric axes. A turned side or a
/// nonzero offset states a relation with no neutral mapping.
fn line_pair(
    node: &ConstraintNode<'_>,
    placed: &[SidePlacement<'_>; 2],
    value: f64,
) -> Result<(JointKind, Option<Alignment>), Failure> {
    if node.turned(0) || node.turned(1) {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            "a line mate turns a side",
        )
        .into());
    }
    if value.abs() > ZERO_OFFSET_TOLERANCE {
        return Err(Rejection::new(
            InventorLossCode::AssemblyConstraintOperandsNative,
            format!("a line mate states the offset {value}"),
        )
        .into());
    }
    if !node.suppressed() {
        verify_lines(placed[0], placed[1])?;
    }
    Ok((JointKind::Concentric, None))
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::assembly::constraints::{
        AssemblyParameter, ParameterHolder, SUPPRESSED_FLAG, TURNED_SECOND_FLAG,
    };
    use cadmpeg_core::decode::{DecodeArena, DecodePolicy, View};
    use cadmpeg_ir::ids::ProductDefinitionId;
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};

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
        // A turned side is refused the same way.
        let mut ir = assembly_ir();
        let nodes = [line_node(KIND_MATE, TURNED_SECOND_FLAG, 0.0)];
        let mut losses = Vec::new();
        project(&ctx, &mut ir, &nodes, &mut losses).expect("projection");
        assert!(ir.design.features.is_empty());
        assert_eq!(losses.len(), 1);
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
}
