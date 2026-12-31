// SPDX-License-Identifier: Apache-2.0
//! The neutral model of a decoded package: product definitions with the
//! occurrences each places, and the display geometry of each geometry member.
//!
//! PVS placements and OL coordinates are in metres (§8.21). The model stores
//! millimetres, so every length is scaled by [`MILLIMETRES_PER_METRE`].

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::graph::{reached, Descent, Refusal};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::{BodyId, ProductDefinitionId};
use cadmpeg_ir::math::array::{cross, dot};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Fraction;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::scalar::{FiniteReal, PositiveReal};
use cadmpeg_ir::tessellation::{Meshed, Tessellation, TessellationMesh, TessellationTriangleGroup};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::ProperRigidTransform;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::unknown::part::{Cause, GivenUpRecord};
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::brep::frames::MILLIMETRES_PER_METRE;
use crate::loss::PvzLossCode;
use crate::ol::{MemberGeometry, Mesh};
use crate::pvs::{DefinitionRole, Placement, Structure};

/// Largest rounding of the three placement basis vectors (§3.10), as
/// [`Transform::similarity`] measures it: an error `e` in the length of a
/// vector is a deviation of `2e`.
const EPS_BASIS_SIMILARITY: f64 = 2e-5;
const EPS_UNIT_SCALE: f64 = 1e-6;
const RETAIN_DEFINITION_TEXT: &str = "pvz_definition_text";
const RETAIN_PLACEMENT_NOTE: &str = "pvz_placement_note";
const RETAIN_APPEARANCE_NOTE: &str = "pvz_appearance_note";
const OPAQUE: f64 = 1.0;
const RETAIN_CHILD_LOSS: &str = "pvz_child_occurrence_loss";
const RETAIN_OCCURRENCE_NAME: &str = "pvz_occurrence_name";

pub(crate) fn definitions(
    ctx: &DecodeContext<'_>,
    structure: &Structure,
    ir: &mut CadIr,
) -> Result<(), CodecError> {
    let mut admitted = u64_from_index(ir.entity_count());
    for (index, definition) in structure.definitions.iter().enumerate() {
        let mut title: Option<&str> = None;
        let mut stated = BTreeSet::new();
        for (ordinal, property) in definition.properties.iter().enumerate() {
            let (stream, name, value) = (
                property.stream.as_ref(),
                property.name.as_ref(),
                property.value.as_ref(),
            );
            if !stated.insert((stream, name, value)) {
                continue;
            }
            if title.is_none() && stream.is_empty() && name == "Title" {
                ctx.retain_bytes(u64_from_index(value.len()), RETAIN_DEFINITION_TEXT)?;
                title = Some(value);
                continue;
            }
            let name = if stream.is_empty() {
                name.to_owned()
            } else {
                format!("{stream}/{name}")
            };
            let attr_bytes = u64_from_index(name.len())
                .checked_add(u64_from_index(value.len()))
                .ok_or_else(|| CodecError::malformed("PVZ attribute text size overflows"))?;
            ctx.retain_bytes(attr_bytes, RETAIN_DEFINITION_TEXT)?;
            ir.model.attributes.push(SourceAttribute {
                values: vec![Some(AttributeValue::String(value.to_owned()))],
                ..SourceAttribute::new(
                    crate::ids::definition_attribute(index, ordinal),
                    AttributeTarget::ProductDefinition(crate::ids::definition(index)).into(),
                    name,
                )
            });
        }
        ctx.retain_bytes(
            u64_from_index(definition.name.len()),
            RETAIN_DEFINITION_TEXT,
        )?;
        ir.model.product_definitions.push(ProductDefinition {
            id: crate::ids::definition(index),
            kind: Some(match definition.role {
                DefinitionRole::Component => ProductDefinitionKind::Part,
                DefinitionRole::IllustrationRoot => ProductDefinitionKind::Group,
            }),
            source_name: (!definition.name.is_empty()).then(|| definition.name.to_string()),
            label: None,
            description: None,
            part_number: None,
            title: title.map(str::to_owned),
            bom_properties: BTreeMap::new(),
            bodies: Vec::new(),
            native_ref: None,
            storage: cadmpeg_ir::products::Storage::Embedded,
            occurrences: Vec::new(),
            instance_bodies: Vec::new(),
            representations: None,
            default_representation: None,
            units: None,
            general_tolerance: None,
            unstated: None,
            active: None,
            generated_from: None,
        });
        ctx.admit_entities(
            u64_from_index(ir.entity_count()),
            &mut admitted,
            "pvz_definition",
        )?;
    }
    Ok(())
}

