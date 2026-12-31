// SPDX-License-Identifier: Apache-2.0
//! Transfer of CATIA display colors to neutral appearance bindings
//! (`catia.md` §7.4).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::{nonblank_literal, CodecError};
use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::hash::LowerHex;
use cadmpeg_ir::ids::{AppearanceId, FaceId, Identity};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::appearance_binding::{insert_binding, ColorSource};
use crate::design_v11::SelectedFaces;
use crate::face_family::{FaceFamilies, FaceFamily};
use crate::families::standard::fbb::{
    concatenated_face_colors, point_run_face_colors, standard_face_colors,
    standard_multi_population_face_colors,
};
use crate::native::display::{BlockDisplay, StoredColor, COMPONENT, EDGES};
use crate::presentation::{body_colors, Part, Place};
use crate::product::ColorTargets;

#[derive(Debug, Default)]
pub(crate) struct Appearances(BTreeMap<[u8; 4], AppearanceId>);

#[derive(Debug, Default)]
struct FaceRows {
    colors: Vec<[u8; 4]>,
    faces: Vec<(FaceId, usize)>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RecordColors {
    pub(crate) transferred: usize,
    pub(crate) components: usize,
    pub(crate) unresolved: usize,
    pub(crate) unbound: BTreeMap<String, usize>,
    pub(crate) left_out: usize,
}

impl RecordColors {
    pub(crate) fn decoded(&self) -> usize {
        [self.transferred, self.unresolved, self.left_out]
            .into_iter()
            .sum()
    }
}

fn increment_count(count: &mut usize) -> Result<(), CodecError> {
    *count = count
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("CATIA appearance count overflow"))?;
    Ok(())
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RowColors {
    pub(crate) bound: usize,
    pub(crate) unbound: usize,
}

pub(crate) fn bind_faces(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    appearances: &mut Appearances,
    families: &FaceFamilies,
    rows: &[u8],
) -> Result<RowColors, CodecError> {
    let rows = face_rows(ctx, ir, families, rows)?;
    rows.bind(ctx, ir, appearances)
}

pub(crate) fn bind_faces_of_one_store(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    appearances: &mut Appearances,
    families: &FaceFamilies,
    stores: &[Vec<u8>],
) -> Result<Option<RowColors>, CodecError> {
    let mut found = None;
    for rows in stores {
        let rows = face_rows(ctx, ir, families, rows)?;
        if !rows.faces.is_empty() && found.replace(rows).is_some() {
            return Ok(None);
        }
    }
    found
        .map(|rows| rows.bind(ctx, ir, appearances))
        .transpose()
}

impl FaceRows {
    fn bind(
        self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        appearances: &mut Appearances,
    ) -> Result<RowColors, CodecError> {
        let bound = self.faces.len();
        for (index, (face, row)) in self.faces.into_iter().enumerate() {
            let rgba = self.colors[row];
            let appearance = appearances.state(ctx, ir, rgba)?;
            let id = format!("catia:appearance:binding#{index}:{}", LowerHex(&rgba));
            let target = AppearanceTarget::Face(face);
            insert_binding(ctx, ir, id, appearance, target, None, None)?;
        }
        Ok(RowColors {
            bound,
            unbound: self
                .colors
                .len()
                .checked_sub(bound)
                .ok_or_else(|| CodecError::malformed("CATIA appearance faces exceed color rows"))?,
        })
    }
}

pub(crate) fn bind_records(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    appearances: &mut Appearances,
    displays: &[BlockDisplay<'_>],
    (part, places): (Option<&Part<'_>>, &[Place]),
    components: Option<&ColorTargets<'_>>,
    selected: &SelectedFaces,
) -> Result<RecordColors, CodecError> {
    let mut of_faces = ir
        .model
        .appearance_bindings
        .iter()
        .filter_map(|binding| match &binding.target.entity {
            AppearanceTarget::Face(face) => Some((face.clone(), binding.appearance.clone())),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    let mut of_bodies = BTreeMap::new();
    if let Some((part, display)) = part.and_then(|part| Some((part, part.display()?))) {
        for (index, color) in body_colors(part, places).into_iter().enumerate() {
            let Some((entity, rgba)) = color else {
                continue;
            };
            let appearance = appearances.state(ctx, ir, rgba)?;
            let target = AppearanceTarget::Body(ir.geometry.bodies[index].id.clone());
            let source = ColorSource {
                entity: Some(entity),
                block: &display.block.id,
            };
            let id = format!("catia:appearance:body-binding#{index}");
            insert_binding(ctx, ir, id, appearance, target, None, Some(source))?;
            of_bodies.insert((display.block.id.as_str(), entity), rgba);
        }
    }
    let design = ctx.depth() >= DecodeDepth::Design;
    let targets = design_records(ir);
    let mut result = RecordColors::default();
    for display in displays {
        for (position, (entity, record)) in display.records().enumerate() {
            let named = entity
                .and_then(|entity| targets.get(display.record_key(entity)?.as_str()))
                .or_else(|| targets.get(entity?.id.as_str()));
            let component = entity
                .and_then(|entity| components?.get(&display.graph?.id, entity.entity_id))
                .zip(record.component);
            let mut bound = None;
            for StoredColor {
                set,
                rgba,
                unchanged,
            } in &record.colors
            {
                let key = format!("{:010}-{position:06}-{set}", display.block.byte_offset);
                let source = || ColorSource {
                    entity: entity.map(|entity| entity.entity_id),
                    block: &display.block.id,
                };
                if let Some((component, color)) = component.filter(|_| *set == COMPONENT) {
                    let appearance = appearances.state(ctx, ir, color.rgba)?;
                    let id = format!("catia:appearance:component-binding#{key}");
                    let precedence = component.ordered.then_some(if color.passes {
                        AppearancePrecedence::Outer
                    } else {
                        AppearancePrecedence::Nearest
                    });
                    let target = component.target.clone();
                    insert_binding(ctx, ir, id, appearance, target, precedence, Some(source()))?;
                    increment_count(&mut result.transferred)?;
                    increment_count(&mut result.components)?;
                    continue;
                }
                let of_body = entity.is_some_and(|entity| {
                    of_bodies.get(&(display.block.id.as_str(), entity.entity_id)) == Some(rgba)
                });
                if bound == Some(*rgba) {
                    increment_count(&mut result.transferred)?;
                    continue;
                }
                if entity.is_some() && !design {
                    if of_body {
                        increment_count(&mut result.transferred)?;
                    } else {
                        increment_count(&mut result.left_out)?;
                    }
                    continue;
                }
                let records = named
                    .filter(|_| bound.is_none())
                    .into_iter()
                    .flatten()
                    .filter(|(arena, _)| *set != EDGES || arena.as_str() != CONTAINERS)
                    .collect::<Vec<_>>();
                match (!records.is_empty()).then_some(records) {
                    Some(records) => {
                        let appearance = appearances.state(ctx, ir, *rgba)?;
                        for (index, (arena, id)) in records.into_iter().enumerate() {
                            let target = AppearanceTarget::Record {
                                arena: arena.clone(),
                                id: id.clone(),
                            };
                            let id = format!("catia:appearance:record-binding#{key}-{index}");
                            let appearance = appearance.clone();
                            insert_binding(ctx, ir, id, appearance, target, None, Some(source()))?;
                        }
                        bound = Some(*rgba);
                        increment_count(&mut result.transferred)?;
                    }
                    None if of_body => increment_count(&mut result.transferred)?,
                    None => {
                        let appearance = appearances.state(ctx, ir, *rgba)?;
                        let faces = entity
                            .filter(|_| bound.is_none())
                            .and_then(|entity| selected.get(&display.record_key(entity)?))
                            .filter(|faces| {
                                faces.iter().all(|face| {
                                    of_faces.get(face).is_none_or(|other| *other == appearance)
                                })
                            });
                        if let Some(faces) = faces {
                            for (index, face) in faces.iter().enumerate() {
                                if of_faces.insert(face.clone(), appearance.clone()).is_some() {
                                    continue;
                                }
                                let id =
                                    format!("catia:appearance:selected-face-binding#{key}-{index}");
                                let target = AppearanceTarget::Face(face.clone());
                                let appearance = appearance.clone();
                                insert_binding(
                                    ctx,
                                    ir,
                                    id,
                                    appearance,
                                    target,
                                    None,
                                    Some(source()),
                                )?;
                            }
                            bound = Some(*rgba);
                            increment_count(&mut result.transferred)?;
                            continue;
                        }
                        let target = AppearanceTarget::Unresolved;
                        let id = format!("catia:appearance:source-binding#{key}");
                        insert_binding(ctx, ir, id, appearance, target, None, Some(source()))?;
                        increment_count(&mut result.unresolved)?;
                        if !*unchanged {
                            let class = entity
                                .and_then(|entity| entity.compact_class.as_ref())
                                .map_or("unnamed", |class| class.name.as_str());
                            let inner = components.zip(display.graph).zip(entity).is_some_and(
                                |((components, graph), entity)| {
                                    components.is_inner(&graph.id, entity.entity_id)
                                },
                            );
                            let place = if inner {
                                " of another document"
                            } else if is_drawing(display) {
                                " of a drawing"
                            } else {
                                ""
                            };
                            let record = format!("{class} {set}{place}");
                            let count: &mut usize = result.unbound.entry(record).or_default();
                            increment_count(count)?;
                        }
                    }
                }
            }
        }
    }
    Ok(result)
}

fn is_drawing(display: &BlockDisplay<'_>) -> bool {
    display
        .graph
        .and_then(|graph| graph.outer_container.as_ref())
        .is_some_and(|container| container.class_name == "CATDrwCont")
}

const CONTAINERS: &str = "containers";

fn design_records(ir: &CadIr) -> BTreeMap<String, Vec<(NonBlankString, Identity)>> {
    let key = |id: &str| id.split_once('#').map(|(_, key)| key.to_owned());
    let mut records = BTreeMap::<String, Vec<_>>::new();
    for container in &ir.design.containers {
        if let Some(key) = key(container.id().as_str()) {
            let record = (
                nonblank_literal!("containers"),
                container.id().clone().into(),
            );
            records.entry(key).or_default().push(record);
        }
    }
    for feature in &ir.design.features {
        if let Some(key) = key(feature.id.as_str()) {
            let record = (nonblank_literal!("features"), feature.id.clone().into());
            records.entry(key).or_default().push(record);
        }
    }
    let entities = ir.design.sketch_entities.iter().map(|entity| {
        let id = Identity::from(entity.id.clone());
        (
            &entity.native_ref,
            (nonblank_literal!("sketch_entities"), id),
        )
    });
    let constraints = ir.design.sketch_constraints.iter().map(|constraint| {
        let id = Identity::from(constraint.id.clone());
        (
            &constraint.native_ref,
            (nonblank_literal!("sketch_constraints"), id),
        )
    });
    for (native, record) in entities.chain(constraints) {
        if let Some(native) = native {
            let named = records.entry(native.as_str().to_owned()).or_default();
            named.push(record);
        }
    }
    records
}

fn face_rows(
    ctx: &DecodeContext<'_>,
    ir: &CadIr,
    families: &FaceFamilies,
    bytes: &[u8],
) -> Result<FaceRows, CodecError> {
    if let Some(faces) = crate::surfacic_mesh::e5_faces(ir) {
        let colors = concatenated_face_colors(bytes).unwrap_or_default();
        let faces = if colors.len() == faces.len() {
            faces
                .into_iter()
                .enumerate()
                .map(|(row, face)| (face.id.clone(), row))
                .collect()
        } else {
            Vec::new()
        };
        return Ok(FaceRows { colors, faces });
    }
    let populations = if families.holds(|family| {
        matches!(
            family,
            FaceFamily::Standard {
                population: Some(_),
                ..
            }
        )
    }) {
        standard_multi_population_face_colors(bytes)
    } else if families.holds(|family| {
        matches!(
            family,
            FaceFamily::PointRun { .. } | FaceFamily::MeshBound { .. }
        )
    }) {
        concatenated_face_colors(bytes)
            .filter(|colors| colors.len() == ir.geometry.faces.len())
            .or_else(|| point_run_face_colors(bytes))
            .map(|colors| vec![colors])
    } else {
        standard_face_colors(ctx, bytes)?.map(|colors| vec![colors])
    };
    match populations {
        Some(populations) => standard_face_rows(ir, families, populations),
        None => Ok(FaceRows {
            colors: concatenated_face_colors(bytes).unwrap_or_default(),
            faces: Vec::new(),
        }),
    }
}

fn standard_face_rows(
    ir: &CadIr,
    families: &FaceFamilies,
    populations: Vec<Vec<[u8; 4]>>,
) -> Result<FaceRows, CodecError> {
    let mut placed = BTreeMap::<(usize, usize), &FaceId>::new();
    let mut unplaced = BTreeSet::new();
    for face in &ir.geometry.faces {
        let family = families.get(&face.id);
        let Some((population, row)) = family.and_then(FaceFamily::population_row) else {
            continue;
        };
        if populations
            .get(population)
            .is_none_or(|colors| row >= colors.len())
        {
            unplaced.insert(population);
        }
        if placed.insert((population, row), &face.id).is_some() {
            unplaced.insert(population);
        }
    }
    let mut rows = FaceRows::default();
    let mut starts = Vec::with_capacity(populations.len());
    for colors in populations {
        starts.push(rows.colors.len());
        rows.colors.extend(colors);
    }
    let mut faces = Vec::new();
    for ((population, row), face) in placed {
        if unplaced.contains(&population) {
            continue;
        }
        let color_row = starts[population]
            .checked_add(row)
            .ok_or_else(|| CodecError::malformed("CATIA appearance color row overflow"))?;
        faces.push((face.clone(), color_row));
    }
    rows.faces = faces;
    Ok(rows)
}

impl Appearances {
    fn state(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        rgba: [u8; 4],
    ) -> Result<AppearanceId, CodecError> {
        if let Some(id) = self.0.get(&rgba) {
            return Ok(id.clone());
        }
        let id = format!("catia:appearance:rgba#{}", LowerHex(&rgba));
        let id = AppearanceId::mint(id).map_err(CodecError::malformed)?;
        ctx.charge_entities(1, "admit CATIA appearance")?;
        ir.model.appearances.push(Appearance::of_color(
            id.clone(),
            "CATIA V5 display color",
            Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3]),
        ));
        self.0.insert(rgba, id.clone());
        Ok(id)
    }
}

#[cfg(test)]
mod tests;
