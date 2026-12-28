// SPDX-License-Identifier: Apache-2.0
//! Neutral sheet and persisted view geometry transfer.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::error::readable;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::drawings::{
    CurveSource, CurveVisibility, Drawing, DrawingCurve, DrawingCurveGeometry, DrawingDefinition,
    DrawingId, Placed, ProjectionGroup, SheetSize, TitleBlockField,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Length, PositiveLength, PositiveReal};
use cadmpeg_ir::units::FiniteVector;

use crate::drawing_formats::child;
use crate::loss::FreecadLossCode;
use crate::native::{parse_finite, PropertyRecord};

pub(crate) fn enrich(
    ctx: &DecodeContext<'_>,
    model: &mut Model,
    properties: &[PropertyRecord],
    data: &BTreeMap<String, View<'_>>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let by_owner = crate::native::properties_by_owner(properties);
    let scales = scales_in_force(&model.drawings);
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
            if let Some(property) = super::stored_property(owned, "EditableTexts")
                .filter(|property| property.type_name == "App::PropertyMap")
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
            let carrier = super::stored_property(owned, "PageResult")
                .or(super::stored_property(owned, "Template"));
            if let Some(property) = carrier {
                let size = if let [name] = property.side_entries() {
                    if let Some(bytes) = data.get(name.as_str()) {
                        match std::str::from_utf8(bytes.window()) {
                            Ok(text) => readable(ctx.parse_xml(text, "drawing sheet SVG"))?
                                .and_then(|xml| sheet_size(xml.root_element())),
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
                drawing
                    .native_options
                    .extend(crate::drawing_formats::options(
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
            let scale = scales.get(&drawing.id).copied();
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

fn scales_in_force(drawings: &[Drawing]) -> BTreeMap<DrawingId, f64> {
    let by_id: BTreeMap<&DrawingId, &DrawingDefinition> = drawings
        .iter()
        .map(|drawing| (&drawing.id, &drawing.definition))
        .collect();
    let mut place = BTreeMap::new();
    for drawing in drawings {
        if let DrawingDefinition::Sheet(sheet) = &drawing.definition {
            list_places(&sheet.items, sheet.scale, None, &by_id, &mut place);
        }
    }
    let mut scales = BTreeMap::new();
    for drawing in drawings {
        let DrawingDefinition::View(view) = &drawing.definition else {
            continue;
        };
        let (group_id, sheet) = place.get(&drawing.id).copied().unwrap_or((None, None));
        let group = group_of(group_id, &by_id);
        if let Some(scale) = view.scale_in_force(group, sheet) {
            scales.insert(drawing.id.clone(), scale.get());
        }
    }
    scales
}

fn group_of<'a>(
    id: Option<&DrawingId>,
    by_id: &BTreeMap<&DrawingId, &'a DrawingDefinition>,
) -> Option<&'a ProjectionGroup> {
    match by_id.get(id?).copied()? {
        DrawingDefinition::ProjectionGroup(group) => Some(group),
        _ => None,
    }
}

fn list_places<'a>(
    items: &'a [Placed],
    sheet: Option<PositiveReal>,
    group: Option<&'a DrawingId>,
    by_id: &BTreeMap<&DrawingId, &'a DrawingDefinition>,
    place: &mut BTreeMap<&'a DrawingId, (Option<&'a DrawingId>, Option<PositiveReal>)>,
) {
    for item in items {
        if place.contains_key(&item.drawing) {
            continue;
        }
        place.insert(&item.drawing, (group, sheet));
        match by_id.get(&item.drawing).copied() {
            Some(DrawingDefinition::Clip(clip)) => {
                list_places(&clip.items, sheet, None, by_id, place);
            }
            Some(DrawingDefinition::ProjectionGroup(listed)) => {
                list_places(&listed.items, sheet, Some(&item.drawing), by_id, place);
            }
            _ => {}
        }
    }
}

fn curve_list(property: &PropertyRecord) -> Option<(&'static str, CurveSource, FreecadLossCode)> {
    let record_tag = crate::drawing_formats::record_tag(&property.type_name)?;
    let (source, loss) = match record_tag {
        "CosmeticEdge" => (
            CurveSource::Cosmetic,
            FreecadLossCode::DrawingCosmeticEdgeNotTransferred,
        ),
        "CenterLine" => (
            CurveSource::CenterLine,
            FreecadLossCode::DrawingCenterLineNotTransferred,
        ),
        "CosmeticVertex" => (
            CurveSource::Cosmetic,
            FreecadLossCode::DrawingCosmeticVertexNotTransferred,
        ),
        _ => (
            CurveSource::Cosmetic,
            FreecadLossCode::DrawingGeometryFormatNotTransferred,
        ),
    };
    Some((record_tag, source, loss))
}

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

fn scalar(node: roxmltree::Node<'_, '_>, name: &str) -> Option<f64> {
    parse_finite(child(node, name)?.attribute("value")?)
}

/// An integer code. `1.0` and `1e0` are not codes.
fn integer(node: roxmltree::Node<'_, '_>, name: &str) -> Option<i64> {
    child(node, name)?.attribute("value")?.parse().ok()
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
    crate::native::parse_bool(child(node, name)?.attribute("value")?)
}

fn point_y_down(node: roxmltree::Node<'_, '_>) -> Option<FiniteVector<2>> {
    let [x, y] = point(node)?.get();
    FiniteVector::new([x, 0.0 - y])
}

fn cosmetic(node: roxmltree::Node<'_, '_>, source: CurveSource) -> Option<DrawingCurve> {
    let displayed = boolean(node, "Visible")?;
    let base = node;
    let geometry_type = integer(node, "GeometryType")?;
    let expected_source = match source {
        CurveSource::Cosmetic if geometry_type == 2 => 0,
        CurveSource::Cosmetic => 1,
        CurveSource::CenterLine => 2,
    };
    if integer(base, "Source")? != expected_source
        || integer(base, "ExtractType")? != 0
        || integer(base, "GeomType")? != geometry_type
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
        1 => DrawingCurveGeometry::Circle {
            center: point_y_down(child(node, "Center")?)?,
            radius: PositiveLength::new(scalar(node, "Radius")?)?,
        },
        2 => DrawingCurveGeometry::Arc {
            center: point(child(node, "Center")?)?,
            radius: PositiveLength::new(scalar(node, "Radius")?)?,
            start: point(child(node, "Start")?)?,
            middle: point(child(node, "Middle")?)?,
            end: point(child(node, "End")?)?,
        },
        7 => {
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
        visibility: Some(visibility),
        source: Some(source),
        displayed: Some(displayed),
        ..DrawingCurve::new(geometry)
    })
}

fn center_line(node: roxmltree::Node<'_, '_>, scale: Option<f64>) -> Option<DrawingCurve> {
    let references = integer(node, "Type")?;
    if ![0, 1, 2].contains(&integer(node, "Mode")?) || ![0, 1, 2].contains(&references) {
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
    let inward = boolean(node, "Flip")? && references == 2;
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

#[cfg(test)]
mod tests {
    use cadmpeg_ir::drawings::CurveSource;

    use super::boolean;

    #[test]
    fn boolean_accepts_case_insensitive_true_and_false() {
        let xml = r#"<Item><Visible value="True"/><Hidden value="False"/></Item>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        let root = doc.root_element();
        assert_eq!(boolean(root, "Visible"), Some(true));
        assert_eq!(boolean(root, "Hidden"), Some(false));
    }

    #[test]
    fn cosmetic_edge_refuses_a_decimal_source() {
        let xml = r#"<CosmeticEdge>
            <Visible value="True"/>
            <GeometryType value="7"/>
            <Source value="1.0"/>
            <ExtractType value="0"/>
            <GeomType value="7"/>
            <Reversed value="False"/>
            <HLRVisible value="True"/>
            <Points>
                <Point X="0" Y="0" Z="0"/>
                <Point X="10" Y="0" Z="0"/>
            </Points>
        </CosmeticEdge>"#;
        let doc = roxmltree::Document::parse(xml).unwrap();
        assert!(
            super::cosmetic(doc.root_element(), CurveSource::Cosmetic).is_none(),
            "Source 1.0 is not an integer code"
        );
    }
}
