// SPDX-License-Identifier: Apache-2.0
//! The operations of user datums: a reference plane, axis, point or
//! coordinate system is a construction that resolves to the geometry its
//! object stores, and an offset plane is offset from its reference by its
//! distance. An operand that the decoder does not read is an unread input.

use cadmpeg_core::text::NamedCount;
use cadmpeg_ir::design::construction::{
    kinds, AnyConstruction, AxisValue, Construction, ConstructionInput, ConstructionKind,
    FrameValue, InputReference, InputRole, PlaneValue, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeOwner, PickTarget, Picked, Picks, Selection,
};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::topology::parallel;
use cadmpeg_ir::units::Tolerances;

use super::super::read::Read;
use super::super::typed::named;
use super::sizes::{ANGLE, LENGTH};
use super::Reader;
use crate::carchive::reader::{PlaneRelation, PointPlace, WalkedPlaneReference};
use crate::classification::FeatureClass;
use crate::history::project::neutral_feature_id;
use crate::loss::SldprtLossCode;
use crate::records;
use crate::records::classify;
use crate::resolved_features::datums::{
    offset_frame, same_plane, AxesFrame, Axis, Offset, OffsetReference, Plane, PlaneFace,
    PlaneFrame,
};
use crate::resolved_features::terminations::WalkedFace;
use crate::stored::NATIVE_TO_IR;

type Named = (FeatureId, Option<String>);

#[derive(Default)]
pub(super) struct Losses {
    pub(super) unread: Vec<Named>,
    disagreed: Vec<Named>,
    constructed_axis: Vec<Named>,
    angled_axis: Vec<Named>,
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
                SldprtLossCode::DesignDatumUnresolved,
                "user datums read frame records that disagreed or could not be settled",
                &self.disagreed,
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
                 solid holds no face of that identity to confirm it, or a later feature moved it",
                &self.support_assumed,
            ),
        ]
        .into_iter()
        .filter(|(_, _, datums)| !datums.is_empty())
        .map(|(code, text, datums)| {
            code.note(format!(
                "{} {text}: {}",
                datums.len(),
                NamedCount::of(
                    datums
                        .iter()
                        .map(|(feature, name)| named(feature, name.as_deref()))
                ),
            ))
        })
        .collect()
    }
}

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
    if let (DatumElement::Plane(plane), false) =
        (&mut element, read.datums.offsets.contains_key(&record.id))
    {
        let references = reader.context.read.plane_references(record);
        let inputs = placing(&mut reader, references.unwrap_or_default());
        if !inputs.is_empty() {
            plane.inputs = inputs;
        }
    }
    if let DatumElement::Points(points) = &mut element {
        if let ([point], Some(input)) = (points.as_mut_slice(), point_input(&mut reader)) {
            point.inputs = vec![input];
        }
    }
    let angled = reader.holds("D1", &ANGLE);
    let datum = || (reader.feature.id.clone(), reader.feature.name.clone());
    let losses = &mut reader.out.datums;
    let silent = states_nothing(&element);
    let frame_disagreed = read.datums.planes.get(&record.id).is_some_and(|plane| {
        plane.frame_form == crate::resolved_features::datums::PlaneDataForm::Disagreed
    });
    if silent {
        if frame_disagreed {
            losses.disagreed.push(datum());
        } else {
            losses.unread.push(datum());
        }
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
                    let list = read.object_face(record);
                    let support = list
                        .as_ref()
                        .map(|list| support(&reader, list, placed.as_ref(), distance));
                    let face = list
                        .filter(|_| support != Some(Support::Contradicted))
                        .and_then(|list| reader.named_face(&list))
                        .or_else(|| {
                            let WalkedFace { list, foreign, .. } =
                                read.plane_foreign_face(record)?;
                            reader.foreign(&list, foreign.as_ref()?)
                        });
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
    Some(FeatureOperation::Datum(Box::new(Datum::new(element))))
}

