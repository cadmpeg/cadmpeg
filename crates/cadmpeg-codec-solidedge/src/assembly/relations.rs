// SPDX-License-Identifier: Apache-2.0
//! Assembly relations (`docs/formats/solidedge.md` §9.5 to §9.10): the ground,
//! planar, axial, tangent, angular, point and gear relations between occurrences.
//!
//! The `Constraints Collection Object` lists the relation objects. Each ground
//! relation becomes a grounded `Joint` whose connector frame is the
//! placement of the grounded occurrence. A ground relation and the state word
//! of the occurrence (§9.2) state the same fact: where they disagree the
//! occurrence states no joint and the document adds
//! `assembly.ground-disagrees`. A document without a relation list holds no
//! ground relation.
//!
//! Every relation becomes a record of the native arena `assembly_relations`
//! with its operand occurrences, the identifier of the pick object of each
//! operand, its local plane point and normal, its offset or angle, its flag
//! bits and its dimension object. Active zero-offset planar and 56-byte or
//! 64-byte axial relations whose placed picks pass geometric verification emit
//! typed `Coincident` or `Concentric` joints alongside their native records.
//! Relations that remain native-only add `assembly.relation-not-typed` once
//! with the reason counts (suppressed, failed geometric verification, non-zero
//! offset, reference-plane pick, unread controls, unknown state, or relation
//! kind). A relation that does not read, a relation list entry that does not
//! read and a constant word with another value add `assembly.relation-unread`.
//!
//! Stored lengths are metres and the native record states millimetres.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, FrameValue, InputReference, InputRole,
    PlaneValue, Relation as ConstructionRelation, Subject,
};
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::shared::{
    Alignment, Joint, JointConnector, JointKind, JointMotion, JointOffset,
};
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{
    Anchor, Members, OccurrencePath, PathStep, PickContext, PickTarget, Picked, Picks,
    PrincipalEntity, Selection, StepRef, Witness,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};
use serde::Serialize;

use crate::extents::MM_PER_M;
use crate::layout::{
    assembly_angular, assembly_angular_operand, assembly_axial, assembly_axial_compact,
    assembly_axis_pick, assembly_center_plane, assembly_coordinate_system, assembly_gear,
    assembly_ground, assembly_planar, assembly_plane_pick, assembly_point, assembly_ratio_value,
    assembly_rigid_set, assembly_tangent, constraint_entry, constraints_collection,
    old_constraint_entry, old_constraints_collection,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};

/// The class of the object that lists the relations.
/// Operand slots of one relation group: the offset of its first occurrence
/// reference, the offset of its first pick identifier, and the slot count.
type OperandGroup = (usize, Option<usize>, usize);

const COLLECTION_CLASS: &str = "Constraints Collection Object";
/// The class of a pick object.
const PICK_CLASS: &str = "CLSID_JMembassy";
const GROUND_CLASS: &str = "CLSID_JAsmGroundConstraint";
const PLANAR_CLASS: &str = "CLSID_JAsmPlanarConstraint";
const AXIAL_CLASS: &str = "CLSID_JAsmAxialConstraint";
const TANGENT_CLASS: &str = "CLSID_JAsmTangentConstraint";
const POINT_CLASS: &str = "CLSID_JAsmPointConstraint";
const GEAR_CLASS: &str = "CLSID_JAsmGearConstraint";
const RIGID_CLASS: &str = "CLSID_SEAssemblyRigidSetConstraint";
const COORDINATE_CLASS: &str = "CLSID_JAsmCoordinateSystemConstraint";
const CENTER_CLASS: &str = "CLSID_SECenterPlaneConstraint";
const ANGULAR_CLASS: &str = "CLSID_JAsmAngularConstraint";
const RELATION_CLASSES: &[&str] = &[
    GROUND_CLASS,
    PLANAR_CLASS,
    AXIAL_CLASS,
    TANGENT_CLASS,
    POINT_CLASS,
    GEAR_CLASS,
    RIGID_CLASS,
    COORDINATE_CLASS,
    CENTER_CLASS,
    ANGULAR_CLASS,
];

fn relation_class(class: &str) -> Option<&'static str> {
    RELATION_CLASSES
        .iter()
        .copied()
        .find(|canonical| class == *canonical || Some(class) == canonical.strip_prefix("CLSID_"))
}

fn same_class(class: Option<&str>, canonical: &str) -> bool {
    class.is_some_and(|class| class == canonical || Some(class) == canonical.strip_prefix("CLSID_"))
}

/// The `u32` words of a relation object that the specification states as `1`.
const ONE: u32 = 1;
/// Allowed values of the trailing word of the 56-byte axial relation (§9.7).
const AXIAL_COMPACT_TAILS: [u32; 3] = [0, 1, 3];
/// The `u32` word at offset 52 of a tangent relation (§9.7).
const TANGENT_TAIL: u32 = 4;
/// The byte of a relation list entry after the object identifier (§9.5).
const ENTRY_MARK: u8 = 0;
/// Bit of a planar relation's flags that marks opposed plane normals (§9.7).
const OPPOSED_FLAG: u32 = 0x2;
/// High byte of a point relation's flags, the byte a range limit changes (§9.9).
const POINT_RANGE_BYTE: u32 = 0xFF00_0000;
/// Largest deviation of a stored `1` from `1`.
const EPS_UNIT: f64 = 1e-9;
/// Largest deviation of a ground relation's placement from the occurrence's.
const EPS_SAME_PLACEMENT: f64 = 1e-9;
/// Axis-pick tag bytes that carry both a local point and unit direction (§9.7).
const AXIS_TAGS: [u8; 2] = [3, 23];
/// Largest deviation of a stored unit pick vector's norm from `1`.
const EPS_UNIT_VEC: f64 = 1e-4;
/// Largest deviation of a transformed normal or axis dot product from `±1`.
const EPS_DIR_DOT: f64 = 1e-4;
/// Largest distance in millimetres for verified coplanarity or collinearity.
const EPS_COINCIDENT_MM: f64 = 1e-3;
/// Largest offset in millimetres treated as zero.
const EPS_ZERO_OFFSET_MM: f64 = 1e-6;

/// The state of an occurrence the relations name.
pub(super) struct Placed {
    pub(super) occurrence: OccurrenceId,
    pub(super) transform: Option<Transform>,
    /// Whether the state word of §9.2 says the occurrence is grounded, or
    /// `None` where it states neither value.
    pub(super) grounded: Option<bool>,
}

/// The occurrences of a document by the object identifier of their
/// `CLSID_JAsmReference` object.
pub(super) type Placements = BTreeMap<u32, Placed>;

