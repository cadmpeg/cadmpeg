// SPDX-License-Identifier: Apache-2.0
//! The `<DefaultView>` of the root document: its viewpoint, which becomes the
//! home view, and the display properties it states for instance paths.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::assets::{image_media_type_from_bytes, Asset, AssetContent, AssetData, AssetId};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::design::nested_override::NestedOverride;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, OccurrenceId, ProductDefinitionId, SavedViewId,
};
use cadmpeg_ir::math::array::{cross, dot, norm};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::scalar::{FinitePoint3, InteriorAngle, PositiveLength, UnitVector3};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::up_axis::UpAxis;
use cadmpeg_ir::views::{SavedView, ViewCamera, ViewProjection};

use crate::container;
use crate::loss::ThreeDxmlLossCode;
use crate::mesh::lower::Lowering;
use crate::package::{Meshes, Package, Sink};
use crate::tessellation::MaterialUse;
use crate::view_records::{PathId, ViewpointRecord};
use crate::xml::ModelInventory;
use crate::xml_util::{self, increment_usize, MaterialTargetRef, RgbaColor};

// resource-cap: MAX_PREVIEW_ASSETS = 4
const MAX_PREVIEW_ASSETS: usize = 64;

// resource-cap: MAX_PREVIEW_ASSET_BYTES = 2
const MAX_PREVIEW_ASSET_BYTES: u64 = 16 * 1024 * 1024;

// resource-cap: MAX_TOTAL_PREVIEW_BYTES = 2
const MAX_TOTAL_PREVIEW_BYTES: u64 = 64 * 1024 * 1024;

/// The largest difference per matrix entry at which a `RelativePosition` is the
/// placement that the product structure already states. Lengths are in
/// millimetres and the two are written with different rounding.
const SAME_PLACEMENT: f64 = 1e-6;

/// Least cosine between the stored right direction and that of the camera.
const SAME_DIRECTION: f64 = 0.999;

/// Shortest vector that has a direction.
const LEAST_LENGTH: f64 = 1e-12;

/// Where an instance path leads in the model.
enum Target {
    /// The root reference.
    Root,
    /// Occurrence indices, outermost first.
    Occurrences(Vec<usize>),
}

/// Resolves a path of instance ids from the root. A path that consists of the
/// root reference names the whole product.
fn resolve(
    package: &Package<'_, '_>,
    sink: &Sink<'_>,
    def_index_by_id: &BTreeMap<&ProductDefinitionId, usize>,
    path: &[PathId],
) -> Option<Target> {
    let graph = package.graph;
    let root_document = package
        .root_member
        .map(|member| member.rsplit('/').next().unwrap_or(member));
    let foreign = path.iter().any(|step| {
        matches!(
            (&step.document, root_document),
            (Some(document), Some(root)) if !document.eq_ignore_ascii_case(root)
        )
    });
    if foreign {
        return None;
    }
    let model = &sink.ir.model;
    let root = graph.root_def_index?;
    if let [only] = path {
        if graph.def_index_by_xml_id.get(&only.id) == Some(&root) {
            return Some(Target::Root);
        }
    }
    let mut owner = model.product_definitions.get(root)?;
    let mut indices = Vec::with_capacity(path.len());
    for step in path {
        let index = *graph.occ_index_by_xml_id.get(&step.id)?;
        let occurrence = model.occurrences.get(index)?;
        if !owner.occurrences.contains(&occurrence.id) {
            return None;
        }
        let next_owner = *def_index_by_id.get(&occurrence.prototype)?;
        owner = model.product_definitions.get(next_owner)?;
        indices.push(index);
    }
    (!indices.is_empty()).then_some(Target::Occurrences(indices))
}

/// The display properties merged over every record of one instance path.
#[derive(Default)]
struct Display<'r> {
    position: Option<[f64; 12]>,
    visible: Option<bool>,
    color: Option<RgbaColor>,
    material_ref: Option<&'r MaterialTargetRef>,
}

/// Counts for the properties that no record of the model holds.
#[derive(Default)]
struct Dropped {
    unresolved: usize,
    root_visibility: usize,
    turned_root: usize,
    root_position: usize,
    moved: usize,
    singular: usize,
}

