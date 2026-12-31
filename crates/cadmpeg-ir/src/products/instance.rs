// SPDX-License-Identifier: Apache-2.0
//! What a document states for one placed instance: an occurrence reached
//! through the occurrences above it (CADIR v11 §8.1).

use super::{Occurrence, ProductDefinition};
use crate::design::nested_override::NestedOverride;
use crate::ids::{BodyId, OccurrenceId, ProductDefinitionId};
use crate::transform::Transform;

/// The placement, suppression, and display state of an instance; `None`
/// where nothing states the field.
#[derive(Debug, Clone, Copy, Default, PartialEq, cadmpeg_derive::New)]
pub struct InstanceState {
    /// The placement in the frame of the instance above.
    pub transform: Option<Transform>,
    /// Whether the instance is held out of the product.
    pub suppressed: Option<bool>,
    /// The display state.
    pub visible: Option<bool>,
}

impl InstanceState {
    /// The state of the last instance of `path`, which lists its occurrences
    /// outermost first. For each field, the outermost nested override that
    /// names the instance and states the field holds, then the occurrence's
    /// own value. The overrides of configurations and arrangements, and
    /// current poses, are not read: [`crate::CadIr::resolved_occurrences`]
    /// reads them.
    #[must_use]
    pub fn of(path: &[&Occurrence]) -> Self {
        let Some((occurrence, above)) = path.split_last() else {
            return Self::default();
        };
        let mut state = Self::default();
        for (at, holder) in above.iter().enumerate() {
            for entry in &holder.overrides {
                if entry.path.names(ids(&path[at + 1..])) {
                    state = state.or(entry.into());
                }
            }
        }
        state.or((*occurrence).into())
    }

    /// The place of the last instance of `path`, which lists its occurrences
    /// outermost first, in the definition that holds the occurrence at
    /// `from`. `None` where the product of the placements is not finite.
    #[must_use]
    pub fn placement(path: &[&Occurrence], from: usize) -> Option<Transform> {
        (from + 1..=path.len()).try_fold(Transform::identity(), |placed, depth| {
            let step = Self::of(&path[..depth]).transform;
            placed.compose(step.unwrap_or_default()).ok()
        })
    }

    /// This state, with the fields of `other` that this one does not hold.
    #[must_use]
    pub fn or(self, other: Self) -> Self {
        Self {
            transform: self.transform.or(other.transform),
            suppressed: self.suppressed.or(other.suppressed),
            visible: self.visible.or(other.visible),
        }
    }
}

impl From<&Occurrence> for InstanceState {
    fn from(occurrence: &Occurrence) -> Self {
        Self {
            transform: occurrence.transform,
            suppressed: occurrence.suppressed,
            visible: occurrence.visible,
        }
    }
}

impl From<&NestedOverride> for InstanceState {
    fn from(entry: &NestedOverride) -> Self {
        Self {
            transform: entry.transform,
            suppressed: entry.suppressed,
            visible: entry.visible,
        }
    }
}

fn owners_above<'ir, 'p, 'o>(
    root: &'ir ProductDefinition,
    path: &'p [&'o Occurrence],
    definition: impl Fn(&ProductDefinitionId) -> Option<&'ir ProductDefinition> + 'p,
) -> Option<impl Iterator<Item = (usize, Option<&'ir ProductDefinition>)> + 'p>
where
    'ir: 'p,
    'o: 'p,
{
    let (_, above) = path.split_last()?;
    Some(
        std::iter::once(Some(root))
            .chain(
                above
                    .iter()
                    .map(move |occurrence| definition(&occurrence.prototype)),
            )
            .enumerate(),
    )
}

/// The bodies that the last instance of `path`, which starts at an occurrence
/// of `root`, shows in place of its prototype's bodies: those that the
/// outermost definition above it lists for its path. `None` where no
/// definition lists any. `definition` finds a definition that can hold bodies.
pub fn instance_bodies<'ir>(
    root: &'ir ProductDefinition,
    path: &[&Occurrence],
    definition: impl Fn(&ProductDefinitionId) -> Option<&'ir ProductDefinition>,
) -> Option<&'ir [BodyId]> {
    owners_above(root, path, definition)?.find_map(|(depth, owner)| {
        owner?
            .instance_bodies
            .iter()
            .find(|instance| instance.occurrence.names(ids(&path[depth..])))
            .map(|instance| instance.bodies.as_slice())
    })
}

/// Whether any definition above the last instance of `path` (starting at an
/// occurrence of `root`) lists `instance_bodies` that apply to `path` or a
/// descendant of it.
pub fn has_instance_bodies_on<'ir>(
    root: &'ir ProductDefinition,
    path: &[&Occurrence],
    definition: impl Fn(&ProductDefinitionId) -> Option<&'ir ProductDefinition>,
) -> bool {
    let Some(mut owners) = owners_above(root, path, definition) else {
        return false;
    };
    owners.any(|(depth, owner)| {
        owner.is_some_and(|owner| {
            owner.instance_bodies.iter().any(|instance| {
                let ids = path[depth..].iter().map(|occurrence| &occurrence.id);
                instance.occurrence.past(ids).is_some()
            })
        })
    })
}

/// The part of `path` that decides the state of its last instance and of each
/// instance below it: from the outermost occurrence with an override that
/// leads through the last instance, else the last occurrence alone.
#[must_use]
pub fn decisive_path<'a, 'ir>(path: &'a [&'ir Occurrence]) -> &'a [&'ir Occurrence] {
    let Some(last) = path.len().checked_sub(1) else {
        return path;
    };
    let from = path.iter().enumerate().position(|(at, holder)| {
        holder
            .overrides
            .iter()
            .any(|nested| nested.path.past(ids(&path[at + 1..])).is_some())
    });
    &path[from.unwrap_or(last)..]
}

fn ids<'a>(path: &'a [&Occurrence]) -> impl Iterator<Item = &'a OccurrenceId> {
    path.iter().map(|occurrence| &occurrence.id)
}
