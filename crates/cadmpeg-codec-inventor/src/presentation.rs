// SPDX-License-Identifier: Apache-2.0
//! Typed `PmApp` document-default and rendering-style records.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId, FaceId, IdentityKey};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;

use crate::pmdc::{PmDcPairedReferenceList, PmDcReference};
use crate::reader::Cursor;
use crate::record_identity::{push_parsed, push_record, Located, RecordIdentity};
use crate::record_issue::{RecordIssue, RecordIssueFamily};
use crate::rse::{RecordReferenceTargets, RseInventory, SegmentKind};
use crate::unresolved::count_unresolved;

pub(crate) const DEFAULT_STYLE_TYPE: [u8; 16] = [
    0xcd, 0xec, 0xfb, 0x11, 0xd1, 0x11, 0x6b, 0x25, 0x00, 0x08, 0xeb, 0xbb, 0x21, 0xed, 0xdc, 0x09,
];
pub(crate) const RENDERING_STYLE_TYPE: [u8; 16] = [
    0x6f, 0xd8, 0x59, 0x67, 0xd2, 0x11, 0x38, 0x78, 0x60, 0x00, 0x94, 0xb7, 0x0b, 0x02, 0xec, 0xb0,
];
pub(crate) const GRAPHICS_FACE_TYPE: [u8; 16] = [
    0xa3, 0xe9, 0x94, 0x51, 0xd2, 0x11, 0x9b, 0x28, 0x60, 0x00, 0x6a, 0xb7, 0x2c, 0x39, 0xcd, 0xb0,
];
pub(crate) const GRAPHICS_STYLE_COLLECTION_TYPE: [u8; 16] = [
    0x07, 0x86, 0xeb, 0x48, 0xd2, 0x11, 0x0c, 0x07, 0x60, 0x00, 0xf9, 0x9a, 0xc5, 0x36, 0x1a, 0xb0,
];
pub(crate) const GRAPHICS_PRIMARY_COLOR_STYLE_TYPE: [u8; 16] = [
    0x0f, 0x56, 0x48, 0xaf, 0xd4, 0x11, 0xc7, 0x8d, 0x10, 0x00, 0xd5, 0x8d, 0xc0, 0x4a, 0x0a, 0xb5,
];
const GRAPHICS_OVERLAY_WRAPPER_TYPE: [u8; 16] = [
    0xd9, 0x8f, 0x4d, 0x82, 0xd4, 0x11, 0x67, 0x80, 0x10, 0x00, 0xd1, 0x8d, 0xc0, 0x4a, 0x0a, 0xb5,
];
const GRAPHICS_THREAD_TEXTURE_TYPE: [u8; 16] = [
    0x6d, 0xf8, 0x33, 0x73, 0xd4, 0x11, 0xc3, 0x7d, 0x10, 0x00, 0xd1, 0x8d, 0xc0, 0x4a, 0x0a, 0xb5,
];
const GRAPHICS_OVERLAY_MATERIAL_TYPE: [u8; 16] = [
    0x08, 0x86, 0xeb, 0x48, 0xd2, 0x11, 0x0c, 0x07, 0x60, 0x00, 0xf9, 0x9a, 0xc5, 0x36, 0x1a, 0xb0,
];
const GRAPHICS_OVERLAY_FRAME_TYPE: [u8; 16] = [
    0xae, 0xf6, 0x2b, 0xb3, 0xd2, 0x11, 0xf4, 0x09, 0x60, 0x00, 0xf9, 0x9a, 0xc5, 0x36, 0x1a, 0xb0,
];
const GRAPHICS_OVERLAY_FLAG_TYPE: [u8; 16] = [
    0xa5, 0xf6, 0x2b, 0xb3, 0xd2, 0x11, 0xf4, 0x09, 0x60, 0x00, 0xf9, 0x9a, 0xc5, 0x36, 0x1a, 0xb0,
];

const THREAD_OVERLAY_HEADER_VERSION: u32 = 100;
const THREAD_TEXTURE_RESOURCE_ID: u32 = 43_001;
const THREAD_TEXTURE_STYLE_TAG: u32 = 0x7bdc_8420;

#[derive(Debug, Default)]
pub(crate) struct PresentationInventory<'a> {
    pub(crate) default_styles: Vec<Located<PmAppDefaultStyle<'a>>>,
    pub(crate) rendering_styles: Vec<Located<PmAppRenderingStyle<'a>>>,
    pub(crate) graphics_faces: Vec<Located<PmGraphicsFace>>,
    pub(crate) graphics_style_collections: Vec<Located<PmGraphicsStyleCollection>>,
    pub(crate) graphics_primary_color_styles: Vec<Located<PmGraphicsPrimaryColorStyle>>,
    pub(crate) graphics_thread_overlays: Vec<Located<PmGraphicsThreadOverlay>>,
    pub(crate) issues: Vec<RecordIssue>,
    pub(crate) reference_targets: RecordReferenceTargets,
}

/// A validated `PmGraphics` cosmetic-thread overlay wrapper (`d98f4d82...`)
/// whose empty primary style collection establishes that the face carries no
/// primary-color override.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PmGraphicsThreadOverlay;

#[derive(Debug)]
pub(crate) struct PmGraphicsPrimaryColorStyle {
    pub(crate) segment_version_major: u8,
    pub(crate) header_value: u32,
    pub(crate) controls: [u16; 7],
    pub(crate) color_header: [u8; 2],
    pub(crate) colors: [[cadmpeg_ir::scalar::FiniteBinary32; 4]; 4],
    pub(crate) color_tail: [u16; 2],
    pub(crate) state: u8,
    pub(crate) values: [u16; 2],
    pub(crate) terminal_state: u8,
}

#[derive(Debug)]
pub(crate) struct PmGraphicsStyleCollection {
    pub(crate) segment_version_major: u8,
    pub(crate) style_references: PmDcPairedReferenceList<[u32; 2]>,
}

#[derive(Debug)]
pub(crate) struct PmGraphicsFace {
    pub(crate) segment_version_major: u8,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) flags: u32,
    pub(crate) styles: PmDcReference,
    pub(crate) surface: PmDcReference,
    pub(crate) parent: PmDcReference,
    pub(crate) state: u32,
    pub(crate) edge_references: PmDcPairedReferenceList<[u32; 2]>,
    pub(crate) visibility_state: u8,
    pub(crate) bounds: [FiniteReal; 6],
    pub(crate) key: u32,
    pub(crate) values: [u32; 2],
}

#[derive(Debug)]
pub(crate) struct PmAppDefaultStyle<'a> {
    pub(crate) segment_version_major: u8,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) material_reference: u32,
    pub(crate) rendering_style_reference: u32,
    pub(crate) related_references: [u32; 7],
    pub(crate) state: u8,
    pub(crate) terminal_reference: u32,
    pub(crate) suffix: View<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct RenderingStyleCore {
    pub(crate) segment_version_major: u8,
    pub(crate) header_value: u32,
    pub(crate) header_id: u16,
    pub(crate) state: u8,
    pub(crate) flags: u16,
    pub(crate) values: [u16; 2],
    pub(crate) default_state: u32,
    pub(crate) value: u32,
    pub(crate) name_reference: u32,
    pub(crate) name: String,
    pub(crate) comment: String,
    pub(crate) long_name: String,
}

#[derive(Debug)]
pub(crate) struct PmAppRenderingStyle<'a> {
    pub(crate) core: RenderingStyleCore,
    pub(crate) extension: Option<RenderingStyleExtension>,
    pub(crate) colors: Option<[[cadmpeg_ir::scalar::FiniteBinary32; 4]; 4]>,
    pub(crate) suffix: View<'a>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenderingStyleExtension {
    pub(crate) style_state: u16,
    pub(crate) style_label: String,
    pub(crate) asset_guid: String,
    pub(crate) material_id: String,
    pub(crate) asset_library_id: String,
    pub(crate) style_values: [u16; 2],
    pub(crate) guid: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum UnresolvedCause {
    GraphicsFace,
    FaceKey,
    StyleCollection,
    ColorStyle,
    Color,
}

impl UnresolvedCause {
    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::GraphicsFace => "graphics face key is ambiguous",
            Self::FaceKey => "model face key is ambiguous",
            Self::StyleCollection => "style collection is missing or ambiguous",
            Self::ColorStyle => "primary color style is missing or ambiguous",
            Self::Color => "primary color is invalid",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefaultUnresolvedCause {
    MultipleDefaultStyles,
    RenderingStyleMissing,
    CatalogJoinAmbiguous,
    FallbackColorsAbsent,
    ColorInvalid,
}

impl DefaultUnresolvedCause {
    pub(crate) fn description(self) -> &'static str {
        match self {
            Self::MultipleDefaultStyles => "multiple default-style records are present",
            Self::RenderingStyleMissing => "rendering style reference is missing or ambiguous",
            Self::CatalogJoinAmbiguous => "catalog appearance join is ambiguous",
            Self::FallbackColorsAbsent => "fallback style colors are absent",
            Self::ColorInvalid => "primary diffuse color is invalid",
        }
    }
}

pub(crate) struct PresentationProjection {
    pub(crate) appearances: Vec<Appearance>,
    pub(crate) bindings: Vec<AppearanceBinding>,
    pub(crate) unresolved_default: Option<DefaultUnresolvedCause>,
    pub(crate) face_color_appearances: usize,
    pub(crate) additional_style_bindings: usize,
    /// Styles whose color states an alpha outside 0 to 1 and is read as opaque.
    pub(crate) refused_alphas: usize,
    pub(crate) unresolved_face_overrides: BTreeMap<UnresolvedCause, NonZeroUsize>,
}

pub(crate) fn project_bindings(
    ctx: &DecodeContext<'_>,
    inventory: &PresentationInventory<'_>,
    appearances: &[Appearance],
    bodies: &[BodyId],
    face_keys: &std::collections::HashMap<FaceId, u64>,
) -> Result<PresentationProjection, CodecError> {
    let mut projection = project_default_bindings(ctx, inventory, appearances, bodies)?;
    project_face_bindings(ctx, inventory, face_keys, &mut projection)?;
    Ok(projection)
}

pub(crate) fn default_style_id(identity: &RecordIdentity) -> String {
    format!(
        "inventor:presentation:default-style#{}-{}",
        identity.segment_token, identity.record_ordinal
    )
}

pub(crate) fn graphics_face_id(identity: &RecordIdentity) -> String {
    format!(
        "inventor:presentation:graphics-face#{}-{}",
        identity.segment_token, identity.record_ordinal
    )
}