/// Adds the occurrences each definition places, walking the definition graph
/// from its roots (§3.11). A definition reached from a root lists its child
/// occurrences once, in stored order; a child occurrence of a definition on
/// the path to it closes a cycle and is left out. The expansion adds no
/// occurrence after `max_occurrences` occurrences; it walks on only to count
/// the occurrences it would add, which it gives up by the occurrence ids they
/// would hold.
pub(crate) fn occurrences(
    ctx: &DecodeContext<'_>,
    structure: &Structure,
    max_occurrences: usize,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let definitions = &structure.definitions;
    let targeted: BTreeSet<usize> = definitions
        .iter()
        .flat_map(|definition| definition.occurrences.iter().map(|child| child.definition))
        .collect();
    let roots: Vec<usize> = (0..definitions.len())
        .filter(|index| !targeted.contains(index))
        .collect();
    let max_depth = ctx.policy().limits.max_recursion_depth;
    let mut admitted = u64_from_index(ir.entity_count());
    let mut emitted = 0_usize;
    let mut cycles = Vec::new();
    let mut unplaced = 0_usize;
    let mut past_depth = Vec::new();
    let mut not_similar = Vec::new();
    let mut invalid = 0_usize;
    let mut owned: Vec<Vec<cadmpeg_ir::ids::OccurrenceId>> = vec![Vec::new(); definitions.len()];
    match roots.as_slice() {
        [] if definitions.is_empty() => {}
        [] => losses.push(PvzLossCode::StructureRootAmbiguous.note(
            "the structure has no root definition: each definition is a child of another; none \
             is placed",
        )),
        [root] => set_root(ir, &crate::ids::definition(*root)),
        _ => {
            losses.push(PvzLossCode::StructureRootAmbiguous.note(format!(
                "the structure has {} root definitions, not one; a document definition places \
                 each root",
                roots.len()
            )));
            let root_ids: Vec<_> = roots.iter().copied().map(crate::ids::definition).collect();
            let base = emitted;
            let max_id = base
                .checked_add(roots.len())
                .ok_or_else(|| CodecError::malformed("PVZ occurrence index overflows"))?;
            if let Some(stopped) = ir.place_multiple_roots(
                ctx,
                crate::ids::document(),
                &root_ids,
                &mut cadmpeg_ir::changes::products::RootPlacement {
                    max_occurrences,
                    admitted: &mut admitted,
                    label: "pvz_occurrence",
                },
                |slot| {
                    let index = match base.checked_add(slot) {
                        Some(index) => index,
                        None => max_id,
                    };
                    crate::ids::occurrence(index)
                },
            )? {
                emitted = base
                    .checked_add(stopped)
                    .ok_or_else(|| CodecError::malformed("PVZ occurrence index overflows"))?;
                let dropped = roots
                    .len()
                    .checked_sub(stopped)
                    .ok_or_else(|| CodecError::malformed("PVZ occurrence count underflows"))?;
                unplaced = unplaced
                    .checked_add(dropped)
                    .ok_or_else(|| CodecError::malformed("PVZ unplaced count overflows"))?;
            } else {
                emitted = max_id;
            }
            ctx.admit_entities(
                u64_from_index(ir.entity_count()),
                &mut admitted,
                "pvz_document",
            )?;
        }
    }
    let children = |definition: usize| {
        definitions
            .get(definition)
            .map_or(&[][..], |definition| &definition.occurrences[..])
    };
    let mut walk = Descent::new(max_depth);
    for root in roots.iter().copied() {
        walk.start(root);
        while let Some((parent_definition, next)) =
            walk.next_edge(|definition| children(definition).len())
        {
            let child = &children(parent_definition)[next];
            match walk.enter(child.definition) {
                Ok(()) => {}
                Err(Refusal::Cycle) => {
                    cycles.push((parent_definition, next));
                    continue;
                }
                Err(Refusal::Depth) => {
                    past_depth.push((parent_definition, next));
                    continue;
                }
            }
            if emitted >= max_occurrences {
                unplaced = unplaced
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("PVZ unplaced count overflows"))?;
                continue;
            }
            let transform = match placement(&child.placement) {
                Placed::Similarity(transform, scale) => Some(
                    transform
                        .compose(uniform_scale_transform(scale)?)
                        .map_err(|error| CodecError::malformed(error.to_string()))?,
                ),
                Placed::Affine(transform, defects) => {
                    not_similar.push((emitted, defects));
                    Some(transform)
                }
                Placed::Invalid => {
                    invalid = invalid
                        .checked_add(1)
                        .ok_or_else(|| CodecError::malformed("PVZ invalid count overflows"))?;
                    None
                }
            };
            ctx.retain_bytes(
                u64_from_index(child.feature_id.len()),
                RETAIN_OCCURRENCE_NAME,
            )?;
            let id = crate::ids::occurrence(emitted);
            let mut occurrence = Occurrence::new(
                id.clone(),
                crate::ids::definition(child.definition),
                transform,
            );
            occurrence.name = (!child.feature_id.is_empty()).then(|| child.feature_id.to_string());
            ir.model.occurrences.push(occurrence);
            owned[parent_definition].push(id);
            emitted = emitted
                .checked_add(1)
                .ok_or_else(|| CodecError::malformed("PVZ occurrence count overflows"))?;
            ctx.admit_entities(
                u64_from_index(ir.entity_count()),
                &mut admitted,
                "pvz_occurrence",
            )?;
        }
    }
    let mut owned: BTreeMap<_, _> = owned
        .into_iter()
        .enumerate()
        .map(|(index, occurrences)| (crate::ids::definition(index), occurrences))
        .collect();
    for definition in &mut ir.model.product_definitions {
        if let Some(occurrences) = owned.remove(&definition.id) {
            definition.occurrences = occurrences;
        }
    }
    let placed = reached(roots.iter().copied(), |definition| {
        children(definition).iter().map(|child| child.definition)
    });
    let beyond = reached(
        past_depth.iter().filter_map(|&(definition, occurrence)| {
            Some(children(definition).get(occurrence)?.definition)
        }),
        |definition| children(definition).iter().map(|child| child.definition),
    );
    for definition in beyond.into_iter().filter(|index| !walk.has_reached(*index)) {
        past_depth
            .extend((0..children(definition).len()).map(|occurrence| (definition, occurrence)));
    }
    past_depth.sort_unstable();
    past_depth.dedup();
    let unrooted: Vec<_> = (0..definitions.len())
        .filter(|index| !roots.is_empty() && !placed.contains(index))
        .flat_map(|definition| {
            (0..children(definition).len()).map(move |occurrence| (definition, occurrence))
        })
        .collect();
    give_up_children(
        ctx,
        losses,
        &cycles,
        Cause::Unreadable,
        "the child occurrence closes a definition cycle",
    )?;
    give_up_children(
        ctx,
        losses,
        &unrooted,
        Cause::Unreadable,
        "no root definition leads to the child occurrence, which lies on a definition cycle or \
         below one",
    )?;
    if unplaced > 0 {
        let drop_start = emitted
            .checked_add(1)
            .ok_or_else(|| CodecError::malformed("PVZ occurrence index overflows"))?;
        let drop_end = emitted
            .checked_add(unplaced)
            .ok_or_else(|| CodecError::malformed("PVZ occurrence index overflows"))?;
        let loss = GivenUpRecord::new(
            crate::ids::occurrence(emitted),
            Cause::Undecoded,
            format_args!(
                "decoding stopped at this occurrence, at the limit of \
                 {max_occurrences} occurrences"
            ),
        )
        .dropping((drop_start..drop_end).map(crate::ids::occurrence))
        .loss();
        ctx.retain_bytes(
            u64_from_index(loss.message.len()),
            "pvz_occurrence_limit_loss",
        )?;
        losses.push(loss);
    }
    give_up_children(
        ctx,
        losses,
        &past_depth,
        Cause::Undecoded,
        &format!(
            "the child occurrence lies past the recursion depth limit of {max_depth} definitions"
        ),
    )?;
    if !not_similar.is_empty() {
        let note = PvzLossCode::StructurePlacementNotSimilarity
            .note(affine_message(&not_similar))
            .with_count(u64_from_index(not_similar.len()));
        ctx.retain_bytes(u64_from_index(note.message.len()), RETAIN_PLACEMENT_NOTE)?;
        losses.push(note);
    }
    if invalid > 0 {
        losses.push(PvzLossCode::StructurePlacementInvalid.note(format!(
            "{invalid} placements hold non-finite values; each occurrence states no placement"
        )));
    }
    Ok(())
}

