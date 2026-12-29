// SPDX-License-Identifier: Apache-2.0
//! Exact dimension measurements from persisted reference geometry.

use cadmpeg_core::decode::View;
use cadmpeg_core::CodecError;

use cadmpeg_ir::drawings::DrawingDefinition;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::scalar::FiniteVector;
use cadmpeg_ir::transform::Transform;
use std::collections::{BTreeMap, BTreeSet};

use super::reference::{near, Projection, POINT_TOLERANCE};
use super::{property, Properties};
use crate::annotation::pmi::Measurement;
use crate::annotation::{dimension_type, DimensionType};
use crate::brep::parse_shape_payload;
use crate::enumeration::Enumeration;
use crate::facts::attribute;
use crate::loss::FreecadLossCode;
use crate::native::{AnnotationRuntimeType, ObjectRecord};
use cadmpeg_brep::{Tables, TextCurve, TextEdgeRepresentation, TextTShapeGeometry};

pub(super) fn measure(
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
    let measures = measure_views(ir, objects, properties);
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
        if property(properties, owner, "SavedGeometry")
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
        let kind = dimension_type(owned);
        match exact_reference(&measures, properties, owner, entries, &kind, &sources) {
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
    direction: cadmpeg_ir::scalar::NonzeroVector<3>,
    x_direction: cadmpeg_ir::scalar::NonzeroVector<3>,
    rotation: Option<f64>,
}

impl MeasureView {
    fn on_sheet(&self, [x, y]: [f64; 2]) -> Option<[f64; 2]> {
        let rotation = self.rotation?;
        if rotation == 0.0 {
            return Some([x, y]);
        }
        let (sin, cos) = rotation.to_radians().portable_sin_cos();
        Some([x * cos + y * sin, y * cos - x * sin])
    }
}

enum Saved<'a> {
    Vertex([f64; 2]),
    Line([[f64; 2]; 2]),
    Edge(&'a TextCurve, [FiniteReal; 2]),
}

impl Saved<'_> {
    fn is_named_by(&self, selector: &str) -> bool {
        let family = match self {
            Self::Vertex(_) => "Vertex",
            Self::Line(_) | Self::Edge(..) => "Edge",
        };
        selector
            .strip_prefix(family)
            .is_some_and(|index| index.parse::<usize>().is_ok())
    }

    fn is_in(&self, projection: &Projection) -> bool {
        match self {
            Self::Vertex(point) => projection.has_point(*point),
            Self::Line(ends) => projection.has_line(*ends),
            Self::Edge(curve, range) => projection.contains(curve, *range),
        }
    }
}

fn placed(location: &Transform, point: Point3) -> Option<[f64; 2]> {
    let point = location.apply_point(point)?.get();
    (point.z == 0.0).then_some([point.x, point.y])
}

struct Connection {
    points: [[f64; 2]; 2],
    only: bool,
}

fn connection(first: &Saved<'_>, second: &Saved<'_>) -> Option<Connection> {
    let pairs = match (first, second) {
        (Saved::Vertex(first), Saved::Vertex(second)) => vec![[*first, *second]],
        (Saved::Vertex(first), Saved::Line(second)) => {
            vec![[*first, foot(*first, *second, false)?]]
        }
        (Saved::Line(first), Saved::Vertex(second)) => {
            vec![[foot(*second, *first, false)?, *second]]
        }
        (Saved::Line(first), Saved::Line(second)) => {
            if separates(*first, *second) && separates(*second, *first) {
                return None;
            }
            let mut pairs = Vec::with_capacity(4);
            for point in *first {
                pairs.push([point, foot(point, *second, true)?]);
            }
            for point in *second {
                pairs.push([foot(point, *first, true)?, point]);
            }
            pairs
        }
        _ => return None,
    };
    let length = |[first, second]: [[f64; 2]; 2]| {
        let [x, y] = between(first, second);
        x.hypot(y)
    };
    let points = pairs
        .iter()
        .copied()
        .min_by(|first, second| length(*first).total_cmp(&length(*second)))?;
    let only = pairs.iter().all(|pair| {
        length(*pair) - length(points) > POINT_TOLERANCE
            || near(pair[0], points[0]) && near(pair[1], points[1])
    });
    Some(Connection { points, only })
}

fn is_distance(kind: &DimensionType) -> bool {
    matches!(
        kind,
        DimensionType::Distance | DimensionType::DistanceX | DimensionType::DistanceY
    )
}