/// Lowers the default view: the instance properties, then the viewpoints.
pub(crate) fn lower(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    sink: &mut Sink<'_>,
    meshes: &mut Meshes,
) -> Result<(), CodecError> {
    let mut dropped = Dropped::default();
    let turn = apply_properties(ctx, package, sink, meshes, &mut dropped)?;
    lower_viewpoints(ctx, package.inventory, turn.as_ref(), sink)?;
    keep_previews(ctx, package, sink)?;
    report(package.inventory, &dropped, sink);
    Ok(())
}

fn apply_properties(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    sink: &mut Sink<'_>,
    meshes: &mut Meshes,
    dropped: &mut Dropped,
) -> Result<Option<Turn>, CodecError> {
    let def_index_by_id: BTreeMap<&ProductDefinitionId, usize> = sink
        .ir
        .model
        .product_definitions
        .iter()
        .enumerate()
        .map(|(index, definition)| (&definition.id, index))
        .collect();
    let mut by_path: BTreeMap<Vec<usize>, Display<'_>> = BTreeMap::new();
    let mut root = Display::default();
    for property in &package.inventory.default_view_properties {
        ctx.charge_entities(1, "3DXML DefaultView property")?;
        let display = match resolve(package, sink, &def_index_by_id, &property.path) {
            Some(Target::Root) => &mut root,
            Some(Target::Occurrences(indices)) => by_path.entry(indices).or_default(),
            None => {
                increment_usize(&mut dropped.unresolved);
                continue;
            }
        };
        display.position = property.position.or(display.position);
        display.visible = property.visible.or(display.visible);
        display.color = property.color.or(display.color);
        display.material_ref = property.material_ref.as_ref().or(display.material_ref);
    }

    let turn = apply_root(ctx, package, sink, meshes, &root, dropped)?;

    for (indices, display) in by_path {
        let ids: Vec<OccurrenceId> = indices
            .iter()
            .filter_map(|&index| sink.ir.model.occurrences.get(index))
            .map(|occurrence| occurrence.id.clone())
            .collect();
        let (Some(&leaf), Some((leaf_id, above))) = (indices.last(), ids.split_last()) else {
            continue;
        };
        let Some(occurrence) = sink.ir.model.occurrences.get(leaf) else {
            continue;
        };

        // The stored position is the placement of the last instance in its
        // parent: as a rule it repeats `RelativeMatrix` and changes nothing.
        let mut moved = None;
        if let Some(matrix) = display.position {
            match xml_util::matrix_to_transform(matrix) {
                Some(position) if same_placement(occurrence.transform.as_ref(), &position) => {}
                Some(position) => moved = Some(position),
                None => increment_usize(&mut dropped.singular),
            }
        }

        match ids.split_first() {
            Some((_, below)) if !below.is_empty() => {
                if moved.is_some() || display.visible.is_some() {
                    ctx.charge_entities(1, "3DXML DefaultView instance override")?;
                    let mut change = NestedOverride::new(below.iter().cloned().collect());
                    change.transform = moved;
                    change.visible = display.visible;
                    if let Some(first) = indices
                        .first()
                        .and_then(|&index| sink.ir.model.occurrences.get_mut(index))
                    {
                        first.overrides.push(change);
                    }
                }
            }
            _ => {
                if let Some(occurrence) = sink.ir.model.occurrences.get_mut(leaf) {
                    if display.visible.is_some() {
                        occurrence.visible = display.visible;
                    }
                    if occurrence.transform.is_none() {
                        occurrence.transform = moved;
                    } else if moved.is_some() {
                        increment_usize(&mut dropped.moved);
                    }
                }
            }
        }

        if let Some(appearance) = appearance(ctx, sink, meshes, &display)? {
            let key = indices
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join("-");
            let mut target = InstanceTarget::new(AppearanceTarget::Occurrence(leaf_id.clone()));
            target.path = (!above.is_empty()).then(|| above.iter().cloned().collect());
            let precedence = Some(AppearancePrecedence::Outer);
            bind(ctx, sink, &key, target, appearance, precedence)?;
        }
    }
    Ok(turn)
}

/// The columns of a rotation that the default view applies to the root.
struct Turn([[f64; 3]; 3]);

