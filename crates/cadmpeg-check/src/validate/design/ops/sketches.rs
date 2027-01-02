// SPDX-License-Identifier: Apache-2.0
//! Sketches (§6.1): ownership, the space of each entity and constraint,
//! defining forms and roles, relation operands, patterns, regions, and the
//! parameters sketch dimensions bind.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::report::check::Ruled;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::graph::keyed_cycles;

use super::body::{self, RunKind};
use super::{error, missing_record, Site};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, CircleSide, Contact, DefiningRole, DerivationMode, DistanceAxis,
    EntityDefinition, EntityForm, Operand, Planar, PlanarCurve, Sketch, SketchConstraint,
    SketchEntity, SketchLoop, SketchPatternDirection, SketchPatternLayout, SketchPlane,
    SketchRelation, Spatial, SpatialCurve, TextAlign, TextLayout, TextVerticalBox,
};
use cadmpeg_ir::design::regions::{ArrangedEntity, EntityRole};
use cadmpeg_ir::design::selection::{BoundaryUse, PickTarget, PrincipalEntity, SketchRegion};
use cadmpeg_ir::report::check::Finding;

use super::super::names::sketch_layout_coordinates;
use super::super::sketch_shape::{stated_bounded, stated_shape, EntityShape, Shape, Shaped};
use cadmpeg_ir::queries::design::{DesignRecords, MemberKey};

/// The ids and curves of one sketch space.
trait Space: Shaped + Sized {
    const PLANAR: bool;
    const NAME: &'static str;
    fn sketch(id: &Self::Sketch) -> &str;
    fn entity(id: &Self::Entity) -> &str;
    fn constraint(id: &Self::Constraint) -> &str;
    /// Whether a sketch of the space holds the curve as one off its plane.
    fn off_plane(curve: &Self::Curve) -> bool;
    /// Whether the curve is an ellipse whose second radius exceeds its first.
    fn minor_exceeds_major(curve: &Self::Curve) -> bool;
    /// Whether the entity counts as a curve operand (ignoring `construction`).
    fn is_curve(entity: &SketchEntity<Self>) -> bool;
    fn entities<'a>(index: &DesignRecords<'a>) -> &'a [SketchEntity<Self>];
    fn entity_by_id<'a>(index: &DesignRecords<'a>, id: &str) -> Option<&'a SketchEntity<Self>>;
    fn constraints<'a>(index: &DesignRecords<'a>) -> &'a [SketchConstraint<Self>];
}

impl Space for Planar {
    const PLANAR: bool = true;
    const NAME: &'static str = "planar";

    fn sketch(id: &Self::Sketch) -> &str {
        id.as_str()
    }

    fn entity(id: &Self::Entity) -> &str {
        id.as_str()
    }

    fn constraint(id: &Self::Constraint) -> &str {
        id.as_str()
    }

    fn off_plane(curve: &PlanarCurve) -> bool {
        matches!(curve, PlanarCurve::Spatial(_))
    }

    fn minor_exceeds_major(curve: &PlanarCurve) -> bool {
        matches!(
            curve,
            PlanarCurve::Ellipse { radii: [major, minor], .. } if minor.get() > major.get()
        )
    }

    fn is_curve(entity: &SketchEntity<Self>) -> bool {
        let mut arranged = ArrangedEntity::from(entity);
        arranged.construction = false;
        arranged.role() == EntityRole::Curve
    }

    fn entities<'a>(index: &DesignRecords<'a>) -> &'a [SketchEntity<Self>] {
        &index.ir.design.sketch_entities
    }

    fn entity_by_id<'a>(index: &DesignRecords<'a>, id: &str) -> Option<&'a SketchEntity<Self>> {
        index.sketch_entities.get(id).copied()
    }

    fn constraints<'a>(index: &DesignRecords<'a>) -> &'a [SketchConstraint<Self>] {
        &index.ir.design.sketch_constraints
    }
}

impl Space for Spatial {
    const PLANAR: bool = false;
    const NAME: &'static str = "spatial";

    fn sketch(id: &Self::Sketch) -> &str {
        id.as_str()
    }

    fn entity(id: &Self::Entity) -> &str {
        id.as_str()
    }

    fn constraint(id: &Self::Constraint) -> &str {
        id.as_str()
    }

    fn off_plane(_: &SpatialCurve) -> bool {
        false
    }

    fn minor_exceeds_major(_: &SpatialCurve) -> bool {
        false
    }

    fn is_curve(entity: &SketchEntity<Self>) -> bool {
        stated_shape(&entity.definition).is_none_or(|shape| shape.entity_class().suits_curve())
            && !matches!(
                &entity.definition,
                EntityDefinition::Defined { form, .. }
                    if matches!(form.as_ref(), EntityForm::Text(_) | EntityForm::BlockInstance(_))
            )
    }

    fn entities<'a>(index: &DesignRecords<'a>) -> &'a [SketchEntity<Self>] {
        &index.ir.design.spatial_sketch_entities
    }

    fn entity_by_id<'a>(index: &DesignRecords<'a>, id: &str) -> Option<&'a SketchEntity<Self>> {
        index.spatial_sketch_entities.get(id).copied()
    }

    fn constraints<'a>(index: &DesignRecords<'a>) -> &'a [SketchConstraint<Self>] {
        &index.ir.design.spatial_sketch_constraints
    }
}

struct Entities<'a, S: Space> {
    by_id: BTreeMap<&'a str, &'a SketchEntity<S>>,
    roles: BTreeMap<(&'a str, String), (&'a DefiningRole, Vec<&'a str>)>,
}

impl<'a, S: Space> Entities<'a, S> {
    fn new(entities: &'a [SketchEntity<S>]) -> Self {
        let mut by_id = BTreeMap::new();
        let mut roles: BTreeMap<_, (&DefiningRole, Vec<&str>)> = BTreeMap::new();
        for entity in entities {
            by_id.entry(S::entity(&entity.id)).or_insert(entity);
            for role in &entity.roles {
                roles
                    .entry((S::entity(&role.of), role_key(&role.role)))
                    .or_insert((&role.role, Vec::new()))
                    .1
                    .push(S::entity(&entity.id));
            }
        }
        Self { by_id, roles }
    }

    fn shape(&self, id: &str) -> Option<Shape> {
        stated_shape(&self.by_id.get(id)?.definition)
    }

    fn bounded(&self, id: &str) -> Option<bool> {
        stated_bounded(&self.by_id.get(id)?.definition)
    }

    fn form(&self, id: &str) -> Option<&'a EntityForm<S>> {
        match &self.by_id.get(id)?.definition {
            EntityDefinition::Defined { form, .. } => Some(form),
            EntityDefinition::Free(_) => None,
        }
    }

    fn point(&self, id: &str) -> bool {
        self.by_id
            .get(id)
            .is_none_or(|entity| EntityShape::of(&entity.definition).may_be_point())
    }

    fn curve(&self, id: &str) -> bool {
        self.by_id.get(id).is_none_or(|entity| S::is_curve(entity))
    }

    fn refuses(&self, id: &str, test: impl Fn(Shape) -> bool) -> bool {
        self.shape(id).is_some_and(|shape| !test(shape))
    }

    fn bounds(&self, point: &str, curve: &str) -> bool {
        [DefiningRole::Start, DefiningRole::End].iter().any(|role| {
            self.roles
                .get(&(curve, role_key(role)))
                .is_some_and(|(_, holders)| holders.contains(&point))
        })
    }

    fn holds(&self, of: &str, role: &DefiningRole) -> bool {
        self.roles.contains_key(&(of, role_key(role)))
    }

    fn spline(&self, id: &str) -> bool {
        matches!(self.form(id), Some(EntityForm::Interpolated(_)))
            || matches!(self.shape(id), Some(Shape::Nurbs { .. }))
    }
}