/// The references that place the reference plane of `reader`, with their
/// relations, where the archive walk read them and each names an entity.
fn placing(reader: &mut Reader<'_>, references: &[WalkedPlaneReference]) -> Vec<ConstructionInput> {
    let named = references.iter().map(|reference| {
        let entity = match (&reference.entity, &reference.line) {
            (None, Some(line)) => reader.sketch_line(line)?,
            (entity, _) => reader.vertex_entity(entity.as_ref()?, None)?,
        };
        Some((reference.relation?, entity))
    });
    let Some(named) = named.collect::<Option<Vec<_>>>() else {
        return Vec::new();
    };
    let mut inputs = Vec::new();
    let mut midway = Vec::new();
    for (relation, entity) in named {
        let (relation, value) = match relation {
            PlaneRelation::Midway => {
                midway.push(Some(entity));
                continue;
            }
            PlaneRelation::Coincident => (Relation::Coincident, None),
            PlaneRelation::Parallel => (Relation::Parallel, None),
            PlaneRelation::Perpendicular => (Relation::Perpendicular, None),
            PlaneRelation::Tangent => (Relation::Tangent, None),
            PlaneRelation::DimensionAngle => {
                let Some(angle) = reader.named_size("D1", &ANGLE, Angle::new) else {
                    return Vec::new();
                };
                (Relation::Angle, Some(ScalarDimension::Angle(angle)))
            }
            PlaneRelation::Angle(angle) => {
                let Some(angle) = plane_angle(reader, angle) else {
                    return Vec::new();
                };
                (Relation::Angle, Some(ScalarDimension::Angle(angle)))
            }
        };
        inputs.push(placed_by(reader, relation, vec![Some(entity)], value));
    }
    if !midway.is_empty() {
        inputs.push(placed_by(reader, Relation::Midway, midway, None));
    }
    inputs.into_iter().flatten().collect()
}

/// The references of a plane that has no feature of its own, as the inputs of the feature of
/// `reader` that uses the plane. Such a plane has no dimension, so an angle stays unread.
pub(super) fn inline_plane(
    reader: &mut Reader<'_>,
    references: &[WalkedPlaneReference],
) -> Vec<ConstructionInput> {
    let angle = |reference: &WalkedPlaneReference| {
        matches!(reference.relation, Some(PlaneRelation::Angle(_)))
    };
    if references.iter().any(angle) {
        return Vec::new();
    }
    placing(reader, references)
}

/// The reference that places the reference point of `reader`, where it names an
/// entity.
fn point_input(reader: &mut Reader<'_>) -> Option<ConstructionInput> {
    let point = reader.context.read.point_reference(reader.record)?;
    let named = point.entity.as_ref()?;
    if point.place == PointPlace::EdgeCenter && !named.is_edge() {
        return None;
    }
    let entity = reader.entity(named)?;
    let (relation, value) = match point.place {
        PointPlace::EdgeCenter => (Relation::Center, None),
        PointPlace::AlongCurve(distance) => {
            let distance = curve_distance(reader, distance)?;
            let distance = ScalarDimension::Length(distance);
            (Relation::AtParameter, Some(distance))
        }
    };
    placed_by(reader, relation, vec![Some(entity)], value)
}

/// The `stored` distance of a point along a curve, in metres, by its dimension
/// `D1` where that holds it.
fn curve_distance(reader: &mut Reader<'_>, stored: f64) -> Option<Dimension<Length>> {
    let distance = Length::new(stored * NATIVE_TO_IR)?;
    let shown = reader.value("D1", &LENGTH, Length::new);
    let shown = shown.and_then(|shown| shown.0);
    if shown.is_some_and(|shown| (shown.get() - distance.get()).abs() <= EPS_POINT_DISTANCE) {
        return reader.bind("D1", &LENGTH, Some(distance));
    }
    Some(Dimension::Literal(distance))
}