impl Turn {
    /// The rotation that `matrix` states, or none where it also moves, scales,
    /// mirrors, or changes nothing.
    fn of(matrix: [f64; 12]) -> Option<Self> {
        let columns = [
            [matrix[0], matrix[1], matrix[2]],
            [matrix[3], matrix[4], matrix[5]],
            [matrix[6], matrix[7], matrix[8]],
        ];
        let near = |a: f64, b: f64| (a - b).abs() <= SAME_PLACEMENT;
        let orthonormal = columns.iter().enumerate().all(|(row, first)| {
            columns.iter().enumerate().all(|(column, second)| {
                near(dot(*first, *second), f64::from(u8::from(row == column)))
            })
        });
        let right_handed = near(dot(cross(columns[0], columns[1]), columns[2]), 1.0);
        let identity = (0..3).all(|axis| near(columns[axis][axis], 1.0));
        let in_place = matrix[9..].iter().all(|&value| near(value, 0.0));
        (orthonormal && right_handed && in_place && !identity).then_some(Self(columns))
    }

    /// A direction of the scene in the coordinates of the root.
    fn back(&self, direction: [f64; 3]) -> [f64; 3] {
        self.0.map(|column| dot(column, direction))
    }

    /// Whether the turn stands the Y axis of the root along the Z axis of the
    /// scene.
    fn stands_y_up(&self) -> bool {
        (self.0[1][2] - 1.0).abs() <= SAME_PLACEMENT
    }
}

/// Applies what is stated for the root reference, and returns the rotation that
/// the default view gives it.
fn apply_root(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    sink: &mut Sink<'_>,
    meshes: &mut Meshes,
    display: &Display<'_>,
    dropped: &mut Dropped,
) -> Result<Option<Turn>, CodecError> {
    if display.visible == Some(false) {
        increment_usize(&mut dropped.root_visibility);
    }
    // The position of the root turns the whole product in the scene. The model
    // stays in the root's coordinates.
    let turn = display.position.and_then(Turn::of);
    if let Some(turn) = &turn {
        increment_usize(&mut dropped.turned_root);
        if turn.stands_y_up() {
            sink.ir.up_axis = Some(UpAxis::Y);
        }
    } else if display.position.is_some_and(|matrix| {
        let identity = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0];
        !matrix
            .iter()
            .zip(identity)
            .all(|(a, b)| (a - b).abs() <= SAME_PLACEMENT)
    }) {
        increment_usize(&mut dropped.root_position);
    }
    let root = package
        .graph
        .root_def_index
        .and_then(|index| sink.ir.model.product_definitions.get(index))
        .map(|definition| (definition.id.clone(), !definition.occurrences.is_empty()));
    if let (Some((definition, places)), Some(appearance)) =
        (root, appearance(ctx, sink, meshes, display)?)
    {
        let target = InstanceTarget::new(AppearanceTarget::Definition(definition));
        // Precedence ranks a definition only against the instances it places.
        let precedence = places.then_some(AppearancePrecedence::Outer);
        bind(ctx, sink, "root", target, appearance, precedence)?;
    }
    Ok(turn)
}

/// The appearance that the material and colour of `display` give. A stated
/// colour replaces the colour of the material where they differ.
fn appearance(
    ctx: &DecodeContext<'_>,
    sink: &mut Sink<'_>,
    meshes: &mut Meshes,
    display: &Display<'_>,
) -> Result<Option<AppearanceId>, CodecError> {
    if let Some(material) = display.material_ref {
        let mut lowering = Lowering::new(&meshes.catalog, &mut meshes.materials);
        let mat_use = MaterialUse {
            target: material.clone(),
            channel: None,
        };
        if let Some(found) = lowering.material(ctx, &mat_use, display.color, sink)? {
            return Ok(Some(found));
        }
    }
    match display.color {
        Some(color) => {
            sink.appearances
                .ensure_color(sink.ir, ctx, "3DXMLRGBAColorType", color, None)
        }
        None => Ok(None),
    }
}

