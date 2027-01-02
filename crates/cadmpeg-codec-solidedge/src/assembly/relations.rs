// SPDX-License-Identifier: Apache-2.0
//! Assembly relations (`docs/formats/solidedge.md` §9.5 to §9.10): the ground,
//! planar, axial, tangent, angular, point and gear relations between occurrences.
//!
//! The `Constraints Collection Object` lists the relation objects. A ground
//! relation and the state word of the occurrence (§9.2) state the same fact:
//! where they disagree the state word holds and the document adds
//! `assembly.ground-disagrees`. The relation grounds an occurrence whose state
//! word is unknown, and places one whose placement does not read. A document
//! without a relation list holds no ground relation.
//!
//! Every relation becomes a record of the native arena `assembly_relations`
//! with its operand occurrences, the identifier of the pick object of each
//! operand, its local plane point and normal, its offset or angle, its flag
//! bits and its dimension object. Active planar relations (fixed offset as
//! `Coincident`, free offset as `Parallel`) and 56-byte or 64-byte axial
//! relations whose placed picks pass geometric verification emit typed joints
//! alongside their native records.
//! Relations that remain native-only add `assembly.relation-not-typed` once
//! with the reason counts (suppressed, failed geometric verification, non-zero
//! offset, reference-plane pick, unread controls, unknown state, or relation
//! kind). A relation that does not read, a relation list entry that does not
//! read and a constant word with another value add `assembly.relation-unread`.
//!
//! Stored lengths are metres and the native record states millimetres.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    AxisValue, Construction, PlaneValue, PostStep, Relation as ConstructionRelation,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
use cadmpeg_ir::design::ids::{ContainerId, FeatureId};
use cadmpeg_ir::design::ops::shared::{
    Alignment, Joint, JointConnector, JointKind, TangentContact,
};
use cadmpeg_ir::design::selection::{
    Anchor, OrderedSelection, PickContext, PickTarget, Picked, Witness,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::native::bytes::NativeBytes;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::reference::ReferenceRule;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::topology::{Sense, Unstated};
use cadmpeg_ir::transform::Transform;
use serde::Serialize;

use crate::collection;
use crate::layout::{
    assembly_angular, assembly_angular_operand, assembly_angular_three_picks, assembly_axial,
    assembly_axial_compact, assembly_axis_pick, assembly_center_plane, assembly_coordinate_system,
    assembly_gear, assembly_ground, assembly_planar, assembly_plane_pick, assembly_point,
    assembly_ref_plane_frame, assembly_ref_plane_prefix, assembly_rigid_set, assembly_tangent,
    old_constraint_entry, old_constraints_collection, references_collection,
};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use crate::slots::{unit_axes, unit_axis};
use crate::units::MM_PER_M;

type OperandGroup = (usize, Option<usize>, usize);

const COLLECTION_CLASS: &str = "Constraints Collection Object";
const PICK_CLASS: &str = "CLSID_JMembassy";
const REF_PLANE_CLASS: &str = "CLSID_JAsmRefPlane";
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

const ONE: u32 = 1;
/// Allowed values of the trailing word of the 56-byte axial relation (§9.7).
const AXIAL_COMPACT_TAILS: [u32; 3] = [0, 1, 3];
/// The `u32` word at offset 52 of a tangent relation (§9.7).
const TANGENT_TAIL: u32 = 4;
/// Offset of the `f64` clearance/offset in metres inside a tangent relation (§9.7).
const TANGENT_OFFSET: usize = 24;
/// Cylinder pick tag byte and radius-vector offset inside `CLSID_JMembassy` (§9.7).
const CYLINDER_TAG: u8 = 23;
const CYLINDER_RADIUS_VECTOR: usize = 71;
const CYLINDER_PICK_LEN: usize = 95;
/// Bit of a planar relation's flags that marks opposed plane normals (§9.7).
const OPPOSED_FLAG: u32 = 0x2;
/// Bit of a planar relation's flags that marks a free (floating) offset (§9.7).
const FREE_OFFSET_FLAG: u32 = 0x4;
/// High byte of a point relation's flags, the byte a range limit changes (§9.9).
const POINT_RANGE_BYTE: u32 = 0xFF00_0000;
const EPS_SAME_PLACEMENT: f64 = 1e-9;
/// Axis-pick tag bytes that carry both a local point and unit direction (§9.7).
const AXIS_TAGS: [u8; 2] = [3, 23];
const EPS_UNIT_VEC: f64 = 1e-4;
const EPS_PARALLEL_SINE: f64 = 1.414_178_206_592_083e-2;
const EPS_COINCIDENT_MM: f64 = 1e-3;
const EPS_ZERO_OFFSET_MM: f64 = 1e-6;

pub(super) struct Placed {
    pub(super) occurrence: OccurrenceId,
    /// The `CLSID_JSite` object identifier of the referenced document (§9.2).
    pub(super) site: u32,
    /// The placement of §9.2, or why it does not read.
    pub(super) transform: Result<Transform, String>,
    /// Whether the state word of §9.2 says the occurrence is grounded, or
    /// `None` where it states neither value.
    pub(super) grounded: Option<bool>,
}

pub(super) type Placements = BTreeMap<u32, Placed>;

#[derive(Default, Serialize)]
struct OperandRecord {
    #[serde(skip_serializing_if = "Option::is_none")]
    occurrence: Option<OccurrenceId>,
    reference: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pick: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plane: Option<PlaneRecord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    line: Option<crate::proxy::EdgeLine>,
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

fn stored_unit(direction: [f64; 3]) -> Option<UnitVector3> {
    unit_axis(direction.into(), EPS_UNIT_VEC)
}

const ASM_REF_PLANE_WORDS: [u32; 3] = [0x4101, 0x4001, 0x4000];
const ASM_REF_PLANE_NAME_UNITS_MAX: usize = 256;
const ASM_REF_PLANE_NAME_BYTES_MAX: usize = 2 * ASM_REF_PLANE_NAME_UNITS_MAX;
const PLANAR_CONTROLS_START: usize = assembly_planar::PICK_SECOND + 4;
const POINT_SHORT_LEN: usize = assembly_point::FLAGS + size_of::<u32>();

fn asm_ref_plane_pick(bytes: &[u8]) -> Option<PlaneRecord> {
    if bytes.len() < assembly_ref_plane_prefix::LEN {
        return None;
    }
    let (name, header_at) = crate::counted_span(bytes, assembly_ref_plane_prefix::NAME_COUNT, 2)?;
    if name.len() > ASM_REF_PLANE_NAME_BYTES_MAX {
        return None;
    }
    let frame = bytes.get(header_at..header_at.checked_add(assembly_ref_plane_frame::LEN)?)?;
    if frame.get(assembly_ref_plane_frame::HEADER..assembly_ref_plane_frame::POINT)?
        != assembly_ref_plane_frame::HEADER_VALUE
    {
        return None;
    }
    let point = vec3_at(frame, assembly_ref_plane_frame::POINT)?;
    let normal = vec3_at(frame, assembly_ref_plane_frame::NORMAL)?;
    let x_axis = vec3_at(frame, assembly_ref_plane_frame::X_AXIS)?;
    unit_axes(
        [normal, x_axis].map(Vector3::from),
        EPS_UNIT_VEC,
        EPS_UNIT_VEC,
    )?;
    Some(PlaneRecord {
        point: point.map(|value| value * MM_PER_M),
        normal,
    })
}

fn line_pick(bytes: &[u8]) -> Option<crate::proxy::EdgeLine> {
    let line = crate::proxy::edge_line(bytes)?;
    (line.start.is_finite() && line.length.is_finite()).then_some(line)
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

fn axis_pick(bytes: &[u8]) -> Option<LocalPick> {
    if bytes.len() < assembly_axis_pick::LEN
        || View::u16_le_at(bytes, assembly_axis_pick::MARKER)? != assembly_axis_pick::MARKER_VALUE
        || !AXIS_TAGS.contains(bytes.get(assembly_axis_pick::TAG)?)
    {
        return None;
    }
    let point = vec3_at(bytes, assembly_axis_pick::POINT)?;
    let direction = vec3_at(bytes, assembly_axis_pick::DIRECTION)?;
    let point = FinitePoint3::new(Point3::from(point.map(|value| value * MM_PER_M)))?;
    Some((point, stored_unit(direction)?))
}

fn cylinder_pick(bytes: &[u8]) -> Option<(LocalPick, f64)> {
    if bytes.len() < CYLINDER_PICK_LEN
        || View::u16_le_at(bytes, assembly_axis_pick::MARKER)? != assembly_axis_pick::MARKER_VALUE
        || *bytes.get(assembly_axis_pick::TAG)? != CYLINDER_TAG
    {
        return None;
    }
    let point = vec3_at(bytes, assembly_axis_pick::POINT)?;
    let direction = vec3_at(bytes, assembly_axis_pick::DIRECTION)?;
    let radius_vec = Vector3::from(vec3_at(bytes, CYLINDER_RADIUS_VECTOR)?);
    let axis = stored_unit(direction)?;
    let radius_dir = UnitVector3::normalized(radius_vec)?;
    if axis.as_raw().dot(*radius_dir.as_raw()).abs() > EPS_UNIT_VEC {
        return None;
    }
    let radius_mm = radius_vec.norm() * MM_PER_M;
    if !radius_mm.is_finite() || radius_mm <= EPS_COINCIDENT_MM {
        return None;
    }
    let point = FinitePoint3::new(Point3::from(point.map(|value| value * MM_PER_M)))?;
    Some(((point, axis), radius_mm))
}

type LocalPick = (FinitePoint3, UnitVector3);

enum TypedRelation {
    PlanarOnLine {
        plane_first: bool,
        occurrence: OccurrenceId,
        plane: LocalPick,
        line: LocalPick,
    },
    Planar {
        opposed: bool,
        offset_mm: Option<f64>,
        occurrences: [Option<OccurrenceId>; 2],
        planes: [LocalPick; 2],
    },
    PlanarParallel {
        opposed: bool,
        occurrences: [Option<OccurrenceId>; 2],
        planes: [LocalPick; 2],
    },
    Axial {
        occurrences: [OccurrenceId; 2],
        axes: [LocalPick; 2],
    },
    AxialDistance {
        occurrences: [OccurrenceId; 2],
        axes: [LocalPick; 2],
        distance_mm: f64,
    },
    TangentCylinder {
        occurrences: [OccurrenceId; 2],
        cylinders: [(LocalPick, f64); 2],
        contact: TangentContact,
    },
}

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
    occurrence: Option<OccurrenceId>,
    origin: FinitePoint3,
    direction: UnitVector3,
) -> OrderedSelection {
    let pick = Picked {
        context: occurrence.map(|occ| PickContext::Occurrence([occ].into_iter().collect())),
        witness: Some(Witness {
            point: Some(origin),
            direction: Some(direction),
            ..Witness::default()
        }),
        ..Picked::new(PickTarget::Native { within: None })
    };
    OrderedSelection::one(Anchor::Current, pick)
}

fn plane_connector(
    occurrence: Option<OccurrenceId>,
    origin: FinitePoint3,
    normal: UnitVector3,
) -> JointConnector {
    let resolved = PlaneValue {
        origin,
        normal,
        x_axis: ReferenceRule::SOLID_EDGE_PLANE.direction(normal),
    };
    if occurrence.is_none() {
        if let Some((entity, flipped)) = crate::reference_planes::principal_plane_of(&resolved) {
            let mut construction = Construction::on_pick(
                Some(ConstructionRelation::Coincident),
                OrderedSelection::one(
                    Anchor::Current,
                    Picked::new(PickTarget::Principal {
                        entity,
                        container: None,
                    }),
                ),
                Some(resolved),
            );
            if flipped {
                construction
                    .after
                    .push(PostStep::Flip(Dimension::Literal(true)));
            }
            return JointConnector::Plane(construction);
        }
    }
    JointConnector::Plane(Construction::on_pick(
        Some(ConstructionRelation::Coincident),
        pick_selection(occurrence, origin, normal),
        Some(resolved),
    ))
}

fn joint_id(object: u32) -> FeatureId {
    FeatureId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "design", "joint"),
        object,
    )
}