fn project_default_bindings(
    ctx: &DecodeContext<'_>,
    inventory: &PresentationInventory<'_>,
    appearances: &[Appearance],
    bodies: &[BodyId],
) -> Result<PresentationProjection, CodecError> {
    let [default] = inventory.default_styles.as_slice() else {
        return Ok(PresentationProjection {
            appearances: Vec::new(),
            bindings: Vec::new(),
            face_color_appearances: 0,
            additional_style_bindings: 0,
            refused_alphas: 0,
            unresolved_default: (!inventory.default_styles.is_empty())
                .then_some(DefaultUnresolvedCause::MultipleDefaultStyles),
            unresolved_face_overrides: BTreeMap::new(),
        });
    };
    let selected = inventory
        .reference_targets
        .resolve(
            default.identity.segment_token.as_str(),
            default.rendering_style_reference,
        )
        .map_or_else(Vec::new, |ordinal| {
            inventory
                .rendering_styles
                .iter()
                .filter(|style| {
                    style.identity.segment_token == default.identity.segment_token
                        && style.identity.record_ordinal == ordinal
                })
                .collect::<Vec<_>>()
        });
    let [style] = selected.as_slice() else {
        return Ok(PresentationProjection {
            appearances: Vec::new(),
            bindings: Vec::new(),
            face_color_appearances: 0,
            additional_style_bindings: 0,
            refused_alphas: 0,
            unresolved_default: Some(DefaultUnresolvedCause::RenderingStyleMissing),
            unresolved_face_overrides: BTreeMap::new(),
        });
    };
    let extension = style.extension.as_ref();
    let asset_guid = extension
        .map(|extension| extension.asset_guid.as_str())
        .filter(|value| !value.is_empty());
    let library_id = extension.map(|extension| extension.asset_library_id.as_str());
    let matches = match asset_guid {
        Some(asset_guid) => appearances
            .iter()
            .filter(|appearance| {
                appearance
                    .asset_guid
                    .as_deref()
                    .is_some_and(|value| value.eq_ignore_ascii_case(asset_guid))
            })
            .filter(|appearance| match library_id {
                Some(value) if !value.is_empty() => appearance
                    .library_id
                    .as_deref()
                    .is_some_and(|library| library.eq_ignore_ascii_case(value)),
                _ => true,
            })
            .collect::<Vec<_>>(),
        None => Vec::new(),
    };
    let mut projection = PresentationProjection {
        appearances: Vec::new(),
        bindings: Vec::new(),
        face_color_appearances: 0,
        additional_style_bindings: 0,
        refused_alphas: 0,
        unresolved_default: None,
        unresolved_face_overrides: BTreeMap::new(),
    };
    let appearance = match matches.as_slice() {
        [only] => only.id.clone(),
        [] => {
            let Some(colors) = style.colors else {
                projection.unresolved_default = Some(DefaultUnresolvedCause::FallbackColorsAbsent);
                return Ok(projection);
            };
            let [r, g, b, a] = colors[1].map(cadmpeg_ir::scalar::FiniteBinary32::get);
            let Some((color, alpha_refused)) =
                Color::with_alpha_or_opaque(f64::from(r), f64::from(g), f64::from(b), f64::from(a))
            else {
                projection.unresolved_default = Some(DefaultUnresolvedCause::ColorInvalid);
                return Ok(projection);
            };
            projection.refused_alphas = usize::from(alpha_refused);
            ctx.charge_entities(1, "project Inventor default appearance")?;
            let id = AppearanceId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "presentation", "default-color"),
                style.identity.key()?,
            );
            projection.appearances.push(Appearance {
                name: Some(style.core.name.clone()),
                ..Appearance::of_color(id.clone(), "InventorRenderingStyle", color)
            });
            id
        }
        _ => {
            projection.unresolved_default = Some(DefaultUnresolvedCause::CatalogJoinAmbiguous);
            return Ok(projection);
        }
    };
    let mut bindings = Vec::new();
    for body in bodies {
        ctx.charge_entities(1, "project Inventor default appearance binding")?;
        bindings.push(AppearanceBinding {
            native_ref: native_record_id(default_style_id(&default.identity)),
            ..AppearanceBinding::new(
                AppearanceBindingId::compose(
                    &cadmpeg_ir::identity_namespace!("inventor", "presentation", "body-default"),
                    short_digest_key(body.as_str().as_bytes()),
                ),
                AppearanceTarget::Body(body.clone()),
                appearance.clone(),
            )
        });
    }
    projection.bindings = bindings;
    Ok(projection)
}

/// The graphics face that displays the face of one key: the only record, or
/// the only one with a surface when every other is its unstyled outline.
fn displayed_face<'r>(
    records: &[&'r Located<PmGraphicsFace>],
) -> Option<&'r Located<PmGraphicsFace>> {
    if let [only] = records {
        return Some(only);
    }
    let (surfaced, outlines): (Vec<_>, Vec<_>) = records
        .iter()
        .copied()
        .partition(|face| face.surface.index() != 0);
    let [displayed] = surfaced[..] else {
        return None;
    };
    outlines
        .iter()
        .all(|outline| outline.styles.index() == 0 && outline.bounds == displayed.bounds)
        .then_some(displayed)
}

fn project_face_bindings(
    ctx: &DecodeContext<'_>,
    inventory: &PresentationInventory<'_>,
    face_keys: &std::collections::HashMap<FaceId, u64>,
    projection: &mut PresentationProjection,
) -> Result<(), CodecError> {
    if face_keys.is_empty() {
        return Ok(());
    }
    let unique_keys = cadmpeg_core::decode::unique_keys(face_keys.values().copied());
    let mut appearance_ids = std::collections::HashMap::<(&str, u32), AppearanceId>::new();
    let mut ordered_face_keys = face_keys.iter().collect::<Vec<_>>();
    ordered_face_keys.sort_unstable_by_key(|(left, _)| *left);
    let mut graphics_faces = std::collections::HashMap::<u64, Vec<&Located<PmGraphicsFace>>>::new();
    for face in &inventory.graphics_faces {
        graphics_faces
            .entry(u64::from(face.key))
            .or_default()
            .push(face);
    }
    let collections = crate::record_identity::record_index(&inventory.graphics_style_collections);
    let mut styles = std::collections::HashMap::new();
    for style in &inventory.graphics_primary_color_styles {
        styles
            .entry((
                style.identity.segment_token.as_str(),
                style.identity.record_ordinal,
            ))
            .or_insert_with(Vec::new)
            .push(style);
    }
    let thread_overlays = crate::record_identity::record_index(&inventory.graphics_thread_overlays);
    for (face_id, key) in ordered_face_keys {
        let Some(records) = graphics_faces.get(key) else {
            continue;
        };
        let Some(graphics_face) = displayed_face(records) else {
            if records.iter().any(|face| face.styles.index() != 0) {
                count_unresolved(
                    &mut projection.unresolved_face_overrides,
                    UnresolvedCause::GraphicsFace,
                )?;
            }
            continue;
        };
        if graphics_face.styles.index() == 0 {
            continue;
        }
        let collection_ordinal = inventory.reference_targets.resolve(
            graphics_face.identity.segment_token.as_str(),
            graphics_face.styles.index(),
        );
        if !unique_keys.contains(key) {
            count_unresolved(
                &mut projection.unresolved_face_overrides,
                UnresolvedCause::FaceKey,
            )?;
            continue;
        }
        let Some(collection) = collection_ordinal.and_then(|ordinal| {
            collections
                .get(&(graphics_face.identity.segment_token.as_str(), ordinal))
                .copied()
                .flatten()
        }) else {
            count_unresolved(
                &mut projection.unresolved_face_overrides,
                UnresolvedCause::StyleCollection,
            )?;
            continue;
        };
        if collection.style_references.references().is_empty() {
            continue;
        }
        if let [only_ref] = collection.style_references.references() {
            if let Some(ordinal) = inventory
                .reference_targets
                .resolve(collection.identity.segment_token.as_str(), only_ref.index())
            {
                if thread_overlays
                    .get(&(collection.identity.segment_token.as_str(), ordinal))
                    .and_then(|entry| entry.as_ref())
                    .is_some()
                {
                    continue;
                }
            }
        }
        let mut color_styles = Vec::new();
        let mut additional_styles = false;
        for ordinal in collection
            .style_references
            .references()
            .iter()
            .filter_map(|reference| {
                inventory.reference_targets.resolve(
                    collection.identity.segment_token.as_str(),
                    reference.index(),
                )
            })
        {
            if let Some(found) = styles.get(&(collection.identity.segment_token.as_str(), ordinal))
            {
                color_styles.extend(found.iter().copied());
                if color_styles.len() > 1 {
                    break;
                }
            } else {
                additional_styles = true;
            }
        }
        if color_styles.len() != 1 {
            count_unresolved(
                &mut projection.unresolved_face_overrides,
                UnresolvedCause::ColorStyle,
            )?;
            continue;
        }
        let style = color_styles[0];
        let [r, g, b, a] = style.colors[1].map(cadmpeg_ir::scalar::FiniteBinary32::get);
        let Some((color, alpha_refused)) =
            Color::with_alpha_or_opaque(f64::from(r), f64::from(g), f64::from(b), f64::from(a))
        else {
            count_unresolved(
                &mut projection.unresolved_face_overrides,
                UnresolvedCause::Color,
            )?;
            continue;
        };
        let appearance_key = (
            style.identity.segment_token.as_str(),
            style.identity.record_ordinal,
        );
        let appearance_id = if let Some(id) = appearance_ids.get(&appearance_key) {
            id.clone()
        } else {
            ctx.charge_entities(1, "project Inventor face appearance")?;
            let id = AppearanceId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "presentation", "face-color"),
                style.identity.key()?,
            );
            projection.refused_alphas = projection
                .refused_alphas
                .checked_add(usize::from(alpha_refused))
                .ok_or_else(|| CodecError::malformed("Inventor refused alpha count overflows"))?;
            projection.face_color_appearances = projection
                .face_color_appearances
                .checked_add(1)
                .ok_or_else(|| {
                    CodecError::malformed("Inventor face color appearance count overflows")
                })?;
            projection.appearances.push(Appearance::of_color(
                id.clone(),
                "InventorPrimaryColorStyle",
                color,
            ));
            appearance_ids.insert(appearance_key, id.clone());
            id
        };
        ctx.charge_entities(1, "project Inventor face appearance binding")?;
        projection.additional_style_bindings = projection
            .additional_style_bindings
            .checked_add(usize::from(additional_styles))
            .ok_or_else(|| {
                CodecError::malformed("Inventor additional style binding count overflows")
            })?;
        projection.bindings.push(AppearanceBinding {
            native_ref: native_record_id(graphics_face_id(&graphics_face.identity)),
            ..AppearanceBinding::new(
                AppearanceBindingId::compose(
                    &cadmpeg_ir::identity_namespace!("inventor", "presentation", "face-override"),
                    short_digest_key(face_id.as_str().as_bytes()),
                ),
                AppearanceTarget::Face(face_id.clone()),
                appearance_id,
            )
        });
    }
    Ok(())
}