fn role_key(role: &DefiningRole) -> String {
    format!("{role:?}")
}

fn shape_in<'a, S: Space + 'a>(index: &DesignRecords<'a>, id: &str) -> Option<Shape> {
    stated_shape(&S::entity_by_id(index, id)?.definition)
}

fn picked_shape(index: &DesignRecords<'_>, target: &PickTarget) -> Option<Shape> {
    match target {
        PickTarget::SketchEntity(id) => shape_in::<Planar>(index, id.as_str()),
        PickTarget::SpatialSketchEntity(id) => shape_in::<Spatial>(index, id.as_str()),
        _ => None,
    }
}

pub(super) fn picks_point(index: &DesignRecords<'_>, target: &PickTarget) -> bool {
    picked_shape(index, target) == Some(Shape::Point)
}

pub(super) fn picks_no_point(index: &DesignRecords<'_>, target: &PickTarget) -> bool {
    let shape = match target {
        PickTarget::SketchEntity(id) => Planar::entity_by_id(index, id.as_str())
            .map(|entity| EntityShape::of(&entity.definition)),
        PickTarget::SpatialSketchEntity(id) => Spatial::entity_by_id(index, id.as_str())
            .map(|entity| EntityShape::of(&entity.definition)),
        _ => None,
    };
    shape.is_some_and(|shape| !shape.may_be_point())
}

pub(super) fn picks_no_circle(index: &DesignRecords<'_>, target: &PickTarget) -> bool {
    picked_shape(index, target).is_some_and(|shape| !shape.circular())
}

struct Sketches<'a> {
    planar: BTreeMap<&'a str, &'a cadmpeg_ir::design::ops::sketch::Sketch>,
    spatial: BTreeMap<&'a str, &'a cadmpeg_ir::design::ops::sketch::SpatialSketch>,
}

impl<'a> Sketches<'a> {
    fn new(index: &DesignRecords<'a>) -> Self {
        let design = &index.ir.design;
        Self {
            planar: cadmpeg_ir::queries::design::by_id(&design.sketches, |s| s.id.as_str()),
            spatial: cadmpeg_ir::queries::design::by_id(&design.spatial_sketches, |s| {
                s.id.as_str()
            }),
        }
    }

    fn contains<S: Space>(&self, sketch: &str) -> bool {
        if S::PLANAR {
            self.planar.contains_key(sketch)
        } else {
            self.spatial.contains_key(sketch)
        }
    }

    fn contains_other<S: Space>(&self, sketch: &str) -> bool {
        if S::PLANAR {
            self.spatial.contains_key(sketch)
        } else {
            self.planar.contains_key(sketch)
        }
    }

    fn owner_scope<'b>(&self, index: &DesignRecords<'b>, sketch: &str) -> Option<&'b str> {
        let owner = self
            .planar
            .get(sketch)
            .map(|s| s.owner.as_str())
            .or_else(|| self.spatial.get(sketch).map(|s| s.owner.as_str()))?;
        let (&owner, _) = index.features.get_key_value(owner)?;
        index.scope_of(MemberKey::Feature(owner))
    }
}

pub(super) fn check_sketches(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let sketches = Sketches::new(index);
    check_ownership(index, findings);
    for sketch in &index.ir.design.sketches {
        if let SketchPlane::Placed(plane) = &sketch.plane {
            if let Some(frame) = &plane.resolved {
                if !frame.is_orthonormal(&index.ir.tolerances) {
                    error(
                        findings,
                        sketch.id.as_str(),
                        cadmpeg_ir::rule!(
                            "design.sketch-resolved-frame-axes-not-orthonormal",
                            "the sketch's resolved frame axes are not orthonormal"
                        ),
                    );
                }
            }
        }
    }
    check_space::<Planar>(index, &sketches, findings);
    check_space::<Spatial>(index, &sketches, findings);
    check_block_cycles(index, findings);
    for sketch in &index.ir.design.sketches {
        check_loops(index, sketch, findings);
    }
}

fn check_ownership(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let design = &index.ir.design;
    let mut overridden: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    let mut override_defs: BTreeMap<&str, Vec<&cadmpeg_ir::design::feature::FeatureDefinition>> =
        BTreeMap::new();
    let overrides = design
        .configurations
        .iter()
        .map(|c| &c.overrides)
        .chain(design.arrangements.iter().map(|a| &a.overrides));
    for overrides in overrides {
        for (feature, state) in &overrides.features {
            if let Some(definition) = &state.definition {
                override_defs
                    .entry(feature.as_str())
                    .or_default()
                    .push(definition);
                let named = match &definition.operation {
                    FeatureOperation::Sketch(sketch) => Some(sketch.as_str()),
                    FeatureOperation::SpatialSketch(sketch) => Some(sketch.as_str()),
                    _ => None,
                };
                overridden
                    .entry(feature.as_str())
                    .or_default()
                    .extend(named);
            }
        }
    }
    let mut cached_strings: BTreeMap<&str, BTreeSet<String>> = BTreeMap::new();
    let owners = design
        .sketches
        .iter()
        .map(|s| {
            (
                s.id.as_str(),
                s.owner.as_str(),
                s.name.is_some(),
                matches!(s.plane, SketchPlane::Block),
            )
        })
        .chain(
            design
                .spatial_sketches
                .iter()
                .map(|s| (s.id.as_str(), s.owner.as_str(), s.name.is_some(), false)),
        );
    for (sketch, owner, named, block) in owners {
        let Some(feature) = index.features.get(owner) else {
            missing_record(
                findings,
                sketch,
                owner,
                cadmpeg_ir::rule!(
                    "design.sketch-owner-no-feature-design",
                    "the sketch's owner {owner} is no feature of the design"
                ),
            );
            continue;
        };
        let own = match &feature.definition.operation {
            FeatureOperation::Sketch(own) => Some(own.as_str()),
            FeatureOperation::SpatialSketch(own) => Some(own.as_str()),
            _ => None,
        };
        if own.is_some() && named {
            error(
                findings,
                sketch,
                cadmpeg_ir::rule!(
                    "design.sketch-named-beside-its-owner",
                    "the sketch has a name, and its owner {owner} is a sketch feature, which has the name"
                ),
            );
        }
        if feature.unstated.is_some()
            || matches!(
                feature.definition.operation,
                FeatureOperation::Unresolved { .. } | FeatureOperation::Native { .. }
            )
        {
            continue;
        }
        let sketch_feature = matches!(feature.definition.operation, FeatureOperation::Sketch(_));
        if block && !sketch_feature {
            error(
                findings,
                sketch,
                cadmpeg_ir::rule!(
                    "design.block-sketch-owned-no-sketch-operation",
                    "a Block sketch is owned by {owner}, which has no Sketch operation"
                ),
            );
        }
        let owns = match own {
            Some(own) => {
                own == sketch
                    || overridden
                        .get(owner)
                        .is_some_and(|named| named.contains(sketch))
            }
            None => names_sketch(feature, &override_defs, &mut cached_strings, sketch),
        };
        if !owns {
            error(
                findings,
                sketch,
                cadmpeg_ir::rule!("design.sketch-owner-neither-holds-operation-nor", "the sketch's owner {owner} neither holds it as its operation nor names it in its definition"),
            );
        }
    }
    for feature in &design.features {
        let (own, planar) = match &feature.definition.operation {
            FeatureOperation::Sketch(own) => (own.as_str(), true),
            FeatureOperation::SpatialSketch(own) => (own.as_str(), false),
            _ => continue,
        };
        let owner = if planar {
            index.sketches.get(own).map(|s| s.owner.as_str())
        } else {
            index.spatial_sketches.get(own).map(|s| s.owner.as_str())
        };
        if owner != Some(feature.id.as_str()) {
            missing_record(
                findings,
                feature.id.as_str(),
                own,
                cadmpeg_ir::rule!(
                    "design.feature-sketch-operation-names-no-sketch",
                    "the feature's sketch operation names {own}, which is no sketch it owns"
                ),
            );
        }
    }
}

