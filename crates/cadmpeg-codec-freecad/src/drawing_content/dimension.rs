// SPDX-License-Identifier: Apache-2.0
//! Exact dimension measurements from persisted reference geometry.

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use cadmpeg_ir::drawings::DrawingDefinition;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FiniteVector;
use std::collections::{BTreeMap, BTreeSet};

use super::{property, Properties};
use crate::annotation::{dimension_type, enumeration_entry, enumeration_property, DimensionType};
use crate::brep::{
    parse_reference_payload, Tables, TextCurve, TextEdgeRepresentation, TextTShapeGeometry,
};
use crate::facts::attribute;
use crate::loss::FreecadLossCode;
use crate::native::{AnnotationRuntimeType, ObjectRecord};

/// What a dimension's saved reference geometry states: the value the
/// dimension measures, and its end anchors in the frame of its view.
pub(crate) struct Measurement {
    pub(crate) value: Option<FiniteReal>,
    pub(crate) anchors: Vec<FiniteVector<2>>,
}

/// Measures the dimensions whose saved reference geometry is that of their
/// view's current sources, by object id.
pub(super) fn measure(
    ctx: &DecodeContext<'_>,
    ir: &cadmpeg_ir::CadIr,
    objects: &[ObjectRecord],
    properties: &Properties<'_>,
    entries: &BTreeMap<String, View<'_>>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<String, Measurement>, CodecError> {
    let mut measurements = BTreeMap::new();
    let dimensions = objects
        .iter()
        .filter(|object| {
            AnnotationRuntimeType::from_label(&object.type_name)
                .is_some_and(AnnotationRuntimeType::is_dimension)
        })
        .collect::<Vec<_>>();
    if dimensions.is_empty() {
        return Ok(measurements);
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
    for object in dimensions {
        let owner = object.id().as_str();
        if property(properties, owner, "SavedGeometry")?
            .is_some_and(|saved| empty_cache(saved, entries))
        {
            continue;
        }
        if object.type_name != "TechDraw::DrawViewDimension" {
            losses.push(
                FreecadLossCode::DrawingDimensionGeometryNotTransferred.note(format!(
                    "{owner}: dimension family has no admitted measurement or reference anchors"
                )),
            );
            continue;
        }
        let owned = properties.get(owner).map_or(&[][..], Vec::as_slice);
        let kind = dimension_type(ctx, owned)?;
        match exact_reference(ctx, &measures, properties, owner, entries, &kind, &sources) {
            Ok(Some(measurement)) => {
                measurements.insert(owner.to_owned(), measurement);
            }
            Ok(None) => losses.push(
                FreecadLossCode::DrawingDimensionGeometryNotTransferred.note(format!(
                    "{owner}: the saved reference geometry states no value and no anchors"
                )),
            ),
            Err(CodecError::ResourceLimit(error)) => return Err(CodecError::ResourceLimit(error)),
            Err(error) => losses.push(
                FreecadLossCode::DrawingDimensionGeometryNotTransferred.note(format!(
                    "{owner}: saved reference geometry is invalid: {error}"
                )),
            ),
        }
    }
    Ok(measurements)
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

struct MeasureView {
    direction: cadmpeg_ir::units::NonzeroVector<3>,
    x_direction: cadmpeg_ir::units::NonzeroVector<3>,
    upright: bool,
}

/// The `TechDraw::DrawViewPart` views by object.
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
        let rotation = property(properties, object, "Rotation")?
            .and_then(|property| attribute(property, "Float"))
            .and_then(|text| text.parse::<f64>().ok());
        views.insert(
            object.to_owned(),
            MeasureView {
                direction,
                x_direction,
                upright: rotation == Some(0.0),
            },
        );
    }
    Ok(views)
}

fn exact_reference(
    ctx: &DecodeContext<'_>,
    measures: &BTreeMap<String, MeasureView>,
    properties: &Properties<'_>,
    owner: &str,
    entries: &BTreeMap<String, cadmpeg_core::decode::View<'_>>,
    kind: &DimensionType,
    sources: &super::reference::Sources<'_>,
) -> Result<Option<Measurement>, CodecError> {
    let owned = properties.get(owner).map_or(&[][..], Vec::as_slice);
    let measure = enumeration_property(ctx, owned, "MeasureType")?;
    if enumeration_entry(measure.as_ref(), &["True", "Projected"]) != Some("Projected") {
        return Ok(None);
    }
    let Some(reference) = property(properties, owner, "References2D")? else {
        return Ok(None);
    };
    let required_references = if *kind == DimensionType::Angle { 2 } else { 1 };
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
        payloads.push(parse_reference_payload(name, view.window())?);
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
    let anchors = |points: [[f64; 2]; 2]| {
        points
            .map(|[x, y]| FiniteVector::new([x, -y]))
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .unwrap_or_default()
    };
    let measured = match (kind, curves.as_slice()) {
        (
            DimensionType::Distance | DimensionType::DistanceX | DimensionType::DistanceY,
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
                DimensionType::Distance => Some(delta[0].hypot(delta[1])),
                DimensionType::DistanceX if view.upright => Some(delta[0].abs()),
                DimensionType::DistanceY if view.upright => Some(delta[1].abs()),
                _ => None,
            };
            Some(Measurement {
                value: value.and_then(FiniteReal::new),
                anchors: anchors(points),
            })
        }
        (
            DimensionType::Radius | DimensionType::Diameter,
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
            let first = if *kind == DimensionType::Diameter {
                [center[0] - delta[0], center[1] - delta[1]]
            } else {
                center
            };
            let second = [center[0] + delta[0], center[1] + delta[1]];
            let value = if *kind == DimensionType::Diameter {
                2.0 * radius.get()
            } else {
                radius.get()
            };
            Some(Measurement {
                value: FiniteReal::new(value),
                anchors: if range[0].get() == 0.0 && range[1].get() == std::f64::consts::TAU {
                    anchors([first, second])
                } else {
                    Vec::new()
                },
            })
        }
        (
            DimensionType::Angle,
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
            Some(Measurement {
                value: FiniteReal::new(std::f64::consts::FRAC_PI_2),
                anchors: Vec::new(),
            })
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