#[derive(Serialize)]
struct OperandRecord {
    #[serde(skip_serializing_if = "Option::is_none")]
    occurrence: Option<OccurrenceId>,
    reference: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pick: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plane: Option<PlaneRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    reversed: Option<bool>,
}

#[derive(Serialize)]
struct PlaneRecord {
    point: [f64; 3],
    normal: [f64; 3],
}

fn vec3_at(bytes: &[u8], at: usize) -> Option<[f64; 3]> {
    View::finite_f64s_le_at::<3>(bytes, at)
}

fn vec_norm(v: [f64; 3]) -> f64 {
    (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt()
}

fn vec_dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn vec_sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn vec_cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn transform_point(transform: Transform, p: [f64; 3]) -> [f64; 3] {
    let rows = transform.affine_rows();
    std::array::from_fn(|j| rows[j][0] * p[0] + rows[j][1] * p[1] + rows[j][2] * p[2] + rows[j][3])
}

fn transform_dir(transform: Transform, d: [f64; 3]) -> [f64; 3] {
    let rows = transform.affine_rows();
    std::array::from_fn(|j| rows[j][0] * d[0] + rows[j][1] * d[1] + rows[j][2] * d[2])
}

fn in_plane_axis(normal: UnitVector3) -> Option<UnitVector3> {
    let n = normal.as_raw();
    let z = [n.x, n.y, n.z];
    let seed = if z[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let [x, y, z] = vec_cross(seed, z);
    UnitVector3::normalized(Vector3::new(x, y, z))
}

fn plane_pick(bytes: &[u8]) -> Option<PlaneRecord> {
    if bytes.len() < assembly_plane_pick::LEN
        || View::u16_le_at(bytes, assembly_plane_pick::MARKER)? != assembly_plane_pick::MARKER_VALUE
        || *bytes.get(assembly_plane_pick::TAG)? != assembly_plane_pick::TAG_VALUE
    {
        return None;
    }
    let point = vec3_at(bytes, assembly_plane_pick::POINT)?;
    let normal = vec3_at(bytes, assembly_plane_pick::NORMAL)?;
    Some(PlaneRecord {
        point: point.map(|value| value * MM_PER_M),
        normal,
    })
}

fn axis_pick(bytes: &[u8]) -> Option<([f64; 3], [f64; 3])> {
    if bytes.len() < assembly_axis_pick::LEN
        || View::u16_le_at(bytes, assembly_axis_pick::MARKER)? != assembly_axis_pick::MARKER_VALUE
        || !AXIS_TAGS.contains(bytes.get(assembly_axis_pick::TAG)?)
    {
        return None;
    }
    let point = vec3_at(bytes, assembly_axis_pick::POINT)?;
    let direction = vec3_at(bytes, assembly_axis_pick::DIRECTION)?;
    if (vec_norm(direction) - 1.0).abs() > EPS_UNIT_VEC {
        return None;
    }
    Some((point.map(|value| value * MM_PER_M), direction))
}

/// Geometrically verified planar or axial relation eligible for a typed joint.
enum TypedRelation {
    Planar {
        opposed: bool,
        occurrences: [OccurrenceId; 2],
        planes: [([f64; 3], [f64; 3]); 2],
    },
    Axial {
        occurrences: [OccurrenceId; 2],
        axes: [([f64; 3], [f64; 3]); 2],
    },
}

/// Reason a non-ground relation stays native-only.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum UntypedReason {
    Suppressed,
    UnreadControls,
    RefPlane,
    NonZeroOffset,
    UnknownState,
    VerificationFailed(&'static str),
    OtherKind(&'static str),
}

fn pick_selection(
    occurrence: OccurrenceId,
    origin: FinitePoint3,
    direction: UnitVector3,
) -> Result<InputReference, CodecError> {
    let pick = Picked {
        target: PickTarget::Native { within: None },
        context: Some(PickContext::Occurrence(OccurrencePath(vec![PathStep {
            occurrence: StepRef::Occurrence(occurrence),
            configuration: None,
        }]))),
        native: None,
        domain: None,
        witness: Some(Witness {
            point: Some(origin),
            direction: Some(direction),
            ..Witness::default()
        }),
        resolved: None,
        resolution: None,
    };
    Ok(InputReference::Picks(Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(vec![pick]).map_err(CodecError::malformed)?),
        native: None,
    }))
}

fn typed_joint(typed: &TypedRelation) -> Result<Option<Joint>, CodecError> {
    match typed {
        TypedRelation::Planar {
            opposed,
            occurrences,
            planes,
        } => {
            let mut connectors = Vec::with_capacity(2);
            for (occurrence, (point, normal)) in occurrences.iter().zip(planes) {
                let Some(origin) = FinitePoint3::new(Point3::new(point[0], point[1], point[2]))
                else {
                    return Ok(None);
                };
                let Some(unit) =
                    UnitVector3::normalized(Vector3::new(normal[0], normal[1], normal[2]))
                else {
                    return Ok(None);
                };
                let Some(x_axis) = in_plane_axis(unit) else {
                    return Ok(None);
                };
                connectors.push(JointConnector::Plane(Construction::<kinds::Plane>::new(
                    vec![ConstructionInput {
                        role: Some(InputRole {
                            subject: Subject::Whole,
                            relation: ConstructionRelation::Coincident,
                        }),
                        reference: Some(pick_selection(occurrence.clone(), origin, unit)?),
                        value: None,
                        reversed: None,
                    }],
                    Some(PlaneValue {
                        origin,
                        normal: unit,
                        x_axis,
                    }),
                )));
            }
            let [first, second] = connectors
                .try_into()
                .map_err(|_| CodecError::malformed("expected two planar connectors"))?;
            Ok(Some(Joint {
                connectors: [first, second],
                kind: JointKind::Coincident { offset: None },
                alignment: Some(if *opposed {
                    Alignment::Opposed
                } else {
                    Alignment::Aligned
                }),
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            }))
        }
        TypedRelation::Axial { occurrences, axes } => {
            let mut connectors = Vec::with_capacity(2);
            for (occurrence, (point, direction)) in occurrences.iter().zip(axes) {
                let Some(origin) = FinitePoint3::new(Point3::new(point[0], point[1], point[2]))
                else {
                    return Ok(None);
                };
                let Some(unit) =
                    UnitVector3::normalized(Vector3::new(direction[0], direction[1], direction[2]))
                else {
                    return Ok(None);
                };
                connectors.push(JointConnector::Axis(Construction::<kinds::Axis>::new(
                    vec![ConstructionInput {
                        role: Some(InputRole {
                            subject: Subject::Whole,
                            relation: ConstructionRelation::Coincident,
                        }),
                        reference: Some(pick_selection(occurrence.clone(), origin, unit)?),
                        value: None,
                        reversed: None,
                    }],
                    Some(AxisValue {
                        origin,
                        direction: unit,
                    }),
                )));
            }
            let [first, second] = connectors
                .try_into()
                .map_err(|_| CodecError::malformed("expected two axial connectors"))?;
            Ok(Some(Joint {
                connectors: [first, second],
                kind: JointKind::Concentric,
                alignment: None,
                native_options: BTreeMap::new(),
                source_settings: BTreeMap::new(),
            }))
        }
    }
}

fn verify_planar(
    placements: &Placements,
    operands: &[OperandRecord],
    opposed: bool,
    offset_mm: f64,
) -> Result<TypedRelation, &'static str> {
    if offset_mm.abs() > EPS_ZERO_OFFSET_MM {
        return Err("non-zero offset");
    }
    let [first, second] = operands else {
        return Err("operand count is not two");
    };
    let (Some(occ1), Some(occ2)) = (&first.occurrence, &second.occurrence) else {
        return Err("missing occurrence");
    };
    let (Some(p1), Some(p2)) = (&first.plane, &second.plane) else {
        return Err("unreadable plane pick");
    };
    if (vec_norm(p1.normal) - 1.0).abs() > EPS_UNIT_VEC
        || (vec_norm(p2.normal) - 1.0).abs() > EPS_UNIT_VEC
    {
        return Err("non-unit plane normal");
    }
    let Some(t1) = placements.get(&first.reference).and_then(|p| p.transform) else {
        return Err("missing occurrence placement");
    };
    let Some(t2) = placements.get(&second.reference).and_then(|p| p.transform) else {
        return Err("missing occurrence placement");
    };
    let wp1 = transform_point(t1, p1.point);
    let wp2 = transform_point(t2, p2.point);
    let wn1 = transform_dir(t1, p1.normal);
    let wn2 = transform_dir(t2, p2.normal);
    let want_dot = if opposed { -1.0 } else { 1.0 };
    if (vec_dot(wn1, wn2) - want_dot).abs() > EPS_DIR_DOT {
        return Err("plane normal sense mismatch");
    }
    if vec_dot(vec_sub(wp2, wp1), wn1).abs() > EPS_COINCIDENT_MM {
        return Err("non-coplanar planes");
    }
    Ok(TypedRelation::Planar {
        opposed,
        occurrences: [occ1.clone(), occ2.clone()],
        planes: [(p1.point, p1.normal), (p2.point, p2.normal)],
    })
}

