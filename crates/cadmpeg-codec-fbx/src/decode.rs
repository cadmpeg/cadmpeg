// SPDX-License-Identifier: Apache-2.0
//! Autodesk FBX inspection, dialect classification, scene lowering, and CADIR v11 decode.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, ArenaClass, DecodeContext, View};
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
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::{
    CadIr, ContainerKind, ContainerSummary, ExternalDocument, SourceFidelity, SourceMeta,
};

use crate::ast::{clean_object_name, FbxDocument, FbxNode, FbxProperty};
use crate::camera::{self, CameraScene, FbxCameraAttr, MAX_FBX_CAMERAS};
use crate::detect::{self, FbxProbe};
use crate::layers::{self, FbxMeshLayers, TriangulatedFace};
use crate::loss::FbxLossCode;
use crate::materials::{
    self, FbxMaterial, FbxTexture, FbxVideo, MaterialScene, MaterialTextureLink,
    TessMaterialBinding, MAX_FBX_MATERIALS, MAX_FBX_TEXTURES, MAX_FBX_VIDEOS,
};
use crate::metadata::{self, find_fbx_property, GlobalSettingsInfo, HeaderInfo};
use crate::nurbs::{self, FbxNurbsGeometry, NurbsEmitEnv};
use crate::subdiv::{self, FbxSubDiv};
use crate::trim_nurbs::{self, FbxTrimBoundary, FbxTrimNurbsSurface};
use crate::xform;
use crate::{ascii, binary};

/// Centimeters to millimeters conversion factor.
const CM_TO_MM: f64 = cadmpeg_ir::design::units::UnitSymbol::Cm.canonical().0;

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
    trim_surfaces: Vec<FbxTrimNurbsSurface>,
    trim_boundaries: Vec<FbxTrimBoundary>,
    subdivs: Vec<FbxSubDiv>,
    cameras: Vec<FbxCameraAttr>,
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
    let header = metadata::extract_header(&doc);
    let globals = metadata::extract_global_settings(&doc);
    Ok(doc
        .dialect
        .layers(metadata::declared_entries(&doc, &header, &globals)))
}