fn typed_joint(typed: &TypedRelation) -> Result<Joint, CodecError> {
    match typed {
        TypedRelation::PlanarOnLine {
            plane_first,
            occurrence,
            plane: (origin, normal),
            line: (start, direction),
        } => {
            let mut connectors = [
                plane_connector(Some(occurrence.clone()), *origin, *normal),
                axis_connector(None, *start, *direction),
            ];
            if !*plane_first {
                connectors.swap(0, 1);
            }
            Ok(Joint::new(
                connectors,
                JointKind::Coincident { offset: None },
            ))
        }
        TypedRelation::Planar {
            opposed,
            offset_mm,
            occurrences,
            planes,
        } => {
            let mut connectors = Vec::new();
            for (occurrence, &(origin, normal)) in occurrences.iter().zip(planes) {
                connectors.push(plane_connector(occurrence.clone(), origin, normal));
            }
            let [first, second] = connectors
                .try_into()
                .map_err(|_| CodecError::malformed("expected two planar connectors"))?;
            let offset = match offset_mm {
                Some(mm) => Some(Dimension::Literal(
                    Length::new(*mm).ok_or_else(|| CodecError::malformed("non-finite offset"))?,
                )),
                None => None,
            };
            Ok(Joint {
                alignment: Some(if *opposed {
                    Alignment::Opposed
                } else {
                    Alignment::Aligned
                }),
                ..Joint::new([first, second], JointKind::Coincident { offset })
            })
        }
        TypedRelation::PlanarParallel {
            opposed,
            occurrences,
            planes,
        } => {
            let mut connectors = Vec::new();
            for (occurrence, &(origin, normal)) in occurrences.iter().zip(planes) {
                connectors.push(plane_connector(occurrence.clone(), origin, normal));
            }
            let [first, second] = connectors
                .try_into()
                .map_err(|_| CodecError::malformed("expected two planar connectors"))?;
            Ok(Joint {
                alignment: Some(if *opposed {
                    Alignment::Opposed
                } else {
                    Alignment::Aligned
                }),
                ..Joint::new([first, second], JointKind::Parallel)
            })
        }
        TypedRelation::Axial { occurrences, axes } => Ok(Joint::new(
            axial_connectors(occurrences, axes)?,
            JointKind::Concentric,
        )),
        TypedRelation::AxialDistance {
            occurrences,
            axes,
            distance_mm,
        } => {
            let distance = Dimension::Literal(
                Length::new(*distance_mm)
                    .ok_or_else(|| CodecError::malformed("non-finite axial distance"))?,
            );
            Ok(Joint::new(
                axial_connectors(occurrences, axes)?,
                JointKind::Distance {
                    distance: Some(distance),
                    limits: None,
                },
            ))
        }
        TypedRelation::TangentCylinder {
            occurrences,
            cylinders,
            contact,
        } => {
            let mut connectors = Vec::new();
            for (occurrence, &((origin, axis), radius_mm)) in occurrences.iter().zip(cylinders) {
                let ref_dir = ReferenceRule::SOLID_EDGE_PLANE.direction(axis);
                let surface = CylinderSurface::try_new(
                    origin.get(),
                    *axis.as_raw(),
                    *ref_dir.as_raw(),
                    radius_mm,
                )
                .map_err(CodecError::malformed)?;
                let pick = Picked {
                    context: Some(PickContext::Occurrence(
                        [occurrence.clone()].into_iter().collect(),
                    )),
                    witness: Some(Witness {
                        point: Some(origin),
                        direction: Some(axis),
                        surface: Some(InlineSurface::Cylinder(surface)),
                        ..Witness::default()
                    }),
                    ..Picked::new(PickTarget::Native { within: None })
                };
                connectors.push(JointConnector::Entity(OrderedSelection::one(
                    Anchor::Current,
                    pick,
                )));
            }
            let connectors: [JointConnector; 2] = connectors
                .try_into()
                .map_err(|_| CodecError::malformed("expected two cylinder connectors"))?;
            Ok(Joint::new(
                connectors,
                JointKind::Tangent {
                    contact: Some(*contact),
                },
            ))
        }
    }
}