fn names_sketch<'a>(
    feature: &'a Feature,
    override_defs: &BTreeMap<&'a str, Vec<&'a cadmpeg_ir::design::feature::FeatureDefinition>>,
    cached_strings: &mut BTreeMap<&'a str, BTreeSet<String>>,
    sketch: &str,
) -> bool {
    let strings = cached_strings
        .entry(feature.id.as_str())
        .or_insert_with(|| {
            let mut found = cadmpeg_ir::string_values::strings_in(&feature.definition);
            if let Some(defs) = override_defs.get(feature.id.as_str()) {
                for definition in defs {
                    found.extend(cadmpeg_ir::string_values::strings_in(*definition));
                }
            }
            found
        });
    strings.contains(sketch)
}

fn check_space<'a, S: Space + 'a>(
    index: &DesignRecords<'a>,
    sketches: &Sketches<'_>,
    findings: &mut Vec<Finding>,
) {
    let records = S::entities(index);
    let entities = Entities::<S>::new(records);
    for entity in records {
        check_entity(index, sketches, &entities, entity, findings);
    }
    for ((of, _), (role, holders)) in &entities.roles {
        if holders.len() > 1 {
            error(
                findings,
                of,
                cadmpeg_ir::rule!(
                    "design.entities-hold-one-role-entity",
                    "{} entities hold one role {role:?} of the entity",
                    holders.len()
                ),
            );
        }
    }
    check_fit_indices(&entities, findings);
    for constraint in S::constraints(index) {
        check_constraint(index, sketches, &entities, constraint, findings);
    }
}

fn check_entity<S: Space>(
    index: &DesignRecords<'_>,
    sketches: &Sketches<'_>,
    entities: &Entities<'_, S>,
    entity: &SketchEntity<S>,
    findings: &mut Vec<Finding>,
) {
    let id = S::entity(&entity.id);
    let sketch = S::sketch(&entity.sketch);
    check_sketch_space::<S>(sketches, id, sketch, findings);
    let same = |other: &S::Entity| {
        entities
            .by_id
            .get(S::entity(other))
            .is_some_and(|other| S::sketch(&other.sketch) == sketch)
    };
    let mut refuse = |message: Ruled<'_>| error(findings, id, message);
    let curve = entity.definition.solved_curve();
    if curve.is_some_and(S::minor_exceeds_major) {
        refuse(cadmpeg_ir::rule!(
            "design.ellipse-second-radius-exceeds-first",
            "the second radius of the entity's ellipse exceeds its first"
        ));
    }
    match &entity.definition {
        EntityDefinition::Free(curve) => {
            if S::off_plane(curve) {
                refuse(cadmpeg_ir::rule!(
                    "design.free-entity-planar-sketch-spatial-curve",
                    "a Free entity of a planar sketch has a Spatial curve"
                ));
            }
        }
        EntityDefinition::Defined { form, solved } => {
            let shape = solved.as_ref().map(S::shape);
            let derived = matches!(**form, EntityForm::Derived(_));
            if solved.is_none()
                && !matches!(
                    **form,
                    EntityForm::Derived(_)
                        | EntityForm::Text(_)
                        | EntityForm::BlockInstance(_)
                        | EntityForm::Native(_)
                )
            {
                refuse(cadmpeg_ir::rule!("design.entity-solved-curve-none-only-derived", 
                    "the entity's solved curve is None; only Derived, Text, BlockInstance, and Native forms omit it"
                ));
            }
            if curve.is_some_and(S::off_plane) && !derived {
                refuse(cadmpeg_ir::rule!(
                    "design.planarcurve-spatial-occurs-solved-curve-form",
                    "PlanarCurve::Spatial occurs as the solved curve of a form other than Derived"
                ));
            }
            match &**form {
                EntityForm::Interpolated(_) => {
                    if shape.is_some_and(|shape| !matches!(shape, Shape::Nurbs { .. })) {
                        refuse(cadmpeg_ir::rule!(
                            "design.interpolated-entity-solved-curve-not-nurbs",
                            "an Interpolated entity's solved curve is not a NURBS"
                        ));
                    }
                }
                EntityForm::Conic { .. } => {
                    let conic = matches!(
                        shape,
                        None | Some(
                            Shape::Ellipse(true)
                                | Shape::Parabola(true)
                                | Shape::Hyperbola(true)
                                | Shape::Nurbs { rational: true, .. }
                        )
                    );
                    if !conic {
                        refuse(cadmpeg_ir::rule!("design.conic-entity-solved-curve-no-ellipse", 
                            "a Conic entity's solved curve is no ellipse, parabola, or hyperbola arc, nor a rational NURBS"
                        ));
                    }
                }
                EntityForm::Derived(derivation) => {
                    if solved.is_none()
                        && matches!(
                            derivation.source.picks,
                            cadmpeg_ir::design::selection::Picks::Unread
                        )
                    {
                        refuse(cadmpeg_ir::rule!(
                            "design.derived-entity-no-solved-curve-unread",
                            "a Derived entity with no solved curve has an Unread source"
                        ));
                    }
                    if let DerivationMode::OntoFaces { faces, .. } = &derivation.mode {
                        if let Some(class) = super::picks::refused(faces, super::picks::is_face) {
                            refuse(cadmpeg_ir::rule!(
                                "design.derivationmode-ontofaces-faces-picks-not-face",
                                "DerivationMode::OntoFaces.faces picks {class}, not a face"
                            ));
                        }
                    }
                }
                EntityForm::Text(text) => {
                    let layout: Vec<&S::Entity> = match &text.layout {
                        Some(TextLayout::Frame(frame)) => frame.iter().collect(),
                        Some(TextLayout::Path { curve, .. }) => vec![curve],
                        None => Vec::new(),
                    };
                    if !layout.into_iter().all(same) {
                        refuse(cadmpeg_ir::rule!(
                            "design.text-layout-names-entity-another-sketch",
                            "a text layout names an entity of another sketch"
                        ));
                    }
                    match &text.layout {
                        Some(TextLayout::Path { curve, .. })
                            if !entities.curve(S::entity(curve)) =>
                        {
                            refuse(cadmpeg_ir::rule!(
                                "design.text-path-no-curve",
                                "a text layout runs along entity {}, which is no curve",
                                S::entity(curve)
                            ));
                        }
                        Some(TextLayout::Frame(frame)) => {
                            for entity in frame.iter().map(S::entity) {
                                if matches!(entities.form(entity), Some(EntityForm::Text(_))) {
                                    refuse(cadmpeg_ir::rule!(
                                        "design.text-frame-names-text",
                                        "a text layout's frame names entity {entity}, a text"
                                    ));
                                }
                            }
                        }
                        Some(TextLayout::Path { .. }) | None => {}
                    }
                    if text.text.vertical_box == Some(TextVerticalBox::CapHeight)
                        && text.text.vertical == Some(TextAlign::Baseline)
                    {
                        refuse(cadmpeg_ir::rule!(
                            "design.textcontent-aligned-capheight-states-vertical-baseline",
                            "a TextContent aligned to CapHeight states vertical Baseline"
                        ));
                    }
                }
                EntityForm::Instanced { instance, of } => {
                    let block = match entities.form(S::entity(instance)) {
                        Some(EntityForm::BlockInstance(block)) if same(instance) => {
                            Some(block.block.as_str())
                        }
                        _ => None,
                    };
                    match block {
                        None => refuse(cadmpeg_ir::rule!(
                            "design.instanced-instance-no-blockinstance-entity-same",
                            "Instanced.instance is no BlockInstance entity of the same sketch"
                        )),
                        Some(block) => {
                            let of_block = index
                                .sketch_entities
                                .get(of.as_str())
                                .is_some_and(|e| e.sketch.as_str() == block);
                            if !of_block {
                                refuse(cadmpeg_ir::rule!(
                                    "design.instanced-no-entity-instance-block-definition",
                                    "Instanced.of is no entity of the instance's block definition"
                                ));
                            }
                        }
                    }
                }
                EntityForm::Frame => {
                    if shape.is_some_and(|shape| shape != Shape::Point) {
                        refuse(cadmpeg_ir::rule!(
                            "design.frame-entity-solved-curve-not-point",
                            "a Frame entity's solved curve is not a Point"
                        ));
                    }
                }
                EntityForm::BlockInstance(block) => {
                    if let Some(placement) = block.placement {
                        if placement.orientation().is_none() {
                            refuse(cadmpeg_ir::rule!(
                                "design.blockinstance-placement-linear-part-singular",
                                "a BlockInstance's placement linear part is singular"
                            ));
                        }
                    }
                }
                EntityForm::Native(_) => {}
            }
        }
    }
    for role in &entity.roles {
        check_role(
            entities,
            entity,
            &role.of,
            &role.role,
            same(&role.of),
            findings,
        );
    }
}

