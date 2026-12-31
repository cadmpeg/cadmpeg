// SPDX-License-Identifier: Apache-2.0
//! Autodesk FBX inspection, dialect classification, scene lowering, and CADIR v11 decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{id_from_index, u64_from_index, ArenaClass, DecodeContext, View};
use cadmpeg_core::dialect::DialectLayers;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{DecodeBody, Decoded};
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId, TessellationId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::decode::DecodeTransfer;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::tessellation::{Meshed, Tessellation};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{
    CadIr, ContainerKind, ContainerSummary, ExternalDocument, SourceFidelity, SourceMeta,
};

use crate::ast::{clean_object_name, FbxDocument, FbxNode, FbxProperty};
use crate::detect::{self, FbxProbe};
use crate::layers::{self, FbxMeshLayers, TriangulatedFace};
use crate::loss::FbxLossCode;
use crate::materials::{
    self, FbxMaterial, FbxTexture, FbxVideo, MaterialScene, MaterialTextureLink,
    TessMaterialBinding, MAX_FBX_MATERIALS, MAX_FBX_TEXTURES, MAX_FBX_VIDEOS,
};
use crate::nurbs::{self, FbxNurbsGeometry, NurbsEmitEnv};
use crate::{ascii, binary};

/// Default FBX `UnitScaleFactor` in centimeters (1 FBX unit = 1 cm = 10 mm).
const DEFAULT_UNIT_SCALE_CM: f64 = 1.0;

/// Centimeters to millimeters conversion factor.
const CM_TO_MM: f64 = 10.0;

/// Maximum top-level container entries reported by `inspect`.
// resource-cap: MAX_INSPECT_ENTRIES = 2
const MAX_INSPECT_ENTRIES: usize = 256;

/// Maximum triangles admitted from one polygon mesh.
// resource-cap: MAX_TRIANGLES_PER_MESH = 2
const MAX_TRIANGLES_PER_MESH: usize = 4_000_000;

/// Maximum scene models lowered into CADIR product definitions.
// resource-cap: MAX_SCENE_MODELS = 2
const MAX_SCENE_MODELS: usize = 65_536;

/// Maximum geometries lowered into CADIR tessellations.
// resource-cap: MAX_SCENE_GEOMETRIES = 2
const MAX_SCENE_GEOMETRIES: usize = 65_536;

#[derive(Debug, Default)]
struct HeaderInfo {
    header_version: Option<i64>,
    fbx_version: Option<i64>,
    creator: Option<String>,
    creation_time: Option<String>,
}

#[derive(Debug, Clone, Copy)]
struct GlobalSettingsInfo {
    unit_scale_cm: f64,
    unit_scale_invalid: bool,
    up_axis: (i32, i32),
    front_axis: (i32, i32),
    coord_axis: (i32, i32),
}

impl Default for GlobalSettingsInfo {
    fn default() -> Self {
        Self {
            unit_scale_cm: DEFAULT_UNIT_SCALE_CM,
            unit_scale_invalid: false,
            up_axis: (1, 1),
            front_axis: (2, 1),
            coord_axis: (0, 1),
        }
    }
}

struct FbxGeometryMesh {
    fbx_id: i64,
    name: String,
    vertices: Vec<[f64; 3]>,
    polygon_vertex_indices: Vec<i32>,
    layers: FbxMeshLayers,
}

struct FbxModelNode {
    fbx_id: i64,
    name: String,
    subclass: String,
    lcl_translation: [f64; 3],
    lcl_rotation: [f64; 3],
    lcl_scaling: [f64; 3],
    rotation_offset: [f64; 3],
    rotation_pivot: [f64; 3],
    pre_rotation: Option<[f64; 3]>,
    post_rotation: Option<[f64; 3]>,
    scaling_offset: [f64; 3],
    scaling_pivot: [f64; 3],
    geometric_translation: [f64; 3],
    geometric_rotation: [f64; 3],
    geometric_scaling: [f64; 3],
    rotation_order: i32,
    visible: Option<bool>,
}

#[derive(Debug, Default)]
struct UnloweredInventory {
    nurbs_subd: usize,
    unsupported_material_nodes: usize,
    deformer: usize,
    animation: usize,
    light_camera: usize,
}

struct FbxScene {
    header: HeaderInfo,
    globals: GlobalSettingsInfo,
    geometries: Vec<FbxGeometryMesh>,
    nurbs: Vec<FbxNurbsGeometry>,
    materials: Vec<FbxMaterial>,
    textures: Vec<FbxTexture>,
    videos: Vec<FbxVideo>,
    models: Vec<FbxModelNode>,
    /// `(child_id, parent_id)` from `Connections` (`C: "OO", child, parent`).
    oo_connections: Vec<(i64, i64)>,
    /// `(child_id, parent_id, property_name)` from `Connections` (`C: "OP", child, parent, prop`).
    op_connections: Vec<(i64, i64, String)>,
    inventory: UnloweredInventory,
    scan_capped: bool,
}

fn parse_document<'a>(
    ctx: &DecodeContext<'a>,
    root: View<'a>,
    skip_arrays: bool,
) -> Result<FbxDocument, CodecError> {
    let probe = detect::probe(root.window()).ok_or_else(|| {
        CodecError::WrongFormat("not an Autodesk FBX binary or ASCII file".into())
    })?;
    match probe {
        FbxProbe::Binary { .. } => binary::parse(ctx, root, skip_arrays),
        FbxProbe::Ascii => ascii::parse(ctx, root.window()),
    }
}

pub(crate) fn classify(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<DialectLayers, CodecError> {
    let doc = parse_document(ctx, root, true)?;
    let header = extract_header(&doc);
    let globals = extract_global_settings(&doc);
    Ok(doc
        .dialect
        .layers(declared_entries(&doc, &header, &globals)))
}

pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let doc = parse_document(ctx, root, true)?;
    let header = extract_header(&doc);
    let globals = extract_global_settings(&doc);
    let declared = declared_entries(&doc, &header, &globals);

    let mut entries = Vec::new();
    for node in doc.nodes.iter().take(MAX_INSPECT_ENTRIES) {
        let mut attrs = BTreeMap::new();
        attrs.insert("children".to_owned(), node.children.len().to_string());
        if node.name == "Objects" {
            let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
            for child in &node.children {
                let count = by_kind.entry(child.name.as_str()).or_insert(0_usize);
                *count = count
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("FBX Objects child count overflowed"))?;
            }
            for (kind, count) in by_kind {
                attrs.insert(kind.to_ascii_lowercase(), count.to_string());
            }
        }
        let role = match node.name.as_str() {
            "FBXHeaderExtension" | "GlobalSettings" | "Documents" | "Definitions" => {
                ContainerRole::Metadata
            }
            "Objects" | "Connections" => ContainerRole::ModelData,
            _ => ContainerRole::Section,
        };
        entries.push(ContainerEntry {
            name: node.name.clone(),
            role,
            storage: EntryStorage::verbatim(VerbatimLabel::Stored, 0),
            attributes: attrs,
        });
    }

    let kind = if doc.dialect.is_binary() {
        ContainerKind::Binary
    } else {
        ContainerKind::Flat
    };
    let version_text = header
        .fbx_version
        .or_else(|| doc.binary_version.map(i64::from))
        .map_or_else(|| "unknown".to_owned(), |v| v.to_string());
    let notes = vec![format!(
        "Autodesk FBX {} (version {version_text}, {} top-level section(s), {} node(s))",
        doc.dialect.label(),
        doc.nodes.len(),
        doc.total_node_count
    )];

    Ok(ContainerSummary::new(
        doc.dialect.layers(declared),
        kind,
        entries,
        doc.losses,
        notes,
    ))
}

