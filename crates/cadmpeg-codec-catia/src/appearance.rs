// SPDX-License-Identifier: Apache-2.0
//! Transfer of CATIA display colors to neutral appearance bindings
//! (`catia.md` §7.4).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{DecodeContext, DecodeDepth};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::{nonblank_literal, CodecError};
use cadmpeg_ir::appearance::{
    Appearance, AppearanceBinding, AppearancePrecedence, AppearanceTarget,
};
use cadmpeg_ir::hash::LowerHex;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, FaceId, Identity};
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::physics::PhysicalMaterial;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::families::standard::fbb::{
    concatenated_face_colors, point_run_face_colors, standard_face_colors,
    standard_multi_population_face_colors,
};
use crate::native::display::{BlockDisplay, StoredColor, COMPONENT, EDGES};
use crate::native::material::Rendering;
use crate::presentation::{body_colors, Part, Place};
use crate::product::ColorTargets;

/// The appearance of each display color that the transfer has met.
#[derive(Debug, Default)]
pub(crate) struct Appearances(BTreeMap<[u8; 4], AppearanceId>);

const POINT_RUN_FACE: &str = "catia:point_run:face#";

/// The colors of the FBB face rows, and the face of each row that has one.
#[derive(Debug, Default)]
struct FaceRows {
    colors: Vec<[u8; 4]>,
    /// Each bound face and the position of its row in `colors`.
    faces: Vec<(FaceId, usize)>,
}

/// The faces that the selection record of a face names, by the key of the
/// record ([`BlockDisplay::record_key`]).
pub(crate) type SelectedFaces = BTreeMap<String, Vec<FaceId>>;

/// The stored colors of the records and what each became.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RecordColors {
    /// Colors that a body, a face, a design record or a product component has.
    pub(crate) transferred: usize,
    /// The part of `transferred` that a product component has.
    pub(crate) components: usize,
    /// Colors that no neutral object has.
    pub(crate) unresolved: usize,
    /// The part of `unresolved` that a user can have chosen, by the class of
    /// the record, its attribute set, and the document part it stands in.
    pub(crate) unbound: BTreeMap<String, usize>,
    /// Colors of design records that a geometry-depth decode leaves out.
    pub(crate) left_out: usize,
}

impl RecordColors {
    pub(crate) fn decoded(&self) -> usize {
        self.transferred + self.unresolved + self.left_out
    }
}

/// The colors of the FBB face rows of one stream and what each became.
#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct RowColors {
    pub(crate) bound: usize,
    /// Rows without a transferred face.
    pub(crate) unbound: usize,
}

/// Bind the color of each FBB face row to its face.
///
/// E5 faces take the colors of the concatenated FBB rows in E5 record order.
pub(crate) fn bind_faces(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    appearances: &mut Appearances,
    rows: &[u8],
) -> Result<RowColors, CodecError> {
    let rows = face_rows(ctx, ir, rows)?;
    rows.bind(ctx, ir, appearances)
}

/// Bind the face colors of the only stream in `stores` whose face rows bind to
/// the faces. `None` where no stream or several streams do.
pub(crate) fn bind_faces_of_one_store(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    appearances: &mut Appearances,
    stores: &[Vec<u8>],
) -> Result<Option<RowColors>, CodecError> {
    let mut found = None;
    for rows in stores {
        let rows = face_rows(ctx, ir, rows)?;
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
            unbound: self.colors.len() - bound,
        })
    }
}

/// The record that stores a color.
struct ColorSource<'n> {
    entity: Option<u32>,
    block: &'n str,
}

/// Bind the color of each body, the color of each product component, the color
/// of each other record to its design record, and the color of each record in
/// `selected` to the faces that it names.
///
/// A component color that passes to the content of the component overrides the
/// colors in the content. Another one yields to them.
///
/// The color of the edges of a body or a set is not the color of its container.
/// A second color of one record, a color of a record that the design does not
/// hold and that names no face, and a color other than the one that a named
/// face has, name their source record in place of a target.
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
                    result.transferred += 1;
                    result.components += 1;
                    continue;
                }
                let of_body = entity.is_some_and(|entity| {
                    of_bodies.get(&(display.block.id.as_str(), entity.entity_id)) == Some(rgba)
                });
                if bound == Some(*rgba) {
                    result.transferred += 1;
                    continue;
                }
                if entity.is_some() && !design {
                    if of_body {
                        result.transferred += 1;
                    } else {
                        result.left_out += 1;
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
                        result.transferred += 1;
                    }
                    None if of_body => result.transferred += 1,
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
                            result.transferred += 1;
                            continue;
                        }
                        let target = AppearanceTarget::Unresolved;
                        let id = format!("catia:appearance:source-binding#{key}");
                        insert_binding(ctx, ir, id, appearance, target, None, Some(source()))?;
                        result.unresolved += 1;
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
                            *result.unbound.entry(record).or_default() += 1;
                        }
                    }
                }
            }
        }
    }
    Ok(result)
}

/// Whether the block describes the objects of a drawing.
fn is_drawing(display: &BlockDisplay<'_>) -> bool {
    display
        .graph
        .and_then(|graph| graph.outer_container.as_ref())
        .is_some_and(|container| container.class_name == "CATDrwCont")
}

/// The arena of the design's containers.
const CONTAINERS: &str = "containers";