fn axial_connectors(
    occurrences: &[OccurrenceId],
    axes: &[LocalPick],
) -> Result<[JointConnector; 2], CodecError> {
    let mut connectors = Vec::new();
    for (occurrence, &(origin, direction)) in occurrences.iter().zip(axes) {
        connectors.push(axis_connector(Some(occurrence.clone()), origin, direction));
    }
    connectors
        .try_into()
        .map_err(|_| CodecError::malformed("expected two axial connectors"))
}

fn axis_connector(
    occurrence: Option<OccurrenceId>,
    origin: FinitePoint3,
    direction: UnitVector3,
) -> JointConnector {
    JointConnector::Axis(Construction::on_pick(
        Some(ConstructionRelation::Coincident),
        pick_selection(occurrence, origin, direction),
        Some(AxisValue { origin, direction }),
    ))
}

fn placed_pick(
    placements: &Placements,
    operand: &OperandRecord,
    (point, direction): LocalPick,
) -> Result<(Point3, UnitVector3), &'static str> {
    if operand.reference == 0 && operand.occurrence.is_none() {
        return Ok((point.get(), direction));
    }
    let transform = placements
        .get(&operand.reference)
        .and_then(|placed| placed.transform.as_ref().ok().copied())
        .ok_or("missing occurrence placement")?;
    transform
        .apply_point(point.get())
        .zip(transform.apply_vector(*direction.as_raw()))
        .and_then(|(point, direction)| {
            Some((point.get(), UnitVector3::normalized(direction.get())?))
        })
        .ok_or("non-finite placed pick")
}

