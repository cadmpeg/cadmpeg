// SPDX-License-Identifier: Apache-2.0
//! Datum constructions checked against their stored results.

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    AxisValue, Construction, ConstructionInput, FrameValue, InputReference, InputRole, PlaneValue,
    Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{
    Anchor, OrderedSelection, PickTarget, Picked, Picks, PrincipalEntity,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use super::names::Names;
use crate::container::{expanded_section_for, section_region, ContainerScan};
use crate::datum::definitions::{self, agree, Row};
use crate::datum::entities;
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::loss::CreoLossCode;
use crate::vecmath::{cross, dot, sub};
use cadmpeg_core::decode::exactly_one;
use cadmpeg_ir::design::names::NameKind;

const EPS_AXIS_RADIAL_AGREEMENT: f64 = 1.0e-9;

fn section<'a>(scan: &'a ContainerScan<'_>, name: &str) -> Option<&'a [u8]> {
    let s = exactly_one(scan.framing.sections.iter().filter(|s| s.name() == name))?;
    expanded_section_for(scan, s)
        .map(|s| s.data.as_slice())
        .or_else(|| section_region(&scan.framing.data, s))
}

fn id(number: u32) -> Result<FeatureId, CodecError> {
    crate::identity::compose_checked(&crate::identity::MODEL_FEATURE, number)
}

fn direction(axis: UnitVector3) -> [f64; 3] {
    Vector3::from(axis).into()
}

fn frame(values: [f64; 12], scale: f64) -> Option<FrameValue> {
    let [xx, yx, zx, xy, yy, zy, xz, yz, zz, ox, oy, oz] = values;
    let frame = crate::decode::operation::CoordinateFrame::new(
        Point3::new(ox * scale, oy * scale, oz * scale),
        Vector3::new(xx, xy, xz),
        Vector3::new(yx, yy, yz),
        Vector3::new(zx, zy, zz),
    )?;
    Some(frame.value())
}

fn stored(row: &Row, scale: f64) -> Option<FrameValue> {
    (agree(&row.values, &row.repeated)
        && !row.instructions.iter().any(|i| matches!(i.kind, 98 | 535)))
    .then_some(())?;
    frame(row.values, scale)
}

fn unread<K: cadmpeg_ir::design::construction::ConstructionKind>(
    resolved: Option<K::Value>,
) -> Construction<K> {
    Construction::new(
        vec![ConstructionInput {
            reference: Some(InputReference::Picks(OrderedSelection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            })),
            ..ConstructionInput::new()
        }],
        resolved,
    )
}

fn datum(
    element: DatumElement,
    native_options: NativeOptions,
    source_settings: NativeOptions,
) -> FeatureOperation {
    FeatureOperation::Datum(Box::new(Datum {
        native_options,
        source_settings,
        ..Datum::new(element)
    }))
}

fn plane(f: &FrameValue) -> PlaneValue {
    PlaneValue {
        origin: f.origin,
        normal: f.z_axis,
        x_axis: f.x_axis,
    }
}

fn construction_geometry(scan: &ContainerScan<'_>, feature: u32) -> bool {
    scan.planes.datums.iter().any(|p| p.feature_id == feature)
        || scan
            .surfaces
            .rows
            .iter()
            .chain(&scan.surfaces.nonvisible_rows)
            .any(|r| r.feature_id == feature && r.kind == crate::surface::SurfaceKind::Plane)
}

fn planes_agree(a: &PlaneValue, b: &PlaneValue) -> bool {
    agree(
        &<[f64; 3]>::from(*a.origin.as_raw()),
        &<[f64; 3]>::from(*b.origin.as_raw()),
    ) && agree(&direction(a.normal), &direction(b.normal))
        && agree(&direction(a.x_axis), &direction(b.x_axis))
}

fn input(
    target: PickTarget,
    relation: Relation,
    subject: Subject,
    value: Option<f64>,
    reversed: Option<bool>,
) -> Option<ConstructionInput> {
    Some(ConstructionInput {
        role: Some(InputRole { subject, relation }),
        reference: Some(InputReference::Picks(
            OrderedSelection::named(Anchor::Input, vec![Picked::new(target)]).ok()?,
        )),
        value: match value {
            Some(value) => Some(ScalarDimension::Length(Dimension::Literal(Length::new(
                value,
            )?))),
            None => None,
        },
        reversed,
        ..ConstructionInput::new()
    })
}

