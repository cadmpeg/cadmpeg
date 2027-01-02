// SPDX-License-Identifier: Apache-2.0
//! The component that each side of a joint moves with.
//!
//! A connector names a component by its path from the definition that owns the
//! joint, or, with no path, that definition itself. The definition is the
//! world where no occurrence places it, else the component that places it.
//!
//! A component moves with the component that holds it where the source says so:
//! a component with a stated rigid body holds every component inside it that
//! has none of its own, and a subassembly that is stated not to be flexible
//! holds every component inside it.
//!
//! Components are those of the current state ([`CadIr::current_products`]). A
//! component without a stated placement is taken at the origin of its owner, and
//! one whose current values the document leaves open ([`Standing`]) as its
//! records hold it. What a side resolves to does not say so: a caller that
//! reports it reads the instances ([`placed_instances`]).
//!
//! [`placed_instances`]: crate::queries::placed::placed_instances

use std::collections::{BTreeSet, HashMap};
use std::f64::consts::TAU;

use crate::design::construction::FrameAxis;
use crate::design::dimension::Dimension;
use crate::design::feature::Feature;
use crate::design::ops::joint::{turn_within, Meeting};
use crate::design::ops::shared::{
    AxisLimits, DriveAxis, Joint, JointConnector, JointKind, JointMotion,
};
use crate::design::selection::{OccurrencePath, StepRef};
use crate::document::CadIr;
use crate::ids::{OccurrenceId, ProductDefinitionId};
use crate::math::{Point3, Vector3};
use crate::physics::PhysicsTarget;
use crate::products::{first_listing, ProductDefinition};
use crate::queries::design::DesignRecords;
use crate::queries::{
    CurrentOccurrence, CurrentProducts, Held, Holders, OccurrenceState, Placement, Shows, Standing,
};
use crate::scalar::{FiniteVector3, UnitVector3};
use crate::transform::Transform;

/// The largest deviation from a rotation in a placement that a source states
/// with six digits.
pub const ROTATION_TOLERANCE: f64 = 1e-5;

/// What a path from the definition that owns a joint reaches.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Attached<'ir> {
    /// The fixed world.
    World,
    /// The one placed instance of a component.
    Component(&'ir OccurrenceId),
    /// A component that the document places more than once.
    Repeated(&'ir OccurrenceId),
    /// Nothing that the product shows.
    Absent,
}

/// A side of a joint that a component or the world holds.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct JointSide<'ir> {
    /// The component that the side moves with; `None` is the world.
    pub component: Option<&'ir OccurrenceId>,
    /// The frame of the connector in the coordinates of the definition that
    /// the component places, or of the document.
    pub frame: Transform,
}

/// The structure of a document that resolves the sides of its joints.
pub struct JointSides<'ir> {
    records: DesignRecords<'ir>,
    products: CurrentProducts<'ir>,
    owners: HashMap<&'ir OccurrenceId, &'ir ProductDefinition>,
    holders: Holders<'ir>,
    /// The entries that show each definition.
    entries: HashMap<&'ir ProductDefinitionId, Vec<usize>>,
    rigid: BTreeSet<&'ir OccurrenceId>,
}

/// The current occurrences from a top to a component, outermost first.
type Chain<'ir> = Vec<CurrentOccurrence<'ir>>;

