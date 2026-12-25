// SPDX-License-Identifier: Apache-2.0
//! The `SWObjects` material records a semantic write generates.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::convert::truncate_f64_to_u8;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::write::capacity::{TextCapacity, TextUnit};
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::EntityKind;
use cadmpeg_ir::topology::Color;

use crate::loss::{NamedCount, SldprtLossCode};

/// A material record's name: a `CString` whose u8 count counts UTF-16 code
/// units.
pub(super) const MATERIAL_NAME: TextCapacity =
    TextCapacity::new("material name", TextUnit::Utf16CodeUnit, 255);

/// One material record and the appearance or body it is written from.
#[derive(Clone, Copy, Debug)]
pub(super) struct Material<'a> {
    pub(super) source: &'a str,
    pub(super) name: &'a str,
    pub(super) color: Color,
}

impl<'a> Material<'a> {
    fn record(&self) -> (&'a str, Color) {
        (self.name, self.color)
    }
}

/// Why no material record is written for an appearance or body.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum MaterialSkip {
    /// The appearance states no base colour.
    NoBaseColor,
    /// The part already has a body material; `SWObjects` holds one.
    SecondBodyMaterial,
    /// The bound body shows another colour, or the binding names one instance
    /// or state of the body.
    NotShown,
}

impl MaterialSkip {
    const fn stated(self) -> &'static str {
        match self {
            Self::NoBaseColor => "state no base colour",
            Self::SecondBodyMaterial => {
                "state a second body material, and SWObjects holds one part material"
            }
            Self::NotShown => {
                "are bound to a body that shows another colour, or to one instance or state of it"
            }
        }
    }
}

/// The material records of a document, in write order, and the appearances
/// and bodies that give none.
#[derive(Debug, Default)]
pub(super) struct Materials<'a> {
    pub(super) records: Vec<Material<'a>>,
    pub(super) skipped: Vec<(&'a str, MaterialSkip)>,
}

impl<'a> Materials<'a> {
    /// The records as the material digest hashes them.
    pub(super) fn digest_view(&self) -> Vec<(&'a str, Color)> {
        self.records.iter().map(Material::record).collect()
    }
}

/// The part material from the colours that the bodies show, one that an
/// appearance states before any other, then one record per distinct
/// `moVisualProperties_c` appearance.
pub(super) fn swobjects_materials(ir: &CadIr) -> Materials<'_> {
    let display = DisplayIndex::of(ir);
    let mut materials = Materials::default();
    let (bound, plain): (Vec<_>, Vec<_>) = ir
        .geometry
        .bodies
        .iter()
        .filter_map(|body| {
            let look = display.look(&body.id)?;
            let (source, name) = match look.appearance {
                Some(appearance) => (appearance.id.as_str(), &appearance.name),
                None => (body.id.as_str(), &body.name),
            };
            let material = Material {
                source,
                name: name.as_deref().unwrap_or("Material"),
                color: look.color?,
            };
            Some((look.appearance.is_some(), material))
        })
        .partition(|(bound, _)| *bound);
    let mut body = None;
    for (_, material) in bound.into_iter().chain(plain) {
        select_body_material(&mut body, material, &mut materials.skipped);
    }
    materials.records.extend(body);
    for appearance in &ir.model.appearances {
        if appearance.schema.as_deref() != Some("moVisualProperties_c") {
            continue;
        }
        let Some(color) = appearance.base_color else {
            materials
                .skipped
                .push((appearance.id.as_str(), MaterialSkip::NoBaseColor));
            continue;
        };
        let material = Material {
            source: appearance.id.as_str(),
            name: appearance.name.as_deref().unwrap_or("Material"),
            color,
        };
        if materials
            .records
            .iter()
            .all(|written| written.record() != material.record())
        {
            materials.records.push(material);
        }
    }
    for binding in &ir.model.appearance_bindings {
        let (AppearanceTarget::Body(_), Some(appearance)) =
            (&binding.target.entity, display.appearance(binding))
        else {
            continue;
        };
        let source = appearance.id.as_str();
        if appearance.base_color.is_none() {
            materials.skipped.push((source, MaterialSkip::NoBaseColor));
        } else if !display.shows(binding)
            && materials
                .records
                .iter()
                .all(|written| written.source != source)
        {
            materials.skipped.push((source, MaterialSkip::NotShown));
        }
    }
    materials
}

/// Make `material` the part material, or skip it when another one is.
fn select_body_material<'a>(
    body: &mut Option<Material<'a>>,
    material: Material<'a>,
    skipped: &mut Vec<(&'a str, MaterialSkip)>,
) {
    match body {
        Some(current) if current.record() != material.record() => {
            skipped.push((material.source, MaterialSkip::SecondBodyMaterial));
        }
        Some(_) => {}
        None => *body = Some(material),
    }
}

/// The generated `SWObjects` material member and its losses.
pub(super) struct MaterialsPayload {
    pub(super) bytes: Vec<u8>,
    /// `export:value.unwritable` entries for names cut to their field.
    pub(super) cut: Vec<String>,
    /// One `WriterMaterialsOmitted` note per skip reason.
    pub(super) omitted: Vec<LossNote>,
    /// The materials whose opacity the record does not hold.
    pub(super) opaque: Option<LossNote>,
}

