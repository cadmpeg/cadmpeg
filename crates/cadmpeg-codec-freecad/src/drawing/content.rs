// SPDX-License-Identifier: Apache-2.0
//! Neutral sheet and persisted view geometry transfer.

use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::Model;
use cadmpeg_ir::drawings::{
    CurveSource, CurveVisibility, DrawingCurve, DrawingCurveGeometry, DrawingDefinition,
    TitleBlockField,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteVector, PositiveLength};

use crate::drawing_formats::child;
use crate::loss::FreecadLossCode;
use crate::native::{parse_finite, PropertyRecord};

pub(crate) fn enrich(
    ctx: &DecodeContext<'_>,
    model: &mut Model,
    properties: &[PropertyRecord],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let by_owner = crate::native::properties_by_owner(properties);
    let frames = crate::drawing_roles::Frames::new(&model.drawings);
    let scales = model
        .drawings
        .iter()
        .filter_map(|drawing| Some((drawing.id.clone(), frames.scale(&drawing.id)?.get())))
        .collect::<std::collections::BTreeMap<_, _>>();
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
                    .filter(|n| n.has_tag_name(crate::property_type::MAP_TAG))
                    .flat_map(|n| {
                        n.children()
                            .filter(|n| n.has_tag_name(crate::property_type::MAP_ITEM_TAG))
                    })
                {
                    let key = item.attribute("key").unwrap_or("");
                    let Some(value) = item.attribute("value") else {
                        losses.push(FreecadLossCode::DrawingTitleBlockNotTransferred.note(
                            format!("{}: the text {key:?} has no value attribute", property.id),
                        ));
                        continue;
                    };
                    let name = NonBlankString::new(key.to_owned()).filter(|_| names.insert(key));
                    if let Some(name) = name {
                        fields.push(TitleBlockField {
                            name,
                            value: value.to_owned(),
                        });
                    } else {
                        losses.push(FreecadLossCode::DrawingTitleBlockNotTransferred.note(
                            format!("{}: the text name {key:?} is blank or repeats", property.id),
                        ));
                    }
                }
            }
            template.fields = fields;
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

fn scalar(node: roxmltree::Node<'_, '_>, name: &str) -> Option<f64> {
    parse_finite(child(node, name)?.attribute("value")?)
}

/// An integer code. `1.0` and `1e0` are not codes.
fn integer(node: roxmltree::Node<'_, '_>, name: &str) -> Option<i64> {
    crate::drawing_formats::parse_i64(child(node, name)?)
}

fn point(node: roxmltree::Node<'_, '_>) -> Option<FiniteVector<2>> {
    let [x, y, z] = crate::drawing_formats::vector_coords(node)?;
    (z == 0.0).then(|| FiniteVector::new([x, y]))?
}

fn boolean(node: roxmltree::Node<'_, '_>, name: &str) -> Option<bool> {
    crate::drawing_formats::techdraw_bool(child(node, name)?.attribute("value")?)
}

fn point_y_down(node: roxmltree::Node<'_, '_>) -> Option<FiniteVector<2>> {
    let [x, y] = point(node)?.get();
    FiniteVector::new([x, 0.0 - y])
}

fn cosmetic(node: roxmltree::Node<'_, '_>, source: CurveSource) -> Option<DrawingCurve> {
    use crate::drawing_formats::GeometryShape;
    let displayed = boolean(node, "Visible")?;
    let base = node;
    let geometry_type = integer(node, "GeometryType")?;
    let (shape, base_fields, _) = crate::drawing_formats::geometry_kind(geometry_type)?;
    let expected_source = match source {
        CurveSource::Cosmetic if shape == GeometryShape::ArcOfCircle => 0,
        CurveSource::Cosmetic => 1,
        CurveSource::CenterLine => 2,
    };
    if integer(base, "Source")? != expected_source
        || integer(base, "ExtractType")? != 0
        || integer(base, base_fields[0].name)? != geometry_type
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
    let geometry = match shape {
        GeometryShape::Circle => DrawingCurveGeometry::Circle {
            center: point_y_down(child(node, "Center")?)?,
            radius: PositiveLength::new(scalar(node, "Radius")?)?,
        },
        GeometryShape::ArcOfCircle => DrawingCurveGeometry::Arc {
            center: point(child(node, "Center")?)?,
            radius: PositiveLength::new(scalar(node, "Radius")?)?,
            start: point(child(node, "Start")?)?,
            middle: point(child(node, "Middle")?)?,
            end: point(child(node, "End")?)?,
        },
        GeometryShape::Generic => {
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
    if !crate::drawing_formats::choice_in("CenterLine", "Mode", integer(node, "Mode")?)
        || !crate::drawing_formats::choice_in("CenterLine", "Type", references)
    {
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