fn give_up_children(
    ctx: &DecodeContext<'_>,
    losses: &mut Vec<LossNote>,
    children: &[(usize, usize)],
    cause: Cause,
    reason: &str,
) -> Result<(), CodecError> {
    for &(definition, occurrence) in children {
        let loss = GivenUpRecord::new(child_occurrence(definition, occurrence), cause, reason)
            .loss()
            .with_entity(child_occurrence(definition, occurrence).to_string());
        ctx.retain_bytes(u64_from_index(loss.message.len()), RETAIN_CHILD_LOSS)?;
        losses.push(loss);
    }
    Ok(())
}

fn child_occurrence(definition: usize, occurrence: usize) -> cadmpeg_ir::ids::Identity {
    cadmpeg_ir::ids::Identity::compose(
        &cadmpeg_ir::identity_namespace!("pvz", "model", "child-occurrence"),
        cadmpeg_ir::ids::IdentityKey::from(definition).dash(occurrence),
    )
}

fn set_root(ir: &mut CadIr, id: &cadmpeg_ir::ids::ProductDefinitionId) {
    if let Some(definition) = ir
        .model
        .product_definitions
        .iter_mut()
        .find(|definition| definition.id == *id)
    {
        definition.storage = Storage::File {
            document: ExternalDocument::default(),
            source: None,
        };
    }
}

