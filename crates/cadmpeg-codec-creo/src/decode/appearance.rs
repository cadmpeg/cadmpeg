// SPDX-License-Identifier: Apache-2.0
//! Stored neutral colors and their element references.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::collections::insert_agreeing;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId, FaceId, ProductDefinitionId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::{BodyKind, Color};
use cadmpeg_ir::{AnnotationBuilder, Exactness};

use crate::container::ContainerScan;
use crate::loss::CreoLossCode;
use crate::psb::{compact, expect};

use crate::attributes::{real, Value};
use cadmpeg_core::decode::exactly_one;

const COMPONENTS: [&str; 6] = [
    "ambient",
    "diffuse",
    "specular",
    "spec_coef",
    "transmission",
    "reflection",
];
const NEUTRAL: &str = "NeuPrtSld";
const DISPLAY: &str = "DispDataColor";
const COLORS: &[u8] = b"\xe0\x00color_tab\0";
const ELEMENTS: &[u8] = b"\xe0\x00element_colors\0";
const NAMES: &[u8] = b"\xe0\x00ref_color_table\0";

#[derive(Clone, Copy, Debug, PartialEq)]
struct Shade {
    rgb: [Option<f64>; 3],
    components: [Option<f64>; 6],
    highlight: [Option<f64>; 3],
}

impl Shade {
    fn color(self) -> Option<Color> {
        let [Some(red), Some(green), Some(blue)] = self.rgb else {
            return None;
        };
        if self.components.get(4).copied().flatten()? != 0.0 {
            return None;
        }
        Color::new(red, green, blue, 1.0)
    }

    fn complete(self) -> bool {
        self.rgb
            .iter()
            .chain(&self.components)
            .chain(&self.highlight)
            .all(Option::is_some)
    }
}

#[derive(Clone, Copy)]
struct Element {
    offset: usize,
    owner: Option<u32>,
    indices: [Option<u32>; 2],
}

fn section<'a>(scan: &'a ContainerScan<'_>, name: &str) -> Option<View<'a>> {
    let mut sections = scan
        .framing
        .sections
        .iter()
        .filter(|section| section.name() == name);
    let section = exactly_one(&mut sections)?;
    if let Some(expanded) = crate::container::expanded_section_for(scan, section) {
        return Some(View::over_retained(&expanded.data));
    }
    let mut view =
        View::over_retained(&scan.framing.data).child(section.offset(), section.end())?;
    view.skip(section.raw_name.len().checked_add(2)?)?;
    (!view
        .unread()
        .starts_with(crate::compress::UNIX_COMPRESS_MAGIC))
    .then_some(view)
}

fn field<'a>(mut view: View<'a>, label: &[u8]) -> Option<View<'a>> {
    let offsets = cadmpeg_core::bytes::find_iter(view.window(), label);
    let offset = cadmpeg_core::decode::exactly_one(offsets)?;
    view.seek(view.start().checked_add(offset)?.checked_add(label.len())?)?;
    Some(view)
}

fn table(view: &mut View<'_>) -> Option<crate::psb::ArrayHeader> {
    if view.unread().first() == Some(&0xe1) {
        return None;
    }
    crate::psb::consume_if(view, 0xf2)?;
    crate::psb::array_header(view, compact).ok()
}

fn class(view: &mut View<'_>, expected: u32) -> Option<()> {
    expect(view, b"\xf7")?;
    (compact(view)? == expected).then_some(())
}

fn label(view: &mut View<'_>, name: &str, kind: u8) -> Option<()> {
    expect(view, &[0xe0, kind])?;
    expect(view, name.as_bytes())?;
    expect(view, b"\0")
}

/// A scalar that was read, with its value when the token states a known one.
struct Slot(Option<f64>);

fn scalar(view: &mut View<'_>, name: &str) -> Option<Slot> {
    let head = *view.unread().first()?;
    let Value::Real(value) = real(view)? else {
        return None;
    };
    let known = matches!(head, 0x19..=0xdf | 0xea | 0xec..=0xee)
        || matches!(
            (head, name),
            (0x0f, "rgb" | "highlight" | "diffuse") | (0x18, "rgb" | "transmission")
        );
    Some(Slot(value.filter(|_| known)))
}