fn between(from: [f64; 2], to: [f64; 2]) -> [f64; 2] {
    [to[0] - from[0], to[1] - from[1]]
}

fn foot(point: [f64; 2], segment: [[f64; 2]; 2], bounded: bool) -> Option<[f64; 2]> {
    let [start, end] = segment;
    let along = between(start, end);
    let offset = between(start, point);
    let at =
        (offset[0] * along[0] + offset[1] * along[1]) / (along[0] * along[0] + along[1] * along[1]);
    if !at.is_finite() {
        return None;
    }
    Some(match at {
        at if bounded && at <= 0.0 => start,
        at if bounded && at >= 1.0 => end,
        at => [start[0] + at * along[0], start[1] + at * along[1]],
    })
}

fn separates(by: [[f64; 2]; 2], segment: [[f64; 2]; 2]) -> bool {
    let along = between(by[0], by[1]);
    let [first, second] = segment.map(|point| {
        let offset = between(by[0], point);
        along[0] * offset[1] - along[1] * offset[0]
    });
    first < 0.0 && second > 0.0 || first > 0.0 && second < 0.0
}

fn measure_views(
    ir: &cadmpeg_ir::CadIr,
    objects: &[ObjectRecord],
    properties: &Properties<'_>,
) -> BTreeMap<String, MeasureView> {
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
        let rotation = property(properties, object, "Rotation")
            .and_then(|property| attribute(property, "Float"))
            .and_then(|text| text.parse::<f64>().ok());
        views.insert(
            object.to_owned(),
            MeasureView {
                direction,
                x_direction,
                rotation: rotation.filter(|rotation| rotation.is_finite()),
            },
        );
    }
    views
}