fn bind(
    ctx: &DecodeContext<'_>,
    sink: &mut Sink<'_>,
    key: &str,
    target: InstanceTarget<AppearanceTarget>,
    appearance: AppearanceId,
    precedence: Option<AppearancePrecedence>,
) -> Result<(), CodecError> {
    let id = AppearanceBindingId::mint(format!("3dxml:model:appearance_binding#dv{key}")).map_err(
        |error| CodecError::malformed(format!("invalid appearance binding id: {error}")),
    )?;
    let mut binding = AppearanceBinding::new(id, target.entity.clone(), appearance);
    binding.target = target;
    binding.precedence = precedence;
    ctx.charge_entities(1, "3DXML DefaultView appearance binding")?;
    sink.ir.model.appearance_bindings.push(binding);
    Ok(())
}

fn same_placement(stated: Option<&Transform>, position: &Transform) -> bool {
    stated.is_some_and(|stated| {
        stated
            .rows()
            .iter()
            .flatten()
            .zip(position.rows().iter().flatten())
            .all(|(a, b)| (a - b).abs() <= SAME_PLACEMENT)
    })
}

fn lower_viewpoints(
    ctx: &DecodeContext<'_>,
    inventory: &ModelInventory,
    turn: Option<&Turn>,
    sink: &mut Sink<'_>,
) -> Result<(), CodecError> {
    let mut emitted = 0_usize;
    for (ordinal, viewpoint) in inventory.viewpoints.iter().enumerate() {
        let camera = match camera(viewpoint, turn) {
            Ok(camera) => camera,
            Err(reason) => {
                sink.losses.push(
                    ThreeDxmlLossCode::ViewNotTransferred
                        .note(format!("`<Viewpoint>` {ordinal}: {reason}")),
                );
                continue;
            }
        };
        if viewpoint
            .right
            .is_some_and(|right| !agrees(viewpoint, right))
        {
            sink.losses
                .push(ThreeDxmlLossCode::ViewNotTransferred.note(format!(
                    "`<Viewpoint>` {ordinal}: `<Right>` is not `<Sight>` crossed with `<Up>`; \
                     the camera follows `<Sight>` and `<Up>`"
                )));
        }
        let id = SavedViewId::mint(format!("3dxml:model:saved_view#{ordinal}"))
            .map_err(|error| CodecError::malformed(format!("invalid saved view id: {error}")))?;
        // The coordinates are those of the document, and the first view is
        // the one that the file opens.
        let mut view = SavedView::new(id, emitted == 0);
        view.camera = Some(camera);
        ctx.charge_entities(1, "3DXML SavedView")?;
        sink.ir.model.saved_views.push(view);
        increment_usize(&mut emitted);
    }
    Ok(())
}

/// The camera of `viewpoint`, in the coordinates of the root. Where the
/// default view turns the root by `turn`, the directions of the viewpoint are
/// those of the scene, and the point it looks at is one of the root.
fn camera(viewpoint: &ViewpointRecord, turn: Option<&Turn>) -> Result<ViewCamera, String> {
    let projection = projection(viewpoint)?;
    let position = viewpoint.position.ok_or("no readable `<Position>`")?;
    let sight = viewpoint.sight.ok_or("no readable `<Sight>`")?;
    let up = viewpoint.up.ok_or("no readable `<Up>`")?;
    let distance = viewpoint
        .target_distance
        .filter(|distance| *distance > 0.0)
        .ok_or("no positive `targetDistance`")?;

    let mut sight = unit(sight).ok_or("`<Sight>` has no direction")?;
    let mut up = up;
    let mut target = position;
    for (target, sight) in target.iter_mut().zip(sight) {
        *target += distance * sight;
    }
    let mut eye = position;
    if let Some(turn) = turn {
        sight = turn.back(sight);
        up = turn.back(up);
        eye = target;
        for (eye, sight) in eye.iter_mut().zip(sight) {
            *eye -= distance * sight;
        }
    }
    // The stored directions are rounded, so the part of `<Up>` along the line
    // of sight is removed.
    let along = dot(up, sight);
    let mut normal = up;
    for (normal, sight) in normal.iter_mut().zip(sight) {
        *normal -= along * sight;
    }
    let up = unit(normal).ok_or("`<Up>` lies along `<Sight>`")?;

    let point = |[x, y, z]: [f64; 3]| {
        FinitePoint3::new(Point3::new(x, y, z)).ok_or("a camera point is out of range")
    };
    Ok(ViewCamera {
        eye: point(eye)?,
        target: point(target)?,
        up: UnitVector3::normalized(Vector3::new(up[0], up[1], up[2]))
            .ok_or("`<Up>` has no direction")?,
        projection,
    })
}

