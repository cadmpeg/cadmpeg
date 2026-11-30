// SPDX-License-Identifier: Apache-2.0
//! Exact dimension measurements from persisted reference geometry.

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use cadmpeg_ir::drawings::DrawingDefinition;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::semantic_annotations::AnnotationDimensionKind as DimensionKind;
use cadmpeg_ir::units::FiniteVector;
use std::collections::{BTreeMap, BTreeSet};

use super::{property, Properties};
use crate::brep::{
    parse_reference_payload, Tables, TextCurve, TextEdgeRepresentation, TextTShapeGeometry,
};
use crate::loss::FreecadLossCode;
use crate::native::ObjectRecord;

pub(super) fn transfer(
    ir: &mut cadmpeg_ir::CadIr,
    objects: &[ObjectRecord],
    properties: &Properties<'_>,
    entries: &BTreeMap<String, View<'_>>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if !ir.model.semantic_annotations.iter().any(|annotation| {
        annotation.kind == cadmpeg_ir::semantic_annotations::SemanticAnnotationKind::Dimension
    }) {
        return Ok(());
    }
    let measures = measure_views(ir, objects, properties)?;
    let sources = super::reference::Sources::new(
        &ir.geometry.curves,
        &ir.geometry.edges,
        &ir.geometry.vertices,
        &ir.geometry.points,
        &ir.geometry.surfaces,
        &ir.geometry.faces,
        ir.geometry
            .bodies
            .iter()
            .all(|body| body.transform.is_none()),
    );
    for annotation in &mut ir.model.semantic_annotations {
        if annotation.kind != cadmpeg_ir::semantic_annotations::SemanticAnnotationKind::Dimension {
            continue;
        }
        let owner = annotation.object.as_str();
        if property(properties, owner, "SavedGeometry")?
            .is_some_and(|saved| empty_cache(saved, entries))
        {
            continue;
        }
        if annotation.runtime_type.as_deref() != Some("TechDraw::DrawViewDimension") {
            losses.push(
                FreecadLossCode::DrawingDimensionGeometryNotTransferred.note(format!(
                    "{owner}: dimension family has no admitted measurement or reference anchors"
                )),
            );
            continue;
        }
        let Some(kind) = annotation.dimension_kind.as_ref() else {
            losses.push(
                FreecadLossCode::DrawingDimensionGeometryNotTransferred
                    .note(format!("{owner}: dimension kind is absent")),
            );
            continue;
        };
        let measured = match exact_reference(&measures, properties, owner, entries, kind, &sources)
        {
            Ok(measured) => measured,
            Err(CodecError::ResourceLimit(error)) => return Err(CodecError::ResourceLimit(error)),
            Err(error) => {
                losses.push(
                    FreecadLossCode::DrawingDimensionGeometryNotTransferred.note(format!(
                        "{owner}: saved reference geometry is invalid: {error}"
                    )),
                );
                continue;
            }
        };
        if let Some((value, anchors)) = measured {
            annotation.value = Some(value);
            if anchors.is_empty() && *kind != DimensionKind::Angle {
                losses.push(FreecadLossCode::DimensionAnchorsNotTransferred.note(format!("{owner}: exact value retained without admitted page-space reference anchors")));
            }
            annotation.reference_anchors = anchors;
        } else {
            losses.push(FreecadLossCode::DrawingDimensionGeometryNotTransferred.note(format!("{owner}: no exact admitted saved reference geometry and page placement; value and anchors remain absent")));
        }
    }
    if ir.model.semantic_annotations.iter().any(|annotation| {
        annotation.reference_anchors.len() > annotation.admitted_reference_anchors()
    }) {
        return Err(CodecError::malformed("invalid dimension reference anchors"));
    }
    Ok(())
}