impl<'ir> JointSides<'ir> {
    /// Reads the structure of `ir`.
    #[must_use]
    pub fn new(ir: &'ir CadIr) -> Self {
        let owners = first_listing(&ir.model.product_definitions, |definition| {
            &definition.occurrences
        });
        let mut rigid = BTreeSet::new();
        let mut rigid_definitions = BTreeSet::new();
        for body in &ir.model.rigid_bodies {
            match &body.target.entity {
                PhysicsTarget::Occurrence { occurrence } => {
                    rigid.insert(occurrence);
                }
                PhysicsTarget::Definition { definition } => {
                    rigid_definitions.insert(definition);
                }
                PhysicsTarget::Body { .. } => {}
            }
        }
        let products = ir.current_products();
        let mut entries = HashMap::<_, Vec<_>>::new();
        for (entry, definition) in products.definitions.iter().enumerate() {
            entries
                .entry(&definition.stored.id)
                .or_default()
                .push(entry);
            let placed = definition.occurrences.iter();
            let placed =
                placed.filter(|held| rigid_definitions.contains(held.state.or_as_held().prototype));
            rigid.extend(placed.map(|held| &held.stored.id));
        }
        Self {
            records: DesignRecords::new(ir),
            holders: products.holders(),
            products,
            owners,
            entries,
            rigid,
        }
    }

