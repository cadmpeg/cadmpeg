// SPDX-License-Identifier: Apache-2.0
//! The operations of user datums: a reference plane, axis, point or
//! coordinate system is a construction that resolves to the geometry its
//! object stores, and an offset plane is offset from its reference by its
//! distance. An operand that the decoder does not read is an unread input.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::{
    kinds, AnyConstruction, AxisValue, Construction, ConstructionInput, ConstructionKind,
    FrameValue, InputReference, InputRole, PlaneValue, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeOwner, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

use super::super::read::Read;
use super::super::typed::{listed, named};
use super::sizes::ANGLE;
use super::Reader;
use crate::classification::{classify, FeatureClass};
use crate::history::project::neutral_feature_id;
use crate::loss::SldprtLossCode;
use crate::records;
use crate::resolved_features::datums::{
    same_plane, AxesFrame, Axis, Offset, OffsetReference, Plane, PlaneFace, PlaneFaceIdentity,
    PlaneFrame,
};

/// A datum's id and its name where it has one.
type Named = (FeatureId, Option<String>);

/// The datums that state less than their source, or an assumed value.
#[derive(Default)]
pub(super) struct Losses {
    /// The datums whose record states no geometry that the decoder reads.
    pub(super) unread: Vec<Named>,
    /// The planes whose origin and x axis the decoder constructs.
    constructed_axis: Vec<Named>,
    /// The planes with an angular `D1` whose x axis is their angular frame's
    /// u-axis.
    angled_axis: Vec<Named>,
    /// The offset planes whose support face the solid does not hold.
    support_assumed: Vec<Named>,
}

impl Losses {
    pub(super) fn notes(&self) -> Vec<LossNote> {
        [
            (
                SldprtLossCode::DesignDatumUnresolved,
                "user datums state neither what they follow nor their geometry: the decoder \
                 reads neither from their records",
                &self.unread,
            ),
            (
                SldprtLossCode::DesignDatumPlaneAxisConstructed,
                "reference planes state an origin and x axis the decoder constructs from their \
                 mid-plane constraint",
                &self.constructed_axis,
            ),
            (
                SldprtLossCode::DesignDatumPlaneAxisAngled,
                "reference planes with an angular D1 take the u-axis of their angular frame as \
                 their x axis; offset planes on them can store another u-axis for it",
                &self.angled_axis,
            ),
            (
                SldprtLossCode::DesignDatumSupportAssumed,
                "offset planes take as their support the face that their object names; the \
                 solid holds no face of that identity to confirm it",
                &self.support_assumed,
            ),
        ]
        .into_iter()
        .filter(|(_, _, datums)| !datums.is_empty())
        .map(|(code, text, datums)| {
            code.note(format!(
                "{} {text}: {}",
                datums.len(),
                listed(
                    datums
                        .iter()
                        .map(|(feature, name)| named(feature, name.as_deref()))
                ),
            ))
        })
        .collect()
    }
}

