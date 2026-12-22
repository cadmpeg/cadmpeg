// SPDX-License-Identifier: Apache-2.0
//! Typed `PmApp` document-default and rendering-style records.

use std::collections::BTreeMap;
use std::num::NonZeroUsize;

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId, FaceId, IdentityKey};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::Color;

use crate::assembly::count_unresolved;
use crate::pmdc::{PmDcPairedReferenceList, PmDcReference};
use crate::record_identity::{Located, RecordIdentity};
use crate::record_issue::{RecordIssue, RecordIssueFamily};
use crate::rse::{
    RecordFrameState, RecordReferenceTargets, RseInventory, SegmentBulkState, SegmentKind,
};

const DEFAULT_STYLE_TYPE: [u8; 16] = [
    0xcd, 0xec, 0xfb, 0x11, 0xd1, 0x11, 0x6b, 0x25, 0x00, 0x08, 0xeb, 0xbb, 0x21, 0xed, 0xdc, 0x09,
];
const RENDERING_STYLE_TYPE: [u8; 16] = [
    0x6f, 0xd8, 0x59, 0x67, 0xd2, 0x11, 0x38, 0x78, 0x60, 0x00, 0x94, 0xb7, 0x0b, 0x02, 0xec, 0xb0,
];
const GRAPHICS_FACE_TYPE: [u8; 16] = [
    0xa3, 0xe9, 0x94, 0x51, 0xd2, 0x11, 0x9b, 0x28, 0x60, 0x00, 0x6a, 0xb7, 0x2c, 0x39, 0xcd, 0xb0,
];
const GRAPHICS_STYLE_COLLECTION_TYPE: [u8; 16] = [
    0x07, 0x86, 0xeb, 0x48, 0xd2, 0x11, 0x0c, 0x07, 0x60, 0x00, 0xf9, 0x9a, 0xc5, 0x36, 0x1a, 0xb0,
];
const GRAPHICS_PRIMARY_COLOR_STYLE_TYPE: [u8; 16] = [
    0x0f, 0x56, 0x48, 0xaf, 0xd4, 0x11, 0xc7, 0x8d, 0x10, 0x00, 0xd5, 0x8d, 0xc0, 0x4a, 0x0a, 0xb5,
];

#[derive(Debug)]
pub(crate) struct PresentationInventory<'a> {
    pub(crate) default_styles: Vec<Located<PmAppDefaultStyle<'a>>>,
    pub(crate) rendering_styles: Vec<Located<PmAppRenderingStyle<'a>>>,
    pub(crate) graphics_faces: Vec<Located<PmGraphicsFace>>,
    pub(crate) graphics_style_collections: Vec<Located<PmGraphicsStyleCollection>>,
    pub(crate) graphics_primary_color_styles: Vec<Located<PmGraphicsPrimaryColorStyle>>,
    pub(crate) issues: Vec<RecordIssue>,
    pub(crate) reference_targets: RecordReferenceTargets,
}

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

#[derive(Debug)]
pub(crate) struct PmAppRenderingStyle<'a> {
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
    pub(crate) extension: Option<RenderingStyleExtension>,
    /// The style's own color vectors, read from the start of the suffix when
    /// the extension is present. The four vectors are the ambient, diffuse,
    /// specular, and emissive channels, in that order.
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