pub(crate) fn decode(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Decoded, CodecError> {
    let holds_model = ctx.depth().scope().holds(ArenaClass::Model);
    let doc = parse_document(ctx, root, !holds_model)?;
    let mut losses = doc.losses.clone();
    let scene = extract_scene(&doc, &mut losses);

    if scene.globals.unit_scale_invalid {
        losses.push(FbxLossCode::UnitsInvalid.note(
            "FBX GlobalSettings UnitScaleFactor is non-positive or non-finite; defaulting to 1.0 cm (10.0 mm)",
        ));
    }
    if scene.scan_capped {
        losses.push(
            FbxLossCode::ScanCapped
                .note("FBX scene model or geometry count exceeded admission cap"),
        );
    }

    let attributes = build_attributes(&doc, &scene);
    let declared = declared_entries(&doc, &scene.header, &scene.globals);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    let mut ir = CadIr::empty();

    let has_model_content = !scene.geometries.is_empty()
        || !scene.nurbs.is_empty()
        || !scene.models.is_empty()
        || !scene.materials.is_empty()
        || !scene.textures.is_empty()
        || !scene.videos.is_empty()
        || scene.inventory.nurbs_subd > 0
        || scene.inventory.unsupported_material_nodes > 0
        || scene.inventory.deformer > 0
        || scene.inventory.animation > 0
        || scene.inventory.light_camera > 0;

    if holds_model {
        lower_scene(ctx, &scene, &mut ir, &mut losses)?;
        emit_inventory_losses(&scene.inventory, &mut losses);
    } else if has_model_content {
        body.source_holds(ArenaClass::Model);
    }

    ir.source = Some(SourceMeta::classified(
        doc.dialect.layers(declared),
        attributes,
    ));
    body.losses.extend(losses);

    Ok(Decoded {
        ir,
        body,
        source_fidelity: SourceFidelity::for_root(root),
    })
}

fn declared_entries(
    doc: &FbxDocument,
    header: &HeaderInfo,
    globals: &GlobalSettingsInfo,
) -> Vec<(NonBlankString, String)> {
    let mut out = Vec::new();
    out.push((
        cadmpeg_core::nonblank_const!("encoding"),
        doc.dialect.label().to_owned(),
    ));
    if let Some(version) = header
        .fbx_version
        .or_else(|| doc.binary_version.map(i64::from))
    {
        out.push((
            cadmpeg_core::nonblank_const!("version"),
            version.to_string(),
        ));
    }
    if let Some(creator) = &header.creator {
        if !creator.trim().is_empty() {
            out.push((cadmpeg_core::nonblank_const!("creator"), creator.clone()));
        }
    }
    out.push((
        cadmpeg_core::nonblank_const!("unit_scale_cm"),
        format!("{}", globals.unit_scale_cm),
    ));
    out
}

fn build_attributes(doc: &FbxDocument, scene: &FbxScene) -> BTreeMap<NonBlankString, String> {
    let mut attrs = BTreeMap::new();
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.encoding"),
        doc.dialect.label().to_owned(),
    );
    if let Some(ver) = doc.binary_version {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.binary_version"),
            ver.to_string(),
        );
    }
    if let Some(ver) = scene
        .header
        .fbx_version
        .or_else(|| doc.binary_version.map(i64::from))
    {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.version"),
            ver.to_string(),
        );
    }
    if let Some(hv) = scene.header.header_version {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.header_version"),
            hv.to_string(),
        );
    }
    if let Some(creator) = &scene.header.creator {
        if !creator.trim().is_empty() {
            attrs.insert(
                cadmpeg_core::nonblank_const!("fbx.creator"),
                creator.clone(),
            );
        }
    }
    if let Some(ts) = &scene.header.creation_time {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.creation_time"),
            ts.clone(),
        );
    }
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.unit_scale_factor_cm"),
        format!("{}", scene.globals.unit_scale_cm),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.up_axis"),
        format_axis(scene.globals.up_axis),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.front_axis"),
        format_axis(scene.globals.front_axis),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.coord_axis"),
        format_axis(scene.globals.coord_axis),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.node_count"),
        doc.total_node_count.to_string(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.geometry_count"),
        scene.geometries.len().to_string(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_const!("fbx.model_count"),
        scene.models.len().to_string(),
    );
    let (raw_bytes, array_elements) = accumulate_payload_stats(&doc.nodes);
    if raw_bytes > 0 {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.raw_payload_bytes"),
            raw_bytes.to_string(),
        );
    }
    if array_elements > 0 {
        attrs.insert(
            cadmpeg_core::nonblank_const!("fbx.array_element_count"),
            array_elements.to_string(),
        );
    }
    attrs
}

fn accumulate_payload_stats(nodes: &[FbxNode]) -> (u64, u64) {
    let mut raw_bytes = 0_u64;
    let mut array_elements = 0_u64;
    let mut stack: Vec<&FbxNode> = nodes.iter().collect();
    while let Some(node) = stack.pop() {
        for prop in &node.properties {
            if let Some(len) = prop.raw_len() {
                if let Some(next) = raw_bytes.checked_add(u64_from_index(len)) {
                    raw_bytes = next;
                }
            }
            if let Some(count) = prop.array_len() {
                if let Some(next) = array_elements.checked_add(u64_from_index(count)) {
                    array_elements = next;
                }
            }
        }
        stack.extend(node.children.iter());
    }
    (raw_bytes, array_elements)
}

fn format_axis((axis, sign): (i32, i32)) -> String {
    let prefix = if sign < 0 { '-' } else { '+' };
    let letter = match axis {
        0 => 'X',
        1 => 'Y',
        2 => 'Z',
        _ => '?',
    };
    format!("{prefix}{letter}")
}

fn extract_header(doc: &FbxDocument) -> HeaderInfo {
    let mut info = HeaderInfo::default();
    let Some(hdr) = doc.nodes.iter().find(|n| n.name == "FBXHeaderExtension") else {
        return info;
    };
    if let Some(node) = hdr.child("FBXHeaderVersion") {
        info.header_version = node.properties.first().and_then(FbxProperty::as_i64);
    }
    if let Some(node) = hdr.child("FBXVersion") {
        info.fbx_version = node.properties.first().and_then(FbxProperty::as_i64);
    }
    if let Some(node) = hdr.child("Creator") {
        info.creator = node
            .properties
            .first()
            .and_then(FbxProperty::as_str)
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
    }
    if let Some(ts) = hdr.child("CreationTimeStamp") {
        let field = |name: &str| {
            ts.child(name)
                .and_then(|n| n.properties.first())
                .and_then(FbxProperty::as_i64)
        };
        if let (Some(y), Some(mo), Some(d)) = (field("Year"), field("Month"), field("Day")) {
            let h = field("Hour").unwrap_or(0);
            let mi = field("Minute").unwrap_or(0);
            let s = field("Second").unwrap_or(0);
            info.creation_time = Some(format!("{y:04}-{mo:02}-{d:02}T{h:02}:{mi:02}:{s:02}"));
        }
    }
    info
}

fn find_fbx_property<'a>(node: &'a FbxNode, target_name: &str) -> Option<&'a [FbxProperty]> {
    if let Some(p70) = node.child("Properties70") {
        for p in p70.children_named("P") {
            if p.properties.first().and_then(FbxProperty::as_str) == Some(target_name)
                && p.properties.len() > 4
            {
                return Some(&p.properties[4..]);
            }
        }
    }
    if let Some(p60) = node.child("Properties60") {
        for p in p60.children_named("Property") {
            if p.properties.first().and_then(FbxProperty::as_str) == Some(target_name)
                && p.properties.len() > 3
            {
                return Some(&p.properties[3..]);
            }
        }
    }
    None
}

fn find_vec3_property(node: &FbxNode, target_name: &str) -> Option<[f64; 3]> {
    let vals = find_fbx_property(node, target_name)?;
    if vals.len() < 3 {
        return None;
    }
    Some([vals[0].as_f64()?, vals[1].as_f64()?, vals[2].as_f64()?])
}

fn find_i32_property(node: &FbxNode, target_name: &str) -> Option<i32> {
    let vals = find_fbx_property(node, target_name)?;
    vals.first()
        .and_then(FbxProperty::as_i64)
        .and_then(|v| i32::try_from(v).ok())
}

fn find_f64_property(node: &FbxNode, target_name: &str) -> Option<f64> {
    let vals = find_fbx_property(node, target_name)?;
    vals.first().and_then(FbxProperty::as_f64)
}

fn extract_global_settings(doc: &FbxDocument) -> GlobalSettingsInfo {
    let mut info = GlobalSettingsInfo::default();
    let Some(gs) = doc.nodes.iter().find(|n| n.name == "GlobalSettings") else {
        return info;
    };
    if let Some(scale) = find_f64_property(gs, "UnitScaleFactor") {
        if scale.is_finite() && scale > 0.0 {
            info.unit_scale_cm = scale;
        } else {
            info.unit_scale_invalid = true;
        }
    }
    if let Some(axis) = find_i32_property(gs, "UpAxis") {
        info.up_axis.0 = axis;
    }
    if let Some(sign) = find_i32_property(gs, "UpAxisSign") {
        info.up_axis.1 = sign;
    }
    if let Some(axis) = find_i32_property(gs, "FrontAxis") {
        info.front_axis.0 = axis;
    }
    if let Some(sign) = find_i32_property(gs, "FrontAxisSign") {
        info.front_axis.1 = sign;
    }
    if let Some(axis) = find_i32_property(gs, "CoordAxis") {
        info.coord_axis.0 = axis;
    }
    if let Some(sign) = find_i32_property(gs, "CoordAxisSign") {
        info.coord_axis.1 = sign;
    }
    info
}

fn bump_inventory(counter: &mut usize, delta: usize, scan_capped: &mut bool) {
    match counter.checked_add(delta) {
        Some(next) => *counter = next,
        None => *scan_capped = true,
    }
}

