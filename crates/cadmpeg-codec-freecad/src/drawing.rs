// SPDX-License-Identifier: Apache-2.0
//! `TechDraw` page and view graph recovery.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::drawings::DrawingId;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::units::FiniteVector;

use crate::facts::vector_value;
use crate::native::{
    sole_named_property, DrawingRecord, ObjectRecord, PropertyRecord, TechDrawKind, ValueRecord,
};

pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    objects: &[ObjectRecord],
    properties: &[PropertyRecord],
) -> Result<Vec<DrawingRecord>, CodecError> {
    let mut by_owner = HashMap::<&str, Vec<&PropertyRecord>>::new();
    for property in properties {
        if !by_owner.contains_key(property.owner.as_str()) {
            by_owner.insert(&property.owner, Vec::new());
        }
        if let Some(owned) = by_owner.get_mut(property.owner.as_str()) {
            owned.push(property);
        }
    }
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
        ensure_unique_property_names(&owned)?;
        let kind = if is_page_type(&object.type_name) {
            let view_links = typed_property(&owned, "Views", "App::PropertyLinkList")?
                .map_or(&[][..], PropertyRecord::links);
            let mut views = Vec::new();
            for link in view_links.iter().flatten() {
                if let Some(name) = link.object() {
                    views.push(name.to_owned());
                }
            }
            let template_link = typed_single_link(&owned, "Template", "App::PropertyLink")?;
            let template = template_link
                .and_then(|link| link.object())
                .map(ToOwned::to_owned);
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
            let links = source_links(&read, name)?;
            sources.extend(links);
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
            parameters: drawing_parameters(ctx, &read)?,
            side_entries,
        });
    }
    Ok(drawings)
}

/// The neutral drawing records that local `FreeCAD` objects become, by source
/// object id.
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

    /// The drawing record a local link names, with the structure it becomes.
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

/// The structure a `TechDraw` class becomes. An annotation class is absent:
/// it is no drawing.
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

/// Annotation classes that produce a native drawing record and no neutral
/// drawing.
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

fn scalar_property(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Option<FiniteReal>, CodecError> {
    let Some(property) = sole_named_property("drawing", properties, name)? else {
        return Ok(None);
    };
    let Some(value) = root_value(ctx, property, name)? else {
        return Err(CodecError::malformed(format_args!(
            "drawing property {name} has no root value"
        )));
    };
    scalar_value(name, &property.type_name, value)
        .map(Some)
        .ok_or_else(|| {
            CodecError::malformed(format_args!(
                "drawing property {name} has an invalid scalar value"
            ))
        })
}

fn vector_property(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Option<FiniteVector<3>>, CodecError> {
    let Some(property) = sole_named_property("drawing", properties, name)? else {
        return Ok(None);
    };
    let Some(value) = root_value(ctx, property, name)? else {
        return Err(CodecError::malformed(format_args!(
            "drawing property {name} has no root value"
        )));
    };
    vector_value(value).map(Some).ok_or_else(|| {
        CodecError::malformed(format_args!(
            "drawing property {name} has an invalid vector value"
        ))
    })
}

fn source_links(
    properties: &[&PropertyRecord],
    name: &str,
) -> Result<Vec<Option<crate::native::LinkTarget>>, CodecError> {
    let Some(property) = sole_named_property("drawing", properties, name)? else {
        return Ok(Vec::new());
    };
    if !carrier_type_matches(name, &property.type_name) {
        return Err(CodecError::malformed(format_args!(
            "drawing source {name} has runtime type {}, which is not a source carrier",
            property.type_name
        )));
    }
    let is_list = is_link_list_type(&property.type_name);
    if !is_list && property.links().len() > 1 {
        return Err(CodecError::malformed(format_args!(
            "drawing source {name} has multiple targets"
        )));
    }
    let mut links = Vec::new();
    for link in property.links() {
        links.push(link.clone());
    }
    Ok(links)
}

fn is_link_carrier_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "App::PropertyLink"
            | "App::PropertyLinkChild"
            | "App::PropertyLinkGlobal"
            | "App::PropertyLinkHidden"
            | "App::PropertyLinkSub"
            | "App::PropertyLinkSubChild"
            | "App::PropertyLinkSubGlobal"
            | "App::PropertyLinkSubHidden"
            | "App::PropertyLinkList"
            | "App::PropertyLinkListChild"
            | "App::PropertyLinkListGlobal"
            | "App::PropertyLinkListHidden"
            | "App::PropertyLinkSubList"
            | "App::PropertyLinkSubListChild"
            | "App::PropertyLinkSubListGlobal"
            | "App::PropertyLinkSubListHidden"
            | "App::PropertyXLink"
            | "App::PropertyXLinkSub"
            | "App::PropertyXLinkSubHidden"
            | "App::PropertyXLinkList"
            | "App::PropertyXLinkSubList"
    )
}