fn empty_cache(
    saved: &crate::native::PropertyRecord,
    entries: &BTreeMap<String, View<'_>>,
) -> bool {
    saved.type_name == "Part::PropertyTopoShapeList"
        && saved.side_entries().iter().all(|name| {
            entries
                .get(name.as_str())
                .and_then(|view| std::str::from_utf8(view.window()).ok())
                .and_then(|text| text.split_once("TShapes"))
                .is_some_and(|(_, tail)| tail.split_whitespace().eq(["0", "*"]))
        })
}

type ReferenceMeasurement = (FiniteReal, Vec<FiniteVector<2>>);

struct MeasureView {
    direction: cadmpeg_ir::units::NonzeroVector<3>,
    x_direction: cadmpeg_ir::units::NonzeroVector<3>,
    scale: Option<cadmpeg_ir::scalar::PositiveReal>,
    position: Option<FiniteVector<2>>,
    rotation: Option<f64>,
}

/// The `TechDraw::DrawViewPart` views by object, each with its stored place
/// on the page. A view that a group or a clip lists is not placed on the
/// page.
fn measure_views(
    ir: &cadmpeg_ir::CadIr,
    objects: &[ObjectRecord],
    properties: &Properties<'_>,
) -> Result<BTreeMap<String, MeasureView>, CodecError> {
    let parts = objects
        .iter()
        .filter(|object| object.type_name == "TechDraw::DrawViewPart")
        .map(|object| object.id().as_str())
        .collect::<BTreeSet<_>>();
    let inside = ir
        .model
        .drawings
        .iter()
        .flat_map(|drawing| match &drawing.definition {
            DrawingDefinition::ProjectionGroup(group) => group.items.as_slice(),
            DrawingDefinition::Clip(clip) => clip.items.as_slice(),
            _ => &[],
        })
        .map(|item| &item.drawing)
        .collect::<BTreeSet<_>>();
    let mut views = BTreeMap::new();
    for drawing in &ir.model.drawings {
        let DrawingDefinition::View(view) = &drawing.definition else {
            continue;
        };
        let Some(object) = drawing.native_ref.as_ref().map(Identity::as_str) else {
            continue;
        };
        let (Some(direction), Some(x_direction)) = (view.direction, view.x_direction) else {
            continue;
        };
        if !parts.contains(object) {
            continue;
        }
        let stored = |name: &str| -> Result<Option<f64>, CodecError> {
            Ok(property(properties, object, name)?
                .and_then(|property| property.values().first())
                .and_then(|value| value.attributes.get("value"))
                .and_then(|value| value.parse().ok()))
        };
        let position = stored("X")?
            .zip(stored("Y")?)
            .filter(|_| !inside.contains(&drawing.id))
            .and_then(|(x, y)| FiniteVector::new([x, y]));
        views.insert(
            object.to_owned(),
            MeasureView {
                direction,
                x_direction,
                scale: view.scale,
                position,
                rotation: stored("Rotation")?.map(f64::to_radians),
            },
        );
    }
    Ok(views)
}