fn verify_axial(
    cluster: &Cluster<'_>,
    placements: &Placements,
    operands: &[OperandRecord],
    offset_mm: f64,
) -> Result<TypedRelation, &'static str> {
    if offset_mm.abs() > EPS_ZERO_OFFSET_MM {
        return Err("non-zero offset");
    }
    let [first, second] = operands else {
        return Err("operand count is not two");
    };
    let (Some(occ1), Some(occ2)) = (&first.occurrence, &second.occurrence) else {
        return Err("missing occurrence");
    };
    let Some((a1_pt, a1_dir)) = first
        .pick
        .and_then(|id| cluster.object(id))
        .and_then(|obj| axis_pick(obj.bytes))
    else {
        return Err("unreadable axis pick");
    };
    let Some((a2_pt, a2_dir)) = second
        .pick
        .and_then(|id| cluster.object(id))
        .and_then(|obj| axis_pick(obj.bytes))
    else {
        return Err("unreadable axis pick");
    };
    let Some(t1) = placements.get(&first.reference).and_then(|p| p.transform) else {
        return Err("missing occurrence placement");
    };
    let Some(t2) = placements.get(&second.reference).and_then(|p| p.transform) else {
        return Err("missing occurrence placement");
    };
    let wp1 = transform_point(t1, a1_pt);
    let wp2 = transform_point(t2, a2_pt);
    let wd1 = transform_dir(t1, a1_dir);
    let wd2 = transform_dir(t2, a2_dir);
    if (vec_dot(wd1, wd2).abs() - 1.0).abs() > EPS_DIR_DOT {
        return Err("non-parallel axes");
    }
    if vec_norm(vec_cross(vec_sub(wp2, wp1), wd1)) > EPS_COINCIDENT_MM {
        return Err("non-collinear axes");
    }
    Ok(TypedRelation::Axial {
        occurrences: [occ1.clone(), occ2.clone()],
        axes: [(a1_pt, a1_dir), (a2_pt, a2_dir)],
    })
}

/// One relation as the native arena states it.
#[derive(Default, Serialize)]
struct RelationRecord {
    id: String,
    kind: &'static str,
    object: u32,
    operands: Vec<OperandRecord>,
    /// The plane offset in millimetres.
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    unread_controls: Option<NativeBytes>,
    /// The angle in radians.
    #[serde(skip_serializing_if = "Option::is_none")]
    angle: Option<f64>,
    /// Whether the plane normals oppose.
    #[serde(skip_serializing_if = "Option::is_none")]
    opposed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    flags: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    dimension: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    selectors: Option<[u32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ratio_objects: Option<[u32; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    ratio_values: Option<[Option<f64>; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    suppressed: Option<bool>,
    /// The gear mode byte; each gear mode stores another value.
    #[serde(skip_serializing_if = "Option::is_none")]
    mode: Option<u32>,
    /// Whether a point relation has a range limit.
    #[serde(skip_serializing_if = "Option::is_none")]
    range: Option<bool>,
}

/// A relation read from its object.
struct Relation {
    record: RelationRecord,
    /// The occurrence a ground relation grounds.
    grounded: Option<u32>,
    /// The placement a ground relation states, where it is a rigid placement.
    frame: Option<Transform>,
    /// Geometrically verified planar or axial relation for a typed joint.
    typed: Option<TypedRelation>,
    /// Why a non-ground relation stays native-only.
    untyped_reason: Option<UntypedReason>,
    /// Whether a ground relation states another placement than its occurrence.
    mismatch: bool,
    /// Constant words that hold another value than the specification states.
    notes: Vec<String>,
}

fn relation_id(object: u32) -> String {
    format!("solidedge:assembly:relation#{object}")
}

fn ground_connector(
    frame: Transform,
    occurrence: Option<OccurrenceId>,
) -> Result<JointConnector, CodecError> {
    let [r0, r1, r2] = frame.affine_rows();
    let column = |c: usize| UnitVector3::normalized(Vector3::new(r0[c], r1[c], r2[c]));
    let resolved = (|| {
        Some(FrameValue {
            origin: FinitePoint3::new(Point3::new(r0[3], r1[3], r2[3]))?,
            x_axis: column(0)?,
            y_axis: column(1)?,
            z_axis: column(2)?,
        })
    })();
    let mut inputs = Vec::new();
    if let Some(occurrence) = occurrence {
        inputs.push(ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: ConstructionRelation::Coincident,
            }),
            reference: Some(InputReference::Picks(Selection {
                at: Anchor::Current,
                picks: Picks::Named(
                    Members::new(vec![Picked {
                        target: PickTarget::Principal {
                            entity: PrincipalEntity::Frame,
                            container: None,
                        },
                        context: Some(PickContext::Occurrence(OccurrencePath(vec![PathStep {
                            occurrence: StepRef::Occurrence(occurrence),
                            configuration: None,
                        }]))),
                        native: None,
                        domain: None,
                        witness: None,
                        resolved: None,
                        resolution: None,
                    }])
                    .map_err(CodecError::malformed)?,
                ),
                native: None,
            })),
            value: None,
            reversed: None,
        });
    }
    Ok(JointConnector::Frame(Construction::<kinds::Frame> {
        inputs,
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved,
        resolved_in: BTreeMap::new(),
    }))
}