fn projection(viewpoint: &ViewpointRecord) -> Result<ViewProjection, String> {
    match viewpoint.view_type.as_deref() {
        // `visualizedHeight` reaches from the centre of the image to its edge.
        Some("ParallelViewpointType") => viewpoint
            .visualized_height
            .and_then(|half| PositiveLength::new(2.0 * half))
            .map(|height| ViewProjection::Orthographic { height })
            .ok_or_else(|| "no positive `visualizedHeight`".to_owned()),
        // `fieldOfView` is the half angle, in degrees.
        Some("PerspectiveViewpointType") => viewpoint
            .field_of_view
            .and_then(|half| InteriorAngle::new((2.0 * half).to_radians()))
            .map(|field_of_view| ViewProjection::Perspective { field_of_view })
            .ok_or_else(|| "no `fieldOfView` of a half angle below 90 degrees".to_owned()),
        kind => Err(format!(
            "the viewpoint type `{}` is not read",
            kind.unwrap_or_default()
        )),
    }
}

/// Whether the stored right direction is that of a right-handed camera.
fn agrees(viewpoint: &ViewpointRecord, right: [f64; 3]) -> bool {
    let (Some(sight), Some(up)) = (viewpoint.sight, viewpoint.up) else {
        return true;
    };
    match (unit(cross(sight, up)), unit(right)) {
        (Some(cross), Some(right)) => dot(cross, right) > SAME_DIRECTION,
        _ => false,
    }
}

fn unit(vector: [f64; 3]) -> Option<[f64; 3]> {
    let length = norm(vector);
    (length.is_finite() && length > LEAST_LENGTH).then(|| vector.map(|value| value / length))
}

/// Keeps the preview pictures of the package, which no record refers to.
fn keep_previews(
    ctx: &DecodeContext<'_>,
    package: &Package<'_, '_>,
    sink: &mut Sink<'_>,
) -> Result<(), CodecError> {
    let Some(snapshot) = package.snapshot else {
        return Ok(());
    };
    let previews = snapshot
        .entries()
        .iter()
        .filter(|entry| container::is_preview_image(&entry.name));
    let mut kept = 0_usize;
    let mut skipped_capped = 0_usize;
    let mut total_bytes = 0_u64;
    for (ordinal, entry) in previews.enumerate() {
        if kept >= MAX_PREVIEW_ASSETS {
            increment_usize(&mut skipped_capped);
            continue;
        }
        if entry.encrypted
            || entry.uncompressed_size > MAX_PREVIEW_ASSET_BYTES
            || !matches!(
                entry.compression,
                cadmpeg_container::ZipCompression::Stored
                    | cadmpeg_container::ZipCompression::Deflate
                    | cadmpeg_container::ZipCompression::Zstd
            )
        {
            sink.losses
                .push(ThreeDxmlLossCode::PreviewNotTransferred.note(format!(
                    "preview `{}` exceeds admission bounds or uses an unsupported method",
                    entry.name
                )));
            continue;
        }
        if NonBlankString::new(entry.name.clone()).is_none() {
            sink.losses.push(
                ThreeDxmlLossCode::PreviewNotTransferred.note("preview entry has a blank name"),
            );
            continue;
        }
        let picture = match ctx.run_part(|| snapshot.open(ctx, &entry.name))? {
            Ok(picture) => picture,
            Err(error) => {
                sink.losses.push(
                    ThreeDxmlLossCode::PreviewNotTransferred
                        .note(format!("preview `{}` is not read: {error}", entry.name)),
                );
                continue;
            }
        };
        let bytes = picture.window();
        let actual_len = u64_from_index(bytes.len());
        if actual_len > MAX_PREVIEW_ASSET_BYTES {
            sink.losses.push(
                ThreeDxmlLossCode::PreviewNotTransferred
                    .note(format!("preview `{}` exceeds admission bounds", entry.name)),
            );
            continue;
        }
        let Some(next_total) = total_bytes.checked_add(actual_len) else {
            increment_usize(&mut skipped_capped);
            continue;
        };
        if next_total > MAX_TOTAL_PREVIEW_BYTES {
            increment_usize(&mut skipped_capped);
            continue;
        }
        let Some(media_type) = (!bytes.is_empty())
            .then(|| image_media_type_from_bytes(bytes))
            .flatten()
        else {
            sink.losses.push(
                ThreeDxmlLossCode::PreviewNotTransferred
                    .note(format!("preview `{}` holds no known picture", entry.name)),
            );
            continue;
        };
        let id = AssetId::mint(format!("3dxml:model:asset#preview{ordinal}"))
            .map_err(|error| CodecError::malformed(format!("invalid asset id: {error}")))?;
        ctx.charge_entities(1, "3DXML preview asset")?;
        ctx.retain_bytes(actual_len, "3DXML preview asset")?;
        let Some(data) = AssetData::new(bytes.to_vec()) else {
            sink.losses.push(
                ThreeDxmlLossCode::PreviewNotTransferred
                    .note(format!("preview `{}` is empty", entry.name)),
            );
            continue;
        };
        let asset = match Asset::try_new(
            id,
            Some(entry.name.clone()),
            Some(media_type.to_owned()),
            AssetContent::Embedded { data },
            None,
        ) {
            Ok(asset) => asset,
            Err(error) => {
                sink.losses.push(
                    ThreeDxmlLossCode::PreviewNotTransferred
                        .note(format!("preview `{}` is not kept: {error}", entry.name)),
                );
                continue;
            }
        };
        sink.ir.model.assets.push(asset);
        total_bytes = next_total;
        increment_usize(&mut kept);
    }
    if skipped_capped > 0 {
        sink.losses
            .push(ThreeDxmlLossCode::PreviewNotTransferred.note(format!(
                "{skipped_capped} preview picture(s) exceed the preview count or byte limit"
            )));
    }
    Ok(())
}

