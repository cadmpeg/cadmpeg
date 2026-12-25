// SPDX-License-Identifier: Apache-2.0
//! Neutral sheet and persisted view geometry transfer.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::drawings::{
    CurveSource, CurveVisibility, DrawingCurve, DrawingCurveGeometry, DrawingDefinition, SheetSize,
    TitleBlockField,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Length, PositiveLength, PositiveReal};
use cadmpeg_ir::units::FiniteVector;

use crate::loss::FreecadLossCode;
use crate::native::PropertyRecord;

pub(crate) fn enrich(
    ctx: &DecodeContext<'_>,
    model: &mut Model,
    properties: &[PropertyRecord],
    data: &BTreeMap<String, View<'_>>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let mut by_owner = std::collections::HashMap::<_, Vec<_>>::new();
    for property in properties {
        by_owner
            .entry(property.owner.as_str())
            .or_default()
            .push(property);
    }
    for drawing in &mut model.drawings {
        let Some(owner) = drawing
            .native_ref
            .as_ref()
            .map(|identity| identity.as_str().to_owned())
        else {
            continue;
        };
        let owned = by_owner.get(owner.as_str()).map_or(&[][..], Vec::as_slice);
        if let DrawingDefinition::Template(template) = &mut drawing.definition {
            let mut fields = Vec::new();
            if let Some(property) =
                super::typed_property(owned, "EditableTexts", "App::PropertyMap")?
            {
                let xml = ctx.parse_xml(property.xml.text(), "drawing title block")?;
                let mut names = BTreeSet::new();
                for item in xml
                    .root_element()
                    .children()
                    .filter(|n| n.has_tag_name("Map"))
                    .flat_map(|n| n.children().filter(|n| n.has_tag_name("Item")))
                {
                    let key = item.attribute("key").unwrap_or("");
                    let name = NonBlankString::new(key.to_owned()).filter(|_| names.insert(key));
                    if let Some(name) = name {
                        fields.push(TitleBlockField {
                            name,
                            value: item.attribute("value").unwrap_or("").to_owned(),
                        });
                    } else {
                        losses.push(FreecadLossCode::DrawingTitleBlockNotTransferred.note(
                            format!("{}: the text name {key:?} is blank or repeats", property.id),
                        ));
                    }
                }
            }
            template.fields = fields;
            let carrier = super::sole_named_property("drawing", owned, "PageResult")?
                .or(super::sole_named_property("drawing", owned, "Template")?);
            if let Some(property) = carrier {
                let size = if let [name] = property.side_entries() {
                    if let Some(bytes) = data.get(name.as_str()) {
                        match std::str::from_utf8(bytes.window()) {
                            Ok(text) => {
                                let xml = ctx.parse_xml(text, "drawing sheet SVG");
                                match xml {
                                    Ok(xml) => sheet_size(xml.root_element()),
                                    Err(CodecError::ResourceLimit(limit)) => {
                                        return Err(CodecError::ResourceLimit(limit));
                                    }
                                    Err(_) => None,
                                }
                            }
                            Err(_) => None,
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                match (size, template.size) {
                    (Some(size), stored) => {
                        template.size = Some(size);
                        if let Some(stored) = stored.filter(|stored| *stored != size) {
                            let length = |length: PositiveLength| {
                                NativeOption::Length(Dimension::Literal(Length::from(length)))
                            };
                            drawing.source_settings.extend([
                                (cadmpeg_ir::codec_name!("fcstd:Width"), length(stored.width)),
                                (
                                    cadmpeg_ir::codec_name!("fcstd:Height"),
                                    length(stored.height),
                                ),
                            ]);
                        }
                    }
                    (None, Some(_)) => {}
                    (None, None) => losses.push(
                        FreecadLossCode::DrawingSheetNotTransferred.note(property.id.clone()),
                    ),
                }
            }
        }
        for property in owned {
            let Some((record_tag, source, loss)) = curve_list(property) else {
                continue;
            };
            let xml = ctx.parse_xml(property.xml.text(), "drawing curve XML")?;
            let records = xml
                .root_element()
                .children()
                .filter(roxmltree::Node::is_element)
                .flat_map(|n| n.children().filter(|n| n.has_tag_name(record_tag)))
                .collect::<Vec<_>>();
            if matches!(drawing.definition, DrawingDefinition::View(_)) {
                drawing.native_options.extend(super::formats::options(
                    &property.name,
                    record_tag,
                    &records,
                ));
            }
            let refused = |index: usize| {
                loss.note(format!(
                    "{}: {record_tag} {index} is not transferred",
                    property.id
                ))
            };
            let scale = match &drawing.definition {
                DrawingDefinition::View(view) => view.scale.map(PositiveReal::get),
                _ => None,
            };
            for (index, record) in records.into_iter().enumerate() {
                let curve = match record_tag {
                    "CosmeticEdge" => cosmetic(record, source),
                    "CenterLine" => center_line(record, scale),
                    _ => None,
                };
                if let Some(curve) = curve.filter(DrawingCurve::is_valid) {
                    if let DrawingDefinition::View(view) = &mut drawing.definition {
                        view.curves.push(curve);
                    } else {
                        losses.push(refused(index));
                    }
                } else {
                    losses.push(refused(index));
                }
            }
        }
    }
    Ok(())
}

/// The element of a list of curves a view stores, with the source its curves
/// state and the loss of one that does not transfer.
fn curve_list(property: &PropertyRecord) -> Option<(&'static str, CurveSource, FreecadLossCode)> {
    Some(match property.type_name.as_str() {
        "TechDraw::PropertyCosmeticEdgeList" => (
            "CosmeticEdge",
            CurveSource::Cosmetic,
            FreecadLossCode::DrawingCosmeticEdgeNotTransferred,
        ),
        "TechDraw::PropertyCenterLineList" => (
            "CenterLine",
            CurveSource::CenterLine,
            FreecadLossCode::DrawingCenterLineNotTransferred,
        ),
        "TechDraw::PropertyCosmeticVertexList" => (
            "CosmeticVertex",
            CurveSource::Cosmetic,
            FreecadLossCode::DrawingCosmeticVertexNotTransferred,
        ),
        "TechDraw::PropertyGeomFormatList" => (
            "GeomFormat",
            CurveSource::Cosmetic,
            FreecadLossCode::DrawingGeometryFormatNotTransferred,
        ),
        _ => return None,
    })
}

/// Whether [`enrich`] states or charges each entry of `property`.
pub(super) fn is_curve_list(property: &PropertyRecord) -> bool {
    curve_list(property).is_some()
}

fn sheet_size(root: roxmltree::Node<'_, '_>) -> Option<SheetSize> {
    if !root.has_tag_name("svg") {
        return None;
    }
    Some(SheetSize {
        width: svg_length(root.attribute("width")?)?,
        height: svg_length(root.attribute("height")?)?,
    })
}

fn svg_length(text: &str) -> Option<PositiveLength> {
    let text = text.trim();
    for (unit, factor) in [
        ("mm", 1.0),
        ("cm", 10.0),
        ("in", 25.4),
        ("pt", 25.4 / 72.0),
        ("pc", 25.4 / 6.0),
        ("px", 25.4 / 96.0),
    ] {
        if let Some(number) = text.strip_suffix(unit) {
            return PositiveLength::new(number.trim().parse::<f64>().ok()? * factor);
        }
    }
    None
}

pub(super) fn child<'a, 'input>(
    node: roxmltree::Node<'a, 'input>,
    name: &str,
) -> Option<roxmltree::Node<'a, 'input>> {
    node.children().find(|n| n.has_tag_name(name))
}

fn scalar(node: roxmltree::Node<'_, '_>, name: &str) -> Option<f64> {
    child(node, name)?
        .attribute("value")?
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
}

fn point(node: roxmltree::Node<'_, '_>) -> Option<FiniteVector<2>> {
    let z = node.attribute("Z")?.parse::<f64>().ok()?;
    if z != 0.0 {
        return None;
    }
    FiniteVector::new([
        node.attribute("X")?.parse().ok()?,
        node.attribute("Y")?.parse().ok()?,
    ])
}

fn boolean(node: roxmltree::Node<'_, '_>, name: &str) -> Option<bool> {
    match child(node, name)?.attribute("value")? {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// A point of a record whose Y runs down, in the view frame, whose Y runs up.
fn point_y_down(node: roxmltree::Node<'_, '_>) -> Option<FiniteVector<2>> {
    let [x, y] = point(node)?.get();
    FiniteVector::new([x, 0.0 - y])
}

fn cosmetic(node: roxmltree::Node<'_, '_>, source: CurveSource) -> Option<DrawingCurve> {
    let displayed = boolean(node, "Visible")?;
    let base = node;
    let geometry_type = scalar(node, "GeometryType")?;
    let expected_source = match source {
        CurveSource::Cosmetic if geometry_type == 2.0 => 0.0,
        CurveSource::Cosmetic => 1.0,
        CurveSource::CenterLine => 2.0,
    };
    if scalar(base, "Source")? != expected_source
        || scalar(base, "ExtractType")? != 0.0
        || scalar(base, "GeomType")? != geometry_type
    {
        return None;
    }
    if boolean(base, "Reversed")? {
        return None;
    }
    let visibility = if boolean(base, "HLRVisible")? {
        CurveVisibility::Visible
    } else {
        CurveVisibility::Hidden
    };
    let geometry = match geometry_type {
        1.0 => DrawingCurveGeometry::Circle {
            center: point_y_down(child(node, "Center")?)?,
            radius: PositiveLength::new(scalar(node, "Radius")?)?,
        },
        // The points of an arc run up already, unlike those of the other records.
        2.0 => DrawingCurveGeometry::Arc {
            center: point(child(node, "Center")?)?,
            radius: PositiveLength::new(scalar(node, "Radius")?)?,
            start: point(child(node, "Start")?)?,
            middle: point(child(node, "Middle")?)?,
            end: point(child(node, "End")?)?,
        },
        7.0 => {
            let points: Vec<_> = child(node, "Points")?
                .children()
                .filter(|n| n.has_tag_name("Point"))
                .collect();
            let [start, end] = points.as_slice() else {
                return None;
            };
            DrawingCurveGeometry::Line {
                start: point_y_down(*start)?,
                end: point_y_down(*end)?,
            }
        }
        _ => return None,
    };
    Some(DrawingCurve {
        geometry,
        visibility: Some(visibility),
        source: Some(source),
        displayed: Some(displayed),
    })
}

/// The line a center line draws: the stored one with its adjustment, in the
/// frame of a view of `scale`.
fn center_line(node: roxmltree::Node<'_, '_>, scale: Option<f64>) -> Option<DrawingCurve> {
    let references = scalar(node, "Type")?;
    if ![0.0, 1.0, 2.0].contains(&scalar(node, "Mode")?) || ![0.0, 1.0, 2.0].contains(&references) {
        return None;
    }
    let mut curve = cosmetic(node, CurveSource::CenterLine)?;
    let DrawingCurveGeometry::Line { start, end } = &mut curve.geometry else {
        return None;
    };
    if point(child(node, "Start")?)? != *start || point(child(node, "End")?)? != *end {
        return None;
    }
    let shift = [scalar(node, "HShift")?, scalar(node, "VShift")?];
    let turn = scalar(node, "Rotate")?;
    let extend = scalar(node, "Extend")?;
    // A line through two vertices swaps its ends, and then extends inward.
    let inward = boolean(node, "Flip")? && references == 2.0;
    if inward {
        std::mem::swap(start, end);
    }
    if shift == [0.0; 2] && turn == 0.0 && extend == 0.0 {
        return Some(curve);
    }
    let ([ax, ay], [bx, by]) = (start.get(), end.get());
    let middle = [f64::midpoint(ax, bx), f64::midpoint(ay, by)];
    let half = [(bx - ax) / 2.0, (by - ay) / 2.0];
    let length = half[0].hypot(half[1]);
    // The extension is a length on the sheet; the rest is before the scale.
    let extension = if extend == 0.0 {
        0.0
    } else if inward {
        -extend / scale?
    } else {
        extend / scale?
    };
    if length == 0.0 || length + extension <= 0.0 {
        return None;
    }
    let reach = 1.0 + extension / length;
    let (sin, cos) = turn.to_radians().sin_cos();
    let along = [
        reach * (half[0] * cos - half[1] * sin),
        reach * (half[0] * sin + half[1] * cos),
    ];
    let center = [middle[0] + shift[0], middle[1] + shift[1]];
    *start = FiniteVector::new([center[0] - along[0], center[1] - along[1]])?;
    *end = FiniteVector::new([center[0] + along[0], center[1] + along[1]])?;
    Some(curve)
}