fn extract_scene(doc: &FbxDocument, losses: &mut Vec<LossNote>) -> FbxScene {
    let header = extract_header(doc);
    let globals = extract_global_settings(doc);
    let mut geometries = Vec::new();
    let mut nurbs = Vec::new();
    let mut materials = Vec::new();
    let mut textures = Vec::new();
    let mut videos = Vec::new();
    let mut models = Vec::new();
    let mut oo_connections = Vec::new();
    let mut op_connections = Vec::new();
    let mut inventory = UnloweredInventory::default();
    let mut scan_capped = false;

    // Track synthetic negative IDs for FBX v6 ASCII models that lack numeric IDs.
    let mut next_synthetic_id: i64 = -1000;
    let mut v6_name_to_id: BTreeMap<String, i64> = BTreeMap::new();

    if let Some(takes) = doc.nodes.iter().find(|n| n.name == "Takes") {
        if !takes.children.is_empty() {
            bump_inventory(
                &mut inventory.animation,
                takes.children.len(),
                &mut scan_capped,
            );
        }
    }

    if let Some(objects) = doc.nodes.iter().find(|n| n.name == "Objects") {
        for obj in &objects.children {
            match obj.name.as_str() {
                "Geometry" => {
                    let Some((fbx_id, name, subclass)) =
                        parse_object_header(obj, &mut next_synthetic_id)
                    else {
                        scan_capped = true;
                        continue;
                    };
                    let subclass_lower = subclass.to_ascii_lowercase();
                    if subclass_lower == "nurbscurve" {
                        if nurbs.len() >= MAX_SCENE_GEOMETRIES {
                            scan_capped = true;
                            continue;
                        }
                        if let Some(parsed) = nurbs::parse_nurbs_curve(obj, fbx_id, name) {
                            nurbs.push(parsed);
                        } else {
                            bump_inventory(&mut inventory.nurbs_subd, 1, &mut scan_capped);
                        }
                        continue;
                    }
                    if subclass_lower == "nurbssurface" {
                        if nurbs.len() >= MAX_SCENE_GEOMETRIES {
                            scan_capped = true;
                            continue;
                        }
                        if let Some(parsed) = nurbs::parse_nurbs_surface(obj, fbx_id, name) {
                            nurbs.push(parsed);
                        } else {
                            bump_inventory(&mut inventory.nurbs_subd, 1, &mut scan_capped);
                        }
                        continue;
                    }
                    if matches!(
                        subclass_lower.as_str(),
                        "nurbs" | "subdiv" | "patch" | "trimnurbssurface" | "boundary"
                    ) {
                        bump_inventory(&mut inventory.nurbs_subd, 1, &mut scan_capped);
                        continue;
                    }
                    if subclass_lower == "shape" {
                        bump_inventory(&mut inventory.deformer, 1, &mut scan_capped);
                        continue;
                    }
                    if geometries.len() >= MAX_SCENE_GEOMETRIES {
                        scan_capped = true;
                        continue;
                    }
                    if let Some(mesh) = extract_geometry_mesh(obj, fbx_id, name, losses) {
                        geometries.push(mesh);
                    }
                }
                "Model" => {
                    let Some((fbx_id, name, subclass)) =
                        parse_object_header(obj, &mut next_synthetic_id)
                    else {
                        scan_capped = true;
                        continue;
                    };
                    if let Some(raw_name) = obj
                        .properties
                        .get(1)
                        .and_then(FbxProperty::as_str)
                        .or_else(|| obj.properties.first().and_then(FbxProperty::as_str))
                    {
                        v6_name_to_id.insert(raw_name.to_owned(), fbx_id);
                    }
                    let subclass_lower = subclass.to_ascii_lowercase();
                    if matches!(subclass_lower.as_str(), "light" | "camera") {
                        bump_inventory(&mut inventory.light_camera, 1, &mut scan_capped);
                        continue;
                    }
                    if matches!(subclass_lower.as_str(), "limbnode" | "limb" | "skeleton") {
                        bump_inventory(&mut inventory.deformer, 1, &mut scan_capped);
                    }
                    if models.len() >= MAX_SCENE_MODELS {
                        scan_capped = true;
                        continue;
                    }

                    // Support inline v6 ASCII mesh geometry directly inside a Model node.
                    if obj.child("Vertices").is_some()
                        && obj.child("PolygonVertexIndex").is_some()
                        && geometries.len() < MAX_SCENE_GEOMETRIES
                    {
                        if let Some(next_id) = next_synthetic_id.checked_sub(1) {
                            let geom_id = next_synthetic_id;
                            next_synthetic_id = next_id;
                            if let Some(mesh) =
                                extract_geometry_mesh(obj, geom_id, name.clone(), losses)
                            {
                                geometries.push(mesh);
                                oo_connections.push((geom_id, fbx_id));
                            }
                        } else {
                            scan_capped = true;
                        }
                    }

                    let lcl_translation =
                        find_vec3_property(obj, "Lcl Translation").unwrap_or([0.0, 0.0, 0.0]);
                    let lcl_rotation =
                        find_vec3_property(obj, "Lcl Rotation").unwrap_or([0.0, 0.0, 0.0]);
                    let lcl_scaling =
                        find_vec3_property(obj, "Lcl Scaling").unwrap_or([1.0, 1.0, 1.0]);
                    let rotation_offset =
                        find_vec3_property(obj, "RotationOffset").unwrap_or([0.0, 0.0, 0.0]);
                    let rotation_pivot =
                        find_vec3_property(obj, "RotationPivot").unwrap_or([0.0, 0.0, 0.0]);
                    let pre_rotation = find_vec3_property(obj, "PreRotation");
                    let post_rotation = find_vec3_property(obj, "PostRotation");
                    let scaling_offset =
                        find_vec3_property(obj, "ScalingOffset").unwrap_or([0.0, 0.0, 0.0]);
                    let scaling_pivot =
                        find_vec3_property(obj, "ScalingPivot").unwrap_or([0.0, 0.0, 0.0]);
                    let geometric_translation =
                        find_vec3_property(obj, "GeometricTranslation").unwrap_or([0.0, 0.0, 0.0]);
                    let geometric_rotation =
                        find_vec3_property(obj, "GeometricRotation").unwrap_or([0.0, 0.0, 0.0]);
                    let geometric_scaling =
                        find_vec3_property(obj, "GeometricScaling").unwrap_or([1.0, 1.0, 1.0]);
                    let rotation_order = find_i32_property(obj, "RotationOrder").unwrap_or(0);
                    let visible = find_fbx_property(obj, "Visibility")
                        .and_then(|vals| vals.first())
                        .and_then(FbxProperty::as_bool)
                        .or_else(|| {
                            obj.child("Show")
                                .and_then(|n| n.properties.first())
                                .and_then(FbxProperty::as_bool)
                        });

                    models.push(FbxModelNode {
                        fbx_id,
                        name,
                        subclass,
                        lcl_translation,
                        lcl_rotation,
                        lcl_scaling,
                        rotation_offset,
                        rotation_pivot,
                        pre_rotation,
                        post_rotation,
                        scaling_offset,
                        scaling_pivot,
                        geometric_translation,
                        geometric_rotation,
                        geometric_scaling,
                        rotation_order,
                        visible,
                    });
                }
                "Material" => {
                    let Some((fbx_id, name, _subclass)) =
                        parse_object_header(obj, &mut next_synthetic_id)
                    else {
                        scan_capped = true;
                        continue;
                    };
                    if materials.len() >= MAX_FBX_MATERIALS {
                        scan_capped = true;
                        continue;
                    }
                    materials.push(materials::extract_material(
                        obj,
                        fbx_id,
                        name,
                        find_fbx_property,
                    ));
                }
                "Texture" => {
                    let Some((fbx_id, name, _subclass)) =
                        parse_object_header(obj, &mut next_synthetic_id)
                    else {
                        scan_capped = true;
                        continue;
                    };
                    if textures.len() >= MAX_FBX_TEXTURES {
                        scan_capped = true;
                        continue;
                    }
                    textures.push(materials::extract_texture(
                        obj,
                        fbx_id,
                        name,
                        find_fbx_property,
                    ));
                }
                "Video" => {
                    let Some((fbx_id, name, _subclass)) =
                        parse_object_header(obj, &mut next_synthetic_id)
                    else {
                        scan_capped = true;
                        continue;
                    };
                    if videos.len() >= MAX_FBX_VIDEOS {
                        scan_capped = true;
                        continue;
                    }
                    videos.push(materials::extract_video(obj, fbx_id, name));
                }
                "LayeredTexture" | "Implementation" | "BindingTable" => {
                    bump_inventory(
                        &mut inventory.unsupported_material_nodes,
                        1,
                        &mut scan_capped,
                    );
                }
                "Deformer" | "SubDeformer" | "Pose" => {
                    bump_inventory(&mut inventory.deformer, 1, &mut scan_capped);
                }
                "AnimationStack" | "AnimationLayer" | "AnimationCurveNode" | "AnimationCurve" => {
                    bump_inventory(&mut inventory.animation, 1, &mut scan_capped);
                }
                "NodeAttribute" => {
                    let subclass = obj
                        .properties
                        .get(2)
                        .and_then(FbxProperty::as_str)
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if matches!(subclass.as_str(), "light" | "camera") {
                        bump_inventory(&mut inventory.light_camera, 1, &mut scan_capped);
                    } else if matches!(subclass.as_str(), "limbnode" | "limb" | "skeleton") {
                        bump_inventory(&mut inventory.deformer, 1, &mut scan_capped);
                    } else if subclass.contains("nurbs") {
                        bump_inventory(&mut inventory.nurbs_subd, 1, &mut scan_capped);
                    }
                }
                _ => {}
            }
        }
    }

    if let Some(conns) = doc.nodes.iter().find(|n| n.name == "Connections") {
        for conn in &conns.children {
            if conn.name != "C" && conn.name != "Connect" {
                continue;
            }
            let conn_type = conn.properties.first().and_then(FbxProperty::as_str);
            let child_id = conn.properties.get(1).and_then(|prop| {
                prop.as_i64()
                    .or_else(|| prop.as_str().and_then(|s| v6_name_to_id.get(s).copied()))
            });
            let parent_id = conn.properties.get(2).and_then(|prop| {
                prop.as_i64().or_else(|| {
                    prop.as_str().and_then(|s| {
                        if s == "Model::Scene" || s == "Scene" {
                            Some(0)
                        } else {
                            v6_name_to_id.get(s).copied()
                        }
                    })
                })
            });
            let (Some(c), Some(p)) = (child_id, parent_id) else {
                continue;
            };
            match conn_type {
                Some("OO") => oo_connections.push((c, p)),
                Some("OP") => {
                    let prop_name = conn
                        .properties
                        .get(3)
                        .and_then(FbxProperty::as_str)
                        .unwrap_or("")
                        .to_owned();
                    op_connections.push((c, p, prop_name));
                }
                _ => {}
            }
        }
    }

    FbxScene {
        header,
        globals,
        geometries,
        nurbs,
        materials,
        textures,
        videos,
        models,
        oo_connections,
        op_connections,
        inventory,
        scan_capped,
    }
}

