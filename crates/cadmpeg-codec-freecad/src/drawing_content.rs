// SPDX-License-Identifier: Apache-2.0
//! Physical page content from persisted `TechDraw` properties and SVG assets.

mod dimension;
mod reference;
mod svg;

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::tree::XmlDocument;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::drawings::DrawingDefinition;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Length, PositiveLength};

use crate::loss::FreecadLossCode;
use crate::native::stored_property;
use crate::native::{ObjectRecord, PropertyRecord};

use crate::annotation::pmi::Measurement;

type Properties<'a> = HashMap<&'a str, Vec<&'a PropertyRecord>>;

pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    entries: &BTreeMap<String, View<'_>>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<String, Measurement>, CodecError> {
    let indexed = crate::native::properties_by_owner(properties);
    let properties = &indexed;
    for drawing in &mut ir.model.drawings {
        let Some(owner) = drawing
            .native_ref
            .as_ref()
            .map(|identity| identity.as_str().to_owned())
        else {
            continue;
        };
        if matches!(drawing.definition, DrawingDefinition::Template(_)) {
            if let Err(error) = template(ctx, drawing, &owner, properties, entries, losses) {
                if let CodecError::ResourceLimit(error) = error {
                    return Err(CodecError::ResourceLimit(error));
                }
                losses.push(
                    FreecadLossCode::TemplateNotTransferred
                        .note(format!("{owner}: {error}; SVG remains in its asset")),
                );
            }
        }
    }
    dimension::measure(ir, objects, properties, entries, losses)
}

fn template(
    ctx: &DecodeContext<'_>,
    drawing: &mut cadmpeg_ir::drawings::Drawing,
    owner: &str,
    properties: &Properties<'_>,
    entries: &BTreeMap<String, View<'_>>,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (parsed, stored, geometry) = {
        let DrawingDefinition::Template(stated) = &drawing.definition else {
            return Ok(());
        };
        let stored = stated.size;
        let (id, xml) = match open_template_svg(ctx, owner, properties, entries) {
            Ok(opened) => opened,
            Err(error) => {
                if stored.is_none() {
                    if let Some(property) = template_file(properties, owner) {
                        losses.push(
                            FreecadLossCode::DrawingSheetNotTransferred.note(property.id.clone()),
                        );
                    }
                }
                return Err(error);
            }
        };
        let parsed = svg::sheet_size(xml.root_element());
        if parsed.is_none() && stored.is_none() {
            losses.push(FreecadLossCode::DrawingSheetNotTransferred.note(id));
        }
        let Some(size) = parsed.or(stored) else {
            return Err(CodecError::malformed("template sheet is absent"));
        };
        let editable = stated
            .fields
            .iter()
            .map(|field| (field.name.as_str(), field.value.as_str()))
            .collect();
        let geometry = svg::parse(xml.tree(), &size, &editable, owner, losses);
        (parsed, stored, geometry)
    };
    if let Some(size) = parsed {
        if let DrawingDefinition::Template(stated) = &mut drawing.definition {
            stated.size = Some(size);
        }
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
    if let DrawingDefinition::Template(stated) = &mut drawing.definition {
        stated.geometry = Some(geometry?);
    }
    Ok(())
}

/// The file-included property that holds a template SVG: `PageResult`, else `Template`.
fn template_file<'a>(properties: &Properties<'a>, owner: &str) -> Option<&'a PropertyRecord> {
    property(properties, owner, "PageResult")
        .or(property(properties, owner, "Template"))
        .filter(|property| property.type_name == "App::PropertyFileIncluded")
}

/// The one open of a template SVG: a file-included `PageResult` or `Template`, then its side entry.
fn open_template_svg<'bytes>(
    ctx: &DecodeContext<'_>,
    owner: &str,
    properties: &Properties<'_>,
    entries: &BTreeMap<String, View<'bytes>>,
) -> Result<(String, XmlDocument<'bytes>), CodecError> {
    let result = template_file(properties, owner)
        .ok_or_else(|| CodecError::malformed("no SVG PageResult"))?;
    let id = result.id.clone();
    let [name] = result.side_entries() else {
        return Err(CodecError::malformed("template needs one SVG side entry"));
    };
    let view = entries
        .get(name.as_str())
        .ok_or_else(|| CodecError::malformed("missing template SVG"))?;
    let text = std::str::from_utf8(view.window())
        .map_err(|_| CodecError::malformed("template SVG is not UTF-8"))?;
    Ok((id, ctx.parse_xml(text, "FreeCAD template SVG")?))
}

fn property<'a>(
    properties: &Properties<'a>,
    owner: &str,
    name: &str,
) -> Option<&'a PropertyRecord> {
    stored_property(properties.get(owner)?, name)
}
