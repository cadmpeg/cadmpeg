// SPDX-License-Identifier: Apache-2.0
//! Transfer of `GuiDocument.xml` object appearance into neutral presentation records.

pub(crate) mod color;
pub(crate) mod link_override;
mod lists;
mod material;
mod native_records;
mod physical_material;
mod plan;
mod primitive_style;
pub(crate) mod property_value;
mod schema;
mod shape_appearance;
pub(crate) mod shape_index;
mod subelements;
mod techdraw;
mod tip_colors;
mod topology_colors;

use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::tree::XmlDocument;
use cadmpeg_core::decode::{ArenaClass, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::{Cause, DecodeParts, GivenUpPart, Part};
use cadmpeg_ir::SourceProvenance;

use crate::brep::ShapePayloadMeta;
use crate::loss::FreecadLossCode;
use crate::native::{
    property_bool_word, GuiDocumentRecord, GuiPropertyRecord, GuiViewProviderRecord, ObjectRecord,
    PropertyRecord,
};
use cadmpeg_brep::topology_transfer::TopologyOccurrence;
use color::{convert_packed_alpha, decode_color};
use lists::validate_gui_list_payloads;
use material::MaterialElement;
use native_records::{append_native_provider, gui_state};
use plan::{binding_id, object_appearance_id, provider_identity_key, AppearancePlan, PlanStart};
use primitive_style::{
    transfer_primitive_appearance, PrimitiveAppearanceSource, PrimitiveSize, PrimitiveStyle,
};
use schema::Admission as GuiSchemaAdmission;
use shape_appearance::transfer_shape_appearances;
use shape_index::{bodies_under, unbound_topology, GuiLookups, ShapeIndex, TopologyIndex};
use subelements::Subelement;
use topology_colors::{transfer_topology_colors, TopologyColorRequest};

pub(crate) use tip_colors::compared_shape_entries;

#[derive(Default)]
pub(crate) struct Graph {
    pub(crate) documents: Vec<GuiDocumentRecord>,
    pub(crate) providers: Vec<GuiViewProviderRecord>,
    pub(crate) properties: Vec<GuiPropertyRecord>,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) given_up: Option<GivenUpPart>,
}

impl Graph {
    fn properties_by_name(&self) -> HashMap<&str, HashMap<&str, &GuiPropertyRecord>> {
        let mut named = HashMap::<_, HashMap<_, _>>::new();
        for property in &self.properties {
            named
                .entry(property.owner.as_str())
                .or_default()
                .entry(property.name.as_str())
                .or_insert(property);
        }
        named
    }
}

pub(crate) struct GuiSources<'a, 'b> {
    pub(crate) entries: &'a BTreeMap<String, View<'b>>,
    pub(crate) shapes: &'a BTreeMap<String, Vec<u8>>,
    pub(crate) objects: &'a [ObjectRecord],
    pub(crate) properties: &'a [PropertyRecord],
    pub(crate) payloads: &'a [ShapePayloadMeta],
    pub(crate) discarded: &'a [&'a PropertyRecord],
    pub(crate) topology_occurrences: &'a [TopologyOccurrence],
    pub(crate) requires_alpha_conversion: bool,
}

pub(crate) fn transfer(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    bytes: &[u8],
    sources: &GuiSources<'_, '_>,
) -> Result<Graph, CodecError> {
    match transfer_xml(ctx, ir, bytes, sources) {
        Err(error @ (CodecError::Malformed(_) | CodecError::Truncated { .. })) => {
            source_only_graph(ctx, bytes, None, Cause::Unreadable, error)
        }
        Err(error @ CodecError::NotImplemented(_)) => {
            source_only_graph(ctx, bytes, None, Cause::Undecoded, error)
        }
        result => result,
    }
}

