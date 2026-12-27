// SPDX-License-Identifier: Apache-2.0
//! Scaled or mirrored assembly occurrences split into rigid placements of
//! dedicated variant product definitions (CADIR v11 §9.4 "Occurrence
//! placements").
//!
//! Each occurrence transform `T` that is a non-rigid similarity factors as
//! `T = R * S` where `R` is proper rigid (`det = +1`) and `S` is a canonical
//! uniform scale with optional XY-plane reflection (`diag(s, s, ±s)`).
//! Multiple occurrences of the same prototype sharing `(s, reflected)` share
//! one variant definition. `S` propagates recursively to direct bodies and
//! nested child occurrences so every assembly level uses a rigid
//! `ITEM_DEFINED_TRANSFORMATION`.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
use cadmpeg_ir::design::selection::{OccurrencePath, StepRef};
use cadmpeg_ir::geometry::placement::image::Linear;
use cadmpeg_ir::identity_hash::FastBuildHasher;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AttributeId, BodyId, CurveId, EdgeId, FaceId, OccurrenceId, PmiId,
    PointId, ProductDefinitionId, SurfaceId, VertexId,
};
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition, PmiTarget};
use cadmpeg_ir::presentation::PresentationItem;
use cadmpeg_ir::products::{InstanceBodies, Occurrence, ProductDefinition, Storage};
use cadmpeg_ir::queries::carrier_use::reach_named_carriers;
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::topology::body_reach::{BodyIndex, ReachedIds, UsedRecord};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector3;
use cadmpeg_ir::CadIr;

use crate::dialect::StepSchema;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct SimilarityKey {
    scale_bits: u64,
    reflected: bool,
}

impl SimilarityKey {
    fn is_pure_reflection(self) -> bool {
        self.reflected && f64::from_bits(self.scale_bits) == 1.0
    }
}

/// Factors a non-rigid similarity `transform` into `(rigid, factor, key)` such
/// that `rigid.is_proper_rigid()` and `rigid * factor == transform`.
///
/// For a reflection, `factor = diag(s, s, -s)` (reflection across the
/// prototype's XY plane), so two occurrences reflected across different planes
/// with the same scale share a single variant definition.
fn factor_similarity(transform: Transform) -> Option<(Transform, Transform, SimilarityKey)> {
    if transform.is_proper_rigid() {
        return None;
    }
    let linear = Linear::of(transform);
    let scale = linear.similarity()?;
    if !scale.is_finite() || scale <= 0.0 {
        return None;
    }
    let reflected = linear.reflects();
    let cols = transform.linear_columns().map(FiniteVector3::get);
    let [q0, q1, q2] = cols.map(|col| col.scale(1.0 / scale));
    let q2 = if reflected {
        cadmpeg_ir::math::Vector3::new(-q2.x, -q2.y, -q2.z)
    } else {
        q2
    };
    let rows = transform.rows();
    let rigid = Transform::affine([
        [q0.x, q1.x, q2.x, rows[0][3]],
        [q0.y, q1.y, q2.y, rows[1][3]],
        [q0.z, q1.z, q2.z, rows[2][3]],
    ])?;
    if !rigid.is_proper_rigid() {
        return None;
    }
    let s_z = if reflected { -scale } else { scale };
    let factor = Transform::affine([
        [scale, 0.0, 0.0, 0.0],
        [0.0, scale, 0.0, 0.0],
        [0.0, 0.0, s_z, 0.0],
    ])?;
    Some((
        rigid,
        factor,
        SimilarityKey {
            scale_bits: scale.to_bits(),
            reflected,
        },
    ))
}

fn is_identity(transform: Transform) -> bool {
    transform.rows() == Transform::identity().rows()
}

fn mint_id(kind: &str, original: &str, tag: &str) -> String {
    let key = original.replace('#', "/");
    format!("step:writer:{kind}#{key}@{tag}")
}

#[derive(Clone)]
struct VariantInfo {
    id: ProductDefinitionId,
    /// Original entity ID -> cloned entity ID for every record owned by this variant.
    id_map: HashMap<String, String>,
    /// Original child occurrence ID -> cloned child occurrence ID.
    child_occurrences: HashMap<OccurrenceId, OccurrenceId>,
    /// Original child occurrence ID -> variant created for that child if it was split.
    split_children: HashMap<OccurrenceId, ProductDefinitionId>,
}