fn check_sketch_space<S: Space>(
    sketches: &Sketches<'_>,
    record: &str,
    sketch: &str,
    findings: &mut Vec<Finding>,
) {
    if sketches.contains::<S>(sketch) {
        return;
    }
    if sketches.contains_other::<S>(sketch) {
        error(
            findings,
            record,
            cadmpeg_ir::rule!(
                "design.record-sketch-names-sketch-other-space",
                "the record of a {} sketch names {sketch}, a sketch of the other space",
                S::NAME
            ),
        );
    } else {
        missing_record(
            findings,
            record,
            sketch,
            cadmpeg_ir::rule!(
                "design.record-names-sketch-no-sketch",
                "the record names sketch {sketch}, which is no {} sketch",
                S::NAME
            ),
        );
    }
}

fn check_role<S: Space>(
    entities: &Entities<'_, S>,
    holder: &SketchEntity<S>,
    of: &S::Entity,
    role: &DefiningRole,
    same_sketch: bool,
    findings: &mut Vec<Finding>,
) {
    let id = S::entity(&holder.id);
    let of = S::entity(of);
    if !same_sketch {
        error(
            findings,
            id,
            cadmpeg_ir::rule!(
                "design.entity-holds-role-no-entity-sketch",
                "the entity holds a role of {of}, which is no entity of its sketch"
            ),
        );
        return;
    }
    let holder_shape = stated_shape(&holder.definition);
    let point_role = matches!(
        role,
        DefiningRole::Start
            | DefiningRole::End
            | DefiningRole::Center
            | DefiningRole::Apex
            | DefiningRole::Focus(_)
            | DefiningRole::Fit(_)
            | DefiningRole::Anchor
            | DefiningRole::Insertion
    );
    let mut refuse = |message: Ruled<'_>| error(findings, id, message);
    if point_role && !EntityShape::of(&holder.definition).may_be_point() {
        refuse(cadmpeg_ir::rule!(
            "design.entity-holds-point-role-no-point",
            "the entity holds the point role {role:?} but is no point"
        ));
    }
    let target = entities.shape(of);
    let form = entities.form(of);
    match role {
        DefiningRole::Start | DefiningRole::End => {
            if entities.bounded(of) == Some(false) {
                refuse(cadmpeg_ir::rule!(
                    "design.targets-no-bounded-curve",
                    "{role:?} targets {of}, which is no bounded curve"
                ));
            }
        }
        DefiningRole::Center => {
            if target.is_some_and(|shape| {
                !matches!(
                    shape,
                    Shape::Circle | Shape::Arc | Shape::Ellipse(_) | Shape::Hyperbola(_)
                )
            }) {
                refuse(cadmpeg_ir::rule!(
                    "design.center-targets-no-circle-arc-ellipse",
                    "Center targets {of}, which is no circle, arc, ellipse, or hyperbola"
                ));
            }
        }
        DefiningRole::Apex if !matches!(form, Some(EntityForm::Conic { .. })) => {
            refuse(cadmpeg_ir::rule!(
                "design.apex-targets-no-conic",
                "Apex targets {of}, which is no Conic"
            ));
        }
        DefiningRole::Anchor if !matches!(form, Some(EntityForm::Text(_))) => {
            refuse(cadmpeg_ir::rule!(
                "design.anchor-targets-no-text",
                "Anchor targets {of}, which is no Text"
            ));
        }
        DefiningRole::Insertion if !matches!(form, Some(EntityForm::BlockInstance(_))) => {
            refuse(cadmpeg_ir::rule!(
                "design.insertion-targets-no-blockinstance",
                "Insertion targets {of}, which is no BlockInstance"
            ));
        }
        DefiningRole::Pole(i) | DefiningRole::Knot(i) => {
            if let Some(Shape::Nurbs { poles, knots, .. }) = target {
                let count = if matches!(role, DefiningRole::Pole(_)) {
                    poles
                } else {
                    knots
                };
                if usize::try_from(*i).is_ok_and(|i| i >= count) {
                    refuse(cadmpeg_ir::rule!(
                        "design.lies-past",
                        "{role:?} lies past the {count} of {of}"
                    ));
                }
            }
        }
        DefiningRole::Handle(i) => {
            let line = holder.construction == Some(true) && holder_shape == Some(Shape::Line);
            let spline = match form {
                Some(EntityForm::Interpolated(spline)) => Some(spline),
                _ => None,
            };
            let fit = entities.holds(of, &DefiningRole::Fit(*i));
            let free = spline.is_some_and(|spline| {
                spline
                    .handles
                    .get(i)
                    .is_none_or(|handle| handle.direction.is_none())
            });
            if !line || spline.is_none() || !fit || !free {
                refuse(cadmpeg_ir::rule!("design.handle-held-other-construction-line-interpolated", 
                    "Handle({i}) is held other than by a construction Line of an Interpolated spline with fit point {i} and an undirected handle there"
                ));
            }
        }
        DefiningRole::XAxis | DefiningRole::YAxis => {
            let frame = matches!(form, Some(EntityForm::Frame));
            let axis =
                holder.construction == Some(true) && holder_shape == Some(Shape::InfiniteLine);
            if !frame || !axis {
                refuse(cadmpeg_ir::rule!(
                    "design.held-other-construction-infiniteline-frame-entity",
                    "{role:?} is held other than by a construction InfiniteLine of a Frame entity"
                ));
            }
        }
        _ => {}
    }
}