pub(crate) fn inventory<'a>(
    ctx: &DecodeContext<'a>,
    document: &RseInventory<'a>,
) -> Result<PresentationInventory<'a>, CodecError> {
    let mut default_styles = Vec::new();
    let mut rendering_styles = Vec::new();
    let mut graphics_faces = Vec::new();
    let mut graphics_style_collections = Vec::new();
    let mut graphics_primary_color_styles = Vec::new();
    let mut graphics_thread_overlays = Vec::new();
    let mut issues = Vec::new();
    let mut reference_targets = RecordReferenceTargets::default();
    for (segment, version, table) in
        document.record_tables(&[SegmentKind::PmApp, SegmentKind::PmGraphics])
    {
        reference_targets.add_segment(
            segment.pair.token.as_str(),
            version,
            table.records.iter().map(|record| record.ordinal),
        );
        let mut has_overlay_wrapper = false;
        for record in &table.records {
            let token = segment.pair.token.key();
            let parsed = match record.type_id {
                GRAPHICS_OVERLAY_WRAPPER_TYPE
                    if segment.kind == SegmentKind::PmGraphics && version > 14 =>
                {
                    has_overlay_wrapper = true;
                    continue;
                }
                DEFAULT_STYLE_TYPE => push_parsed(
                    ctx,
                    &mut default_styles,
                    parse_default_style(record.payload, version),
                    token,
                    record,
                    "admit Inventor default style",
                ),
                RENDERING_STYLE_TYPE => push_parsed(
                    ctx,
                    &mut rendering_styles,
                    parse_rendering_style(ctx, record.payload, version),
                    token,
                    record,
                    "admit Inventor rendering style",
                ),
                GRAPHICS_FACE_TYPE if segment.kind == SegmentKind::PmGraphics => push_parsed(
                    ctx,
                    &mut graphics_faces,
                    parse_graphics_face(record.payload, version),
                    token,
                    record,
                    "admit Inventor graphics face",
                ),
                GRAPHICS_STYLE_COLLECTION_TYPE if segment.kind == SegmentKind::PmGraphics => {
                    push_parsed(
                        ctx,
                        &mut graphics_style_collections,
                        parse_graphics_style_collection(record.payload, version),
                        token,
                        record,
                        "admit Inventor graphics style collection",
                    )
                }
                GRAPHICS_PRIMARY_COLOR_STYLE_TYPE if segment.kind == SegmentKind::PmGraphics => {
                    push_parsed(
                        ctx,
                        &mut graphics_primary_color_styles,
                        parse_graphics_primary_color_style(record.payload, version),
                        token,
                        record,
                        "admit Inventor graphics primary color style",
                    )
                }
                _ => continue,
            };
            if let Err(error) = parsed {
                RecordIssue::admit(
                    ctx,
                    &mut issues,
                    RecordIssueFamily::Presentation,
                    segment.pair.token.key(),
                    record.ordinal,
                    "admit Inventor presentation issue",
                    error,
                )?;
            }
        }
        if has_overlay_wrapper {
            collect_thread_overlays(
                ctx,
                segment.pair.token.key(),
                version,
                table,
                &reference_targets,
                &mut graphics_thread_overlays,
            )?;
        }
    }
    Ok(PresentationInventory {
        default_styles,
        rendering_styles,
        graphics_faces,
        graphics_style_collections,
        graphics_primary_color_styles,
        graphics_thread_overlays,
        issues,
        reference_targets,
    })
}

fn collect_thread_overlays(
    ctx: &DecodeContext<'_>,
    token: &IdentityKey,
    version: u8,
    table: &crate::records::RseRecordTable<'_>,
    reference_targets: &RecordReferenceTargets,
    out: &mut Vec<Located<PmGraphicsThreadOverlay>>,
) -> Result<(), CodecError> {
    let mut by_ordinal = std::collections::HashMap::new();
    for record in &table.records {
        by_ordinal
            .entry(record.ordinal)
            .or_insert_with(Vec::new)
            .push(record);
    }
    let unique_record = |reference: PmDcReference, expected_type: [u8; 16]| {
        if reference.qualified() {
            return None;
        }
        let ordinal = reference_targets.resolve(token.as_str(), reference.index())?;
        let [record] = by_ordinal.get(&ordinal)?.as_slice() else {
            return None;
        };
        (record.type_id == expected_type).then_some(*record)
    };
    for record in &table.records {
        if record.type_id != GRAPHICS_OVERLAY_WRAPPER_TYPE {
            continue;
        }
        let Some([primary_ref, overlay_ref]) =
            parse_graphics_overlay_wrapper(record.payload, version)
        else {
            continue;
        };
        let Some(primary_rec) = unique_record(primary_ref, GRAPHICS_STYLE_COLLECTION_TYPE) else {
            continue;
        };
        let Ok(primary_col) = parse_graphics_style_collection(primary_rec.payload, version) else {
            continue;
        };
        if !primary_col.style_references.references().is_empty() {
            continue;
        }
        let Some(overlay_rec) = unique_record(overlay_ref, GRAPHICS_STYLE_COLLECTION_TYPE) else {
            continue;
        };
        let Ok(overlay_col) = parse_graphics_style_collection(overlay_rec.payload, version) else {
            continue;
        };
        let [texture_ref, material_ref, frame_a_ref, frame_b_ref, flag_ref] =
            overlay_col.style_references.references()
        else {
            continue;
        };
        let Some(texture_rec) = unique_record(*texture_ref, GRAPHICS_THREAD_TEXTURE_TYPE) else {
            continue;
        };
        if !valid_graphics_thread_texture(texture_rec.payload) {
            continue;
        }
        let Some(material_rec) = unique_record(*material_ref, GRAPHICS_OVERLAY_MATERIAL_TYPE)
        else {
            continue;
        };
        if !valid_graphics_overlay_material(material_rec.payload) {
            continue;
        }
        let Some(frame_a_rec) = unique_record(*frame_a_ref, GRAPHICS_OVERLAY_FRAME_TYPE) else {
            continue;
        };
        let Some(frame_b_rec) = unique_record(*frame_b_ref, GRAPHICS_OVERLAY_FRAME_TYPE) else {
            continue;
        };
        if !valid_graphics_overlay_frame(frame_a_rec.payload)
            || !valid_graphics_overlay_frame(frame_b_rec.payload)
        {
            continue;
        }
        let Some(flag_rec) = unique_record(*flag_ref, GRAPHICS_OVERLAY_FLAG_TYPE) else {
            continue;
        };
        if !valid_graphics_overlay_flag(flag_rec.payload) {
            continue;
        }
        push_record(
            ctx,
            out,
            PmGraphicsThreadOverlay,
            token,
            record,
            "admit Inventor graphics thread overlay",
        )?;
    }
    Ok(())
}

fn parse_graphics_overlay_wrapper(source: View<'_>, version: u8) -> Option<[PmDcReference; 2]> {
    if version <= 14 {
        return None;
    }
    let mut cursor = Cursor::scoped("Inventor presentation", source);
    if cursor.u32("graphics overlay wrapper header").ok()? != 1 {
        return None;
    }
    let children = cursor
        .paired_reference_list(2, "graphics overlay wrapper", Cursor::u32_array::<2>)
        .ok()?;
    let [first, second] = children.references() else {
        return None;
    };
    if cursor.u32("graphics overlay wrapper tail").ok()? != 1 {
        return None;
    }
    cursor.finish("graphics overlay wrapper").ok()?;
    Some([*first, *second])
}

fn valid_graphics_thread_texture(source: View<'_>) -> bool {
    let mut cursor = Cursor::scoped("Inventor presentation", source);
    let header_ok = matches!(
        cursor.u32("thread texture version"),
        Ok(THREAD_OVERLAY_HEADER_VERSION)
    ) && matches!(cursor.u32("thread texture mode"), Ok(1))
        && matches!(
            cursor.u32("thread texture resource id"),
            Ok(THREAD_TEXTURE_RESOURCE_ID)
        )
        && matches!(cursor.u8("thread texture flag"), Ok(1))
        && matches!(
            cursor.u32("thread texture style tag"),
            Ok(THREAD_TEXTURE_STYLE_TAG)
        );
    header_ok
        && cursor.f64("thread texture density").is_ok()
        && cursor.f64("thread texture scale").is_ok()
        && matches!(cursor.u32("thread texture tail"), Ok(0))
        && cursor.finish("thread texture").is_ok()
}

fn valid_graphics_overlay_material(source: View<'_>) -> bool {
    let mut cursor = Cursor::scoped("Inventor presentation", source);
    let Ok(version) = cursor.u32("overlay material version") else {
        return false;
    };
    if version != THREAD_OVERLAY_HEADER_VERSION {
        return false;
    }
    for _ in 0..21 {
        if cursor.f32("overlay material component").is_err() {
            return false;
        }
    }
    matches!(cursor.u8("overlay material state"), Ok(0))
        && cursor.finish("overlay material").is_ok()
}

fn valid_graphics_overlay_frame(source: View<'_>) -> bool {
    let mut cursor = Cursor::scoped("Inventor presentation", source);
    if !matches!(
        cursor.u32("overlay frame version"),
        Ok(THREAD_OVERLAY_HEADER_VERSION)
    ) || !matches!(cursor.u32("overlay frame state"), Ok(0))
    {
        return false;
    }
    for _ in 0..9 {
        if cursor.f64("overlay frame value").is_err() {
            return false;
        }
    }
    cursor.finish("overlay frame").is_ok()
}

fn valid_graphics_overlay_flag(source: View<'_>) -> bool {
    let mut cursor = Cursor::scoped("Inventor presentation", source);
    matches!(
        cursor.u32("overlay flag version"),
        Ok(THREAD_OVERLAY_HEADER_VERSION)
    ) && matches!(cursor.u16("overlay flag state"), Ok(1))
        && cursor.finish("overlay flag").is_ok()
}

fn parse_graphics_primary_color_style(
    source: View<'_>,
    version: u8,
) -> Result<PmGraphicsPrimaryColorStyle, CodecError> {
    let mut cursor = Cursor::scoped("Inventor presentation", source);
    cursor.skip(
        legacy_block_len(version),
        "graphics primary-color legacy prefix",
    )?;
    let header_value = cursor.u32("graphics primary-color header value")?;
    cursor.skip(
        legacy_block_len(version),
        "graphics primary-color legacy header padding",
    )?;
    let mut controls = [0; 7];
    for value in &mut controls {
        *value = cursor.u16("graphics primary-color control")?;
    }
    cursor.skip(
        legacy_block_len(version),
        "graphics primary-color legacy color prefix",
    )?;
    let color_header = [
        cursor.u8("graphics primary-color header 0")?,
        cursor.u8("graphics primary-color header 1")?,
    ];
    let mut colors = [[cadmpeg_ir::scalar::FiniteBinary32::ZERO; 4]; 4];
    for color in &mut colors {
        for component in color {
            *component = cursor.f32("graphics primary-color component")?;
        }
        cursor.skip(
            legacy_block_len(version),
            "graphics primary-color legacy component padding",
        )?;
    }
    let color_tail = [
        cursor.u16("graphics primary-color tail 0")?,
        cursor.u16("graphics primary-color tail 1")?,
    ];
    cursor.skip(
        legacy_block_len(version),
        "graphics primary-color legacy tail padding",
    )?;
    let state = cursor.u8("graphics primary-color state")?;
    let values = [
        cursor.u16("graphics primary-color value 0")?,
        cursor.u16("graphics primary-color value 1")?,
    ];
    cursor.skip(
        legacy_block_len(version),
        "graphics primary-color legacy value padding",
    )?;
    let terminal_state = cursor.u8("graphics primary-color terminal state")?;
    let suffix = cursor.rest("presentation suffix")?;
    if !suffix.window().is_empty() {
        return Err(CodecError::malformed(format_args!(
            "PmGraphics primary-color record has {} trailing bytes",
            suffix.window().len()
        )));
    }
    Ok(PmGraphicsPrimaryColorStyle {
        segment_version_major: version,
        header_value,
        controls,
        color_header,
        colors,
        color_tail,
        state,
        values,
        terminal_state,
    })
}

fn parse_graphics_style_collection(
    source: View<'_>,
    version: u8,
) -> Result<PmGraphicsStyleCollection, CodecError> {
    let mut cursor = Cursor::scoped("Inventor presentation", source);
    cursor.skip(
        legacy_block_len(version),
        "graphics-style collection legacy prefix",
    )?;
    let style_references =
        cursor.paired_reference_list(2, "graphics-style collection", Cursor::u32_array)?;
    let suffix = cursor.rest("presentation suffix")?;
    if !suffix.window().is_empty() {
        return Err(CodecError::malformed(format_args!(
            "PmGraphics style-collection record has {} trailing bytes",
            suffix.window().len()
        )));
    }
    Ok(PmGraphicsStyleCollection {
        segment_version_major: version,
        style_references,
    })
}