/// The datum that the record states.
pub(super) fn read(mut reader: Reader<'_>) -> Option<FeatureOperation> {
    let (record, read) = (reader.record, reader.context.read);
    let mut element = element(record, read)?;
    if let Some(owner) = read
        .datums
        .planes
        .get(&record.id)
        .and_then(|plane| plane.face_owner.as_ref())
        .and_then(|owner| reader.context.features.get(owner))
    {
        if reader
            .context
            .order
            .get(owner)
            .zip(reader.context.order.get(&reader.feature.id))
            .is_some_and(|(owner, feature)| owner < feature)
        {
            bind_face_owner(&mut element, owner);
        }
    }
    let angled = reader.holds("D1", &ANGLE);
    let datum = || (reader.feature.id.clone(), reader.feature.name.clone());
    let losses = &mut reader.out.datums;
    let silent = states_nothing(&element);
    if silent {
        losses.unread.push(datum());
    }
    if let Some(plane) = read
        .datums
        .planes
        .get(&record.id)
        .filter(|plane| plane.frame.is_some() && !read.datums.offsets.contains_key(&record.id))
    {
        if plane.constructed {
            losses.constructed_axis.push(datum());
        } else if angled {
            losses.angled_axis.push(datum());
        }
    }
    if let (DatumElement::Plane(plane), true) =
        (&mut element, read.datums.offsets.contains_key(&record.id))
    {
        let placed = plane.resolved.clone();
        for input in &mut plane.inputs {
            if let Some(InputReference::Picks(reference)) = &mut input.reference {
                if reference.picks == Picks::Unread {
                    let distance = match &input.value {
                        Some(ScalarDimension::Length(Dimension::Literal(length))) => length.get(),
                        _ => 0.0,
                    };
                    let list = read.plane_reference_face(record);
                    let support = list
                        .as_ref()
                        .map(|list| support(&reader, list, placed.as_ref(), distance));
                    let face = list
                        .filter(|_| support != Some(Support::Contradicted))
                        .and_then(|list| reader.named_face(&list));
                    if let Some(picks) = super::picks::named(std::iter::once(face)) {
                        if support == Some(Support::Absent) {
                            let datum = (reader.feature.id.clone(), reader.feature.name.clone());
                            reader.out.datums.support_assumed.push(datum);
                        }
                        reference.picks = picks;
                    }
                }
                if reference.picks == Picks::Unread && !silent {
                    reader.unread("the reference of an offset plane");
                }
                reader.native_picks(&reference.picks);
            }
        }
    }
    Some(FeatureOperation::Datum(Box::new(Datum {
        element,
        link: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    })))
}

/// The legacy alias names a face through the feature that owns it.
fn bind_face_owner(element: &mut DatumElement, owner: &FeatureId) {
    let DatumElement::Plane(plane) = element else {
        return;
    };
    let [input] = plane.inputs.as_mut_slice() else {
        return;
    };
    let Some(InputReference::Picks(Selection {
        picks: Picks::Named(picks),
        ..
    })) = &mut input.reference
    else {
        return;
    };
    let mut picks = picks.as_slice().to_vec();
    let [pick] = picks.as_mut_slice() else { return };
    if !matches!(&pick.target, PickTarget::Native { within: None }) || pick.native.is_none() {
        return;
    }
    pick.target = PickTarget::Native {
        within: Some(NativeOwner::Feature(owner.clone())),
    };
    if let Ok(named) = Members::new(picks) {
        if let Some(InputReference::Picks(selection)) = &mut input.reference {
            selection.picks = Picks::Named(named);
        }
    }
}

/// How far the distance between a stored plane and its reference face can lie
/// from the stated offset, in millimetres.
const EPS_OFFSET_FACE: f64 = 1.0e-4;

/// What the solid shows of a face as the support of an offset plane.
#[derive(Debug, PartialEq, Eq)]
enum Support {
    /// The solid holds the face in a plane parallel to the offset plane, at
    /// the stated distance.
    Confirmed,
    /// The solid holds no face of the list.
    Absent,
    /// The solid holds the face elsewhere, or the offset plane is unread.
    Contradicted,
}

/// What the solid shows of the face of `list` as the support of the plane
/// `placed` at `distance`.
fn support(
    reader: &Reader<'_>,
    list: &[u32],
    placed: Option<&PlaneValue>,
    distance: f64,
) -> Support {
    let context = reader.context;
    let faces = context
        .names
        .identities()
        .iter()
        .chain(context.names.wrapped())
        .filter(|identity| identity.values.as_slice() == list)
        .filter_map(|identity| {
            let face = context
                .faces
                .iter()
                .find(|face| face.id == identity.target)?;
            context.surfaces.iter().find(|row| row.id == face.surface)
        })
        .map(|surface| match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Plane(plane)) => {
                Some((plane.origin().get(), *plane.frame().axis().as_raw()))
            }
            _ => None,
        });
    let placed = placed.map(|placed| (placed.origin.get(), *placed.normal.as_raw()));
    support_of(faces, placed, distance)
}