fn row_geometry(row: &Row) -> Option<u32> {
    let first = row.instructions.first()?.geometry?;
    row.instructions
        .iter()
        .all(|i| i.geometry == Some(first))
        .then_some(first)
}

fn parent<'a>(
    rows: &'a [Row],
    geometry: u32,
    before: usize,
    positions: &[(FeatureId, usize)],
    scan: &ContainerScan<'_>,
) -> Option<(&'a Row, PickTarget)> {
    let row =
        exactly_one(rows.iter().filter(|r| {
            r.class == 923 && r.parent_compatible && row_geometry(r) == Some(geometry)
        }))?;
    exactly_one(rows.iter().filter(|r| r.feature == row.feature))?;
    // A datum and a model surface can have the same numeric identifier.
    if scan
        .surfaces
        .rows
        .iter()
        .chain(&scan.surfaces.nonvisible_rows)
        .any(|s| s.id == geometry && s.feature_id != row.feature)
    {
        return None;
    }
    let feature = id(row.feature).ok()?;
    positions
        .iter()
        .any(|(f, p)| *f == feature && *p < before)
        .then_some(())?;
    Some((
        row,
        PickTarget::Datum {
            feature,
            part: None,
        },
    ))
}

#[derive(Debug, PartialEq, Eq)]
enum Refusal {
    Frame,
    Parent { kind: u32, geometry: Option<u32> },
    Conflict { kind: u32 },
    Unsupported { kind: u32 },
    Reference { id: u32 },
    Dimension { id: u32 },
    Combination,
    Input,
}

fn checked_identifiers(i: &definitions::Instruction) -> Result<(), Refusal> {
    if let Some(id) = i.reference {
        return Err(Refusal::Reference { id });
    }
    if let Some(id) = i.dimension {
        return Err(Refusal::Dimension { id });
    }
    Ok(())
}

