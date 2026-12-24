// SPDX-License-Identifier: Apache-2.0
//! Material table records, object material bindings, and Brep face styles.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::AppearanceBindingId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::topology::{Color, Face};

use crate::loss::RhinoLossCode;
use crate::RhinoArchiveVersion;

const TCODE_ANONYMOUS: u32 = 0x4000_8000;
const TCODE_MODEL_ATTRIBUTES: u32 = 0x4000_8002;
const TCODE_MATERIAL_RECORD: u32 = 0x2000_8040;
const TCODE_CLASS_USERDATA: u32 = 0x0002_7ffd;
const TCODE_CLASS_USERDATA_HEADER: u32 = 0x0002_fff9;
const CLASS_USERDATA_VERSION: u8 = 0x22;

const ON_UNSET_COLOR: [u8; 4] = [255, 255, 255, 255];
const PBR_UNSET_F32: f32 = -1.234_321e38;

/// Resolved object-level presentation attributes to write into `ON_3dmObjectAttributes`.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct ObjectStyle {
    pub(super) material_index: Option<i32>,
    pub(super) color: Option<Color>,
    pub(super) visible: Option<bool>,
    pub(super) idef_member: bool,
}

/// Resolved Brep face style: per-face color and per-face material channel.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct FaceStyle {
    pub(super) color: Option<Color>,
    pub(super) material_channel: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum TargetKey {
    Body(String),
    Face(String),
    Occurrence(String),
    Tessellation(String),
    Curve(String),
    Surface(String),
    Point(String),
}

#[derive(Debug, Clone, Copy)]
struct ResolvedBinding<'a> {
    binding_id: &'a AppearanceBindingId,
    appearance: &'a Appearance,
    visible: Option<bool>,
}

#[derive(Debug, Clone)]
struct MaterialSpec {
    id: [u8; 16],
    index: i32,
    name: String,
    diffuse: [u8; 4],
    transparency: f64,
    index_of_refraction: f64,
    reflectivity: f64,
    shine: f64,
    channels: Vec<([u8; 16], i32)>,
    pbr: Option<PbrSpec>,
}

#[derive(Debug, Clone)]
struct PbrSpec {
    base_color: [f32; 4],
    subsurface: f64,
    metallic: f64,
    specular: f64,
    specular_tint: f64,
    roughness: f64,
    anisotropic: f64,
    anisotropic_rotation: f64,
    sheen: f64,
    sheen_tint: f64,
    clearcoat: f64,
    clearcoat_roughness: f64,
    opacity_ior: f64,
    opacity: f64,
    opacity_roughness: f64,
    alpha: f64,
}

/// Planned materials, object/face styles, and applied-binding tracker.
pub(super) struct MaterialPlan<'a> {
    materials: Vec<MaterialSpec>,
    appearance_to_index: HashMap<&'a str, usize>,
    direct_bindings: BTreeMap<TargetKey, ResolvedBinding<'a>>,
    definition_bindings: HashMap<&'a str, ResolvedBinding<'a>>,
    applied_bindings: BTreeSet<String>,
    omitted_bindings: Vec<(String, String)>,
    conflicting_bindings: Vec<String>,
    reduced_appearances: Vec<(String, String)>,
    pub(super) cut_names: Vec<String>,
}