fn parse_object_header(
    node: &FbxNode,
    next_synthetic_id: &mut i64,
) -> Option<(i64, String, String)> {
    if let Some(id) = node.properties.first().and_then(FbxProperty::as_i64) {
        let name = node
            .properties
            .get(1)
            .and_then(FbxProperty::as_str)
            .map(clean_object_name)
            .unwrap_or_default();
        let subclass = node
            .properties
            .get(2)
            .and_then(FbxProperty::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        Some((id, name, subclass))
    } else {
        // FBX v6 ASCII style: `Model: "Model::Cube", "Mesh" { ... }`
        let id = *next_synthetic_id;
        *next_synthetic_id = next_synthetic_id.checked_sub(1)?;
        let name = node
            .properties
            .first()
            .and_then(FbxProperty::as_str)
            .map(clean_object_name)
            .unwrap_or_default();
        let subclass = node
            .properties
            .get(1)
            .and_then(FbxProperty::as_str)
            .unwrap_or("")
            .trim()
            .to_owned();
        Some((id, name, subclass))
    }
}

fn extract_geometry_mesh(
    node: &FbxNode,
    fbx_id: i64,
    name: String,
    losses: &mut Vec<LossNote>,
) -> Option<FbxGeometryMesh> {
    let verts_node = node.child("Vertices")?;
    let indices_node = node.child("PolygonVertexIndex")?;

    let raw_coords = verts_node.extract_f64_values()?;
    let raw_indices = indices_node.extract_i32_values()?;

    if raw_coords.len() < 9 || raw_indices.len() < 3 {
        losses.push(FbxLossCode::GeometryInvalid.note(format!(
            "FBX Geometry `{name}` (id {fbx_id}) has insufficient vertices or polygon indices"
        )));
        return None;
    }
    if !raw_coords.len().is_multiple_of(3) {
        losses.push(FbxLossCode::GeometryInvalid.note(format!(
            "FBX Geometry `{name}` (id {fbx_id}) Vertices array length {} is not divisible by 3",
            raw_coords.len()
        )));
    }

    let chunks = raw_coords.chunks_exact(3);
    let mut vertices = Vec::with_capacity(chunks.len());
    for chunk in chunks {
        vertices.push([chunk[0], chunk[1], chunk[2]]);
    }

    let layers = layers::extract_mesh_layers(node);

    Some(FbxGeometryMesh {
        fbx_id,
        name,
        vertices,
        polygon_vertex_indices: raw_indices,
        layers,
    })
}

fn emit_inventory_losses(inventory: &UnloweredInventory, losses: &mut Vec<LossNote>) {
    if inventory.nurbs_subd > 0 {
        losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
            "FBX scene contains {} NURBS/SubD/Patch geometry object(s) not lowered in L0",
            inventory.nurbs_subd
        )));
    }
    if inventory.deformer > 0 {
        losses.push(FbxLossCode::DeformerNotTransferred.note(format!(
            "FBX scene contains {} skinning/deformer/blendshape/skeleton object(s) not lowered",
            inventory.deformer
        )));
    }
    if inventory.animation > 0 {
        losses.push(FbxLossCode::AnimationNotTransferred.note(format!(
            "FBX scene contains {} animation curve/layer/take object(s) not lowered",
            inventory.animation
        )));
    }
    if inventory.light_camera > 0 {
        losses.push(FbxLossCode::LightCameraNotTransferred.note(format!(
            "FBX scene contains {} light/camera scene object(s) not lowered",
            inventory.light_camera
        )));
    }
}