fn parse_graphics_face(source: View<'_>, version: u8) -> Result<PmGraphicsFace, CodecError> {
    let mut cursor = Cursor::scoped("Inventor presentation", source);
    let header_value = cursor.u32("graphics-face header value")?;
    let header_id = cursor.u16("graphics-face header id")?;
    cursor.skip(
        legacy_block_len(version),
        "graphics-face legacy header padding",
    )?;
    let flags = cursor.u32("graphics-face flags")?;
    let styles = cursor.reference("graphics-face styles reference")?;
    let surface = cursor.reference("graphics-face surface reference")?;
    let parent = cursor.reference("graphics-face parent reference")?;
    let state = cursor.u32("graphics-face state")?;
    cursor.skip(
        legacy_block_len(version),
        "graphics-face legacy object padding",
    )?;
    let edge_references =
        cursor.paired_reference_list(2, "graphics-face edge list", Cursor::u32_array)?;
    let visibility_state = cursor.u8("graphics-face visibility state")?;
    let visibility_padding_len = legacy_block_len(version)
        .checked_mul(2)
        .ok_or_else(|| CodecError::malformed("Inventor graphics-face padding length overflows"))?;
    cursor.skip(
        visibility_padding_len,
        "graphics-face legacy visibility padding",
    )?;
    let mut bounds = [FiniteReal::ZERO; 6];
    for value in &mut bounds {
        *value = cursor.f64("graphics-face bound")?;
    }
    cursor.skip(
        legacy_block_len(version),
        "graphics-face legacy bounds padding",
    )?;
    let key = cursor.u32("graphics-face key")?;
    // Segment major versions 12 and below store one trailing value; the
    // second retained value is then zero. From major version 13 the face
    // stores two values.
    let values = [
        cursor.u32("graphics-face value 0")?,
        if version < FACE_TWO_VALUES_MIN_MAJOR {
            0
        } else {
            cursor.u32("graphics-face value 1")?
        },
    ];
    let suffix = cursor.rest("presentation suffix")?;
    if !suffix.window().is_empty() {
        return Err(CodecError::malformed(format_args!(
            "PmGraphics face record has {} trailing bytes",
            suffix.window().len()
        )));
    }
    Ok(PmGraphicsFace {
        segment_version_major: version,
        header_value,
        header_id,
        flags,
        styles,
        surface,
        parent,
        state,
        edge_references,
        visibility_state,
        bounds,
        key,
        values,
    })
}

const RELATED_REFERENCE_FIELDS: [&str; 7] = [
    "default-style related reference 0",
    "default-style related reference 1",
    "default-style related reference 2",
    "default-style related reference 3",
    "default-style related reference 4",
    "default-style related reference 5",
    "default-style related reference 6",
];

fn parse_default_style(source: View<'_>, version: u8) -> Result<PmAppDefaultStyle<'_>, CodecError> {
    let mut cursor = Cursor::scoped("Inventor presentation", source);
    let header_value = cursor.u32("default-style header value")?;
    let header_id = cursor.u16("default-style header id")?;
    cursor.skip(
        legacy_block_len(version),
        "default-style legacy header padding",
    )?;
    let material_reference = cursor.qualified_index("default-style material reference")?;
    let rendering_style_reference = cursor.qualified_index("default-style rendering reference")?;
    let mut related_references = [0; RELATED_REFERENCE_FIELDS.len()];
    for (field, reference) in RELATED_REFERENCE_FIELDS
        .into_iter()
        .zip(related_references.iter_mut())
    {
        *reference = cursor.qualified_index(field)?;
    }
    let state = cursor.u8("default-style state")?;
    // Segment major versions 12 through 15 store one more record reference
    // after the state. Major versions 11 and below, and 16 and later, do not.
    if (STATE_REFERENCE_MIN_MAJOR..=STATE_REFERENCE_MAX_MAJOR).contains(&version) {
        cursor.skip(4, "default-style state reference")?;
    }
    let terminal_reference = cursor.qualified_index("default-style terminal reference")?;
    if version > 19 {
        cursor.zeroes(8, "default-style suffix padding")?;
    }
    let suffix = cursor.rest("presentation suffix")?;
    if !suffix.window().is_empty() {
        return Err(CodecError::malformed(format_args!(
            "PmApp default-style record has {} trailing bytes",
            suffix.window().len()
        )));
    }
    Ok(PmAppDefaultStyle {
        segment_version_major: version,
        header_value,
        header_id,
        material_reference,
        rendering_style_reference,
        related_references,
        state,
        terminal_reference,
        suffix,
    })
}

/// Rendering-style texts are padded with trailing NUL UTF-16LE units.
fn style_text(
    cursor: &mut Cursor<'_>,
    ctx: &DecodeContext<'_>,
    field: &'static str,
) -> Result<String, CodecError> {
    let mut text = cursor.utf16(ctx, field)?;
    text.truncate(text.trim_end_matches('\0').len());
    Ok(text)
}

fn parse_rendering_style<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    version: u8,
) -> Result<PmAppRenderingStyle<'a>, CodecError> {
    let mut cursor = Cursor::scoped("Inventor presentation", source);
    let header_value = cursor.u32("rendering-style header value")?;
    let header_id = cursor.u16("rendering-style header id")?;
    cursor.skip(
        legacy_block_len(version),
        "rendering-style legacy header padding",
    )?;
    let state = cursor.u8("rendering-style state")?;
    let flags = cursor.u16("rendering-style flags")?;
    if version > 23 {
        cursor.zeroes(2, "rendering-style alignment padding")?;
    }
    let values = [
        cursor.u16("rendering-style value 0")?,
        cursor.u16("rendering-style value 1")?,
    ];
    let default_state = cursor.u32("rendering-style default state")?;
    let value = cursor.u32("rendering-style value")?;
    let name_reference = cursor.qualified_index("rendering-style name reference")?;
    let name = style_text(&mut cursor, ctx, "rendering-style name")?;
    let comment = if version < 17 {
        let value = style_text(&mut cursor, ctx, "rendering-style comment")?;
        let _comment_state = cursor.u16("rendering-style comment state")?;
        value
    } else {
        String::new()
    };
    let long_name = style_text(&mut cursor, ctx, "rendering-style long name")?;
    cursor.skip(
        legacy_block_len(version),
        "rendering-style legacy name padding",
    )?;
    let extension = if version > 16 {
        let style_state = cursor.u16("rendering-style style state")?;
        let style_label = style_text(&mut cursor, ctx, "rendering-style text 0")?;
        let asset_guid = style_text(&mut cursor, ctx, "rendering-style text 1")?;
        let material_id = style_text(&mut cursor, ctx, "rendering-style text 2")?;
        let asset_library_id = style_text(&mut cursor, ctx, "rendering-style text 3")?;
        let style_values = [
            cursor.u16("rendering-style style value 0")?,
            cursor.u16("rendering-style style value 1")?,
        ];
        let guid = cursor.guid("rendering-style guid")?;
        Some(RenderingStyleExtension {
            style_state,
            style_label,
            asset_guid,
            material_id,
            asset_library_id,
            style_values,
            guid,
        })
    } else {
        None
    };
    let suffix = cursor.rest("presentation suffix")?;
    let colors = if version >= 16 {
        suffix_colors(suffix)
    } else {
        None
    };
    Ok(PmAppRenderingStyle {
        core: RenderingStyleCore {
            segment_version_major: version,
            header_value,
            header_id,
            state,
            flags,
            values,
            default_state,
            value,
            name_reference,
            name,
            comment,
            long_name,
        },
        extension,
        colors,
        suffix,
    })
}

fn suffix_colors(suffix: View<'_>) -> Option<[[cadmpeg_ir::scalar::FiniteBinary32; 4]; 4]> {
    let mut source = suffix;
    let mut colors = [[cadmpeg_ir::scalar::FiniteBinary32::ZERO; 4]; 4];
    for component in colors.iter_mut().flatten() {
        let value = source.req_f32_le().ok()?;
        *component = cadmpeg_ir::scalar::FiniteBinary32::new(value)?;
    }
    Some(colors)
}

const FACE_TWO_VALUES_MIN_MAJOR: u8 = 13;

const STATE_REFERENCE_MIN_MAJOR: u8 = 12;
const STATE_REFERENCE_MAX_MAJOR: u8 = 15;

const fn legacy_block_len(version: u8) -> usize {
    if version <= 14 {
        4
    } else {
        0
    }
}

impl Cursor<'_> {
    fn zeroes(&mut self, len: usize, field: &'static str) -> Result<(), CodecError> {
        if self.take(len, field)?.iter().any(|byte| *byte != 0) {
            return Err(CodecError::malformed(format_args!(
                "Inventor presentation {field} is not zero-filled"
            )));
        }
        Ok(())
    }

    fn qualified_index(&mut self, field: &'static str) -> Result<u32, CodecError> {
        let value = self.u32(field)?;
        if value != 0 && value & 0x8000_0000 == 0 {
            return Err(CodecError::malformed(format_args!(
                "Inventor presentation {field} lacks its reference qualifier"
            )));
        }
        Ok(value & 0x7fff_ffff)
    }

    fn guid(&mut self, field: &'static str) -> Result<String, CodecError> {
        let bytes = crate::reader::array(&mut self.view, field)?;
        Ok(cadmpeg_core::text::stored_guid_text(bytes))
    }
}

fn short_digest_key(bytes: &[u8]) -> cadmpeg_ir::ids::IdentityKey {
    let digest = cadmpeg_ir::hash::sha256(bytes);
    cadmpeg_ir::ids::IdentityKey::hex_byte(digest[0]).with_hex_bytes(&digest[1..8])
}

#[cfg(test)]
mod tests {
    use cadmpeg_test_support::bytes::{push_fields, push_lp_utf16};
    use cadmpeg_test_support::ids::mint;
    use std::collections::BTreeMap;
    use std::num::NonZeroUsize;