fn source_only_graph(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    schema_declaration: Option<&str>,
    cause: Cause,
    error: CodecError,
) -> Result<Graph, CodecError> {
    let mut graph = Graph::default();
    graph.documents.push(GuiDocumentRecord {
        id: ("fcstd:gui:document#0").to_owned(),
        schema_version: schema_declaration.map(ToOwned::to_owned),
        attributes: BTreeMap::new(),
        states: Vec::new(),
    });
    let part = Part::at(
        crate::dialect::registry_ids::FORMAT,
        "archive-entry",
        0,
        bytes,
        [ArenaClass::Model],
    )
    .named("GuiDocument.xml")
    .in_stream(cadmpeg_ir::stream_name!("GuiDocument.xml"))
    .contained_in(
        Identity::new(crate::native::native_id("document", "0")).map_err(CodecError::malformed)?,
    );
    graph.given_up = Some(ctx.give_up_part(part, cause, error)?);
    Ok(graph)
}

fn transfer_xml(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    bytes: &[u8],
    sources: &GuiSources<'_, '_>,
) -> Result<Graph, CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::Malformed("GuiDocument.xml is not UTF-8".into()))?;
    let xml = ctx.parse_xml(text, "FreeCAD XML tree").map_err(|error| {
        let CodecError::Malformed(error) = error else {
            return error;
        };
        CodecError::malformed(format_args!("invalid GuiDocument.xml: {error}"))
    })?;
    let schema_declaration = crate::container::canonical_attribute(
        xml.root_element(),
        "SchemaVersion",
        "schemaVersion",
    )?;
    let admission = schema::classify(schema_declaration.as_deref());
    let transferred = transfer_schema_one(ctx, ir, &xml, schema_declaration.as_deref(), sources);
    let mut graph = match transferred {
        Ok((graph, plan)) => {
            plan.apply(ir);
            graph
        }
        Err(
            error @ (CodecError::Malformed(_)
            | CodecError::Truncated { .. }
            | CodecError::NotImplemented(_)),
        ) => {
            let cause = match (&error, &admission) {
                (CodecError::NotImplemented(_), _) | (_, GuiSchemaAdmission::Unverified { .. }) => {
                    Cause::Undecoded
                }
                _ => Cause::Unreadable,
            };
            source_only_graph(ctx, bytes, schema_declaration.as_deref(), cause, error)?
        }
        Err(error) => return Err(error),
    };
    if let GuiSchemaAdmission::Unverified { declaration } = admission {
        let declaration = declaration.as_deref().unwrap_or("missing");
        graph
            .losses
            .push(FreecadLossCode::SourceGuiSchemaUnverified.note(format!(
                "GuiDocument.xml declares schema {declaration}; attempted the schema-1 vocabulary"
            )));
    }
    Ok(graph)
}