fn plane_inputs(
    row: &Row,
    rows: &[Row],
    before: usize,
    positions: &[(FeatureId, usize)],
    scan: &ContainerScan<'_>,
    scale: f64,
) -> Result<Vec<ConstructionInput>, Refusal> {
    if row.boundary_assumed {
        return Err(Refusal::Combination);
    }
    let result = stored(row, 1.0).ok_or(Refusal::Frame)?;
    row_geometry(row).ok_or(Refusal::Combination)?;
    for i in &row.instructions {
        checked_identifiers(i)?;
    }
    if let [i] = row.instructions.as_slice() {
        if matches!(i.kind, 513..=515) && i.parent.is_none() && i.value == 0.0 {
            let (values, entity) = match i.kind {
                513 => (
                    [0., 0., 1., 1., 0., 0., 0., 1., 0., 0., 0., 0.],
                    PrincipalEntity::YzPlane,
                ),
                514 => (
                    [0., 1., 0., 0., 0., 1., 1., 0., 0., 0., 0., 0.],
                    PrincipalEntity::XzPlane,
                ),
                _ => (
                    [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.],
                    PrincipalEntity::XyPlane,
                ),
            };
            if !agree(&row.values, &values) {
                return Err(Refusal::Conflict { kind: i.kind });
            }
            return input(
                PickTarget::Principal {
                    entity,
                    container: None,
                },
                Relation::Coincident,
                Subject::Whole,
                None,
                None,
            )
            .map(|i| vec![i])
            .ok_or(Refusal::Input);
        }
    }
    let mut inputs = Vec::new();
    for i in &row.instructions {
        let (parent, target) = i
            .parent
            .and_then(|g| parent(rows, g, before, positions, scan))
            .ok_or(Refusal::Parent {
                kind: i.kind,
                geometry: i.parent,
            })?;
        let p = stored(parent, 1.0).ok_or(Refusal::Frame)?;
        let origin = <[f64; 3]>::from(*result.origin.as_raw());
        let parent_origin = <[f64; 3]>::from(*p.origin.as_raw());
        let normal: [f64; 3] = direction(p.z_axis);
        let distance = dot(sub(origin, parent_origin), normal);
        let signed_axis = |axis: UnitVector3| agree(&direction(axis), &normal.map(|v| v * i.value));
        let (relation, subject, value, reversed, valid) = match i.kind {
            503 => (
                Relation::Offset,
                Subject::Whole,
                Some(i.value * scale),
                None,
                agree(
                    &origin,
                    &std::array::from_fn::<_, 3, _>(|axis| {
                        parent_origin[axis] + normal[axis] * i.value
                    }),
                ) && agree(&direction(result.x_axis), &direction(p.x_axis))
                    && agree(&direction(result.y_axis), &direction(p.y_axis))
                    && agree(&direction(result.z_axis), &normal),
            ),
            509 => (
                Relation::Coincident,
                Subject::Whole,
                None,
                None,
                matches!(i.value, 1.0 | -1.0)
                    && agree(&[distance], &[0.0])
                    && signed_axis(result.z_axis),
            ),
            510 | 511 => (
                Relation::Parallel,
                if i.kind == 510 {
                    Subject::YAxis
                } else {
                    Subject::XAxis
                },
                None,
                Some(i.value < 0.0),
                matches!(i.value, 1.0 | -1.0)
                    && signed_axis(if i.kind == 510 {
                        result.y_axis
                    } else {
                        result.x_axis
                    }),
            ),
            _ => return Err(Refusal::Unsupported { kind: i.kind }),
        };
        if !valid {
            return Err(Refusal::Conflict { kind: i.kind });
        }
        inputs
            .push(input(target.clone(), relation, subject, value, reversed).ok_or(Refusal::Input)?);
        if i.kind == 509 {
            inputs.push(
                input(
                    target,
                    Relation::Parallel,
                    Subject::Whole,
                    None,
                    Some(i.value < 0.0),
                )
                .ok_or(Refusal::Input)?,
            );
        }
    }
    if let [first, second] = row.instructions.as_slice() {
        if first.kind == 509 && matches!(second.kind, 510 | 511) {
            let (p, _) = first
                .parent
                .and_then(|g| parent(rows, g, before, positions, scan))
                .ok_or(Refusal::Input)?;
            let (q, _) = second
                .parent
                .and_then(|g| parent(rows, g, before, positions, scan))
                .ok_or(Refusal::Input)?;
            let p = stored(p, 1.0).ok_or(Refusal::Input)?;
            let q = stored(q, 1.0).ok_or(Refusal::Input)?;
            let n: [f64; 3] = direction(p.z_axis);
            let po: [f64; 3] = (*p.origin.as_raw()).into();
            let qo: [f64; 3] = (*q.origin.as_raw()).into();
            let shift = dot(sub(po, qo), n);
            let expected = std::array::from_fn::<_, 3, _>(|axis| qo[axis] + n[axis] * shift);
            if !agree(&expected, &<[f64; 3]>::from(*result.origin.as_raw())) {
                return Err(Refusal::Conflict { kind: 509 });
            }
        } else {
            return Err(Refusal::Combination);
        }
    } else if !matches!(row.instructions.as_slice(), [i] if i.kind==503) {
        return Err(Refusal::Combination);
    }
    Ok(inputs)
}