/// What `faces`, each the origin and the normal of a plane and none for a
/// face that is not planar, show of the support of the plane `placed` at
/// `distance`.
fn support_of(
    faces: impl Iterator<Item = Option<(Point3, Vector3)>>,
    placed: Option<(Point3, Vector3)>,
    distance: f64,
) -> Support {
    let mut faces = faces.peekable();
    if faces.peek().is_none() {
        return Support::Absent;
    }
    let confirmed = placed.is_some_and(|(origin, normal)| {
        faces.flatten().any(|(face, axis)| {
            let apart = origin.vector_from(face).dot(normal).abs();
            axis.cross(normal).norm() <= EPS_PARALLEL_FACE
                && (apart - distance.abs()).abs() <= EPS_OFFSET_FACE
        })
    });
    if confirmed {
        Support::Confirmed
    } else {
        Support::Contradicted
    }
}

/// The sine of the largest angle between a stored plane and the reference
/// face it is parallel to.
const EPS_PARALLEL_FACE: f64 = 1.0e-6;

/// The datum that the datums of `read` hold for `record`.
fn element(record: &records::Feature, read: &Read<'_>) -> Option<DatumElement> {
    let datums = read.datums;
    Some(match classify(record)? {
        FeatureClass::ReferencePlane => {
            let unread = Plane::default();
            let plane = datums.planes.get(&record.id).unwrap_or(&unread);
            DatumElement::Plane(match datums.offsets.get(&record.id) {
                Some(offset) => offset_plane(record, plane, offset, read),
                None => {
                    let value = plane
                        .frame
                        .and_then(|frame| plane_value(frame, read.angular));
                    match value {
                        Some(value) if plane.fixed => resolved(value),
                        value => following(value),
                    }
                }
            })
        }
        FeatureClass::ReferenceAxis => DatumElement::Axis(axis(datums.axes.get(&record.id), read)),
        FeatureClass::ReferencePoint => DatumElement::Points(vec![following(
            datums
                .points
                .get(&record.id)
                .and_then(|point| FinitePoint3::new(*point)),
        )]),
        FeatureClass::CoordinateSystem => DatumElement::Frame(following(
            datums
                .frames
                .get(&record.id)
                .and_then(|frame| frame_value(*frame, read.angular)),
        )),
        _ => return None,
    })
}

/// The features that `element` picks.
pub(in crate::design_v11) fn picked(element: &DatumElement) -> impl Iterator<Item = &FeatureId> {
    let inputs = match element {
        DatumElement::Plane(plane) => &plane.inputs[..],
        DatumElement::Axis(axis) => &axis.inputs,
        DatumElement::Frame(frame) => &frame.inputs,
        DatumElement::Points(points) => points.first().map_or(&[][..], |point| &point.inputs[..]),
    };
    let picks = inputs.iter().flat_map(|input| match &input.reference {
        Some(InputReference::Picks(Selection {
            picks: Picks::Named(picks),
            ..
        })) => picks.as_slice(),
        _ => &[],
    });
    picks.filter_map(|pick| match &pick.target {
        PickTarget::Datum { feature, .. } => Some(feature),
        PickTarget::Native {
            within: Some(NativeOwner::Feature(feature)),
        } => Some(feature),
        _ => None,
    })
}

/// Whether `element` states neither a reference nor its geometry.
fn states_nothing(element: &DatumElement) -> bool {
    fn unread<K: ConstructionKind>(construction: &Construction<K>) -> bool {
        construction.resolved.is_none()
            && construction.inputs.iter().all(|input| {
                matches!(
                    &input.reference,
                    Some(InputReference::Picks(Selection {
                        picks: Picks::Unread,
                        ..
                    }))
                )
            })
    }
    match element {
        DatumElement::Plane(plane) => unread(plane),
        DatumElement::Axis(axis) => unread(axis),
        DatumElement::Points(points) => points.iter().all(unread),
        DatumElement::Frame(frame) => unread(frame),
    }
}