fn transfer_schema_one(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    xml: &XmlDocument<'_>,
    schema_declaration: Option<&str>,
    sources: &GuiSources<'_, '_>,
) -> Result<(Graph, AppearancePlan), CodecError> {
    let entries = sources.entries;
    let objects = sources.objects;
    let properties = sources.properties;
    let payloads = sources.payloads;
    let requires_alpha_conversion = sources.requires_alpha_conversion;
    let root = xml.root_element();
    let mut plan = AppearancePlan::default();
    let mut states = Vec::new();
    for (order, node) in root
        .children()
        .filter(roxmltree::Node::is_element)
        .filter(|node| !node.has_tag_name("ViewProviderData"))
        .enumerate()
    {
        states.push(gui_state(xml, order, node)?);
    }
    let document = GuiDocumentRecord {
        id: "fcstd:gui:document#0".into(),
        schema_version: schema_declaration.map(ToOwned::to_owned),
        attributes: root
            .attributes()
            .map(|attribute| Ok((attribute.name().to_owned(), attribute.value().to_owned())))
            .collect::<Result<_, CodecError>>()?,
        states,
    };
    let mut objects_by_name = HashMap::new();
    for object in objects {
        objects_by_name.insert(object.name().as_str(), object.id().as_str());
    }
    let mut native_providers = Vec::new();
    let mut native_properties = Vec::new();
    let mut losses = Vec::new();

    let mut properties_by_id = HashMap::new();
    for property in properties {
        properties_by_id
            .entry(property.id.as_str())
            .or_insert(property);
    }
    let mut payloads_by_owner = HashMap::<&str, Vec<(&str, &str)>>::new();
    for payload in payloads {
        if let Some(property) = properties_by_id.get(payload.property.as_str()) {
            payloads_by_owner
                .entry(property.owner.as_str())
                .or_default()
                .push((property.name.as_str(), payload.id.as_str()));
        }
    }
    let discarded = sources
        .discarded
        .iter()
        .filter(|p| p.name == "Shape")
        .map(|p| (p.owner.as_str(), *p))
        .collect::<HashMap<_, _>>();
    let mut lookups = GuiLookups {
        unbound: HashMap::new(),
        shapes: ShapeIndex::new(properties, payloads, sources.topology_occurrences),
        topology: TopologyIndex::new(ir),
    };
    let mut provider_names = HashSet::new();
    let mut view_provider_data = xml
        .descendants()
        .filter(|node| node.has_tag_name("ViewProviderData"));
    let first_view_provider_data = view_provider_data.next();
    if view_provider_data.next().is_some() {
        return Err(CodecError::Malformed(
            "GuiDocument.xml has multiple ViewProviderData containers".into(),
        ));
    }
    let mut providers = Vec::new();
    providers.extend(
        xml.descendants()
            .filter(|node| node.has_tag_name("ViewProvider")),
    );
    if let Some(container) = first_view_provider_data {
        let declared = container
            .attribute("Count")
            .and_then(|value| value.parse::<usize>().ok())
            .ok_or_else(|| CodecError::Malformed("invalid ViewProviderData Count".into()))?;
        if declared != providers.len() {
            return Err(CodecError::malformed(format_args!(
                "ViewProviderData Count={declared} but {} records were found",
                providers.len()
            )));
        }
    }
    for (provider_order, provider) in providers.into_iter().enumerate() {
        let Some(name) = provider.attribute("name") else {
            return Err(CodecError::Malformed("ViewProvider has no name".into()));
        };
        if !provider_names.insert(name) {
            return Err(CodecError::Malformed(
                "GuiDocument.xml has duplicate ViewProvider names".into(),
            ));
        }
        let provider_key = provider_identity_key(name);
        let provider_start = PlanStart {
            appearances: plan.appearances.len(),
            bindings: plan.bindings.len(),
        };
        let Some(object_id) = objects_by_name.get(name).copied() else {
            append_native_provider(
                xml,
                provider,
                provider_order,
                None,
                &mut native_providers,
                &mut native_properties,
            )?;
            continue;
        };
        append_native_provider(
            xml,
            provider,
            provider_order,
            Some(object_id),
            &mut native_providers,
            &mut native_properties,
        )?;
        let properties_node = crate::native::unique_child_element(
            provider,
            "Properties",
            "GUI record has multiple child containers",
        )?
        .ok_or_else(|| {
            CodecError::malformed(format_args!("ViewProvider {name} has no Properties"))
        })?;
        let mut property_nodes = Vec::new();
        property_nodes.extend(
            properties_node
                .children()
                .filter(|node| node.has_tag_name("Property")),
        );
        let mut values = HashMap::new();
        for property in property_nodes.iter().copied().filter(|property| {
            property
                .attribute("name")
                .and_then(presentation_property_type)
                .is_some_and(|expected| property.attribute("type") == Some(expected))
        }) {
            if let (Some(name), Some(value)) = (
                property.attribute("name"),
                property.children().find(roxmltree::Node::is_element),
            ) {
                values.insert(name, value);
            }
        }
        if let Some(shape) = discarded.get(object_id) {
            let lists = [
                "DiffuseColor",
                "LineColorArray",
                "PointColorArray",
                "ShapeAppearance",
            ];
            let side = |name: &str| entries.get(values.get(name)?.attribute("file")?).copied();
            let indexed = lists.iter().filter_map(|name| side(name)).any(|mut view| {
                matches!(view.i32_le(), Some(n) if n > 1 || (n < 0 && view.u32_le().is_some_and(|count| count > 1)))
            });
            let primitive = [
                "LineColor",
                "LineMaterial",
                "LineWidth",
                "PointColor",
                "PointMaterial",
                "PointSize",
            ];
            if indexed
                || primitive.iter().any(|name| values.contains_key(name))
                || lists[..3].iter().any(|name| values.contains_key(name))
            {
                let counts = match unbound_topology(ctx, sources, shape, indexed) {
                    Ok(counts) => counts,
                    Err(error) if crate::brep::pipeline::costs_one_shape(&error) => {
                        let record = crate::native::native_child_id(
                            "shape-payload",
                            &shape.id,
                            "appearance",
                        );
                        losses.push(crate::brep::pipeline::shape_given_up(
                            record, shape, &error,
                        )?);
                        HashMap::new()
                    }
                    Err(error) => return Err(error),
                };
                lookups.unbound.insert(object_id, counts);
            }
        }
        let property_provenance = |property_name: &str, type_name: &str| {
            let offset = property_nodes
                .iter()
                .find(|property| {
                    property.attribute("name") == Some(property_name)
                        && property.attribute("type") == Some(type_name)
                })
                .map_or(0, |property| {
                    cadmpeg_core::decode::u64_from_index(xml.source_range(property.range()).start)
                });
            gui_provider_property_provenance(name, property_name, offset)
        };
        let visibility = values
            .get("Visibility")
            .and_then(|value| value.attribute("value"))
            .and_then(property_bool_word);
        let transparency = values
            .get("Transparency")
            .and_then(|value| value.attribute("value"))
            .and_then(|value| value.parse::<f32>().ok())
            .map(|percent| percent / 100.0);
        let packed_color = values
            .get("ShapeColor")
            .and_then(|value| value.attribute("value"))
            .and_then(|value| value.parse::<u32>().ok())
            .map(|value| convert_packed_alpha(value, requires_alpha_conversion));
        let material = values
            .get("ShapeMaterial")
            .map(|node| MaterialElement::new(*node, requires_alpha_conversion));
        let shape_color = match packed_color {
            Some(packed) => {
                let transparency = match transparency {
                    Some(stated)
                        if cadmpeg_ir::scalar::Fraction::new(f64::from(stated)).is_none() =>
                    {
                        push_gui_appearance_loss(
                            &mut losses,
                            FreecadLossCode::AppearanceStateNotTransferred,
                            format_args!(
                                "FCStd provider {name} stores a Transparency outside 0 to 100 percent; its ShapeColor is taken as opaque"
                            ),
                            property_provenance("Transparency", "App::PropertyPercent"),
                        );
                        Some(0.0)
                    }
                    stated => stated,
                };
                Some(decode_color(packed, transparency)?)
            }
            None => match &material {
                Some(material) => material.base_color_or_opaque(
                    name,
                    "ShapeMaterial",
                    &mut losses,
                    property_provenance("ShapeMaterial", "App::PropertyMaterial"),
                )?,
                None => None,
            },
        };
        let shape_payloads = payloads_by_owner
            .get(object_id)
            .into_iter()
            .flatten()
            .filter(|(property, _)| *property == "Shape")
            .map(|(_, payload)| *payload)
            .collect::<Vec<_>>();
        let body_ids = bodies_under(&lookups.topology.bodies, ir, shape_payloads.iter().copied());
        if let Some(visible) = visibility {
            plan.body_visibility
                .extend(body_ids.iter().map(|id| (id.clone(), visible)));
        }
        if let Some(file) = values
            .get("DiffuseColor")
            .and_then(|value| value.attribute("file"))
        {
            transfer_topology_colors(
                ir,
                &mut plan,
                TopologyColorRequest {
                    provider_name: name,
                    provider_key: &provider_key,
                    provider_start,
                    object_id,
                    entry_name: file,
                    kind: Subelement::Face,
                    provenance: property_provenance("DiffuseColor", "App::PropertyColorList"),
                },
                sources,
                &lookups,
                &mut losses,
            )?;
        }
        let line_color = material::primitive_color(
            &values,
            name,
            ["LineColor", "LineMaterial"],
            requires_alpha_conversion,
            &mut losses,
            property_provenance("LineMaterial", "App::PropertyMaterial"),
        )?;
        let line_width = PrimitiveSize::from_source(
            values
                .get("LineWidth")
                .and_then(|value| value.attribute("value")),
        );
        if line_color.is_some() || !matches!(line_width, PrimitiveSize::Absent) {
            transfer_primitive_appearance(
                ir,
                &lookups,
                &mut plan,
                &mut losses,
                PrimitiveAppearanceSource {
                    provider_name: name,
                    object_id,
                    base_color: line_color,
                    style: PrimitiveStyle::Line(line_width),
                    payload_ids: &shape_payloads,
                    provenance: property_provenance("LineWidth", "App::PropertyFloatConstraint"),
                },
            )?;
        }
        if let Some(style) = values
            .get("DrawStyle")
            .and_then(|value| value.attribute("value"))
            .filter(|style| *style != "0")
        {
            push_gui_appearance_loss(
                &mut losses,
                FreecadLossCode::AppearanceLineStyleNotTransferred,
                format_args!(
                    "FCStd provider {name} stores DrawStyle {style}; the neutral line appearance states no line pattern"
                ),
                property_provenance("DrawStyle", "App::PropertyEnumeration"),
            );
        }
        if let Some(file) = values
            .get("LineColorArray")
            .and_then(|value| value.attribute("file"))
        {
            transfer_topology_colors(
                ir,
                &mut plan,
                TopologyColorRequest {
                    provider_name: name,
                    provider_key: &provider_key,
                    provider_start,
                    object_id,
                    entry_name: file,
                    kind: Subelement::Edge,
                    provenance: property_provenance("LineColorArray", "App::PropertyColorList"),
                },
                sources,
                &lookups,
                &mut losses,
            )?;
        }
        let point_color = material::primitive_color(
            &values,
            name,
            ["PointColor", "PointMaterial"],
            requires_alpha_conversion,
            &mut losses,
            property_provenance("PointMaterial", "App::PropertyMaterial"),
        )?;
        let point_size = PrimitiveSize::from_source(
            values
                .get("PointSize")
                .and_then(|value| value.attribute("value")),
        );
        if point_color.is_some() || !matches!(point_size, PrimitiveSize::Absent) {
            transfer_primitive_appearance(
                ir,
                &lookups,
                &mut plan,
                &mut losses,
                PrimitiveAppearanceSource {
                    provider_name: name,
                    object_id,
                    base_color: point_color,
                    style: PrimitiveStyle::Point(point_size),
                    payload_ids: &shape_payloads,
                    provenance: property_provenance("PointSize", "App::PropertyFloatConstraint"),
                },
            )?;
        }
        if let Some(file) = values
            .get("PointColorArray")
            .and_then(|value| value.attribute("file"))
        {
            transfer_topology_colors(
                ir,
                &mut plan,
                TopologyColorRequest {
                    provider_name: name,
                    provider_key: &provider_key,
                    provider_start,
                    object_id,
                    entry_name: file,
                    kind: Subelement::Vertex,
                    provenance: property_provenance("PointColorArray", "App::PropertyColorList"),
                },
                sources,
                &lookups,
                &mut losses,
            )?;
        }
        for property in ["LineMaterial", "PointMaterial"] {
            let image = values.get(property).is_some_and(|node| {
                MaterialElement::new(*node, requires_alpha_conversion).has_image()
            });
            material::charge_images(
                &mut losses,
                name,
                property,
                usize::from(image),
                property_provenance(property, "App::PropertyMaterial"),
            );
        }
        if material.as_ref().is_some_and(MaterialElement::has_image) {
            material::charge_images(
                &mut losses,
                name,
                "ShapeMaterial",
                1,
                property_provenance("ShapeMaterial", "App::PropertyMaterial"),
            );
        }
        let Some(shape_color) = shape_color else {
            continue;
        };
        let appearance_id = object_appearance_id(&provider_key)?;
        plan.appearances.push(Appearance {
            name: Some(format!("{name} shape appearance")),
            asset_guid: material.as_ref().and_then(MaterialElement::uuid),
            properties: material
                .as_ref()
                .map(MaterialElement::properties)
                .unwrap_or_default(),
            ..Appearance::of_color(
                appearance_id.clone(),
                "FCStd ViewProvider ShapeMaterial",
                shape_color,
            )
        });
        for (index, body) in body_ids.into_iter().enumerate() {
            let id = binding_id(format_args!(
                "fcstd:appearance:binding#{provider_key}:{index}"
            ))?;
            plan.bind(id, AppearanceTarget::Body(body), &appearance_id, object_id);
        }
    }
    let mut graph = Graph {
        documents: vec![document],
        providers: native_providers,
        properties: native_properties,
        losses,
        given_up: None,
    };
    let material_lists =
        validate_gui_list_payloads(&graph.properties, entries, requires_alpha_conversion)?;
    let mut material_losses = Vec::new();
    transfer_shape_appearances(
        ir,
        &mut plan,
        &graph,
        &material_lists,
        sources,
        &lookups,
        &mut material_losses,
    )?;
    tip_colors::bind(
        ctx,
        ir,
        &mut plan,
        &tip_colors::Request {
            graph: &graph,
            material_lists: &material_lists,
            sources,
            lookups: &lookups,
        },
        &mut material_losses,
    )?;
    physical_material::assign(&mut plan, &graph, properties);
    append_graph_losses(&mut graph, material_losses);
    Ok((graph, plan))
}