fn lower_scene(
    ctx: &DecodeContext<'_>,
    scene: &FbxScene,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if scene.models.is_empty()
        && scene.geometries.is_empty()
        && scene.nurbs.is_empty()
        && scene.materials.is_empty()
        && scene.textures.is_empty()
        && scene.videos.is_empty()
        && scene.inventory.unsupported_material_nodes == 0
    {
        return Ok(());
    }

    let scale_to_mm = scene.globals.unit_scale_cm * CM_TO_MM;

    // Lower materials, textures, and embedded videos first so bindings can reference them.
    let mat_ids: BTreeSet<i64> = scene.materials.iter().map(|m| m.fbx_id).collect();
    let tex_ids: BTreeSet<i64> = scene.textures.iter().map(|t| t.fbx_id).collect();
    let vid_ids: BTreeSet<i64> = scene.videos.iter().map(|v| v.fbx_id).collect();

    let mut model_materials: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut tex_to_material: Vec<MaterialTextureLink> = Vec::new();
    let mut video_to_texture: Vec<(i64, i64)> = Vec::new();

    for &(child_id, parent_id) in &scene.oo_connections {
        if mat_ids.contains(&child_id) {
            let list = model_materials.entry(parent_id).or_default();
            if !list.contains(&child_id) {
                list.push(child_id);
            }
        } else if tex_ids.contains(&child_id) && mat_ids.contains(&parent_id) {
            tex_to_material.push(MaterialTextureLink {
                texture_id: child_id,
                material_id: parent_id,
                slot: "DiffuseColor".to_owned(),
            });
        } else if vid_ids.contains(&child_id) && tex_ids.contains(&parent_id) {
            video_to_texture.push((child_id, parent_id));
        }
    }
    for (child_id, parent_id, prop_name) in &scene.op_connections {
        if tex_ids.contains(child_id) && mat_ids.contains(parent_id) {
            tex_to_material.push(MaterialTextureLink {
                texture_id: *child_id,
                material_id: *parent_id,
                slot: prop_name.clone(),
            });
        }
    }

    let mat_scene = MaterialScene {
        materials: &scene.materials,
        textures: &scene.textures,
        videos: &scene.videos,
        tex_to_material: &tex_to_material,
        video_to_texture: &video_to_texture,
        unsupported_material_nodes: scene.inventory.unsupported_material_nodes,
    };
    let mat_to_appearance = materials::lower_materials_and_assets(ctx, &mat_scene, ir, losses)?;

    if scene.models.is_empty()
        && scene.geometries.is_empty()
        && scene.nurbs.is_empty()
        && ir.model.appearances.is_empty()
        && ir.model.assets.is_empty()
    {
        return Ok(());
    }

    let root_id = ProductDefinitionId::mint("fbx:model:product#root")
        .map_err(|error| CodecError::malformed(format_args!("fbx root product id: {error}")))?;
    let mut root_def = ProductDefinition::root(root_id.clone(), ExternalDocument::default());
    root_def.kind = Some(ProductDefinitionKind::Assembly);

    // Map FBX IDs to indices / relationships.
    let mut model_by_id: BTreeMap<i64, usize> = BTreeMap::new();
    for (idx, model) in scene.models.iter().enumerate() {
        model_by_id.entry(model.fbx_id).or_insert(idx);
    }
    let mut geom_by_id: BTreeMap<i64, usize> = BTreeMap::new();
    for (idx, geom) in scene.geometries.iter().enumerate() {
        geom_by_id.entry(geom.fbx_id).or_insert(idx);
    }
    let mut nurbs_by_id: BTreeMap<i64, usize> = BTreeMap::new();
    for (idx, item) in scene.nurbs.iter().enumerate() {
        nurbs_by_id.entry(item.fbx_id()).or_insert(idx);
    }

    // Resolve OO connections:
    // - Geometry / NURBS -> Model(s)
    // - Model -> Parent Model(s) (or Root = 0)
    let mut geom_to_models: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut nurbs_to_models: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut model_parents: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut model_has_children: BTreeSet<i64> = BTreeSet::new();
    let mut model_has_geom: BTreeSet<i64> = BTreeSet::new();

    for &(child_id, parent_id) in &scene.oo_connections {
        if geom_by_id.contains_key(&child_id) && model_by_id.contains_key(&parent_id) {
            let owners = geom_to_models.entry(child_id).or_default();
            if !owners.contains(&parent_id) {
                owners.push(parent_id);
            }
            model_has_geom.insert(parent_id);
        } else if nurbs_by_id.contains_key(&child_id) && model_by_id.contains_key(&parent_id) {
            let owners = nurbs_to_models.entry(child_id).or_default();
            if !owners.contains(&parent_id) {
                owners.push(parent_id);
            }
            model_has_geom.insert(parent_id);
        } else if model_by_id.contains_key(&child_id)
            && (parent_id == 0 || model_by_id.contains_key(&parent_id))
        {
            let parents = model_parents.entry(child_id).or_default();
            if !parents.contains(&parent_id) {
                parents.push(parent_id);
            }
            if parent_id != 0 {
                model_has_children.insert(parent_id);
            }
        }
    }

    // Create ProductDefinitions for each Model node.
    let mut model_def_ids: BTreeMap<i64, ProductDefinitionId> = BTreeMap::new();
    let mut child_defs: BTreeMap<ProductDefinitionId, ProductDefinition> = BTreeMap::new();

    for (idx, model) in scene.models.iter().enumerate() {
        if model_def_ids.contains_key(&model.fbx_id) {
            continue;
        }
        let def_id = ProductDefinitionId::mint(format!("fbx:model:product#model-{idx}"))
            .map_err(|error| CodecError::malformed(format_args!("fbx model def id: {error}")))?;
        let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
        def.kind = Some(if model_has_children.contains(&model.fbx_id) {
            ProductDefinitionKind::Assembly
        } else if model_has_geom.contains(&model.fbx_id)
            || model.subclass.eq_ignore_ascii_case("mesh")
        {
            ProductDefinitionKind::Part
        } else {
            ProductDefinitionKind::Group
        });
        if !model.name.is_empty() {
            def.source_name = Some(model.name.clone());
        }
        model_def_ids.insert(model.fbx_id, def_id.clone());
        child_defs.insert(def_id, def);
    }

    // Create Occurrences for Model -> Parent links with cycle protection.
    let mut parent_edges: BTreeSet<(i64, i64)> = BTreeSet::new();
    let mut occ_counter: usize = 0;

    for model in &scene.models {
        let Some(child_def_id) = model_def_ids.get(&model.fbx_id).cloned() else {
            continue;
        };
        let transform = build_model_transform(model, scale_to_mm, losses);
        let parents = model_parents
            .get(&model.fbx_id)
            .filter(|list| !list.is_empty())
            .map_or_else(|| vec![0_i64], Clone::clone);

        for parent_fbx_id in parents {
            let parent_def_id = if parent_fbx_id == 0 {
                root_id.clone()
            } else if let Some(pid) = model_def_ids.get(&parent_fbx_id) {
                if would_create_cycle(parent_fbx_id, model.fbx_id, &parent_edges) {
                    continue;
                }
                parent_edges.insert((parent_fbx_id, model.fbx_id));
                pid.clone()
            } else {
                root_id.clone()
            };

            let occ_id = OccurrenceId::mint(format!("fbx:model:occurrence#occ-{occ_counter}"))
                .map_err(|error| CodecError::malformed(format_args!("fbx occ id: {error}")))?;
            occ_counter = occ_counter
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("FBX occurrence counter overflowed"))?;

            let mut occ = Occurrence::new(occ_id.clone(), child_def_id.clone(), transform);
            if !model.name.is_empty() {
                occ.name = Some(model.name.clone());
            }
            if let Some(vis) = model.visible {
                occ.visible = Some(vis);
            }

            ctx.charge_entities(1, "FBX occurrence")?;
            ir.model.occurrences.push(occ);
            if parent_def_id == root_id {
                root_def.occurrences.push(occ_id);
            } else if let Some(pdef) = child_defs.get_mut(&parent_def_id) {
                pdef.occurrences.push(occ_id);
            }
        }
    }

    // Lower each Geometry mesh into a validated CADIR Tessellation.
    for (geom_idx, geom) in scene.geometries.iter().enumerate() {
        let owners = geom_to_models
            .get(&geom.fbx_id)
            .map_or([].as_slice(), Vec::as_slice);

        let (owner_def_id, baked_geom_offset, bound_materials) = match owners {
            [] => (root_id.clone(), None, [].as_slice()),
            [single_model_id] => {
                let owner_def_id = model_def_ids
                    .get(single_model_id)
                    .cloned()
                    .unwrap_or_else(|| root_id.clone());
                let baked = model_by_id
                    .get(single_model_id)
                    .and_then(|&idx| scene.models.get(idx))
                    .and_then(|m| build_geometric_offset_rows(m, scale_to_mm));
                let mats = model_materials
                    .get(single_model_id)
                    .map_or([].as_slice(), Vec::as_slice);
                (owner_def_id, baked, mats)
            }
            multiple => {
                // Instanced geometry: mint a shared Part ProductDefinition for the
                // geometry and place an Occurrence carrying each model's own geometric
                // offset (so child Model nodes do NOT inherit it).
                let shared_def_id =
                    ProductDefinitionId::mint(format!("fbx:model:product#geom-{geom_idx}"))
                        .map_err(|error| {
                            CodecError::malformed(format_args!("fbx shared geom def id: {error}"))
                        })?;
                let mut shared_def =
                    ProductDefinition::new(shared_def_id.clone(), Storage::Embedded);
                shared_def.kind = Some(ProductDefinitionKind::Part);
                if !geom.name.is_empty() {
                    shared_def.source_name = Some(geom.name.clone());
                }
                child_defs.insert(shared_def_id.clone(), shared_def);

                for model_id in multiple {
                    if let Some(parent_def_id) = model_def_ids.get(model_id).cloned() {
                        let occ_id =
                            OccurrenceId::mint(format!("fbx:model:occurrence#occ-{occ_counter}"))
                                .map_err(|error| {
                                CodecError::malformed(format_args!("fbx geom occ id: {error}"))
                            })?;
                        occ_counter = occ_counter.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("FBX occurrence counter overflowed")
                        })?;
                        let geom_xform = model_by_id
                            .get(model_id)
                            .and_then(|&idx| scene.models.get(idx))
                            .and_then(|m| build_geometric_offset_rows(m, scale_to_mm))
                            .and_then(Transform::affine);
                        let mut occ =
                            Occurrence::new(occ_id.clone(), shared_def_id.clone(), geom_xform);
                        if !geom.name.is_empty() {
                            occ.name = Some(geom.name.clone());
                        }
                        ctx.charge_entities(1, "FBX instanced geometry occurrence")?;
                        ir.model.occurrences.push(occ);
                        if let Some(pdef) = child_defs.get_mut(&parent_def_id) {
                            pdef.occurrences.push(occ_id);
                        }
                    }
                }
                let mats = multiple
                    .first()
                    .and_then(|id| model_materials.get(id))
                    .map_or([].as_slice(), Vec::as_slice);
                (shared_def_id, None, mats)
            }
        };

        let emit_env = MeshEmitEnv {
            geom_idx,
            scale_to_mm,
            geom_offset_rows: baked_geom_offset.as_ref(),
            owner_def_id: &owner_def_id,
        };
        let slot_groups = emit_geometry_tessellation(ctx, geom, &emit_env, ir, losses)?;
        if let Some(tess_id) = slot_groups.0 {
            let binding = TessMaterialBinding {
                tess_id: &tess_id,
                geom_idx,
                model_material_ids: bound_materials,
                mat_to_appearance: &mat_to_appearance,
                slot_to_group_name: slot_groups.1.as_ref(),
            };
            materials::bind_materials_to_tessellation(ctx, &binding, ir)?;
        }
    }

    // Lower each exact NurbsCurve / NurbsSurface into a validated CADIR Body.
    for (nurbs_idx, item) in scene.nurbs.iter().enumerate() {
        let owners = nurbs_to_models
            .get(&item.fbx_id())
            .map_or([].as_slice(), Vec::as_slice);

        let (owner_def_id, baked_geom_offset) = match owners {
            [] => (root_id.clone(), None),
            [single_model_id] => {
                let owner_def_id = model_def_ids
                    .get(single_model_id)
                    .cloned()
                    .unwrap_or_else(|| root_id.clone());
                let baked = model_by_id
                    .get(single_model_id)
                    .and_then(|&idx| scene.models.get(idx))
                    .and_then(|m| build_geometric_offset_rows(m, scale_to_mm));
                (owner_def_id, baked)
            }
            multiple => {
                let shared_def_id =
                    ProductDefinitionId::mint(format!("fbx:model:product#nurbs-{nurbs_idx}"))
                        .map_err(|error| {
                            CodecError::malformed(format_args!("fbx shared nurbs def id: {error}"))
                        })?;
                let mut shared_def =
                    ProductDefinition::new(shared_def_id.clone(), Storage::Embedded);
                shared_def.kind = Some(ProductDefinitionKind::Part);
                if !item.name().is_empty() {
                    shared_def.source_name = Some(item.name().to_owned());
                }
                child_defs.insert(shared_def_id.clone(), shared_def);

                for model_id in multiple {
                    if let Some(parent_def_id) = model_def_ids.get(model_id).cloned() {
                        let occ_id =
                            OccurrenceId::mint(format!("fbx:model:occurrence#occ-{occ_counter}"))
                                .map_err(|error| {
                                CodecError::malformed(format_args!("fbx nurbs occ id: {error}"))
                            })?;
                        occ_counter = occ_counter.checked_add(1).ok_or_else(|| {
                            CodecError::malformed("FBX occurrence counter overflowed")
                        })?;
                        let geom_xform = model_by_id
                            .get(model_id)
                            .and_then(|&idx| scene.models.get(idx))
                            .and_then(|m| build_geometric_offset_rows(m, scale_to_mm))
                            .and_then(Transform::affine);
                        let mut occ =
                            Occurrence::new(occ_id.clone(), shared_def_id.clone(), geom_xform);
                        if !item.name().is_empty() {
                            occ.name = Some(item.name().to_owned());
                        }
                        ctx.charge_entities(1, "FBX instanced NURBS occurrence")?;
                        ir.model.occurrences.push(occ);
                        if let Some(pdef) = child_defs.get_mut(&parent_def_id) {
                            pdef.occurrences.push(occ_id);
                        }
                    }
                }
                (shared_def_id, None)
            }
        };

        let owner_def = if owner_def_id == root_id {
            &mut root_def
        } else if let Some(def) = child_defs.get_mut(&owner_def_id) {
            def
        } else {
            &mut root_def
        };
        let nurbs_env = NurbsEmitEnv {
            nurbs_idx,
            scale_to_mm,
            geom_offset_rows: baked_geom_offset.as_ref(),
        };
        nurbs::emit_nurbs_body(ctx, item, &nurbs_env, owner_def, ir, losses)?;
    }

    ctx.charge_entities(1, "FBX root product definition")?;
    ir.model.product_definitions.push(root_def);
    for (_, def) in child_defs {
        ctx.charge_entities(1, "FBX product definition")?;
        ir.model.product_definitions.push(def);
    }

    Ok(())
}