/// Replaces scaled or mirrored occurrences with rigid placements of
/// deduplicated variant `ProductDefinition`s whose bodies carry the factored
/// similarity transform (ready for [`super::placed_bodies`] to bake into
/// geometry).
pub(super) fn placed_occurrences<'ir>(
    ctx: &DecodeContext<'_>,
    ir: &'ir CadIr,
    _schema: StepSchema,
) -> Result<(Cow<'ir, CadIr>, Vec<LossNote>), CodecError> {
    let has_non_rigid_similarity = ir.model.occurrences.iter().any(|occ| {
        occ.suppressed != Some(true)
            && !occ.overrides.iter().any(|ov| ov.transform.is_some())
            && occ
                .transform
                .is_some_and(|t| factor_similarity(t).is_some())
    });
    if !has_non_rigid_similarity {
        return Ok((Cow::Borrowed(ir), Vec::new()));
    }

    let mut owned = ir.clone();
    let orig_defs: BTreeMap<ProductDefinitionId, ProductDefinition> = ir
        .model
        .product_definitions
        .iter()
        .map(|d| (d.id.clone(), d.clone()))
        .collect();
    let orig_occs: BTreeMap<OccurrenceId, Occurrence> = ir
        .model
        .occurrences
        .iter()
        .map(|o| (o.id.clone(), o.clone()))
        .collect();
    let orig_appearances = ir.model.appearance_bindings.clone();
    let orig_attributes = ir.model.attributes.clone();
    let orig_pmi = ir.model.pmi.clone();
    let orig_layers: Vec<std::collections::BTreeSet<InstanceTarget<PresentationItem>>> = ir
        .model
        .presentation_layers
        .iter()
        .map(|l| l.items.clone())
        .collect();

    let mut splitter = Splitter {
        ctx,
        source: ir,
        out: &mut owned,
        orig_defs: &orig_defs,
        orig_occs: &orig_occs,
        orig_appearances: &orig_appearances,
        orig_attributes: &orig_attributes,
        orig_pmi: &orig_pmi,
        orig_layers: &orig_layers,
        variants: BTreeMap::new(),
        variant_by_id: HashMap::new(),
        visiting: HashSet::new(),
        next_variant: 1,
        next_meta: 1,
    };

    // Map of original top-level occurrence id -> (new prototype variant id, new rigid transform).
    let mut top_rewrites: HashMap<OccurrenceId, (ProductDefinitionId, Transform)> = HashMap::new();
    for occ in &ir.model.occurrences {
        if occ.suppressed == Some(true) || occ.overrides.iter().any(|ov| ov.transform.is_some()) {
            continue;
        }
        let Some(transform) = occ.transform else {
            continue;
        };
        let Some((rigid, factor, key)) = factor_similarity(transform) else {
            continue;
        };
        if let Some(variant_id) = splitter.ensure_variant(&occ.prototype, factor, key)? {
            top_rewrites.insert(occ.id.clone(), (variant_id, rigid));
        }
    }

    if top_rewrites.is_empty() {
        return Ok((Cow::Borrowed(ir), Vec::new()));
    }

    for occ in &mut splitter.out.model.occurrences {
        if let Some((variant_id, rigid)) = top_rewrites.get(&occ.id) {
            occ.prototype = variant_id.clone();
            occ.transform = (!is_identity(*rigid)).then_some(*rigid);
        }
    }

    // Remap path-qualified targets whose path walks through a split occurrence.
    splitter.remap_path_metadata(&top_rewrites);

    // Prune prototype definitions and intermediate variants (plus their
    // exclusive bodies/records) left unreferenced after occurrence rewriting.
    let created_variants: HashSet<ProductDefinitionId> =
        splitter.variant_by_id.keys().cloned().collect();
    prune_orphaned_prototypes(ctx, ir, &created_variants, &mut owned)?;

    // Keep all modified arenas strictly sorted by ID.
    sort_arenas(&mut owned);

    Ok((Cow::Owned(owned), Vec::new()))
}

struct Splitter<'a> {
    ctx: &'a DecodeContext<'a>,
    source: &'a CadIr,
    out: &'a mut CadIr,
    orig_defs: &'a BTreeMap<ProductDefinitionId, ProductDefinition>,
    orig_occs: &'a BTreeMap<OccurrenceId, Occurrence>,
    orig_appearances: &'a [AppearanceBinding],
    orig_attributes: &'a [SourceAttribute],
    orig_pmi: &'a [PmiAnnotation],
    orig_layers: &'a [std::collections::BTreeSet<InstanceTarget<PresentationItem>>],
    variants: BTreeMap<(ProductDefinitionId, SimilarityKey), VariantInfo>,
    variant_by_id: HashMap<ProductDefinitionId, (ProductDefinitionId, SimilarityKey)>,
    visiting: HashSet<ProductDefinitionId>,
    next_variant: usize,
    next_meta: usize,
}