fn property_record_provenance(property: &GuiPropertyRecord) -> SourceProvenance {
    SourceProvenance::in_stream(
        "fcstd",
        cadmpeg_ir::stream_name!("GuiDocument.xml"),
        property.xml.start(),
    )
    .with_tag(property.id.clone())
}

fn append_graph_losses(graph: &mut Graph, losses: Vec<LossNote>) {
    graph.losses.extend(losses);
}

fn push_gui_appearance_loss(
    losses: &mut Vec<LossNote>,
    code: FreecadLossCode,
    message: std::fmt::Arguments<'_>,
    provenance: SourceProvenance,
) {
    losses.push(code.note(message.to_string()).with_provenance(provenance));
}

fn gui_provider_property_provenance(
    provider_name: &str,
    property_name: &str,
    offset: u64,
) -> SourceProvenance {
    let tag = format!("ViewProvider {provider_name} property {property_name}");
    SourceProvenance::in_stream("fcstd", cadmpeg_ir::stream_name!("GuiDocument.xml"), offset)
        .with_tag(tag)
}

fn presentation_property_type(name: &str) -> Option<&'static str> {
    match name {
        "Visibility" => Some("App::PropertyBool"),
        "DisplayMode" | "DrawStyle" | "SelectionStyle" => Some("App::PropertyEnumeration"),
        "Transparency" => Some("App::PropertyPercent"),
        "ShapeColor" | "LineColor" | "PointColor" => Some("App::PropertyColor"),
        "ShapeMaterial" | "LineMaterial" | "PointMaterial" => Some("App::PropertyMaterial"),
        "DiffuseColor" | "LineColorArray" | "PointColorArray" => Some("App::PropertyColorList"),
        "ShapeAppearance" => Some("App::PropertyMaterialList"),
        "LineWidth" | "PointSize" => Some("App::PropertyFloatConstraint"),
        _ => None,
    }
}

#[cfg(test)]
pub(crate) mod tests;