impl<'a> MaterialPlan<'a> {
    pub(super) fn prepare(ir: &'a CadIr) -> Result<Self, CodecError> {
        let appearances: HashMap<&str, &Appearance> = ir
            .model
            .appearances
            .iter()
            .map(|appearance| (appearance.id.as_str(), appearance))
            .collect();

        let mut materials = Vec::new();
        let mut appearance_to_index = HashMap::new();
        let mut reduced_appearances = Vec::new();
        let mut cut_names = Vec::new();

        for (position, appearance) in ir.model.appearances.iter().enumerate() {
            let index = super::native_i32_count(
                position,
                "material count exceeds the Rhino archive index range".into(),
            )?;
            let raw_name = appearance.name.as_deref().unwrap_or("");
            let cut_name = super::written_name(Some(raw_name)).unwrap_or("");
            if cut_name != raw_name {
                cut_names.push(appearance.id.as_str().to_owned());
            }
            let (spec, reduced) = build_material_spec(appearance, index, cut_name)?;
            if let Some(reason) = reduced {
                reduced_appearances.push((appearance.id.as_str().to_owned(), reason));
            }
            appearance_to_index.insert(appearance.id.as_str(), materials.len());
            materials.push(spec);
        }

        let mut direct_bindings: BTreeMap<TargetKey, ResolvedBinding<'a>> = BTreeMap::new();
        let mut definition_bindings: HashMap<&'a str, ResolvedBinding<'a>> = HashMap::new();
        let mut omitted_bindings = Vec::new();
        let mut conflicting_bindings = Vec::new();

        for binding in &ir.model.appearance_bindings {
            let Some(appearance) = appearances.get(binding.appearance.as_str()).copied() else {
                omitted_bindings.push((
                    binding.id.as_str().to_owned(),
                    format!("references missing appearance {}", binding.appearance),
                ));
                continue;
            };
            if binding.target.state.is_some() {
                omitted_bindings.push((
                    binding.id.as_str().to_owned(),
                    "targets a non-current evaluated state, which 3DM does not hold".to_owned(),
                ));
                continue;
            }
            if binding.target.path.is_some() {
                omitted_bindings.push((
                    binding.id.as_str().to_owned(),
                    "targets a nested instance path, which a shared 3DM instance definition does not override".to_owned(),
                ));
                continue;
            }
            let resolved = ResolvedBinding {
                binding_id: &binding.id,
                appearance,
                visible: binding.visible,
            };
            let key = match &binding.target.entity {
                AppearanceTarget::Definition(def_id) => {
                    if let Some(existing) = definition_bindings.get(def_id.as_str()) {
                        if existing.appearance.id != appearance.id
                            || existing.visible != binding.visible
                        {
                            conflicting_bindings.push(binding.id.as_str().to_owned());
                        }
                    } else {
                        definition_bindings.insert(def_id.as_str(), resolved);
                    }
                    continue;
                }
                AppearanceTarget::Body(id) => TargetKey::Body(id.as_str().to_owned()),
                AppearanceTarget::Face(id) => TargetKey::Face(id.as_str().to_owned()),
                AppearanceTarget::Occurrence(id) => TargetKey::Occurrence(id.as_str().to_owned()),
                AppearanceTarget::Tessellation(id) => {
                    TargetKey::Tessellation(id.as_str().to_owned())
                }
                AppearanceTarget::Curve(id) => TargetKey::Curve(id.as_str().to_owned()),
                AppearanceTarget::Surface(id) => TargetKey::Surface(id.as_str().to_owned()),
                AppearanceTarget::Point(id) => TargetKey::Point(id.as_str().to_owned()),
                AppearanceTarget::Edge(_)
                | AppearanceTarget::Vertex(_)
                | AppearanceTarget::TriangleGroup { .. }
                | AppearanceTarget::Record { .. }
                | AppearanceTarget::Unresolved => {
                    omitted_bindings.push((
                        binding.id.as_str().to_owned(),
                        "targets an entity kind that 3DM does not bind a material to".to_owned(),
                    ));
                    continue;
                }
            };
            if let Some(existing) = direct_bindings.get(&key) {
                if existing.appearance.id != appearance.id || existing.visible != binding.visible {
                    conflicting_bindings.push(binding.id.as_str().to_owned());
                } else {
                    // Identical duplicate binding counts as represented by the kept one.
                }
            } else {
                direct_bindings.insert(key, resolved);
            }
        }

        Ok(Self {
            materials,
            appearance_to_index,
            direct_bindings,
            definition_bindings,
            applied_bindings: BTreeSet::new(),
            omitted_bindings,
            conflicting_bindings,
            reduced_appearances,
            cut_names,
        })
    }