fn axis_inputs(
    row: &Row,
    rows: &[Row],
    before: usize,
    positions: &[(FeatureId, usize)],
    scan: &ContainerScan<'_>,
    names: &Names,
    cylinders: &[(u32, [f64; 3], [f64; 3])],
) -> Result<Vec<ConstructionInput>, Refusal> {
    if row.boundary_assumed {
        return Err(Refusal::Combination);
    }
    row_geometry(row).ok_or(Refusal::Combination)?;
    match row.instructions.as_slice() {
        [one] if one.kind == 702 => {}
        [first, second]
            if first.kind == 703 && second.kind == 703 && first.parent != second.parent =>
        {
            let p = first
                .parent
                .and_then(|g| parent(rows, g, before, positions, scan))
                .and_then(|(r, _)| stored(r, 1.0))
                .ok_or(Refusal::Frame)?;
            let q = second
                .parent
                .and_then(|g| parent(rows, g, before, positions, scan))
                .and_then(|(r, _)| stored(r, 1.0))
                .ok_or(Refusal::Frame)?;
            if dot(direction(p.z_axis), direction(q.z_axis)).abs()
                >= 1.0 - EPS_AXIS_RADIAL_AGREEMENT
            {
                return Err(Refusal::Combination);
            }
        }
        _ => return Err(Refusal::Combination),
    }
    let f = stored(row, 1.0).ok_or(Refusal::Frame)?;
    for i in &row.instructions {
        if i.value != 0.0 {
            return Err(Refusal::Conflict { kind: i.kind });
        }
    }
    let origin: [f64; 3] = (*f.origin.as_raw()).into();
    let axis: [f64; 3] = direction(f.z_axis);
    let mut inputs = Vec::new();
    for i in &row.instructions {
        checked_identifiers(i)?;
        let geometry = i.parent.ok_or(Refusal::Parent {
            kind: i.kind,
            geometry: i.parent,
        })?;
        let (pick, relation, valid) = match i.kind {
            703 => {
                let (parent, target) =
                    parent(rows, geometry, before, positions, scan).ok_or(Refusal::Parent {
                        kind: i.kind,
                        geometry: i.parent,
                    })?;
                let p = stored(parent, 1.0).ok_or(Refusal::Frame)?;
                let normal: [f64; 3] = direction(p.z_axis);
                (
                    Picked::new(target),
                    Relation::Coincident,
                    agree(
                        &[
                            dot(sub(origin, (*p.origin.as_raw()).into()), normal),
                            dot(axis, normal),
                        ],
                        &[0., 0.],
                    ),
                )
            }
            702 => {
                let (_, point, direction) = exactly_one(
                    cylinders.iter().filter(|(id, _, _)| *id == geometry),
                )
                .ok_or(Refusal::Parent {
                    kind: i.kind,
                    geometry: i.parent,
                })?;
                let holder = id(row.feature).map_err(|_| Refusal::Input)?;
                let pick = names.pick(NameKind::Face, geometry, &holder);
                if !matches!(pick.target, PickTarget::Entity(_)) {
                    return Err(Refusal::Parent {
                        kind: i.kind,
                        geometry: i.parent,
                    });
                }
                let parallel = cross(axis, *direction);
                let delta = sub(origin, *point);
                let radial = cross(delta, *direction);
                let scale = origin
                    .into_iter()
                    .chain(*point)
                    .map(f64::abs)
                    .fold(1., f64::max);
                (
                    pick,
                    Relation::AxisOf,
                    agree(&parallel, &[0.; 3])
                        && radial
                            .into_iter()
                            .all(|v| v.abs() <= EPS_AXIS_RADIAL_AGREEMENT * scale),
                )
            }
            _ => return Err(Refusal::Unsupported { kind: i.kind }),
        };
        if !valid {
            return Err(Refusal::Conflict { kind: i.kind });
        }
        inputs.push(ConstructionInput {
            role: Some(InputRole {
                subject: Subject::Whole,
                relation,
            }),
            reference: Some(InputReference::Picks(
                OrderedSelection::named(Anchor::Input, vec![pick]).map_err(|_| Refusal::Input)?,
            )),
            ..ConstructionInput::new()
        });
    }
    if inputs.is_empty() {
        return Err(Refusal::Combination);
    }
    Ok(inputs)
}

fn point_sets_agree(a: &[FinitePoint3], b: &[FinitePoint3]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(a, b)| {
            agree(
                &<[f64; 3]>::from(*a.as_raw()),
                &<[f64; 3]>::from(*b.as_raw()),
            )
        })
}

fn point_values(row: &Row, scale: f64) -> Option<Vec<FinitePoint3>> {
    (row.class == 931 && !row.points.is_empty() && agree(&row.values, &row.repeated))
        .then_some(())?;
    row.points
        .iter()
        .map(|p| FinitePoint3::new(Point3::from(p.map(|v| v * scale))))
        .collect()
}

