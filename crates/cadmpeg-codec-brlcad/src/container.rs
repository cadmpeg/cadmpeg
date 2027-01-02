// SPDX-License-Identifier: Apache-2.0
//! BRL-CAD v4 and v5 container detection, opening, and `cadmpeg inspect`
//! summary.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::BTreeMap;

use cadmpeg_core::container::{ContainerEntry, ContainerRole, EntryStorage, VerbatimLabel};
use cadmpeg_core::decode::{u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::unknown::part::GivenUpPart;
use cadmpeg_ir::{ContainerKind, ContainerSummary};

use crate::dialect::{self, BrlcadDialect};
use crate::v4::{self, ParsedV4, GRANULE_LEN, MAX_V4_SCAN_WORK};
use crate::v5::{
    self, ParsedV5, V5BrlcadMinor, V5MajorType, V5ObjectPayload, BOT_MODE_PLATE,
    BOT_MODE_PLATE_NOCOS, BOT_MODE_SOLID, BOT_MODE_SURFACE, BOT_ORIENT_CCW, BOT_ORIENT_CW,
    BOT_ORIENT_UNORIENTED, MAX_V5_SCAN_WORK,
};

/// Maximum object entries emitted into `ContainerSummary` for `cadmpeg inspect`.
// resource-cap: MAX_INSPECT_ENTRIES = 2
const MAX_INSPECT_ENTRIES: usize = 4_096;

/// Parsed BRL-CAD v5 or v4 database.
pub(crate) enum OpenedBrlcad {
    V5 {
        parsed: ParsedV5,
        losses: Vec<LossNote>,
        given_up: Vec<GivenUpPart>,
    },
    V4 {
        parsed: ParsedV4,
        losses: Vec<LossNote>,
    },
}

/// Prefix detection for BRL-CAD v5 and v4 `.g` databases.
pub(crate) fn detect(prefix: View<'_>) -> Confidence {
    let bytes = prefix.window();
    if v5::looks_like_v5_header(bytes) || v4::looks_like_v4_header(bytes) {
        Confidence::High
    } else {
        Confidence::No
    }
}

/// Whole-input detection for BRL-CAD v5 and v4 `.g` databases.
pub(crate) fn detect_whole(root: View<'_>) -> Confidence {
    detect(root)
}

/// Opens and parses a BRL-CAD v5 or v4 database under bounded work budgets.
pub(crate) fn open(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<OpenedBrlcad, CodecError> {
    let bytes = root.window();
    if v5::looks_like_v5_header(bytes) {
        let mut losses = Vec::new();
        let mut given_up = Vec::new();
        let budget = WorkBudget::new(MAX_V5_SCAN_WORK);
        let parsed = v5::parse_v5(ctx, root, &budget, &mut losses, &mut given_up)?;
        return Ok(OpenedBrlcad::V5 {
            parsed,
            losses,
            given_up,
        });
    }
    if v4::looks_like_v4_header(bytes) {
        let mut losses = Vec::new();
        let budget = WorkBudget::new(MAX_V4_SCAN_WORK);
        let parsed = v4::parse_v4(root, &budget, &mut losses)?;
        return Ok(OpenedBrlcad::V4 { parsed, losses });
    }
    Err(CodecError::WrongFormat(
        "input is neither a BRL-CAD v5 nor a BRL-CAD v4 geometry database".into(),
    ))
}

/// Builds a classified [`ContainerSummary`] for `cadmpeg inspect`.
pub(crate) fn summary(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
) -> Result<ContainerSummary, CodecError> {
    let opened = open(ctx, root)?;
    match opened {
        OpenedBrlcad::V5 { parsed, losses, .. } => Ok(summary_v5(&parsed, losses)),
        OpenedBrlcad::V4 { parsed, losses } => summary_v4(&parsed, losses),
    }
}

fn summary_v5(parsed: &ParsedV5, losses: Vec<LossNote>) -> ContainerSummary {
    let mut declared = vec![
        (cadmpeg_core::nonblank_const!("version"), "5".to_owned()),
        (
            cadmpeg_core::nonblank_const!("records"),
            parsed.total_record_count.to_string(),
        ),
        (
            cadmpeg_core::nonblank_const!("objects"),
            parsed.objects.len().to_string(),
        ),
    ];
    if let Some(ref title) = parsed.global.title {
        declared.push((cadmpeg_core::nonblank_const!("title"), title.clone()));
    }
    if let Some(label) = parsed.global.unit_label {
        declared.push((cadmpeg_core::nonblank_const!("units"), label.to_owned()));
    }

    let mut entries = Vec::new();
    if parsed.global.present {
        let mut global_attrs = BTreeMap::new();
        if let Some(ref title) = parsed.global.title {
            global_attrs.insert("title".to_owned(), title.clone());
        }
        if let Some(ref units) = parsed.global.units_raw {
            global_attrs.insert("units".to_owned(), units.clone());
        }
        if let Some(label) = parsed.global.unit_label {
            global_attrs.insert("local_unit".to_owned(), label.to_owned());
        }
        if parsed.global.regionid_colortable_raw.is_some() {
            global_attrs.insert(
                "regionid_colortable_entries".to_owned(),
                parsed.global.regionid_colortable_entries.to_string(),
            );
        }
        entries.push(ContainerEntry {
            name: "_GLOBAL".to_owned(),
            role: ContainerRole::Metadata,
            storage: EntryStorage::verbatim(VerbatimLabel::None, 0),
            attributes: global_attrs,
        });
    }

    for (idx, obj) in parsed.objects.iter().take(MAX_INSPECT_ENTRIES).enumerate() {
        let mut attrs = BTreeMap::new();
        attrs.insert("major_type".to_owned(), obj.major_type.label().to_owned());
        let minor_label = obj.brlcad_minor.map_or("NONE", V5BrlcadMinor::label);
        attrs.insert("minor_type".to_owned(), minor_label.to_owned());
        attrs.insert("minor_code".to_owned(), obj.minor_raw.to_string());
        if obj.body_bytes > 0 {
            attrs.insert("body_bytes".to_owned(), obj.body_bytes.to_string());
        }
        if obj.is_region() {
            attrs.insert("region".to_owned(), "true".to_owned());
        }
        match &obj.payload {
            V5ObjectPayload::Bot(bot) => {
                attrs.insert("bot_mode".to_owned(), bot_mode_label(bot.mode).to_owned());
                attrs.insert(
                    "bot_orientation".to_owned(),
                    bot_orientation_label(bot.orientation).to_owned(),
                );
                attrs.insert("bot_flags".to_owned(), format!("0x{:04x}", bot.flags));
                attrs.insert("bot_vertices".to_owned(), bot.vertices.len().to_string());
                attrs.insert("bot_faces".to_owned(), bot.faces.len().to_string());
            }
            V5ObjectPayload::Combination(comb) => {
                attrs.insert("comb_leaves".to_owned(), comb.leaves.len().to_string());
                attrs.insert("comb_matrices".to_owned(), comb.matrices.len().to_string());
                attrs.insert("comb_unions".to_owned(), comb.union_op_count.to_string());
            }
            V5ObjectPayload::CsgPrimitive(prim) => {
                attrs.insert("csg_primitive".to_owned(), prim.label().to_owned());
            }
            V5ObjectPayload::ExtendedPrimitive(prim) => {
                attrs.insert("csg_primitive".to_owned(), prim.label().to_owned());
            }
            V5ObjectPayload::Pnts(pc) => {
                attrs.insert("pnts_count".to_owned(), pc.positions.len().to_string());
                attrs.insert("pnts_type".to_owned(), pc.point_type.to_string());
            }
            V5ObjectPayload::Unparsed => {}
        }
        let entry_name = if obj.name.is_empty() {
            format!("object[{idx}]")
        } else {
            obj.name.clone()
        };
        let role = match obj.major_type {
            V5MajorType::Brlcad => ContainerRole::ModelData,
            V5MajorType::AttributeOnly => ContainerRole::Metadata,
            _ => ContainerRole::Auxiliary,
        };
        entries.push(ContainerEntry {
            name: entry_name,
            role,
            storage: EntryStorage::verbatim(VerbatimLabel::None, u64_from_index(obj.record_bytes)),
            attributes: attrs,
        });
    }

    let mut notes = vec![format!(
        "BRL-CAD v5 database: {} record(s), {} object(s), {} free record(s)",
        parsed.total_record_count,
        parsed.objects.len(),
        parsed.free_object_count
    )];
    if parsed.objects.len() > MAX_INSPECT_ENTRIES {
        notes.push(format!(
            "inspect listing capped at {MAX_INSPECT_ENTRIES} of {} objects",
            parsed.objects.len()
        ));
    }

    ContainerSummary::new(
        dialect::layers(BrlcadDialect::V5, declared),
        ContainerKind::Binary,
        entries,
        losses,
        notes,
    )
}

fn summary_v4(parsed: &ParsedV4, losses: Vec<LossNote>) -> Result<ContainerSummary, CodecError> {
    let mut declared = vec![
        (cadmpeg_core::nonblank_const!("version"), "4".to_owned()),
        (
            cadmpeg_core::nonblank_const!("granules"),
            parsed.total_granules.to_string(),
        ),
        (
            cadmpeg_core::nonblank_const!("units"),
            parsed.unit.as_str().to_owned(),
        ),
    ];
    if !parsed.title.is_empty() {
        declared.push((cadmpeg_core::nonblank_const!("title"), parsed.title.clone()));
    }

    let mut ident_attrs = BTreeMap::new();
    ident_attrs.insert("version".to_owned(), parsed.version.clone());
    ident_attrs.insert("units".to_owned(), parsed.unit.as_str().to_owned());
    ident_attrs.insert("unit_code".to_owned(), parsed.unit_code.to_string());
    if !parsed.title.is_empty() {
        ident_attrs.insert("title".to_owned(), parsed.title.clone());
    }

    let mut entries = vec![ContainerEntry {
        name: "ID_IDENT".to_owned(),
        role: ContainerRole::Metadata,
        storage: EntryStorage::verbatim(VerbatimLabel::None, u64_from_index(GRANULE_LEN)),
        attributes: ident_attrs,
    }];

    for (&kind_label, &count) in &parsed.granule_counts {
        if kind_label == "ID_IDENT" {
            continue;
        }
        let mut attrs = BTreeMap::new();
        attrs.insert("granule_count".to_owned(), count.to_string());
        let byte_size = u64_from_index(count)
            .checked_mul(u64_from_index(GRANULE_LEN))
            .ok_or_else(|| CodecError::Malformed("BRL-CAD v4 granule byte size overflow".into()))?;
        entries.push(ContainerEntry {
            name: kind_label.to_owned(),
            role: if kind_label == "ID_FREE" || kind_label == "EMPTY" {
                ContainerRole::Auxiliary
            } else {
                ContainerRole::ModelData
            },
            storage: EntryStorage::verbatim(VerbatimLabel::None, byte_size),
            attributes: attrs,
        });
    }

    let notes = vec![format!(
        "BRL-CAD v4 database: {} granule(s) ({} body, {} free, {} trailing bytes), units={}",
        parsed.total_granules,
        parsed.body_granules,
        parsed.free_granules,
        parsed.trailing_bytes,
        parsed.unit.as_str()
    )];

    Ok(ContainerSummary::new(
        dialect::layers(BrlcadDialect::V4, declared),
        ContainerKind::Binary,
        entries,
        losses,
        notes,
    ))
}

fn bot_mode_label(mode: u8) -> &'static str {
    match mode {
        BOT_MODE_SURFACE => "surface",
        BOT_MODE_SOLID => "solid",
        BOT_MODE_PLATE => "plate",
        BOT_MODE_PLATE_NOCOS => "plate-nocos",
        _ => "unknown",
    }
}

fn bot_orientation_label(orientation: u8) -> &'static str {
    match orientation {
        BOT_ORIENT_UNORIENTED => "unoriented",
        BOT_ORIENT_CCW => "ccw",
        BOT_ORIENT_CW => "cw",
        _ => "unknown",
    }
}

/// Inserts a non-empty string into a [`SourceMeta`] attribute map.
pub(crate) fn insert_attribute(
    attributes: &mut BTreeMap<NonBlankString, String>,
    key: NonBlankString,
    value: String,
) {
    if !value.is_empty() {
        attributes.insert(key, value);
    }
}