fn is_link_list_type(type_name: &str) -> bool {
    matches!(
        type_name,
        "App::PropertyLinkList"
            | "App::PropertyLinkListChild"
            | "App::PropertyLinkListGlobal"
            | "App::PropertyLinkListHidden"
            | "App::PropertyLinkSubList"
            | "App::PropertyLinkSubListChild"
            | "App::PropertyLinkSubListGlobal"
            | "App::PropertyLinkSubListHidden"
            | "App::PropertyXLinkList"
            | "App::PropertyXLinkSubList"
    )
}

fn typed_single_link<'a>(
    properties: &[&'a PropertyRecord],
    name: &str,
    type_name: &str,
) -> Result<Option<&'a crate::native::LinkTarget>, CodecError> {
    let Some(property) = typed_property(properties, name, type_name)? else {
        return Ok(None);
    };
    match property.links() {
        [] => Ok(None),
        [link] => Ok(link.as_ref()),
        _ => Err(CodecError::malformed(format_args!(
            "{name} has multiple links"
        ))),
    }
}

fn typed_property<'a>(
    properties: &[&'a PropertyRecord],
    name: &str,
    type_name: &str,
) -> Result<Option<&'a PropertyRecord>, CodecError> {
    let Some(property) = sole_named_property("drawing", properties, name)? else {
        return Ok(None);
    };
    if property.type_name != type_name {
        return Err(CodecError::malformed(format_args!(
            "{name} has runtime type {}, expected {type_name}",
            property.type_name
        )));
    }
    Ok(Some(property))
}

fn drawing_parameters(
    ctx: &DecodeContext<'_>,
    properties: &[&PropertyRecord],
) -> Result<BTreeMap<String, String>, CodecError> {
    const NAMES: &[&str] = &[
        "X",
        "Y",
        "Scale",
        "Direction",
        "Rotation",
        "Caption",
        "FormatSpec",
        "MeasureType",
        "LockPosition",
    ];
    const VALIDATED_ONLY_NAMES: &[&str] = &[
        "ScaleType",
        "ProjectionType",
        "XDirection",
        "FormatSpecOverTolerance",
        "FormatSpecUnderTolerance",
        "Type",
        "Perspective",
    ];
    let mut parameters = BTreeMap::new();
    for name in NAMES {
        let Some(property) = sole_named_property("drawing", properties, name)? else {
            continue;
        };
        validate_drawing_property(ctx, name, property)?;
        let value = root_value(ctx, property, name)?.ok_or_else(|| {
            CodecError::malformed(format_args!("drawing property {name} has no root value"))
        })?;
        parameters.insert((*name).to_owned(), value.raw_xml.clone());
    }
    for name in VALIDATED_ONLY_NAMES {
        if let Some(property) = sole_named_property("drawing", properties, name)? {
            validate_drawing_property(ctx, name, property)?;
        }
    }
    Ok(parameters)
}

fn validate_drawing_property(
    ctx: &DecodeContext<'_>,
    name: &str,
    property: &PropertyRecord,
) -> Result<(), CodecError> {
    if !carrier_type_matches(name, &property.type_name) {
        return Err(CodecError::malformed(format_args!(
            "drawing property {name} has runtime type {}, which is not its registered carrier",
            property.type_name
        )));
    }
    let Some(value) = root_value(ctx, property, name)? else {
        return Err(CodecError::malformed(format_args!(
            "drawing property {name} has no root value"
        )));
    };
    if matches!(name, "Direction" | "XDirection") {
        if vector_value(value).is_none() {
            return Err(CodecError::malformed(format_args!(
                "drawing property {name} has an invalid vector value"
            )));
        }
    } else if matches!(name, "X" | "Y" | "Scale" | "Rotation")
        && scalar_value(name, &property.type_name, value).is_none()
    {
        return Err(CodecError::malformed(format_args!(
            "drawing property {name} has an invalid scalar value"
        )));
    }
    Ok(())
}