pub(super) fn materials_payload(ir: &CadIr) -> Result<MaterialsPayload, CodecError> {
    let materials = swobjects_materials(ir);
    let mut bytes = Vec::new();
    let mut cut = Vec::new();
    for material in &materials.records {
        let name = MATERIAL_NAME.fit(material.name);
        cut.extend(name.unwritable_entry(material.source));
        bytes.extend(material_payload(name.text, material.color)?);
    }
    let omitted = omitted_notes(
        &materials.skipped,
        "the SLDPRT semantic exporter wrote no SWObjects material for them",
    );
    let opaque = cadmpeg_ir::codec::write::value_unwritable(
        "SLDPRT",
        "states a material colour as red, green and blue and writes each of these materials opaque",
        materials
            .records
            .iter()
            .filter(|material| material.color.a() < 1.0)
            .map(|material| material.source),
    );
    Ok(MaterialsPayload {
        bytes,
        cut,
        omitted,
        opaque,
    })
}

/// One `WriterMaterialsOmitted` note per skip reason of `skipped`, saying
/// what follows for the write.
fn omitted_notes(skipped: &[(&str, MaterialSkip)], outcome: &str) -> Vec<LossNote> {
    let mut grouped = BTreeMap::<MaterialSkip, NamedCount>::new();
    for (source, reason) in skipped {
        grouped.entry(*reason).or_default().push(source);
    }
    grouped
        .into_iter()
        .map(|(reason, named)| {
            SldprtLossCode::WriterMaterialsOmitted.note(format!(
                "{} appearance or body record(s) {}, so {outcome}: {named}",
                named.count(),
                reason.stated()
            ))
        })
        .collect()
}

/// The `WriterMaterialsOmitted` notes of a write that keeps the retained
/// `SWObjects` materials. An appearance or body that gives no material record
/// is named unless the `baseline` decode skips it for the same reason or holds
/// a material record from it: the retained records keep what the source
/// stated, and [`retained_materials_kept`] names a changed record. Without a
/// baseline every one is named, and the note says the write cannot tell.
pub(super) fn retained_materials_omitted(ir: &CadIr, baseline: Option<&CadIr>) -> Vec<LossNote> {
    let current = swobjects_materials(ir);
    let Some(baseline) = baseline else {
        return omitted_notes(
            &current.skipped,
            "the SLDPRT write writes no material for them; it keeps the retained SWObjects \
             materials and, with no source decode, cannot tell whether they hold one",
        );
    };
    let original = swobjects_materials(baseline);
    let skipped = current
        .skipped
        .into_iter()
        .filter(|(source, reason)| {
            !original
                .skipped
                .iter()
                .any(|(known, known_reason)| known == source && known_reason == reason)
                && !original
                    .records
                    .iter()
                    .any(|record| record.source == *source)
        })
        .collect::<Vec<_>>();
    omitted_notes(
        &skipped,
        "the SLDPRT write writes no material for them, and the retained SWObjects materials it \
         keeps hold none",
    )
}

/// One `moVisualProperties_c` record. `name` fits [`MATERIAL_NAME`].
fn material_payload(name: &str, color: Color) -> Result<Vec<u8>, CodecError> {
    let length = u8::try_from(name.encode_utf16().count()).map_err(|_| {
        CodecError::Malformed("SLDPRT material name exceeds 255 UTF-16 code units".into())
    })?;
    let mut out = b"moVisualProperties_c".to_vec();
    let component = |value: f64| {
        let component = truncate_f64_to_u8((value * 255.0).round());
        debug_assert!(component.is_some(), "Color components lie in [0, 1]");
        component.unwrap_or_default()
    };
    out.extend_from_slice(&[
        component(color.r()),
        component(color.g()),
        component(color.b()),
        0,
    ]);
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0x00c0_c0c0u32.to_le_bytes());
    out.extend_from_slice(&[0xff, 0xfe, 0xff, 0x00]);
    out.extend_from_slice(&[0xff, 0xfe, 0xff, length]);
    for unit in name.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    Ok(out)
}

/// `export:edit.dropped` for a write that keeps the retained `SWObjects`
/// materials while the document's materials differ from them: each material
/// record added, removed or changed against the `baseline` decode, or every
/// record when there is no baseline.
pub(super) fn retained_materials_kept(ir: &CadIr, baseline: Option<&CadIr>) -> Option<LossNote> {
    let current = swobjects_materials(ir);
    let changed = match baseline {
        Some(baseline) => {
            let original = swobjects_materials(baseline);
            let records = |materials: &Materials<'_>| {
                materials
                    .records
                    .iter()
                    .map(|material| {
                        (
                            material.source.to_owned(),
                            material.name.to_owned(),
                            material.color,
                        )
                    })
                    .collect::<Vec<_>>()
            };
            let (before, after) = (records(&original), records(&current));
            before
                .iter()
                .filter(|record| !after.contains(record))
                .chain(after.iter().filter(|record| !before.contains(record)))
                .map(|(source, ..)| source.clone())
                .collect::<BTreeSet<_>>()
        }
        None => current
            .records
            .iter()
            .map(|material| material.source.to_owned())
            .collect(),
    };
    let named = if changed.is_empty() {
        BTreeSet::from(["SWObjects".to_owned()])
    } else {
        changed
    };
    cadmpeg_ir::codec::write::edit_dropped(
        EntityKind::Appearance,
        "SLDPRT",
        if baseline.is_none() {
            "keeps the retained SWObjects materials and writes no material edit; with no source \
             decode it cannot tell which record changed"
        } else {
            "keeps the retained SWObjects materials and writes no material edit"
        },
        named,
    )
}