    /// Whether `point` has an appearance of its own.
    pub(super) fn binds_point(&self, point: &cadmpeg_ir::ids::PointId) -> bool {
        self.direct_bindings
            .contains_key(&TargetKey::Point(point.as_str().to_owned()))
    }

    fn resolve_for_object(
        &mut self,
        key: &TargetKey,
        owner_definition: Option<&str>,
    ) -> Option<ResolvedBinding<'a>> {
        if let Some(binding) = self.direct_bindings.get(key).copied() {
            self.applied_bindings
                .insert(binding.binding_id.as_str().to_owned());
            return Some(binding);
        }
        if let Some(def_id) = owner_definition {
            if let Some(binding) = self.definition_bindings.get(def_id).copied() {
                self.applied_bindings
                    .insert(binding.binding_id.as_str().to_owned());
                return Some(binding);
            }
        }
        None
    }

    /// Resolves display style for a non-Brep object (or Brep without face overrides).
    pub(super) fn object_style(
        &mut self,
        key: &TargetKey,
        owner_definition: Option<&str>,
        own_color: Option<Color>,
        own_visible: Option<bool>,
    ) -> ObjectStyle {
        let binding = self.resolve_for_object(key, owner_definition);
        let material_index = binding
            .and_then(|b| {
                self.appearance_to_index
                    .get(b.appearance.id.as_str())
                    .copied()
            })
            .and_then(|pos| i32::try_from(pos).ok());
        let color = own_color.or_else(|| binding.and_then(|b| b.appearance.base_color));
        let visible = own_visible.or_else(|| binding.and_then(|b| b.visible));
        ObjectStyle {
            material_index,
            color,
            visible,
            idef_member: false,
        }
    }

    /// Resolves object style AND per-face styles for one Brep object.
    ///
    /// When faces carry `AppearanceBinding`s, allocates sub-material channel
    /// entries on the Brep's parent material (creating a parent material if
    /// needed) so both `OpenNURBS` `m_face_material_channel` and V7/V8 per-face
    /// colors are populated.
    pub(super) fn brep_style(
        &mut self,
        scope_id: &str,
        body_id: &str,
        owner_definition: Option<&str>,
        own_color: Option<Color>,
        own_visible: Option<bool>,
        faces: &[&Face],
    ) -> Result<(ObjectStyle, HashMap<String, FaceStyle>), CodecError> {
        let mut style = self.object_style(
            &TargetKey::Body(body_id.to_owned()),
            owner_definition,
            own_color,
            own_visible,
        );

        let mut face_styles = HashMap::new();
        let mut face_channels: Vec<(String, usize)> = Vec::new();
        let mut appearance_to_channel: HashMap<String, i32> = HashMap::new();

        for face in faces {
            let key = TargetKey::Face(face.id.as_str().to_owned());
            let binding = self.direct_bindings.get(&key).copied();
            if let Some(b) = binding {
                self.applied_bindings
                    .insert(b.binding_id.as_str().to_owned());
            }
            let color = face
                .color
                .or_else(|| binding.and_then(|b| b.appearance.base_color));
            let material_channel = if let Some(b) = binding {
                if let Some(&mat_idx) = self.appearance_to_index.get(b.appearance.id.as_str()) {
                    let next_channel = super::native_i32_count(
                        face_channels.len() + 1,
                        "face material channel overflow".into(),
                    )?;
                    let channel = *appearance_to_channel
                        .entry(b.appearance.id.as_str().to_owned())
                        .or_insert_with(|| {
                            face_channels.push((b.appearance.id.as_str().to_owned(), mat_idx));
                            next_channel
                        });
                    channel
                } else {
                    0
                }
            } else {
                0
            };
            if color.is_some() || material_channel > 0 {
                face_styles.insert(
                    face.id.as_str().to_owned(),
                    FaceStyle {
                        color,
                        material_channel,
                    },
                );
            }
        }

        if !face_channels.is_empty() {
            let channels = face_channels
                .iter()
                .enumerate()
                .map(|(idx, (_, mat_idx))| {
                    let ch =
                        super::native_i32_count(idx + 1, "face material channel overflow".into())?;
                    Ok((self.materials[*mat_idx].id, ch))
                })
                .collect::<Result<Vec<([u8; 16], i32)>, CodecError>>()?;

            // Reuse existing parent material only if it has no conflicting channels yet;
            // otherwise create a dedicated parent material for this Brep so other objects
            // sharing the base material do not inherit unrelated face channels.
            let parent_idx = match style.material_index {
                Some(idx) => {
                    let pos = usize::try_from(idx)
                        .map_err(|_| CodecError::Malformed("negative material index".into()))?;
                    if self.materials[pos].channels.is_empty()
                        || self.materials[pos].channels == channels
                    {
                        self.materials[pos].channels = channels;
                        idx
                    } else {
                        let new_pos = self.materials.len();
                        let new_idx = super::native_i32_count(
                            new_pos,
                            "material count exceeds the Rhino archive index range".into(),
                        )?;
                        let mut cloned = self.materials[pos].clone();
                        cloned.index = new_idx;
                        cloned.id = super::object_uuid(&format!("material:{scope_id}:channels"));
                        cloned.channels = channels;
                        self.materials.push(cloned);
                        new_idx
                    }
                }
                None => {
                    let new_pos = self.materials.len();
                    let new_idx = super::native_i32_count(
                        new_pos,
                        "material count exceeds the Rhino archive index range".into(),
                    )?;
                    let diffuse = if let Some(c) = own_color {
                        [
                            super::unit_color_channel(c.r())?,
                            super::unit_color_channel(c.g())?,
                            super::unit_color_channel(c.b())?,
                            0,
                        ]
                    } else {
                        [255, 255, 255, 0]
                    };
                    self.materials.push(MaterialSpec {
                        id: super::object_uuid(&format!("material:{scope_id}:channels")),
                        index: new_idx,
                        name: String::new(),
                        diffuse,
                        transparency: own_color.map_or(0.0, |c| 1.0 - c.a()),
                        index_of_refraction: 1.0,
                        reflectivity: 0.0,
                        shine: 0.0,
                        channels,
                        pbr: None,
                    });
                    new_idx
                }
            };
            style.material_index = Some(parent_idx);
        }

        Ok((style, face_styles))
    }

    pub(super) fn encode_records(
        &self,
        archive_version: RhinoArchiveVersion,
    ) -> Result<Vec<Vec<u8>>, CodecError> {
        self.materials
            .iter()
            .map(|mat| encode_material_record(mat, archive_version))
            .collect()
    }

    pub(super) fn into_losses(self, ir: &CadIr) -> Vec<LossNote> {
        let mut losses = Vec::new();
        losses.extend(RhinoLossCode::WriterAttributesOmitted.listed(
            "writes these material names up to their first NUL character, which ends a 3DM name",
            self.cut_names,
        ));
        for (id, reason) in self.reduced_appearances {
            losses.push(RhinoLossCode::WriterValueOmitted.note(format!(
                "appearance {id} is written as a 3DM material without {reason}"
            )));
        }
        for (id, reason) in self.omitted_bindings {
            losses.push(
                RhinoLossCode::WriterRecordOmitted
                    .note(format!("appearance binding {id} is not written: {reason}")),
            );
        }
        if !self.conflicting_bindings.is_empty() {
            losses.extend(RhinoLossCode::WriterValueOmitted.listed(
                "omits conflicting appearance bindings on entities that already hold an earlier binding",
                self.conflicting_bindings,
            ));
        }
        // Any direct/definition binding whose target entity was never written.
        let mut unapplied = Vec::new();
        for binding in &ir.model.appearance_bindings {
            let id = binding.id.as_str();
            if self.applied_bindings.contains(id) {
                continue;
            }
            let already_reported = match &binding.target.entity {
                AppearanceTarget::Definition(def_id) => self
                    .definition_bindings
                    .get(def_id.as_str())
                    .is_none_or(|kept| kept.binding_id != &binding.id),
                AppearanceTarget::Body(b) => self
                    .direct_bindings
                    .get(&TargetKey::Body(b.as_str().to_owned()))
                    .is_none_or(|kept| kept.binding_id != &binding.id),
                AppearanceTarget::Face(f) => self
                    .direct_bindings
                    .get(&TargetKey::Face(f.as_str().to_owned()))
                    .is_none_or(|kept| kept.binding_id != &binding.id),
                AppearanceTarget::Occurrence(o) => self
                    .direct_bindings
                    .get(&TargetKey::Occurrence(o.as_str().to_owned()))
                    .is_none_or(|kept| kept.binding_id != &binding.id),
                AppearanceTarget::Tessellation(t) => self
                    .direct_bindings
                    .get(&TargetKey::Tessellation(t.as_str().to_owned()))
                    .is_none_or(|kept| kept.binding_id != &binding.id),
                AppearanceTarget::Curve(c) => self
                    .direct_bindings
                    .get(&TargetKey::Curve(c.as_str().to_owned()))
                    .is_none_or(|kept| kept.binding_id != &binding.id),
                AppearanceTarget::Surface(s) => self
                    .direct_bindings
                    .get(&TargetKey::Surface(s.as_str().to_owned()))
                    .is_none_or(|kept| kept.binding_id != &binding.id),
                AppearanceTarget::Point(p) => self
                    .direct_bindings
                    .get(&TargetKey::Point(p.as_str().to_owned()))
                    .is_none_or(|kept| kept.binding_id != &binding.id),
                _ => true,
            };
            if !already_reported {
                unapplied.push(id.to_owned());
            }
        }
        losses.extend(RhinoLossCode::WriterRecordOmitted.listed(
            "these appearance bindings target entities that were not written and are omitted",
            unapplied,
        ));
        losses
    }
}