impl Splitter<'_> {
    fn ensure_variant(
        &mut self,
        prototype: &ProductDefinitionId,
        factor: Transform,
        key: SimilarityKey,
    ) -> Result<Option<ProductDefinitionId>, CodecError> {
        let cache_key = (prototype.clone(), key);
        if let Some(info) = self.variants.get(&cache_key) {
            return Ok(Some(info.id.clone()));
        }
        let Some(proto) = self.orig_defs.get(prototype) else {
            return Ok(None);
        };
        if matches!(proto.storage, Storage::External(_)) {
            return Ok(None);
        }
        if !self.visiting.insert(prototype.clone()) {
            return Ok(None);
        }
        let result = self.build_variant(proto, factor, key);
        self.visiting.remove(prototype);
        result
    }

    fn build_variant(
        &mut self,
        proto: &ProductDefinition,
        factor: Transform,
        key: SimilarityKey,
    ) -> Result<Option<ProductDefinitionId>, CodecError> {
        let tag = format!("v{}", self.next_variant);
        self.next_variant += 1;

        let Ok(variant_id) =
            ProductDefinitionId::mint(mint_id("product-definition", proto.id.as_str(), &tag))
        else {
            return Ok(None);
        };

        let mut id_map: HashMap<String, String> = HashMap::new();
        id_map.insert(proto.id.as_str().to_owned(), variant_id.as_str().to_owned());

        // Collect all topology, geometry, and procedural carrier IDs used by proto's bodies.
        let index = BodyIndex::new(&self.source.geometry);
        let mut reached: ReachedIds<'_> = ReachedIds::default();
        for body_id in &proto.bodies {
            index.walk(UsedRecord::Body(body_id), |record| {
                reached.insert(record.as_str())
            });
        }
        reach_named_carriers(self.ctx, &self.source.geometry, &mut reached)?;

        let mut cloned_body_set: HashSet<String> = HashSet::new();
        for body in &self.source.geometry.bodies {
            if reached.contains(body.id.as_str()) {
                id_map.insert(
                    body.id.as_str().to_owned(),
                    mint_id("body", body.id.as_str(), &tag),
                );
                cloned_body_set.insert(body.id.as_str().to_owned());
            }
        }
        macro_rules! register_arena {
            ($arena:ident, $kind:expr) => {
                for record in &self.source.geometry.$arena {
                    if reached.contains(record.id.as_str()) {
                        id_map.insert(
                            record.id.as_str().to_owned(),
                            mint_id($kind, record.id.as_str(), &tag),
                        );
                    }
                }
            };
        }
        register_arena!(regions, "region");
        register_arena!(shells, "shell");
        register_arena!(faces, "face");
        register_arena!(loops, "loop");
        register_arena!(coedges, "coedge");
        register_arena!(edges, "edge");
        register_arena!(vertices, "vertex");
        register_arena!(points, "point");
        register_arena!(surfaces, "surface");
        register_arena!(curves, "curve");
        register_arena!(pcurves, "pcurve");
        register_arena!(subds, "subd");
        register_arena!(procedural_surfaces, "procedural-surface");
        register_arena!(procedural_curves, "procedural-curve");

        // Build cloned child occurrences first so a nested cycle or failure aborts cleanly
        // before mutating self.out.
        let mut child_occurrences: HashMap<OccurrenceId, OccurrenceId> = HashMap::new();
        let mut split_children: HashMap<OccurrenceId, ProductDefinitionId> = HashMap::new();
        let mut cloned_occs: Vec<Occurrence> = Vec::with_capacity(proto.occurrences.len());
        for child_id in &proto.occurrences {
            let Some(child) = self.orig_occs.get(child_id) else {
                continue;
            };
            let Ok(new_occ_id) = OccurrenceId::mint(mint_id("occurrence", child.id.as_str(), &tag))
            else {
                return Ok(None);
            };
            id_map.insert(child.id.as_str().to_owned(), new_occ_id.as_str().to_owned());
            child_occurrences.insert(child.id.clone(), new_occ_id.clone());

            let child_t = child.transform.unwrap_or_default();
            let Ok(combined) = factor.compose(child_t) else {
                return Ok(None);
            };
            let mut copy = child.clone();
            copy.id = new_occ_id;
            copy.overrides.clear();
            if child.suppressed != Some(true)
                && !child.overrides.iter().any(|ov| ov.transform.is_some())
            {
                if let Some((child_rigid, child_factor, child_key)) = factor_similarity(combined) {
                    if let Some(child_variant) =
                        self.ensure_variant(&child.prototype, child_factor, child_key)?
                    {
                        copy.prototype = child_variant.clone();
                        copy.transform = (!is_identity(child_rigid)).then_some(child_rigid);
                        split_children.insert(child.id.clone(), child_variant);
                    } else {
                        copy.transform = (!is_identity(combined)).then_some(combined);
                    }
                } else {
                    copy.transform = (!is_identity(combined)).then_some(combined);
                }
            } else {
                copy.transform = (!is_identity(combined)).then_some(combined);
            }
            cloned_occs.push(copy);
        }

        // Pre-validate body transforms before mutating geometry.
        let mut body_transforms: HashMap<String, Option<Transform>> = HashMap::new();
        for body in &self.source.geometry.bodies {
            if !cloned_body_set.contains(body.id.as_str()) {
                continue;
            }
            let body_t = body.transform.unwrap_or_default();
            let Ok(combined) = factor.compose(body_t) else {
                return Ok(None);
            };
            body_transforms.insert(
                body.id.as_str().to_owned(),
                (!is_identity(combined)).then_some(combined),
            );
        }

        // Clone geometry & topology records with rewritten identities.
        let mut map =
            IdentityMap::new(|id| Ok(id_map.get(id).map_or(id, String::as_str).to_owned()));
        macro_rules! clone_arena {
            ($arena:ident) => {
                let mut clones = Vec::new();
                for record in &self.source.geometry.$arena {
                    if reached.contains(record.id.as_str()) {
                        clones.push(record.clone().rewrite_identities(self.ctx, &mut map)?);
                    }
                }
                self.out.geometry.$arena.extend(clones);
            };
        }
        clone_arena!(points);
        clone_arena!(surfaces);
        clone_arena!(pcurves);
        clone_arena!(curves);
        clone_arena!(procedural_surfaces);
        clone_arena!(procedural_curves);
        clone_arena!(subds);
        clone_arena!(vertices);
        clone_arena!(edges);
        let new_coedge_start = self.out.geometry.coedges.len();
        clone_arena!(coedges);
        clone_arena!(loops);
        clone_arena!(faces);
        clone_arena!(shells);
        clone_arena!(regions);

        // Close any radial rings on cloned coedges whose radial_next was not cloned.
        close_cloned_rings(&mut self.out.geometry.coedges[new_coedge_start..]);

        // Clone bodies with combined transform `factor * orig_transform`.
        for body in &self.source.geometry.bodies {
            if !cloned_body_set.contains(body.id.as_str()) {
                continue;
            }
            let mut cloned = body.clone().rewrite_identities(self.ctx, &mut map)?;
            cloned.transform = body_transforms[body.id.as_str()];
            self.out.geometry.bodies.push(cloned);
        }
        drop(map);

        // Build variant ProductDefinition.
        let mut variant = proto.clone();
        variant.id = variant_id.clone();
        variant.storage = Storage::Embedded;
        variant.bodies = proto
            .bodies
            .iter()
            .filter_map(|id| {
                id_map
                    .get(id.as_str())
                    .and_then(|s| BodyId::mint(s.clone()).ok())
            })
            .collect();
        variant.occurrences = cloned_occs.iter().map(|o| o.id.clone()).collect();
        variant.instance_bodies = proto
            .instance_bodies
            .iter()
            .filter_map(|ib| {
                let mut steps = Vec::with_capacity(ib.occurrence.0.len());
                for step in &ib.occurrence.0 {
                    let StepRef::Occurrence(occ_id) = &step.occurrence else {
                        return None;
                    };
                    let mapped = child_occurrences
                        .get(occ_id)
                        .cloned()
                        .unwrap_or_else(|| occ_id.clone());
                    steps.push(cadmpeg_ir::design::selection::PathStep {
                        configuration: step.configuration.clone(),
                        ..cadmpeg_ir::design::selection::PathStep::new(StepRef::Occurrence(mapped))
                    });
                }
                let bodies = ib
                    .bodies
                    .iter()
                    .map(|b| {
                        id_map
                            .get(b.as_str())
                            .and_then(|s| BodyId::mint(s.clone()).ok())
                            .unwrap_or_else(|| b.clone())
                    })
                    .collect();
                Some(InstanceBodies {
                    bodies,
                    ..InstanceBodies::new(OccurrencePath(steps))
                })
            })
            .collect();

        self.out.model.occurrences.extend(cloned_occs);
        self.out.model.product_definitions.push(variant);

        // Clone prototype-local appearances, presentation layers, attributes, and compatible PMI.
        self.clone_metadata(&id_map, &tag, key);

        let info = VariantInfo {
            id: variant_id.clone(),
            id_map,
            child_occurrences,
            split_children,
        };
        self.variant_by_id
            .insert(variant_id.clone(), (proto.id.clone(), key));
        self.variants.insert((proto.id.clone(), key), info);
        Ok(Some(variant_id))
    }

    fn clone_metadata(&mut self, id_map: &HashMap<String, String>, tag: &str, key: SimilarityKey) {
        // Appearance bindings (unqualified by path/state).
        for binding in self.orig_appearances {
            if binding.target.path.is_some() || binding.target.state.is_some() {
                continue;
            }
            let Some(new_entity) = remap_appearance_target(&binding.target.entity, id_map) else {
                continue;
            };
            let suffix = format!("{tag}-{}", self.next_meta);
            self.next_meta += 1;
            let Ok(new_id) = AppearanceBindingId::mint(mint_id(
                "appearance-binding",
                binding.id.as_str(),
                &suffix,
            )) else {
                continue;
            };
            let mut copy = binding.clone();
            copy.id = new_id;
            copy.target = InstanceTarget::new(new_entity);
            self.out.model.appearance_bindings.push(copy);
        }

        // Presentation layers (unqualified by path).
        for (layer_idx, orig_items) in self.orig_layers.iter().enumerate() {
            let layer = &mut self.out.model.presentation_layers[layer_idx];
            for item in orig_items {
                if item.path.is_some() {
                    continue;
                }
                let Some(new_entity) = remap_presentation_item(&item.entity, id_map) else {
                    continue;
                };
                layer.items.insert(InstanceTarget::new(new_entity));
            }
        }

        // Source attributes (unqualified by path/state).
        for attr in self.orig_attributes {
            if attr.target.path.is_some() || attr.target.state.is_some() {
                continue;
            }
            let Some(new_entity) = remap_attribute_target(&attr.target.entity, id_map) else {
                continue;
            };
            let suffix = format!("{tag}-{}", self.next_meta);
            self.next_meta += 1;
            let Ok(new_id) = AttributeId::mint(mint_id("attribute", attr.id.as_str(), &suffix))
            else {
                continue;
            };
            let mut copy = attr.clone();
            copy.id = new_id;
            copy.target = InstanceTarget::new(new_entity);
            self.out.model.attributes.push(copy);
        }

        // Prototype-local PMI annotations whose meaning stays valid under this similarity.
        let allow_linear_values = key.is_pure_reflection();
        for annotation in self.orig_pmi {
            if annotation.targets.is_empty()
                || annotation
                    .targets
                    .iter()
                    .any(|t| t.path.is_some() || t.state.is_some())
            {
                continue;
            }
            let compatible = match &annotation.definition {
                PmiDefinition::Datum { .. } | PmiDefinition::Note { .. } => true,
                PmiDefinition::DatumTarget {
                    datum: None,
                    placement: None,
                    basis,
                    ..
                } => basis.is_empty(),
                PmiDefinition::GeometricTolerance {
                    datum_system: None,
                    composite_of: None,
                    ..
                }
                | PmiDefinition::Dimension(_) => allow_linear_values,
                _ => false,
            };
            if !compatible {
                continue;
            }
            let mut any_remapped = false;
            let mut all_valid = true;
            let mut new_targets = Vec::with_capacity(annotation.targets.len());
            for target in &annotation.targets {
                match remap_pmi_target(&target.entity, id_map) {
                    Some(mapped) => {
                        any_remapped = true;
                        new_targets.push(InstanceTarget::new(mapped));
                    }
                    None => {
                        all_valid = false;
                        break;
                    }
                }
            }
            if !any_remapped || !all_valid {
                continue;
            }
            let suffix = format!("{tag}-{}", self.next_meta);
            self.next_meta += 1;
            let Ok(new_id) = PmiId::mint(mint_id("pmi", annotation.id.as_str(), &suffix)) else {
                continue;
            };
            let mut copy = annotation.clone();
            copy.id = new_id;
            copy.targets = new_targets;
            self.out.model.pmi.push(copy);
        }
    }

    fn remap_path_metadata(
        &mut self,
        top_rewrites: &HashMap<OccurrenceId, (ProductDefinitionId, Transform)>,
    ) {
        let variants = &self.variants;
        let variant_by_id = &self.variant_by_id;
        for binding in &mut self.out.model.appearance_bindings {
            let Some(path) = binding.target.path.as_mut() else {
                continue;
            };
            if let Some(info) = resolve_path(variants, variant_by_id, path, top_rewrites) {
                if let Some(mapped) = remap_appearance_target(&binding.target.entity, &info.id_map)
                {
                    binding.target.entity = mapped;
                }
            }
        }
        for layer in &mut self.out.model.presentation_layers {
            layer.items = std::mem::take(&mut layer.items)
                .into_iter()
                .map(|mut item| {
                    if let Some(path) = item.path.as_mut() {
                        if let Some(info) =
                            resolve_path(variants, variant_by_id, path, top_rewrites)
                        {
                            if let Some(mapped) =
                                remap_presentation_item(&item.entity, &info.id_map)
                            {
                                item.entity = mapped;
                            }
                        }
                    }
                    item
                })
                .collect();
        }
        for attr in &mut self.out.model.attributes {
            let Some(path) = attr.target.path.as_mut() else {
                continue;
            };
            if let Some(info) = resolve_path(variants, variant_by_id, path, top_rewrites) {
                if let Some(mapped) = remap_attribute_target(&attr.target.entity, &info.id_map) {
                    attr.target.entity = mapped;
                }
            }
        }
        for annotation in &mut self.out.model.pmi {
            for target in &mut annotation.targets {
                let Some(path) = target.path.as_mut() else {
                    continue;
                };
                if let Some(info) = resolve_path(variants, variant_by_id, path, top_rewrites) {
                    if let Some(mapped) = remap_pmi_target(&target.entity, &info.id_map) {
                        target.entity = mapped;
                    }
                }
            }
        }
    }
}