fn check_fit_indices<S: Space>(entities: &Entities<'_, S>, findings: &mut Vec<Finding>) {
    let mut fits: BTreeMap<&str, BTreeSet<u32>> = BTreeMap::new();
    for ((of, _), (role, _)) in &entities.roles {
        if let DefiningRole::Fit(i) = role {
            fits.entry(of).or_default().insert(*i);
        }
    }
    for (spline, indices) in fits {
        let gapless = indices
            .iter()
            .enumerate()
            .all(|(at, &index)| usize::try_from(index).is_ok_and(|index| index == at));
        if !gapless {
            error(
                findings,
                spline,
                cadmpeg_ir::rule!(
                    "design.spline-fit-indices-not-0-n",
                    "the spline's Fit indices are not 0 to n−1 without gaps"
                ),
            );
        }
    }
}

struct Operands<'a, 'b, S: Space> {
    entities: &'b Entities<'a, S>,
    sketch: &'b str,
    id: &'b str,
}

impl<S: Space> Operands<'_, '_, S> {
    fn entity(&self, entity: &S::Entity, findings: &mut Vec<Finding>) {
        let name = S::entity(entity);
        let same = self
            .entities
            .by_id
            .get(name)
            .is_some_and(|e| S::sketch(&e.sketch) == self.sketch);
        if !same {
            error(
                findings,
                self.id,
                cadmpeg_ir::rule!(
                    "design.constraint-names-no-entity-sketch",
                    "the constraint names {name}, which is no entity of its sketch"
                ),
            );
        }
    }

    fn operand(&self, operand: &Operand<S>, findings: &mut Vec<Finding>) {
        match operand {
            Operand::Entity(entity) => self.entity(entity, findings),
            Operand::Frame(principal) => {
                if !S::PLANAR {
                    error(
                        findings,
                        self.id,
                        cadmpeg_ir::rule!(
                            "design.operand-frame-occurs-spatial-sketch",
                            "Operand::Frame occurs in a spatial sketch"
                        ),
                    );
                } else if !matches!(
                    principal,
                    PrincipalEntity::XAxis | PrincipalEntity::YAxis | PrincipalEntity::Origin
                ) {
                    error(
                        findings,
                        self.id,
                        cadmpeg_ir::rule!(
                            "design.operand-frame-names-other-xaxis-yaxis",
                            "Operand::Frame names other than XAxis, YAxis, or Origin"
                        ),
                    );
                }
            }
            Operand::Model(selection) => {
                let own = super::picks::named(selection).is_some_and(|picks| {
                    picks.iter().any(|pick| {
                        matches!(&pick.target, PickTarget::SketchFrame { sketch, .. } if sketch.as_str() == self.sketch)
                    })
                });
                if own {
                    error(
                        findings,
                        self.id,
                        cadmpeg_ir::rule!(
                            "design.model-operand-picks-own-sketch-sketchframe",
                            "a Model operand picks its own sketch's SketchFrame"
                        ),
                    );
                }
            }
        }
    }

    fn shape(&self, operand: &Operand<S>) -> Option<Shape> {
        match operand {
            Operand::Entity(entity) => self.entities.shape(S::entity(entity)),
            Operand::Frame(PrincipalEntity::Origin) => Some(Shape::Point),
            Operand::Frame(_) => Some(Shape::InfiniteLine),
            Operand::Model(_) => None,
        }
    }

    fn bounded(&self, operand: &Operand<S>) -> Option<bool> {
        match operand {
            Operand::Entity(entity) => self.entities.bounded(S::entity(entity)),
            Operand::Frame(_) => Some(false),
            Operand::Model(_) => None,
        }
    }

    fn refuse(&self, findings: &mut Vec<Finding>, message: Ruled<'_>) {
        error(findings, self.id, message);
    }

    fn planar_only(&self, findings: &mut Vec<Finding>, what: &str) {
        if !S::PLANAR {
            self.refuse(
                findings,
                cadmpeg_ir::rule!(
                    "design.occurs-spatial-sketch",
                    "{what} occurs in a spatial sketch"
                ),
            );
        }
    }

    fn point(&self, entity: &S::Entity) -> bool {
        self.entities.point(S::entity(entity))
    }
}

fn line(shape: Shape) -> bool {
    shape.entity_class().suits_line()
}

fn check_constraint<S: Space>(
    index: &DesignRecords<'_>,
    sketches: &Sketches<'_>,
    entities: &Entities<'_, S>,
    constraint: &SketchConstraint<S>,
    findings: &mut Vec<Finding>,
) {
    let id = S::constraint(&constraint.id);
    let sketch = S::sketch(&constraint.sketch);
    check_sketch_space::<S>(sketches, id, sketch, findings);
    let ops = Operands {
        entities,
        sketch,
        id,
    };
    check_relation(index, sketches, &ops, &constraint.relation, findings);
    if let SketchRelation::Distance {
        along: Some(DistanceAxis::Aligned),
        value,
        ..
    } = &constraint.relation
    {
        let site = Site {
            entity: id,
            feature: id,
            scope: sketches.owner_scope(index, sketch),
            assembly: false,
            index: Some(index),
            definition: None,
        };
        site.bound(findings, |values| {
            (values.get(value)?.get() < 0.0)
                .then(|| "an Aligned Distance has a negative value".to_owned())
        });
    }
    let value_binds = match &constraint.relation {
        SketchRelation::Distance { value, .. }
        | SketchRelation::Radial { value, .. }
        | SketchRelation::Length { value, .. } => !matches!(value, Dimension::Literal(_)),
        SketchRelation::Angle { value, .. } => !matches!(value, Dimension::Literal(_)),
        SketchRelation::Offset(offset) => !matches!(offset.distance, Dimension::Literal(_)),
        SketchRelation::Weight { value, .. } => !matches!(value, Dimension::Literal(_)),
        _ => false,
    };
    if value_binds && constraint.name.is_some() {
        error(
            findings,
            id,
            cadmpeg_ir::rule!("design.dimension-constraint-binds-parameter-states-name", "a dimension constraint that binds a parameter states a name; the parameter's name is its name"),
        );
    }
}