fn exact_reference(
    measures: &BTreeMap<String, MeasureView>,
    properties: &Properties<'_>,
    owner: &str,
    entries: &BTreeMap<String, cadmpeg_core::decode::View<'_>>,
    kind: &DimensionKind,
    sources: &super::reference::Sources<'_>,
) -> Result<Option<ReferenceMeasurement>, CodecError> {
    for flag in ["Arbitrary", "Inverted", "AngleOverride"] {
        if !is_false(properties, owner, flag)? {
            return Ok(None);
        }
    }
    if selected_integer(properties, owner, "MeasureType")? != Some("1") {
        return Ok(None);
    }
    let Some(reference) = property(properties, owner, "References2D")? else {
        return Ok(None);
    };
    let required_references = if *kind == DimensionKind::Angle { 2 } else { 1 };
    let Some(Some(link)) = reference.links().first() else {
        return Ok(None);
    };
    let mut count = 0_usize;
    let mut selectors = Vec::new();
    for target in reference.links() {
        let Some(target) = target else {
            return Ok(None);
        };
        if target.document().is_some() || target.object() != link.object() {
            return Ok(None);
        }
        if target.subelements().iter().any(|name| {
            name.strip_prefix("Edge")
                .is_none_or(|index| index.parse::<usize>().is_err())
        }) {
            return Ok(None);
        }
        let Some(total) = count.checked_add(target.subelements().len()) else {
            return Ok(None);
        };
        count = total;
        selectors.extend(target.subelements().iter().map(String::as_str));
    }
    if reference.type_name != "App::PropertyLinkSubList" || count != required_references {
        return Ok(None);
    }
    let Some(object) = link.object() else {
        return Ok(None);
    };
    let Some(view) = measures.get(object) else {
        return Ok(None);
    };
    let rotation = view.rotation;
    if matches!(
        kind,
        DimensionKind::HorizontalDistance | DimensionKind::VerticalDistance
    ) && rotation != Some(0.0)
    {
        return Ok(None);
    }
    if !is_false(properties, object, "Perspective")? {
        return Ok(None);
    }
    let Some(saved) = property(properties, owner, "SavedGeometry")? else {
        return Ok(None);
    };
    if saved.type_name != "Part::PropertyTopoShapeList" {
        return Ok(None);
    }
    let mut payloads = Vec::new();
    for name in saved.side_entries() {
        let Some(view) = entries.get(name) else {
            return Ok(None);
        };
        payloads.push(parse_reference_payload(name, *view)?);
    }
    let mut curves = Vec::new();
    for payload in &payloads {
        let Some(tables) = Tables::from_shape(payload) else {
            return Ok(None);
        };
        let [root_use] = tables.roots else {
            return Ok(None);
        };
        if root_use.location.resolve(tables.locations)?
            != cadmpeg_ir::transform::Transform::identity()
        {
            return Ok(None);
        }
        let root = tables.tshapes.resolve(root_use.shape)?;
        let TextTShapeGeometry::Edge {
            degenerated: false,
            representations,
            ..
        } = &root.geometry
        else {
            return Ok(None);
        };
        let [TextEdgeRepresentation::Curve3d {
            curve,
            location: 0,
            parameter_range,
        }] = representations.as_slice()
        else {
            return Ok(None);
        };
        let Some(curve) = curve
            .checked_sub(1)
            .and_then(|index| tables.curves.get(index))
        else {
            return Ok(None);
        };
        curves.push((curve, *parameter_range));
    }
    let Some(source) = property(properties, object, "Source")? else {
        return Ok(None);
    };
    let Some(owners) = source
        .links()
        .iter()
        .map(|link| {
            link.as_ref()
                .filter(|link| link.document().is_none() && link.subelements().is_empty())
                .and_then(crate::native::LinkTarget::object)
        })
        .collect::<Option<Vec<_>>>()
    else {
        return Ok(None);
    };
    let Some(projection) = sources.project(&view.direction, &view.x_direction, &owners) else {
        return Ok(None);
    };
    if curves.len() != selectors.len()
        || curves
            .iter()
            .any(|(curve, range)| !projection.contains(curve, *range))
    {
        return Ok(None);
    }
    let page = |points: [[f64; 2]; 2]| {
        let (Some(position), Some(scale), Some(0.0)) = (view.position, view.scale, rotation) else {
            return Vec::new();
        };
        let points = points.map(|point| {
            FiniteVector::new([
                position[0] + scale.get() * point[0],
                position[1] - scale.get() * point[1],
            ])
        });
        let [Some(first), Some(second)] = points else {
            return Vec::new();
        };
        vec![first, second]
    };
    let measured = match (kind, curves.as_slice()) {
        (
            DimensionKind::Distance
            | DimensionKind::HorizontalDistance
            | DimensionKind::VerticalDistance,
            [(TextCurve::Line { origin, direction }, range)],
        ) => {
            let origin = origin.get();
            let direction = direction.get();
            if origin.z != 0.0 || direction.z != 0.0 {
                return Ok(None);
            }
            let points = range.map(|parameter| {
                [
                    origin.x + direction.x * parameter.get(),
                    origin.y + direction.y * parameter.get(),
                ]
            });
            let delta = [points[1][0] - points[0][0], points[1][1] - points[0][1]];
            let value = match kind {
                DimensionKind::Distance => delta[0].hypot(delta[1]),
                DimensionKind::HorizontalDistance => delta[0].abs(),
                DimensionKind::VerticalDistance => delta[1].abs(),
                _ => return Ok(None),
            };
            FiniteReal::new(value).map(|value| (value, page(points)))
        }
        (
            DimensionKind::Radius | DimensionKind::Diameter,
            [(
                TextCurve::Circle {
                    center,
                    axis,
                    ref_direction,
                    radius,
                },
                range,
            )],
        ) => {
            let center = center.get();
            let axis = axis.get();
            let direction = ref_direction.get();
            if center.z != 0.0
                || axis.x != 0.0
                || axis.y != 0.0
                || axis.z.abs() != 1.0
                || direction.z != 0.0
                || direction.x.hypot(direction.y) != 1.0
                || radius.get() <= 0.0
            {
                return Ok(None);
            }
            let center = [center.x, center.y];
            let delta = [radius.get() * direction.x, radius.get() * direction.y];
            let first = if *kind == DimensionKind::Diameter {
                [center[0] - delta[0], center[1] - delta[1]]
            } else {
                center
            };
            let second = [center[0] + delta[0], center[1] + delta[1]];
            let value = if *kind == DimensionKind::Diameter {
                2.0 * radius.get()
            } else {
                radius.get()
            };
            FiniteReal::new(value).map(|value| {
                let anchors = if range[0].get() == 0.0 && range[1].get() == std::f64::consts::TAU {
                    page([first, second])
                } else {
                    Vec::new()
                };
                (value, anchors)
            })
        }
        (
            DimensionKind::Angle,
            [(
                TextCurve::Line {
                    direction: first, ..
                },
                _,
            ), (
                TextCurve::Line {
                    direction: second, ..
                },
                _,
            )],
        ) => {
            let first = first.get();
            let second = second.get();
            if first.z != 0.0 || second.z != 0.0 {
                return Ok(None);
            }
            let cross = first.x * second.y - first.y * second.x;
            let dot = first.x * second.x + first.y * second.y;
            if dot != 0.0 || !cross.is_finite() || cross <= 0.0 {
                return Ok(None);
            }
            FiniteReal::new(std::f64::consts::FRAC_PI_2).map(|value| (value, Vec::new()))
        }
        _ => None,
    };
    Ok(measured)
}

fn is_false(properties: &Properties<'_>, owner: &str, name: &str) -> Result<bool, CodecError> {
    let Some(property) = property(properties, owner, name)? else {
        return Ok(false);
    };
    let [value] = property.values() else {
        return Ok(false);
    };
    Ok(property.type_name == "App::PropertyBool"
        && value.tag == "Bool"
        && value.attributes.len() == 1
        && value
            .attributes
            .get("value")
            .is_some_and(|value| value == "false")
        && value
            .text
            .as_ref()
            .is_none_or(|text| text.trim().is_empty()))
}

fn selected_integer<'a>(
    properties: &Properties<'a>,
    owner: &str,
    name: &str,
) -> Result<Option<&'a str>, CodecError> {
    let Some(property) = property(properties, owner, name)? else {
        return Ok(None);
    };
    if property.type_name != "App::PropertyEnumeration" {
        return Ok(None);
    }
    let [selected] = property.values() else {
        return Ok(None);
    };
    if selected.tag != "Integer"
        || selected.attributes.len() != 1
        || selected
            .text
            .as_ref()
            .is_some_and(|text| !text.trim().is_empty())
    {
        return Ok(None);
    }
    Ok(selected.attributes.get("value").map(String::as_str))
}