fn verify_planar(
    placements: &Placements,
    operands: &[OperandRecord],
    opposed: bool,
    offset_mm: f64,
    free_offset: bool,
) -> Result<TypedRelation, &'static str> {
    let [first, second] = operands else {
        return Err("operand count is not two");
    };
    if first.occurrence.is_none() && second.occurrence.is_none() {
        return Err("missing occurrence");
    }
    for op in [first, second] {
        if op.occurrence.is_none() && op.reference != 0 {
            return Err("missing occurrence");
        }
    }
    if let Some(line) = &second.line {
        return verify_planar_on_line(placements, first, line, true, offset_mm, free_offset);
    }
    if let Some(line) = &first.line {
        return verify_planar_on_line(placements, second, line, false, offset_mm, free_offset);
    }
    let (Some(p1), Some(p2)) = (&first.plane, &second.plane) else {
        return Err("unreadable plane pick");
    };
    let local = |plane: &PlaneRecord| {
        let normal = stored_unit(plane.normal).ok_or("non-unit plane normal")?;
        let point = FinitePoint3::new(Point3::from(plane.point)).ok_or("non-finite placed pick")?;
        Ok::<_, &'static str>((point, normal))
    };
    let planes = [local(p1)?, local(p2)?];
    let placed1 = placed_pick(placements, first, planes[0])?;
    let placed2 = placed_pick(placements, second, planes[1])?;
    let stated = if opposed {
        Sense::Reversed
    } else {
        Sense::Forward
    };
    let (_, distance) = parallel::planes(placed1, placed2, EPS_PARALLEL_SINE)
        .filter(|(sense, _)| *sense == stated)
        .ok_or("plane normal sense mismatch")?;
    if free_offset {
        return Ok(TypedRelation::PlanarParallel {
            opposed,
            occurrences: [first.occurrence.clone(), second.occurrence.clone()],
            planes,
        });
    }
    if (distance - offset_mm).abs() > EPS_COINCIDENT_MM {
        return Err(if offset_mm.abs() <= EPS_ZERO_OFFSET_MM {
            "non-coplanar planes"
        } else {
            "plane offset mismatch"
        });
    }
    let typed_offset = (offset_mm.abs() > EPS_ZERO_OFFSET_MM).then_some(offset_mm);
    Ok(TypedRelation::Planar {
        opposed,
        offset_mm: typed_offset,
        occurrences: [first.occurrence.clone(), second.occurrence.clone()],
        planes,
    })
}

fn verify_planar_on_line(
    placements: &Placements,
    operand: &OperandRecord,
    line: &crate::proxy::EdgeLine,
    plane_first: bool,
    offset_mm: f64,
    free_offset: bool,
) -> Result<TypedRelation, &'static str> {
    if free_offset || offset_mm.abs() > EPS_ZERO_OFFSET_MM {
        return Err("plane-on-line offset is not fixed zero");
    }
    let occurrence = operand.occurrence.clone().ok_or("missing occurrence")?;
    let plane = operand.plane.as_ref().ok_or("unreadable plane pick")?;
    let normal = stored_unit(plane.normal).ok_or("non-unit plane normal")?;
    let point = FinitePoint3::new(Point3::from(plane.point)).ok_or("non-finite placed pick")?;
    let local = (point, normal);
    let (point, normal) = placed_pick(placements, operand, local)?;
    let direction = unit_axis(line.direction, EPS_UNIT_VEC).ok_or("non-unit line direction")?;
    if normal.as_raw().dot(*direction.as_raw()).abs() > EPS_PARALLEL_SINE {
        return Err("line direction is not in plane");
    }
    let start = FinitePoint3::new(Point3::new(line.start.x, line.start.y, line.start.z))
        .ok_or("non-finite line start")?;
    let distance = start.get().vector_from(point).dot(*normal.as_raw());
    if !distance.is_finite() || (distance - offset_mm).abs() > EPS_COINCIDENT_MM {
        return Err("line is not on plane");
    }
    Ok(TypedRelation::PlanarOnLine {
        plane_first,
        occurrence,
        plane: local,
        line: (start, direction),
    })
}

fn verify_axial(
    cluster: &Cluster<'_>,
    placements: &Placements,
    operands: &[OperandRecord],
    offset_mm: f64,
) -> Result<TypedRelation, &'static str> {
    let [first, second] = operands else {
        return Err("operand count is not two");
    };
    let (Some(occ1), Some(occ2)) = (&first.occurrence, &second.occurrence) else {
        return Err("missing occurrence");
    };
    let local = |operand: &OperandRecord| {
        operand
            .pick
            .and_then(|id| cluster.object(id))
            .and_then(|object| axis_pick(object.bytes))
            .ok_or("unreadable axis pick")
    };
    let axes = [local(first)?, local(second)?];
    let placed1 = placed_pick(placements, first, axes[0])?;
    let placed2 = placed_pick(placements, second, axes[1])?;
    let (_, distance) =
        parallel::lines(placed1, placed2, EPS_PARALLEL_SINE).ok_or("non-parallel axes")?;
    if offset_mm.abs() <= EPS_ZERO_OFFSET_MM {
        if distance > EPS_COINCIDENT_MM {
            return Err("non-collinear axes");
        }
        Ok(TypedRelation::Axial {
            occurrences: [occ1.clone(), occ2.clone()],
            axes,
        })
    } else {
        if (distance - offset_mm).abs() > EPS_COINCIDENT_MM {
            return Err("axial offset mismatch");
        }
        Ok(TypedRelation::AxialDistance {
            occurrences: [occ1.clone(), occ2.clone()],
            axes,
            distance_mm: offset_mm,
        })
    }
}