type TessellationEmitResult = (Option<TessellationId>, Option<BTreeMap<usize, String>>);

struct MeshEmitEnv<'a> {
    geom_idx: usize,
    scale_to_mm: f64,
    geom_offset_rows: Option<&'a [[f64; 4]; 3]>,
    owner_def_id: &'a ProductDefinitionId,
}

fn emit_geometry_tessellation(
    ctx: &DecodeContext<'_>,
    geom: &FbxGeometryMesh,
    env: &MeshEmitEnv<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<TessellationEmitResult, CodecError> {
    let geom_idx = env.geom_idx;
    let scale_to_mm = env.scale_to_mm;
    let geom_offset_rows = env.geom_offset_rows;
    let owner_def_id = env.owner_def_id;
    let mut vertices = Vec::with_capacity(geom.vertices.len());
    for &[x, y, z] in &geom.vertices {
        let sx = x * scale_to_mm;
        let sy = y * scale_to_mm;
        let sz = z * scale_to_mm;
        let (px, py, pz) = match geom_offset_rows {
            Some(m) => (
                m[0][0] * sx + m[0][1] * sy + m[0][2] * sz + m[0][3],
                m[1][0] * sx + m[1][1] * sy + m[1][2] * sz + m[1][3],
                m[2][0] * sx + m[2][1] * sy + m[2][2] * sz + m[2][3],
            ),
            None => (sx, sy, sz),
        };
        let pt = Point3::new(px, py, pz);
        let Some(finite) = FinitePoint3::new(pt) else {
            losses.push(FbxLossCode::GeometryInvalid.note(format!(
                "FBX Geometry `{}` (id {}) contains non-finite vertex coordinate",
                geom.name, geom.fbx_id
            )));
            return Ok((None, None));
        };
        vertices.push(finite);
    }

    let (faces, invalid_polys, approximated_polys, tri_capped) =
        triangulate_polygon_vertex_indices(&geom.polygon_vertex_indices, &vertices);

    if invalid_polys > 0 {
        losses.push(FbxLossCode::GeometryInvalid.note(format!(
            "FBX Geometry `{}` (id {}) skipped {invalid_polys} polygon(s) with out-of-range or degenerate indices",
            geom.name, geom.fbx_id
        )));
    }
    if approximated_polys > 0 {
        losses.push(FbxLossCode::GeometryInvalid.note(format!(
            "FBX Geometry `{}` (id {}) approximated {approximated_polys} polygon(s) whose triangulation fell back to a fan",
            geom.name, geom.fbx_id
        )));
    }
    if tri_capped {
        losses.push(FbxLossCode::ScanCapped.note(format!(
            "FBX Geometry `{}` (id {}) exceeded per-mesh triangle cap",
            geom.name, geom.fbx_id
        )));
    }
    if faces.is_empty() {
        losses.push(FbxLossCode::GeometryInvalid.note(format!(
            "FBX Geometry `{}` (id {}) produced zero valid triangles",
            geom.name, geom.fbx_id
        )));
        return Ok((None, None));
    }

    let Some(lane_bytes) = tessellation_lane_bytes(vertices.len(), faces.len()) else {
        losses.push(FbxLossCode::GeometryInvalid.note(format!(
            "FBX Geometry `{}` (id {}) tessellation byte size overflowed",
            geom.name, geom.fbx_id
        )));
        return Ok((None, None));
    };
    ctx.retain_bytes(lane_bytes, "retain FBX mesh tessellation")?;

    let tess_id = TessellationId::mint(format!("fbx:model:tessellation#mesh-{geom_idx}"))
        .map_err(|error| CodecError::malformed(format_args!("fbx tessellation id: {error}")))?;

    let normal_inv_t = geom_offset_rows.and_then(|m| {
        let lin = [
            [m[0][0], m[0][1], m[0][2]],
            [m[1][0], m[1][1], m[1][2]],
            [m[2][0], m[2][1], m[2][2]],
        ];
        inverse3(&lin).map(|inv| transpose3(&inv))
    });

    let mesh = layers::build_tessellation_mesh(
        vertices,
        &faces,
        geom.layers.normal.as_ref(),
        normal_inv_t.as_ref(),
    );
    let vertex_count = mesh.vertex_count();

    let mut tessellation = match Tessellation::from_parts(tess_id.clone(), mesh, Vec::new()) {
        Ok(tess) => {
            let name = if geom.name.trim().is_empty() {
                None
            } else {
                NonBlankString::new(geom.name.clone())
            };
            tess.with_of(Meshed::Definition {
                definition: owner_def_id.clone(),
                name,
                color: None,
                visible: None,
            })
        }
        Err(error) => {
            losses.push(FbxLossCode::GeometryInvalid.note(format!(
                "FBX Geometry `{}` (id {}) failed tessellation admission: {error}",
                geom.name, geom.fbx_id
            )));
            return Ok((None, None));
        }
    };

    if let Some(layer_uv) = geom.layers.uv0.as_ref() {
        if let Some(uv0) = layers::build_uv0_coordinates(layer_uv, vertex_count, &faces) {
            if let Ok(updated) = tessellation.clone().with_texture_coordinates(vec![uv0]) {
                tessellation = updated;
            }
        }
    }

    if let Some(layer_color) = geom.layers.color.as_ref() {
        if let Some(colors) = layers::build_mesh_colors(layer_color, vertex_count, &faces) {
            if let Ok(updated) = tessellation.clone().with_colors(Some(colors)) {
                tessellation = updated;
            }
        }
    }

    let mut slot_names: Option<BTreeMap<usize, String>> = None;
    if let Some(layer_mat) = geom.layers.material.as_ref() {
        if let Some((groups, names)) = layers::build_material_groups(layer_mat, &faces) {
            if let Ok(updated) = tessellation.clone().with_triangle_groups(groups) {
                tessellation = updated;
                slot_names = Some(names);
            }
        }
    }

    ctx.charge_entities(1, "FBX tessellation")?;
    ir.model.tessellations.push(tessellation);
    Ok((Some(tess_id), slot_names))
}

fn tessellation_lane_bytes(vertex_count: usize, triangle_count: usize) -> Option<u64> {
    let vertex_bytes = u64_from_index(vertex_count)
        .checked_mul(u64_from_index(std::mem::size_of::<FinitePoint3>()))?;
    let triangle_bytes = u64_from_index(triangle_count)
        .checked_mul(u64_from_index(std::mem::size_of::<[u32; 3]>()))?;
    vertex_bytes.checked_add(triangle_bytes)
}

/// Decodes FBX `PolygonVertexIndex` (where negative entries are bitwise-NOT
/// end-of-polygon markers: `!raw` = `-(raw + 1)`) and triangulates each
/// valid polygon with `cadmpeg_tessellate::polygon` while preserving exact
/// source corner (`pv_idx`) and polygon (`poly_idx`) indices for layer element
/// alignment.
fn triangulate_polygon_vertex_indices(
    raw_indices: &[i32],
    vertices: &[FinitePoint3],
) -> (Vec<TriangulatedFace>, usize, usize, bool) {
    let Ok(vertex_count) = u32::try_from(vertices.len()) else {
        return (Vec::new(), 1, 0, false);
    };
    let mut faces: Vec<TriangulatedFace> = Vec::new();
    let mut ring: Vec<(u32, usize)> = Vec::new();
    let mut pts: Vec<Point3> = Vec::new();
    let mut local: Vec<[usize; 3]> = Vec::new();
    let mut ring_invalid = false;
    let mut invalid_polys = 0_usize;
    let mut approximated_polys = 0_usize;
    let mut capped = false;
    let mut poly_idx = 0_usize;

    for (pv_idx, &raw) in raw_indices.iter().enumerate() {
        let is_end = raw < 0;
        let decoded = if is_end { !raw } else { raw };
        match u32::try_from(decoded) {
            Ok(idx) if idx < vertex_count => ring.push((idx, pv_idx)),
            _ => {
                ring_invalid = true;
            }
        }
        if is_end {
            if ring_invalid || ring.len() < 3 {
                bump_inventory(&mut invalid_polys, 1, &mut capped);
            } else {
                pts.clear();
                pts.extend(ring.iter().filter_map(|&(idx, _)| {
                    vertices.get(usize::try_from(idx).ok()?).map(|p| p.get())
                }));
                local.clear();
                if pts.len() != ring.len() {
                    bump_inventory(&mut invalid_polys, 1, &mut capped);
                } else {
                    if !cadmpeg_tessellate::polygon(
                        &pts,
                        cadmpeg_tessellate::POLYGON_EAR_LIMIT,
                        &mut local,
                    ) {
                        bump_inventory(&mut approximated_polys, 1, &mut capped);
                    }
                    for [a, b, c] in local.iter().copied() {
                        if faces.len() >= MAX_TRIANGLES_PER_MESH {
                            capped = true;
                            break;
                        }
                        faces.push(TriangulatedFace {
                            vertices: [ring[a].0, ring[b].0, ring[c].0],
                            corners: [ring[a].1, ring[b].1, ring[c].1],
                            polygon: poly_idx,
                        });
                    }
                }
            }
            ring.clear();
            ring_invalid = false;
            bump_inventory(&mut poly_idx, 1, &mut capped);
            if capped {
                break;
            }
        }
    }

    if !ring.is_empty() {
        // Unterminated trailing polygon without negative end marker.
        bump_inventory(&mut invalid_polys, 1, &mut capped);
    }

    (faces, invalid_polys, approximated_polys, capped)
}

fn would_create_cycle(
    proposed_parent: i64,
    proposed_child: i64,
    edges: &BTreeSet<(i64, i64)>,
) -> bool {
    if proposed_parent == proposed_child {
        return true;
    }
    let mut stack = vec![proposed_child];
    let mut visited = BTreeSet::new();
    while let Some(curr) = stack.pop() {
        if !visited.insert(curr) {
            continue;
        }
        for &(p, c) in edges {
            if p == curr {
                if c == proposed_parent {
                    return true;
                }
                stack.push(c);
            }
        }
    }
    false
}

/// Builds a CADIR affine [`Transform`] implementing the full Autodesk FBX local
/// pivot chain:
/// `M_local = T * Roff * Rp * Rpre * R * Rpost^-1 * Rp^-1 * Soff * Sp * S * Sp^-1`
/// scaling translations from FBX units (cm) to millimeters.
fn build_model_transform(
    model: &FbxModelNode,
    scale_to_mm: f64,
    losses: &mut Vec<LossNote>,
) -> Option<Transform> {
    let t = model.lcl_translation;
    let r = model.lcl_rotation;
    let s = model.lcl_scaling;
    let roff = model.rotation_offset;
    let rp = model.rotation_pivot;
    let soff = model.scaling_offset;
    let sp = model.scaling_pivot;
    let has_pre = model.pre_rotation.is_some_and(|v| v != [0.0, 0.0, 0.0]);
    let has_post = model.post_rotation.is_some_and(|v| v != [0.0, 0.0, 0.0]);

    if t == [0.0, 0.0, 0.0]
        && r == [0.0, 0.0, 0.0]
        && s == [1.0, 1.0, 1.0]
        && roff == [0.0, 0.0, 0.0]
        && rp == [0.0, 0.0, 0.0]
        && soff == [0.0, 0.0, 0.0]
        && sp == [0.0, 0.0, 0.0]
        && !has_pre
        && !has_post
    {
        return None;
    }

    let t_mat = trans4([t[0] * scale_to_mm, t[1] * scale_to_mm, t[2] * scale_to_mm]);
    let roff_mat = trans4([
        roff[0] * scale_to_mm,
        roff[1] * scale_to_mm,
        roff[2] * scale_to_mm,
    ]);
    let rp_mat = trans4([
        rp[0] * scale_to_mm,
        rp[1] * scale_to_mm,
        rp[2] * scale_to_mm,
    ]);
    let rp_inv = trans4([
        -rp[0] * scale_to_mm,
        -rp[1] * scale_to_mm,
        -rp[2] * scale_to_mm,
    ]);
    let soff_mat = trans4([
        soff[0] * scale_to_mm,
        soff[1] * scale_to_mm,
        soff[2] * scale_to_mm,
    ]);
    let sp_mat = trans4([
        sp[0] * scale_to_mm,
        sp[1] * scale_to_mm,
        sp[2] * scale_to_mm,
    ]);
    let sp_inv = trans4([
        -sp[0] * scale_to_mm,
        -sp[1] * scale_to_mm,
        -sp[2] * scale_to_mm,
    ]);

    let mut rot = euler_matrix_deg(r, model.rotation_order, model, losses);
    if let Some(pre) = model.pre_rotation {
        if pre != [0.0, 0.0, 0.0] {
            let r_pre = euler_matrix_xyz_deg(pre);
            rot = mul3(&r_pre, &rot);
        }
    }
    if let Some(post) = model.post_rotation {
        if post != [0.0, 0.0, 0.0] {
            let r_post_inv = transpose3(&euler_matrix_xyz_deg(post));
            rot = mul3(&rot, &r_post_inv);
        }
    }
    let r_mat = rot4(&rot);
    let s_mat = scale4(s);

    // M = T * Roff * Rp * (Rpre * R * Rpost^-1) * Rp^-1 * Soff * Sp * S * Sp^-1
    let m = mul4(
        &t_mat,
        &mul4(
            &roff_mat,
            &mul4(
                &rp_mat,
                &mul4(
                    &r_mat,
                    &mul4(
                        &rp_inv,
                        &mul4(&soff_mat, &mul4(&sp_mat, &mul4(&s_mat, &sp_inv))),
                    ),
                ),
            ),
        ),
    );

    match Transform::affine(m) {
        Some(transform) => Some(transform),
        None => {
            losses.push(FbxLossCode::TransformInvalid.note(format!(
                "FBX Model `{}` (id {}) produced a non-finite local transform",
                model.name, model.fbx_id
            )));
            None
        }
    }
}

/// Builds the FBX geometric offset affine matrix `M_geom = T_geom * R_geom * S_geom`,
/// returning `None` when identity. Applied strictly to the model's own geometry
/// (never inherited by child `Model` nodes).
fn build_geometric_offset_rows(model: &FbxModelNode, scale_to_mm: f64) -> Option<[[f64; 4]; 3]> {
    let gt = model.geometric_translation;
    let gr = model.geometric_rotation;
    let gs = model.geometric_scaling;
    if gt == [0.0, 0.0, 0.0] && gr == [0.0, 0.0, 0.0] && gs == [1.0, 1.0, 1.0] {
        return None;
    }
    let r = euler_matrix_xyz_deg(gr);
    let rows = mul4(
        &trans4([
            gt[0] * scale_to_mm,
            gt[1] * scale_to_mm,
            gt[2] * scale_to_mm,
        ]),
        &mul4(&rot4(&r), &scale4(gs)),
    );
    let all_finite = rows.iter().flatten().all(|v| v.is_finite());
    all_finite.then_some(rows)
}

fn trans4(t: [f64; 3]) -> [[f64; 4]; 3] {
    [
        [1.0, 0.0, 0.0, t[0]],
        [0.0, 1.0, 0.0, t[1]],
        [0.0, 0.0, 1.0, t[2]],
    ]
}

fn rot4(r: &[[f64; 3]; 3]) -> [[f64; 4]; 3] {
    [
        [r[0][0], r[0][1], r[0][2], 0.0],
        [r[1][0], r[1][1], r[1][2], 0.0],
        [r[2][0], r[2][1], r[2][2], 0.0],
    ]
}

fn scale4(s: [f64; 3]) -> [[f64; 4]; 3] {
    [
        [s[0], 0.0, 0.0, 0.0],
        [0.0, s[1], 0.0, 0.0],
        [0.0, 0.0, s[2], 0.0],
    ]
}

fn mul4(a: &[[f64; 4]; 3], b: &[[f64; 4]; 3]) -> [[f64; 4]; 3] {
    let mut out = [[0.0_f64; 4]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
        out[r][3] = a[r][0] * b[0][3] + a[r][1] * b[1][3] + a[r][2] * b[2][3] + a[r][3];
    }
    out
}

fn inverse3(m: &[[f64; 3]; 3]) -> Option<[[f64; 3]; 3]> {
    let c00 = m[1][1] * m[2][2] - m[1][2] * m[2][1];
    let c01 = m[1][2] * m[2][0] - m[1][0] * m[2][2];
    let c02 = m[1][0] * m[2][1] - m[1][1] * m[2][0];
    let det = m[0][0] * c00 + m[0][1] * c01 + m[0][2] * c02;
    if !det.is_finite() || det.abs() <= 1e-24 {
        return None;
    }
    let inv_det = 1.0 / det;
    Some([
        [
            c00 * inv_det,
            (m[0][2] * m[2][1] - m[0][1] * m[2][2]) * inv_det,
            (m[0][1] * m[1][2] - m[0][2] * m[1][1]) * inv_det,
        ],
        [
            c01 * inv_det,
            (m[0][0] * m[2][2] - m[0][2] * m[2][0]) * inv_det,
            (m[0][2] * m[1][0] - m[0][0] * m[1][2]) * inv_det,
        ],
        [
            c02 * inv_det,
            (m[0][1] * m[2][0] - m[0][0] * m[2][1]) * inv_det,
            (m[0][0] * m[1][1] - m[0][1] * m[1][0]) * inv_det,
        ],
    ])
}

fn rot_x(deg: f64) -> [[f64; 3]; 3] {
    let (s, c) = deg.to_radians().sin_cos();
    [[1.0, 0.0, 0.0], [0.0, c, -s], [0.0, s, c]]
}

fn rot_y(deg: f64) -> [[f64; 3]; 3] {
    let (s, c) = deg.to_radians().sin_cos();
    [[c, 0.0, s], [0.0, 1.0, 0.0], [-s, 0.0, c]]
}

fn rot_z(deg: f64) -> [[f64; 3]; 3] {
    let (s, c) = deg.to_radians().sin_cos();
    [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]]
}