fn resolve_path<'a>(
    variants: &'a BTreeMap<(ProductDefinitionId, SimilarityKey), VariantInfo>,
    variant_by_id: &'a HashMap<ProductDefinitionId, (ProductDefinitionId, SimilarityKey)>,
    path: &mut OccurrencePath,
    top_rewrites: &HashMap<OccurrenceId, (ProductDefinitionId, Transform)>,
) -> Option<&'a VariantInfo> {
    let first_step = path.0.first()?;
    let StepRef::Occurrence(first_occ) = &first_step.occurrence else {
        return None;
    };
    let (first_variant_id, _) = top_rewrites.get(first_occ)?;
    let mut current = variant_by_id.get(first_variant_id)?;
    let mut info = variants.get(current)?;
    for step in path.0.iter_mut().skip(1) {
        let StepRef::Occurrence(orig_occ) = &step.occurrence else {
            return None;
        };
        let orig_occ = orig_occ.clone();
        let cloned_occ = info.child_occurrences.get(&orig_occ)?.clone();
        step.occurrence = StepRef::Occurrence(cloned_occ);
        let child_variant_id = info.split_children.get(&orig_occ)?;
        current = variant_by_id.get(child_variant_id)?;
        info = variants.get(current)?;
    }
    Some(info)
}