fn verify_tangent(
    cluster: &Cluster<'_>,
    placements: &Placements,
    operands: &[OperandRecord],
) -> Result<TypedRelation, &'static str> {
    let [first, second] = operands else {
        return Err("operand count is not two");
    };
    let (Some(occ1), Some(occ2)) = (&first.occurrence, &second.occurrence) else {
        return Err("missing occurrence");
    };
    let local = |operand: &OperandRecord| {
        operand
            .pick
            .and_then(|id| cluster.object(id))
            .and_then(|object| cylinder_pick(object.bytes))
            .ok_or("unreadable cylinder pick")
    };
    let cylinders = [local(first)?, local(second)?];
    let placed1 = placed_pick(placements, first, cylinders[0].0)?;
    let placed2 = placed_pick(placements, second, cylinders[1].0)?;
    let (_, distance) =
        parallel::lines(placed1, placed2, EPS_PARALLEL_SINE).ok_or("non-parallel axes")?;
    let r1 = cylinders[0].1;
    let r2 = cylinders[1].1;
    let contact = if (distance - (r1 + r2)).abs() <= EPS_COINCIDENT_MM {
        TangentContact::Outside
    } else if (r1 - r2).abs() > EPS_COINCIDENT_MM
        && (distance - (r1 - r2).abs()).abs() <= EPS_COINCIDENT_MM
    {
        TangentContact::Inside
    } else {
        return Err("non-tangent cylinders");
    };
    Ok(TypedRelation::TangentCylinder {
        occurrences: [occ1.clone(), occ2.clone()],
        cylinders,
        contact,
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

struct Relation {
    record: RelationRecord,
    grounded: Option<u32>,
    frame: Option<Transform>,
    typed: Option<TypedRelation>,
    untyped_reason: Option<UntypedReason>,
    mismatch: bool,
    notes: Vec<String>,
}

fn relation_id(object: u32) -> String {
    format!("solidedge:assembly:relation#{object}")
}

fn word(bytes: &[u8], at: usize) -> Result<u32, String> {
    View::u32_le_at(bytes, at).ok_or_else(|| format!("the word at offset {at} is unreadable"))
}

fn real(bytes: &[u8], at: usize) -> Result<f64, String> {
    View::f64_le_at(bytes, at)
        .filter(|value| value.is_finite())
        .ok_or_else(|| format!("the real at offset {at} is not finite"))
}

fn expect_word(bytes: &[u8], at: usize, want: u32, notes: &mut Vec<String>) -> Result<(), String> {
    let found = word(bytes, at)?;
    if found != want {
        notes.push(format!(
            "the constant word at offset {at} is {found:#x}, not {want:#x}"
        ));
    }
    Ok(())
}

/// The relations of the relation list (§9.5). Form 1 has entries of its own and
/// form 2 has none; the other forms are the entries of an occurrence list.
fn listing(cluster: &Cluster<'_>, types: &TypeTable, losses: &mut Vec<LossNote>) -> Vec<u32> {
    let Some(object) = cluster
        .objects()
        .find(|object| types.class_name(object.form, object.flags) == Some(COLLECTION_CLASS))
    else {
        return Vec::new();
    };
    let bytes = object.bytes;
    if bytes.get(references_collection::FORM) == Some(&collection::FORM_EMPTY) {
        return Vec::new();
    }
    if View::u32_le_at(bytes, references_collection::COUNT).is_none() {
        losses.push(
            SolidEdgeLossCode::AssemblyRelationUnread
                .note("the relation list states no count; the relations are not transferred"),
        );
        return Vec::new();
    }
    let found = collection::listing(bytes);
    let ids: Vec<u32> = if bytes.get(references_collection::FORM) == Some(&1) {
        let (rows, _) = bytes
            .get(old_constraints_collection::LEN..)
            .unwrap_or_default()
            .as_chunks::<{ old_constraint_entry::LEN }>();
        let rows = rows.iter().take(found.declared);
        let controls: BTreeSet<Option<u32>> = rows
            .clone()
            .map(|row| View::u32_le_at(row, old_constraint_entry::CONTROL))
            .collect();
        losses.push(SolidEdgeLossCode::AssemblyOldListAssumed.note(format!(
            "collection form 1 is read with a four-byte control after the count and eight-byte \
             entries; the second words {controls:?} are not interpreted"
        )));
        rows.filter_map(|row| View::u32_le_at(row, old_constraint_entry::OBJECT))
            .collect()
    } else {
        if let Some(form) = found.assumed_form {
            losses.push(SolidEdgeLossCode::AssemblyOldListAssumed.note(format!(
                "collection form {form} is unknown; the list is read as form 3"
            )));
        }
        found.entries.iter().map(|entry| entry.object).collect()
    };
    if ids.len() < found.declared {
        losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
            "the relation list states {} relation(s) and {} entries read; the others are not \
             transferred",
            found.declared,
            ids.len()
        )));
    }
    ids
}

fn operand(placements: &Placements, id: u32) -> Result<&Placed, String> {
    placements
        .get(&id)
        .ok_or_else(|| format!("the object {id:#x} is not an occurrence of the document"))
}