pub(crate) fn inspect(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let doc = parse_document(ctx, root, true)?;
    let header = metadata::extract_header(&doc);
    let globals = metadata::extract_global_settings(&doc);
    let declared = metadata::declared_entries(&doc, &header, &globals);

    let mut entries = Vec::new();
    for node in doc.nodes.iter().take(MAX_INSPECT_ENTRIES) {
        let mut attrs = BTreeMap::new();
        attrs.insert("children".to_owned(), node.children.len().to_string());
        if node.name == "Objects" {
            let mut by_kind: BTreeMap<&str, usize> = BTreeMap::new();
            for child in &node.children {
                let count = by_kind.entry(child.name.as_str()).or_insert(0_usize);
                let Some(next) = count.checked_add(1) else {
                    break;
                };
                *count = next;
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

    let mut losses = doc.losses;
    losses.extend(doc.given_up.iter().map(GivenUpPart::loss));
    Ok(ContainerSummary::new(
        doc.dialect.layers(declared),
        kind,
        entries,
        losses,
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

    let attributes = metadata::build_attributes(
        &doc,
        &scene.header,
        &scene.globals,
        scene.geometries.len(),
        scene.models.len(),
    );
    let declared = metadata::declared_entries(&doc, &scene.header, &scene.globals);
    let mut body = DecodeBody::new(DecodeTransfer::at(ctx.depth(), false));
    let mut ir = CadIr::empty();

    let has_model_content = !scene.geometries.is_empty()
        || !scene.nurbs.is_empty()
        || !scene.trim_surfaces.is_empty()
        || !scene.subdivs.is_empty()
        || !scene.cameras.is_empty()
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
    let mut source_fidelity = SourceFidelity::for_root(root);
    body.losses.extend(losses);
    GivenUpPart::commit_all(
        doc.given_up,
        ctx,
        &mut ir,
        &mut source_fidelity,
        &mut body.losses,
    )?;
    body.transfer = DecodeTransfer::at(ctx.depth(), ir.has_transferred_geometry());

    Ok(Decoded {
        ir,
        body,
        source_fidelity,
    })
}

fn bump_inventory(counter: &mut usize, delta: usize, scan_capped: &mut bool) {
    match counter.checked_add(delta) {
        Some(next) => *counter = next,
        None => *scan_capped = true,
    }
}

fn extract_scene(doc: &FbxDocument, losses: &mut Vec<LossNote>) -> FbxScene {
    let header = metadata::extract_header(doc);
    let globals = metadata::extract_global_settings(doc);
    let mut geometries = Vec::new();
    let mut nurbs = Vec::new();
    let mut trim_surfaces = Vec::new();
    let mut trim_boundaries = Vec::new();
    let mut subdivs = Vec::new();
    let mut cameras = Vec::new();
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
                    if subclass_lower == "trimnurbssurface" {
                        if trim_surfaces.len() >= MAX_SCENE_GEOMETRIES {
                            scan_capped = true;
                            continue;
                        }
                        trim_surfaces.push(trim_nurbs::parse_trim_nurbs_surface(obj, fbx_id, name));
                        continue;
                    }
                    if subclass_lower == "boundary" {
                        if trim_boundaries.len() >= MAX_SCENE_GEOMETRIES {
                            scan_capped = true;
                            continue;
                        }
                        trim_boundaries.push(trim_nurbs::parse_trim_boundary(fbx_id));
                        continue;
                    }
                    if subclass_lower == "subdiv" {
                        if subdivs.len() >= MAX_SCENE_GEOMETRIES {
                            scan_capped = true;
                            continue;
                        }
                        subdivs.push(subdiv::parse_subdiv(obj, fbx_id, name, find_fbx_property));
                        continue;
                    }
                    if matches!(subclass_lower.as_str(), "nurbs" | "patch") {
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
                    if subclass_lower == "light" {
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

                    let mut read_opt_vec3 = |prop: &str| {
                        let vals = find_fbx_property(obj, prop)?;
                        let decoded = metadata::decode_vec3(vals);
                        if decoded.is_none() {
                            losses.push(FbxLossCode::TransformInvalid.note(format!(
                                "model `{name}` ({fbx_id}) states unreadable `{prop}`; default kept"
                            )));
                        }
                        decoded
                    };
                    let lcl_translation =
                        read_opt_vec3("Lcl Translation").unwrap_or([0.0, 0.0, 0.0]);
                    let lcl_rotation = read_opt_vec3("Lcl Rotation").unwrap_or([0.0, 0.0, 0.0]);
                    let lcl_scaling = read_opt_vec3("Lcl Scaling").unwrap_or([1.0, 1.0, 1.0]);
                    let rotation_offset =
                        read_opt_vec3("RotationOffset").unwrap_or([0.0, 0.0, 0.0]);
                    let rotation_pivot = read_opt_vec3("RotationPivot").unwrap_or([0.0, 0.0, 0.0]);
                    let pre_rotation = read_opt_vec3("PreRotation");
                    let post_rotation = read_opt_vec3("PostRotation");
                    let scaling_offset = read_opt_vec3("ScalingOffset").unwrap_or([0.0, 0.0, 0.0]);
                    let scaling_pivot = read_opt_vec3("ScalingPivot").unwrap_or([0.0, 0.0, 0.0]);
                    let geometric_translation =
                        read_opt_vec3("GeometricTranslation").unwrap_or([0.0, 0.0, 0.0]);
                    let geometric_rotation =
                        read_opt_vec3("GeometricRotation").unwrap_or([0.0, 0.0, 0.0]);
                    let geometric_scaling =
                        read_opt_vec3("GeometricScaling").unwrap_or([1.0, 1.0, 1.0]);
                    let rotation_order = match find_fbx_property(obj, "RotationOrder") {
                        None => 0,
                        Some(vals)
                            if vals
                                .first()
                                .and_then(FbxProperty::as_str)
                                .is_some_and(|s| s.trim().is_empty()) =>
                        {
                            0
                        }
                        Some(vals) => vals
                            .first()
                            .and_then(FbxProperty::as_i64)
                            .and_then(|v| i32::try_from(v).ok())
                            .unwrap_or_else(|| {
                                losses.push(FbxLossCode::TransformInvalid.note(format!(
                                    "model `{name}` ({fbx_id}) states unreadable `RotationOrder`; default kept"
                                )));
                                0
                            }),
                    };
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
                        losses,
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
                        losses,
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
                    let Some((fbx_id, name, subclass)) =
                        parse_object_header(obj, &mut next_synthetic_id)
                    else {
                        scan_capped = true;
                        continue;
                    };
                    let subclass_lower = subclass.to_ascii_lowercase();
                    if subclass_lower == "camera" {
                        if cameras.len() >= MAX_FBX_CAMERAS {
                            scan_capped = true;
                            bump_inventory(&mut inventory.light_camera, 1, &mut scan_capped);
                            continue;
                        }
                        cameras.push(camera::extract_camera_attr(
                            obj,
                            fbx_id,
                            name,
                            find_fbx_property,
                            losses,
                        ));
                    } else if subclass_lower == "light" {
                        bump_inventory(&mut inventory.light_camera, 1, &mut scan_capped);
                    } else if matches!(subclass_lower.as_str(), "limbnode" | "limb" | "skeleton") {
                        bump_inventory(&mut inventory.deformer, 1, &mut scan_capped);
                    } else if subclass_lower.contains("nurbs") {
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
        trim_surfaces,
        trim_boundaries,
        subdivs,
        cameras,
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

    let vertices: Vec<[f64; 3]> = raw_coords
        .chunks_exact(3)
        .filter_map(|chunk| match chunk {
            &[x, y, z] => Some([x, y, z]),
            _ => None,
        })
        .collect();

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
        && scene.trim_surfaces.is_empty()
        && scene.trim_boundaries.is_empty()
        && scene.subdivs.is_empty()
        && scene.cameras.is_empty()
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
        && scene.trim_surfaces.is_empty()
        && scene.trim_boundaries.is_empty()
        && scene.subdivs.is_empty()
        && scene.cameras.is_empty()
        && ir.model.appearances.is_empty()
        && ir.model.assets.is_empty()
    {
        return Ok(());
    }

    // Resolve TrimNurbsSurface assemblies and record consumed standalone NURBS IDs.
    let trim_resolution = trim_nurbs::resolve_trim_surfaces(
        &scene.trim_surfaces,
        &scene.trim_boundaries,
        &scene.nurbs,
        &scene.oo_connections,
        losses,
    );
    if trim_resolution.failed_count > 0 && scene.trim_surfaces.is_empty() {
        losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
            "FBX scene contains {} unattached Boundary geometry object(s)",
            trim_resolution.failed_count
        )));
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
    let mut subdiv_by_id: BTreeMap<i64, usize> = BTreeMap::new();
    for (idx, sd) in scene.subdivs.iter().enumerate() {
        subdiv_by_id.entry(sd.fbx_id).or_insert(idx);
    }
    let mut nurbs_by_id: BTreeMap<i64, usize> = BTreeMap::new();
    for (idx, item) in scene.nurbs.iter().enumerate() {
        nurbs_by_id.entry(item.fbx_id()).or_insert(idx);
    }
    let trim_ids: BTreeSet<i64> = trim_resolution
        .resolved
        .iter()
        .map(|r| r.trim.fbx_id)
        .collect();
    let cam_attr_ids: BTreeSet<i64> = scene.cameras.iter().map(|c| c.fbx_id).collect();

    // Map SubDiv -> connected base Mesh geometry IDs and mark consumed meshes.
    let mut subdiv_base_geom: BTreeMap<i64, i64> = BTreeMap::new();
    let mut consumed_geom_ids: BTreeSet<i64> = BTreeSet::new();
    for &(child_id, parent_id) in &scene.oo_connections {
        if geom_by_id.contains_key(&child_id) && subdiv_by_id.contains_key(&parent_id) {
            subdiv_base_geom.entry(parent_id).or_insert(child_id);
            consumed_geom_ids.insert(child_id);
        }
    }

    // Resolve OO connections:
    // - Geometry / SubDiv / NURBS / TrimNurbsSurface -> Model(s)
    // - Camera NodeAttribute -> Camera Model
    // - Model -> Parent Model(s) (or Root = 0)
    let mut geom_to_models: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut subdiv_to_models: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut nurbs_to_models: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut trim_to_models: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    let mut attr_to_model: BTreeMap<i64, i64> = BTreeMap::new();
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
        } else if subdiv_by_id.contains_key(&child_id) && model_by_id.contains_key(&parent_id) {
            let owners = subdiv_to_models.entry(child_id).or_default();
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
        } else if trim_ids.contains(&child_id) && model_by_id.contains_key(&parent_id) {
            let owners = trim_to_models.entry(child_id).or_default();
            if !owners.contains(&parent_id) {
                owners.push(parent_id);
            }
            model_has_geom.insert(parent_id);
        } else if cam_attr_ids.contains(&child_id) && model_by_id.contains_key(&parent_id) {
            attr_to_model.entry(child_id).or_insert(parent_id);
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

    // Track pure camera models so they supply transforms without emitting empty parts.
    let pure_camera_models: BTreeSet<i64> = scene
        .models
        .iter()
        .filter(|m| {
            m.subclass.eq_ignore_ascii_case("camera")
                && !model_has_geom.contains(&m.fbx_id)
                && !model_has_children.contains(&m.fbx_id)
        })
        .map(|m| m.fbx_id)
        .collect();

    // Create ProductDefinitions for each non-camera Model node.
    let mut model_def_ids: BTreeMap<i64, ProductDefinitionId> = BTreeMap::new();
    let mut child_defs: BTreeMap<ProductDefinitionId, ProductDefinition> = BTreeMap::new();

    for (idx, model) in scene.models.iter().enumerate() {
        if model_def_ids.contains_key(&model.fbx_id) || pure_camera_models.contains(&model.fbx_id) {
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

    // Record local transform rows for all models (including cameras) for world composition.
    let mut model_local_rows: BTreeMap<i64, [[f64; 4]; 3]> = BTreeMap::new();
    let mut model_first_parent: BTreeMap<i64, i64> = BTreeMap::new();
    let mut model_names: BTreeMap<i64, String> = BTreeMap::new();

    // Create Occurrences for Model -> Parent links with cycle protection.
    let mut parent_edges: BTreeSet<(i64, i64)> = BTreeSet::new();
    let mut occ_counter: usize = 0;

    for model in &scene.models {
        model_names.insert(model.fbx_id, model.name.clone());
        let rows = build_model_transform_rows(model, scale_to_mm, losses);
        model_local_rows.insert(
            model.fbx_id,
            rows.unwrap_or([
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ]),
        );
        let parents = model_parents
            .get(&model.fbx_id)
            .filter(|list| !list.is_empty())
            .map_or_else(|| vec![0_i64], Clone::clone);
        if let Some(&p) = parents.first() {
            model_first_parent.insert(model.fbx_id, p);
        }

        let Some(child_def_id) = model_def_ids.get(&model.fbx_id).cloned() else {
            continue;
        };
        let transform = rows.and_then(|m| match Transform::affine(m) {
            Some(t) => Some(t),
            None => {
                losses.push(FbxLossCode::TransformInvalid.note(format!(
                    "FBX Model `{}` (id {}) produced a non-finite local transform",
                    model.name, model.fbx_id
                )));
                None
            }
        });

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

    // Lower each unconsumed Geometry mesh into a validated CADIR Tessellation.
    let mut next_tess_idx = scene.geometries.len();
    for (geom_idx, geom) in scene.geometries.iter().enumerate() {
        if consumed_geom_ids.contains(&geom.fbx_id) {
            continue;
        }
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
            smooth_normals: false,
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

    // Lower each SubDiv mesh via bounded Catmull-Clark subdivision into a smooth Tessellation.
    for sd in &scene.subdivs {
        let (base_verts, base_indices, base_layers, base_owners) = if let (Some(v), Some(idx)) =
            (&sd.inline_vertices, &sd.inline_polygon_vertex_indices)
        {
            (
                v.as_slice(),
                idx.as_slice(),
                &sd.inline_layers,
                [].as_slice(),
            )
        } else if let Some(base_geom_id) = subdiv_base_geom.get(&sd.fbx_id) {
            let Some(base_geom) = geom_by_id
                .get(base_geom_id)
                .and_then(|&g_idx| scene.geometries.get(g_idx))
            else {
                losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                    "FBX SubDiv `{}` (id {}) references missing base mesh",
                    sd.name, sd.fbx_id
                )));
                continue;
            };
            let owners = geom_to_models
                .get(&base_geom.fbx_id)
                .map_or([].as_slice(), Vec::as_slice);
            (
                base_geom.vertices.as_slice(),
                base_geom.polygon_vertex_indices.as_slice(),
                &base_geom.layers,
                owners,
            )
        } else {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX SubDiv `{}` (id {}) has neither inline cage nor connected base mesh",
                sd.name, sd.fbx_id
            )));
            continue;
        };

        let Some(result) =
            subdiv::evaluate_subdiv(sd, base_verts, base_indices, base_layers, losses)
        else {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX SubDiv `{}` (id {}) failed control cage subdivision",
                sd.name, sd.fbx_id
            )));
            continue;
        };

        let owners = subdiv_to_models
            .get(&sd.fbx_id)
            .map_or(base_owners, Vec::as_slice);
        let (owner_def_id, baked_geom_offset, bound_materials) = match owners.first() {
            Some(mid) => (
                model_def_ids
                    .get(mid)
                    .cloned()
                    .unwrap_or_else(|| root_id.clone()),
                model_by_id
                    .get(mid)
                    .and_then(|&idx| scene.models.get(idx))
                    .and_then(|m| build_geometric_offset_rows(m, scale_to_mm)),
                model_materials
                    .get(mid)
                    .map_or([].as_slice(), Vec::as_slice),
            ),
            None => (root_id.clone(), None, [].as_slice()),
        };

        let synth_mesh = FbxGeometryMesh {
            fbx_id: sd.fbx_id,
            name: sd.name.clone(),
            vertices: result.vertices,
            polygon_vertex_indices: result.polygon_vertex_indices,
            layers: result.layers,
        };
        let geom_idx = next_tess_idx;
        next_tess_idx = next_tess_idx
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("FBX tessellation counter overflowed"))?;
        let emit_env = MeshEmitEnv {
            geom_idx,
            scale_to_mm,
            geom_offset_rows: baked_geom_offset.as_ref(),
            owner_def_id: &owner_def_id,
            smooth_normals: sd.display_levels > 0,
        };
        let slot_groups = emit_geometry_tessellation(ctx, &synth_mesh, &emit_env, ir, losses)?;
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

    // Lower each unconsumed exact NurbsCurve / NurbsSurface into a validated CADIR Body.
    for (nurbs_idx, item) in scene.nurbs.iter().enumerate() {
        if trim_resolution.consumed_nurbs_ids.contains(&item.fbx_id()) {
            continue;
        }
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

    // Lower each resolved TrimNurbsSurface into a trimmed CADIR sheet Body.
    for (trim_idx, resolved) in trim_resolution.resolved.iter().enumerate() {
        let owners = trim_to_models
            .get(&resolved.trim.fbx_id)
            .map_or([].as_slice(), Vec::as_slice);
        let (owner_def_id, baked_geom_offset) = match owners.first() {
            Some(mid) => (
                model_def_ids
                    .get(mid)
                    .cloned()
                    .unwrap_or_else(|| root_id.clone()),
                model_by_id
                    .get(mid)
                    .and_then(|&idx| scene.models.get(idx))
                    .and_then(|m| build_geometric_offset_rows(m, scale_to_mm)),
            ),
            None => (root_id.clone(), None),
        };
        let owner_def = if owner_def_id == root_id {
            &mut root_def
        } else if let Some(def) = child_defs.get_mut(&owner_def_id) {
            def
        } else {
            &mut root_def
        };
        let env = NurbsEmitEnv {
            nurbs_idx: trim_idx,
            scale_to_mm,
            geom_offset_rows: baked_geom_offset.as_ref(),
        };
        let Some(surface_item) = scene.nurbs.get(resolved.surface_idx) else {
            losses.push(FbxLossCode::NurbsSubdNotTransferred.note(format!(
                "FBX TrimNurbsSurface `{}` (id {}) references missing surface",
                resolved.trim.name, resolved.trim.fbx_id
            )));
            continue;
        };
        trim_nurbs::emit_trim_surface_body(
            ctx,
            resolved,
            surface_item,
            &env,
            owner_def,
            ir,
            losses,
        )?;
    }

    // Lower Camera NodeAttributes into CADIR SavedView records with world transforms.
    if !scene.cameras.is_empty() {
        let world_rows = camera::compose_world_transforms(&model_local_rows, &model_first_parent);
        let mut camera_look_at_target: BTreeMap<i64, i64> = BTreeMap::new();
        for (child_id, parent_id, prop_name) in &scene.op_connections {
            let prop_lower = prop_name.to_ascii_lowercase();
            if model_by_id.contains_key(child_id)
                && model_by_id.contains_key(parent_id)
                && prop_lower.contains("lookat")
            {
                camera_look_at_target.entry(*parent_id).or_insert(*child_id);
            }
        }
        let cam_scene = CameraScene {
            cameras: &scene.cameras,
            model_world_rows: &world_rows,
            model_names: &model_names,
            attr_to_model: &attr_to_model,
            camera_look_at_target: &camera_look_at_target,
            scale_to_mm,
            root_def_id: &root_id,
        };
        camera::lower_cameras(ctx, &cam_scene, ir, losses)?;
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
    smooth_normals: bool,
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
    let mut vertices = Vec::new();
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
    if let Some(message) = cadmpeg_tessellate::outside_outline(approximated_polys) {
        losses.push(FbxLossCode::GeometryInvalid.note(format!(
            "FBX Geometry `{}` (id {}): {message}",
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
        xform::inverse3(&lin).map(|inv| xform::transpose3(&inv))
    });

    let mesh = if env.smooth_normals && geom.layers.normal.is_none() {
        subdiv::build_smooth_tessellation_mesh(vertices, &faces)
    } else {
        layers::build_tessellation_mesh(
            vertices,
            &faces,
            geom.layers.normal.as_ref(),
            normal_inv_t.as_ref(),
        )
    };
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

    if !geom.layers.uvs.is_empty() {
        let uv_sets = layers::build_all_uv_coordinates(&geom.layers.uvs, vertex_count, &faces);
        if !uv_sets.is_empty() {
            if let Ok(updated) = tessellation.clone().with_texture_coordinates(uv_sets) {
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
                if pts.len() == ring.len() {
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
                        let (Some(&ra), Some(&rb), Some(&rc)) =
                            (ring.get(a), ring.get(b), ring.get(c))
                        else {
                            bump_inventory(&mut invalid_polys, 1, &mut capped);
                            continue;
                        };
                        faces.push(TriangulatedFace {
                            vertices: [ra.0, rb.0, rc.0],
                            corners: [ra.1, rb.1, rc.1],
                            polygon: poly_idx,
                        });
                    }
                } else {
                    bump_inventory(&mut invalid_polys, 1, &mut capped);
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

/// Builds the affine row matrix implementing the full Autodesk FBX local pivot chain:
/// `M_local = T * Roff * Rp * Rpre * R * Rpost^-1 * Rp^-1 * Soff * Sp * S * Sp^-1`
/// scaling translations from FBX units (cm) to millimeters.
fn build_model_transform_rows(
    model: &FbxModelNode,
    scale_to_mm: f64,
    losses: &mut Vec<LossNote>,
) -> Option<[[f64; 4]; 3]> {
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

    let t_mat = xform::trans4([t[0] * scale_to_mm, t[1] * scale_to_mm, t[2] * scale_to_mm]);
    let roff_mat = xform::trans4([
        roff[0] * scale_to_mm,
        roff[1] * scale_to_mm,
        roff[2] * scale_to_mm,
    ]);
    let rp_mat = xform::trans4([
        rp[0] * scale_to_mm,
        rp[1] * scale_to_mm,
        rp[2] * scale_to_mm,
    ]);
    let rp_inv = xform::trans4([
        -rp[0] * scale_to_mm,
        -rp[1] * scale_to_mm,
        -rp[2] * scale_to_mm,
    ]);
    let soff_mat = xform::trans4([
        soff[0] * scale_to_mm,
        soff[1] * scale_to_mm,
        soff[2] * scale_to_mm,
    ]);
    let sp_mat = xform::trans4([
        sp[0] * scale_to_mm,
        sp[1] * scale_to_mm,
        sp[2] * scale_to_mm,
    ]);
    let sp_inv = xform::trans4([
        -sp[0] * scale_to_mm,
        -sp[1] * scale_to_mm,
        -sp[2] * scale_to_mm,
    ]);

    let (mut rot, supported) = xform::euler_matrix_deg(r, model.rotation_order);
    if !supported {
        losses.push(FbxLossCode::RotationOrderUnsupported.note(format!(
            "FBX Model `{}` (id {}) uses unsupported RotationOrder {}; falling back to EulerXYZ",
            model.name, model.fbx_id, model.rotation_order
        )));
    }
    if let Some(pre) = model.pre_rotation {
        if pre != [0.0, 0.0, 0.0] {
            rot = xform::mul3(&xform::euler_matrix_xyz_deg(pre), &rot);
        }
    }
    if let Some(post) = model.post_rotation {
        if post != [0.0, 0.0, 0.0] {
            rot = xform::mul3(&rot, &xform::transpose3(&xform::euler_matrix_xyz_deg(post)));
        }
    }
    let r_mat = xform::rot4(&rot);
    let s_mat = xform::scale4(s);

    // M = T * Roff * Rp * (Rpre * R * Rpost^-1) * Rp^-1 * Soff * Sp * S * Sp^-1
    let m = xform::mul4(
        &t_mat,
        &xform::mul4(
            &roff_mat,
            &xform::mul4(
                &rp_mat,
                &xform::mul4(
                    &r_mat,
                    &xform::mul4(
                        &rp_inv,
                        &xform::mul4(
                            &soff_mat,
                            &xform::mul4(&sp_mat, &xform::mul4(&s_mat, &sp_inv)),
                        ),
                    ),
                ),
            ),
        ),
    );
    Some(m)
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
    let r = xform::euler_matrix_xyz_deg(gr);
    let rows = xform::mul4(
        &xform::trans4([
            gt[0] * scale_to_mm,
            gt[1] * scale_to_mm,
            gt[2] * scale_to_mm,
        ]),
        &xform::mul4(&xform::rot4(&r), &xform::scale4(gs)),
    );
    let all_finite = rows.iter().flatten().all(|v| v.is_finite());
    all_finite.then_some(rows)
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