/// A plane `offset` from its reference. A plane that names a face is offset
/// from that face, whatever plane the decoder finds under it.
fn offset_plane(
    record: &records::Feature,
    plane: &Plane,
    offset: &Offset,
    read: &Read<'_>,
) -> Construction<kinds::Plane> {
    // A configuration has the document's reference where it stores none of
    // its own, or the frame of that plane.
    let document = read
        .document
        .offsets
        .get(&record.id)
        .and_then(|document| document.reference.as_ref());
    let reference = match (&offset.reference, document) {
        (None, document) => document,
        (Some(OffsetReference::Support(frame)), Some(OffsetReference::Plane(named)))
            if read
                .document
                .placed
                .get(named)
                .is_some_and(|placed| same_plane(*placed, *frame)) =>
        {
            document
        }
        (reference, _) => reference.as_ref(),
    };
    let base = match reference {
        Some(OffsetReference::Plane(named)) => read
            .datums
            .placed
            .get(named)
            .or_else(|| read.document.placed.get(named))
            .copied(),
        Some(OffsetReference::Support(frame)) => Some(*frame),
        _ => None,
    };
    let placed = base.map(|(origin, normal, u_axis)| {
        let distance = offset.distance.get() / normal.norm();
        (
            cadmpeg_ir::math::Point3::new(
                origin.x + normal.x * distance,
                origin.y + normal.y * distance,
                origin.z + normal.z * distance,
            ),
            normal,
            u_axis,
        )
    });
    let reference = match reference {
        Some(OffsetReference::Plane(plane)) => datum_pick(plane).unwrap_or_else(unread),
        Some(OffsetReference::Face(face)) => face_pick(Some(face)),
        Some(OffsetReference::Support(_)) if plane.face.is_some() => face_pick(plane.face.as_ref()),
        Some(OffsetReference::Support(support)) => plane_value(*support, read.angular)
            .map_or_else(unread, |plane| {
                InputReference::Built(Box::new(AnyConstruction::Plane(resolved(plane))))
            }),
        None => face_pick(plane.face.as_ref()),
    };
    let value = placed
        .or_else(|| read.datums.placed.get(&record.id).copied())
        .or(plane.frame)
        .and_then(|frame| plane_value(frame, read.angular));
    Construction {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Offset,
            }),
            reference: Some(reference),
            value: Some(ScalarDimension::Length(Dimension::Literal(offset.distance))),
            reversed: None,
        }],
        resolved: value,
        ..resolved_none()
    }
}

/// The line of a reference axis, coincident with the two planes it names.
fn axis(axis: Option<&Axis>, read: &Read<'_>) -> Construction<kinds::Axis> {
    let value = axis
        .and_then(|axis| axis.line)
        .and_then(|(origin, direction)| {
            Some(AxisValue {
                origin: FinitePoint3::new(origin)?,
                direction: unit(direction)?,
            })
        });
    let planes = axis
        .and_then(|axis| axis.planes)
        .and_then(|planes| {
            planes
                .map(|source| {
                    let plane = read.record_of_source(source)?;
                    datum_pick(&plane.id)
                })
                .into_iter()
                .collect::<Option<Vec<_>>>()
        })
        .filter(|planes| planes[0] != planes[1]);
    match planes {
        None => following(value),
        Some(planes) => Construction {
            inputs: planes
                .into_iter()
                .map(|plane| ConstructionInput {
                    role: Some(InputRole {
                        subject: Subject::Whole,
                        relation: Relation::Coincident,
                    }),
                    reference: Some(plane),
                    value: None,
                    reversed: None,
                })
                .collect(),
            resolved: value,
            ..resolved_none()
        },
    }
}

/// The datum of the history record `record`.
fn datum_pick(record: &str) -> Option<InputReference> {
    pick(
        PickTarget::Datum {
            feature: neutral_feature_id(record).ok()?,
            part: None,
        },
        None,
    )
}

/// The `Native` pick of a legacy face alias, named by its type identity and
/// its owner identifier (`sldprt.md` §2); any other face is unread.
fn face_pick(face: Option<&PlaneFace>) -> InputReference {
    match face.map(|face| &face.identity) {
        Some(&PlaneFaceIdentity::Alias { identity, owner }) => pick(
            PickTarget::Native { within: None },
            Some(NativeName {
                codec: cadmpeg_ir::codec_id!("sldprt"),
                value: NativeNameValue::Integers(vec![i64::from(identity), i64::from(owner)]),
            }),
        ),
        Some(PlaneFaceIdentity::Components(_)) | None => None,
    }
    .unwrap_or_else(unread)
}