fn triple(view: &mut View<'_>, name: &str) -> Option<[Option<f64>; 3]> {
    let mut result = [None; 3];
    let mut filled = 0_usize;
    while filled < result.len() {
        let (value, count) = match *view.unread().first()? {
            0xe4 | 0xe5 => {
                let (count, _) = crate::psb::repeat_run(view.unread(), 0, |_, _| None)?;
                view.skip(1)?;
                (*result.get(filled.checked_sub(1)?)?, count)
            }
            _ => (
                scalar(view, name)?
                    .0
                    .filter(|value| (0.0..=1.0).contains(value)),
                1,
            ),
        };
        let end = filled.checked_add(count)?;
        result.get_mut(filled..end)?.fill(value);
        filled = end;
    }
    Some(result)
}

fn component(view: &mut View<'_>, name: &str, named: bool) -> Option<Slot> {
    if named {
        label(view, name, 2)?;
    }
    scalar(view, name)
}

fn shading(view: &mut View<'_>, named: bool, rgb: [Option<f64>; 3]) -> Option<Shade> {
    let mut components = [None; 6];
    for (slot, name) in components.iter_mut().zip(COMPONENTS).take(5) {
        *slot = component(view, name, named)?.0;
    }
    if named {
        label(view, "highlight", 2)?;
        expect(view, b"\xf8\x03")?;
    }
    let highlight = triple(view, "highlight")?;
    *components.last_mut()? = component(view, "reflection", named)?.0;
    Some(Shade {
        rgb,
        components,
        highlight,
    })
}

fn color_row(view: &mut View<'_>, index: usize, table_class: u32) -> Option<Shade> {
    if index == 1 {
        expect(view, b"\xf1")?;
        class(view, table_class)?;
    }
    expect(view, b"\xe2")?;
    let named = index == 0;
    if named {
        label(view, "color_rgb", 2)?;
        expect(view, b"\xf8\x03")?;
    }
    let rgb = triple(view, "rgb")?;
    let shade = shading(view, named, rgb)?;
    for name in ["bump", "decal", "texture"] {
        if named {
            label(view, name, 0)?;
        }
        expect(view, b"\xe1")?;
    }
    Some(shade)
}

fn pair(view: &mut View<'_>) -> Option<[Option<u32>; 2]> {
    let mut result = [None; 2];
    for slot in &mut result {
        *slot = match *view.unread().first()? {
            0xf6 => {
                view.skip(1)?;
                None
            }
            0xe4 => {
                view.skip(1)?;
                Some(1)
            }
            _ => Some(compact(view)?),
        };
    }
    Some(result)
}

fn element_row(view: &mut View<'_>, index: usize, table_class: u32) -> Option<Element> {
    if index != 0 {
        expect(view, b"\xf3")?;
        class(view, table_class)?;
    }
    let offset = view.position();
    expect(view, b"\xe2")?;
    let named = index == 0;
    if named {
        label(view, "element_id", 1)?;
    }
    let owner = if view.unread().first() == Some(&0xf6) {
        view.skip(1)?;
        None
    } else {
        Some(compact(view)?)
    };
    if named {
        label(view, "color_inds", 1)?;
        expect(view, b"\xf8\x02")?;
    }
    let indices = pair(view)?;
    if named {
        label(view, "surf_pl", 0)?;
    }
    expect(view, b"\xf8\x02\xf7")?;
    let property = compact(view)?;
    expect(view, b"\xfb\xe2")?;
    if named {
        label(view, "surfprop_ptr", 0)?;
    } else {
        expect(view, b"\xf7")?;
        compact(view)?;
    }
    expect(view, b"\xe1\xf1")?;
    class(view, property)?;
    expect(view, b"\xe2\xe1")?;
    Some(Element {
        offset,
        owner,
        indices,
    })
}

fn text(view: &mut View<'_>) -> Option<String> {
    let length = view.unread().iter().position(|byte| *byte == 0)?;
    let text = std::str::from_utf8(view.take(length)?).ok()?.to_owned();
    view.skip(1)?;
    Some(text)
}