/// States each kind of view content that the model does not hold.
fn report(inventory: &ModelInventory, dropped: &Dropped, sink: &mut Sink<'_>) {
    let mut note = |code: ThreeDxmlLossCode, number: usize, what: &str| {
        if number > 0 {
            sink.losses.push(code.note(format!("{what} ({number})")));
        }
    };
    let property = ThreeDxmlLossCode::ViewPropertyNotTransferred;
    for (name, &number) in &inventory.unread_view_content {
        note(
            property,
            number,
            &format!("`<DefaultView>` content `{name}` is not read"),
        );
    }
    note(
        property,
        dropped.unresolved,
        "`<DefaultViewProperty>` records whose instance path is not in the product structure",
    );
    note(
        property,
        dropped.root_visibility,
        "`<DefaultViewProperty>` records hide the root reference",
    );
    note(
        property,
        dropped.singular,
        "`<RelativePosition>` matrices that are not a placement",
    );
    note(
        property,
        dropped.moved,
        "instances of the root that the default view places elsewhere than \
         `<RelativeMatrix>` does; the product structure is kept",
    );
    if !inventory.viewpoints.is_empty() {
        note(
            ThreeDxmlLossCode::ViewFrameAssumed,
            dropped.turned_root,
            "the default view turns the root reference: geometry stays in the root's coordinates, \
             viewpoint directions are rotated back by the transpose (inverse) of the root \
             rotation, and the viewed point stays in root coordinates; this frame assumption is \
             not verified against a matching image",
        );
    }
    note(
        ThreeDxmlLossCode::ViewNotTransferred,
        dropped.root_position,
        "the default view moves, scales, or mirrors the root reference; the position is not \
         applied",
    );
    note(
        ThreeDxmlLossCode::ViewNotTransferred,
        inventory
            .viewpoints
            .iter()
            .map(|viewpoint| viewpoint.clip_distances)
            .sum(),
        "`<Viewpoint>` clipping plane distances have no place in a saved view",
    );
    for (name, &number) in &inventory.unread_sections {
        note(
            ThreeDxmlLossCode::DocumentSectionNotTransferred,
            number,
            &format!("root document section `<{name}>` is not read"),
        );
    }
}

#[cfg(test)]
mod tests;