/// The design records by the key `<graph offset>-<entity>` of their native
/// record, or by the native record that a sketch entity or a sketch constraint
/// names.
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

fn face_rows(ctx: &DecodeContext<'_>, ir: &CadIr, bytes: &[u8]) -> Result<FaceRows, CodecError> {
    if let Some(faces) = crate::surfacic_mesh::e5_faces(ir) {
        let colors = concatenated_face_colors(bytes).unwrap_or_default();
        let faces = if colors.len() == faces.len() {
            faces
                .into_iter()
                .map(|face| face.id.clone())
                .zip(0..)
                .collect()
        } else {
            Vec::new()
        };
        return Ok(FaceRows { colors, faces });
    }
    let has_faces = |prefix: &str| {
        let mut faces = ir.geometry.faces.iter();
        faces.any(|face| face.id.as_str().starts_with(prefix))
    };
    let populations = if has_faces("catia:standard:population-") {
        standard_multi_population_face_colors(bytes)
    } else if has_faces(POINT_RUN_FACE) {
        concatenated_face_colors(bytes)
            .filter(|colors| colors.len() == ir.geometry.faces.len())
            .or_else(|| point_run_face_colors(bytes))
            .map(|colors| vec![colors])
    } else {
        standard_face_colors(ctx, bytes)?.map(|colors| vec![colors])
    };
    Ok(match populations {
        Some(populations) => standard_face_rows(ir, populations),
        None => FaceRows {
            colors: concatenated_face_colors(bytes).unwrap_or_default(),
            faces: Vec::new(),
        },
    })
}

/// The rows of the standard and the point-run faces. The identity of a face
/// states its population and its row. A population binds no face where one of
/// its faces has no row, or where two faces have the same row.
fn standard_face_rows(ir: &CadIr, populations: Vec<Vec<[u8; 4]>>) -> FaceRows {
    let mut placed = BTreeMap::<(usize, usize), &FaceId>::new();
    let mut unplaced = BTreeSet::new();
    for face in &ir.geometry.faces {
        let Some((population, row)) = standard_face_population_row(face.id.as_str()) else {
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
    rows.faces = placed
        .into_iter()
        .filter(|((population, _), _)| !unplaced.contains(population))
        .map(|((population, row), face)| (face.clone(), starts[population] + row))
        .collect();
    rows
}

fn standard_face_population_row(id: &str) -> Option<(usize, usize)> {
    let first = id.strip_prefix("catia:standard:face#");
    if let Some(row) = first.or_else(|| id.strip_prefix(POINT_RUN_FACE)) {
        return Some((0, row.parse().ok()?));
    }
    let rest = id.strip_prefix("catia:standard:population-")?;
    let (population, row) = rest.split_once("/face#")?;
    Some((population.parse().ok()?, row.parse().ok()?))
}

impl Appearances {
    /// The appearance of the color `rgba`, which the first call for the color
    /// adds to the model.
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
        ir.model.appearances.push(Appearance {
            id: id.clone(),
            name: None,
            library_id: None,
            asset_guid: None,
            visual_guid: None,
            physical_token: None,
            schema: Some("CATIA V5 display color".to_owned()),
            category: None,
            base_color: Some(Color::from_rgba8(rgba[0], rgba[1], rgba[2], rgba[3])),
            properties: BTreeMap::new(),
            textures: Vec::new(),
        });
        self.0.insert(rgba, id.clone());
        Ok(id)
    }
}

/// State the rendering of the material `material`, the `index`th of the model,
/// and bind it to the material.
pub(crate) fn bind_material(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    index: usize,
    material: &PhysicalMaterial,
    rendering: &Rendering,
) -> Result<(), CodecError> {
    let id = format!("catia:appearance:material#{index}");
    let id = AppearanceId::mint(id).map_err(CodecError::malformed)?;
    ctx.charge_entities(1, "admit CATIA material appearance")?;
    ir.model.appearances.push(Appearance {
        id: id.clone(),
        name: material.name.clone(),
        library_id: None,
        asset_guid: None,
        visual_guid: None,
        physical_token: None,
        schema: Some("CATIA V5 rendering material".to_owned()),
        category: None,
        base_color: rendering.diffuse,
        properties: rendering.properties.clone(),
        textures: Vec::new(),
    });
    let target = AppearanceTarget::Record {
        arena: nonblank_literal!("physical_materials"),
        id: material.id.clone().into(),
    };
    let binding = format!("catia:appearance:material-binding#{index}");
    insert_binding(ctx, ir, binding, id, target, None, None)
}

fn insert_binding(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    id: String,
    appearance: AppearanceId,
    target: impl Into<InstanceTarget<AppearanceTarget>>,
    precedence: Option<AppearancePrecedence>,
    source: Option<ColorSource<'_>>,
) -> Result<(), CodecError> {
    let id = AppearanceBindingId::mint(id).map_err(CodecError::malformed)?;
    ctx.charge_entities(1, "admit CATIA appearance binding")?;
    ir.model.appearance_bindings.push(AppearanceBinding {
        id,
        target: target.into(),
        appearance,
        precedence,
        source_entity_id: source
            .as_ref()
            .and_then(|source| Some(source.entity?.to_string())),
        visible: None,
        channels: BTreeMap::new(),
        native_ref: source.and_then(|source| native_record_id(source.block.to_owned())),
    });
    Ok(())
}

#[cfg(test)]
mod tests;