fn owned_points(scan: &ContainerScan<'_>, number: u32, scale: f64) -> Option<Vec<FinitePoint3>> {
    let points = entities::points(section(scan, "ActEntity")?, number)?;
    let entities = scan
        .features
        .entity_tables
        .iter()
        .filter(|t| t.feature_id == number)
        .flat_map(|t| &t.entries)
        .filter(|e| e.class_id() == 532)
        .map(|e| e.entity_id)
        .collect::<std::collections::BTreeSet<_>>();
    (entities.len() == points.len() && points.iter().all(|(id, _)| entities.contains(id)))
        .then_some(())?;
    points
        .iter()
        .map(|(_, p)| FinitePoint3::new(Point3::from(p.map(|v| v * scale))))
        .collect()
}

fn coordinate_frame(values: [f64; 12], scale: f64) -> Option<(FrameValue, bool)> {
    let [x, y, z, origin] = crate::vecmath::local_system_lanes(values);
    let frame = crate::decode::operation::CoordinateFrame::new(
        Point3::from(origin.map(|v| v * scale)),
        Vector3::from(x),
        Vector3::from(y),
        Vector3::from(z),
    )?
    .value();
    Some((frame, coordinate_axes_assumed(values)))
}

fn coordinate_axes_assumed(values: [f64; 12]) -> bool {
    let [xx, xy, xz, yx, yy, yz, zx, zy, zz, ox, oy, oz] = values;
    let transposed = [xx, yx, zx, xy, yy, zy, xz, yz, zz, ox, oy, oz];
    !agree(&values, &transposed)
}

fn refusal_note(feature: &FeatureId, reason: &Refusal) -> LossNote {
    let code = if matches!(reason, Refusal::Conflict { .. }) {
        CreoLossCode::FeatureDatumSourcesDiffer
    } else {
        CreoLossCode::FeatureDatumDefinitionUnread
    };
    let detail = match reason {
        Refusal::Frame => {
            "stored frame is incomplete, conflicting, invalid, mirrored, or type 535".to_owned()
        }
        Refusal::Parent { kind, geometry } => {
            format!("type {kind} parent {geometry:?} has no unique earlier compatible carrier")
        }
        Refusal::Conflict { kind } => format!("type {kind} result contradicts the stored place"),
        Refusal::Unsupported { kind } => format!("type {kind} has no checked construction rule"),
        Refusal::Reference { id } => format!("qualified reference {id} has no namespace rule"),
        Refusal::Dimension { id } => format!("dimension {id} has no established parameter binding"),
        Refusal::Combination => {
            "instruction combination has no complete checked placement rule".to_owned()
        }
        Refusal::Input => "construction input cannot be represented".to_owned(),
    };
    code.note(format!(
        "{feature}: {detail}; construction unread; valid stored place retained"
    ))
    .with_entity(feature.as_str())
}

