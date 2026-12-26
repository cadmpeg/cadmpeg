// SPDX-License-Identifier: Apache-2.0
//! `TechDraw` page and view graph recovery.

use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::drawings::DrawingId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::NonzeroVector;

use crate::annotation::is_annotation_type;
use crate::facts::vector_value;
use crate::native::{
    parse_bool, stored_property, DrawingRecord, LinkTarget, ObjectRecord, PropertyBody,
    PropertyRecord, TechDrawKind, ValueRecord,
};
use crate::property_type::{link_form, property_type};

pub(crate) fn transfer(
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
) -> Result<Vec<DrawingRecord>, CodecError> {
    let by_owner = crate::native::properties_by_owner(properties);
    let mut drawings = Vec::new();
    for object in objects
        .iter()
        .filter(|object| is_registered_drawing_type(&object.type_name))
    {
        let source = by_owner
            .get(object.id().as_str())
            .map_or(&[][..], Vec::as_slice);
        let mut owned = Vec::new();
        owned.extend_from_slice(source);
        let kind = if is_page_type(&object.type_name) {
            let linked = |name| {
                source_links(&owned, name)
                    .iter()
                    .flatten()
                    .filter_map(|link| link.object())
                    .map(ToOwned::to_owned)
            };
            let views = linked("Views").collect();
            let template = linked("Template").next();
            TechDrawKind::Page {
                runtime: if object.type_name == "TechDraw::DrawPage" {
                    crate::native::TechDrawPageKind::Page
                } else {
                    crate::native::TechDrawPageKind::Python
                },
                views,
                template,
            }
        } else {
            TechDrawKind::try_new(object.type_name.clone(), Vec::new(), None)
                .map_err(CodecError::malformed)?
        };
        let read = read_properties(&object.type_name, &owned);
        let mut sources = Vec::new();
        for name in [
            "Source",
            "XSource",
            "Sources",
            "References2D",
            "References3D",
            "Source3d",
        ] {
            sources.extend_from_slice(source_links(&read, name));
        }
        let mut relationships = BTreeMap::new();
        for property in owned.iter().filter(|property| !property.links().is_empty()) {
            let mut links = Vec::new();
            for link in property.links() {
                links.push(link.clone());
            }
            relationships.insert(property.name.clone(), links);
        }
        let mut side_entries = Vec::new();
        for property in &owned {
            for name in property.side_entries() {
                side_entries.push(name.to_owned());
            }
        }
        drawings.push(DrawingRecord {
            id: crate::native::native_id("drawing", object.name()),
            object: object.id().to_owned(),
            kind,
            sources,
            relationships,
            parameters: drawing_parameters(&read),
            side_entries,
        });
    }
    Ok(drawings)
}

pub(crate) struct LinkTargets {
    drawings: HashMap<String, (DrawingId, Role)>,
}

impl LinkTargets {
    pub(crate) fn new(drawings: &[DrawingRecord]) -> Result<Self, CodecError> {
        let mut targets = Self {
            drawings: HashMap::new(),
        };
        for record in drawings {
            let Some(role) = role_of(record.kind.as_str()) else {
                continue;
            };
            targets.drawings.insert(
                record.object.clone(),
                (neutral_drawing_id(&record.object)?, role),
            );
        }
        Ok(targets)
    }

    pub(crate) fn id(&self, object: &str) -> Option<&DrawingId> {
        self.drawings.get(object).map(|(id, _)| id)
    }

    pub(crate) fn drawing(&self, link: &crate::native::LinkTarget) -> Option<&(DrawingId, Role)> {
        if link.document().is_some() {
            return None;
        }
        self.drawings.get(link.object()?)
    }
}

fn neutral_drawing_id(object: &str) -> Result<DrawingId, CodecError> {
    DrawingId::mint(crate::native::model_id("drawing", object, "entity"))
        .map_err(CodecError::malformed)
}

fn is_registered_drawing_type(runtime_type: &str) -> bool {
    role_of(runtime_type).is_some() || is_deferred_annotation(runtime_type)
}