fn pick(cluster: &Cluster<'_>, types: &TypeTable, id: u32) -> Result<u32, String> {
    let object = cluster
        .object(id)
        .ok_or_else(|| format!("the pick object {id:#x} is not in the cluster"))?;
    if same_class(types.class_name(object.form, object.flags), PICK_CLASS)
        || same_class(types.class_name(object.form, object.flags), REF_PLANE_CLASS)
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
        ..OperandRecord::default()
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
    let frame = crate::placement::rigid(crate::placement::stored_matrix(
        bytes,
        assembly_ground::ROTATION,
        assembly_ground::TRANSLATION,
        assembly_ground::UNIT,
    )?);
    let mismatch = placed.transform.as_ref().is_ok_and(|transform| {
        !frame.is_some_and(|frame| {
            transform.agrees_with(frame, EPS_SAME_PLACEMENT, EPS_SAME_PLACEMENT)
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

fn pair(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    placements: &Placements,
    bytes: &[u8],
    allow_assembly_line: bool,
) -> Result<Vec<OperandRecord>, String> {
    let mut operands = Vec::new();
    for (reference_at, pick_at) in [
        (assembly_planar::OPERAND_FIRST, assembly_planar::PICK_FIRST),
        (
            assembly_planar::OPERAND_SECOND,
            assembly_planar::PICK_SECOND,
        ),
    ] {
        let reference = word(bytes, reference_at)?;
        let id = word(bytes, pick_at)?;
        let object = cluster.object(id);
        let class = object
            .as_ref()
            .and_then(|object| types.class_name(object.form, object.flags));
        if allow_assembly_line && reference == 0 && same_class(class, crate::proxy::PROXY_CLASS) {
            operands.push(OperandRecord {
                reference,
                pick: Some(id),
                line: object.and_then(|object| line_pick(object.bytes)),
                ..OperandRecord::default()
            });
            continue;
        }
        let id = pick(cluster, types, id)?;
        let mut operand = if reference == 0 && same_class(class, REF_PLANE_CLASS) {
            OperandRecord {
                reference,
                pick: Some(id),
                ..OperandRecord::default()
            }
        } else {
            operand_record(placements, reference, Some(id))?
        };
        operand.plane = object.and_then(|object| {
            if same_class(class, REF_PLANE_CLASS) {
                asm_ref_plane_pick(object.bytes)
            } else {
                plane_pick(object.bytes)
            }
        });
        operands.push(operand);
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
        record.operands = pair(cluster, types, placements, bytes, false)?;
        record.unread_controls = Some(NativeBytes::new(
            bytes
                .get(PLANAR_CONTROLS_START..)
                .ok_or("truncated planar controls")?
                .to_vec(),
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
                    let offset = slot
                        .checked_mul(4)
                        .ok_or_else(|| "operand slot offset overflow".to_owned())?;
                    let picked = picks
                        .map(|at| {
                            let pick_at = at
                                .checked_add(offset)
                                .ok_or_else(|| "pick slot offset overflow".to_owned())?;
                            pick(cluster, types, word(bytes, pick_at)?)
                        })
                        .transpose()?;
                    let reference_at = references
                        .checked_add(offset)
                        .ok_or_else(|| "reference slot offset overflow".to_owned())?;
                    record.operands.push(operand_record(
                        placements,
                        word(bytes, reference_at)?,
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
            if bytes.len() != POINT_SHORT_LEN {
                check_len(bytes, assembly_point::LEN, "point relation")?;
            }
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
                u32::from(
                    *bytes
                        .get(assembly_point::SELECTOR_FIRST)
                        .ok_or("truncated point selector")?,
                ),
                u32::from(
                    *bytes
                        .get(assembly_point::SELECTOR_SECOND)
                        .ok_or("truncated point selector")?,
                ),
            ]);
            record.suppressed = relation_suppressed(bytes, assembly_point::STATE, &mut notes)?;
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
            record.operands = pair(cluster, types, placements, bytes, false)?;
            let ids = [
                word(bytes, assembly_gear::RATIO_FIRST)?,
                word(bytes, assembly_gear::RATIO_SECOND)?,
            ];
            record.ratio_objects = Some(ids);
            let values = ids.map(|id| {
                crate::slots::scalar_value(
                    cluster,
                    types,
                    id,
                    "ratio",
                    crate::slots::ScalarSlot::Double,
                )
            });
            record.ratio_values = Some(values.map(Result::ok));
            expect_word(bytes, assembly_gear::ONE, ONE, &mut notes)?;
            record.flags = Some(word(bytes, assembly_gear::FLAGS)?);
            record.mode = Some(u32::from(
                *bytes
                    .get(assembly_gear::MODE)
                    .ok_or("truncated gear mode")?,
            ));
        }
        PLANAR_CLASS => {
            check_len(bytes, assembly_planar::LEN, "planar relation")?;
            record.operands = pair(cluster, types, placements, bytes, true)?;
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
            } else if record
                .operands
                .iter()
                .any(|op| op.reference == 0 && op.plane.is_none() && op.line.is_none())
            {
                untyped_reason = Some(UntypedReason::RefPlane);
            } else if record.suppressed.is_none() {
                untyped_reason = Some(UntypedReason::UnknownState);
            } else {
                let free_offset = flags & FREE_OFFSET_FLAG != 0;
                match verify_planar(
                    placements,
                    &record.operands,
                    opposed,
                    offset_mm,
                    free_offset,
                ) {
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
            record.operands = pair(cluster, types, placements, bytes, false)?;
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
            } else if offset_mm < -EPS_ZERO_OFFSET_MM {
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
            record.operands = pair(cluster, types, placements, bytes, false)?;
            record.kind = "tangent";
            let offset_mm = real(bytes, TANGENT_OFFSET)? * MM_PER_M;
            record.offset = Some(offset_mm);
            record.suppressed = relation_suppressed(bytes, assembly_tangent::ONE, &mut notes)?;
            record.flags = Some(word(bytes, assembly_tangent::FLAGS)?);
            record.dimension = Some(word(bytes, assembly_tangent::DIMENSION)?);
            expect_word(bytes, assembly_tangent::TAIL, TANGENT_TAIL, &mut notes)?;
            if record.suppressed == Some(true) {
                untyped_reason = Some(UntypedReason::Suppressed);
            } else if record.operands.iter().any(|op| op.reference == 0) {
                untyped_reason = Some(UntypedReason::RefPlane);
            } else if record.suppressed.is_none() {
                untyped_reason = Some(UntypedReason::UnknownState);
            } else if offset_mm.abs() > EPS_ZERO_OFFSET_MM {
                untyped_reason = Some(UntypedReason::NonZeroOffset);
            } else {
                match verify_tangent(cluster, placements, &record.operands) {
                    Ok(verified) => typed = Some(verified),
                    Err(reason) => untyped_reason = Some(UntypedReason::VerificationFailed(reason)),
                }
            }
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

fn angular_operand(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    placements: &Placements,
    reference: u32,
    picked: u32,
    notes: &mut Vec<String>,
) -> Result<OperandRecord, String> {
    let mut operand = operand_record(placements, reference, Some(picked))?;
    match pick(cluster, types, picked) {
        Ok(id) => {
            operand.plane = cluster
                .object(id)
                .and_then(|object| plane_pick(object.bytes));
        }
        Err(reason) => notes.push(reason),
    }
    Ok(operand)
}

fn angular_repeated_references(bytes: &[u8]) -> bool {
    [
        assembly_angular::FIRST_GROUP,
        assembly_angular::SECOND_GROUP,
    ]
    .into_iter()
    .all(|at| {
        let reference = at
            .checked_add(assembly_angular_operand::REFERENCE)
            .and_then(|pos| View::u32_le_at(bytes, pos));
        let again = at
            .checked_add(assembly_angular_operand::REFERENCE_AGAIN)
            .and_then(|pos| View::u32_le_at(bytes, pos));
        let tag = at
            .checked_add(assembly_angular_operand::TAG)
            .and_then(|pos| bytes.get(pos));
        reference.is_some() && reference == again && matches!(tag, Some(2 | 3))
    })
}

fn angular_group(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    placements: &Placements,
    bytes: &[u8],
    at: usize,
    notes: &mut Vec<String>,
) -> Result<OperandRecord, String> {
    let offset = |delta: usize| {
        at.checked_add(delta)
            .ok_or_else(|| "angular operand offset overflow".to_owned())
    };
    let reference = word(bytes, offset(assembly_angular_operand::REFERENCE)?)?;
    let again = word(bytes, offset(assembly_angular_operand::REFERENCE_AGAIN)?)?;
    if again != reference {
        return Err("an operand group names two different occurrences".into());
    }
    let tag = bytes.get(offset(assembly_angular_operand::TAG)?).copied();
    if !matches!(tag, Some(2 | 3)) {
        return Err("an operand group lacks its tag byte".into());
    }
    let mut operand = angular_operand(
        cluster,
        types,
        placements,
        reference,
        word(bytes, offset(assembly_angular_operand::PICK)?)?,
        notes,
    )?;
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
    let mut record = RelationRecord {
        id: relation_id(object.id),
        kind: "angular",
        object: object.id,
        ..RelationRecord::default()
    };
    if angular_repeated_references(bytes) {
        check_len(bytes, assembly_angular::LEN, "angular relation")?;
        for at in [
            assembly_angular::FIRST_GROUP,
            assembly_angular::SECOND_GROUP,
        ] {
            record.operands.push(angular_group(
                cluster, types, placements, bytes, at, &mut notes,
            )?);
        }
    } else {
        if bytes.len() != assembly_angular_three_picks::LEN {
            check_len(bytes, assembly_angular::LEN, "three-pick angular relation")?;
        }
        for (reference, picked) in [
            (
                assembly_angular_three_picks::OPERAND_FIRST,
                assembly_angular_three_picks::PICK_FIRST,
            ),
            (
                assembly_angular_three_picks::OPERAND_SECOND,
                assembly_angular_three_picks::PICK_SECOND,
            ),
        ] {
            record.operands.push(angular_operand(
                cluster,
                types,
                placements,
                word(bytes, reference)?,
                word(bytes, picked)?,
                &mut notes,
            )?);
        }
        let controls = bytes
            .get(assembly_angular_three_picks::DIRECTION_FIRST..assembly_angular_three_picks::ANGLE)
            .ok_or_else(|| "the angular relation is too short".to_owned())?;
        record.unread_controls = Some(NativeBytes::new(controls.to_vec()));
        expect_word(
            bytes,
            assembly_angular_three_picks::ZERO,
            assembly_angular_three_picks::ZERO_VALUE,
            &mut notes,
        )?;
        for (at, want) in [
            (
                assembly_angular_three_picks::DIRECTION_FIRST,
                assembly_angular_three_picks::DIRECTION_FIRST_VALUE,
            ),
            (
                assembly_angular_three_picks::DIRECTION_SECOND,
                assembly_angular_three_picks::DIRECTION_SECOND_VALUE,
            ),
        ] {
            if let Some(&actual) = bytes.get(at) {
                if actual != want {
                    notes.push(format!(
                        "the control byte at offset {at} is {actual:#x}, not {want:#x}"
                    ));
                }
            }
        }
    }
    let suppressed = relation_suppressed(bytes, assembly_angular::ONE, &mut notes)?;
    Ok(Relation {
        record: RelationRecord {
            angle: Some(real(bytes, assembly_angular::ANGLE)?),
            flags: Some(word(bytes, assembly_angular::FLAGS)?),
            dimension: if bytes.len() == assembly_angular::LEN {
                Some(word(bytes, assembly_angular::DIMENSION)?)
            } else {
                None
            },
            suppressed,
            ..record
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

pub(super) fn project(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    (cluster, types): (&Cluster<'_>, &TypeTable),
    (placements, mirrored_copies): (&Placements, &BTreeSet<u32>),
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
                    let Some(object) = operand.pick.and_then(|id| cluster.object(id)) else {
                        continue;
                    };
                    if !same_class(types.class_name(object.form, object.flags), REF_PLANE_CLASS) {
                        continue;
                    }
                    if operand.plane.is_none() {
                        losses.push(SolidEdgeLossCode::AssemblyRefPlanePickAssumed.note(
                            "JAsmRefPlane is read as a reference-plane pick; a zero occurrence reference selects the assembly frame; plane geometry is unread",
                        ));
                    } else if let Some(word) =
                        View::u32_le_at(object.bytes, assembly_ref_plane_prefix::WORD)
                    {
                        if !ASM_REF_PLANE_WORDS.contains(&word) {
                            losses.push(SolidEdgeLossCode::AssemblyRefPlaneWordAssumed.note(format!(
                                "JAsmRefPlane word {word:#x} is assumed to use the counted name and orthogonal plane frame"
                            )));
                        }
                    }
                }
                if relation.record.unread_controls.is_some() {
                    if relation.record.kind == "angular" {
                        losses.push(SolidEdgeLossCode::AssemblyAngularThirdPickAssumed.note(format!(
                            "angular relation object {id:#x}: the third pick is assumed to supply the measurement reference; the third pick and both control bytes are kept without interpretation"
                        )));
                    } else {
                        losses.push(SolidEdgeLossCode::AssemblyOldRelationPrefixAssumed.note(format!(
                            "relation object {id:#x}: the four operand and pick slots use the current prefix; control bytes are kept without interpretation"
                        )));
                    }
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
    let mut frames = BTreeMap::new();
    let mut joints = Vec::new();
    let mut untyped: BTreeMap<UntypedReason, usize> = BTreeMap::new();
    for relation in &relations {
        ctx.charge_entities(1, "project Solid Edge assembly relation")?;
        let Some(reference) = relation.grounded else {
            if let Some(typed) = &relation.typed {
                joints.push(Feature {
                    suppressed: relation.record.suppressed.map(Dimension::Literal),
                    native_ref: cadmpeg_ir::native::native_record_id(relation.record.id.clone()),
                    ..Feature::new(
                        joint_id(relation.record.object),
                        FeatureDefinition::new(FeatureOperation::Joint(Box::new(typed_joint(
                            typed,
                        )?))),
                    )
                });
                continue;
            }
            let reason = relation
                .untyped_reason
                .unwrap_or(UntypedReason::OtherKind(relation.record.kind));
            let count = untyped.entry(reason).or_default();
            *count = count
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("untyped assembly relation count overflow"))?;
            continue;
        };
        if frames.contains_key(&reference) {
            losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
                "relation object {:#x} grounds the occurrence object {reference:#x} again; the \
                 occurrence uses the first ground relation",
                relation.record.object
            )));
            continue;
        }
        if relation.mismatch {
            losses.push(SolidEdgeLossCode::AssemblyRelationUnread.note(format!(
                "the placement of relation object {:#x} differs from the placement of the \
                 occurrence object {reference:#x}; the occurrence keeps its own placement",
                relation.record.object
            )));
        }
        frames.insert(reference, relation.frame);
    }
    for (reference, placed) in placements {
        let frame = frames.get(reference);
        match (placed.grounded, frame.is_some()) {
            (Some(true), true) | (Some(false), false) => {}
            (Some(true), false) if mirrored_copies.contains(reference) => {}
            (Some(grounded), listed) => {
                losses.push(SolidEdgeLossCode::AssemblyGroundDisagrees.note(format!(
                    "occurrence object {reference:#x} {} ground relation and its state word says \
                     it is {}grounded; the state word holds",
                    if listed { "has a" } else { "has no" },
                    if grounded { "" } else { "not " },
                )));
            }
            (None, true) => {
                if let Some(design) = ir
                    .design
                    .scopes
                    .iter_mut()
                    .find(|scope| scope.definition == *root)
                    .and_then(|scope| scope.occurrences.get_mut(&placed.occurrence))
                {
                    design.grounded = Some(true);
                }
                losses.push(SolidEdgeLossCode::AssemblyGroundingUnread.note(format!(
                    "occurrence object {reference:#x} has an unknown grounding state; its ground \
                     relation grounds it"
                )));
            }
            (None, false) => {
                losses.push(SolidEdgeLossCode::AssemblyGroundingUnread.note(format!(
                    "occurrence object {reference:#x} has an unknown grounding state; grounding \
                     is not transferred"
                )));
                ir.scope_entry(root).unstated = Some(Unstated::Members);
            }
        }
        let Err(reason) = &placed.transform else {
            continue;
        };
        let transform = frame.copied().flatten();
        if let Some(occurrence) = ir
            .model
            .occurrences
            .iter_mut()
            .find(|occurrence| occurrence.id == placed.occurrence)
        {
            occurrence.transform = transform;
        }
        losses.push(SolidEdgeLossCode::AssemblyOccurrenceUnread.note(format!(
            "the placement of occurrence object {reference:#x} does not read: {reason}; {}",
            if transform.is_some() {
                "the occurrence takes the placement of its ground relation"
            } else {
                "the occurrence states no placement"
            }
        )));
    }
    if !joints.is_empty() {
        let group = ContainerId::from(cadmpeg_ir::ids::Identity::compose(
            &cadmpeg_ir::identity_namespace!("solidedge", "design", "assembly-relations"),
            0,
        ));
        ir.add_scope_group(root, group, joints);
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
