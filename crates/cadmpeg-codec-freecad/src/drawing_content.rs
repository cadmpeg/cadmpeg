// SPDX-License-Identifier: Apache-2.0
//! Physical page content from persisted `TechDraw` properties and SVG assets.

mod dimension;
mod reference;
mod svg;

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use cadmpeg_ir::drawings::{DrawingDefinition, SheetSize, TitleBlockField};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::FreecadLossCode;
use crate::native::{ObjectRecord, PropertyRecord};

use crate::annotation::pmi::Measurement;

type Properties<'a> = BTreeMap<&'a str, Vec<&'a PropertyRecord>>;

pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    entries: &BTreeMap<String, View<'_>>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<String, Measurement>, CodecError> {
    let mut indexed = Properties::new();
    for record in properties {
        indexed
            .entry(record.owner.as_str())
            .or_default()
            .push(record);
    }
    let properties = &indexed;
    for drawing in &mut ir.model.drawings {
        let Some(owner) = drawing
            .native_ref
            .as_ref()
            .map(|identity| identity.as_str().to_owned())
        else {
            continue;
        };
        if let DrawingDefinition::Template(stated) = &mut drawing.definition {
            let result = template(
                ctx,
                &owner,
                properties,
                entries,
                stated.size.as_ref(),
                &stated.fields,
                losses,
            );
            match result {
                Ok(content) => stated.geometry = content,
                Err(CodecError::ResourceLimit(error)) => {
                    return Err(CodecError::ResourceLimit(error))
                }
                Err(error) => losses.push(
                    FreecadLossCode::TemplateNotTransferred
                        .note(format!("{owner}: {error}; SVG remains in its asset")),
                ),
            }
        }
    }
    dimension::measure(ctx, ir, objects, properties, entries, losses)
}

fn template(
    ctx: &DecodeContext<'_>,
    owner: &str,
    properties: &Properties<'_>,
    entries: &BTreeMap<String, View<'_>>,
    size: Option<&SheetSize>,
    fields: &[TitleBlockField],
    losses: &mut Vec<LossNote>,
) -> Result<Option<cadmpeg_ir::drawings::TemplateGeometry>, CodecError> {
    let result = property(properties, owner, "PageResult")?
        .or(property(properties, owner, "Template")?)
        .filter(|property| property.type_name == "App::PropertyFileIncluded")
        .ok_or_else(|| CodecError::malformed("no SVG PageResult"))?;
    let names = result.side_entries();
    let [name] = names else {
        return Err(CodecError::malformed("template needs one SVG side entry"));
    };
    let view = entries
        .get(name.as_str())
        .ok_or_else(|| CodecError::malformed("missing template SVG"))?;
    let text = std::str::from_utf8(view.window())
        .map_err(|_| CodecError::malformed("template SVG is not UTF-8"))?;
    let xml = ctx.parse_xml(text, "FreeCAD template SVG")?;
    let size = size.ok_or_else(|| CodecError::malformed("template sheet is absent"))?;
    let editable = fields
        .iter()
        .map(|field| (field.name.as_str(), field.value.as_str()))
        .collect();
    svg::parse(xml.tree(), size, &editable, owner, losses).map(Some)
}

fn property<'a>(
    properties: &Properties<'a>,
    owner: &str,
    name: &str,
) -> Result<Option<&'a PropertyRecord>, CodecError> {
    let mut selected = properties
        .get(owner)
        .into_iter()
        .flatten()
        .copied()
        .filter(|property| property.name == name);
    let result = selected.next();
    if selected.next().is_some() {
        return Err(CodecError::malformed(format_args!(
            "duplicate {owner}.{name}"
        )));
    }
    Ok(result)
}