pub(crate) struct PresentationProjection {
    pub(crate) appearances: Vec<Appearance>,
    pub(crate) bindings: Vec<AppearanceBinding>,
    pub(crate) unresolved_defaults: usize,
    /// Appearances projected from `PmGraphics` primary-color styles.
    pub(crate) face_color_appearances: usize,
    pub(crate) additional_style_bindings: usize,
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

/// The id of the native record of the document-default style at `identity`.
pub(crate) fn default_style_id(identity: &RecordIdentity) -> String {
    format!(
        "inventor:presentation:default-style#{}-{}",
        identity.segment_token, identity.record_ordinal
    )
}

/// The id of the native record of the graphics face at `identity`.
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
            unresolved_defaults: usize::from(!inventory.default_styles.is_empty()),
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
            unresolved_defaults: 1,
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
        unresolved_defaults: 0,
        unresolved_face_overrides: BTreeMap::new(),
    };
    let appearance = match matches.as_slice() {
        [only] => only.id.clone(),
        [] => {
            // No catalog entry joins the style: its own stored diffuse vector
            // supplies the default appearance.
            let Some(colors) = style.colors else {
                projection.unresolved_defaults = 1;
                return Ok(projection);
            };
            let [r, g, b, a] = colors[1].map(cadmpeg_ir::scalar::FiniteBinary32::get);
            let Some(color) = Color::new(f64::from(r), f64::from(g), f64::from(b), f64::from(a))
            else {
                projection.unresolved_defaults = 1;
                return Ok(projection);
            };
            ctx.charge_entities(1, "project Inventor default appearance")?;
            let id = AppearanceId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "presentation", "default-color"),
                style.identity.key()?,
            );
            projection.appearances.push(Appearance {
                id: id.clone(),
                name: Some(style.name.clone()),
                asset_guid: None,
                library_id: None,
                visual_guid: None,
                physical_token: None,
                schema: Some("InventorRenderingStyle".into()),
                category: None,
                base_color: Some(color),
                properties: BTreeMap::default(),
                textures: Vec::new(),
            });
            id
        }
        _ => {
            // An ambiguous catalog join states no unique default appearance.
            projection.unresolved_defaults = 1;
            return Ok(projection);
        }
    };
    let mut bindings = Vec::new();
    for body in bodies {
        ctx.charge_entities(1, "project Inventor default appearance binding")?;
        bindings.push(AppearanceBinding {
            id: AppearanceBindingId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "presentation", "body-default"),
                short_digest_key(body.as_str().as_bytes()),
            ),
            target: AppearanceTarget::Body(body.clone()).into(),
            appearance: appearance.clone(),
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::default(),
            native_ref: native_record_id(default_style_id(&default.identity)),
        });
    }
    projection.bindings = bindings;
    Ok(projection)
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
    let mut key_counts = std::collections::HashMap::new();
    for key in face_keys.values() {
        *key_counts.entry(*key).or_insert(0_usize) += 1;
    }
    let mut appearance_ids = std::collections::HashMap::<(&str, u32), AppearanceId>::new();
    let mut ordered_face_keys = face_keys.iter().collect::<Vec<_>>();
    ordered_face_keys.sort_unstable_by_key(|(left, _)| *left);
    // Keep a unique face or a duplicate tombstone. Duplicate groups also keep
    // whether any record has a style, which determines the reported omission.
    let mut graphics_faces =
        std::collections::HashMap::<u64, (Option<&Located<PmGraphicsFace>>, bool)>::new();
    for face in &inventory.graphics_faces {
        let has_style = face.styles.index() != 0;
        graphics_faces
            .entry(u64::from(face.key))
            .and_modify(|(unique, any_style)| {
                *unique = None;
                *any_style |= has_style;
            })
            .or_insert((Some(face), has_style));
    }
    let mut collections = std::collections::HashMap::new();
    for collection in &inventory.graphics_style_collections {
        collections
            .entry((
                collection.identity.segment_token.as_str(),
                collection.identity.record_ordinal,
            ))
            .and_modify(|entry| *entry = None)
            .or_insert(Some(collection));
    }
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
    for (face_id, key) in ordered_face_keys {
        let Some((graphics_face, any_style)) = graphics_faces.get(key) else {
            continue;
        };
        let Some(graphics_face) = graphics_face else {
            if *any_style {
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
        if key_counts.get(key) != Some(&1) {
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
        // An empty member list stores no style. The face keeps the document default.
        if collection.style_references.references().is_empty() {
            continue;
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
        let Some(color) = Color::new(f64::from(r), f64::from(g), f64::from(b), f64::from(a)) else {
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
            projection.face_color_appearances += 1;
            projection.appearances.push(Appearance {
                id: id.clone(),
                name: None,
                asset_guid: None,
                library_id: None,
                visual_guid: None,
                physical_token: None,
                schema: Some("InventorPrimaryColorStyle".into()),
                category: None,
                base_color: Some(color),
                properties: BTreeMap::new(),
                textures: Vec::new(),
            });
            appearance_ids.insert(appearance_key, id.clone());
            id
        };
        ctx.charge_entities(1, "project Inventor face appearance binding")?;
        projection.additional_style_bindings += usize::from(additional_styles);
        projection.bindings.push(AppearanceBinding {
            id: AppearanceBindingId::compose(
                &cadmpeg_ir::identity_namespace!("inventor", "presentation", "face-override"),
                short_digest_key(face_id.as_str().as_bytes()),
            ),
            target: AppearanceTarget::Face(face_id.clone()).into(),
            appearance: appearance_id,
            precedence: None,
            source_entity_id: None,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: native_record_id(graphics_face_id(&graphics_face.identity)),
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
    let mut issues = Vec::new();
    let mut reference_targets = RecordReferenceTargets::default();
    for segment in &document.segments {
        if !matches!(segment.kind, SegmentKind::PmApp | SegmentKind::PmGraphics) {
            continue;
        }
        let Some(version) = segment.registry.map(|join| join.version_major) else {
            continue;
        };
        let SegmentBulkState::Framed(bulk) = &segment.bulk else {
            continue;
        };
        let RecordFrameState::Framed(table) = &bulk.records else {
            continue;
        };
        reference_targets.add_segment(
            segment.pair.token.as_str(),
            version,
            table.records.iter().map(|record| record.ordinal),
        );
        for record in &table.records {
            let token = segment.pair.token.key();
            let ordinal = record.ordinal;
            let parsed = match record.type_id {
                DEFAULT_STYLE_TYPE => parse_default_style(record.payload, version).map(|value| {
                    push_presentation_record(
                        &mut default_styles,
                        value,
                        record.type_id,
                        token,
                        ordinal,
                    );
                }),
                RENDERING_STYLE_TYPE => {
                    parse_rendering_style(ctx, record.payload, version).map(|value| {
                        push_presentation_record(
                            &mut rendering_styles,
                            value,
                            record.type_id,
                            token,
                            ordinal,
                        );
                    })
                }
                GRAPHICS_FACE_TYPE if segment.kind == SegmentKind::PmGraphics => {
                    parse_graphics_face(record.payload, version).map(|value| {
                        push_presentation_record(
                            &mut graphics_faces,
                            value,
                            record.type_id,
                            token,
                            ordinal,
                        );
                    })
                }
                GRAPHICS_STYLE_COLLECTION_TYPE if segment.kind == SegmentKind::PmGraphics => {
                    parse_graphics_style_collection(record.payload, version).map(|value| {
                        push_presentation_record(
                            &mut graphics_style_collections,
                            value,
                            record.type_id,
                            token,
                            ordinal,
                        );
                    })
                }
                GRAPHICS_PRIMARY_COLOR_STYLE_TYPE if segment.kind == SegmentKind::PmGraphics => {
                    parse_graphics_primary_color_style(record.payload, version).map(|value| {
                        push_presentation_record(
                            &mut graphics_primary_color_styles,
                            value,
                            record.type_id,
                            token,
                            ordinal,
                        );
                    })
                }
                _ => continue,
            };
            if let Err(error) = parsed {
                if matches!(error, CodecError::ResourceLimit(_)) {
                    return Err(error);
                }
                ctx.charge_entities(1, "admit Inventor presentation issue")?;
                issues.push(RecordIssue {
                    family: RecordIssueFamily::Presentation,
                    segment_token: segment.pair.token.key().clone(),
                    record_ordinal: record.ordinal,
                    detail: crate::issue_detail(error)?,
                });
            }
        }
    }
    Ok(PresentationInventory {
        default_styles,
        rendering_styles,
        graphics_faces,
        graphics_style_collections,
        graphics_primary_color_styles,
        issues,
        reference_targets,
    })
}

fn push_presentation_record<T>(
    records: &mut Vec<Located<T>>,
    value: T,
    type_id: [u8; 16],
    token: &IdentityKey,
    ordinal: u32,
) {
    records.push(Located::new(
        value,
        crate::record_identity::RecordTypeId::from_bytes(type_id),
        token.clone(),
        ordinal,
    ));
}

fn parse_graphics_primary_color_style(
    source: View<'_>,
    version: u8,
) -> Result<PmGraphicsPrimaryColorStyle, CodecError> {
    let mut cursor = Cursor::new(source);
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
            *component = cursor.finite_f32("graphics primary-color component")?;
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
    let suffix = cursor.remainder()?;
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
    let mut cursor = Cursor::new(source);
    cursor.skip(
        legacy_block_len(version),
        "graphics-style collection legacy prefix",
    )?;
    let style_references = cursor.reference_list("graphics-style collection")?;
    let suffix = cursor.remainder()?;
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
    let mut cursor = Cursor::new(source);
    let header_value = cursor.u32("graphics-face header value")?;
    let header_id = cursor.u16("graphics-face header id")?;
    cursor.skip(
        legacy_block_len(version),
        "graphics-face legacy header padding",
    )?;
    let flags = cursor.u32("graphics-face flags")?;
    let styles = cursor.node_reference("graphics-face styles reference")?;
    let surface = cursor.node_reference("graphics-face surface reference")?;
    let parent = cursor.node_reference("graphics-face parent reference")?;
    let state = cursor.u32("graphics-face state")?;
    cursor.skip(
        legacy_block_len(version),
        "graphics-face legacy object padding",
    )?;
    let edge_references = cursor.reference_list("graphics-face edge list")?;
    let visibility_state = cursor.u8("graphics-face visibility state")?;
    cursor.skip(
        legacy_block_len(version) * 2,
        "graphics-face legacy visibility padding",
    )?;
    let mut bounds = [FiniteReal::ZERO; 6];
    for value in &mut bounds {
        *value = cursor.finite_f64("graphics-face bound")?;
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
    let suffix = cursor.remainder()?;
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

/// Field names of the seven related references a default style states, in
/// wire order.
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
    let mut cursor = Cursor::new(source);
    let header_value = cursor.u32("default-style header value")?;
    let header_id = cursor.u16("default-style header id")?;
    cursor.skip(
        legacy_block_len(version),
        "default-style legacy header padding",
    )?;
    let material_reference = cursor.reference("default-style material reference")?;
    let rendering_style_reference = cursor.reference("default-style rendering reference")?;
    let mut related_references = [0; RELATED_REFERENCE_FIELDS.len()];
    for (field, reference) in RELATED_REFERENCE_FIELDS
        .into_iter()
        .zip(related_references.iter_mut())
    {
        *reference = cursor.reference(field)?;
    }
    let state = cursor.u8("default-style state")?;
    // Segment major versions 12 through 15 store one more record reference
    // after the state. Major versions 11 and below, and 16 and later, do not.
    if (STATE_REFERENCE_MIN_MAJOR..=STATE_REFERENCE_MAX_MAJOR).contains(&version) {
        cursor.skip(4, "default-style state reference")?;
    }
    let terminal_reference = cursor.reference("default-style terminal reference")?;
    if version > 19 {
        cursor.zeroes(8, "default-style suffix padding")?;
    }
    let suffix = cursor.remainder()?;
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

fn parse_rendering_style<'a>(
    ctx: &DecodeContext<'a>,
    source: View<'a>,
    version: u8,
) -> Result<PmAppRenderingStyle<'a>, CodecError> {
    let mut cursor = Cursor::new(source);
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
    let name_reference = cursor.reference("rendering-style name reference")?;
    let name = cursor.utf16(ctx, "rendering-style name")?;
    let comment = if version < 17 {
        let value = cursor.utf16(ctx, "rendering-style comment")?;
        let _comment_state = cursor.u16("rendering-style comment state")?;
        value
    } else {
        String::new()
    };
    let long_name = cursor.utf16(ctx, "rendering-style long name")?;
    cursor.skip(
        legacy_block_len(version),
        "rendering-style legacy name padding",
    )?;
    let extension = if version > 16 {
        let style_state = cursor.u16("rendering-style style state")?;
        let style_label = cursor.utf16(ctx, "rendering-style text 0")?;
        let asset_guid = cursor.utf16(ctx, "rendering-style text 1")?;
        let material_id = cursor.utf16(ctx, "rendering-style text 2")?;
        let asset_library_id = cursor.utf16(ctx, "rendering-style text 3")?;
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
    let suffix = cursor.remainder()?;
    let colors = if extension.is_some() {
        suffix_colors(suffix)
    } else {
        None
    };
    Ok(PmAppRenderingStyle {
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
        extension,
        colors,
        suffix,
    })
}

/// The color quadruple at the start of a rendering-style suffix. A suffix
/// too short to hold the four vectors, or holding a non-finite component,
/// states no readable colors.
fn suffix_colors(suffix: View<'_>) -> Option<[[cadmpeg_ir::scalar::FiniteBinary32; 4]; 4]> {
    let mut source = suffix;
    let mut colors = [[cadmpeg_ir::scalar::FiniteBinary32::ZERO; 4]; 4];
    for component in colors.iter_mut().flatten() {
        let value = source.req_f32_le().ok()?;
        *component = cadmpeg_ir::scalar::FiniteBinary32::new(value)?;
    }
    Some(colors)
}

/// The first segment major version whose graphics face stores two trailing
/// values after the key.
const FACE_TWO_VALUES_MIN_MAJOR: u8 = 13;

/// The segment major versions whose default style stores a record reference
/// between the state and the terminal reference.
const STATE_REFERENCE_MIN_MAJOR: u8 = 12;
const STATE_REFERENCE_MAX_MAJOR: u8 = 15;

const fn legacy_block_len(version: u8) -> usize {
    if version <= 14 {
        4
    } else {
        0
    }
}

struct Cursor<'a> {
    source: View<'a>,
}

impl<'a> Cursor<'a> {
    const fn new(source: View<'a>) -> Self {
        Self { source }
    }

    fn take(&mut self, len: usize, field: &'static str) -> Result<&'a [u8], CodecError> {
        crate::reader::take(&mut self.source, len, field)
    }

    fn skip(&mut self, len: usize, field: &'static str) -> Result<(), CodecError> {
        self.take(len, field).map(|_| ())
    }

    fn zeroes(&mut self, len: usize, field: &'static str) -> Result<(), CodecError> {
        if self.take(len, field)?.iter().any(|byte| *byte != 0) {
            return Err(CodecError::malformed(format_args!(
                "Inventor presentation {field} is not zero-filled"
            )));
        }
        Ok(())
    }

    fn u8(&mut self, field: &'static str) -> Result<u8, CodecError> {
        crate::reader::u8(&mut self.source, field)
    }

    fn u16(&mut self, field: &'static str) -> Result<u16, CodecError> {
        crate::reader::u16(&mut self.source, field)
    }

    fn u32(&mut self, field: &'static str) -> Result<u32, CodecError> {
        crate::reader::u32(&mut self.source, field)
    }

    fn finite_f64(&mut self, field: &'static str) -> Result<FiniteReal, CodecError> {
        let value = self
            .source
            .req_f64_le()
            .map_err(|error| error.during(field))?;
        FiniteReal::new(value).ok_or_else(|| {
            CodecError::malformed(format_args!("Inventor presentation {field} is not finite"))
        })
    }

    fn finite_f32(
        &mut self,
        field: &'static str,
    ) -> Result<cadmpeg_ir::scalar::FiniteBinary32, CodecError> {
        let value = self
            .source
            .req_f32_le()
            .map_err(|error| error.during(field))?;
        cadmpeg_ir::scalar::FiniteBinary32::new(value).ok_or_else(|| {
            CodecError::malformed(format_args!("Inventor presentation {field} is not finite"))
        })
    }

    fn reference(&mut self, field: &'static str) -> Result<u32, CodecError> {
        let value = self.u32(field)?;
        if value != 0 && value & 0x8000_0000 == 0 {
            return Err(CodecError::malformed(format_args!(
                "Inventor presentation {field} lacks its reference qualifier"
            )));
        }
        Ok(value & 0x7fff_ffff)
    }

    fn node_reference(&mut self, field: &'static str) -> Result<PmDcReference, CodecError> {
        crate::reader::pmdc_reference(&mut self.source, field)
    }

    fn reference_list(
        &mut self,
        field: &'static str,
    ) -> Result<PmDcPairedReferenceList<[u32; 2]>, CodecError> {
        let mut cursor = crate::pmdc::Cursor::new(self.source);
        let list = crate::pmdc::reference_list(&mut cursor, 2, field)?;
        self.source = cursor.into_view();
        let (_, metadata, references) = list.into_parts();
        let metadata = match metadata {
            None => None,
            Some(crate::pmdc::PmDcListMetadata::U32(values)) => Some(values),
            Some(crate::pmdc::PmDcListMetadata::U16(_)) => {
                return Err(CodecError::malformed(
                    "graphics reference metadata must be u32",
                ));
            }
        };
        PmDcPairedReferenceList::new(metadata, references).ok_or_else(|| {
            CodecError::malformed("graphics reference metadata disagrees with length")
        })
    }

    fn utf16(
        &mut self,
        ctx: &DecodeContext<'_>,
        field: &'static str,
    ) -> Result<String, CodecError> {
        let units = usize::try_from(self.u32(field)?).map_err(|_| {
            CodecError::Malformed("Inventor numeric value exceeds target range".into())
        })?;
        if units > 1_048_576 {
            return Err(CodecError::malformed(format_args!(
                "Inventor presentation {field} UTF-16 length {units} exceeds 1048576"
            )));
        }
        let byte_len = units.checked_mul(2).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "Inventor presentation {field} byte length overflows"
            ))
        })?;
        let bytes = crate::reader::take(&mut self.source, byte_len, field)?;
        let mut length = bytes.len();
        while length >= 2 && bytes.get(length - 2..length) == Some(&[0, 0]) {
            length -= 2;
        }
        ctx.utf16le_text(
            &bytes[..length],
            length / 2,
            false,
            "retain Inventor PmApp UTF-16 string",
        )
    }

    fn guid(&mut self, field: &'static str) -> Result<String, CodecError> {
        let first = self.u32(field)?;
        let second = self.u16(field)?;
        let third = self.u16(field)?;
        let tail: [u8; 8] = self.source.array().ok_or_else(|| {
            CodecError::malformed(format_args!("truncated Inventor presentation {field}"))
        })?;
        Ok(format!(
            "{first:08x}-{second:04x}-{third:04x}-{:02x}{:02x}-{}",
            tail[0],
            tail[1],
            hex(&tail[2..])
        ))
    }

    fn remainder(&mut self) -> Result<View<'a>, CodecError> {
        let start = self.source.position();
        let end = self.source.end();
        self.source.seek(end).ok_or_else(|| {
            CodecError::Malformed("Inventor presentation suffix range is invalid".into())
        })?;
        self.source.child(start, end).ok_or_else(|| {
            CodecError::Malformed("Inventor presentation suffix range is invalid".into())
        })
    }
}

/// The first eight digest bytes of `bytes`, as sixteen lowercase hex digits.
///
/// A hexadecimal digit is identity-key text, so the key is built from the
/// digest bytes rather than sliced back out of a rendered string.
fn short_digest_key(bytes: &[u8]) -> cadmpeg_ir::ids::IdentityKey {
    let digest = cadmpeg_ir::hash::sha256(bytes);
    cadmpeg_ir::ids::IdentityKey::hex_byte(digest[0]).with_hex_bytes(&digest[1..8])
}

fn hex(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len() * 2);
    cadmpeg_core::text::push_lower_hex(&mut text, bytes);
    text
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::num::NonZeroUsize;

    use cadmpeg_core::decode::{DecodeArena, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::ids::AppearanceId;
    use cadmpeg_ir::scalar::FiniteReal;

    use super::{
        inventory, parse_default_style, parse_graphics_face, parse_graphics_primary_color_style,
        parse_graphics_style_collection, parse_rendering_style, project_bindings,
        project_default_bindings, Cursor, PmAppDefaultStyle, PmAppRenderingStyle, PmGraphicsFace,
        PmGraphicsPrimaryColorStyle, PmGraphicsStyleCollection, PresentationInventory,
        UnresolvedCause, DEFAULT_STYLE_TYPE, GRAPHICS_FACE_TYPE, GRAPHICS_PRIMARY_COLOR_STYLE_TYPE,
        GRAPHICS_STYLE_COLLECTION_TYPE, RENDERING_STYLE_TYPE,
    };
    use crate::container::InventorContainer;
    use crate::pmdc::{PmDcPairedReferenceList, PmDcReference};
    use crate::record_identity::Located;
    use crate::rse::{RecordFrameState, SegmentBulkState, SegmentKind};
    use crate::test_support::test_fixtures::primary_envelope_fixture;
    use crate::test_support::truncation::displayed_truncation;
    use cadmpeg_core::decode::{DecodeContext, View};
    use cadmpeg_ir::appearance::Appearance;
    use cadmpeg_ir::ids::{BodyId, FaceId};
    use cadmpeg_ir::topology::Color;

    #[test]
    fn presentation_utf16_local_ceiling_is_malformed_for_complete_payload() {
        let units = 1_048_577_u32;
        let mut bytes = units.to_le_bytes().to_vec();
        bytes.extend(std::iter::repeat_n(
            0_u8,
            usize::try_from(units).expect("length") * 2,
        ));
        crate::test_support::test_fixtures::parse(&bytes, |ctx, root| {
            let error = Cursor::new(root)
                .utf16(ctx, "name")
                .expect_err("local string ceiling");
            assert!(matches!(&error, CodecError::Malformed(detail)
                if detail.contains("UTF-16 length 1048577 exceeds 1048576")));
            assert!(ctx.resource_refusal().is_none());
        });
        crate::test_support::test_fixtures::parse(&units.to_le_bytes(), |ctx, root| {
            assert!(matches!(
                Cursor::new(root).utf16(ctx, "name"),
                Err(CodecError::Malformed(_))
            ));
        });
    }

    #[test]
    fn presentation_utf16_text_trims_trailing_nul_and_keeps_interior_nul() {
        let mut bytes = Vec::new();
        utf16(&mut bytes, "ࠀ\0A\0\0");
        crate::test_support::test_fixtures::parse(&bytes, |ctx, root| {
            assert_eq!(
                Cursor::new(root)
                    .utf16(ctx, "label")
                    .expect("trimmed text decodes"),
                "ࠀ\0A"
            );
        });
    }

    #[test]
    fn graphics_reference_lists_prove_extent() {
        let mut bytes = vec![2_u8, 0, 0, 0x30];
        bytes.extend_from_slice(&1_000_000_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 8]);
        crate::test_support::test_fixtures::parse(&bytes, |_, root| {
            assert!(matches!(
                super::Cursor::new(root).reference_list("test"),
                Err(CodecError::Malformed(_))
            ));
        });
        bytes[4..8].copy_from_slice(&1_u32.to_le_bytes());
        bytes.extend_from_slice(&[0; 4]);
        crate::test_support::test_fixtures::parse(&bytes, |_, root| {
            assert_eq!(
                super::Cursor::new(root)
                    .reference_list("test")
                    .expect("one reference")
                    .references()
                    .len(),
                1
            );
        });
    }

    #[test]
    fn presentation_projection_without_graphics_binds_nothing() {
        let inventory = super::PresentationInventory {
            default_styles: Vec::new(),
            rendering_styles: Vec::new(),
            graphics_faces: Vec::new(),
            graphics_style_collections: Vec::new(),
            graphics_primary_color_styles: Vec::new(),
            issues: Vec::new(),
            reference_targets: crate::rse::RecordReferenceTargets::default(),
        };
        let face = FaceId::mint("inventor:test:face#1").expect("face id");
        let face_keys = std::collections::HashMap::from([(face, 42)]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("build the decode context");
        assert!(
            super::project_bindings(&ctx, &inventory, &[], &[], &face_keys)
                .expect("presentation projection")
                .bindings
                .is_empty()
        );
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
            graphics_faces: Vec::new(),
            graphics_style_collections: Vec::new(),
            graphics_primary_color_styles: Vec::new(),
            issues: Vec::new(),
            reference_targets: crate::rse::RecordReferenceTargets::default(),
        };
        let appearance = Appearance {
            id: AppearanceId::mint("inventor:test:appearance#1").expect("appearance id"),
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
        let body = BodyId::mint("inventor:test:body#1").expect("body id");
        (inventory, appearance, body)
    }

    fn inventory_with_record(
        kind: SegmentKind,
        type_id: [u8; 16],
        payload: &[u8],
        policy: DecodePolicy,
    ) -> Result<(usize, Vec<crate::record_issue::RecordIssue>), CodecError> {
        let bytes = primary_envelope_fixture();
        let payload = payload.to_vec();
        let arena = DecodeArena::new();
        let (setup_ctx, source) =
            DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service())
                .expect("envelope view");
        let mut container = InventorContainer::open(&setup_ctx, source).expect("framed envelope");
        let segment = &mut container.rse.segments[0];
        segment.kind = kind;
        let SegmentBulkState::Framed(bulk) = &mut segment.bulk else {
            panic!("framed bulk fixture");
        };
        let RecordFrameState::Framed(table) = &mut bulk.records else {
            panic!("framed record fixture");
        };
        table.records[0].type_id = type_id;
        table.records[0].payload = View::over_retained(&payload);
        let (ctx, _) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).expect("input view");
        let result = inventory(&ctx, &container.rse)?;
        Ok((
            result.default_styles.len()
                + result.rendering_styles.len()
                + result.graphics_faces.len()
                + result.graphics_style_collections.len()
                + result.graphics_primary_color_styles.len(),
            result.issues,
        ))
    }

    #[test]
    fn presentation_record_forms_are_admitted() {
        let mut default = default_style_fixture();
        default.truncate(default.len() - 8);
        let mut rendering = Vec::new();
        rendering.extend_from_slice(&0u32.to_le_bytes());
        rendering.extend_from_slice(&0u16.to_le_bytes());
        rendering.push(0);
        rendering.extend_from_slice(&[0; 2 + 4 + 4 + 4 + 4]);
        utf16(&mut rendering, "a");
        utf16(&mut rendering, "b");
        rendering.extend_from_slice(&0u16.to_le_bytes());
        for _ in 0..4 {
            utf16(&mut rendering, "");
        }
        rendering.extend_from_slice(&[0; 4 + 16]);
        let mut collection = Vec::new();
        collection.extend_from_slice(&2u16.to_le_bytes());
        collection.extend_from_slice(&0x3000u16.to_le_bytes());
        collection.extend_from_slice(&0u32.to_le_bytes());
        for (kind, type_id, payload, operation) in [
            (
                SegmentKind::PmApp,
                DEFAULT_STYLE_TYPE,
                default,
                "admit Inventor default style record",
            ),
            (
                SegmentKind::PmApp,
                RENDERING_STYLE_TYPE,
                rendering,
                "admit Inventor rendering style record",
            ),
            (
                SegmentKind::PmGraphics,
                GRAPHICS_FACE_TYPE,
                graphics_face_fixture([1.0; 6]),
                "admit Inventor graphics face record",
            ),
            (
                SegmentKind::PmGraphics,
                GRAPHICS_STYLE_COLLECTION_TYPE,
                collection,
                "admit Inventor graphics style collection record",
            ),
            (
                SegmentKind::PmGraphics,
                GRAPHICS_PRIMARY_COLOR_STYLE_TYPE,
                primary_color_fixture([0.4; 4]),
                "admit Inventor graphics primary color style record",
            ),
        ] {
            let admitted = inventory_with_record(kind, type_id, &payload, DecodePolicy::service())
                .expect("presentation record is admitted");
            assert_eq!(admitted.0, 1, "{operation}");
            assert!(admitted.1.is_empty());
        }
    }

    #[test]
    fn presentation_parse_issue_refuses_entity_limit_before_push() {
        let mut policy = DecodePolicy::service();
        policy.limits.max_entities = 0;
        assert!(matches!(
            inventory_with_record(SegmentKind::PmApp, DEFAULT_STYLE_TYPE, &[], policy),
            Err(CodecError::ResourceLimit(limit))
                if limit.dimension == ResourceDimension::Entities
                    && limit.operation == "admit Inventor presentation issue"
        ));
        assert_eq!(
            inventory_with_record(
                SegmentKind::PmApp,
                DEFAULT_STYLE_TYPE,
                &[],
                DecodePolicy::service()
            )
            .expect("build the record inventory")
            .1
            .len(),
            1
        );
    }

    #[test]
    fn parses_current_default_style_and_one_based_rendering_reference() {
        let bytes = default_style_fixture();
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic default style fits policy");

        let style = parse_default_style(root, 26).expect("default style parses");

        assert_eq!(style.material_reference, 8);
        assert_eq!(style.rendering_style_reference, 9);
        assert_eq!(style.related_references, [10, 11, 12, 13, 14, 15, 16]);
        assert_eq!(style.terminal_reference, 17);
        assert!(style.suffix.window().is_empty());
    }

    #[test]
    fn rejects_nonzero_unqualified_record_reference() {
        let mut bytes = default_style_fixture();
        bytes[10..14].copy_from_slice(&9_u32.to_le_bytes());
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic default style fits policy");

        let error = parse_default_style(root, 26).expect_err("reference must be qualified");

        assert!(error.to_string().contains("lacks its reference qualifier"));
    }

    #[test]
    fn parses_current_rendering_style_asset_identity_and_retains_suffix() {
        let bytes = rendering_style_fixture();
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic rendering style fits policy");

        let style = parse_rendering_style(&ctx, root, 26).expect("rendering style parses");

        assert_eq!(style.name, "Steel");
        let extension = style
            .extension
            .as_ref()
            .expect("version 26 stores the rendering-style extension");
        assert_eq!(extension.style_label, "1:Steel");
        assert_eq!(extension.asset_guid, "d3c6130d-6c0f-4525-b268-53517ab46a78");
        assert_eq!(extension.material_id, "InvGen-066");
        assert_eq!(
            extension.asset_library_id,
            "afefc330-5e61-4e24-814f-ae810148b79d"
        );
        assert_eq!(style.suffix.window(), &[0xaa, 0x55]);
        assert!(style.colors.is_none());
    }

    #[test]
    fn parses_rendering_style_own_color_quadruple_from_the_suffix() {
        let bytes = rendering_style_fixture_with("", &color_suffix([0.2, 0.4, 0.6, 0.8]));
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic rendering style fits policy");

        let style = parse_rendering_style(&ctx, root, 26).expect("rendering style parses");

        let colors = style.colors.expect("the suffix holds a color quadruple");
        assert_eq!(
            colors[0].map(cadmpeg_ir::scalar::FiniteBinary32::get),
            [0.1_f32; 4]
        );
        assert_eq!(
            colors[1].map(cadmpeg_ir::scalar::FiniteBinary32::get),
            [0.2_f32, 0.4_f32, 0.6_f32, 0.8_f32]
        );
        assert_eq!(
            colors[3].map(cadmpeg_ir::scalar::FiniteBinary32::get),
            [0.0, 0.0, 0.0, 1.0]
        );
    }

    #[test]
    fn rendering_style_suffix_too_short_for_the_quadruple_states_no_colors() {
        let bytes = rendering_style_fixture_with("", &[0xaa, 0x55]);
        let arena = DecodeArena::new();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic rendering style fits policy");

        let style = parse_rendering_style(&ctx, root, 26).expect("rendering style parses");

        assert!(style.colors.is_none());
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
            graphics_faces: Vec::new(),
            graphics_style_collections: Vec::new(),
            graphics_primary_color_styles: Vec::new(),
            issues: Vec::new(),
            reference_targets: crate::rse::RecordReferenceTargets::default(),
        };
        let appearance = Appearance {
            id: AppearanceId::mint("inventor:test:appearance#1").expect("identity grammar"),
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
            &[BodyId::mint("inventor:test:body#1").expect("identity grammar")],
        )
        .expect("default binding projection");

        assert_eq!(projection.unresolved_defaults, 0);
        let [binding] = projection.bindings.as_slice() else {
            panic!("one body binding must be projected");
        };
        assert_eq!(
            binding.appearance,
            AppearanceId::mint("inventor:test:appearance#1").expect("identity grammar")
        );
        assert_eq!(
            binding.target,
            AppearanceTarget::Body(BodyId::mint("inventor:test:body#1").expect("identity grammar"))
                .into()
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
            graphics_faces: Vec::new(),
            graphics_style_collections: Vec::new(),
            graphics_primary_color_styles: Vec::new(),
            issues: Vec::new(),
            reference_targets: crate::rse::RecordReferenceTargets::default(),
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
        let body = BodyId::mint("inventor:test:body#1").expect("identity grammar");

        let projection =
            project_default_bindings(&ctx, &inventory, &[], std::slice::from_ref(&body))
                .expect("default binding projection");

        assert_eq!(projection.unresolved_defaults, 0);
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
    fn default_binding_without_readable_style_colors_stays_unresolved() {
        let arena = DecodeArena::new();
        let default_bytes = default_style_fixture();
        let style_bytes = rendering_style_fixture_with("", &[0xaa, 0x55]);
        let inventory = parse_default_and_style(&arena, &default_bytes, &style_bytes);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let body = BodyId::mint("inventor:test:body#1").expect("identity grammar");

        let projection = project_default_bindings(&ctx, &inventory, &[], &[body])
            .expect("default binding projection");

        assert_eq!(projection.unresolved_defaults, 1);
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
        let body = BodyId::mint("inventor:test:body#1").expect("identity grammar");

        let projection = project_default_bindings(&ctx, &inventory, &appearances, &[body])
            .expect("default binding projection");

        assert_eq!(projection.unresolved_defaults, 1);
        assert!(projection.bindings.is_empty());
        assert!(projection.appearances.is_empty());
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

    /// A current graphics-face record with qualified references and `bounds`.
    fn graphics_face_fixture(bounds: [f64; 6]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(4_u32.to_le_bytes());
        bytes.extend(5_u16.to_le_bytes());
        bytes.extend(6_u32.to_le_bytes());
        for reference in 7_u32..=9 {
            bytes.extend((reference | 0x8000_0000).to_le_bytes());
        }
        bytes.extend(10_u32.to_le_bytes());
        bytes.extend(2_u16.to_le_bytes());
        bytes.extend(0x3000_u16.to_le_bytes());
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend(11_u32.to_le_bytes());
        bytes.extend(12_u32.to_le_bytes());
        bytes.extend(0x8000_000d_u32.to_le_bytes());
        bytes.extend(0x8000_000e_u32.to_le_bytes());
        bytes.push(1);
        for value in bounds {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(15_u32.to_le_bytes());
        bytes.extend(16_u32.to_le_bytes());
        bytes.extend(17_u32.to_le_bytes());
        bytes
    }

    #[test]
    fn parses_current_graphics_face_with_qualified_references() {
        let bytes = graphics_face_fixture([1.0, 2.0, 3.0, 4.0, 5.0, 6.0]);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic graphics face fits policy");

        let face = parse_graphics_face(root, 26).expect("graphics face parses");

        assert_eq!(face.styles.index(), 7);
        assert!(face.styles.qualified());
        assert_eq!(face.surface.index(), 8);
        assert!(face.surface.qualified());
        assert_eq!(face.parent.index(), 9);
        assert!(face.parent.qualified());
        assert_eq!(
            face.edge_references.references(),
            [
                PmDcReference::new(13, true).expect("test reference index fits 31 bits"),
                PmDcReference::new(14, true).expect("test reference index fits 31 bits")
            ]
        );
        assert_eq!(face.edge_references.metadata().copied(), Some([11, 12]));
        assert_eq!(
            FiniteReal::raw_array(face.bounds),
            [1.0, 2.0, 3.0, 4.0, 5.0, 6.0]
        );
        assert_eq!(face.key, 15);
        assert_eq!(face.values, [16, 17]);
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
    fn parses_current_graphics_style_collection() {
        let mut bytes = Vec::new();
        bytes.extend(2_u16.to_le_bytes());
        bytes.extend(0x3000_u16.to_le_bytes());
        bytes.extend(2_u32.to_le_bytes());
        bytes.extend(21_u32.to_le_bytes());
        bytes.extend(22_u32.to_le_bytes());
        bytes.extend(0x8000_0017_u32.to_le_bytes());
        bytes.extend(24_u32.to_le_bytes());
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic graphics style collection fits policy");

        let styles =
            parse_graphics_style_collection(root, 26).expect("graphics style collection parses");

        assert_eq!(
            styles.style_references.references(),
            [
                PmDcReference::new(23, true).expect("test reference index fits 31 bits"),
                PmDcReference::new(24, false).expect("test reference index fits 31 bits")
            ]
        );
        assert_eq!(styles.style_references.metadata().copied(), Some([21, 22]));
    }

    #[test]
    fn parses_current_graphics_primary_color_style() {
        let bytes = primary_color_fixture([0.2, 0.4, 0.6, 0.8]);
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic primary-color style fits policy");

        let style = parse_graphics_primary_color_style(root, 26)
            .expect("graphics primary-color style parses");

        assert_eq!(style.header_value, 31);
        assert_eq!(style.controls, [32, 33, 34, 35, 36, 37, 38]);
        assert_eq!(style.color_header, [39, 40]);
        assert_eq!(
            style.colors[1].map(cadmpeg_ir::scalar::FiniteBinary32::get),
            [0.2, 0.4, 0.6, 0.8]
        );
        assert_eq!(style.color_tail, [41, 42]);
        assert_eq!(style.state, 43);
        assert_eq!(style.values, [44, 45]);
        assert_eq!(style.terminal_state, 46);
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

    /// A face at ordinal 2, a style collection at 4, and a primary-color
    /// style at 6, with the face `styles` index and the collection `style_index`.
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
            default_styles: Vec::new(),
            rendering_styles: Vec::new(),
            graphics_faces: vec![face],
            graphics_style_collections: vec![collection],
            graphics_primary_color_styles: vec![style],
            issues: Vec::new(),
            reference_targets: crate::rse::RecordReferenceTargets::default(),
        }
    }

    #[test]
    fn projects_face_override_through_native_key_and_style_graph() {
        let inventory = face_override_inventory(42, true);
        let face_id = FaceId::mint("inventor:test:face#1").expect("identity grammar");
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
        let face_id = FaceId::mint("inventor:test:face#1").expect("identity grammar");
        let face_keys = std::collections::HashMap::from([(face_id, 42)]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projection = project_bindings(&ctx, &inventory, &[], &[], &face_keys)
            .expect("face binding projection");
        assert_eq!(projection.bindings.len(), 1);
        assert_eq!(projection.additional_style_bindings, 1);
        assert!(projection.unresolved_face_overrides.is_empty());
    }

    #[test]
    fn empty_style_collection_keeps_the_document_default() {
        let mut inventory = face_override_inventory(42, true);
        inventory.graphics_style_collections[0].edit(|collection| {
            collection.style_references =
                PmDcPairedReferenceList::new(None, Vec::new()).expect("empty style list");
        });
        let face_id = FaceId::mint("inventor:test:face#1").expect("identity grammar");
        let face_keys = std::collections::HashMap::from([(face_id, 42)]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projection = project_bindings(&ctx, &inventory, &[], &[], &face_keys)
            .expect("empty collection projection");
        assert!(projection.bindings.is_empty());
        assert!(projection.appearances.is_empty());
        assert_eq!(projection.additional_style_bindings, 0);
        assert!(projection.unresolved_face_overrides.is_empty());
    }

    #[test]
    fn unstyled_face_has_no_channel_assumption() {
        let inventory = face_override_inventory(42, false);
        let face_id = FaceId::mint("inventor:test:face#1").expect("identity grammar");
        let face_keys = std::collections::HashMap::from([(face_id, 42)]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projection = project_bindings(&ctx, &inventory, &[], &[], &face_keys)
            .expect("face binding projection");
        assert!(projection.bindings.is_empty());
        assert_eq!(projection.additional_style_bindings, 0);
    }

    #[test]
    fn invalid_diffuse_color_has_no_transferred_channel_assumption() {
        let mut inventory = face_override_inventory(42, true);
        inventory.graphics_primary_color_styles[0].edit(|style| {
            style.colors[1][0] = cadmpeg_ir::scalar::FiniteBinary32::new(-0.5)
                .expect("finite synthetic color component");
        });
        let face_id = FaceId::mint("inventor:test:face#1").expect("identity grammar");
        let face_keys = std::collections::HashMap::from([(face_id, 42)]);
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projection = project_bindings(&ctx, &inventory, &[], &[], &face_keys)
            .expect("face binding projection");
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
        let face_id = FaceId::mint("inventor:test:face#1").expect("identity grammar");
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
    fn face_binding_projection_indexes_large_unstyled_inventory() {
        let mut inventory = face_override_inventory(42, true);
        inventory.graphics_faces.clear();
        let mut face_keys = std::collections::HashMap::new();
        for key in 0..4096_u32 {
            let mut source = face_override_inventory(key, false);
            let face = source
                .graphics_faces
                .pop()
                .expect("synthetic graphics face");
            inventory.graphics_faces.push(face);
            face_keys.insert(
                FaceId::mint(format!("inventor:test:face#{key}")).expect("identity grammar"),
                u64::from(key),
            );
        }
        let arena = DecodeArena::new();
        let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
            .expect("projection context");
        let projection = project_bindings(&ctx, &inventory, &[], &[], &face_keys)
            .expect("indexed face projection");
        assert!(projection.bindings.is_empty());
        assert!(projection.appearances.is_empty());
        assert!(projection.unresolved_face_overrides.is_empty());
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
            let face_keys = std::collections::HashMap::from([(
                FaceId::mint("inventor:test:face#1").expect("identity grammar"),
                42,
            )]);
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

    /// A graphics-face record of a segment major version at or below 14, with
    /// the four-byte legacy blocks and the `trailing` values after the key.
    fn legacy_graphics_face_fixture(trailing: &[u32]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(4_u32.to_le_bytes());
        bytes.extend(5_u16.to_le_bytes());
        bytes.extend(6_u32.to_le_bytes());
        bytes.extend(7_u32.to_le_bytes());
        for reference in [3_u32, 8, 9] {
            bytes.extend((reference | 0x8000_0000).to_le_bytes());
        }
        bytes.extend(10_u32.to_le_bytes());
        bytes.extend(30_u32.to_le_bytes());
        bytes.extend(2_u16.to_le_bytes());
        bytes.extend(0x3000_u16.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(11_u32.to_le_bytes());
        bytes.extend(12_u32.to_le_bytes());
        bytes.extend(0x8000_000d_u32.to_le_bytes());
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

    /// A default-style record of a segment major version at or below 14, with
    /// or without the record reference after the state.
    fn legacy_default_style_fixture(state_reference: bool) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes());
        bytes.extend(6_u32.to_le_bytes());
        for reference in 8_u32..=16 {
            bytes.extend((reference | 0x8000_0000).to_le_bytes());
        }
        bytes.push(1);
        if state_reference {
            bytes.extend(0x8000_0011_u32.to_le_bytes());
        }
        bytes.extend(0x8000_0012_u32.to_le_bytes());
        bytes
    }

    #[test]
    fn compact_default_style_stores_no_state_reference() {
        let arena = DecodeArena::new();
        for (version, state_reference) in [(10, false), (11, false), (12, true), (13, true)] {
            let bytes = legacy_default_style_fixture(state_reference);
            let (_, root) =
                DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
                    .expect("synthetic default style fits policy");
            let style = parse_default_style(root, version).expect("default style parses");
            assert_eq!(style.material_reference, 8);
            assert_eq!(style.rendering_style_reference, 9);
            assert_eq!(style.related_references, [10, 11, 12, 13, 14, 15, 16]);
            assert_eq!(style.state, 1);
            assert_eq!(style.terminal_reference, 0x12);
            assert!(style.suffix.window().is_empty());
        }
        let bytes = legacy_default_style_fixture(false);
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic default style fits policy");
        assert!(parse_default_style(root, 12).is_err());
        assert!(parse_default_style(root, 13).is_err());
        let bytes = legacy_default_style_fixture(true);
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic default style fits policy");
        assert!(parse_default_style(root, 11).is_err());
    }

    #[test]
    fn version_15_default_style_stores_the_state_reference_without_the_legacy_word() {
        let mut bytes = Vec::new();
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(1_u16.to_le_bytes());
        for reference in 8_u32..=16 {
            bytes.extend((reference | 0x8000_0000).to_le_bytes());
        }
        bytes.push(1);
        bytes.extend(0x8000_0011_u32.to_le_bytes());
        bytes.extend(0x8000_0012_u32.to_le_bytes());
        let arena = DecodeArena::new();
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic default style fits policy");
        let style = parse_default_style(root, 15).expect("version 15 default style parses");
        assert_eq!(style.material_reference, 8);
        assert_eq!(style.rendering_style_reference, 9);
        assert_eq!(style.related_references, [10, 11, 12, 13, 14, 15, 16]);
        assert_eq!(style.state, 1);
        assert_eq!(style.terminal_reference, 0x12);
        assert!(style.suffix.window().is_empty());
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic default style fits policy");
        assert!(parse_default_style(root, 14).is_err());
        let (_, root) = DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::default())
            .expect("synthetic default style fits policy");
        assert!(parse_default_style(root, 16).is_err());
    }

    #[test]
    fn compact_face_override_resolves_through_stored_record_positions() {
        // The face is at ordinal 2, the collection at 4, and the style at 6.
        // With stored records at ordinals 2, 4, and 6, the collection is the
        // second and the style the third stored record.
        let mut inventory = face_override_inventory_with(42, 2, 3);
        let face_id = FaceId::mint("inventor:test:face#1").expect("identity grammar");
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
        bytes.extend(3_u16.to_le_bytes());
        bytes.extend([0; 2]);
        bytes.extend(0_u16.to_le_bytes());
        bytes.extend(0_u16.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend(0_u32.to_le_bytes());
        bytes.extend(0x8000_0016_u32.to_le_bytes());
        utf16(&mut bytes, "Steel");
        utf16(&mut bytes, "Generic material");
        bytes.extend(0_u16.to_le_bytes());
        utf16(&mut bytes, "1:Steel");
        utf16(&mut bytes, asset_guid);
        utf16(&mut bytes, "InvGen-066");
        utf16(&mut bytes, "afefc330-5e61-4e24-814f-ae810148b79d");
        bytes.extend(0_u16.to_le_bytes());
        bytes.extend(2_u16.to_le_bytes());
        bytes.extend([
            0xf0, 0x23, 0x1c, 0x26, 0xcd, 0x46, 0x2d, 0x79, 0x3e, 0x2d, 0x3d, 0x21, 0x13, 0xbd,
            0x6b, 0xac,
        ]);
        bytes.extend(suffix);
        bytes
    }

    /// A suffix holding the four color vectors and a shininess value.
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

    fn utf16(bytes: &mut Vec<u8>, value: &str) {
        let units = value.encode_utf16().collect::<Vec<_>>();
        bytes.extend((u32::try_from(units.len()).expect("fixture value fits u32")).to_le_bytes());
        for unit in units {
            bytes.extend(unit.to_le_bytes());
        }
    }

    #[test]
    fn truncated_presentation_reads_name_the_field() {
        let empty = &[];
        for (field, text) in [
            (
                "graphics primary-color state",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).u8("graphics primary-color state"),
                ),
            ),
            (
                "graphics-face header id",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).u16("graphics-face header id"),
                ),
            ),
            (
                "graphics-face key",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).u32("graphics-face key"),
                ),
            ),
            (
                "graphics-face bound",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).finite_f64("graphics-face bound"),
                ),
            ),
            (
                "graphics primary-color component",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty))
                        .finite_f32("graphics primary-color component"),
                ),
            ),
            (
                "graphics-face legacy object padding",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty))
                        .take(4, "graphics-face legacy object padding"),
                ),
            ),
            (
                "default-style suffix padding",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty))
                        .zeroes(8, "default-style suffix padding"),
                ),
            ),
            (
                "default-style material reference",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty))
                        .reference("default-style material reference"),
                ),
            ),
            (
                "graphics-face styles reference",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty))
                        .node_reference("graphics-face styles reference"),
                ),
            ),
            (
                "rendering-style guid",
                displayed_truncation(
                    Cursor::new(View::over_retained(empty)).guid("rendering-style guid"),
                ),
            ),
        ] {
            assert_eq!(
                text,
                format!("truncated input during {field} at space 0 offset 0")
            );
        }
    }

    #[test]
    fn a_truncated_graphics_record_names_the_field_it_stopped_in() {
        let mut bytes = Vec::new();
        bytes.extend(31_u32.to_le_bytes());
        bytes.extend(32_u16.to_le_bytes());
        assert_eq!(
            displayed_truncation(parse_graphics_primary_color_style(
                View::over_retained(&bytes),
                26
            )),
            "truncated input during graphics primary-color control at space 0 offset 6"
        );
    }
}