fn named_color(mut view: View<'_>) -> Option<(Shade, String)> {
    expect(&mut view, b"\xe2\xe0\x00ref_color_arr\0\xf8\x01\xf7")?;
    compact(&mut view)?;
    expect(&mut view, b"\xfb\xe2\xe0\x02maximum\0\xf8\x03")?;
    let rgb = triple(&mut view, "rgb")?;
    let mut components = [None; 6];
    for (slot, name) in components.iter_mut().zip(COMPONENTS).take(5) {
        *slot = component(&mut view, name, true)?.0;
    }
    for name in ["threshold", "gl_ind"] {
        label(&mut view, name, 1)?;
        compact(&mut view)?;
    }
    label(&mut view, "highlight", 2)?;
    expect(&mut view, b"\xf8\x03")?;
    let highlight = triple(&mut view, "highlight")?;
    *components.last_mut()? = component(&mut view, "reflection", true)?.0;
    label(&mut view, "bump_height", 2)?;
    real(&mut view)?;
    expect(&mut view, b"\xe0\x03bump\0\xe1\xe0\x02decal_intensity\0")?;
    real(&mut view)?;
    expect(
        &mut view,
        b"\xe0\x03decal\0\xe1\xe0\x03texture\0\xe1\xe0\x0aname\0",
    )?;
    text(&mut view)?;
    if view.unread().starts_with(b"\xe0\x01attribute\0") {
        label(&mut view, "attribute", 1)?;
        expect(&mut view, b"\xf8\x02")?;
        pair(&mut view)?;
    }
    expect(&mut view, b"\xe0\x00surfprop_ptr\0\xe1\xe0\x0alabel\0")?;
    let name = text(&mut view)?;
    expect(
        &mut view,
        b"\xe0\x0adescription\0\xe1\xe0\x0akeywords\0\xe1\xf3",
    )?;
    Some((
        Shade {
            rgb,
            components,
            highlight,
        },
        name,
    ))
}

fn color_name(
    scan: &ContainerScan<'_>,
    colors: &[Option<(usize, Shade)>],
    losses: &mut Vec<LossNote>,
) -> Option<(usize, String)> {
    if !scan
        .framing
        .sections
        .iter()
        .any(|section| section.name() == DISPLAY)
    {
        return None;
    }
    let view = section(scan, DISPLAY).and_then(|view| field(view, NAMES));
    if view.is_some_and(|view| view.unread().starts_with(b"\xe2\xf1")) {
        return None;
    }
    let named = view.and_then(named_color);
    let found = named.and_then(|(shade, name)| {
        if !shade.complete() || colors.iter().any(Option::is_none) {
            return None;
        }
        let matches = colors
            .iter()
            .enumerate()
            .filter(|(_, row)| row.is_some_and(|(_, candidate)| candidate == shade));
        let (index, _) = cadmpeg_core::decode::exactly_one(matches)?;
        (!name.trim().is_empty()).then_some((index, name))
    });
    if found.is_none() {
        losses.push(CreoLossCode::AppearanceNameUnresolved.note("The display color label has no single complete equal neutral color row; no label assigned."));
    }
    found
}

fn target(
    ir: &CadIr,
    definition: &ProductDefinitionId,
    owner: Option<u32>,
) -> Option<AppearanceTarget> {
    let Some(owner) = owner else {
        return Some(AppearanceTarget::Definition(definition.clone()));
    };
    exactly_one(ir.geometry.faces.iter().filter(|face| {
        face.id
            .as_str()
            .strip_prefix(super::build::design_v11::names::FACE)
            .and_then(|suffix| suffix.split(':').next())
            .and_then(|value| value.parse::<u32>().ok())
            == Some(owner)
    }))
    .map(|face| AppearanceTarget::Face(face.id.clone()))
}

