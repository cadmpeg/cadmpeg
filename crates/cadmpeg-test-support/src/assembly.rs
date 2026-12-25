// SPDX-License-Identifier: Apache-2.0
//! Records and queries of assembly fixtures.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::container::{Container, OrderedKind, Rollback};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ops::assembly::Place;
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::document::EntityRewrite;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::{ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::schema::rewrite::typed::{IdentityMap, RewriteIdentities};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;

/// The part definition `id`, stored in the file that places it, that owns
/// `bodies`.
///
/// # Panics
///
/// Panics if `id` breaks the identity grammar.
#[track_caller]
pub fn part_definition(id: &str, bodies: Vec<BodyId>) -> ProductDefinition {
    let mut definition = ProductDefinition::new(
        ProductDefinitionId::mint(id).expect("identity grammar"),
        Storage::Embedded,
    );
    definition.kind = Some(ProductDefinitionKind::Part);
    definition.bodies = bodies;
    definition
}

/// Moves each identity of the unit cube into the `spare` namespace.
struct IntoSpare<'c> {
    ctx: &'c DecodeContext<'c>,
}

impl EntityRewrite for IntoSpare<'_> {
    type Error = CodecError;

    fn rewrite<T: RewriteIdentities>(&mut self, entity: T) -> Result<T, CodecError> {
        let mut map = IdentityMap::new(|id: &str| Ok(id.replacen(":cube:", ":spare:", 1)));
        let entity = entity.rewrite_identities(self.ctx, &mut map)?;
        map.finish()?;
        Ok(entity)
    }
}

/// The unit cube, and as the second body a copy of it that shares no record
/// with it.
///
/// # Panics
///
/// Panics if the unit cube is not admitted.
#[must_use]
pub fn two_cubes() -> CadIr {
    let cube = || unit_cube().expect("unit cube fixture is admitted");
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let mut ir = cube();
    ir.geometry
        .extend_rewritten(cube().geometry, &mut IntoSpare { ctx: &ctx })
        .expect("rewrite the second cube");
    ir
}

/// The placement that moves by (`x`, `y`, `z`).
///
/// # Panics
///
/// Panics if a component is not finite.
#[track_caller]
pub fn translation(x: f64, y: f64, z: f64) -> Transform {
    Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])
        .expect("finite translation")
}

/// Adds a timeline whose one feature places `occurrence`, with its rollback
/// after the feature where `built`, else before it.
///
/// # Panics
///
/// Panics if no definition holds `occurrence`, or if an identity of the
/// timeline breaks the identity grammar.
#[track_caller]
pub fn push_placing_timeline(ir: &mut CadIr, occurrence: &OccurrenceId, built: bool) {
    let owner = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.occurrences.contains(occurrence))
        .expect("a definition that holds the occurrence")
        .id
        .clone();
    let timeline = ContainerId::mint("test:design:timeline#place").expect("identity grammar");
    let feature = crate::design::feature_id("place");
    let member = Member::Feature(feature.clone());
    ir.design.features.push(crate::design::bare_feature(
        feature,
        FeatureOperation::Place(Box::new(Place {
            occurrence: occurrence.clone(),
            placement: None,
            scale: None,
            base: None,
            constraints: Vec::new(),
            packaged: None,
            native_options: NativeOptions::new(),
            source_settings: NativeOptions::new(),
        })),
    ));
    ir.design.containers.push(Container::Ordered {
        id: timeline.clone(),
        name: None,
        kind: OrderedKind::Timeline,
        members: vec![member.clone()],
        folders: Vec::new(),
        rollback: Some(if built {
            Rollback::End
        } else {
            Rollback::Before(member)
        }),
        placement: None,
    });
    ir.scope_entry(&owner).roots.push(timeline);
}

/// The occurrences from a root definition's occurrence down to `id`, when
/// each owning definition on the way is placed by exactly one occurrence.
pub fn chain<'ir>(ir: &'ir CadIr, id: &OccurrenceId) -> Option<Vec<&'ir OccurrenceId>> {
    let model = &ir.model;
    let mut chain = vec![model.occurrences.iter().find(|row| &row.id == id)?];
    while chain.len() <= model.occurrences.len() {
        let current = chain[chain.len() - 1];
        let owner = model
            .product_definitions
            .iter()
            .find(|definition| definition.occurrences.contains(&current.id))?;
        let mut placements = model
            .occurrences
            .iter()
            .filter(|row| row.prototype == owner.id);
        let Some(parent) = placements.next() else {
            chain.reverse();
            return Some(chain.into_iter().map(|row| &row.id).collect());
        };
        if placements.next().is_some() {
            return None;
        }
        chain.push(parent);
    }
    None
}

/// Compose an occurrence's placement through its chain from the root.
/// Returns `None` if the fixture does not contain the occurrence, a chain
/// member states no placement, or an owner on the way is placed more than
/// once.
pub fn resolved_transform(ir: &CadIr, id: &OccurrenceId) -> Option<Transform> {
    chain(ir, id)?
        .into_iter()
        .try_fold(Transform::identity(), |parent, member| {
            let occurrence = ir.model.occurrences.iter().find(|row| &row.id == member)?;
            parent.compose(occurrence.transform?).ok()
        })
}