fn uniform_scale_transform(scale: PositiveReal) -> Result<Transform, CodecError> {
    let s = scale.get();
    Transform::affine([[s, 0.0, 0.0, 0.0], [0.0, s, 0.0, 0.0], [0.0, 0.0, s, 0.0]])
        .ok_or_else(|| CodecError::malformed("occurrence scale must be finite"))
}

fn affine_message(placements: &[(usize, Vec<BasisDefect>)]) -> String {
    let named = placements
        .iter()
        .map(|(index, defects)| {
            let names: Vec<&str> = defects.iter().map(|defect| defect.name()).collect();
            format!(
                "{} is {}",
                crate::ids::occurrence(*index),
                names.join(" and ")
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    let present: BTreeSet<BasisDefect> = placements
        .iter()
        .flat_map(|(_, defects)| defects.iter().copied())
        .collect();
    let errors: Vec<&str> = present.into_iter().map(BasisDefect::error).collect();
    format!(
        "{} placements have a basis that is not a uniformly scaled right-handed rotation (PVZ-45); \
         each was kept as a general affine transform. A target that stores only a rotation, a \
         translation, and one scale factor per placement {}. Placements: {named}",
        placements.len(),
        errors.join(", ")
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum BasisDefect {
    Mirrored,
    Unequal,
    Skewed,
    Flat,
    OutOfRange,
}

impl BasisDefect {
    fn of(axes: [[f64; 3]; 3]) -> Vec<Self> {
        let largest = axes
            .iter()
            .flatten()
            .fold(0.0_f64, |largest, value| largest.max(value.abs()));
        if largest <= 0.0 {
            return vec![Self::Flat];
        }
        let [x, y, z] = axes.map(|axis| axis.map(|value| value / largest));
        let lengths = [dot(x, x).sqrt(), dot(y, y).sqrt(), dot(z, z).sqrt()];
        let mean = (lengths[0] + lengths[1] + lengths[2]) / 3.0;
        let volume = dot(cross(x, y), z);
        let flat = volume.abs() <= EPS_BASIS_SIMILARITY * lengths[0] * lengths[1] * lengths[2];
        let unequal = lengths
            .iter()
            .any(|length| (length - mean).abs() > EPS_BASIS_SIMILARITY * mean);
        let skewed = [dot(x, y), dot(y, z), dot(z, x)]
            .iter()
            .any(|product| product.abs() > EPS_BASIS_SIMILARITY * mean * mean);
        let defects: Vec<Self> = [
            (!flat && volume < 0.0, Self::Mirrored),
            (unequal, Self::Unequal),
            (skewed, Self::Skewed),
            (flat, Self::Flat),
        ]
        .into_iter()
        .filter_map(|(present, defect)| present.then_some(defect))
        .collect();
        if defects.is_empty() {
            vec![Self::OutOfRange]
        } else {
            defects
        }
    }

    const fn name(self) -> &'static str {
        match self {
            Self::Mirrored => "mirrored",
            Self::Unequal => "scaled by unequal axis lengths",
            Self::Skewed => "skewed",
            Self::Flat => "flattened",
            Self::OutOfRange => "scaled out of the computable range",
        }
    }

    const fn error(self) -> &'static str {
        match self {
            Self::Mirrored => "shows a mirrored part unmirrored",
            Self::Unequal => "gives a part with unequal axis lengths a wrong size",
            Self::Skewed => "gives a skewed part wrong angles",
            Self::Flat => "gives a flattened part a volume",
            Self::OutOfRange => "gives a part out of the computable range a wrong size",
        }
    }
}

enum Placed {
    Similarity(ProperRigidTransform, PositiveReal),
    Affine(Transform, Vec<BasisDefect>),
    Invalid,
}

/// Maps a placement to an occurrence transform and uniform scale (§3.10).
fn placement(placement: &Placement) -> Placed {
    let [tx, ty, tz] = placement
        .translation
        .unwrap_or_default()
        .map(|value| value * MILLIMETRES_PER_METRE);
    let [xx, xy, xz, yx, yy, yz, zx, zy, zz] = placement
        .basis
        .unwrap_or([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);
    let Some(general) = Transform::affine([[xx, yx, zx, tx], [xy, yy, zy, ty], [xz, yz, zz, tz]])
    else {
        return Placed::Invalid;
    };
    match general.scaled_rigid(EPS_BASIS_SIMILARITY) {
        Some((rigid, scale)) if (scale.get() - 1.0).abs() <= EPS_UNIT_SCALE => {
            Placed::Similarity(rigid, PositiveReal::ONE)
        }
        Some((rigid, scale)) => Placed::Similarity(rigid, scale),
        None => Placed::Affine(
            general,
            BasisDefect::of([[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]]),
        ),
    }
}

pub(crate) fn display_geometry(
    ctx: &DecodeContext<'_>,
    member: &str,
    geometry: &MemberGeometry,
    exact: Option<BodyId>,
    definition: Option<ProductDefinitionId>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let of = match (exact, definition) {
        (Some(body), _) => Meshed::Body {
            body,
            faces: Vec::new(),
        },
        (None, Some(definition)) => Meshed::definition(definition),
        (None, None) => Meshed::Unresolved,
    };
    let source_object = NonBlankString::new(member.to_owned()).map(|object_id| {
        cadmpeg_ir::SourceObjectAssociation::new(cadmpeg_ir::codec_id!("pvz"), object_id)
    });
    let mut admitted = u64_from_index(ir.entity_count());
    let mut used = BTreeSet::new();
    let mut rejected = Vec::new();
    let mut untriangulated = 0_usize;
    for (index, mesh) in geometry.meshes.iter().enumerate() {
        if mesh.triangles.is_empty() {
            untriangulated = untriangulated
                .checked_add(mesh.positions.len())
                .ok_or_else(|| {
                    CodecError::malformed("PVZ untriangulated vertex count overflows")
                })?;
            continue;
        }
        let id = crate::ids::tessellation(member, index);
        match tessellation(id.clone(), mesh) {
            Ok(tessellation) => {
                ir.model.tessellations.push(
                    tessellation
                        .with_of(of.clone())
                        .with_source_object(source_object.clone()),
                );
                if let Some(base) = mesh.appearance {
                    used.insert(base);
                    ir.model.appearance_bindings.push(AppearanceBinding::new(
                        crate::ids::appearance_binding(member, index),
                        AppearanceTarget::Tessellation(id.clone()),
                        crate::ids::appearance(member, base),
                    ));
                }
            }
            Err(reason) => rejected.push((id, format!("mesh {index}: {reason}"))),
        }
        ctx.admit_entities(
            u64_from_index(ir.entity_count()),
            &mut admitted,
            "pvz_tessellation",
        )?;
    }
    let mut rejected_values = Vec::new();
    for base in used {
        let Some(defined) = geometry.appearances.defined.get(&base) else {
            continue;
        };
        let (appearance, defects) = appearance(member, base, defined);
        if !defects.is_empty() {
            rejected_values.push(format!(
                "appearance {base} {:?}: {}",
                defined.name,
                defects.join(", ")
            ));
        }
        ir.model.appearances.push(appearance);
    }
    ctx.admit_entities(
        u64_from_index(ir.entity_count()),
        &mut admitted,
        "pvz_appearance",
    )?;
    if untriangulated > 0 {
        losses.push(PvzLossCode::TessellationRecordsUndecoded.note(format!(
            "geometry member {member:?}: {untriangulated} vertices that no triangle primitive \
             indexes were not transferred; line primitives of the surface stream (PVZ-15) index \
             them"
        )));
    }
    losses.extend(rejected.iter().map(|(id, reason)| {
        GivenUpRecord::new(
            id,
            Cause::Unreadable,
            format_args!("geometry member {member:?}: {reason}"),
        )
        .loss()
    }));
    if !rejected_values.is_empty() {
        let note = PvzLossCode::AttributeAppearanceColorRejected
            .note(format!(
                "geometry member {member:?}: {} appearances have a value outside its range: {}",
                rejected_values.len(),
                rejected_values.join("; ")
            ))
            .with_count(u64_from_index(rejected_values.len()));
        ctx.retain_bytes(u64_from_index(note.message.len()), RETAIN_APPEARANCE_NOTE)?;
        losses.push(note);
    }
    Ok(())
}

fn tessellation(id: cadmpeg_ir::ids::TessellationId, mesh: &Mesh) -> Result<Tessellation, String> {
    let positions = mesh
        .positions
        .iter()
        .map(|&[x, y, z]| {
            FinitePoint3::new(Point3::new(
                f64::from(x) * MILLIMETRES_PER_METRE,
                f64::from(y) * MILLIMETRES_PER_METRE,
                f64::from(z) * MILLIMETRES_PER_METRE,
            ))
        })
        .collect::<Option<Vec<_>>>()
        .ok_or("a vertex position is not finite")?;
    let normals = mesh
        .normals
        .as_ref()
        .map(|normals| {
            normals
                .iter()
                .map(|&[x, y, z]| {
                    FiniteVector3::new(Vector3::new(f64::from(x), f64::from(y), f64::from(z)))
                })
                .collect::<Option<Vec<_>>>()
                .ok_or("a vertex normal is not finite")
        })
        .transpose()?;
    let lanes = TessellationMesh::from_list_lanes(positions, mesh.triangles.clone(), normals)
        .map_err(|error| error.to_string())?;
    let groups = mesh
        .patches
        .iter()
        .map(|(patch, triangles)| {
            TessellationTriangleGroup::new(Some(format!("patch {patch}")), triangles.clone())
        })
        .collect();
    Tessellation::from_parts(id, lanes, Vec::new())
        .and_then(|tessellation| tessellation.with_triangle_groups(groups))
        .map_err(|error| error.to_string())
}

/// Builds one appearance (§5.1) and names the values it could not admit. An
/// opacity outside 0 to 1 does not cost the base colour, which is then
/// opaque. Every finite stored value is a property of the appearance, also
/// when it is outside its range.
fn appearance(
    member: &str,
    base: u32,
    defined: &crate::ol::Appearance,
) -> (Appearance, Vec<String>) {
    let values = &defined.values;
    let mut rejected = Vec::new();
    let [r, g, b] = values.base.map(f64::from);
    let opacity = f64::from(values.opacity);
    let opaque = Color::new(r, g, b, OPAQUE);
    let base_color = opaque.map(|color| color.with_alpha(opacity).unwrap_or(color));
    if opaque.is_none() {
        rejected.push(format!(
            "the base colour ({r}, {g}, {b}) is outside 0 to 1 and was not transferred"
        ));
    }
    if Fraction::new(opacity).is_none() {
        rejected.push(if opaque.is_some() {
            format!("the opacity {opacity} is outside 0 to 1, so the base colour is opaque")
        } else {
            format!("the opacity {opacity} is outside 0 to 1")
        });
    }
    let mut properties = BTreeMap::new();
    let channels: [(&str, &[f32]); 6] = [
        ("diffuse", &values.diffuse),
        ("specular", &values.specular),
        ("shininess", std::slice::from_ref(&values.shininess)),
        ("emissive", &values.emissive),
        ("opacity", std::slice::from_ref(&values.opacity)),
        ("base", &values.base),
    ];
    for (name, components) in channels {
        let suffixes: &[&str] = if components.len() == 1 {
            &[""]
        } else {
            &[".r", ".g", ".b"]
        };
        for (suffix, value) in suffixes.iter().zip(components) {
            let label = format!("{name}{suffix}");
            let Some(finite) = FiniteReal::new(f64::from(*value)) else {
                rejected.push(format!("{label} is {value} and was left out"));
                continue;
            };
            if let Some(key) = NonBlankString::new(label) {
                properties.insert(key, finite);
            }
        }
    }
    let appearance = Appearance {
        name: (!defined.name.is_empty()).then(|| defined.name.clone()),
        base_color,
        properties,
        ..Appearance::new(crate::ids::appearance(member, base))
    };
    (appearance, rejected)
}

#[cfg(test)]
mod tests;