fn is_page_type(runtime_type: &str) -> bool {
    matches!(
        runtime_type,
        "TechDraw::DrawPage" | "TechDraw::DrawPagePython"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Sheet,
    Template,
    View,
    Group,
    Clip,
    Native,
}

pub(crate) fn role_of(runtime: &str) -> Option<Role> {
    match runtime {
        "TechDraw::DrawPage" | "TechDraw::DrawPagePython" => Some(Role::Sheet),
        "TechDraw::DrawTemplate"
        | "TechDraw::DrawTemplatePython"
        | "TechDraw::DrawSVGTemplate"
        | "TechDraw::DrawSVGTemplatePython"
        | "TechDraw::DrawDXFTemplate"
        | "TechDraw::DrawParametricTemplate"
        | "TechDraw::DrawParametricTemplatePython" => Some(Role::Template),
        "TechDraw::DrawViewClip" | "TechDraw::DrawViewClipPython" => Some(Role::Clip),
        "TechDraw::DrawProjGroup" => Some(Role::Group),
        "TechDraw::DrawViewPart"
        | "TechDraw::DrawViewPartPython"
        | "TechDraw::DrawViewMulti"
        | "TechDraw::DrawViewMultiPython"
        | "TechDraw::DrawViewArch"
        | "TechDraw::DrawViewDraft"
        | "TechDraw::DrawViewDraftPython"
        | "TechDraw::DrawViewSpreadsheet"
        | "TechDraw::DrawViewSpreadsheetPython"
        | "TechDraw::DrawBrokenView"
        | "TechDraw::DrawBrokenViewPython"
        | "TechDraw::DrawProjGroupItem"
        | "TechDraw::DrawViewSection"
        | "TechDraw::DrawViewSectionPython"
        | "TechDraw::DrawComplexSection"
        | "TechDraw::DrawComplexSectionPython"
        | "TechDraw::DrawViewDetail"
        | "TechDraw::DrawViewDetailPython" => Some(Role::View),
        "TechDraw::DrawView"
        | "TechDraw::DrawViewPython"
        | "TechDraw::DrawViewCollection"
        | "TechDraw::DrawHatch"
        | "TechDraw::DrawHatchPython"
        | "TechDraw::DrawGeomHatch"
        | "TechDraw::DrawGeomHatchPython"
        | "TechDraw::DrawTile"
        | "TechDraw::DrawTilePython"
        | "TechDraw::DrawTileWeld"
        | "TechDraw::DrawTileWeldPython" => Some(Role::Native),
        _ => None,
    }
}

fn is_deferred_annotation(runtime: &str) -> bool {
    matches!(
        runtime,
        "TechDraw::DrawViewDimension"
            | "TechDraw::DrawViewDimExtent"
            | "TechDraw::LandmarkDimension"
            | "TechDraw::DrawViewImage"
            | "TechDraw::DrawViewImagePython"
            | "TechDraw::DrawViewAnnotation"
            | "TechDraw::DrawViewAnnotationPython"
            | "TechDraw::DrawRichAnno"
            | "TechDraw::DrawRichAnnoPython"
            | "TechDraw::DrawViewBalloon"
            | "TechDraw::DrawLeaderLine"
            | "TechDraw::DrawLeaderLinePython"
            | "TechDraw::DrawViewSymbol"
            | "TechDraw::DrawViewSymbolPython"
            | "TechDraw::DrawWeldSymbol"
            | "TechDraw::DrawWeldSymbolPython"
    )
}

/// Gives up each stored value of a drawing or annotation that has no reading.
pub(crate) fn give_up_malformed(
    objects: &[ObjectRecord],
    properties: &mut [PropertyRecord],
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let drawn = objects
        .iter()
        .map(|object| (object.id().as_str(), object.type_name.as_str()))
        .filter(|(_, kind)| is_registered_drawing_type(kind) || is_annotation_type(kind))
        .collect::<HashMap<_, _>>();
    for property in properties {
        let Some(owner) = drawn.get(property.owner.as_str()) else {
            continue;
        };
        if !matches!(property.body, PropertyBody::Persisted { .. }) {
            continue;
        }
        if let Err(detail) = admit(owner, property) {
            let error = CodecError::malformed(&detail);
            crate::product::give_up(losses, property, error, None)?;
            property.body = PropertyBody::Unreadable(detail);
        }
    }
    Ok(())
}

fn admit(owner: &str, property: &PropertyRecord) -> Result<(), String> {
    let (name, type_name) = (property.name.as_str(), property.type_name.as_str());
    let carries = match name {
        "Views" if is_page_type(owner) => type_name == "App::PropertyLinkList",
        "Template" if is_page_type(owner) => type_name == "App::PropertyLink",
        _ => is_annotation_type(owner) || carrier_type_matches(name, type_name),
    };
    if !carries {
        return Err(format!("{name} has the runtime type {type_name}"));
    }
    let Some(tag) = property_type(type_name).and_then(|known| known.root) else {
        return Ok(());
    };
    let allowed: &[&str] = match tag {
        "Bool" | "String" => &["value"],
        "Float" => &["value", "min", "max", "step"],
        "PropertyVector" => &["valueX", "valueY", "valueZ"],
        "StringList" => &["count"],
        _ => return Ok(()),
    };
    let Some((value, items)) = property.values().split_first() else {
        return Err(format!("{name} has no value"));
    };
    let leaf = |value: &ValueRecord, tag: &str, allowed: &[&str]| {
        value.tag == tag
            && value.attributes.contains_key(allowed[0])
            && value
                .attributes
                .keys()
                .all(|attribute| allowed.contains(&attribute.as_str()))
            && value
                .text
                .as_ref()
                .is_none_or(|text| text.trim().is_empty())
    };
    let real = |text: &String| text.parse().ok().and_then(FiniteReal::new);
    let stated = value.attributes.get("value");
    let reads = match tag {
        "StringList" => {
            let count = value.attributes.get("count");
            count.and_then(|count| count.parse().ok()) == Some(items.len())
                && items.iter().all(|item| leaf(item, "String", &["value"]))
        }
        _ if !items.is_empty() => false,
        "Bool" => stated.is_some_and(|text| parse_bool(text).is_some()),
        "Float" => {
            value.attributes.values().all(|text| real(text).is_some())
                && (name != "Scale" || stated.and_then(real).is_some_and(|scale| scale.get() > 0.0))
        }
        "PropertyVector" => vector_value(value).is_some_and(|vector| {
            name != "Direction" || NonzeroVector::from_finite(vector).is_some()
        }),
        _ => true,
    };
    if reads && leaf(value, tag, allowed) {
        Ok(())
    } else {
        Err(format!("{name} is not one {tag} value in its domain"))
    }
}

fn source_links<'a>(properties: &[&'a PropertyRecord], name: &str) -> &'a [Option<LinkTarget>] {
    stored_property(properties, name).map_or(&[], PropertyRecord::links)
}