fn check_relation<S: Space>(
    index: &DesignRecords<'_>,
    sketches: &Sketches<'_>,
    ops: &Operands<'_, '_, S>,
    relation: &SketchRelation<S>,
    findings: &mut Vec<Finding>,
) {
    match relation {
        SketchRelation::Coincident { a, b }
        | SketchRelation::Collinear { a, b }
        | SketchRelation::Parallel { a, b }
        | SketchRelation::Perpendicular { a, b } => {
            ops.operand(a, findings);
            ops.operand(b, findings);
        }
        SketchRelation::Concentric { a, b } => {
            for operand in [a, b] {
                ops.operand(operand, findings);
                if ops
                    .shape(operand)
                    .is_some_and(|shape| !shape.entity_class().suits_concentric())
                {
                    ops.refuse(
                        findings,
                        cadmpeg_ir::rule!(
                            "design.concentric-operand-not-circular-elliptic",
                            "a Concentric operand is not circular or elliptic"
                        ),
                    );
                }
            }
        }
        SketchRelation::Tangent { a, b, contact } | SketchRelation::Curvature { a, b, contact } => {
            for operand in [a, b] {
                ops.operand(operand, findings);
                let curve = match operand {
                    Operand::Entity(entity) => ops.entities.curve(S::entity(entity)),
                    Operand::Frame(principal) => *principal != PrincipalEntity::Origin,
                    Operand::Model(_) => true,
                };
                if !curve {
                    ops.refuse(
                        findings,
                        cadmpeg_ir::rule!(
                            "design.tangent-curvature-operand-no-curve",
                            "a Tangent or Curvature operand is no curve"
                        ),
                    );
                }
            }
            match contact {
                Some(Contact::Ends([p, q])) => {
                    ops.entity(p, findings);
                    ops.entity(q, findings);
                    let bounds = |point: &S::Entity, operand: &Operand<S>| match operand {
                        Operand::Entity(curve) => {
                            ops.entities.bounds(S::entity(point), S::entity(curve))
                        }
                        _ => true,
                    };
                    if !bounds(p, a) || !bounds(q, b) {
                        ops.refuse(
                            findings,
                            cadmpeg_ir::rule!(
                                "design.contact-ends-names-point-does-not",
                                "Contact::Ends names a point that does not bound its curve"
                            ),
                        );
                    }
                }
                Some(Contact::Via(point)) => {
                    ops.entity(point, findings);
                    if !ops.point(point) {
                        ops.refuse(
                            findings,
                            cadmpeg_ir::rule!(
                                "design.contact-via-names-no-point-entity",
                                "Contact::Via names no point entity"
                            ),
                        );
                    }
                }
                None => {}
            }
        }
        SketchRelation::Horizontal { a, b } | SketchRelation::Vertical { a, b } => {
            ops.planar_only(findings, "Horizontal or Vertical");
            ops.operand(a, findings);
            let fits = match b {
                None => ops.shape(a).is_none_or(line),
                Some(b) => {
                    ops.operand(b, findings);
                    [a, b].iter().all(|operand| match operand {
                        Operand::Entity(entity) => ops.point(entity),
                        Operand::Frame(PrincipalEntity::Origin) | Operand::Model(_) => true,
                        Operand::Frame(_) => false,
                    })
                }
            };
            if !fits {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.horizontal-vertical-takes-one-line-two",
                        "Horizontal or Vertical takes one line or two points"
                    ),
                );
            }
        }
        SketchRelation::Midpoint { point, of } => {
            ops.entity(point, findings);
            ops.operand(of, findings);
            if !ops.point(point)
                || ops
                    .shape(of)
                    .zip(ops.bounded(of))
                    .is_some_and(|(shape, bounded)| !shape.entity_class().suits_midpoint(bounded))
            {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.midpoint-takes-point-entity-bounded-curve",
                        "Midpoint takes a point entity and a bounded curve"
                    ),
                );
            }
        }
        SketchRelation::Symmetric { a, b, about } => {
            for operand in [a, b, about] {
                ops.operand(operand, findings);
            }
        }
        SketchRelation::Equal { members } => {
            for member in members {
                ops.operand(member, findings);
            }
            let shapes: Vec<Shape> = members.iter().filter_map(|m| ops.shape(m)).collect();
            let lines = shapes.iter().all(|&shape| line(shape));
            let circles = shapes.iter().all(|shape| shape.circular());
            if members.len() < 2 || !(lines || circles) {
                ops.refuse(findings, cadmpeg_ir::rule!("design.equal-takes-least-two-members-one", "Equal takes at least two members of one kind class, lines or circular entities"));
            }
        }
        SketchRelation::EqualDistance { first, second } => {
            for operand in first.iter().chain(second) {
                ops.operand(operand, findings);
            }
        }
        SketchRelation::Fixed { of } => ops.operand(of, findings),
        SketchRelation::Distance {
            a, b, along, sides, ..
        } => {
            ops.operand(a, findings);
            ops.operand(b, findings);
            let sided = [a, b].into_iter().zip(sides.iter().flatten());
            let mut sided = sided.filter(|(_, side)| **side != CircleSide::Center);
            if sided.any(|(operand, _)| ops.shape(operand).is_some_and(|shape| !shape.circular())) {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.distance-side-names-no-circle",
                        "a Distance is measured at the near or far side of an operand that is no circle or arc"
                    ),
                );
            }
            match along {
                Some(DistanceAxis::Horizontal | DistanceAxis::Vertical) => {
                    ops.planar_only(findings, "DistanceAxis::Horizontal or Vertical");
                }
                Some(DistanceAxis::Along(operand)) => ops.operand(operand, findings),
                Some(DistanceAxis::Aligned) | None => {}
            }
        }
        SketchRelation::Angle {
            between, sector, ..
        } => {
            if matches!(sector, Some(AngleSector::Directed { .. })) {
                ops.planar_only(findings, "AngleSector::Directed");
            }
            match between {
                AngleOperands::Between([a, b]) => {
                    ops.operand(a, findings);
                    ops.operand(b, findings);
                    if ![a, b].into_iter().all(|op| ops.shape(op).is_none_or(line)) {
                        ops.refuse(
                            findings,
                            cadmpeg_ir::rule!(
                                "design.angleoperands-between-names-entity-no-line",
                                "AngleOperands::Between takes line operands"
                            ),
                        );
                    }
                }
                AngleOperands::Sweep(arc) => {
                    ops.entity(arc, findings);
                    if ops
                        .entities
                        .shape(S::entity(arc))
                        .zip(ops.entities.bounded(S::entity(arc)))
                        .is_some_and(|(shape, bounded)| !shape.entity_class().suits_sweep(bounded))
                    {
                        ops.refuse(
                            findings,
                            cadmpeg_ir::rule!(
                                "design.angleoperands-sweep-names-no-arc-elliptic",
                                "AngleOperands::Sweep names no arc or elliptic arc"
                            ),
                        );
                    }
                }
                AngleOperands::Points(points) => {
                    for point in points {
                        ops.entity(point, findings);
                    }
                    if !points.iter().all(|point| ops.point(point)) {
                        ops.refuse(
                            findings,
                            cadmpeg_ir::rule!(
                                "design.angleoperands-points-names-entity-no-point",
                                "AngleOperands::Points names an entity that is no point"
                            ),
                        );
                    }
                }
            }
        }
        SketchRelation::Radial { of, measure, .. } => {
            ops.entity(of, findings);
            let refused = ops.entities.refuses(S::entity(of), |shape| {
                shape.entity_class().suits_radial(*measure)
            });
            if refused {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.radial-no-circle-arc-ellipse-measure",
                        "Radial.of is no circle, arc, or ellipse its measure applies to"
                    ),
                );
            }
        }
        SketchRelation::Length { of, .. } => {
            if of.is_empty() {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!("design.length-empty", "Length.of is empty"),
                );
            }
            for entity in of {
                ops.entity(entity, findings);
            }
        }
        SketchRelation::Offset(offset) => {
            if offset.pairs.is_empty() {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.sketchoffset-pairs-empty",
                        "SketchOffset.pairs is empty"
                    ),
                );
            }
            let mut results = BTreeSet::new();
            let sources: BTreeSet<&str> = offset.pairs.iter().map(|[s, _]| S::entity(s)).collect();
            for [source, result] in &offset.pairs {
                ops.entity(source, findings);
                ops.entity(result, findings);
                for member in [source, result].map(S::entity) {
                    if !ops.entities.curve(member) {
                        ops.refuse(
                            findings,
                            cadmpeg_ir::rule!(
                                "design.offset-member-no-curve",
                                "SketchOffset.pairs names entity {member}, which is no curve"
                            ),
                        );
                    }
                }
                let result = S::entity(result);
                if !results.insert(result) || sources.contains(result) {
                    ops.refuse(findings, cadmpeg_ir::rule!("design.offset-result-result-two-pairs-source", "an offset result is a result in two pairs or a source of the same offset"));
                }
            }
        }
        SketchRelation::Pattern(pattern) => check_pattern(index, sketches, ops, pattern, findings),
        SketchRelation::Polygon(polygon) => {
            ops.entity(&polygon.center, findings);
            for edge in &polygon.edges {
                ops.entity(edge, findings);
            }
            let lines = polygon.edges.iter().all(|edge| {
                !ops.entities
                    .refuses(S::entity(edge), |shape| shape == Shape::Line)
            });
            if polygon.edges.len() < 3 || !lines {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.sketchpolygon-edges-holds-fewer-three-lines",
                        "SketchPolygon.edges holds fewer than three lines"
                    ),
                );
            }
            match &polygon.circle {
                Some(circle) => {
                    ops.entity(circle, findings);
                    if ops
                        .entities
                        .refuses(S::entity(circle), |shape| shape == Shape::Circle)
                    {
                        ops.refuse(
                            findings,
                            cadmpeg_ir::rule!(
                                "design.sketchpolygon-circle-no-circle-entity",
                                "SketchPolygon.circle is no circle entity"
                            ),
                        );
                    }
                }
                None if polygon.inscribed.is_some() => {
                    ops.refuse(
                        findings,
                        cadmpeg_ir::rule!(
                            "design.sketchpolygon-inscribed-occurs-without-circle",
                            "SketchPolygon.inscribed occurs without a circle"
                        ),
                    );
                }
                None => {}
            }
        }
        SketchRelation::Slot(slot) => {
            for entity in slot.centers.iter().chain(&slot.edges) {
                ops.entity(entity, findings);
            }
            if !slot.centers.iter().all(|center| ops.point(center)) {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.sketchslot-centers-names-entity-no-point",
                        "SketchSlot.centers names an entity that is no point"
                    ),
                );
            }
        }
        SketchRelation::Pierce { point, curve } => {
            ops.entity(point, findings);
            ops.operand(curve, findings);
            if !ops.point(point) {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.pierce-point-no-point-entity",
                        "Pierce.point is no point entity"
                    ),
                );
            }
        }
        SketchRelation::Weight { pole, .. } => {
            ops.entity(pole, findings);
            let holds = ops
                .entities
                .by_id
                .get(S::entity(pole))
                .is_some_and(|entity| {
                    entity.roles.iter().any(|role| {
                        matches!(role.role, DefiningRole::Pole(_))
                            && ops.entities.spline(S::entity(&role.of))
                    })
                });
            if !holds {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.weight-pole-holds-no-pole-role",
                        "Weight.pole holds no Pole role of a spline entity"
                    ),
                );
            }
        }
        SketchRelation::FixedLength { of } | SketchRelation::FixedAngle { of } => {
            for entity in of {
                ops.entity(entity, findings);
            }
            let lines = of
                .iter()
                .all(|entity| !ops.entities.refuses(S::entity(entity), line));
            if of.is_empty() || !lines {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.fixedlength-fixedangle-names-no-lines-entity",
                        "FixedLength or FixedAngle names no lines, or an entity that is no line"
                    ),
                );
            }
        }
        SketchRelation::Native { operands, .. } => {
            for operand in operands {
                ops.operand(operand, findings);
            }
        }
    }
}