/// How far the stored distance of a point can lie from that of its dimension, in
/// millimetres.
const EPS_POINT_DISTANCE: f64 = 1.0e-6;

/// The input of a datum that lies in `relation` to the `entities`.
fn placed_by(
    reader: &mut Reader<'_>,
    relation: Relation,
    entities: Vec<Option<Picked>>,
    value: Option<ScalarDimension>,
) -> Option<ConstructionInput> {
    let picks = super::picks::named(entities.into_iter())?;
    Some(ConstructionInput {
        role: Some(InputRole {
            subject: Subject::Whole,
            relation,
        }),
        reference: Some(InputReference::Picks(reader.selection(picks))),
        value,
        ..ConstructionInput::new()
    })
}

/// The `stored` angle of a plane, by its dimension `D1` where that holds it.
fn plane_angle(reader: &mut Reader<'_>, stored: f64) -> Option<Dimension<Angle>> {
    let angle = Angle::new(stored)?;
    let shown = reader.value("D1", &ANGLE, Angle::new);
    let shown = shown.and_then(|shown| shown.0);
    if shown.is_some_and(|shown| (shown.get() - stored).abs() <= EPS_PLANE_ANGLE) {
        return reader.bind("D1", &ANGLE, Some(angle));
    }
    Some(Dimension::Literal(angle))
}

/// How far the stored angle of a plane can lie from that of its dimension, in
/// radians.
const EPS_PLANE_ANGLE: f64 = 1.0e-6;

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

const EPS_OFFSET_FACE: f64 = 1.0e-4;

#[derive(Debug, PartialEq, Eq)]
enum Support {
    Confirmed,
    Absent,
    Contradicted,
}

fn support(
    reader: &Reader<'_>,
    list: &[u32],
    placed: Option<&PlaneValue>,
    distance: f64,
) -> Support {
    let context = reader.context;
    let faces = context
        .names
        .faces_of(list)
        .filter_map(|face| context.surface_of(face))
        .map(|surface| match surface.geometry.solved() {
            Some(SolvedSurfaceGeometry::Plane(plane)) => {
                Some((plane.origin().get(), *plane.frame().axis()))
            }
            _ => None,
        })
        .collect::<Vec<_>>();
    let placed = placed.map(|placed| (placed.origin.get(), placed.normal));
    support_moved(&faces, placed, distance, || moved_later(reader))
}

/// The support of a plane, where `moved` tells whether a later feature moved the faces of the
/// solid. The solid then holds a planar face at another place than that of the plane.
fn support_moved(
    faces: &[Option<(Point3, UnitVector3)>],
    placed: Option<(Point3, UnitVector3)>,
    distance: f64,
    moved: impl FnOnce() -> bool,
) -> Support {
    let support = support_of(faces.iter().copied(), placed, distance);
    let movable = placed.is_some() && faces.iter().any(Option::is_some);
    if support == Support::Contradicted && movable && moved() {
        return Support::Absent;
    }
    support
}

fn moved_later(reader: &Reader<'_>) -> bool {
    let context = reader.context;
    let run = context.features.iter();
    let run = run.filter(|(_, feature)| !context.idle.contains(*feature));
    let classes = run.filter_map(|(record, feature)| {
        let record = context.read.record_of_id(record)?;
        Some((record.input_class.as_deref()?, *context.order.get(feature)?))
    });
    let place = context.order.get(&reader.feature.id);
    place.is_some_and(|place| moves_after(classes, place))
}

/// Whether one of `features`, each with its place in the order, scales or moves whole bodies after
/// `place`.
fn moves_after<'a, P: PartialOrd>(
    mut features: impl Iterator<Item = (&'a str, P)>,
    place: &P,
) -> bool {
    const MOVERS: [&str; 2] = ["moScale_c", "moMoveCopyBody_c"];
    features.any(|(class, at)| MOVERS.contains(&class) && at > *place)
}