/// The properties of an object of the type `object_type` that its drawing
/// record reads. An annotation's property of another type than the reader's
/// refuses nothing: its PMI record states it or names it as unstated.
fn read_properties<'a>(object_type: &str, owned: &[&'a PropertyRecord]) -> Vec<&'a PropertyRecord> {
    let annotation = crate::annotation::is_annotation_type(object_type);
    owned
        .iter()
        .copied()
        .filter(|property| !annotation || carrier_type_matches(&property.name, &property.type_name))
        .collect()
}

/// Whether a drawing record reads the property `name` of the type
/// `type_name`, or reads no property of that name.
fn carrier_type_matches(name: &str, type_name: &str) -> bool {
    match name {
        "Source" => is_link_carrier_type(type_name),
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

fn ensure_unique_property_names(properties: &[&PropertyRecord]) -> Result<(), CodecError> {
    let mut names = BTreeSet::new();
    for property in properties {
        if names.contains(property.name.as_str()) {
            return Err(CodecError::malformed(format_args!(
                "drawing property {} occurs more than once",
                property.name
            )));
        }
        names.insert(property.name.as_str());
    }
    Ok(())
}

fn root_value<'a>(
    ctx: &DecodeContext<'_>,
    property: &'a PropertyRecord,
    name: &str,
) -> Result<Option<&'a ValueRecord>, CodecError> {
    let (expected_tag, allowed_extra_tags): (&str, &[&str]) = match name {
        "X" | "Y" | "Scale" | "Rotation" => ("Float", &[]),
        "Direction" | "XDirection" => ("PropertyVector", &[]),
        "Caption" | "FormatSpec" | "FormatSpecOverTolerance" | "FormatSpecUnderTolerance" => {
            ("String", &[])
        }
        "ScaleType" | "MeasureType" | "Type" | "ProjectionType" => ("Integer", &["CustomEnumList"]),
        "LockPosition" | "Perspective" => ("Bool", &[]),
        _ => return Ok(None),
    };
    let xml = ctx
        .parse_xml(property.xml.text(), "FreeCAD XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "drawing property {} has invalid XML: {error}",
                property.id
            ))
        })?;
    let property_node = xml.root_element();
    let mut selected_order = None;
    let mut order = 0;
    for node in property_node.descendants() {
        if !node.is_element() {
            continue;
        }
        if node.id() == property_node.id() {
            continue;
        }
        if node
            .parent()
            .is_some_and(|parent| parent.id() == property_node.id())
        {
            let tag = node.tag_name().name();
            if tag != expected_tag && !allowed_extra_tags.contains(&tag) {
                return Err(CodecError::malformed(format_args!(
                    "drawing property {name} has unexpected root element {tag}"
                )));
            }
            if tag == expected_tag && selected_order.replace(order).is_some() {
                return Err(CodecError::malformed(format_args!(
                    "drawing property {name} has multiple root values"
                )));
            }
        }
        order += 1;
    }
    match selected_order {
        None => Ok(None),
        Some(selected_order) => property
            .values()
            .iter()
            .find(|value| value.order == selected_order)
            .map(Some)
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "drawing property {} has an unretained root value",
                    property.id
                ))
            }),
    }
}

fn scalar_value(name: &str, type_name: &str, value: &ValueRecord) -> Option<FiniteReal> {
    let allowed_attributes: &[&str] =
        if name == "Scale" && type_name == "App::PropertyFloatConstraint" {
            &["value", "min", "max", "step"]
        } else {
            &["value"]
        };
    let mut scalar = None;
    for (attribute, text) in &value.attributes {
        if !allowed_attributes.contains(&attribute.as_str()) {
            return None;
        }
        let admitted = FiniteReal::new(text.parse().ok()?)?;
        if attribute == "value" {
            scalar = Some(admitted);
        }
    }
    scalar
}

#[cfg(test)]
pub(crate) mod tests;

mod structure;

pub(crate) use structure::{resolve_targets, targets_feature, transfer as transfer_neutral};

pub(crate) mod content;