    use cadmpeg_core::decode::{DecodeArena, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::ids::AppearanceId;
    use cadmpeg_ir::scalar::FiniteReal;

    use super::{
        inventory, parse_default_style, parse_graphics_face, parse_graphics_primary_color_style,
        parse_rendering_style, project_bindings, project_default_bindings, Cursor,
        PmAppDefaultStyle, PmAppRenderingStyle, PmGraphicsFace, PmGraphicsPrimaryColorStyle,
        PmGraphicsStyleCollection, PresentationInventory, UnresolvedCause, DEFAULT_STYLE_TYPE,
        GRAPHICS_FACE_TYPE, GRAPHICS_PRIMARY_COLOR_STYLE_TYPE, GRAPHICS_STYLE_COLLECTION_TYPE,
        RENDERING_STYLE_TYPE,
    };
    use crate::pmdc::{PmDcPairedReferenceList, PmDcReference};
    use crate::record_identity::Located;
    use crate::rse::SegmentKind;
    use crate::test_support::test_fixtures::assert_issue_refused_before_push;
    use crate::test_support::test_fixtures::primary_envelope_fixture;
    use crate::test_support::test_fixtures::with_first_record;
    use cadmpeg_core::decode::{DecodeContext, View};
    use cadmpeg_ir::appearance::Appearance;
    use cadmpeg_ir::ids::{BodyId, FaceId};
    use cadmpeg_ir::topology::Color;

    #[test]
    fn graphics_reference_lists_prove_extent() {
        let mut bytes = vec![2_u8, 0, 0, 0x30];
        bytes.extend_from_slice(&1_000_000_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        crate::test_support::test_fixtures::parse(&bytes, |_, root| {
            assert!(matches!(
                super::Cursor::scoped("Inventor presentation", root).paired_reference_list(
                    2,
                    "test",
                    Cursor::u32_array::<2>
                ),
                Err(CodecError::Malformed(_))
            ));
        });
        bytes[4..8].copy_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        crate::test_support::test_fixtures::parse(&bytes, |_, root| {
            assert_eq!(
                super::Cursor::scoped("Inventor presentation", root)
                    .paired_reference_list(2, "test", Cursor::u32_array::<2>)
                    .expect("one reference")
                    .references()
                    .len(),
                1
            );
        });
    }

    #[test]
    fn default_binding_projection_refuses_entity_limit_before_creation() {
        let default_bytes = default_style_fixture();
        let style_bytes = rendering_style_fixture();
        let arena = DecodeArena::new();
        let (parse_ctx, default_root) =
            DecodeContext::from_root_bytes(&default_bytes, &arena, &DecodePolicy::service())
                .expect("default style view");
        let (_, style_root) =
            DecodeContext::from_root_bytes(&style_bytes, &arena, &DecodePolicy::service())
                .expect("rendering style view");
        let (inventory, appearance, body) =
            default_binding_projection_fixture(&parse_ctx, default_root, style_root);
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("limited projection context");
        assert!(matches!(
            project_default_bindings(&ctx, &inventory, std::slice::from_ref(&appearance), std::slice::from_ref(&body)),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "project Inventor default appearance binding"
        ));
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        assert_eq!(
            project_default_bindings(&ctx, &inventory, &[appearance], &[body])
                .expect("default binding projection")
                .bindings
                .len(),
            1
        );
    }

    fn default_binding_projection_fixture<'a>(
        parse_ctx: &DecodeContext<'a>,
        default_root: View<'a>,
        style_root: View<'a>,
    ) -> (PresentationInventory<'a>, Appearance, BodyId) {
        let default = parse_default_style(default_root, 26).expect("default style");
        let style = parse_rendering_style(parse_ctx, style_root, 26).expect("rendering style");
        let inventory = PresentationInventory {
            default_styles: vec![Located::new(
                default,
                crate::record_identity::RecordTypeId::from_bytes(DEFAULT_STYLE_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                0,
            )],
            rendering_styles: vec![Located::new(
                style,
                crate::record_identity::RecordTypeId::from_bytes(RENDERING_STYLE_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                8,
            )],
            ..PresentationInventory::default()
        };
        let appearance = Appearance {
            id: mint::<AppearanceId>("inventor:test:appearance#1"),
            name: None,
            asset_guid: Some("d3c6130d-6c0f-4525-b268-53517ab46a78".into()),
            library_id: Some("afefc330-5e61-4e24-814f-ae810148b79d".into()),
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: None,
            properties: BTreeMap::new(),
            textures: Vec::new(),
        };
        let body = mint::<BodyId>("inventor:test:body#1");
        (inventory, appearance, body)
    }

    fn inventory_with_record(
        kind: SegmentKind,
        type_id: [u8; 16],
        payload: &[u8],
        policy: DecodePolicy,
    ) -> Result<(usize, Vec<crate::record_issue::RecordIssue>), CodecError> {
        with_first_record(
            &primary_envelope_fixture(),
            type_id,
            payload,
            policy,
            |segment| segment.kind = kind,
            |ctx, rse| {
                let result = inventory(ctx, rse)?;
                Ok((
                    result.default_styles.len()
                        + result.rendering_styles.len()
                        + result.graphics_faces.len()
                        + result.graphics_style_collections.len()
                        + result.graphics_primary_color_styles.len(),
                    result.issues,
                ))
            },
        )
    }

    #[test]
    fn presentation_parse_issue_refuses_entity_limit_before_push() {
        assert_issue_refused_before_push("admit Inventor presentation issue", |policy| {
            inventory_with_record(SegmentKind::PmApp, DEFAULT_STYLE_TYPE, &[], policy)
                .map(|found| found.1.len())
        });
    }

    #[test]
    fn projects_only_the_exact_default_style_asset_join() {
        let default_bytes = default_style_fixture();
        let style_bytes = rendering_style_fixture();
        let arena = DecodeArena::new();
        let (ctx, default_root) =
            DecodeContext::from_root_bytes(&default_bytes, &arena, &DecodePolicy::default())
                .expect("synthetic default style fits policy");
        let (_, style_root) =
            DecodeContext::from_root_bytes(&style_bytes, &arena, &DecodePolicy::default())
                .expect("synthetic rendering style fits policy");
        let default = parse_default_style(default_root, 26).expect("default parses");
        let style = parse_rendering_style(&ctx, style_root, 26).expect("style parses");
        let inventory = PresentationInventory {
            default_styles: vec![Located::new(
                default,
                crate::record_identity::RecordTypeId::from_bytes(DEFAULT_STYLE_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                0,
            )],
            rendering_styles: vec![Located::new(
                style,
                crate::record_identity::RecordTypeId::from_bytes(RENDERING_STYLE_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                8,
            )],
            ..PresentationInventory::default()
        };
        let appearance = Appearance {
            id: mint::<AppearanceId>("inventor:test:appearance#1"),
            name: None,
            asset_guid: Some("d3c6130d-6c0f-4525-b268-53517ab46a78".into()),
            library_id: Some("afefc330-5e61-4e24-814f-ae810148b79d".into()),
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: None,
            properties: BTreeMap::new(),
            textures: Vec::new(),
        };

        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projection = project_default_bindings(
            &ctx,
            &inventory,
            &[appearance],
            &[mint::<BodyId>("inventor:test:body#1")],
        )
        .expect("default binding projection");

        assert_eq!(projection.unresolved_default, None);
        let [binding] = projection.bindings.as_slice() else {
            panic!("one body binding must be projected");
        };
        assert_eq!(
            binding.appearance,
            mint::<AppearanceId>("inventor:test:appearance#1")
        );
        assert_eq!(
            binding.target,
            AppearanceTarget::Body(mint::<BodyId>("inventor:test:body#1")).into()
        );
        assert_eq!(binding.source_entity_id, None);
        assert_eq!(
            binding
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str),
            Some("inventor:presentation:default-style#segment-0")
        );
    }

    fn default_inventory<'a>(
        default: PmAppDefaultStyle<'a>,
        style: PmAppRenderingStyle<'a>,
    ) -> PresentationInventory<'a> {
        PresentationInventory {
            default_styles: vec![Located::new(
                default,
                crate::record_identity::RecordTypeId::from_bytes(DEFAULT_STYLE_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                0,
            )],
            rendering_styles: vec![Located::new(
                style,
                crate::record_identity::RecordTypeId::from_bytes(RENDERING_STYLE_TYPE),
                cadmpeg_ir::identity_key!("segment"),
                8,
            )],
            ..PresentationInventory::default()
        }
    }

    fn parse_default_and_style<'a>(
        arena: &'a DecodeArena,
        default_bytes: &'a [u8],
        style_bytes: &'a [u8],
    ) -> PresentationInventory<'a> {
        let (ctx, default_root) =
            DecodeContext::from_root_bytes(default_bytes, arena, &DecodePolicy::default())
                .expect("synthetic default style fits policy");
        let (_, style_root) =
            DecodeContext::from_root_bytes(style_bytes, arena, &DecodePolicy::default())
                .expect("synthetic rendering style fits policy");
        let default = parse_default_style(default_root, 26).expect("default parses");
        let style = parse_rendering_style(&ctx, style_root, 26).expect("style parses");
        default_inventory(default, style)
    }

    #[test]
    fn default_binding_falls_back_to_the_style_own_colors_without_a_catalog_entry() {
        let arena = DecodeArena::new();
        let default_bytes = default_style_fixture();
        let style_bytes = rendering_style_fixture_with("", &color_suffix([0.2, 0.4, 0.6, 0.8]));
        let inventory = parse_default_and_style(&arena, &default_bytes, &style_bytes);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let body = mint::<BodyId>("inventor:test:body#1");

        let projection =
            project_default_bindings(&ctx, &inventory, &[], std::slice::from_ref(&body))
                .expect("default binding projection");

        assert_eq!(projection.unresolved_default, None);
        let [appearance] = projection.appearances.as_slice() else {
            panic!("one fallback appearance must be projected");
        };
        assert_eq!(appearance.name.as_deref(), Some("Steel"));
        assert_eq!(
            appearance.base_color,
            Some(
                Color::new(
                    f64::from(0.2_f32),
                    f64::from(0.4_f32),
                    f64::from(0.6_f32),
                    f64::from(0.8_f32)
                )
                .expect("valid color")
            )
        );
        let [binding] = projection.bindings.as_slice() else {
            panic!("one body binding must be projected");
        };
        assert_eq!(binding.appearance, appearance.id);
        assert_eq!(binding.target, AppearanceTarget::Body(body).into());
    }

    #[test]
    fn a_default_style_with_a_bad_alpha_keeps_its_colour() {
        let arena = DecodeArena::new();
        let default_bytes = default_style_fixture();
        let style_bytes = rendering_style_fixture_with("", &color_suffix([0.2, 0.4, 0.6, 1.2]));
        let inventory = parse_default_and_style(&arena, &default_bytes, &style_bytes);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let body = mint::<BodyId>("inventor:test:body#1");

        let projection = project_default_bindings(&ctx, &inventory, &[], &[body])
            .expect("default binding projection");

        assert_eq!(projection.unresolved_default, None);
        assert_eq!(projection.refused_alphas, 1);
        let [appearance] = projection.appearances.as_slice() else {
            panic!("one fallback appearance must be projected");
        };
        assert_eq!(
            appearance.base_color,
            Color::new(
                f64::from(0.2_f32),
                f64::from(0.4_f32),
                f64::from(0.6_f32),
                1.0
            )
        );
    }

    #[test]
    fn default_binding_without_readable_style_colors_stays_unresolved() {
        let arena = DecodeArena::new();
        let default_bytes = default_style_fixture();
        let style_bytes = rendering_style_fixture_with("", &[0xaa, 0x55]);
        let inventory = parse_default_and_style(&arena, &default_bytes, &style_bytes);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let body = mint::<BodyId>("inventor:test:body#1");

        let projection = project_default_bindings(&ctx, &inventory, &[], &[body])
            .expect("default binding projection");

        assert_eq!(
            projection.unresolved_default,
            Some(super::DefaultUnresolvedCause::FallbackColorsAbsent)
        );
        assert!(projection.bindings.is_empty());
        assert!(projection.appearances.is_empty());
    }

    #[test]
    fn default_binding_refuses_an_ambiguous_catalog_join() {
        let arena = DecodeArena::new();
        let default_bytes = default_style_fixture();
        let style_bytes = rendering_style_fixture_with(
            "d3c6130d-6c0f-4525-b268-53517ab46a78",
            &color_suffix([0.2, 0.4, 0.6, 0.8]),
        );
        let inventory = parse_default_and_style(&arena, &default_bytes, &style_bytes);
        let catalog_appearance = |id: &str| Appearance {
            id: AppearanceId::mint(id).expect("identity grammar"),
            name: None,
            asset_guid: Some("d3c6130d-6c0f-4525-b268-53517ab46a78".into()),
            library_id: Some("afefc330-5e61-4e24-814f-ae810148b79d".into()),
            visual_guid: None,
            physical_token: None,
            schema: None,
            category: None,
            base_color: None,
            properties: BTreeMap::new(),
            textures: Vec::new(),
        };
        let appearances = [
            catalog_appearance("inventor:test:appearance#1"),
            catalog_appearance("inventor:test:appearance#2"),
        ];
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let body = mint::<BodyId>("inventor:test:body#1");

        let projection = project_default_bindings(&ctx, &inventory, &appearances, &[body])
            .expect("default binding projection");

        assert_eq!(
            projection.unresolved_default,
            Some(super::DefaultUnresolvedCause::CatalogJoinAmbiguous)
        );
        assert!(projection.bindings.is_empty());
        assert!(projection.appearances.is_empty());
    }

    #[test]
    fn default_binding_reports_every_remaining_unresolved_cause() {
        let arena = DecodeArena::new();
        let default_bytes = default_style_fixture();
        let style_bytes = rendering_style_fixture_with("", &color_suffix([-1.0, 0.0, 0.0, 1.0]));
        let inventory = parse_default_and_style(&arena, &default_bytes, &style_bytes);
        let ctx_arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &ctx_arena, &DecodePolicy::service())
            .expect("projection context");
        let body = mint::<BodyId>("inventor:test:body#1");

        // ColorInvalid
        let projection =
            project_default_bindings(&ctx, &inventory, &[], std::slice::from_ref(&body))
                .expect("invalid color projection");
        assert_eq!(
            projection.unresolved_default,
            Some(super::DefaultUnresolvedCause::ColorInvalid)
        );

        // MultipleDefaultStyles
        let mut multiple = parse_default_and_style(&arena, &default_bytes, &style_bytes);
        let extra = parse_default_and_style(&arena, &default_bytes, &style_bytes)
            .default_styles
            .pop()
            .expect("second default style");
        multiple.default_styles.push(extra);
        let projection =
            project_default_bindings(&ctx, &multiple, &[], std::slice::from_ref(&body))
                .expect("multiple default styles projection");
        assert_eq!(
            projection.unresolved_default,
            Some(super::DefaultUnresolvedCause::MultipleDefaultStyles)
        );

        // RenderingStyleMissing
        let mut missing = parse_default_and_style(&arena, &default_bytes, &style_bytes);
        missing.rendering_styles.clear();
        let projection = project_default_bindings(&ctx, &missing, &[], std::slice::from_ref(&body))
            .expect("missing style projection");
        assert_eq!(
            projection.unresolved_default,
            Some(super::DefaultUnresolvedCause::RenderingStyleMissing)
        );

        let descriptions = [
            super::DefaultUnresolvedCause::MultipleDefaultStyles,
            super::DefaultUnresolvedCause::RenderingStyleMissing,
            super::DefaultUnresolvedCause::CatalogJoinAmbiguous,
            super::DefaultUnresolvedCause::FallbackColorsAbsent,
            super::DefaultUnresolvedCause::ColorInvalid,
        ]
        .map(super::DefaultUnresolvedCause::description);
        let unique: std::collections::BTreeSet<_> = descriptions.into_iter().collect();
        assert_eq!(unique.len(), 5);
        assert!(unique.iter().all(|text| !text.is_empty()));
    }