/// The faces of the bodies that `geometry` states as solids.
fn solid_faces(geometry: &Topology) -> BTreeSet<&FaceId> {
    let solids: BTreeSet<&BodyId> = geometry
        .bodies
        .iter()
        .filter(|body| body.kind == BodyKind::Solid)
        .map(|body| &body.id)
        .collect();
    geometry
        .faces_of_bodies(|body| solids.contains(body))
        .map(|face| &face.id)
        .collect()
}

fn element_rows(
    neutral: View<'_>,
    losses: &mut Vec<LossNote>,
) -> BTreeMap<Option<u32>, Option<Element>> {
    let mut owners = BTreeMap::new();
    let Some(mut elements) = field(neutral, ELEMENTS) else {
        if cadmpeg_core::bytes::contains(neutral.window(), ELEMENTS) {
            losses.push(
                CreoLossCode::AppearanceTableUnread.note("The element-color field is repeated."),
            );
        }
        return owners;
    };
    if elements.unread().first() == Some(&0xe1) {
        return owners;
    }
    let Some(header) = table(&mut elements) else {
        losses.push(
            CreoLossCode::AppearanceTableUnread.note("The element-color table header is unread."),
        );
        return owners;
    };
    for index in 0..header.count.get() {
        let Some(row) = element_row(&mut elements, index, header.class) else {
            losses.push(CreoLossCode::AppearanceTableUnread.note(format!(
                "Element-color row {index} is unread; preceding rows retained."
            )));
            break;
        };
        insert_agreeing(&mut owners, row.owner, row, |previous, next| {
            previous.indices == next.indices
        });
    }
    owners
}

/// The stored identifiers of `elements`, with the complete part for the
/// undefined identifier.
fn element_names(elements: &[Option<u32>]) -> String {
    elements
        .iter()
        .map(|element| element.map_or_else(|| "part".to_owned(), |id| id.to_string()))
        .collect::<Vec<_>>()
        .join(", ")
}