fn pick(target: PickTarget, native: Option<NativeName>) -> Option<InputReference> {
    let pick = Picked {
        target,
        context: None,
        native,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    };
    Some(InputReference::Picks(Selection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(vec![pick]).ok()?),
        native: None,
    }))
}

fn unread() -> InputReference {
    InputReference::Picks(Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    })
}

/// The plane of `frame`, where its u axis is perpendicular to its normal
/// within the angular tolerance `angular`.
pub(super) fn plane_value(
    (origin, normal, u_axis): PlaneFrame,
    angular: f64,
) -> Option<PlaneValue> {
    let value = PlaneValue {
        origin: FinitePoint3::new(origin)?,
        normal: unit(normal)?,
        x_axis: unit(u_axis)?,
    };
    (Vector3::from(value.x_axis)
        .dot(Vector3::from(value.normal))
        .abs()
        <= angular.portable_sin())
    .then_some(value)
}

fn unit(direction: Vector3) -> Option<UnitVector3> {
    UnitVector3::normalized_nonzero(FiniteVector3::new(direction)?)
}

/// The coordinate system of `frame`, where its axes are orthonormal and
/// right-handed within the angular tolerance `angular`.
fn frame_value((origin, x, y, z): AxesFrame, angular: f64) -> Option<FrameValue> {
    let tolerance = angular.portable_sin();
    let frame = FrameValue {
        origin: FinitePoint3::new(origin)?,
        x_axis: UnitVector3::new(x)?,
        y_axis: UnitVector3::new(y)?,
        z_axis: UnitVector3::new(z)?,
    };
    (x.dot(y).abs() <= tolerance
        && y.dot(z).abs() <= tolerance
        && z.dot(x).abs() <= tolerance
        && x.cross(y).dot(z) >= 1.0 - tolerance)
        .then_some(frame)
}

/// A construction that follows references the decoder does not read, and
/// resolves to `value` (`cadir-v11.md` §5.9, Unread roles).
fn following<K: ConstructionKind>(value: Option<K::Value>) -> Construction<K> {
    Construction {
        inputs: vec![ConstructionInput {
            role: None,
            reference: Some(unread()),
            value: None,
            reversed: None,
        }],
        resolved: value,
        ..resolved_none()
    }
}

/// A construction with no inputs that resolves to `value`.
pub(super) fn resolved<K: ConstructionKind>(value: K::Value) -> Construction<K> {
    Construction {
        resolved: Some(value),
        ..resolved_none()
    }
}

/// A construction with no inputs and no resolved value.
fn resolved_none<K: ConstructionKind>() -> Construction<K> {
    Construction {
        inputs: Vec::new(),
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: BTreeMap::new(),
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::{Point3, Vector3};

    use super::{support_of, Support};

    #[test]
    fn the_solid_confirms_a_support_only_in_a_parallel_plane_at_the_distance() {
        let up = Vector3::new(0.0, 0.0, 1.0);
        let plane = |z: f64| (Point3::new(3.0, 4.0, z), up);
        let side = (Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0));
        let placed = Some(plane(5.0));
        for (faces, placed, support) in [
            (vec![Some(plane(0.0))], placed, Support::Confirmed),
            (vec![None, Some(plane(10.0))], placed, Support::Confirmed),
            (vec![Some(plane(1.0))], placed, Support::Contradicted),
            (vec![Some(side)], placed, Support::Contradicted),
            (vec![None], placed, Support::Contradicted),
            // A face that the solid holds and a plane that is unread confirm nothing.
            (vec![Some(plane(0.0))], None, Support::Contradicted),
            (Vec::new(), placed, Support::Absent),
            (Vec::new(), None, Support::Absent),
        ] {
            assert_eq!(support_of(faces.into_iter(), placed, 5.0), support);
        }
    }
}