fn close_cloned_rings(coedges: &mut [cadmpeg_ir::topology::Coedge]) {
    if coedges.is_empty() {
        return;
    }
    let known: HashMap<&str, usize, FastBuildHasher> = coedges
        .iter()
        .enumerate()
        .map(|(i, c)| (c.id.as_str(), i))
        .collect();
    let mut by_edge: HashMap<&str, Vec<usize>, FastBuildHasher> = HashMap::default();
    for (i, c) in coedges.iter().enumerate() {
        by_edge.entry(c.edge.as_str()).or_default().push(i);
    }
    let mut updates = Vec::new();
    for (i, c) in coedges.iter().enumerate() {
        if !known.contains_key(c.radial_next.as_str()) {
            let ring = &by_edge[c.edge.as_str()];
            let pos = ring.iter().position(|&idx| idx == i).unwrap_or(0);
            let next = ring[(pos + 1) % ring.len()];
            updates.push((i, coedges[next].id.clone()));
        }
    }
    for (i, next_id) in updates {
        coedges[i].radial_next = next_id;
    }
}

macro_rules! remap_id {
    ($ty:ident, $id:expr, $map:expr) => {
        $map.get($id.as_str())
            .and_then(|s| $ty::mint(s.clone()).ok())
    };
}

fn remap_appearance_target(
    target: &AppearanceTarget,
    map: &HashMap<String, String>,
) -> Option<AppearanceTarget> {
    Some(match target {
        AppearanceTarget::Body(id) => AppearanceTarget::Body(remap_id!(BodyId, id, map)?),
        AppearanceTarget::Face(id) => AppearanceTarget::Face(remap_id!(FaceId, id, map)?),
        AppearanceTarget::Edge(id) => AppearanceTarget::Edge(remap_id!(EdgeId, id, map)?),
        AppearanceTarget::Vertex(id) => AppearanceTarget::Vertex(remap_id!(VertexId, id, map)?),
        AppearanceTarget::Surface(id) => AppearanceTarget::Surface(remap_id!(SurfaceId, id, map)?),
        AppearanceTarget::Curve(id) => AppearanceTarget::Curve(remap_id!(CurveId, id, map)?),
        AppearanceTarget::Point(id) => AppearanceTarget::Point(remap_id!(PointId, id, map)?),
        AppearanceTarget::Occurrence(id) => {
            AppearanceTarget::Occurrence(remap_id!(OccurrenceId, id, map)?)
        }
        AppearanceTarget::Definition(id) => {
            AppearanceTarget::Definition(remap_id!(ProductDefinitionId, id, map)?)
        }
        _ => return None,
    })
}