fn check_pattern<S: Space>(
    index: &DesignRecords<'_>,
    sketches: &Sketches<'_>,
    ops: &Operands<'_, '_, S>,
    pattern: &cadmpeg_ir::design::ops::sketch::SketchPattern<S>,
    findings: &mut Vec<Finding>,
) {
    if pattern.seeds.is_empty() {
        ops.refuse(
            findings,
            cadmpeg_ir::rule!(
                "design.sketchpattern-seeds-empty",
                "SketchPattern.seeds is empty"
            ),
        );
    }
    let site = Site {
        entity: ops.id,
        feature: ops.id,
        scope: sketches.owner_scope(index, ops.sketch),
        assembly: false,
        index: Some(index),
        definition: None,
    };
    let seeds: BTreeSet<&str> = pattern.seeds.iter().map(|s| S::entity(s)).collect();
    for seed in &pattern.seeds {
        ops.entity(seed, findings);
    }
    match &pattern.layout {
        SketchPatternLayout::Linear { directions } => {
            if !(1..=2).contains(&directions.len()) {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.linear-sketch-pattern-directions-one-two",
                        "a Linear sketch pattern has {} directions; it has one or two",
                        directions.len()
                    ),
                );
            }
            for axis in directions {
                body::check_sided_spacing(
                    site,
                    "a sketch pattern direction",
                    (&axis.spacing, axis.sides.as_ref()),
                    RunKind {
                        fit: false,
                        up_to: false,
                    },
                    false,
                    findings,
                );
                match &axis.direction {
                    Some(SketchPatternDirection::Angle(_)) => {
                        ops.planar_only(findings, "SketchPatternDirection::Angle");
                    }
                    Some(SketchPatternDirection::Along { line, .. }) => ops.operand(line, findings),
                    None => {}
                }
            }
        }
        SketchPatternLayout::Circular {
            center,
            spacing,
            sides,
        } => {
            ops.operand(center, findings);
            body::check_sided_spacing(
                site,
                "a circular sketch pattern",
                (spacing, sides.as_ref()),
                RunKind {
                    fit: true,
                    up_to: false,
                },
                false,
                findings,
            );
        }
        SketchPatternLayout::Native(_) => {}
    }
    body::check_indices(
        site,
        sketch_layout_coordinates(&pattern.layout).as_ref(),
        pattern.instances.iter().map(|instance| &instance.index),
        findings,
    );
    let mut placed = BTreeSet::new();
    for instance in &pattern.instances {
        let suppressed = instance.suppressed == Some(true);
        if !suppressed && instance.entities.len() != pattern.seeds.len() {
            ops.refuse(
                findings,
                cadmpeg_ir::rule!(
                    "design.sketch-pattern-instance-entities-seeds",
                    "a sketch pattern instance has {} entities for {} seeds",
                    instance.entities.len(),
                    pattern.seeds.len()
                ),
            );
        }
        for entity in &instance.entities {
            ops.entity(entity, findings);
            let entity = S::entity(entity);
            if !placed.insert(entity) || seeds.contains(entity) {
                ops.refuse(
                    findings,
                    cadmpeg_ir::rule!(
                        "design.sketch-entity-two-instances-both-seed",
                        "sketch entity {entity} is in two instances or both seed and instance"
                    ),
                );
            }
        }
    }
}