pub(super) fn transfer(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    definition: &ProductDefinitionId,
    ir: &mut CadIr,
    annotations: &mut AnnotationBuilder,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some(neutral) = section(scan, NEUTRAL) else {
        if scan
            .framing
            .sections
            .iter()
            .any(|section| section.name() == NEUTRAL)
        {
            losses.push(CreoLossCode::AppearanceTableUnread.note(
                "The neutral section is repeated or unexpanded; no single readable color table.",
            ));
        }
        color_name(scan, &[], losses);
        return Ok(());
    };
    let mut color_field = field(neutral, COLORS);
    let mut colors = Vec::new();
    if let Some(view) = color_field.as_mut() {
        let header = table(view);
        if let Some(header) = header {
            colors = ctx.alloc_filled_bounded(header.count, None, "Creo color rows")?;
            for (index, row) in colors.iter_mut().enumerate() {
                let offset = view.position();
                let Some(shade) = color_row(view, index, header.class) else {
                    losses.push(CreoLossCode::AppearanceTableUnread.note(format!(
                        "Color row {index} is unread; preceding rows retained."
                    )));
                    break;
                };
                *row = Some((offset, shade));
            }
        } else if view.unread().first() != Some(&0xe1) {
            losses.push(
                CreoLossCode::AppearanceTableUnread
                    .note("The neutral color table header is unread."),
            );
        }
    }
    if color_field.is_none() && cadmpeg_core::bytes::contains(neutral.window(), COLORS) {
        losses
            .push(CreoLossCode::AppearanceTableUnread.note("The neutral color field is repeated."));
    }
    let named = color_name(scan, &colors, losses);
    let owners = element_rows(neutral, losses);
    let assembly = super::assembly::declares_assembly(&scan.framing.version_line);
    let solid_faces = solid_faces(&ir.geometry);
    let mut appearances = BTreeMap::<usize, AppearanceId>::new();
    let mut uncolored = Vec::new();
    let mut unmatched = Vec::new();
    for (owner, row) in owners {
        if row.is_some_and(|row| row.indices == [None, None]) {
            continue;
        }
        let target = target(ir, definition, owner).filter(|_| owner.is_some() || !assembly);
        let first_slot_selects = match &target {
            Some(AppearanceTarget::Definition(_)) => true,
            Some(AppearanceTarget::Face(face)) => solid_faces.contains(face),
            _ => false,
        };
        let selected = row
            .and_then(|row| match row.indices {
                [Some(first), Some(second)] if first == second => Some((row, first)),
                [Some(first), None] if first_slot_selects => Some((row, first)),
                _ => None,
            })
            .and_then(|(row, index)| Some((row, usize::try_from(index).ok()?)))
            .and_then(|(row, index)| Some((row, index, colors.get(index).copied().flatten()?)));
        let Some((row, index, (offset, shade))) = selected else {
            uncolored.push(owner);
            continue;
        };
        let Some(target) = target else {
            unmatched.push(owner);
            continue;
        };
        let appearance = if let Some(id) = appearances.get(&index) {
            id.clone()
        } else {
            let id: AppearanceId = crate::identity::compose_checked(
                &cadmpeg_ir::identity_namespace!("creo", "appearance", "color"),
                index,
            )?;
            let mut appearance = Appearance::new(id.clone());
            appearance.base_color = shade.color();
            appearance.properties = COMPONENTS
                .into_iter()
                .zip(shade.components)
                .chain(
                    ["highlight[0]", "highlight[1]", "highlight[2]"]
                        .into_iter()
                        .zip(shade.highlight),
                )
                .filter_map(|(name, value)| {
                    Some((NonBlankString::new(name)?, FiniteReal::new(value?)?))
                })
                .collect();
            if !shade.complete() || appearance.base_color.is_none() {
                losses.push(CreoLossCode::AppearanceComponentUnresolved.note(format!("Color row {index} has unresolved components or transmission; known properties retained.")).with_entity(id.as_str()));
            }
            if let Some((_, name)) = named.as_ref().filter(|(row, _)| *row == index) {
                appearance.name = Some(name.clone());
                losses.push(CreoLossCode::AppearanceNameInferred.note(format!("Color row {index} takes display label `{name}` by equal complete values, by assumption.")).with_entity(id.as_str()));
            }
            ctx.charge_entities(1, "Creo appearance")?;
            super::native::annotate(
                annotations,
                &id,
                NEUTRAL,
                cadmpeg_core::decode::u64_from_index(offset),
                "color_table_row",
                if appearance.name.is_some() {
                    Exactness::Inferred
                } else {
                    Exactness::Derived
                },
            )?;
            ir.model.appearances.push(appearance);
            appearances.insert(index, id.clone());
            id
        };
        let id: AppearanceBindingId = crate::identity::compose_checked(
            &cadmpeg_ir::identity_namespace!("creo", "appearance", "element"),
            owner.map_or_else(|| "part".to_owned(), |value| value.to_string()),
        )?;
        if owner.is_none() {
            losses.push(
                CreoLossCode::AppearancePartOwnerAssumed
                    .note(format!(
                        "The undefined element identifier is assumed to select the part \
                         definition: {id}"
                    ))
                    .with_entity(id.as_str()),
            );
        }
        ctx.charge_entities(1, "Creo appearance binding")?;
        super::native::annotate(
            annotations,
            &id,
            NEUTRAL,
            cadmpeg_core::decode::u64_from_index(row.offset),
            "element_color_row",
            if owner.is_none() {
                Exactness::Inferred
            } else {
                Exactness::Derived
            },
        )?;
        ir.model.appearance_bindings.push(AppearanceBinding {
            source_entity_id: owner.map(|value| value.to_string()),
            ..AppearanceBinding::new(id, target, appearance)
        });
    }
    for (elements, reason) in [
        (uncolored, "have no single readable color row"),
        (unmatched, "name no unique model item"),
    ] {
        if !elements.is_empty() {
            losses.push(CreoLossCode::AppearanceElementUnresolved.note(format!(
                "{} colored elements {reason}: {}",
                elements.len(),
                element_names(&elements)
            )));
        }
    }
    for (index, row) in colors.iter().enumerate() {
        if row.is_some() && !appearances.contains_key(&index) {
            losses.push(CreoLossCode::AppearanceColorUnbound.note(format!(
                "Color row {index} has no readable owner; its bytes remain native."
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests;