fn remap_presentation_item(
    item: &PresentationItem,
    map: &HashMap<String, String>,
) -> Option<PresentationItem> {
    Some(match item {
        PresentationItem::Body { body } => PresentationItem::Body {
            body: remap_id!(BodyId, body, map)?,
        },
        PresentationItem::Face { face } => PresentationItem::Face {
            face: remap_id!(FaceId, face, map)?,
        },
        PresentationItem::Edge { edge } => PresentationItem::Edge {
            edge: remap_id!(EdgeId, edge, map)?,
        },
        PresentationItem::Vertex { vertex } => PresentationItem::Vertex {
            vertex: remap_id!(VertexId, vertex, map)?,
        },
        PresentationItem::Point { point } => PresentationItem::Point {
            point: remap_id!(PointId, point, map)?,
        },
        PresentationItem::Curve { curve } => PresentationItem::Curve {
            curve: remap_id!(CurveId, curve, map)?,
        },
        PresentationItem::Surface { surface } => PresentationItem::Surface {
            surface: remap_id!(SurfaceId, surface, map)?,
        },
        PresentationItem::Product { product } => PresentationItem::Product {
            product: remap_id!(ProductDefinitionId, product, map)?,
        },
        PresentationItem::Occurrence { occurrence } => PresentationItem::Occurrence {
            occurrence: remap_id!(OccurrenceId, occurrence, map)?,
        },
        _ => return None,
    })
}

fn remap_attribute_target(
    target: &AttributeTarget,
    map: &HashMap<String, String>,
) -> Option<AttributeTarget> {
    use cadmpeg_ir::ids::{CoedgeId, LoopId, RegionId, ShellId};
    Some(match target {
        AttributeTarget::Body(id) => AttributeTarget::Body(remap_id!(BodyId, id, map)?),
        AttributeTarget::Face(id) => AttributeTarget::Face(remap_id!(FaceId, id, map)?),
        AttributeTarget::Shell(id) => AttributeTarget::Shell(remap_id!(ShellId, id, map)?),
        AttributeTarget::Loop(id) => AttributeTarget::Loop(remap_id!(LoopId, id, map)?),
        AttributeTarget::Coedge(id) => AttributeTarget::Coedge(remap_id!(CoedgeId, id, map)?),
        AttributeTarget::Edge(id) => AttributeTarget::Edge(remap_id!(EdgeId, id, map)?),
        AttributeTarget::Vertex(id) => AttributeTarget::Vertex(remap_id!(VertexId, id, map)?),
        AttributeTarget::Region(id) => AttributeTarget::Region(remap_id!(RegionId, id, map)?),
        AttributeTarget::Surface(id) => AttributeTarget::Surface(remap_id!(SurfaceId, id, map)?),
        AttributeTarget::Curve(id) => AttributeTarget::Curve(remap_id!(CurveId, id, map)?),
        AttributeTarget::Point(id) => AttributeTarget::Point(remap_id!(PointId, id, map)?),
        AttributeTarget::ProductDefinition(id) => {
            AttributeTarget::ProductDefinition(remap_id!(ProductDefinitionId, id, map)?)
        }
        AttributeTarget::Occurrence(id) => {
            AttributeTarget::Occurrence(remap_id!(OccurrenceId, id, map)?)
        }
        _ => return None,
    })
}