/// Encodes per-face colors into the `ON_BrepFaceArray` minor-2 tail.
pub(super) fn encode_face_colors(
    faces: &[&Face],
    face_styles: &HashMap<String, FaceStyle>,
) -> Result<Option<Vec<u8>>, CodecError> {
    let resolved: Vec<Option<Color>> = faces
        .iter()
        .map(|face| {
            face_styles
                .get(face.id.as_str())
                .and_then(|s| s.color)
                .or(face.color)
        })
        .collect();
    if resolved.iter().all(Option::is_none) {
        return Ok(None);
    }
    let mut bytes = Vec::with_capacity(resolved.len() * 4);
    for color in resolved {
        if let Some(c) = color {
            bytes.extend([
                super::unit_color_channel(c.r())?,
                super::unit_color_channel(c.g())?,
                super::unit_color_channel(c.b())?,
                super::unit_color_channel(1.0 - c.a())?,
            ]);
        } else {
            bytes.extend(ON_UNSET_COLOR);
        }
    }
    Ok(Some(bytes))
}

fn prop(appearance: &Appearance, keys: &[&str]) -> Option<f64> {
    keys.iter().find_map(|key| {
        appearance
            .properties
            .iter()
            .find(|(k, _)| k.as_str() == *key)
            .map(|(_, v)| v.get())
    })
}