fn drawing_parameters(properties: &[&PropertyRecord]) -> BTreeMap<String, String> {
    [
        "X",
        "Y",
        "Scale",
        "Direction",
        "Rotation",
        "Caption",
        "FormatSpec",
        "MeasureType",
        "LockPosition",
    ]
    .into_iter()
    .filter_map(|name| {
        let value = stored_property(properties, name)?.values().first()?;
        Some((name.to_owned(), value.raw_xml.clone()))
    })
    .collect()
}

fn read_properties<'a>(object_type: &str, owned: &[&'a PropertyRecord]) -> Vec<&'a PropertyRecord> {
    let annotation = is_annotation_type(object_type);
    owned
        .iter()
        .copied()
        .filter(|property| !annotation || carrier_type_matches(&property.name, &property.type_name))
        .collect()
}

fn carrier_type_matches(name: &str, type_name: &str) -> bool {
    match name {
        "Source" => link_form(type_name).is_some(),
        "XSource" => type_name == "App::PropertyXLinkList",
        "Sources" => type_name == "App::PropertyLinkList",
        "References2D" | "References3D" | "Source3d" => type_name == "App::PropertyLinkSubList",
        "X" | "Y" => matches!(
            type_name,
            "App::PropertyDistance" | "App::PropertyLength" | "App::PropertyFloat"
        ),
        "Scale" => matches!(
            type_name,
            "App::PropertyFloatConstraint" | "App::PropertyFloat"
        ),
        "Rotation" => matches!(type_name, "App::PropertyAngle" | "App::PropertyFloat"),
        "Direction" | "XDirection" => type_name == "App::PropertyVector",
        "Caption" | "FormatSpec" | "FormatSpecOverTolerance" | "FormatSpecUnderTolerance" => {
            type_name == "App::PropertyString"
        }
        "ScaleType" | "MeasureType" | "Type" | "ProjectionType" => {
            type_name == "App::PropertyEnumeration"
        }
        "LockPosition" | "Perspective" => type_name == "App::PropertyBool",
        _ => true,
    }
}

#[cfg(test)]
pub(crate) mod tests;

mod structure;

pub(crate) use structure::{resolve_targets, targets_feature, transfer as transfer_neutral};

pub(crate) mod content;
mod formats;