fn remap_pmi_target(target: &PmiTarget, map: &HashMap<String, String>) -> Option<PmiTarget> {
    Some(match target {
        PmiTarget::Body { body } => PmiTarget::Body {
            body: remap_id!(BodyId, body, map)?,
        },
        PmiTarget::Face { face } => PmiTarget::Face {
            face: remap_id!(FaceId, face, map)?,
        },
        PmiTarget::Edge { edge } => PmiTarget::Edge {
            edge: remap_id!(EdgeId, edge, map)?,
        },
        PmiTarget::Vertex { vertex } => PmiTarget::Vertex {
            vertex: remap_id!(VertexId, vertex, map)?,
        },
        PmiTarget::Point { point } => PmiTarget::Point {
            point: remap_id!(PointId, point, map)?,
        },
        PmiTarget::Curve { curve } => PmiTarget::Curve {
            curve: remap_id!(CurveId, curve, map)?,
        },
        PmiTarget::Product { product } => PmiTarget::Product {
            product: remap_id!(ProductDefinitionId, product, map)?,
        },
        PmiTarget::Occurrence { occurrence } => PmiTarget::Occurrence {
            occurrence: remap_id!(OccurrenceId, occurrence, map)?,
        },
        PmiTarget::Surface { surface } => PmiTarget::Surface {
            surface: remap_id!(SurfaceId, surface, map)?,
        },
        _ => return None,
    })
}

fn prune_orphaned_prototypes(
    ctx: &DecodeContext<'_>,
    original: &CadIr,
    created_variants: &HashSet<ProductDefinitionId>,
    owned: &mut CadIr,
) -> Result<(), CodecError> {
    let mut originally_placed: HashSet<ProductDefinitionId> = original
        .model
        .occurrences
        .iter()
        .map(|occ| occ.prototype.clone())
        .collect();
    originally_placed.extend(created_variants.iter().cloned());
    if originally_placed.is_empty() {
        return Ok(());
    }

    let mut dropped_defs: HashSet<ProductDefinitionId> = HashSet::new();
    let mut dropped_occs: HashSet<OccurrenceId> = HashSet::new();
    let mut dropped_bodies: HashSet<BodyId> = HashSet::new();
    loop {
        let incoming: HashSet<ProductDefinitionId> = owned
            .model
            .occurrences
            .iter()
            .map(|occ| occ.prototype.clone())
            .collect();
        let newly_dropped: Vec<ProductDefinitionId> = owned
            .model
            .product_definitions
            .iter()
            .filter(|def| originally_placed.contains(&def.id) && !incoming.contains(&def.id))
            .map(|def| def.id.clone())
            .collect();
        if newly_dropped.is_empty() {
            break;
        }
        let newly_set: HashSet<&ProductDefinitionId> = newly_dropped.iter().collect();
        let mut owned_occs = HashSet::new();
        for def in &owned.model.product_definitions {
            if newly_set.contains(&def.id) {
                owned_occs.extend(def.occurrences.iter().cloned());
                dropped_bodies.extend(def.bodies.iter().cloned());
                dropped_defs.insert(def.id.clone());
            }
        }
        dropped_occs.extend(owned_occs.iter().cloned());
        owned
            .model
            .product_definitions
            .retain(|def| !newly_set.contains(&def.id));
        owned
            .model
            .occurrences
            .retain(|occ| !owned_occs.contains(&occ.id));
    }

    if dropped_defs.is_empty() {
        return Ok(());
    }

    let kept_bodies: HashSet<BodyId> = owned
        .model
        .product_definitions
        .iter()
        .flat_map(|def| {
            def.bodies
                .iter()
                .chain(def.instance_bodies.iter().flat_map(|ib| ib.bodies.iter()))
        })
        .cloned()
        .collect();
    dropped_bodies.retain(|id| !kept_bodies.contains(id));

    let mut dropped_ids: HashSet<String> = dropped_defs
        .iter()
        .map(|id| id.as_str().to_owned())
        .chain(dropped_occs.iter().map(|id| id.as_str().to_owned()))
        .chain(dropped_bodies.iter().map(|id| id.as_str().to_owned()))
        .collect();

    if !dropped_bodies.is_empty() {
        let index = BodyIndex::new(&owned.geometry);
        let mut dropped_reached: ReachedIds<'_> = ReachedIds::default();
        for body_id in &dropped_bodies {
            index.walk(UsedRecord::Body(body_id), |record| {
                dropped_reached.insert(record.as_str())
            });
        }
        reach_named_carriers(ctx, &owned.geometry, &mut dropped_reached)?;

        let mut kept_reached: ReachedIds<'_> = ReachedIds::default();
        for body in &owned.geometry.bodies {
            if !dropped_bodies.contains(&body.id) {
                index.walk(UsedRecord::Body(&body.id), |record| {
                    kept_reached.insert(record.as_str())
                });
            }
        }
        reach_named_carriers(ctx, &owned.geometry, &mut kept_reached)?;

        let exclusive: HashSet<String> = dropped_reached
            .into_iter()
            .filter(|id| !kept_reached.contains(id))
            .map(str::to_owned)
            .collect();
        dropped_ids.extend(exclusive.iter().cloned());

        owned
            .geometry
            .bodies
            .retain(|body| !dropped_bodies.contains(&body.id));
        macro_rules! retain_arena {
            ($arena:ident) => {
                owned
                    .geometry
                    .$arena
                    .retain(|record| !exclusive.contains(record.id.as_str()));
            };
        }
        retain_arena!(regions);
        retain_arena!(shells);
        retain_arena!(faces);
        retain_arena!(loops);
        retain_arena!(coedges);
        retain_arena!(edges);
        retain_arena!(vertices);
        retain_arena!(points);
        retain_arena!(surfaces);
        retain_arena!(curves);
        retain_arena!(pcurves);
        retain_arena!(subds);
        retain_arena!(procedural_surfaces);
        retain_arena!(procedural_curves);
    }

    owned
        .model
        .appearance_bindings
        .retain(|binding| !target_uses_dropped_appearance(&binding.target.entity, &dropped_ids));
    for layer in &mut owned.model.presentation_layers {
        layer
            .items
            .retain(|item| !item_uses_dropped(&item.entity, &dropped_ids));
    }
    owned
        .model
        .attributes
        .retain(|attr| !target_uses_dropped_attribute(&attr.target.entity, &dropped_ids));
    owned.model.pmi.retain(|ann| {
        !ann.targets
            .iter()
            .any(|t| target_uses_dropped_pmi(&t.entity, &dropped_ids))
    });
    Ok(())
}