    #[test]
    fn rendering_style_text_strips_trailing_nul_padding() {
        let bytes = rendering_style_fixture();
        // Header prefix (v26): u32 + u16 + u8 + u16 + 2 pad + 2*u16 + 3*u32 = 27 bytes.
        let name_offset = 27;
        assert_eq!(&bytes[name_offset..name_offset + 4], &5_u32.to_le_bytes());
        let mut patched = bytes[..name_offset].to_vec();
        push_lp_utf16(&mut patched, "Steel\0\0");
        patched.extend_from_slice(&bytes[name_offset + 4 + "Steel".len() * 2..]);
        let arena = DecodeArena::new();
        let (ctx, root) =
            DecodeContext::from_root_bytes(&patched, &arena, &DecodePolicy::service())
                .expect("decode context");
        let style = parse_rendering_style(&ctx, root, 26).expect("padded rendering style");
        assert_eq!(style.core.name, "Steel");
    }

    fn default_style_fixture() -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes());
        for reference in 8_u32..=16 {
            bytes.extend((reference | 0x8000_0000).to_le_bytes());
        }
        bytes.push(0);
        bytes.extend(0x8000_0011_u32.to_le_bytes());
        bytes.extend([0; 8]);
        bytes
    }

    fn graphics_face_fixture(bounds: [f64; 6]) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, "u32:4 u16:5 u32:6");
        for reference in 7_u32..=9 {
            bytes.extend((reference | 0x8000_0000).to_le_bytes());
        }
        push_fields(
            &mut bytes,
            "u32:10 u16:2 u16:0x3000 u32:2 u32:11 u32:12 u32:0x8000000d u32:0x8000000e",
        );
        bytes.push(1);
        for value in bounds {
            bytes.extend(value.to_le_bytes());
        }
        push_fields(&mut bytes, "u32:15 u32:16 u32:17");
        bytes
    }

    #[test]
    fn a_non_finite_graphics_face_bound_is_refused() {
        let bytes = graphics_face_fixture([1.0, 2.0, f64::NAN, 4.0, 5.0, 6.0]);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic graphics face fits policy");

        let error = parse_graphics_face(root, 26).expect_err("a NaN bound is refused");
        assert_eq!(
            error.to_string(),
            "malformed container: Inventor presentation graphics-face bound is not finite"
        );
    }

    #[test]
    fn primary_color_reader_refuses_nonfinite_component() {
        let bytes = primary_color_fixture([0.2, f32::NAN, 0.6, 0.8]);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic primary-color style fits policy");
        let error = parse_graphics_primary_color_style(root, 26)
            .expect_err("a nonfinite primary-color component is refused by the reader");
        assert!(error
            .to_string()
            .contains("graphics primary-color component is not finite"));
    }

    fn face_override_inventory(key: u32, has_style: bool) -> PresentationInventory<'static> {
        face_override_inventory_with(key, if has_style { 5 } else { 0 }, 7)
    }

    fn face_override_inventory_with(
        key: u32,
        styles: u32,
        style_index: u32,
    ) -> PresentationInventory<'static> {
        let face = Located::new(
            PmGraphicsFace {
                segment_version_major: 26,
                header_value: 0,
                header_id: 0,
                flags: 0,
                styles: PmDcReference::new(styles, true)
                    .expect("test reference index fits 31 bits"),
                surface: PmDcReference::new(0, false).expect("test reference index fits 31 bits"),
                parent: PmDcReference::new(0, false).expect("test reference index fits 31 bits"),
                state: 0,
                edge_references: PmDcPairedReferenceList::default(),
                visibility_state: 0,
                bounds: [FiniteReal::ZERO; 6],
                key,
                values: [0; 2],
            },
            crate::record_identity::RecordTypeId::from_bytes(GRAPHICS_FACE_TYPE),
            cadmpeg_ir::identity_key!("graphics").clone(),
            2,
        );
        let collection = Located::new(
            PmGraphicsStyleCollection {
                segment_version_major: 26,
                style_references: PmDcPairedReferenceList::new(
                    Some([1, 2]),
                    vec![PmDcReference::new(style_index, true)
                        .expect("test reference index fits 31 bits")],
                )
                .expect("valid reference list"),
            },
            crate::record_identity::RecordTypeId::from_bytes(GRAPHICS_STYLE_COLLECTION_TYPE),
            cadmpeg_ir::identity_key!("graphics").clone(),
            4,
        );
        let style = Located::new(
            PmGraphicsPrimaryColorStyle {
                segment_version_major: 26,
                header_value: 0,
                controls: [0; 7],
                color_header: [0; 2],
                colors: [[0.0; 4], [0.2, 0.4, 0.6, 0.8], [0.0; 4], [0.0; 4]].map(|color| {
                    color.map(|value| {
                        cadmpeg_ir::scalar::FiniteBinary32::new(value).expect("finite")
                    })
                }),
                color_tail: [0; 2],
                state: 0,
                values: [0; 2],
                terminal_state: 0,
            },
            crate::record_identity::RecordTypeId::from_bytes(GRAPHICS_PRIMARY_COLOR_STYLE_TYPE),
            cadmpeg_ir::identity_key!("graphics").clone(),
            6,
        );
        PresentationInventory {
            graphics_faces: vec![face],
            graphics_style_collections: vec![collection],
            graphics_primary_color_styles: vec![style],
            ..PresentationInventory::default()
        }
    }

    fn project_face(inventory: &super::PresentationInventory<'_>) -> super::PresentationProjection {
        let face_id = mint::<FaceId>("inventor:test:face#1");
        let face_keys = std::collections::HashMap::from([(face_id, 42)]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        project_bindings(&ctx, inventory, &[], &[], &face_keys).expect("face binding projection")
    }

    #[test]
    fn projects_face_override_through_native_key_and_style_graph() {
        let inventory = face_override_inventory(42, true);
        let face_id = mint::<FaceId>("inventor:test:face#1");
        let face_keys = std::collections::HashMap::from([(face_id.clone(), 42)]);

        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projection = project_bindings(&ctx, &inventory, &[], &[], &face_keys)
            .expect("face binding projection");

        assert!(projection.unresolved_face_overrides.is_empty());
        assert_eq!(projection.additional_style_bindings, 0);
        let [appearance] = projection.appearances.as_slice() else {
            panic!("one primary-color appearance must be projected");
        };
        assert_eq!(
            appearance.base_color,
            Some(
                Color::new(
                    f64::from(0.2_f32),
                    f64::from(0.4_f32),
                    f64::from(0.6_f32),
                    f64::from(0.8_f32)
                )
                .expect("valid color")
            )
        );
        let [binding] = projection.bindings.as_slice() else {
            panic!("one face binding must be projected");
        };
        assert_eq!(binding.target, AppearanceTarget::Face(face_id).into());
        assert_eq!(binding.appearance, appearance.id);
        assert!(binding.channels.is_empty());
        assert_eq!(binding.source_entity_id, None);
        assert_eq!(
            binding
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str),
            Some("inventor:presentation:graphics-face#graphics-2")
        );
    }

    #[test]
    fn additional_style_keeps_diffuse_binding_and_reports_partial_transfer() {
        let mut inventory = face_override_inventory(42, true);
        inventory.graphics_style_collections[0].edit(|collection| {
            collection.style_references = PmDcPairedReferenceList::new(
                Some([1, 2]),
                vec![
                    PmDcReference::new(7, true).expect("primary reference"),
                    PmDcReference::new(9, false).expect("additional reference"),
                ],
            )
            .expect("paired references");
        });
        let projection = project_face(&inventory);
        assert_eq!(projection.bindings.len(), 1);
        assert_eq!(projection.additional_style_bindings, 1);
        assert!(projection.unresolved_face_overrides.is_empty());
    }

    #[test]
    fn invalid_diffuse_color_has_no_transferred_channel_assumption() {
        let mut inventory = face_override_inventory(42, true);
        inventory.graphics_primary_color_styles[0].edit(|style| {
            style.colors[1][0] = cadmpeg_ir::scalar::FiniteBinary32::new(-0.5)
                .expect("finite synthetic color component");
        });
        let projection = project_face(&inventory);
        assert!(projection.bindings.is_empty());
        assert_eq!(projection.additional_style_bindings, 0);
        assert_eq!(
            projection
                .unresolved_face_overrides
                .get(&super::UnresolvedCause::Color)
                .map(|count| count.get()),
            Some(1)
        );
    }

    #[test]
    fn face_binding_projection_refuses_entity_limits_before_creations() {
        let inventory = face_override_inventory(42, true);
        let face_id = mint::<FaceId>("inventor:test:face#1");
        let face_keys = std::collections::HashMap::from([(face_id, 42)]);
        let arena = DecodeArena::new();
        for (max_entities, operation) in [
            (0, "project Inventor face appearance"),
            (1, "project Inventor face appearance binding"),
        ] {
            let mut policy = DecodePolicy::service();
            policy.limits.max_entities = max_entities;
            let (ctx, _) =
                DecodeContext::from_root_bytes(&[], &arena, &policy).expect("projection context");
            assert!(matches!(
                project_bindings(&ctx, &inventory, &[], &[], &face_keys),
                Err(CodecError::ResourceLimit(limit))
                    if limit.dimension == ResourceDimension::Entities
                        && limit.operation == operation
            ));
        }
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        assert_eq!(
            project_bindings(&ctx, &inventory, &[], &[], &face_keys)
                .expect("face binding projection")
                .bindings
                .len(),
            1
        );
    }

    #[test]
    fn face_binding_projection_keeps_duplicate_graphics_keys_ambiguous() {
        for has_style in [false, true] {
            let mut inventory = face_override_inventory(42, true);
            inventory.graphics_faces.clear();
            for index in 0..3 {
                let mut source = face_override_inventory(42, has_style && index == 1);
                let face = source
                    .graphics_faces
                    .pop()
                    .expect("synthetic graphics face");
                inventory.graphics_faces.push(face);
            }
            let face_keys =
                std::collections::HashMap::from([(mint::<FaceId>("inventor:test:face#1"), 42)]);
            let arena = DecodeArena::new();
            let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
                .expect("projection context");
            let projection = project_bindings(&ctx, &inventory, &[], &[], &face_keys)
                .expect("ambiguous face projection");
            assert!(projection.bindings.is_empty());
            assert!(projection.appearances.is_empty());
            assert_eq!(
                projection.unresolved_face_overrides,
                if has_style {
                    BTreeMap::from([(
                        UnresolvedCause::GraphicsFace,
                        NonZeroUsize::new(1).expect("one is nonzero"),
                    )])
                } else {
                    BTreeMap::new()
                }
            );
        }
    }

    fn repeated_key_projection(
        edit_outline: impl FnOnce(&mut PmGraphicsFace),
    ) -> super::PresentationProjection {
        let mut inventory = face_override_inventory(42, true);
        inventory
            .graphics_faces
            .extend(face_override_inventory(42, false).graphics_faces);
        inventory.graphics_faces[0].edit(|face| {
            face.surface = PmDcReference::new(9, true).expect("reference fits 31 bits");
        });
        inventory.graphics_faces[1].edit(edit_outline);
        project_face(&inventory)
    }

    #[test]
    fn a_face_key_shared_with_an_unstyled_outline_binds_the_surfaced_face() {
        let projection = repeated_key_projection(|_| {});
        assert_eq!(projection.bindings.len(), 1);
        assert_eq!(projection.face_color_appearances, 1);
        assert!(projection.unresolved_face_overrides.is_empty());
    }

    #[test]
    fn a_face_key_shared_with_another_display_of_the_face_stays_ambiguous() {
        let reference = |index| PmDcReference::new(index, true).expect("reference fits 31 bits");
        let second_surface = repeated_key_projection(|outline| outline.surface = reference(10));
        let styled_outline = repeated_key_projection(|outline| outline.styles = reference(5));
        let other_bounds = repeated_key_projection(|outline| {
            outline.bounds[3] = FiniteReal::new(1.0).expect("finite bound");
        });
        for projection in [second_surface, styled_outline, other_bounds] {
            assert!(projection.bindings.is_empty());
            assert_eq!(
                projection.unresolved_face_overrides,
                BTreeMap::from([(
                    UnresolvedCause::GraphicsFace,
                    NonZeroUsize::new(1).expect("one is nonzero"),
                )])
            );
        }
    }

    fn legacy_graphics_face_fixture(trailing: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        push_fields(&mut bytes, "u32:4 u16:5 u32:6 u32:7");
        for reference in [3_u32, 8, 9] {
            bytes.extend((reference | 0x8000_0000).to_le_bytes());
        }
        push_fields(
            &mut bytes,
            "u32:10 u32:30 u16:2 u16:0x3000 u32:1 u32:11 u32:12 u32:0x8000000d",
        );
        bytes.push(1);
        bytes.extend(31_u32.to_le_bytes());
        bytes.extend(32_u32.to_le_bytes());
        for value in [1.0_f64, 2.0, 3.0, 4.0, 5.0, 6.0] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(33_u32.to_le_bytes());
        bytes.extend(15_u32.to_le_bytes());
        for value in trailing {
            bytes.extend(value.to_le_bytes());
        }
        bytes
    }

    #[test]
    fn compact_graphics_face_stores_one_trailing_value() {
        let compact = legacy_graphics_face_fixture(&[16]);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&compact, &arena, &DecodePolicy::default())
            .expect("synthetic graphics face fits policy");
        let face = parse_graphics_face(root, 10).expect("compact graphics face parses");
        assert_eq!(face.styles.index(), 3);
        assert_eq!(face.surface.index(), 8);
        assert_eq!(face.parent.index(), 9);
        assert_eq!(face.edge_references.references().len(), 1);
        assert_eq!(face.key, 15);
        assert_eq!(face.values, [16, 0]);
        let (_, root) = DecodeContext::from_root_bytes(&compact, &arena, &DecodePolicy::default())
            .expect("synthetic graphics face fits policy");
        let face = parse_graphics_face(root, 12).expect("version 12 graphics face parses");
        assert_eq!(face.values, [16, 0]);
        assert!(parse_graphics_face(root, 13).is_err());

        let legacy = legacy_graphics_face_fixture(&[16, 17]);
        let (_, root) = DecodeContext::from_root_bytes(&legacy, &arena, &DecodePolicy::default())
            .expect("synthetic graphics face fits policy");
        let face = parse_graphics_face(root, 13).expect("legacy graphics face parses");
        assert_eq!(face.key, 15);
        assert_eq!(face.values, [16, 17]);
        assert!(parse_graphics_face(root, 12).is_err());
        assert!(parse_graphics_face(root, 10).is_err());
    }

    #[test]
    fn compact_face_override_resolves_through_stored_record_positions() {
        let mut inventory = face_override_inventory_with(42, 2, 3);
        let face_id = mint::<FaceId>("inventor:test:face#1");
        let face_keys = std::collections::HashMap::from([(face_id, 42)]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let unresolved = project_bindings(&ctx, &inventory, &[], &[], &face_keys)
            .expect("face binding projection");
        assert!(unresolved.bindings.is_empty());
        inventory
            .reference_targets
            .count_segment(cadmpeg_ir::identity_key!("graphics").as_str(), [2, 4, 6]);
        let projection = project_bindings(&ctx, &inventory, &[], &[], &face_keys)
            .expect("face binding projection");
        assert!(projection.unresolved_face_overrides.is_empty());
        assert_eq!(projection.bindings.len(), 1);
    }

    fn rendering_style_fixture() -> Vec<u8> {
        rendering_style_fixture_with("d3c6130d-6c0f-4525-b268-53517ab46a78", &[0xaa, 0x55])
    }

    fn rendering_style_fixture_with(asset_guid: &str, suffix: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(7_u16.to_le_bytes());
        bytes.push(0);
        push_fields(
            &mut bytes,
            "u16:3 00*2 u16:0 u16:0 u32:1 u32:0 u32:0x80000016",
        );
        push_lp_utf16(&mut bytes, "Steel");
        push_lp_utf16(&mut bytes, "Generic material");
        bytes.extend(0_u16.to_le_bytes());
        push_lp_utf16(&mut bytes, "1:Steel");
        push_lp_utf16(&mut bytes, asset_guid);
        push_lp_utf16(&mut bytes, "InvGen-066");
        push_lp_utf16(&mut bytes, "afefc330-5e61-4e24-814f-ae810148b79d");
        push_fields(
            &mut bytes,
            "u16:0 u16:2 f0 23 1c 26 cd 46 2d 79 3e 2d 3d 21 13 bd 6b ac",
        );
        bytes.extend(suffix);
        bytes
    }

    fn color_suffix(diffuse: [f32; 4]) -> Vec<u8> {
        let mut bytes = Vec::new();
        for color in [[0.1_f32; 4], diffuse, [0.7_f32; 4], [0.0, 0.0, 0.0, 1.0]] {
            for component in color {
                bytes.extend(component.to_le_bytes());
            }
        }
        bytes.extend(60.0_f32.to_le_bytes());
        bytes
    }

    fn primary_color_fixture(diffuse: [f32; 4]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(31_u32.to_le_bytes());
        for value in 32_u16..=38 {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend([39, 40]);
        for color in [[0.1; 4], diffuse, [0.7; 4], [0.9; 4]] {
            for component in color {
                bytes.extend(component.to_le_bytes());
            }
        }
        bytes.extend(41_u16.to_le_bytes());
        bytes.extend(42_u16.to_le_bytes());
        bytes.push(43);
        bytes.extend(44_u16.to_le_bytes());
        bytes.extend(45_u16.to_le_bytes());
        bytes.push(46);
        bytes
    }

    fn overlay_wrapper_bytes(primary_ref: u32, overlay_ref: u32, tail: u32) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(2_u16.to_le_bytes());
        bytes.extend(0x3000_u16.to_le_bytes());
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend(0x1000_0000_u32.to_le_bytes());
        bytes.extend(primary_ref.to_le_bytes());
        bytes.extend(overlay_ref.to_le_bytes());
        bytes.extend(tail.to_le_bytes());
        bytes
    }

    fn style_collection_bytes(refs: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(2_u16.to_le_bytes());
        bytes.extend(0x3000_u16.to_le_bytes());
        bytes.extend(u32::try_from(refs.len()).expect("len").to_le_bytes());
        if !refs.is_empty() {
            bytes.extend(u32::try_from(refs.len()).expect("len").to_le_bytes());
            bytes.extend(0x1000_0000_u32.to_le_bytes());
            for reference in refs {
                bytes.extend(reference.to_le_bytes());
            }
        }
        bytes
    }

    fn thread_texture_bytes(resource_id: u32, style_tag: u32, density: f64) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(100_u32.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(resource_id.to_le_bytes());
        bytes.push(1);
        bytes.extend(style_tag.to_le_bytes());
        bytes.extend(density.to_le_bytes());
        bytes.extend(1.25_f64.to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());
        bytes
    }

    fn overlay_material_bytes(state: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(100_u32.to_le_bytes());
        for value in [1.0_f32; 21] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.push(state);
        bytes
    }

    fn overlay_frame_bytes(value: f64) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(100_u32.to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());
        for _ in 0..9 {
            bytes.extend(value.to_le_bytes());
        }
        bytes
    }

    fn overlay_flag_bytes(state: u16) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(100_u32.to_le_bytes());
        bytes.extend(state.to_le_bytes());
        bytes
    }

    #[test]
    fn cosmetic_thread_overlay_resolves_without_color_override_loss() {
        let mut inventory = face_override_inventory(42, true);
        inventory.graphics_primary_color_styles.clear();
        inventory.graphics_thread_overlays.push(Located::new(
            super::PmGraphicsThreadOverlay,
            crate::record_identity::RecordTypeId::from_bytes(super::GRAPHICS_OVERLAY_WRAPPER_TYPE),
            cadmpeg_ir::identity_key!("graphics").clone(),
            6,
        ));
        let projection = project_face(&inventory);
        assert!(projection.bindings.is_empty());
        assert!(projection.appearances.is_empty());
        assert!(projection.unresolved_face_overrides.is_empty());

        // An overlay wrapper alongside another style ref still fails closed.
        inventory.graphics_style_collections[0].edit(|collection| {
            collection.style_references = PmDcPairedReferenceList::new(
                Some([2, 0x1000_0000]),
                vec![
                    PmDcReference::new(7, false).expect("overlay ref"),
                    PmDcReference::new(9, false).expect("extra ref"),
                ],
            )
            .expect("paired references");
        });
        let projection = project_face(&inventory);
        assert_eq!(
            projection
                .unresolved_face_overrides
                .get(&super::UnresolvedCause::ColorStyle)
                .map(|count| count.get()),
            Some(1)
        );
    }

    #[test]
    fn collect_thread_overlays_admits_exact_shape_and_refuses_variants() {
        let record_frame = |ordinal: u32, type_id: [u8; 16], data: &'static [u8]| {
            let mut record = crate::records::RseRecordFrame::empty(type_id, ordinal);
            record.payload = View::over_retained(data);
            record
        };
        let leak = |bytes: Vec<u8>| -> &'static [u8] { Box::leak(bytes.into_boxed_slice()) };
        let wrapper = leak(overlay_wrapper_bytes(2, 3, 1));
        let primary = leak(style_collection_bytes(&[]));
        let overlay = leak(style_collection_bytes(&[4, 5, 6, 7, 8]));
        let texture = leak(thread_texture_bytes(
            super::THREAD_TEXTURE_RESOURCE_ID,
            super::THREAD_TEXTURE_STYLE_TAG,
            -20.0,
        ));
        let material = leak(overlay_material_bytes(0));
        let frame = leak(overlay_frame_bytes(1.0));
        let flag = leak(overlay_flag_bytes(1));
        let build_table = |records: Vec<crate::records::RseRecordFrame<'static>>| {
            crate::records::RseRecordTable {
                records,
                unread: Vec::new(),
                stream_trailer: View::over_retained(&[]),
            }
        };
        let token = cadmpeg_ir::identity_key!("graphics");
        let run = |table: &crate::records::RseRecordTable<'_>, version: u8| {
            let mut targets = super::RecordReferenceTargets::default();
            targets.add_segment(
                token.as_str(),
                version,
                table.records.iter().map(|r| r.ordinal),
            );
            let mut out = Vec::new();
            let ctx = crate::native::test_ctx();
            super::collect_thread_overlays(&ctx, &token, version, table, &targets, &mut out)
                .expect("collect thread overlays");
            out
        };
        let good = build_table(vec![
            record_frame(0, super::GRAPHICS_OVERLAY_WRAPPER_TYPE, wrapper),
            record_frame(1, GRAPHICS_STYLE_COLLECTION_TYPE, primary),
            record_frame(2, GRAPHICS_STYLE_COLLECTION_TYPE, overlay),
            record_frame(3, super::GRAPHICS_THREAD_TEXTURE_TYPE, texture),
            record_frame(4, super::GRAPHICS_OVERLAY_MATERIAL_TYPE, material),
            record_frame(5, super::GRAPHICS_OVERLAY_FRAME_TYPE, frame),
            record_frame(6, super::GRAPHICS_OVERLAY_FRAME_TYPE, frame),
            record_frame(7, super::GRAPHICS_OVERLAY_FLAG_TYPE, flag),
        ]);
        assert_eq!(run(&good, 25).len(), 1);
        assert!(run(&good, 14).is_empty());

        let non_empty_primary = build_table(vec![
            record_frame(0, super::GRAPHICS_OVERLAY_WRAPPER_TYPE, wrapper),
            record_frame(
                1,
                GRAPHICS_STYLE_COLLECTION_TYPE,
                leak(style_collection_bytes(&[4])),
            ),
            record_frame(2, GRAPHICS_STYLE_COLLECTION_TYPE, overlay),
            record_frame(3, super::GRAPHICS_THREAD_TEXTURE_TYPE, texture),
            record_frame(4, super::GRAPHICS_OVERLAY_MATERIAL_TYPE, material),
            record_frame(5, super::GRAPHICS_OVERLAY_FRAME_TYPE, frame),
            record_frame(6, super::GRAPHICS_OVERLAY_FRAME_TYPE, frame),
            record_frame(7, super::GRAPHICS_OVERLAY_FLAG_TYPE, flag),
        ]);
        assert!(run(&non_empty_primary, 25).is_empty());

        let bad_texture = build_table(vec![
            record_frame(0, super::GRAPHICS_OVERLAY_WRAPPER_TYPE, wrapper),
            record_frame(1, GRAPHICS_STYLE_COLLECTION_TYPE, primary),
            record_frame(2, GRAPHICS_STYLE_COLLECTION_TYPE, overlay),
            record_frame(
                3,
                super::GRAPHICS_THREAD_TEXTURE_TYPE,
                leak(thread_texture_bytes(
                    999,
                    super::THREAD_TEXTURE_STYLE_TAG,
                    -20.0,
                )),
            ),
            record_frame(4, super::GRAPHICS_OVERLAY_MATERIAL_TYPE, material),
            record_frame(5, super::GRAPHICS_OVERLAY_FRAME_TYPE, frame),
            record_frame(6, super::GRAPHICS_OVERLAY_FRAME_TYPE, frame),
            record_frame(7, super::GRAPHICS_OVERLAY_FLAG_TYPE, flag),
        ]);
        assert!(run(&bad_texture, 25).is_empty());

        let nan_texture = build_table(vec![
            record_frame(0, super::GRAPHICS_OVERLAY_WRAPPER_TYPE, wrapper),
            record_frame(1, GRAPHICS_STYLE_COLLECTION_TYPE, primary),
            record_frame(2, GRAPHICS_STYLE_COLLECTION_TYPE, overlay),
            record_frame(
                3,
                super::GRAPHICS_THREAD_TEXTURE_TYPE,
                leak(thread_texture_bytes(
                    super::THREAD_TEXTURE_RESOURCE_ID,
                    super::THREAD_TEXTURE_STYLE_TAG,
                    f64::NAN,
                )),
            ),
            record_frame(4, super::GRAPHICS_OVERLAY_MATERIAL_TYPE, material),
            record_frame(5, super::GRAPHICS_OVERLAY_FRAME_TYPE, frame),
            record_frame(6, super::GRAPHICS_OVERLAY_FRAME_TYPE, frame),
            record_frame(7, super::GRAPHICS_OVERLAY_FLAG_TYPE, flag),
        ]);
        assert!(run(&nan_texture, 25).is_empty());

        let bad_flag = build_table(vec![
            record_frame(0, super::GRAPHICS_OVERLAY_WRAPPER_TYPE, wrapper),
            record_frame(1, GRAPHICS_STYLE_COLLECTION_TYPE, primary),
            record_frame(2, GRAPHICS_STYLE_COLLECTION_TYPE, overlay),
            record_frame(3, super::GRAPHICS_THREAD_TEXTURE_TYPE, texture),
            record_frame(4, super::GRAPHICS_OVERLAY_MATERIAL_TYPE, material),
            record_frame(5, super::GRAPHICS_OVERLAY_FRAME_TYPE, frame),
            record_frame(6, super::GRAPHICS_OVERLAY_FRAME_TYPE, frame),
            record_frame(
                7,
                super::GRAPHICS_OVERLAY_FLAG_TYPE,
                leak(overlay_flag_bytes(2)),
            ),
        ]);
        assert!(run(&bad_flag, 25).is_empty());
    }

    #[test]
    fn rendering_style_reads_suffix_colors_at_version_16() {
        let build_v16 = |suffix: &[u8]| {
            let mut bytes = Vec::new();
            bytes.extend_from_slice(&0_u32.to_le_bytes()); // header_value
            bytes.extend_from_slice(&1_u16.to_le_bytes()); // header_id
            bytes.push(0); // state
            bytes.extend_from_slice(&4_u16.to_le_bytes()); // flags
            bytes.extend_from_slice(&0_u16.to_le_bytes()); // value 0
            bytes.extend_from_slice(&0_u16.to_le_bytes()); // value 1
            bytes.extend_from_slice(&1_u32.to_le_bytes()); // default_state
            bytes.extend_from_slice(&0_u32.to_le_bytes()); // value
            bytes.extend_from_slice(&0x8000_0001_u32.to_le_bytes()); // name_reference
            for text in ["Metal", "", "1:Metal\n"] {
                let units = text.encode_utf16().collect::<Vec<_>>();
                bytes.extend_from_slice(
                    &u32::try_from(units.len())
                        .expect("text length fits u32")
                        .to_le_bytes(),
                );
                for unit in units {
                    bytes.extend_from_slice(&unit.to_le_bytes());
                }
                if text.is_empty() {
                    bytes.extend_from_slice(&0_u16.to_le_bytes()); // comment state
                }
            }
            bytes.extend_from_slice(suffix);
            bytes
        };
        let rgba: [[f32; 4]; 4] = [
            [0.2, 0.3, 0.4, 1.0],
            [0.5, 0.6, 0.25, 0.9],
            [0.7, 0.8, 0.9, 1.0],
            [0.0, 0.0, 0.0, 1.0],
        ];
        let mut suffix = Vec::new();
        for value in rgba.iter().flatten() {
            suffix.extend_from_slice(&value.to_le_bytes());
        }
        let bytes = build_v16(&suffix);
        let arena = DecodeArena::new();
        let (ctx, view) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
            .expect("synthetic v16 rendering style");
        let parsed = super::parse_rendering_style(&ctx, view, 16).expect("parse v16 style");
        assert!(parsed.extension.is_none());
        let colors = parsed.colors.expect("v16 suffix colors");
        assert_eq!(
            colors[1].map(cadmpeg_ir::scalar::FiniteBinary32::get),
            rgba[1]
        );

        let short_bytes = build_v16(&suffix[..60]);
        let (ctx, view) =
            DecodeContext::from_root_bytes(&short_bytes, &arena, &DecodePolicy::service())
                .expect("short v16 rendering style");
        let parsed = super::parse_rendering_style(&ctx, view, 16).expect("parse short v16 style");
        assert!(parsed.colors.is_none());

        let mut nan_suffix = suffix.clone();
        nan_suffix[16..20].copy_from_slice(&f32::NAN.to_le_bytes());
        let nan_bytes = build_v16(&nan_suffix);
        let (ctx, view) =
            DecodeContext::from_root_bytes(&nan_bytes, &arena, &DecodePolicy::service())
                .expect("nan v16 rendering style");
        let parsed = super::parse_rendering_style(&ctx, view, 16).expect("parse nan v16 style");
        assert!(parsed.colors.is_none());

        let v15 = super::parse_rendering_style(&ctx, view, 15);
        assert!(v15.is_err() || v15.unwrap().colors.is_none());
    }
}