fn support_of(
    faces: impl Iterator<Item = Option<(Point3, UnitVector3)>>,
    placed: Option<(Point3, UnitVector3)>,
    distance: f64,
) -> Support {
    let mut faces = faces.peekable();
    if faces.peek().is_none() {
        return Support::Absent;
    }
    let confirmed = placed.is_some_and(|placed| {
        faces.flatten().any(|face| {
            parallel::planes(placed, face, EPS_PARALLEL_FACE)
                .is_some_and(|(_, apart)| (apart.abs() - distance.abs()).abs() <= EPS_OFFSET_FACE)
        })
    });
    if confirmed {
        Support::Confirmed
    } else {
        Support::Contradicted
    }
}

const EPS_PARALLEL_FACE: f64 = 1.0e-6;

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
                        .and_then(|frame| plane_value(frame, &read.tolerances));
                    match value {
                        Some(value) if plane.fixed => resolved(value),
                        value => following(value),
                    }
                }
            })
        }
        FeatureClass::ReferenceAxis => {
            DatumElement::Axis(axis(record, datums.axes.get(&record.id), read))
        }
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
                .and_then(|frame| frame_value(*frame, &read.tolerances)),
        )),
        _ => return None,
    })
}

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

fn offset_plane(
    record: &records::Feature,
    plane: &Plane,
    offset: &Offset,
    read: &Read<'_>,
) -> Construction<kinds::Plane> {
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
    let placed = base.map(|base| offset_frame(base, offset.distance, plane.axes()));
    let reference = match reference {
        Some(OffsetReference::Plane(plane)) => datum_pick(plane).unwrap_or_else(unread),
        Some(OffsetReference::Face(face)) => face_pick(Some(face)),
        Some(OffsetReference::Support(_)) if plane.face.is_some() => face_pick(plane.face.as_ref()),
        Some(OffsetReference::Support(support)) => plane_value(*support, &read.tolerances)
            .map_or_else(unread, |plane| {
                InputReference::Built(Box::new(AnyConstruction::Plane(resolved(plane))))
            }),
        None => face_pick(plane.face.as_ref()),
    };
    let value = placed
        .or_else(|| read.datums.placed.get(&record.id).copied())
        .or(plane.frame)
        .and_then(|frame| plane_value(frame, &read.tolerances));
    Construction {
        inputs: vec![ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation: Relation::Offset,
            }),
            reference: Some(reference),
            value: Some(ScalarDimension::Length(Dimension::Literal(offset.distance))),
            ..ConstructionInput::new()
        }],
        resolved: value,
        ..Construction::default()
    }
}

fn axis(
    record: &records::Feature,
    axis: Option<&Axis>,
    read: &Read<'_>,
) -> Construction<kinds::Axis> {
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
                    let plane = read.record_beside(record, source)?;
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
                    ..ConstructionInput::new()
                })
                .collect(),
            resolved: value,
            ..Construction::default()
        },
    }
}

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
    match face {
        Some(&PlaneFace::Alias { identity, owner }) => pick(
            PickTarget::Native { within: None },
            Some(NativeName {
                codec: cadmpeg_ir::codec_id!("sldprt"),
                value: NativeNameValue::Integers(vec![i64::from(identity), i64::from(owner)]),
            }),
        ),
        Some(PlaneFace::Components(_)) | None => None,
    }
    .unwrap_or_else(unread)
}

fn pick(target: PickTarget, native: Option<NativeName>) -> Option<InputReference> {
    let pick = Picked {
        native,
        ..Picked::new(target)
    };
    Some(InputReference::Picks(Selection::new(
        Anchor::Input,
        Picks::Named(Members::new(vec![pick]).ok()?),
    )))
}

fn unread() -> InputReference {
    InputReference::Picks(Selection::new(Anchor::Input, Picks::Unread))
}