const KNOWN_PBR_KEYS: &[&str] = &[
    "subsurface",
    "metallic",
    "specular",
    "specular_tint",
    "roughness",
    "anisotropic",
    "anisotropic_rotation",
    "sheen",
    "sheen_tint",
    "clearcoat",
    "clearcoat_roughness",
    "opacity_ior",
    "ior",
    "opacity",
    "geometry_opacity",
    "opacity_roughness",
];

const KNOWN_BASIC_KEYS: &[&str] = &[
    "transparency",
    "index_of_refraction",
    "reflectivity",
    "shine",
];

fn f32_channel(value: f64) -> Result<f32, CodecError> {
    cadmpeg_core::convert::f32_from_f64(value)
        .ok_or_else(|| CodecError::Malformed("PBR material property exceeds f32 range".into()))
}

fn build_material_spec(
    appearance: &Appearance,
    index: i32,
    name: &str,
) -> Result<(MaterialSpec, Option<String>), CodecError> {
    let diffuse = if let Some(c) = appearance.base_color {
        [
            super::unit_color_channel(c.r())?,
            super::unit_color_channel(c.g())?,
            super::unit_color_channel(c.b())?,
            0,
        ]
    } else {
        [255, 255, 255, 0]
    };
    let transparency = appearance
        .base_color
        .map(|c| (1.0 - c.a()).clamp(0.0, 1.0))
        .or_else(|| prop(appearance, &["transparency"]).map(|v| v.clamp(0.0, 1.0)))
        .or_else(|| {
            prop(appearance, &["opacity", "geometry_opacity"]).map(|v| (1.0 - v).clamp(0.0, 1.0))
        })
        .unwrap_or(0.0);
    let index_of_refraction =
        prop(appearance, &["index_of_refraction", "ior", "opacity_ior"]).unwrap_or(1.0);
    let reflectivity = prop(appearance, &["reflectivity"]).unwrap_or(0.0);
    let shine = prop(appearance, &["shine"]).unwrap_or(0.0);

    let has_pbr = appearance
        .properties
        .keys()
        .any(|k| KNOWN_PBR_KEYS.contains(&k.as_str()));
    let pbr = if has_pbr {
        let base_color = if let Some(c) = appearance.base_color {
            [
                f32_channel(c.r())?,
                f32_channel(c.g())?,
                f32_channel(c.b())?,
                1.0_f32,
            ]
        } else {
            [PBR_UNSET_F32; 4]
        };
        let alpha = appearance
            .base_color
            .map(Color::a)
            .or_else(|| prop(appearance, &["opacity", "geometry_opacity"]))
            .unwrap_or(1.0);
        Some(PbrSpec {
            base_color,
            subsurface: prop(appearance, &["subsurface"]).unwrap_or(0.0),
            metallic: prop(appearance, &["metallic"]).unwrap_or(0.0),
            specular: prop(appearance, &["specular"]).unwrap_or(0.5),
            specular_tint: prop(appearance, &["specular_tint"]).unwrap_or(0.0),
            roughness: prop(appearance, &["roughness"]).unwrap_or(1.0),
            anisotropic: prop(appearance, &["anisotropic"]).unwrap_or(0.0),
            anisotropic_rotation: prop(appearance, &["anisotropic_rotation"]).unwrap_or(0.0),
            sheen: prop(appearance, &["sheen"]).unwrap_or(0.0),
            sheen_tint: prop(appearance, &["sheen_tint"]).unwrap_or(0.0),
            clearcoat: prop(appearance, &["clearcoat"]).unwrap_or(0.0),
            clearcoat_roughness: prop(appearance, &["clearcoat_roughness"]).unwrap_or(0.0),
            opacity_ior: prop(appearance, &["opacity_ior", "ior", "index_of_refraction"])
                .unwrap_or(1.52),
            opacity: prop(appearance, &["opacity", "geometry_opacity"]).unwrap_or(1.0),
            opacity_roughness: prop(appearance, &["opacity_roughness"]).unwrap_or(0.0),
            alpha,
        })
    } else {
        None
    };

    let mut omitted = Vec::new();
    if !appearance.textures.is_empty() {
        omitted.push(format!("{} texture(s)", appearance.textures.len()));
    }
    let unknown_props: Vec<&str> = appearance
        .properties
        .keys()
        .map(cadmpeg_core::text::NonBlankString::as_str)
        .filter(|k| !KNOWN_PBR_KEYS.contains(k) && !KNOWN_BASIC_KEYS.contains(k))
        .collect();
    if !unknown_props.is_empty() {
        omitted.push(format!("properties [{}]", unknown_props.join(", ")));
    }
    let reduced = (!omitted.is_empty()).then(|| omitted.join(" and "));

    Ok((
        MaterialSpec {
            id: super::object_uuid(&format!("material:{}", appearance.id)),
            index,
            name: name.to_owned(),
            diffuse,
            transparency,
            index_of_refraction,
            reflectivity,
            shine,
            channels: Vec::new(),
            pbr,
        },
        reduced,
    ))
}