fn mul3(a: &[[f64; 3]; 3], b: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    let mut out = [[0.0_f64; 3]; 3];
    for r in 0..3 {
        for c in 0..3 {
            out[r][c] = a[r][0] * b[0][c] + a[r][1] * b[1][c] + a[r][2] * b[2][c];
        }
    }
    out
}

fn transpose3(m: &[[f64; 3]; 3]) -> [[f64; 3]; 3] {
    [
        [m[0][0], m[1][0], m[2][0]],
        [m[0][1], m[1][1], m[2][1]],
        [m[0][2], m[1][2], m[2][2]],
    ]
}

fn euler_matrix_xyz_deg(deg: [f64; 3]) -> [[f64; 3]; 3] {
    let rx = rot_x(deg[0]);
    let ry = rot_y(deg[1]);
    let rz = rot_z(deg[2]);
    mul3(&rz, &mul3(&ry, &rx))
}

/// Evaluates FBX Euler rotation order `0..=5` (`XYZ`, `XZY`, `YZX`, `YXZ`, `ZXY`, `ZYX`).
fn euler_matrix_deg(
    deg: [f64; 3],
    order: i32,
    model: &FbxModelNode,
    losses: &mut Vec<LossNote>,
) -> [[f64; 3]; 3] {
    let rx = rot_x(deg[0]);
    let ry = rot_y(deg[1]);
    let rz = rot_z(deg[2]);
    match order {
        0 => mul3(&rz, &mul3(&ry, &rx)), // EulerXYZ
        1 => mul3(&ry, &mul3(&rz, &rx)), // EulerXZY
        2 => mul3(&rx, &mul3(&rz, &ry)), // EulerYZX
        3 => mul3(&rz, &mul3(&rx, &ry)), // EulerYXZ
        4 => mul3(&ry, &mul3(&rx, &rz)), // EulerZXY
        5 => mul3(&rx, &mul3(&ry, &rz)), // EulerZYX
        other => {
            losses.push(FbxLossCode::RotationOrderUnsupported.note(format!(
                "FBX Model `{}` (id {}) uses unsupported RotationOrder {other}; falling back to EulerXYZ",
                model.name, model.fbx_id
            )));
            mul3(&rz, &mul3(&ry, &rx))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{parse_object_header, tessellation_lane_bytes, FbxNode};

    #[test]
    fn tessellation_lane_bytes_checks_overflow_in_u64() {
        use cadmpeg_core::decode::u64_from_index;

        let bytes = tessellation_lane_bytes(4, 2).expect("small mesh");
        assert_eq!(
            bytes,
            4 * u64_from_index(std::mem::size_of::<cadmpeg_ir::scalar::FinitePoint3>())
                + 2 * u64_from_index(std::mem::size_of::<[u32; 3]>())
        );
        assert_eq!(tessellation_lane_bytes(usize::MAX, 1), None);
        assert_eq!(tessellation_lane_bytes(1, usize::MAX), None);
    }

    #[test]
    fn parse_object_header_handles_synthetic_id_min() {
        let node = FbxNode {
            name: "Model".to_owned(),
            properties: Vec::new(),
            children: Vec::new(),
        };
        let mut next_id = i64::MIN;
        assert!(parse_object_header(&node, &mut next_id).is_none());
        assert_eq!(next_id, i64::MIN);
    }

    #[test]
    fn triangulate_concave_l_shape_polygon_preserves_winding_and_area() {
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::scalar::FinitePoint3;

        let coords = [
            [0.0, 0.0, 0.0],
            [4.0, 0.0, 0.0],
            [4.0, 1.0, 0.0],
            [1.0, 1.0, 0.0],
            [1.0, 4.0, 0.0],
            [0.0, 4.0, 0.0],
        ];
        let verts: Vec<FinitePoint3> = coords
            .into_iter()
            .map(|c| FinitePoint3::new(Point3::new(c[0], c[1], c[2])).expect("finite"))
            .collect();
        let raw = [1_i32, 2, 3, 4, 5, !0];
        let (faces, invalid, approximated, capped) =
            super::triangulate_polygon_vertex_indices(&raw, &verts);
        assert_eq!(invalid, 0);
        assert_eq!(approximated, 0);
        assert!(!capped);
        assert_eq!(faces.len(), 4);
        let mut area = 0.0_f64;
        for face in faces {
            let [a, b, c] = face.vertices;
            let pa = verts[usize::try_from(a).unwrap()].get();
            let pb = verts[usize::try_from(b).unwrap()].get();
            let pc = verts[usize::try_from(c).unwrap()].get();
            let cross = pb.vector_from(pa).cross(pc.vector_from(pa));
            assert!(cross.z > 0.0, "inverted concave triangle: {cross:?}");
            area += 0.5 * cross.z;
        }
        assert!((area - 7.0).abs() < 1.0e-12, "area={area}");
    }

    #[test]
    fn triangulate_degenerate_polygon_is_counted_invalid() {
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::scalar::FinitePoint3;

        let verts: Vec<FinitePoint3> = [
            [0.0, 0.0, 0.0],
            [3.0, 2.0, 0.0],
            [0.0, 2.0, 0.0],
            [2.0, 0.0, 0.0],
        ]
        .into_iter()
        .map(|c| FinitePoint3::new(Point3::new(c[0], c[1], c[2])).expect("finite"))
        .collect();
        let (faces, invalid, approximated, _capped) =
            super::triangulate_polygon_vertex_indices(&[0, 1, 2, !3], &verts);
        assert_eq!(faces.len(), 2);
        assert_eq!(invalid, 0);
        assert_eq!(approximated, 1);
    }
}