fn check_block_cycles(index: &DesignRecords<'_>, findings: &mut Vec<Finding>) {
    let mut places: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for entity in &index.ir.design.sketch_entities {
        if let EntityDefinition::Defined { form, .. } = &entity.definition {
            if let EntityForm::BlockInstance(block) = &**form {
                places
                    .entry(entity.sketch.as_str())
                    .or_default()
                    .insert(block.block.as_str());
            }
        }
    }
    for sketch in keyed_cycles(places).members() {
        error(
            findings,
            sketch,
            cadmpeg_ir::rule!(
                "design.block-instancing-places-sketch-inside-itself",
                "block instancing places the sketch inside itself"
            ),
        );
    }
}

pub(in crate::validate::design) fn check_region_pick(
    index: &DesignRecords<'_>,
    target: &PickTarget,
    findings: &mut Vec<Finding>,
) {
    match target {
        PickTarget::SketchRegion { sketch, region } => {
            check_region(index, sketch, region, findings);
        }
        PickTarget::SketchLoopRegion {
            sketch,
            outer,
            holes,
        } => check_loop_region(index, sketch, *outer, holes, findings),
        _ => {}
    }
}

fn check_region(
    index: &DesignRecords<'_>,
    sketch: &SketchId,
    region: &SketchRegion,
    findings: &mut Vec<Finding>,
) {
    let at = sketch.as_str();
    if region.outer.is_empty()
        && !findings.iter().any(|finding| {
            finding.entity.as_deref() == Some(at)
                && finding.rule.as_str() == "design.sketchregion-outer-boundary-empty"
        })
    {
        error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.sketchregion-outer-boundary-empty",
                "a SketchRegion's outer boundary is empty"
            ),
        );
    }
    if region.holes.iter().any(Vec::is_empty) {
        error(
            findings,
            at,
            cadmpeg_ir::rule!(
                "design.sketchregion-hole-boundary-empty",
                "a SketchRegion's hole boundary is empty"
            ),
        );
    }
    check_uses(
        index,
        sketch,
        region.outer.iter().chain(region.holes.iter().flatten()),
        |fault, boundary| {
            match fault {
            UseFault::NotCurve => error(
                findings,
                at,
                cadmpeg_ir::rule!("design.sketchregion-boundary-use-names-no-non", "a SketchRegion boundary use names {}, which is no non-construction curve of the sketch", boundary.entity.as_str()),
            ),
            UseFault::FragmentOutOfRange => error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.sketchregion-boundary-fragment-index-not-below",
                    "a SketchRegion boundary fragment's index is not below its count"
                ),
            ),
        }
        },
    );
}

fn check_loop_region(
    index: &DesignRecords<'_>,
    sketch: &SketchId,
    outer: u32,
    holes: &[u32],
    findings: &mut Vec<Finding>,
) {
    let Some(record) = index.sketches.get(sketch.as_str()) else {
        return;
    };
    let at = sketch.as_str();
    let mut named = BTreeSet::new();
    for &loop_index in std::iter::once(&outer).chain(holes) {
        if usize::try_from(loop_index).map_or(true, |i| i >= record.loops.len()) {
            error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.sketchloopregion-names-no-loop",
                    "a SketchLoopRegion names loop {}, which the sketch's loop inventory does not hold",
                    loop_index
                ),
            );
        }
        if !named.insert(loop_index) {
            error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.sketchloopregion-names-loop-twice",
                    "a SketchLoopRegion names loop {} twice",
                    loop_index
                ),
            );
        }
    }
}

fn check_loops(index: &DesignRecords<'_>, sketch: &Sketch, findings: &mut Vec<Finding>) {
    let at = sketch.id.as_str();
    for (position, profile) in sketch.loops.iter().enumerate() {
        let SketchLoop::Boundary(uses) = profile else {
            continue;
        };
        if uses.is_empty() {
            error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.sketch-loop-boundary-empty",
                    "loop {} of the sketch's loop inventory states an empty boundary",
                    position
                ),
            );
        }
        check_uses(index, &sketch.id, uses, |fault, boundary| {
            match fault {
            UseFault::NotCurve => error(
                findings,
                at,
                cadmpeg_ir::rule!("design.sketch-loop-boundary-use-names-no-non", "a boundary use of loop {} of the sketch's loop inventory names {}, which is no non-construction curve of the sketch", position, boundary.entity.as_str()),
            ),
            UseFault::FragmentOutOfRange => error(
                findings,
                at,
                cadmpeg_ir::rule!(
                    "design.sketch-loop-boundary-fragment-index-not-below",
                    "a boundary fragment of loop {} of the sketch's loop inventory has an index that is not below its count",
                    position
                ),
            ),
        }
        });
    }
}

enum UseFault {
    NotCurve,
    FragmentOutOfRange,
}

fn check_uses<'a>(
    index: &DesignRecords<'_>,
    sketch: &SketchId,
    uses: impl IntoIterator<Item = &'a BoundaryUse>,
    mut on_fault: impl FnMut(UseFault, &BoundaryUse),
) {
    for boundary in uses {
        if !names_region_curve(index, sketch, boundary) {
            on_fault(UseFault::NotCurve, boundary);
        }
        if !fragment_below_count(boundary) {
            on_fault(UseFault::FragmentOutOfRange, boundary);
        }
    }
}

fn names_region_curve(
    index: &DesignRecords<'_>,
    sketch: &SketchId,
    boundary: &BoundaryUse,
) -> bool {
    index
        .sketch_entities
        .get(boundary.entity.as_str())
        .is_some_and(|entity| {
            &entity.sketch == sketch && ArrangedEntity::from(*entity).role() == EntityRole::Curve
        })
}

fn fragment_below_count(boundary: &BoundaryUse) -> bool {
    boundary
        .fragment
        .as_ref()
        .is_none_or(|fragment| fragment.index < fragment.count)
}