pub(super) fn model_component_attributes(
    id: [u8; 16],
    index: Option<i32>,
    name: &str,
) -> Result<Vec<u8>, CodecError> {
    let mut payload = 1_i32.to_le_bytes().to_vec();
    payload.extend(0_i32.to_le_bytes());
    payload.push(0); // serial status: absent
    payload.push(1); // uuid status: present
    payload.extend(id);
    payload.push(0); // component type status: absent
    if let Some(index) = index {
        payload.push(1);
        payload.extend(index.to_le_bytes());
    } else {
        payload.push(0);
    }
    payload.push(1);
    payload.extend(super::utf16(name)?);
    super::crc_chunk(TCODE_MODEL_ATTRIBUTES, &payload)
}

fn encode_material_record(
    mat: &MaterialSpec,
    archive_version: RhinoArchiveVersion,
) -> Result<Vec<u8>, CodecError> {
    let textures = super::crc_chunk(
        TCODE_ANONYMOUS,
        &[
            1_i32.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
            0_i32.to_le_bytes().as_slice(),
        ]
        .concat(),
    )?;

    let mut direct_tail = Vec::new();
    direct_tail.extend(
        super::native_i32_count(
            mat.channels.len(),
            "material channel count exceeds native i32".into(),
        )?
        .to_le_bytes(),
    );
    for (uuid, channel) in &mat.channels {
        direct_tail.extend(uuid);
        direct_tail.extend(channel.to_le_bytes());
    }
    direct_tail.extend([0_u8, 0]); // shareable, disable_lighting
    direct_tail.push(0); // fresnel_reflections
    direct_tail.extend(0.0_f64.to_le_bytes());
    direct_tail.extend(0.0_f64.to_le_bytes());
    direct_tail.extend(mat.index_of_refraction.to_le_bytes());
    direct_tail.extend([0_u8; 16]); // rdk_instance_uuid
    direct_tail.push(0); // diffuse_texture_alpha_transparency

    let mut common = [0_u8; 16].to_vec(); // plugin_uuid
    common.extend([0_u8, 0, 0, 0]); // ambient
    common.extend(mat.diffuse); // diffuse
    common.extend([0_u8, 0, 0, 0]); // emission
    common.extend([255_u8, 255, 255, 0]); // specular
    common.extend([255_u8, 255, 255, 0]); // reflection
    common.extend([255_u8, 255, 255, 0]); // transparent
    common.extend(mat.index_of_refraction.to_le_bytes());
    common.extend(mat.reflectivity.to_le_bytes());
    common.extend(mat.shine.to_le_bytes());
    common.extend(mat.transparency.to_le_bytes());

    let (class_data, class_direct) = if archive_version == RhinoArchiveVersion::V5 {
        let mut inner = 1_i32.to_le_bytes().to_vec();
        inner.extend(6_i32.to_le_bytes());
        inner.extend(mat.id);
        inner.extend(mat.index.to_le_bytes());
        inner.extend(super::utf16(&mat.name)?);
        inner.extend(&common);
        let mut direct = inner.clone();
        inner.extend(&textures);
        let lib = super::utf16("")?;
        inner.extend(&lib);
        direct.extend(&lib);
        inner.extend(&direct_tail);
        direct.extend(&direct_tail);
        let anon = super::crc_chunk_with_direct(TCODE_ANONYMOUS, &inner, &direct)?;
        let mut data = vec![0x20];
        data.extend(anon);
        (data, vec![0x20])
    } else {
        let mut outer = 1_i32.to_le_bytes().to_vec();
        outer.extend(0_i32.to_le_bytes());
        let mut direct = outer.clone();
        outer.extend(model_component_attributes(
            mat.id,
            Some(mat.index),
            &mat.name,
        )?);
        outer.extend(&common);
        direct.extend(&common);
        outer.extend(&textures);
        outer.extend(&direct_tail);
        direct.extend(&direct_tail);
        let anon = super::crc_chunk_with_direct(TCODE_ANONYMOUS, &outer, &direct)?;
        (anon, Vec::new())
    };

    let userdata = if let Some(pbr) = &mat.pbr {
        encode_pbr_userdata(pbr, archive_version)?
    } else {
        Vec::new()
    };

    let wrapper = super::class_wrapper_parts(
        crate::presentation::MATERIAL.to_wire(),
        &class_data,
        Some(&class_direct),
        &userdata,
    )?;
    super::zero_crc_chunk(TCODE_MATERIAL_RECORD, &wrapper)
}

