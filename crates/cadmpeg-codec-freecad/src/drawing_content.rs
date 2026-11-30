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
use cadmpeg_ir::scalar::PositiveLength;

use crate::loss::FreecadLossCode;
use crate::native::{ObjectRecord, PropertyRecord};

type Properties<'a> = BTreeMap<&'a str, Vec<&'a PropertyRecord>>;

pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
    entries: &BTreeMap<String, View<'_>>,
) -> Result<Vec<LossNote>, CodecError> {
    let mut indexed = Properties::new();
    for record in properties {
        indexed
            .entry(record.owner.as_str())
            .or_default()
            .push(record);
    }
    let properties = &indexed;
    let mut losses = Vec::new();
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
                &mut losses,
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
    dimension::transfer(ir, objects, properties, entries, &mut losses)?;
    for annotation in &mut ir.model.semantic_annotations {
        if !annotation
            .runtime_type
            .as_deref()
            .is_some_and(|value| value.starts_with("TechDraw::"))
        {
            continue;
        }
        if let Some(height) = scalar(
            properties,
            annotation.object.as_str(),
            "TextSize",
            "App::PropertyLength",
        )?
        .and_then(PositiveLength::new)
        {
            annotation.text_style.height = Some(height);
            if let Some(font) = property(properties, annotation.object.as_str(), "Font")?
                .filter(|property| property.type_name == "App::PropertyFont")
            {
                annotation.text_style.font_family = font_family(font);
            }
        }
    }
    Ok(losses)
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

fn font_family(property: &PropertyRecord) -> Option<String> {
    let [value] = property.values() else {
        return None;
    };
    if value.tag != "String"
        || value.attributes.len() != 1
        || value
            .text
            .as_ref()
            .is_some_and(|text| !text.trim().is_empty())
    {
        return None;
    }
    value
        .attributes
        .get("value")
        .filter(|value| !value.trim().is_empty())
        .cloned()
}

fn scalar(
    properties: &Properties<'_>,
    owner: &str,
    name: &str,
    carrier: &str,
) -> Result<Option<f64>, CodecError> {
    let Some(property) = property(properties, owner, name)? else {
        return Ok(None);
    };
    if property.type_name != carrier {
        return Ok(None);
    }
    let [value] = property.values() else {
        return Ok(None);
    };
    if value.tag != "Float"
        || value.attributes.len() != 1
        || value
            .text
            .as_ref()
            .is_some_and(|text| !text.trim().is_empty())
    {
        return Ok(None);
    }
    Ok(value
        .attributes
        .get("value")
        .and_then(|value| value.parse::<f64>().ok())
        .filter(|value| value.is_finite()))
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