fn joint_id(object: u32) -> FeatureId {
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "design", "joint"),
        object,
    )
}

fn word(bytes: &[u8], at: usize) -> Result<u32, String> {
    View::u32_le_at(bytes, at).ok_or_else(|| format!("the word at offset {at} is unreadable"))
}

fn real(bytes: &[u8], at: usize) -> Result<f64, String> {
    View::f64_le_at(bytes, at)
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("the real at offset {at} is not finite"))
}

/// Check a constant word. Another value is noted and the relation is kept.
fn expect_word(bytes: &[u8], at: usize, want: u32, notes: &mut Vec<String>) -> Result<(), String> {
    let found = word(bytes, at)?;
    if found != want {
        notes.push(format!(
            "the constant word at offset {at} is {found:#x}, not {want:#x}"
        ));
    }
    Ok(())
}

fn list_frame(bytes: &[u8], count: usize) -> (Option<usize>, usize, bool) {
    if bytes.get(old_constraints_collection::FORM) == Some(&1) {
        (
            Some(old_constraints_collection::LEN),
            old_constraint_entry::LEN,
            true,
        )
    } else {
        (
            constraints_collection::COUNT
                .checked_add(4)
                .and_then(|at| at.checked_add(count.div_ceil(8))),
            constraint_entry::LEN,
            false,
        )
    }
}

/// The identifiers the relation list names. An entry that does not read is
/// skipped and noted; the entries have a fixed size.
fn listing(cluster: &Cluster<'_>, types: &TypeTable, losses: &mut Vec<LossNote>) -> Vec<u32> {
    let Some(object) = cluster
        .objects()
        .find(|object| types.class_name(object.form, object.flags) == Some(COLLECTION_CLASS))
    else {
        return Vec::new();
    };
    let bytes = object.bytes;
    let unread = |reason: String| {
        SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
            "the relation list {reason}; the relations are not transferred"
        ))
    };
    let Some(count) = View::u32_le_at(bytes, constraints_collection::COUNT) else {
        losses.push(unread("states no readable count".into()));
        return Vec::new();
    };
    let Ok(declared) = usize::try_from(count) else {
        losses.push(unread(format!(
            "states the count {count}, which is too large"
        )));
        return Vec::new();
    };
    let (first, stride, wide) = list_frame(bytes, declared);
    if wide {
        losses.push(SolidEdgeLossCode::AssemblyOldListAssumed.note(
            "collection form 1 uses a four-byte prefix after the count and eight-byte entries; the second word is reported as an uninterpreted entry control",
        ));
    }
    let form = bytes.get(old_constraints_collection::FORM).copied();
    if let Some(form) = form.filter(|form| !wide && *form != 3) {
        losses.push(SolidEdgeLossCode::AssemblyOldListAssumed.note(format!(
            "collection form {form} is neither 1 nor 3; the list is read as form 3"
        )));
    }
    let room = first
        .and_then(|first| bytes.len().checked_sub(first))
        .map_or(0, |rest| rest / stride);
    if declared > room {
        losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
            "the relation list states {declared} relation(s) and holds {room} entries; \
             the others are not transferred"
        )));
    }
    let mut ids = Vec::new();
    let Some(first) = first else {
        return ids;
    };
    for index in 0..declared.min(room) {
        let Some(at) = index
            .checked_mul(stride)
            .and_then(|offset| first.checked_add(offset))
        else {
            break;
        };
        let id = at
            .checked_add(constraint_entry::OBJECT)
            .and_then(|object| View::u32_le_at(bytes, object));
        let mark = at
            .checked_add(constraint_entry::MARK)
            .and_then(|mark| bytes.get(mark).copied());
        if wide {
            if let Some(id) = id {
                ids.push(id);
                let control = View::u32_le_at(bytes, at + old_constraint_entry::CONTROL);
                losses.push(SolidEdgeLossCode::AssemblyOldListAssumed.note(format!(
                    "entry {index} second word is {control:?}; read as an entry control"
                )));
            }
            continue;
        }
        match (id, mark) {
            (Some(id), Some(ENTRY_MARK)) => ids.push(id),
            (Some(_), Some(mark)) => {
                losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
                    "entry {index} of the relation list has the mark {mark:#x}, not \
                     {ENTRY_MARK:#x}; it is not transferred"
                )));
            }
            _ => losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
                "entry {index} of the relation list is unreadable; it is not transferred"
            ))),
        }
    }
    ids
}

/// The occurrence an operand word names.
fn operand(placements: &Placements, id: u32) -> Result<&Placed, String> {
    placements
        .get(&id)
        .ok_or_else(|| format!("the object {id:#x} is not an occurrence of the document"))
}