fn exact_reference(
    measures: &BTreeMap<String, MeasureView>,
    properties: &Properties<'_>,
    owner: &str,
    entries: &BTreeMap<String, cadmpeg_core::decode::View<'_>>,
    kind: &DimensionType,
    sources: &super::reference::Sources<'_>,
) -> Result<Option<Measurement>, CodecError> {
    let owned = properties.get(owner).map_or(&[][..], Vec::as_slice);
    let measure = Enumeration::named(owned, "MeasureType");
    if measure.and_then(|measure| measure.entry(&["True", "Projected"])) != Some("Projected") {
        return Ok(None);
    }
    let Some(reference) = property(properties, owner, "References2D") else {
        return Ok(None);
    };
    let admitted_references = match kind {
        DimensionType::Angle => 2..=2,
        kind if is_distance(kind) => 1..=2,
        _ => 1..=1,
    };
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
        let Some(total) = count.checked_add(target.subelements().len()) else {
            return Ok(None);
        };
        count = total;
        selectors.extend(target.subelements().iter().map(String::as_str));
    }
    if reference.type_name != "App::PropertyLinkSubList" || !admitted_references.contains(&count) {
        return Ok(None);
    }
    let Some(object) = link.object() else {
        return Ok(None);
    };
    let Some(view) = measures.get(object) else {
        return Ok(None);
    };
    if !is_false(properties, object, "Perspective") {
        return Ok(None);
    }
    let Some(saved) = property(properties, owner, "SavedGeometry") else {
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
        payloads.push(parse_shape_payload(name, view.window())?);
    }
    let mut elements = Vec::new();
    for payload in &payloads {
        let Some(tables) = Tables::from_shape(payload) else {
            return Ok(None);
        };
        let [root_use] = tables.roots else {
            return Ok(None);
        };
        let location = root_use.location.resolve(tables.locations)?;
        let root = tables.tshapes.resolve(root_use.shape)?;
        if let TextTShapeGeometry::Vertex { point, .. } = &root.geometry {
            let Some(point) = placed(&location, point.get()) else {
                return Ok(None);
            };
            elements.push(Saved::Vertex(point));
            continue;
        }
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
        elements.push(match curve {
            TextCurve::Line { origin, direction } if is_distance(kind) => {
                let (origin, direction) = (origin.get(), direction.get());
                let [Some(start), Some(end)] = parameter_range.map(|parameter| {
                    let along = direction.scale(parameter.get());
                    placed(&location, origin + along)
                }) else {
                    return Ok(None);
                };
                Saved::Line([start, end])
            }
            _ if location == Transform::identity() => Saved::Edge(curve, *parameter_range),
            _ => return Ok(None),
        });
    }
    let Some(source) = property(properties, object, "Source") else {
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
    if elements.len() != selectors.len()
        || !elements
            .iter()
            .zip(&selectors)
            .all(|(element, selector)| element.is_named_by(selector) && element.is_in(&projection))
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
    let distance = |points: [[f64; 2]; 2]| {
        let delta = between(points[0], points[1]);
        let value = match kind {
            DimensionType::Distance => Some(delta[0].hypot(delta[1])),
            DimensionType::DistanceX => view.on_sheet(delta).map(|[x, _]| x.abs()),
            DimensionType::DistanceY => view.on_sheet(delta).map(|[_, y]| y.abs()),
            _ => None,
        };
        value.and_then(FiniteReal::new)
    };
    let measured = match (kind, elements.as_slice()) {
        (_, [Saved::Line(points)]) => Some(Measurement {
            value: distance(*points),
            anchors: anchors(*points),
        }),
        (_, [first, second]) if is_distance(kind) => {
            connection(first, second).map(|Connection { points, only }| Measurement {
                value: distance(points),
                anchors: if only && !near(points[0], points[1]) {
                    anchors(points)
                } else {
                    Vec::new()
                },
            })
        }
        (
            DimensionType::Radius | DimensionType::Diameter,
            [Saved::Edge(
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
            [Saved::Edge(
                TextCurve::Line {
                    direction: first, ..
                },
                _,
            ), Saved::Edge(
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
    Ok(measured.filter(|measured| measured.value.is_some() || !measured.anchors.is_empty()))
}

fn is_false(properties: &Properties<'_>, owner: &str, name: &str) -> bool {
    let Some(property) = property(properties, owner, name) else {
        return false;
    };
    let [value] = property.values() else {
        return false;
    };
    property.type_name == "App::PropertyBool"
        && value.tag == "Bool"
        && value.attributes.len() == 1
        && value
            .attributes
            .get("value")
            .and_then(|value| crate::native::parse_bool(value))
            == Some(false)
        && value
            .text
            .as_ref()
            .is_none_or(|text| text.trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::is_false;
    use crate::native::{
        ObjectRecord, PropertyBody, PropertyFamily, PropertyRecord, RetainedXml, ValueRecord,
    };
    use cadmpeg_core::decode::View;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::drawings::{Drawing, DrawingDefinition, View as DrawingView};
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{CurveId, DrawingId, EdgeId, Identity, PointId, VertexId};
    use cadmpeg_ir::math::{Point3, Vector3};
    use cadmpeg_ir::scalar::{FinitePoint3, FiniteReal, NonzeroVector};
    use cadmpeg_ir::topology::{Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
    use std::collections::BTreeMap;

    fn obj(name: &str, type_name: &str, order: usize) -> ObjectRecord {
        ObjectRecord {
            identity: crate::native::object_identity::ObjectIdentity::from_name(name.to_owned()),
            type_name: type_name.to_owned(),
            persistent_id: None,
            view_type: None,
            attributes: BTreeMap::new(),
            dependencies: Vec::new(),
            dependency_allow_partial: None,
            order,
            data: None,
        }
    }

    fn prop(
        owner: &str,
        name: &str,
        type_name: &str,
        values: Vec<ValueRecord>,
        links: Vec<Option<crate::native::LinkTarget>>,
        side_entries: Vec<String>,
    ) -> PropertyRecord {
        PropertyRecord {
            id: format!("{owner}.{name}"),
            owner: owner.to_owned(),
            name: name.to_owned(),
            type_name: type_name.to_owned(),
            family: PropertyFamily::Unknown,
            status: None,
            order: 0,
            body: PropertyBody::Persisted {
                values,
                links,
                side_entries,
                dynamic: None,
            },
            xml: RetainedXml::from_text("<Property/>".to_owned(), 0).unwrap(),
        }
    }

    fn val(tag: &str, attrs: &[(&str, &str)]) -> ValueRecord {
        ValueRecord {
            tag: tag.to_owned(),
            order: 0,
            attributes: attrs
                .iter()
                .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
                .collect(),
            text: None,
            raw_xml: String::new(),
        }
    }

    fn line_brep(origin: [f64; 3], dir: [f64; 3], len: f64) -> Vec<u8> {
        let [ox, oy, oz] = origin;
        let [dx, dy, dz] = dir;
        let [ex, ey, ez] = [ox + dx * len, oy + dy * len, oz + dz * len];
        format!(
            "DBRep_DrawableShape\n\n\
CASCADE Topology V1, (c) Matra-Datavision\n\
Locations 0\n\
Curve2ds 0\n\
Curves 1\n\
1 {ox} {oy} {oz} {dx} {dy} {dz}\n\
Polygon3D 0\n\
PolygonOnTriangulations 0\n\
Surfaces 0\n\
Triangulations 0\n\
\n\
TShapes 3\n\
Ve\n\
1e-07\n\
{ox} {oy} {oz}\n\
0 0\n\
\n\
0101101\n\
*\n\
Ve\n\
1e-07\n\
{ex} {ey} {ez}\n\
0 0\n\
\n\
0101101\n\
*\n\
Ed\n\
 1e-07 1 1 0\n\
1  1 0 0 {len}\n\
0\n\
\n\
0101000\n\
+3 0 -2 0 *\n\
\n\
+1 0\n"
        )
        .into_bytes()
    }

    fn add_line_edge(
        ir: &mut CadIr,
        idx: usize,
        owner: &str,
        start: [f64; 3],
        end: [f64; 3],
        dir: [f64; 3],
    ) {
        let pid0 = PointId::mint(format!("p{idx}a")).unwrap();
        let pid1 = PointId::mint(format!("p{idx}b")).unwrap();
        let vid0 = VertexId::mint(format!("v{idx}a")).unwrap();
        let vid1 = VertexId::mint(format!("v{idx}b")).unwrap();
        let cid = CurveId::mint(format!("c{idx}")).unwrap();
        let eid = EdgeId::mint(format!("e{idx}")).unwrap();
        ir.geometry.points.push(Point::new(
            pid0.clone(),
            FinitePoint3::new(Point3::new(start[0], start[1], start[2])).unwrap(),
        ));
        ir.geometry.points.push(Point::new(
            pid1.clone(),
            FinitePoint3::new(Point3::new(end[0], end[1], end[2])).unwrap(),
        ));
        ir.geometry.vertices.push(Vertex::new(vid0.clone(), pid0));
        ir.geometry.vertices.push(Vertex::new(vid1.clone(), pid1));
        let mut curve = Curve::new(
            cid.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                LineCurve::try_new(
                    Point3::new(start[0], start[1], start[2]),
                    Vector3::new(dir[0], dir[1], dir[2]),
                )
                .unwrap(),
            )),
        );
        curve.source_object = Some(crate::application_geometry::association(owner).unwrap());
        ir.geometry.curves.push(curve);
        let len = (end[0] - start[0])
            .hypot(end[1] - start[1])
            .hypot(end[2] - start[2]);
        ir.geometry.edges.push(Edge {
            ends: Some(EdgeEnds {
                start: vid0,
                end: vid1,
            }),
            ..Edge::new(
                eid,
                EdgeCarrier::new(
                    Some(cid),
                    Some([FiniteReal::ZERO, FiniteReal::new(len).unwrap()]),
                )
                .unwrap(),
            )
        });
    }

    fn base_view_fixture(
        angle: bool,
    ) -> (
        CadIr,
        Vec<ObjectRecord>,
        Vec<PropertyRecord>,
        BTreeMap<String, Vec<u8>>,
    ) {
        let mut ir = CadIr::empty();
        let cos30 = 0.866_025_403_784_438_6_f64;
        let sin30 = 0.5_f64;
        if angle {
            // Rotated 30° orthogonal directions with ~8.66e-17 dot rounding noise.
            let d1 = [cos30, 0.500_000_000_000_000_1_f64, 0.0];
            let d2 = [-sin30, cos30, 0.0];
            assert!((d1[0] * d2[0] + d1[1] * d2[1]).abs() > 0.0);
            add_line_edge(
                &mut ir,
                0,
                "obj:Box",
                [0.0, 0.0, 0.0],
                [10.0 * d1[0], 10.0 * d1[1], 0.0],
                d1,
            );
            add_line_edge(
                &mut ir,
                1,
                "obj:Box",
                [0.0, 0.0, 0.0],
                [10.0 * d2[0], 10.0 * d2[1], 0.0],
                d2,
            );
        } else {
            add_line_edge(
                &mut ir,
                0,
                "obj:Box",
                [-5.0, 0.0, 0.0],
                [5.0, 0.0, 0.0],
                [1.0, 0.0, 0.0],
            );
        }
        let view = DrawingView {
            direction: NonzeroVector::new([0.0, 0.0, 1.0]),
            x_direction: NonzeroVector::new([1.0, 0.0, 0.0]),
            ..DrawingView::new()
        };
        let drawing = Drawing {
            native_ref: Some(Identity::new("obj:View").unwrap()),
            ..Drawing::new(
                DrawingId::mint("dwg:View").unwrap(),
                DrawingDefinition::View(view),
            )
        };
        ir.model.drawings.push(drawing);

        let objects = vec![
            obj("obj:View", "TechDraw::DrawViewPart", 0),
            obj("obj:Dim", "TechDraw::DrawViewDimension", 1),
        ];
        let mut entries = BTreeMap::new();
        let props = if angle {
            let d1 = [cos30, 0.500_000_000_000_000_1_f64, 0.0];
            let d2 = [-sin30, cos30, 0.0];
            let cx = f64::midpoint(10.0 * d2[0], 10.0 * d1[0]);
            let cy = f64::midpoint(-10.0 * d2[1], 0.0);
            entries.insert(
                "e0.brp".to_owned(),
                line_brep([-cx, -cy, 0.0], [d2[0], -d2[1], 0.0], 10.0),
            );
            entries.insert(
                "e1.brp".to_owned(),
                line_brep([-cx, -cy, 0.0], [d1[0], -d1[1], 0.0], 10.0),
            );
            let link = serde_json::from_value(serde_json::json!({
                "document": null,
                "document_attribute": null,
                "object": "obj:View",
                "subelements": ["Edge1", "Edge0"]
            }))
            .unwrap();
            let src = serde_json::from_value(serde_json::json!({
                "document": null,
                "document_attribute": null,
                "object": "obj:Box",
                "subelements": []
            }))
            .unwrap();
            vec![
                prop(
                    "obj:View",
                    "Perspective",
                    "App::PropertyBool",
                    vec![val("Bool", &[("value", "false")])],
                    vec![],
                    vec![],
                ),
                prop(
                    "obj:View",
                    "Source",
                    "App::PropertyLinkList",
                    vec![],
                    vec![Some(src)],
                    vec![],
                ),
                prop(
                    "obj:Dim",
                    "MeasureType",
                    "App::PropertyEnumeration",
                    vec![val("Integer", &[("value", "1")])],
                    vec![],
                    vec![],
                ),
                prop(
                    "obj:Dim",
                    "Type",
                    "App::PropertyEnumeration",
                    vec![val("Integer", &[("value", "6")])],
                    vec![],
                    vec![],
                ),
                prop(
                    "obj:Dim",
                    "References2D",
                    "App::PropertyLinkSubList",
                    vec![],
                    vec![Some(link)],
                    vec![],
                ),
                prop(
                    "obj:Dim",
                    "SavedGeometry",
                    "Part::PropertyTopoShapeList",
                    vec![],
                    vec![],
                    vec!["e0.brp".to_owned(), "e1.brp".to_owned()],
                ),
            ]
        } else {
            entries.insert(
                "e0.brp".to_owned(),
                line_brep([-5.0, 0.0, 0.0], [1.0, 0.0, 0.0], 10.0),
            );
            let link = serde_json::from_value(serde_json::json!({
                "document": null,
                "document_attribute": null,
                "object": "obj:View",
                "subelements": ["Edge0"]
            }))
            .unwrap();
            let src = serde_json::from_value(serde_json::json!({
                "document": null,
                "document_attribute": null,
                "object": "obj:Box",
                "subelements": []
            }))
            .unwrap();
            vec![
                prop(
                    "obj:View",
                    "Perspective",
                    "App::PropertyBool",
                    vec![val("Bool", &[("value", "false")])],
                    vec![],
                    vec![],
                ),
                prop(
                    "obj:View",
                    "Source",
                    "App::PropertyLinkList",
                    vec![],
                    vec![Some(src)],
                    vec![],
                ),
                prop(
                    "obj:Dim",
                    "MeasureType",
                    "App::PropertyEnumeration",
                    vec![val("Integer", &[("value", "1")])],
                    vec![],
                    vec![],
                ),
                prop(
                    "obj:Dim",
                    "Type",
                    "App::PropertyEnumeration",
                    vec![val("Integer", &[("value", "0")])],
                    vec![],
                    vec![],
                ),
                prop(
                    "obj:Dim",
                    "References2D",
                    "App::PropertyLinkSubList",
                    vec![],
                    vec![Some(link)],
                    vec![],
                ),
                prop(
                    "obj:Dim",
                    "SavedGeometry",
                    "Part::PropertyTopoShapeList",
                    vec![],
                    vec![],
                    vec!["e0.brp".to_owned()],
                ),
            ]
        };
        (ir, objects, props, entries)
    }

    #[test]
    fn angle_dimension_accepts_rotated_orthogonal_lines_with_rounding_noise() {
        let (ir, objects, props, entry_bytes) = base_view_fixture(true);
        let indexed = crate::native::properties_by_owner(&props);
        let entries = entry_bytes
            .iter()
            .map(|(k, v)| (k.clone(), View::over_retained(v)))
            .collect();
        let mut losses = Vec::new();
        let measured = super::measure(&ir, &objects, &indexed, &entries, &mut losses).unwrap();
        let angle = measured
            .get("obj:Dim")
            .and_then(|m| m.value)
            .map(FiniteReal::get);
        assert_eq!(
            angle,
            Some(std::f64::consts::FRAC_PI_2),
            "losses={losses:?}"
        );
    }

    #[test]
    fn unrelated_curveless_edge_does_not_clear_box_dimension_value() {
        use cadmpeg_ir::geometry::analytic::SphereSurface;
        use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, Surface, SurfaceGeometry};
        use cadmpeg_ir::ids::{CoedgeId, FaceId, LoopId, ShellId, SurfaceId};
        use cadmpeg_ir::topology::{Coedge, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Sense};
        let (mut ir, objects, props, entry_bytes) = base_view_fixture(false);
        let sphere_surface_id = SurfaceId::mint("s_sphere").unwrap();
        let mut sphere_surface = Surface::new(
            sphere_surface_id.clone(),
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                SphereSurface::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    5.0,
                )
                .unwrap(),
            )),
        );
        sphere_surface.source_object =
            Some(crate::application_geometry::association("obj:Sphere").unwrap());
        ir.geometry.surfaces.push(sphere_surface);
        let shell_id = ShellId::mint("sh_sphere").unwrap();
        let face_id = FaceId::mint("f_sphere").unwrap();
        let loop_id = LoopId::mint("l_sphere").unwrap();
        let coedge_id = CoedgeId::mint("ce_sphere").unwrap();
        let pole_edge_id = EdgeId::mint("e_pole").unwrap();
        ir.geometry.faces.push(Face::new(
            face_id.clone(),
            shell_id,
            sphere_surface_id,
            Sense::Forward,
            FaceLoops::unspecified(vec![loop_id.clone()]),
        ));
        ir.geometry.loops.push(Loop {
            id: loop_id.clone(),
            face: face_id,
            boundary: LoopBoundary::Ring(
                LoopRing::new(vec![coedge_id.clone()], Vec::new()).unwrap(),
            ),
        });
        ir.geometry
            .edges
            .push(Edge::new(pole_edge_id.clone(), EdgeCarrier::Free));
        ir.geometry.coedges.push(Coedge::new(
            coedge_id.clone(),
            loop_id,
            pole_edge_id,
            coedge_id,
            Sense::Forward,
        ));

        let indexed = crate::native::properties_by_owner(&props);
        let entries = entry_bytes
            .iter()
            .map(|(k, v)| (k.clone(), View::over_retained(v)))
            .collect();
        let mut losses = Vec::new();
        let measured = super::measure(&ir, &objects, &indexed, &entries, &mut losses).unwrap();
        let length = measured
            .get("obj:Dim")
            .and_then(|m| m.value)
            .map(FiniteReal::get);
        assert_eq!(length, Some(10.0), "losses={losses:?}");
    }

    #[test]
    fn is_false_accepts_zero_and_capitalized_false() {
        for raw in ["0", "false", "False", "FALSE"] {
            let prop = PropertyRecord {
                id: "p".to_owned(),
                owner: "o".to_owned(),
                name: "Perspective".to_owned(),
                type_name: "App::PropertyBool".to_owned(),
                family: crate::native::PropertyFamily::Unknown,
                status: None,
                order: 0,
                body: PropertyBody::Persisted {
                    values: vec![ValueRecord {
                        tag: "Bool".to_owned(),
                        order: 0,
                        attributes: BTreeMap::from([("value".to_owned(), raw.to_owned())]),
                        text: None,
                        raw_xml: String::new(),
                    }],
                    links: Vec::new(),
                    side_entries: Vec::new(),
                    dynamic: None,
                },
                xml: crate::native::RetainedXml::from_text("<Property/>".to_owned(), 0).unwrap(),
            };
            let props = [("o", vec![&prop])].into_iter().collect();
            assert!(is_false(&props, "o", "Perspective"), "raw={raw:?}");
        }
    }
}