fn target_uses_dropped_appearance(target: &AppearanceTarget, dropped: &HashSet<String>) -> bool {
    let id = match target {
        AppearanceTarget::Body(id) => id.as_str(),
        AppearanceTarget::Face(id) => id.as_str(),
        AppearanceTarget::Edge(id) => id.as_str(),
        AppearanceTarget::Vertex(id) => id.as_str(),
        AppearanceTarget::Surface(id) => id.as_str(),
        AppearanceTarget::Curve(id) => id.as_str(),
        AppearanceTarget::Point(id) => id.as_str(),
        AppearanceTarget::Occurrence(id) => id.as_str(),
        AppearanceTarget::Definition(id) => id.as_str(),
        _ => return false,
    };
    dropped.contains(id)
}

fn item_uses_dropped(item: &PresentationItem, dropped: &HashSet<String>) -> bool {
    let id = match item {
        PresentationItem::Body { body } => body.as_str(),
        PresentationItem::Face { face } => face.as_str(),
        PresentationItem::Edge { edge } => edge.as_str(),
        PresentationItem::Vertex { vertex } => vertex.as_str(),
        PresentationItem::Point { point } => point.as_str(),
        PresentationItem::Curve { curve } => curve.as_str(),
        PresentationItem::Surface { surface } => surface.as_str(),
        PresentationItem::Product { product } => product.as_str(),
        PresentationItem::Occurrence { occurrence } => occurrence.as_str(),
        _ => return false,
    };
    dropped.contains(id)
}

fn target_uses_dropped_attribute(target: &AttributeTarget, dropped: &HashSet<String>) -> bool {
    let id = match target {
        AttributeTarget::Body(id) => id.as_str(),
        AttributeTarget::Face(id) => id.as_str(),
        AttributeTarget::Shell(id) => id.as_str(),
        AttributeTarget::Loop(id) => id.as_str(),
        AttributeTarget::Coedge(id) => id.as_str(),
        AttributeTarget::Edge(id) => id.as_str(),
        AttributeTarget::Vertex(id) => id.as_str(),
        AttributeTarget::Region(id) => id.as_str(),
        AttributeTarget::Surface(id) => id.as_str(),
        AttributeTarget::Curve(id) => id.as_str(),
        AttributeTarget::Point(id) => id.as_str(),
        AttributeTarget::ProductDefinition(id) => id.as_str(),
        AttributeTarget::Occurrence(id) => id.as_str(),
        _ => return false,
    };
    dropped.contains(id)
}

fn target_uses_dropped_pmi(target: &PmiTarget, dropped: &HashSet<String>) -> bool {
    let id = match target {
        PmiTarget::Body { body } => body.as_str(),
        PmiTarget::Face { face } => face.as_str(),
        PmiTarget::Edge { edge } => edge.as_str(),
        PmiTarget::Vertex { vertex } => vertex.as_str(),
        PmiTarget::Point { point } => point.as_str(),
        PmiTarget::Curve { curve } => curve.as_str(),
        PmiTarget::Product { product } => product.as_str(),
        PmiTarget::Occurrence { occurrence } => occurrence.as_str(),
        PmiTarget::Surface { surface } => surface.as_str(),
        _ => return false,
    };
    dropped.contains(id)
}

fn sort_arenas(ir: &mut CadIr) {
    macro_rules! sort_by_id {
        ($($path:expr),* $(,)?) => {
            $($path.sort_by(|a, b| a.id.cmp(&b.id));)*
        };
    }
    sort_by_id!(
        ir.geometry.bodies,
        ir.geometry.regions,
        ir.geometry.shells,
        ir.geometry.faces,
        ir.geometry.loops,
        ir.geometry.coedges,
        ir.geometry.edges,
        ir.geometry.vertices,
        ir.geometry.points,
        ir.geometry.surfaces,
        ir.geometry.curves,
        ir.geometry.pcurves,
        ir.geometry.subds,
        ir.geometry.procedural_surfaces,
        ir.geometry.procedural_curves,
        ir.model.product_definitions,
        ir.model.occurrences,
        ir.model.appearance_bindings,
        ir.model.attributes,
        ir.model.pmi,
    );
}