/// The pick object an operand word names.
fn pick(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Result<u32, String> {
    let object = cluster
        .object(id)
        .ok_or_else(|| format!("the pick object {id:#x} is not in the cluster"))?;
    if same_class(types.class_name(object.form, object.flags), PICK_CLASS)
        || same_class(
            types.class_name(object.form, object.flags),
            "CLSID_JAsmRefPlane",
        )
    {
        Ok(id)
    } else {
        Err(format!("the object {id:#x} is not a {PICK_CLASS}"))
    }
}

fn operand_record(
    placements: &Placements,
    reference: u32,
    pick: Option<u32>,
) -> Result<OperandRecord, String> {
    Ok(OperandRecord {
        occurrence: Some(operand(placements, reference)?.occurrence.clone()),
        reference,
        pick,
        plane: None,
        reversed: None,
    })
}

fn check_len(bytes: &[u8], len: usize, kind: &str) -> Result<(), String> {
    if bytes.len() == len {
        Ok(())
    } else {
        Err(format!(
            "the {kind} object has {} bytes, not {len}",
            bytes.len()
        ))
    }
}

fn ground(placements: &Placements, object: &Object<'_>) -> Result<Relation, String> {
    let bytes = object.bytes;
    if bytes.len() < assembly_ground::LEN {
        return Err(format!(
            "the ground relation object has {} bytes, fewer than the {} its fields need",
            bytes.len(),
            assembly_ground::LEN
        ));
    }
    let reference = word(bytes, assembly_ground::REFERENCE)?;
    let placed = operand(placements, reference)?;
    let mut rotation = [0.0_f64; 9];
    for (index, value) in rotation.iter_mut().enumerate() {
        let at = index
            .checked_mul(8)
            .and_then(|offset| offset.checked_add(assembly_ground::ROTATION))
            .ok_or("the rotation offset overflows")?;
        *value = real(bytes, at)?;
    }
    let mut translation = [0.0_f64; 3];
    for (index, value) in translation.iter_mut().enumerate() {
        let at = index
            .checked_mul(8)
            .and_then(|offset| offset.checked_add(assembly_ground::TRANSLATION))
            .ok_or("the translation offset overflows")?;
        *value = real(bytes, at)?;
    }
    if (real(bytes, assembly_ground::UNIT)? - 1.0).abs() > EPS_UNIT {
        return Err("the word after the translation is not 1".into());
    }
    let r = [
        [rotation[0], rotation[1], rotation[2]],
        [rotation[3], rotation[4], rotation[5]],
        [rotation[6], rotation[7], rotation[8]],
    ];
    // CADIR rows are the columns of the stored rotation (§9.2).
    let frame = if super::proper_rotation(&r) {
        Transform::affine(std::array::from_fn(|j| {
            [r[0][j], r[1][j], r[2][j], translation[j] * MM_PER_M]
        }))
    } else {
        None
    };
    let mismatch = placed.transform.is_some_and(|transform| {
        let rows = transform.affine_rows();
        !(0..3).all(|j| {
            (0..3).all(|i| (rows[j][i] - rotation[i * 3 + j]).abs() <= EPS_SAME_PLACEMENT)
                && (rows[j][3] - translation[j] * MM_PER_M).abs() <= EPS_SAME_PLACEMENT
        })
    });
    Ok(Relation {
        record: RelationRecord {
            id: relation_id(object.id),
            kind: "ground",
            object: object.id,
            operands: vec![operand_record(placements, reference, None)?],
            offset: None,
            angle: None,
            opposed: None,
            flags: None,
            dimension: None,
            ..RelationRecord::default()
        },
        grounded: Some(reference),
        frame,
        typed: None,
        untyped_reason: None,
        mismatch,
        notes: Vec::new(),
    })
}

/// The two operands of a planar, axial or tangent relation.
fn pair(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    placements: &Placements,
    bytes: &[u8],
) -> Result<Vec<OperandRecord>, String> {
    let first = word(bytes, assembly_planar::OPERAND_FIRST)?;
    let second = word(bytes, assembly_planar::OPERAND_SECOND)?;
    let first_pick = pick(cluster, types, word(bytes, assembly_planar::PICK_FIRST)?)?;
    let second_pick = pick(cluster, types, word(bytes, assembly_planar::PICK_SECOND)?)?;
    let make_operand = |reference, id| {
        if reference == 0
            && cluster.object(id).is_some_and(|object| {
                same_class(
                    types.class_name(object.form, object.flags),
                    "CLSID_JAsmRefPlane",
                )
            })
        {
            Ok(OperandRecord {
                occurrence: None,
                reference,
                pick: Some(id),
                plane: None,
                reversed: None,
            })
        } else {
            operand_record(placements, reference, Some(id))
        }
    };
    let mut operands = vec![
        make_operand(first, first_pick)?,
        make_operand(second, second_pick)?,
    ];
    for (operand, id) in operands.iter_mut().zip([first_pick, second_pick]) {
        operand.plane = cluster
            .object(id)
            .and_then(|object| plane_pick(object.bytes));
    }
    Ok(operands)
}

fn placement(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    placements: &Placements,
    object: &Object<'_>,
    class: &str,
) -> Result<Relation, String> {
    let bytes = object.bytes;
    let mut notes = Vec::new();
    let mut record = RelationRecord {
        id: relation_id(object.id),
        kind: "",
        object: object.id,
        operands: Vec::new(),
        offset: None,
        angle: None,
        opposed: None,
        flags: None,
        dimension: None,
        ..RelationRecord::default()
    };
    if matches!(
        (class, bytes.len()),
        (PLANAR_CLASS, 40) | (AXIAL_CLASS, 32 | 52)
    ) {
        record.kind = if class == PLANAR_CLASS {
            "planar"
        } else {
            "axial"
        };
        record.operands = pair(cluster, types, placements, bytes)?;
        record.unread_controls = Some(NativeBytes::new(
            bytes[assembly_planar::PICK_SECOND + 4..].to_vec(),
        ));
        return Ok(Relation {
            record,
            grounded: None,
            frame: None,
            typed: None,
            untyped_reason: Some(UntypedReason::UnreadControls),
            mismatch: false,
            notes: Vec::new(),
        });
    }
    let mut typed = None;
    let mut untyped_reason = None;
    match class {
        RIGID_CLASS | COORDINATE_CLASS | CENTER_CLASS => {
            let (len, kind, state, groups): (usize, &str, Option<usize>, &[OperandGroup]) =
                match class {
                    RIGID_CLASS => (
                        assembly_rigid_set::LEN,
                        "rigid-set",
                        Some(assembly_rigid_set::STATE),
                        &[(assembly_rigid_set::REFERENCES, None, 2)],
                    ),
                    CENTER_CLASS => (
                        assembly_center_plane::LEN,
                        "centre-plane",
                        Some(assembly_center_plane::STATE),
                        &[(
                            assembly_center_plane::REFERENCES,
                            Some(assembly_center_plane::PICKS),
                            4,
                        )],
                    ),
                    _ => (
                        assembly_coordinate_system::LEN,
                        "coordinate-system",
                        Some(assembly_coordinate_system::STATE),
                        &[
                            (
                                assembly_coordinate_system::REFERENCES_FIRST,
                                Some(assembly_coordinate_system::PICKS_FIRST),
                                2,
                            ),
                            (
                                assembly_coordinate_system::REFERENCES_SECOND,
                                Some(assembly_coordinate_system::PICKS_SECOND),
                                2,
                            ),
                            (
                                assembly_coordinate_system::REFERENCES_THIRD,
                                Some(assembly_coordinate_system::PICKS_THIRD),
                                2,
                            ),
                        ],
                    ),
                };
            check_len(bytes, len, kind)?;
            record.kind = kind;
            for &(references, picks, count) in groups {
                for slot in 0..count {
                    let picked = picks
                        .map(|at| pick(cluster, types, word(bytes, at + slot * 4)?))
                        .transpose()?;
                    record.operands.push(operand_record(
                        placements,
                        word(bytes, references + slot * 4)?,
                        picked,
                    )?);
                }
            }
            if let Some(at) = state {
                record.suppressed = relation_suppressed(bytes, at, &mut notes)?;
                notes.push(format!(
                    "the word at offset {at} is read as the relation state with the values of \
                     placement relations; the other controls are unread"
                ));
            } else {
                notes.push("relation controls are unread".into());
            }
            if groups.iter().any(|&(_, picks, _)| picks.is_some()) {
                notes.push("pick slots are associated with reference slots in stored order".into());
            }
        }
        POINT_CLASS => {
            check_len(bytes, assembly_point::LEN, "point relation")?;
            record.kind = "point";
            record.operands = [
                (assembly_point::OPERAND_FIRST, assembly_point::PICK_FIRST),
                (assembly_point::OPERAND_SECOND, assembly_point::PICK_SECOND),
            ]
            .into_iter()
            .map(|(reference, picked)| {
                operand_record(
                    placements,
                    word(bytes, reference)?,
                    Some(pick(cluster, types, word(bytes, picked)?)?),
                )
            })
            .collect::<Result<_, String>>()?;
            record.selectors = Some([
                u32::from(bytes[assembly_point::SELECTOR_FIRST]),
                u32::from(bytes[assembly_point::SELECTOR_SECOND]),
            ]);
            let flags = word(bytes, assembly_point::FLAGS)?;
            record.range = Some(flags & POINT_RANGE_BYTE != 0);
            record.flags = Some(flags);
            notes.push(
                "the high byte of the flags is read as the range switch, set when nonzero; \
                 its stored values are not settled"
                    .into(),
            );
        }
        GEAR_CLASS => {
            check_len(bytes, assembly_gear::LEN, "gear relation")?;
            record.kind = "gear";
            record.operands = pair(cluster, types, placements, bytes)?;
            let ids = [
                word(bytes, assembly_gear::RATIO_FIRST)?,
                word(bytes, assembly_gear::RATIO_SECOND)?,
            ];
            record.ratio_objects = Some(ids);
            let values = ids.map(|id| {
                let value = cluster
                    .object(id)
                    .ok_or_else(|| format!("ratio object {id:#x} is absent"))?;
                if !same_class(
                    types.class_name(value.form, value.flags),
                    "CLSID_JDoubleValue",
                ) {
                    return Err(format!("ratio object {id:#x} has another class"));
                }
                if value.bytes.len() < assembly_ratio_value::LEN {
                    return Err(format!("ratio object {id:#x} is truncated"));
                }
                real(value.bytes, assembly_ratio_value::VALUE)
            });
            record.ratio_values = Some(values.map(Result::ok));
            expect_word(bytes, assembly_gear::ONE, ONE, &mut notes)?;
            record.flags = Some(word(bytes, assembly_gear::FLAGS)?);
            record.mode = Some(u32::from(bytes[assembly_gear::MODE]));
        }
        PLANAR_CLASS => {
            check_len(bytes, assembly_planar::LEN, "planar relation")?;
            record.operands = pair(cluster, types, placements, bytes)?;
            record.kind = "planar";
            let offset_mm = real(bytes, assembly_planar::OFFSET)? * MM_PER_M;
            record.offset = Some(offset_mm);
            record.suppressed = relation_suppressed(bytes, assembly_planar::ONE, &mut notes)?;
            let flags = word(bytes, assembly_planar::FLAGS)?;
            let opposed = flags & OPPOSED_FLAG != 0;
            record.opposed = Some(opposed);
            record.flags = Some(flags);
            record.dimension = Some(word(bytes, assembly_planar::DIMENSION)?);
            if record.suppressed == Some(true) {
                untyped_reason = Some(UntypedReason::Suppressed);
            } else if record.operands.iter().any(|op| op.reference == 0) {
                untyped_reason = Some(UntypedReason::RefPlane);
            } else if record.suppressed.is_none() {
                untyped_reason = Some(UntypedReason::UnknownState);
            } else if offset_mm.abs() > EPS_ZERO_OFFSET_MM {
                untyped_reason = Some(UntypedReason::NonZeroOffset);
            } else {
                match verify_planar(placements, &record.operands, opposed, offset_mm) {
                    Ok(verified) => typed = Some(verified),
                    Err(reason) => untyped_reason = Some(UntypedReason::VerificationFailed(reason)),
                }
            }
        }
        AXIAL_CLASS => {
            let compact = bytes.len() == assembly_axial_compact::LEN;
            if !compact {
                check_len(bytes, assembly_axial::LEN, "axial relation")?;
            }
            record.operands = pair(cluster, types, placements, bytes)?;
            record.kind = "axial";
            let (offset_at, one_at, flags_at, tail_at) = if compact {
                (
                    assembly_axial_compact::OFFSET,
                    assembly_axial_compact::ONE,
                    assembly_axial_compact::FLAGS,
                    assembly_axial_compact::TAIL,
                )
            } else {
                (
                    assembly_axial::OFFSET,
                    assembly_axial::ONE,
                    assembly_axial::FLAGS,
                    assembly_axial::TAIL,
                )
            };
            let offset_mm = real(bytes, offset_at)? * MM_PER_M;
            record.offset = Some(offset_mm);
            record.suppressed = relation_suppressed(bytes, one_at, &mut notes)?;
            record.flags = Some(word(bytes, flags_at)?);
            if compact {
                let tail = word(bytes, tail_at)?;
                if !AXIAL_COMPACT_TAILS.contains(&tail) {
                    notes.push(format!(
                        "the word at offset {tail_at} is {tail:#x}, not 0, 1 or 3"
                    ));
                }
            } else {
                expect_word(bytes, tail_at, ONE, &mut notes)?;
            }
            if record.suppressed == Some(true) {
                untyped_reason = Some(UntypedReason::Suppressed);
            } else if record.operands.iter().any(|op| op.reference == 0) {
                untyped_reason = Some(UntypedReason::RefPlane);
            } else if record.suppressed.is_none() {
                untyped_reason = Some(UntypedReason::UnknownState);
            } else if offset_mm.abs() > EPS_ZERO_OFFSET_MM {
                untyped_reason = Some(UntypedReason::NonZeroOffset);
            } else {
                match verify_axial(cluster, placements, &record.operands, offset_mm) {
                    Ok(verified) => typed = Some(verified),
                    Err(reason) => untyped_reason = Some(UntypedReason::VerificationFailed(reason)),
                }
            }
        }
        _ => {
            check_len(bytes, assembly_tangent::LEN, "tangent relation")?;
            record.operands = pair(cluster, types, placements, bytes)?;
            record.kind = "tangent";
            record.suppressed = relation_suppressed(bytes, assembly_tangent::ONE, &mut notes)?;
            record.flags = Some(word(bytes, assembly_tangent::FLAGS)?);
            record.dimension = Some(word(bytes, assembly_tangent::DIMENSION)?);
            expect_word(bytes, assembly_tangent::TAIL, TANGENT_TAIL, &mut notes)?;
        }
    }
    if typed.is_none() && untyped_reason.is_none() {
        untyped_reason = Some(if record.suppressed == Some(true) {
            UntypedReason::Suppressed
        } else {
            UntypedReason::OtherKind(record.kind)
        });
    }
    Ok(Relation {
        record,
        grounded: None,
        frame: None,
        typed,
        untyped_reason,
        mismatch: false,
        notes,
    })
}

fn relation_suppressed(
    bytes: &[u8],
    at: usize,
    notes: &mut Vec<String>,
) -> Result<Option<bool>, String> {
    let state = word(bytes, at)?;
    if !matches!(state, 1 | 0x8000_0200) {
        notes.push(format!(
            "relation state at offset {at} is {state:#x} and is unknown"
        ));
        return Ok(None);
    }
    Ok(Some(state == 0x8000_0200))
}

/// One operand group of an angular relation at `at`.
fn angular_group(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    placements: &Placements,
    bytes: &[u8],
    at: usize,
) -> Result<OperandRecord, String> {
    let reference = word(bytes, at + assembly_angular_operand::REFERENCE)?;
    let again = word(bytes, at + assembly_angular_operand::REFERENCE_AGAIN)?;
    if again != reference {
        return Err("an operand group names two different occurrences".into());
    }
    let tag = bytes.get(at + assembly_angular_operand::TAG).copied();
    if !matches!(tag, Some(2 | 3)) {
        return Err("an operand group lacks its tag byte".into());
    }
    let picked = pick(
        cluster,
        types,
        word(bytes, at + assembly_angular_operand::PICK)?,
    )?;
    let mut operand = operand_record(placements, reference, Some(picked))?;
    operand.plane = cluster
        .object(picked)
        .and_then(|object| plane_pick(object.bytes));
    operand.reversed = Some(tag == Some(3));
    Ok(operand)
}

fn angular(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    placements: &Placements,
    object: &Object<'_>,
) -> Result<Relation, String> {
    let bytes = object.bytes;
    let mut notes = Vec::new();
    check_len(bytes, assembly_angular::LEN, "angular relation")?;
    let first = angular_group(
        cluster,
        types,
        placements,
        bytes,
        assembly_angular::FIRST_GROUP,
    )?;
    let second = angular_group(
        cluster,
        types,
        placements,
        bytes,
        assembly_angular::SECOND_GROUP,
    )?;
    let suppressed = relation_suppressed(bytes, assembly_angular::ONE, &mut notes)?;
    Ok(Relation {
        record: RelationRecord {
            id: relation_id(object.id),
            kind: "angular",
            object: object.id,
            operands: vec![first, second],
            offset: None,
            angle: Some(real(bytes, assembly_angular::ANGLE)?),
            opposed: None,
            flags: Some(word(bytes, assembly_angular::FLAGS)?),
            dimension: Some(word(bytes, assembly_angular::DIMENSION)?),
            suppressed,
            ..RelationRecord::default()
        },
        grounded: None,
        frame: None,
        typed: None,
        untyped_reason: Some(if suppressed == Some(true) {
            UntypedReason::Suppressed
        } else {
            UntypedReason::OtherKind("angular")
        }),
        mismatch: false,
        notes,
    })
}

fn read_relation(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    placements: &Placements,
    id: u32,
) -> Result<Relation, String> {
    let object = cluster
        .object(id)
        .ok_or_else(|| "the object is not in the cluster".to_owned())?;
    let class = types.class_name(object.form, object.flags);
    match class.and_then(relation_class) {
        Some(GROUND_CLASS) => ground(placements, &object),
        Some(
            class @ (PLANAR_CLASS | AXIAL_CLASS | TANGENT_CLASS | POINT_CLASS | GEAR_CLASS
            | RIGID_CLASS | COORDINATE_CLASS | CENTER_CLASS),
        ) => placement(cluster, types, placements, &object, class),
        Some(ANGULAR_CLASS) => angular(cluster, types, placements, &object),
        _ => Err(match class {
            Some(other) => format!("the object is of class {other}"),
            None => "the object has no class".into(),
        }),
    }
}

/// State the relations of an assembly: a grounded joint per ground relation
/// and a native record per relation.
pub(super) fn project(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    (cluster, types): (&Cluster<'_>, &TypeTable),
    placements: &Placements,
    root: &cadmpeg_ir::ids::ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let ids = listing(cluster, types, losses);
    let mut seen = BTreeSet::new();
    let mut relations = Vec::new();
    for id in ids {
        if !seen.insert(id) {
            losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
                "relation object {id:#x} is listed twice; the second entry is not transferred"
            )));
            continue;
        }
        match read_relation(cluster, types, placements, id) {
            Ok(relation) => {
                for operand in &relation.record.operands {
                    if let Some(object) = operand.pick.and_then(|id| cluster.object(id)) {
                        if same_class(
                            types.class_name(object.form, object.flags),
                            "CLSID_JAsmRefPlane",
                        ) {
                            losses.push(SolidEdgeLossCode::AssemblyRefPlanePickAssumed.note(
                                "JAsmRefPlane is read as a reference-plane pick; a zero occurrence reference selects the assembly frame; plane geometry is unread",
                            ));
                        }
                    }
                }
                if relation.record.unread_controls.is_some() {
                    losses.push(SolidEdgeLossCode::AssemblyOldRelationPrefixAssumed.note(format!(
                        "relation object {id:#x}: the four operand and pick slots use the current prefix; control bytes are kept without interpretation"
                    )));
                }
                if relation
                    .record
                    .ratio_values
                    .is_some_and(|values| values.contains(&None))
                {
                    losses.push(SolidEdgeLossCode::AssemblyRatioUnread.note(format!(
                        "gear relation object {id:#x} has an unreadable ratio value; readable values and references are kept"
                    )));
                }
                for note in &relation.notes {
                    losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
                        "relation object {id:#x}: {note}; the relation is kept"
                    )));
                }
                relations.push(relation);
            }
            Err(reason) => losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
                "relation object {id:#x} does not read: {reason}; it is not transferred"
            ))),
        }
    }
    let grounds: BTreeSet<u32> = relations
        .iter()
        .filter_map(|relation| relation.grounded)
        .collect();
    let mut disagree = BTreeSet::new();
    for (reference, placed) in placements {
        let listed = grounds.contains(reference);
        if placed.grounded.is_some_and(|grounded| grounded != listed) {
            disagree.insert(*reference);
            losses.push(SolidEdgeLossCode::AssemblyGroundDisagrees.note(format!(
                "occurrence object {reference:#x} {} ground relation and its state word says it \
                 is {}grounded; it states no grounded joint",
                if listed { "has a" } else { "has no" },
                if listed { "not " } else { "" },
            )));
        }
    }
    let mut roots = Vec::new();
    let mut jointed = BTreeSet::new();
    let mut untyped: BTreeMap<UntypedReason, usize> = BTreeMap::new();
    for relation in &relations {
        ctx.charge_entities(1, "project Solid Edge assembly relation")?;
        let Some(reference) = relation.grounded else {
            if let Some(typed) = &relation.typed {
                if let Some(joint) = typed_joint(typed)? {
                    let id = joint_id(relation.record.object);
                    roots.push(cadmpeg_ir::design::refs::Member::Feature(id.clone()));
                    ir.design.features.push(Feature {
                        id,
                        name: None,
                        suppressed: None,
                        definition: FeatureDefinition {
                            operation: FeatureOperation::Joint(Box::new(joint)),
                            assembly: None,
                            refine: None,
                            fuzzy_tolerance: None,
                        },
                        placement: None,
                        component: None,
                        driven_by: None,
                        unstated: None,
                        native_ref: cadmpeg_ir::native::native_record_id(
                            relation.record.id.clone(),
                        ),
                    });
                    continue;
                }
                *untyped
                    .entry(UntypedReason::VerificationFailed(
                        "invalid connector geometry",
                    ))
                    .or_default() += 1;
                continue;
            }
            let reason = relation
                .untyped_reason
                .unwrap_or(UntypedReason::OtherKind(relation.record.kind));
            *untyped.entry(reason).or_default() += 1;
            continue;
        };
        let Some(placed) = placements.get(&reference) else {
            continue;
        };
        if disagree.contains(&reference) {
            continue;
        }
        if !jointed.insert(reference) {
            losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
                "relation object {:#x} grounds the occurrence object {reference:#x} again; it \
                 states no second grounded joint",
                relation.record.object
            )));
            continue;
        }
        if relation.mismatch {
            losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
                "the placement of relation object {:#x} differs from the placement of the \
                 occurrence object {reference:#x}; it states no grounded joint",
                relation.record.object
            )));
            continue;
        }
        let Some(frame) = placed.transform.or(relation.frame) else {
            losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
                "neither the occurrence object {reference:#x} nor its ground relation states a \
                 placement; it states no grounded joint"
            )));
            continue;
        };
        let joint = Joint {
            connectors: [
                ground_connector(frame, None)?,
                ground_connector(Transform::identity(), Some(placed.occurrence.clone()))?,
            ],
            kind: JointKind::Motion {
                motion: JointMotion::Rigid,
                axes: None,
                offset: JointOffset {
                    x: None,
                    y: None,
                    z: None,
                    angle: None,
                },
                limits: Vec::new(),
                drives: Vec::new(),
            },
            alignment: None,
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        };
        let id = joint_id(relation.record.object);
        roots.push(cadmpeg_ir::design::refs::Member::Feature(id.clone()));
        ir.design.features.push(Feature {
            id,
            name: None,
            suppressed: None,
            definition: FeatureDefinition {
                operation: FeatureOperation::Joint(Box::new(joint)),
                assembly: None,
                refine: None,
                fuzzy_tolerance: None,
            },
            placement: None,
            component: None,
            driven_by: None,
            unstated: None,
            native_ref: cadmpeg_ir::native::native_record_id(relation.record.id.clone()),
        });
    }
    if !roots.is_empty() {
        match cadmpeg_ir::design::ids::ContainerId::mint("solidedge:design:assembly-relations#0") {
            Ok(container) => {
                ir.design
                    .containers
                    .push(cadmpeg_ir::design::container::Container::Ordered {
                        id: container.clone(),
                        name: None,
                        kind: cadmpeg_ir::design::container::OrderedKind::Timeline,
                        members: roots,
                        folders: Vec::new(),
                        rollback: None,
                        placement: None,
                    });
                if let Some(scope) = ir
                    .design
                    .scopes
                    .iter_mut()
                    .find(|scope| &scope.definition == root)
                {
                    scope.roots.push(container);
                } else {
                    ir.design.scopes.push(DesignScope {
                        definition: root.clone(),
                        roots: vec![container],
                        unstated: None,
                        active_configuration: None,
                        active_arrangements: BTreeSet::new(),
                        occurrences: BTreeMap::new(),
                        current: Vec::new(),
                        unproduced: BTreeSet::new(),
                    });
                }
            }
            Err(reason) => losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
                "assembly relation container identity is invalid: {reason}"
            ))),
        }
    }
    let total_untyped: usize = untyped.values().sum();
    if total_untyped > 0 {
        let mut details = Vec::new();
        for (reason, count) in untyped {
            let label = match reason {
                UntypedReason::Suppressed => format!("{count} suppressed"),
                UntypedReason::UnreadControls => format!("{count} with unread control bytes"),
                UntypedReason::RefPlane => format!("{count} using a reference plane"),
                UntypedReason::NonZeroOffset => format!("{count} with non-zero offset"),
                UntypedReason::UnknownState => format!("{count} with unknown relation state"),
                UntypedReason::VerificationFailed(check) => {
                    format!("{count} failed geometric verification ({check})")
                }
                UntypedReason::OtherKind(kind) => format!("{count} {kind}"),
            };
            details.push(label);
        }
        losses.push(SolidEdgeLossCode::AssemblyRelationNotTyped.note(format!(
            "{total_untyped} placement relation(s) are kept as native records only: {}",
            details.join("; ")
        )));
    }
    if relations.is_empty() {
        return Ok(());
    }
    let namespace = ir.native.own_mut(token);
    namespace.set_arena_from(
        ctx,
        "assembly_relations",
        relations.into_iter().map(|relation| relation.record),
    )?;
    Ok(())
}

#[cfg(test)]
mod tests;