fn encode_pbr_userdata(
    pbr: &PbrSpec,
    archive_version: RhinoArchiveVersion,
) -> Result<Vec<u8>, CodecError> {
    let mut inner = 1_i32.to_le_bytes().to_vec();
    inner.extend(2_i32.to_le_bytes());
    for component in pbr.base_color {
        inner.extend(component.to_le_bytes());
    }
    inner.extend(0_i32.to_le_bytes()); // brdf: GGX
    inner.extend(pbr.subsurface.to_le_bytes());
    for component in [1.0_f32, 1.0, 1.0, 1.0] {
        inner.extend(component.to_le_bytes());
    }
    inner.extend(0.0_f64.to_le_bytes()); // subsurface_scattering_radius
    inner.extend(pbr.metallic.to_le_bytes());
    inner.extend(pbr.specular.to_le_bytes());
    inner.extend(pbr.specular_tint.to_le_bytes());
    inner.extend(pbr.roughness.to_le_bytes());
    inner.extend(pbr.anisotropic.to_le_bytes());
    inner.extend(pbr.anisotropic_rotation.to_le_bytes());
    inner.extend(pbr.sheen.to_le_bytes());
    inner.extend(pbr.sheen_tint.to_le_bytes());
    inner.extend(pbr.clearcoat.to_le_bytes());
    inner.extend(pbr.clearcoat_roughness.to_le_bytes());
    inner.extend(pbr.opacity_ior.to_le_bytes());
    inner.extend(pbr.opacity.to_le_bytes());
    inner.extend(pbr.opacity_roughness.to_le_bytes());
    for component in [0.0_f32; 4] {
        inner.extend(component.to_le_bytes());
    }
    inner.extend(pbr.alpha.to_le_bytes());
    let inner_chunk = super::crc_chunk(TCODE_ANONYMOUS, &inner)?;
    let payload_chunk = super::crc_chunk(TCODE_ANONYMOUS, &inner_chunk)?;

    let pbr_uuid = crate::presentation::PHYSICALLY_BASED_MATERIAL_USERDATA.to_wire();
    let app_uuid = crate::presentation::OPENNURBS6_APPLICATION.to_wire();
    let mut header_body = Vec::new();
    header_body.extend(pbr_uuid);
    header_body.extend(pbr_uuid);
    header_body.extend(1_i32.to_le_bytes()); // copy_count
    for index in 0..16 {
        let value: f64 = if index % 5 == 0 { 1.0 } else { 0.0 };
        header_body.extend(value.to_le_bytes());
    }
    header_body.extend(app_uuid);
    header_body.push(0); // last_saved_as_goo
    let archive_i32 = i32::try_from(archive_version.value()).unwrap_or(80);
    header_body.extend(archive_i32.to_le_bytes());
    let writer_i32 = i32::try_from(super::OPENNURBS_WRITER_VERSION).unwrap_or(0);
    header_body.extend(writer_i32.to_le_bytes());
    let header_chunk = super::crc_chunk(TCODE_CLASS_USERDATA_HEADER, &header_body)?;

    let mut body = vec![CLASS_USERDATA_VERSION];
    body.extend(&header_chunk);
    body.extend(&payload_chunk);
    super::crc_chunk_with_direct(TCODE_CLASS_USERDATA, &body, &[CLASS_USERDATA_VERSION])
}