pub(super) fn plane_value(
    (origin, normal, u_axis): PlaneFrame,
    tolerances: &Tolerances,
) -> Option<PlaneValue> {
    let value = PlaneValue {
        origin: FinitePoint3::new(origin)?,
        normal: unit(normal)?,
        x_axis: unit(u_axis)?,
    };
    value.is_orthonormal(tolerances).then_some(value)
}

fn unit(direction: Vector3) -> Option<UnitVector3> {
    UnitVector3::normalized_nonzero(FiniteVector3::new(direction)?)
}

pub(super) fn frame_value(
    (origin, x, y, z): AxesFrame,
    tolerances: &Tolerances,
) -> Option<FrameValue> {
    let frame = FrameValue {
        origin: FinitePoint3::new(origin)?,
        x_axis: UnitVector3::new(x)?,
        y_axis: UnitVector3::new(y)?,
        z_axis: UnitVector3::new(z)?,
    };
    frame.is_orthonormal(tolerances).then_some(frame)
}

/// A construction that follows references the decoder does not read, and
/// resolves to `value` (`cadir-v11.md` §5.9, Unread roles).
fn following<K: ConstructionKind>(value: Option<K::Value>) -> Construction<K> {
    Construction {
        inputs: vec![ConstructionInput {
            reference: Some(unread()),
            ..ConstructionInput::new()
        }],
        resolved: value,
        ..Construction::default()
    }
}

pub(super) fn resolved<K: ConstructionKind>(value: K::Value) -> Construction<K> {
    Construction {
        resolved: Some(value),
        ..Construction::default()
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::UnitVector3;

    use super::{moves_after, support_moved, support_of, Support};

    #[test]
    fn a_moved_solid_leaves_a_planar_support_elsewhere() {
        let up = UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap();
        let at = |z| Some((Point3::new(0.0, 0.0, z), up));
        for (faces, placed, moved, expected) in [
            (&[at(5.0)][..], at(20.0), true, Support::Absent),
            (&[at(5.0)], at(20.0), false, Support::Contradicted),
            (&[at(10.0)], at(20.0), true, Support::Confirmed),
            // The plane has no known place.
            (&[at(5.0)], None, true, Support::Contradicted),
            // A curved face carries no plane.
            (&[None], at(20.0), true, Support::Contradicted),
            (&[None, at(5.0)], at(20.0), true, Support::Absent),
        ] {
            assert_eq!(support_moved(faces, placed, 10.0, || moved), expected);
        }
    }

    #[test]
    fn a_later_scale_or_body_move_moves_the_faces_of_the_solid() {
        for (class, at, moves) in [
            ("moScale_c", 4, true),
            ("moMoveCopyBody_c", 4, true),
            ("moScale_c", 2, false),
            ("moDraft_c", 4, false),
        ] {
            assert_eq!(moves_after([(class, at)].into_iter(), &3), moves);
        }
    }

    #[test]
    fn the_solid_confirms_a_support_only_in_a_parallel_plane_at_the_distance() {
        let plane = |z: f64| (Point3::new(3.0, 4.0, z), UnitVector3::Z_AXIS);
        let side = (Point3::new(0.0, 0.0, 0.0), UnitVector3::X_AXIS);
        let placed = Some(plane(5.0));
        for (faces, placed, support) in [
            (vec![Some(plane(0.0))], placed, Support::Confirmed),
            (vec![None, Some(plane(10.0))], placed, Support::Confirmed),
            (vec![Some(plane(1.0))], placed, Support::Contradicted),
            (vec![Some(side)], placed, Support::Contradicted),
            (vec![None], placed, Support::Contradicted),
            (vec![Some(plane(0.0))], None, Support::Contradicted),
            (Vec::new(), placed, Support::Absent),
            (Vec::new(), None, Support::Absent),
        ] {
            assert_eq!(support_of(faces.into_iter(), placed, 5.0), support);
        }
    }
}