pub(super) fn project(
    scan: &ContainerScan<'_>,
    carriers: &SourceUnitCarriers,
    names: &Names,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let mut rows = section(scan, "FeatDefsDtm")
        .map(definitions::rows)
        .unwrap_or_default();
    let positions = ir
        .design
        .features
        .iter()
        .enumerate()
        .map(|(p, f)| (f.id.clone(), p))
        .collect::<Vec<_>>();
    let coordinate_systems = section(scan, "ActEntity")
        .map(entities::coordinate_systems)
        .unwrap_or_default();
    let classes = crate::decode::sketch_transfer::recipe::FeatureSchemaClasses::new(scan);
    let scale = carriers
        .length_scale_mm()
        .map_or(1.0, cadmpeg_ir::scalar::PositiveReal::get);
    for row in &mut rows {
        if row.class != 923 {
            continue;
        }
        row.parent_compatible = classes.get(row.feature).is_some_and(|c| c.code() == 923);
        if !row.parent_compatible || !construction_geometry(scan, row.feature) {
            continue;
        }
        let actual = id(row.feature)
            .ok()
            .and_then(|id| ir.design.features.iter().find(|f| f.id == id))
            .and_then(|f| match &f.definition.operation {
                FeatureOperation::Datum(d) => match &d.element {
                    DatumElement::Plane(p) => p.resolved.as_ref(),
                    _ => None,
                },
                _ => None,
            });
        row.parent_compatible = actual
            .zip(stored(row, scale).map(|f| plane(&f)))
            .is_some_and(|(actual, defined)| planes_agree(actual, &defined));
    }
    let cylinders = ir
        .geometry
        .surfaces
        .iter()
        .filter_map(|surface| {
            let number =
                crate::identity::numbered_identity(surface.id.as_str(), "creo:visibgeom:surface#")?;
            let cadmpeg_ir::geometry::SurfaceGeometry::Solved(
                cadmpeg_ir::geometry::SolvedSurfaceGeometry::Cylinder(cylinder),
            ) = carriers.surface_geometry(surface)
            else {
                return None;
            };
            Some((
                number,
                (*cylinder.origin()).into(),
                (*cylinder.frame().axis().as_raw()).into(),
            ))
        })
        .collect::<Vec<_>>();
    for (position, feature) in ir.design.features.iter_mut().enumerate() {
        let Some(number) = feature
            .id
            .as_str()
            .strip_prefix("creo:model:feature#")
            .and_then(|n| n.parse::<u32>().ok())
        else {
            continue;
        };
        let is_plane = matches!(&feature.definition.operation,FeatureOperation::Datum(d) if matches!(d.element,DatumElement::Plane(_)));
        if !is_plane {
            if classes.get(number).is_some_and(|c| c.code() == 923) {
                let row = exactly_one(
                    rows.iter()
                        .filter(|r| r.feature == number && r.class == 923),
                );
                let resolved = row.and_then(|r| stored(r, scale)).map(|f| plane(&f));
                let mut construction = unread(resolved);
                if let Some(row) = row {
                    match plane_inputs(row, &rows, position, &positions, scan, scale) {
                        Ok(inputs) => construction.inputs = inputs,
                        Err(reason) => losses.push(refusal_note(&feature.id, &reason)),
                    }
                } else {
                    losses.push(
                        CreoLossCode::FeatureDatumDefinitionUnread
                            .note(format!(
                                "{}: no unique complete FeatDefsDtm plane definition",
                                feature.id
                            ))
                            .with_entity(feature.id.as_str()),
                    );
                }
                let options = feature
                    .definition
                    .operation
                    .native_options_mut()
                    .cloned()
                    .unwrap_or_default();
                let settings = feature
                    .definition
                    .operation
                    .source_settings_mut()
                    .cloned()
                    .unwrap_or_default();
                feature.definition.operation =
                    datum(DatumElement::Plane(construction), options, settings);
                continue;
            }
            if classes.get(number).is_some_and(|c| c.code() == 979) {
                let candidates = coordinate_systems
                    .iter()
                    .filter(|r| r.feature == number)
                    .collect::<Vec<_>>();
                let definitions = scan
                    .features
                    .definitions
                    .iter()
                    .filter(|d| d.identity.owner_feature_id() == Some(number))
                    .collect::<Vec<_>>();
                let defined = exactly_one(definitions.iter().copied())
                    .and_then(crate::placement::unique_complete_local_system)
                    .map(cadmpeg_ir::scalar::FiniteVector::get);
                let values = if candidates.is_empty() {
                    (definitions.len() <= 1).then_some(defined).flatten()
                } else {
                    exactly_one(candidates.iter().copied()).and_then(|c| c.values)
                };
                let placed = values.and_then(|v| coordinate_frame(v, scale));
                let retained_entity = !candidates.is_empty() && placed.is_some();
                let resolved = placed.or_else(|| {
                    if candidates.len() > 1 {
                        return None;
                    }
                    if !candidates.is_empty() {
                        if let Some(frame) = defined.and_then(|v| coordinate_frame(v, scale)) {
                            return Some(frame);
                        }
                    }
                    let FeatureOperation::Datum(datum) = &feature.definition.operation else {
                        return None;
                    };
                    let DatumElement::Frame(frame) = &datum.element else {
                        return None;
                    };
                    frame
                        .resolved
                        .clone()
                        .map(|frame| (frame, defined.is_some_and(coordinate_axes_assumed)))
                });
                if let Some((_, assumed)) = resolved.as_ref() {
                    if *assumed {
                        losses.push(CreoLossCode::FeatureCoordinateSystemAxesAssumed.note(format!("{}: ActEntity/local_sys triples are assumed to be frame axes; the transposed matrix differs",feature.id)).with_entity(feature.id.as_str()));
                    }
                }
                if values.zip(defined).is_some_and(|(a, b)| !agree(&a, &b)) {
                    let retained = if retained_entity {
                        "stored entity frame retained"
                    } else if resolved.is_some() {
                        "independent definition frame retained"
                    } else {
                        "no valid frame retained"
                    };
                    losses.push(
                        CreoLossCode::FeatureDatumSourcesDiffer
                            .note(format!(
                        "{}: ActEntity coordinate system differs from its definition; {retained}",
                        feature.id
                    ))
                            .with_entity(feature.id.as_str()),
                    );
                }
                let unplaced = resolved.is_none();
                let options = feature
                    .definition
                    .operation
                    .native_options_mut()
                    .cloned()
                    .unwrap_or_default();
                let settings = feature
                    .definition
                    .operation
                    .source_settings_mut()
                    .cloned()
                    .unwrap_or_default();
                feature.definition.operation = datum(
                    DatumElement::Frame(unread(resolved.map(|(f, _)| f))),
                    options,
                    settings,
                );
                losses.push(CreoLossCode::FeatureDatumDefinitionUnread.note(format!(
                    "{}: coordinate-system translation and rotation inputs are unread{}",
                    feature.id,
                    if unplaced {
                        "; local_sys is absent, repeated, incomplete, nonunit, nonorthogonal or left-handed"
                    } else if !candidates.is_empty() && !retained_entity {
                        "; entity local_sys is unread; independent definition frame retained"
                    } else {
                        ""
                    }
                )).with_entity(feature.id.as_str()));
                continue;
            }
            if classes.get(number).is_some_and(|c| c.code() == 931) {
                let row = exactly_one(
                    rows.iter()
                        .filter(|r| r.feature == number && r.class == 931),
                );
                let defined = row.and_then(|r| point_values(r, scale));
                let entity = owned_points(scan, number, scale);
                let values = match (defined, entity) {
                    (Some(a), Some(b)) if !point_sets_agree(&a, &b) => {
                        losses.push(CreoLossCode::FeatureDatumSourcesDiffer.note(format!("{}: FeatDefsDtm point transforms differ from ActEntity points; ActEntity positions retained",feature.id)).with_entity(feature.id.as_str()));
                        Some(b)
                    }
                    (Some(a), _) | (_, Some(a)) => Some(a),
                    _ => None,
                };
                if let Some(values) = values {
                    let options = feature
                        .definition
                        .operation
                        .native_options_mut()
                        .cloned()
                        .unwrap_or_default();
                    let settings = feature
                        .definition
                        .operation
                        .source_settings_mut()
                        .cloned()
                        .unwrap_or_default();
                    feature.definition.operation = datum(
                        DatumElement::Points(values.into_iter().map(|p| unread(Some(p))).collect()),
                        options,
                        settings,
                    );
                    losses.push(CreoLossCode::FeatureDatumDefinitionUnread.note(format!("{}: point positions retained; support picks, offset dimensions and type-803 parameters are not fully checked",feature.id)).with_entity(feature.id.as_str()));
                } else {
                    losses.push(CreoLossCode::FeatureDatumDefinitionUnread.note(format!("{}: no unique complete FeatDefsDtm transforms or owned ActEntity point group",feature.id)).with_entity(feature.id.as_str()));
                }
                continue;
            }
            if classes.get(number).is_some_and(|c| c.code() == 949)
                && matches!(
                    feature.definition.operation,
                    FeatureOperation::Native { .. }
                )
            {
                losses.push(CreoLossCode::FeatureDatumDefinitionUnread.note(format!("{}: datum curve component ownership, parameterization and end constraints are unread; native curve retained",feature.id)).with_entity(feature.id.as_str()));
                continue;
            }
            if let Some(row) = (classes.get(number).is_some_and(|c| c.code() == 926))
                .then(|| {
                    exactly_one(
                        rows.iter()
                            .filter(|r| r.feature == number && r.class == 926),
                    )
                })
                .flatten()
            {
                let resolved = stored(row, scale).map(|f| AxisValue {
                    origin: f.origin,
                    direction: f.z_axis,
                });
                let mut axis = unread(resolved);
                match axis_inputs(row, &rows, position, &positions, scan, names, &cylinders) {
                    Ok(inputs) => axis.inputs = inputs,
                    Err(reason) => losses.push(refusal_note(&feature.id, &reason)),
                }
                let options = feature
                    .definition
                    .operation
                    .native_options_mut()
                    .cloned()
                    .unwrap_or_default();
                let settings = feature
                    .definition
                    .operation
                    .source_settings_mut()
                    .cloned()
                    .unwrap_or_default();
                feature.definition.operation = datum(DatumElement::Axis(axis), options, settings);
            } else if scan.features.rows.iter().any(|r| {
                r.feature_id == number && r.root_schema_class.is_some_and(|c| c.code() == 926)
            }) && !matches!(feature.definition.operation, FeatureOperation::Sketch(_))
            {
                losses.push(CreoLossCode::FeatureDatumDefinitionUnread.note(format!("{}: class-926 row has no unique axis definition or section; axis direction and inputs are unread",feature.id)).with_entity(feature.id.as_str()));
            }
            continue;
        }
        let candidates = rows
            .iter()
            .filter(|r| r.feature == number && r.class == 923)
            .collect::<Vec<_>>();
        let row = exactly_one(candidates.iter().copied());
        let Some(row) = row else {
            losses.push(
                CreoLossCode::FeatureDatumDefinitionUnread
                    .note(format!(
                        "{}: FeatDefsDtm has no unique read plane definition",
                        feature.id
                    ))
                    .with_entity(feature.id.as_str()),
            );
            continue;
        };
        let FeatureOperation::Datum(datum) = &mut feature.definition.operation else {
            continue;
        };
        let DatumElement::Plane(construction) = &mut datum.element else {
            continue;
        };
        let authoritative = construction_geometry(scan, number);
        let geometry_unread = authoritative && construction.resolved.is_none();
        let defined = stored(row, scale).map(|f| plane(&f));
        let conflict = authoritative
            && construction
                .resolved
                .as_ref()
                .zip(defined.as_ref())
                .is_some_and(|(stored, defined)| !planes_agree(stored, defined));
        if !authoritative || construction.resolved.is_none() {
            if let Some(defined) = defined {
                construction.resolved = Some(defined);
            }
        }
        if geometry_unread {
            construction.inputs =
                unread::<cadmpeg_ir::design::construction::kinds::Plane>(None).inputs;
            losses.push(CreoLossCode::FeatureDatumDefinitionUnread.note(format!("{}: construction-geometry placement is unread; independent definition placement retained with unread inputs", feature.id)).with_entity(feature.id.as_str()));
            continue;
        }
        if conflict {
            construction.inputs =
                unread::<cadmpeg_ir::design::construction::kinds::Plane>(None).inputs;
            losses.push(CreoLossCode::FeatureDatumSourcesDiffer.note(format!(
                "{}: construction-geometry frame differs from FeatDefsDtm; stored construction geometry retained with unread inputs", feature.id
            )).with_entity(feature.id.as_str()));
            continue;
        }
        match plane_inputs(row, &rows, position, &positions, scan, scale) {
            Ok(inputs) => construction.inputs = inputs,
            Err(reason) => {
                construction.inputs =
                    unread::<cadmpeg_ir::design::construction::kinds::Plane>(None).inputs;
                losses.push(refusal_note(&feature.id, &reason));
            }
        }
    }
}

#[cfg(test)]
mod tests;