    /// The definition that owns `feature`; `None` where the design states
    /// none.
    #[must_use]
    pub fn owner(&self, feature: &Feature) -> Option<&'ir ProductDefinitionId> {
        self.records.owner_definition(feature.id.as_str())
    }

    /// Whether the document states `occurrence` to be a rigid body.
    pub(crate) fn is_rigid(&self, occurrence: &OccurrenceId) -> bool {
        self.rigid.contains(occurrence)
    }

    /// The definition that holds `occurrence`.
    pub(crate) fn definition(&self, occurrence: &OccurrenceId) -> Option<&'ir ProductDefinitionId> {
        Some(&self.owners.get(occurrence)?.id)
    }

    /// The occurrence `id` in the current state; of one that several entries
    /// show, the first. `None` where the product does not show it.
    pub(crate) fn current(&self, id: &OccurrenceId) -> Option<CurrentOccurrence<'ir>> {
        match self.holders.shown.get(id).and_then(|held| held.first()) {
            Some(held) => Some(self.products.occurrence(*held)),
            None => self.unowned(id),
        }
    }

    /// The occurrence `id` where no definition owns it: no state of the
    /// document applies to it.
    fn unowned(&self, id: &OccurrenceId) -> Option<CurrentOccurrence<'ir>> {
        let stored = self.records.occurrences.get(id.as_str()).copied()?;
        let stands = !self.owners.contains_key(id) && stored.suppressed != Some(true);
        stands.then_some(CurrentOccurrence {
            stored,
            state: Standing::Settled(OccurrenceState {
                placement: stored.transform.map_or(Placement::Unstated, Placement::At),
                visible: stored.visible,
                grounded: None,
                flexible: None,
                prototype: &stored.prototype,
                shows: Shows::Unheld,
            }),
        })
    }

    /// The occurrences from a top to the one that `path` ends at from
    /// `owner`, or to the one that places `owner` where there is no path.
    fn chain(
        &self,
        owner: Option<&'ir ProductDefinitionId>,
        path: Option<&OccurrencePath>,
    ) -> Result<Chain<'ir>, Attached<'ir>> {
        let Some(path) = path.filter(|path| !path.0.is_empty()) else {
            let Some(owner) = owner else {
                return Err(Attached::World);
            };
            let Some(entries) = self.entries.get(owner) else {
                let mut elsewhere = self.products.elsewhere.as_ref().or_as_held().iter();
                let absent = elsewhere.any(|absent| &absent.id == owner);
                return Err(if absent {
                    Attached::Absent
                } else {
                    Attached::World
                });
            };
            let mut placing = entries
                .iter()
                .filter_map(|entry| self.holders.placing.get(entry))
                .flatten();
            return match (placing.next(), placing.next()) {
                (None, _) => Err(Attached::World),
                (Some(only), None) => self.above(*only),
                (Some(first), Some(_)) => Err(Attached::Repeated(
                    &self.products.occurrence(*first).stored.id,
                )),
            };
        };
        let last = path.last_occurrence_id().ok_or(Attached::Absent)?;
        let chain = self.chain_to(last)?;
        let mut steps = path.0.iter().rev().zip(chain.iter().rev());
        let named = steps.all(|(step, held)| match &step.occurrence {
            StepRef::Occurrence(id) => *id == held.stored.id,
            StepRef::Native(_) => true,
        });
        named.then_some(chain).ok_or(Attached::Absent)
    }

    /// The occurrences from a top to `id`.
    fn chain_to(&self, id: &OccurrenceId) -> Result<Chain<'ir>, Attached<'ir>> {
        match self.holders.shown.get(id).map(Vec::as_slice) {
            None | Some([]) => match self.unowned(id) {
                Some(alone) => Ok(vec![alone]),
                None => Err(Attached::Absent),
            },
            Some([only]) => self.above(*only),
            Some([first, ..]) => Err(Attached::Repeated(
                &self.products.occurrence(*first).stored.id,
            )),
        }
    }

    /// The occurrences from a top to `last`.
    fn above(&self, last: Held) -> Result<Chain<'ir>, Attached<'ir>> {
        let mut chain = vec![self.products.occurrence(last)];
        let mut entry = last.entry;
        while let Some(placing) = self.holders.placing.get(&entry) {
            let [only] = placing.as_slice() else {
                return Err(Attached::Repeated(&chain[0].stored.id));
            };
            chain.push(self.products.occurrence(*only));
            entry = only.entry;
        }
        chain.reverse();
        Ok(chain)
    }

    /// What `path` reaches from `owner`. No path is `owner` itself.
    #[must_use]
    pub fn attached(
        &self,
        owner: Option<&'ir ProductDefinitionId>,
        path: Option<&OccurrencePath>,
    ) -> Attached<'ir> {
        match self.chain(owner, path) {
            Ok(chain) => Attached::Component(&chain[self.holder(&chain)].stored.id),
            Err(attached) => attached,
        }
    }

    /// The place in the document of the coordinates of the definition that
    /// `path` reaches from `owner`. `None` where the document does not place it
    /// once.
    #[must_use]
    pub fn coordinates(
        &self,
        owner: Option<&'ir ProductDefinitionId>,
        path: Option<&OccurrencePath>,
    ) -> Option<Transform> {
        match self.chain(owner, path) {
            Ok(chain) => placed(&chain),
            Err(Attached::World) => Some(Transform::identity()),
            Err(_) => None,
        }
    }

    /// The side of a joint of `owner` at `connector`. `None` where the
    /// connector states no frame on one component or on the world.
    #[must_use]
    pub fn side(
        &self,
        owner: Option<&'ir ProductDefinitionId>,
        connector: &JointConnector,
    ) -> Option<JointSide<'ir>> {
        let (path, frame) = connector.component_frame()?;
        let component = match self.attached(owner, path) {
            Attached::World => None,
            Attached::Component(component) => Some(component),
            Attached::Repeated(_) | Attached::Absent => return None,
        };
        let named = path.and_then(OccurrencePath::last_occurrence_id);
        let frame = match (component, named) {
            (Some(holder), Some(named)) if holder != named => {
                self.inside(holder, named)?.compose(frame).ok()?
            }
            _ => frame,
        };
        Some(JointSide { component, frame })
    }

    /// The two sides of a joint. `None` where one of them has no frame on one
    /// component or on the world.
    #[must_use]
    pub fn of(&self, feature: &Feature, joint: &Joint) -> Option<[JointSide<'ir>; 2]> {
        let owner = self.owner(feature);
        let [first, second] = &joint.connectors;
        Some([self.side(owner, first)?, self.side(owner, second)?])
    }

    /// The place in the document of the coordinates of a side's `component`.
    /// `None` for one that the document places more than once.
    #[must_use]
    pub fn placement(&self, component: Option<&OccurrenceId>) -> Option<Transform> {
        let Some(component) = component else {
            return Some(Transform::identity());
        };
        placed(&self.chain_to(component).ok()?)
    }

    /// The place of the second frame of `sides` in the first, without the
    /// scale of their components. `None` where the document does not place
    /// both, or where a placement mirrors or shears one.
    #[must_use]
    pub fn apart(&self, sides: &[JointSide<'ir>; 2]) -> Option<Transform> {
        let first = self.placed(&sides[0])?.try_inverse_affine().ok()?;
        first.compose(self.placed(&sides[1])?).ok()
    }

    /// The place in the document of the frame of `side`, without the scale of
    /// its component.
    fn placed(&self, side: &JointSide<'ir>) -> Option<Transform> {
        let placed = self.placement(side.component)?.compose(side.frame).ok()?;
        Some(Transform::from(placed.scaled_rigid(ROTATION_TOLERANCE)?.0))
    }

    /// The place in the document of the frame of `side` for a joint that leaves
    /// the freedoms `free`.
    ///
    /// A scaled rigid frame keeps its rotation and stretched origin. On a
    /// stretched part, a joint with one free axis keeps the stretched origin,
    /// the stretched direction of that axis at unit length, and the nearest
    /// right-handed axes at right angles to it. A joint with no free axis or
    /// more than one requires its stretched axes (or its two free axes) to stay
    /// at right angles. `None` where the component is not placed, mirrors,
    /// collapses, or shears those axes.
    #[must_use]
    pub fn placed_for(&self, side: &JointSide<'ir>, free: &[DriveAxis]) -> Option<Transform> {
        let placed = self.placement(side.component)?.compose(side.frame).ok()?;
        stretched_frame(placed, free)
    }

    /// The coordinate `freedom` of a joint where the document places its
    /// components, in radians or millimetres. A rotation is the turn that the
    /// limits of the joint hold where one is there. `None` where the joint has
    /// no such coordinate there: its frames are not placed, or it leaves
    /// another rotation, too.
    #[must_use]
    pub fn coordinate(&self, feature: &Feature, joint: &Joint, freedom: DriveAxis) -> Option<f64> {
        let JointKind::Motion {
            motion,
            axes: None,
            limits,
            ..
        } = &joint.kind
        else {
            return None;
        };
        if motion.leaves(freedom) != Some(true)
            || freedom.is_rotation() && motion.sole(true) != Some(freedom)
        {
            return None;
        }
        let free = motion_freedoms(motion);
        let meeting = self.meeting(joint)?;
        let sides = self.of(feature, joint)?;
        let first = self
            .placed_for(&sides[0], &free)?
            .try_inverse_affine()
            .ok()?;
        let apart = first.compose(self.placed_for(&sides[1], &free)?).ok()?;
        let met = meeting.first.try_inverse_affine().ok()?;
        let met = met.compose(apart).ok()?.compose(meeting.second).ok()?;
        let coordinate = freedom.coordinate(&met);
        let within = limits.iter().find_map(|limits| match limits {
            AxisLimits::Rotation { axis, limits, .. }
                if freedom == (DriveAxis::Rotation { axis: *axis }) =>
            {
                let limits = limits.as_ref()?;
                let bounds = [&limits.min, &limits.max].map(|bound| match bound {
                    Some(Dimension::Literal(bound)) => Some(bound.get()),
                    _ => None,
                });
                Some(turn_within(coordinate, bounds, TAU))
            }
            _ => None,
        });
        Some(within.unwrap_or(coordinate))
    }

    /// The axis about or along which `freedom` of a joint moves, in the
    /// coordinates of the document. `None` where the document does not place
    /// the joint, or where a placement mirrors or shears its first component
    /// past what the joint's motion admits.
    #[must_use]
    pub fn axis(
        &self,
        feature: &Feature,
        joint: &Joint,
        freedom: DriveAxis,
    ) -> Option<(Point3, Vector3)> {
        let [first, _] = self.of(feature, joint)?;
        let frame = match &joint.kind {
            JointKind::Motion {
                motion, axes: None, ..
            } if motion.leaves(freedom) == Some(true) => {
                self.placed_for(&first, &motion_freedoms(motion))?
            }
            _ => self.placed(&first)?,
        };
        let met = frame.compose(self.meeting(joint)?.first).ok()?;
        let (DriveAxis::Rotation { axis: about } | DriveAxis::Translation { axis: about }) =
            freedom;
        axis(&met, about)
    }

    /// The step from each frame of `joint` to where the two meet.
    #[must_use]
    pub fn meeting(&self, joint: &Joint) -> Option<Meeting> {
        joint.meeting(|id| match self.current(id)?.state.or_as_held().placement {
            Placement::At(placement) => Some(placement),
            Placement::Unstated => None,
        })
    }

    /// The index in `chain` of the component that its last one moves with.
    fn holder(&self, chain: &[CurrentOccurrence<'ir>]) -> usize {
        chain
            .iter()
            .rposition(|step| self.rigid.contains(&step.stored.id))
            .or_else(|| {
                chain
                    .iter()
                    .position(|step| step.state.or_as_held().flexible == Some(false))
            })
            .unwrap_or(chain.len() - 1)
    }

    /// The place of `inner` in the coordinates of `holder`.
    fn inside(&self, holder: &OccurrenceId, inner: &OccurrenceId) -> Option<Transform> {
        let chain = self.chain_to(inner).ok()?;
        let from = chain.iter().position(|step| step.stored.id == *holder)? + 1;
        placed(&chain[from..])
    }
}

/// The place of the last of `chain` in the owner of the first. `None` where
/// the product of the placements is not finite.
fn placed(chain: &[CurrentOccurrence<'_>]) -> Option<Transform> {
    chain.iter().try_fold(Transform::identity(), |place, step| {
        match step.state.or_as_held().placement {
            Placement::At(step) => place.compose(step).ok(),
            Placement::Unstated => Some(place),
        }
    })
}

/// The origin of `frame` and the unit vector of its axis `about`.
pub(crate) fn axis(frame: &Transform, about: FrameAxis) -> Option<(Point3, Vector3)> {
    let [x, y, z] = frame.linear_columns();
    let along = match about {
        FrameAxis::X => x,
        FrameAxis::Y => y,
        FrameAxis::Z => z,
    };
    Some((
        frame.apply_point(Point3::new(0.0, 0.0, 0.0))?.get(),
        *UnitVector3::normalized(along.get())?.as_raw(),
    ))
}

fn motion_freedoms(motion: &JointMotion) -> Vec<DriveAxis> {
    DriveAxis::ALL
        .into_iter()
        .filter(|freedom| motion.leaves(*freedom) == Some(true))
        .collect()
}

const fn axis_index(axis: FrameAxis) -> usize {
    match axis {
        FrameAxis::X => 0,
        FrameAxis::Y => 1,
        FrameAxis::Z => 2,
    }
}

/// The indices of `(axis, next, after)` in right-handed cyclic order.
const fn cyclic(axis: FrameAxis) -> (usize, usize, usize) {
    match axis {
        FrameAxis::X => (0, 1, 2),
        FrameAxis::Y => (1, 2, 0),
        FrameAxis::Z => (2, 0, 1),
    }
}

fn free_axes(free: &[DriveAxis]) -> [bool; 3] {
    let mut used = [false; 3];
    for freedom in free {
        let (DriveAxis::Rotation { axis } | DriveAxis::Translation { axis }) = *freedom;
        used[axis_index(axis)] = true;
    }
    used
}

/// The right-handed rigid frame of a placed connector for a joint with freedoms
/// `free`.
fn stretched_frame(placed: Transform, free: &[DriveAxis]) -> Option<Transform> {
    if let Some((rigid, _)) = placed.scaled_rigid(ROTATION_TOLERANCE) {
        return Some(Transform::from(rigid));
    }
    if placed.orientation() != Some(1.0) {
        return None;
    }
    match free_axes(free) {
        [true, false, false] => orthonormal_on_axis(placed, FrameAxis::X),
        [false, true, false] => orthonormal_on_axis(placed, FrameAxis::Y),
        [false, false, true] => orthonormal_on_axis(placed, FrameAxis::Z),
        [false, true, true] => orthogonal_pair(placed, FrameAxis::X),
        [true, false, true] => orthogonal_pair(placed, FrameAxis::Y),
        [true, true, false] => orthogonal_pair(placed, FrameAxis::Z),
        [false, false, false] | [true, true, true] => orthogonal_triple(placed),
    }
}

/// Keeps the stretched `main` axis at unit length and picks the nearest
/// right-handed orthonormal pair in the plane perpendicular to it.
fn orthonormal_on_axis(placed: Transform, main: FrameAxis) -> Option<Transform> {
    let columns = placed.linear_columns().map(FiniteVector3::get);
    let (main, first, second) = cyclic(main);
    let along = *UnitVector3::normalized(columns[main])?.as_raw();
    let largest = [columns[first], columns[second]]
        .into_iter()
        .flat_map(|column| [column.x.abs(), column.y.abs(), column.z.abs()])
        .fold(0.0_f64, f64::max);
    if !largest.is_finite() || largest <= 0.0 {
        return None;
    }
    let scaled =
        |column: Vector3| Vector3::new(column.x / largest, column.y / largest, column.z / largest);
    let first_column = scaled(columns[first]);
    let second_column = scaled(columns[second]);
    let projected_first = first_column - along.scale(first_column.dot(along));
    let projected_second = second_column - along.scale(second_column.dot(along));
    let nearest = projected_first + projected_second.cross(along);
    let nearest = nearest - along.scale(nearest.dot(along));
    let first_axis = *UnitVector3::normalized(nearest)?.as_raw();
    let second_axis = *UnitVector3::normalized(along.cross(first_axis))?.as_raw();
    let mut basis = [Vector3::new(0.0, 0.0, 0.0); 3];
    basis[main] = along;
    basis[first] = first_axis;
    basis[second] = second_axis;
    let rigid = Transform::from_columns(basis)?.nearest_rigid(ROTATION_TOLERANCE)?;
    Some(Transform::from(rigid).with_translation(placed.translation()))
}

/// Accepts two stretched free axes (the ones other than `omitted`) only when
/// they stay at right angles.
fn orthogonal_pair(placed: Transform, omitted: FrameAxis) -> Option<Transform> {
    let columns = placed.linear_columns().map(FiniteVector3::get);
    let (other, first, second) = cyclic(omitted);
    let first_axis = *UnitVector3::normalized(columns[first])?.as_raw();
    let second_axis = *UnitVector3::normalized(columns[second])?.as_raw();
    if first_axis.dot(second_axis).abs() > ROTATION_TOLERANCE {
        return None;
    }
    let third_axis = *UnitVector3::normalized(first_axis.cross(second_axis))?.as_raw();
    let mut basis = [Vector3::new(0.0, 0.0, 0.0); 3];
    basis[first] = first_axis;
    basis[second] = second_axis;
    basis[other] = third_axis;
    let rigid = Transform::from_columns(basis)?.nearest_rigid(ROTATION_TOLERANCE)?;
    Some(Transform::from(rigid).with_translation(placed.translation()))
}

/// Accepts all three stretched axes only when they stay mutually at right
/// angles.
fn orthogonal_triple(placed: Transform) -> Option<Transform> {
    let columns = placed.linear_columns().map(FiniteVector3::get);
    let basis = [
        *UnitVector3::normalized(columns[0])?.as_raw(),
        *UnitVector3::normalized(columns[1])?.as_raw(),
        *UnitVector3::normalized(columns[2])?.as_raw(),
    ];
    let rigid = Transform::from_columns(basis)?.nearest_rigid(ROTATION_TOLERANCE)?;
    Some(Transform::from(rigid).with_translation(placed.translation()))
}

#[cfg(test)]
mod tests;
