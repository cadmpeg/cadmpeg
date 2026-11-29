// SPDX-License-Identifier: Apache-2.0
//! Component placements that an assembly solves for its flexible instances,
//! read from the display data (`docs/formats/sldprt.md` §11.6).

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::transform::Transform;

use crate::framed_string::read_framed_string;

use super::{instance_name, placement, Model, Walk, METRES_TO_MILLIMETRES};

/// Section that holds the display data of the active configuration.
pub(super) const DISPLAY_SECTION: &str = "Contents/DisplayLists";
/// Marker that opens a framed string.
const STRING_MARKER: [u8; 3] = [0xff, 0xfe, 0xff];
/// Classes whose object body starts with an instance path.
const INSTANCE_CLASSES: [&[u8]; 2] = [b"uoTempSubAssemblySHDData_c", b"uoTempAssemblySHDData_c"];
/// The bit of an object tag that marks a reference to a declared class.
const CLASS_REFERENCE_BIT: u16 = 0x8000;
/// Largest difference in millimetres between two readings of one translation.
const EPS_SAME_TRANSLATION_MM: f64 = 1e-6;
/// Largest difference between two readings of one rotation coefficient.
const EPS_SAME_ROTATION: f64 = 1e-9;

/// The instance names on the path from the root model to one instance.
type InstancePath = Vec<String>;

/// The placement of each instance relative to the root assembly, as the
/// display data holds it. An instance path with more than one record has no
/// placement.
#[derive(Debug, Default)]
pub(super) struct DisplayPlacements {
    records: BTreeMap<InstancePath, Option<Transform>>,
}

impl DisplayPlacements {
    /// Read the instance records of a display data section.
    pub(super) fn read(ctx: &DecodeContext<'_>, payload: &[u8]) -> Result<Self, CodecError> {
        let mut records = BTreeMap::new();
        let markers = payload
            .windows(STRING_MARKER.len())
            .enumerate()
            .filter(|(_, window)| *window == STRING_MARKER);
        for (offset, _) in markers {
            if !payload.get(..offset).is_some_and(opens_instance_object) {
                continue;
            }
            let Some((path, pose)) = instance_record(ctx, payload, offset)? else {
                continue;
            };
            ctx.charge_entities(1, "read SolidWorks display instance placement")?;
            match records.entry(path) {
                Entry::Vacant(entry) => {
                    entry.insert(Some(pose));
                }
                Entry::Occupied(mut entry) => {
                    entry.insert(None);
                }
            }
        }
        Ok(Self { records })
    }

    fn get(&self, path: &[String]) -> Option<Transform> {
        self.records.get(path).copied().flatten()
    }

    /// Whether a record names an instance below `path`.
    fn reaches_below(&self, path: &[String]) -> bool {
        self.records
            .range(path.to_vec()..)
            .map(|(key, _)| key)
            .take_while(|key| key.starts_with(path))
            .any(|key| key.len() > path.len())
    }
}

/// Whether the bytes before a string are the tag or the class declaration that
/// opens an object.
fn opens_instance_object(before: &[u8]) -> bool {
    INSTANCE_CLASSES.iter().any(|class| before.ends_with(class))
        || before
            .last_chunk::<2>()
            .and_then(|tag| View::over_retained(tag).u16_le())
            .is_some_and(|tag| tag & CLASS_REFERENCE_BIT != 0)
}

/// The instance path and placement of the record whose path string starts at
/// `offset`, or `None` when the bytes there are not such a record.
fn instance_record(
    ctx: &DecodeContext<'_>,
    payload: &[u8],
    offset: usize,
) -> Result<Option<(InstancePath, Transform)>, CodecError> {
    let mut view = View::over_retained(payload);
    if view.seek(offset).is_none() {
        return Ok(None);
    }
    let text = match read_framed_string(ctx, &mut view) {
        Ok(Some(text)) => text.value,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Ok(None) | Err(_) => return Ok(None),
    };
    let Some(path) = instance_path(&text) else {
        return Ok(None);
    };
    Ok(record_placement(&mut view).map(|pose| (path, pose)))
}

/// The instance names of a path `<name>@<assembly>/<name>@<assembly>...`.
fn instance_path(text: &str) -> Option<InstancePath> {
    text.split('/')
        .map(|segment| {
            let (name, assembly) = segment.rsplit_once('@')?;
            (!name.is_empty() && !assembly.is_empty()).then(|| name.to_string())
        })
        .collect()
}

/// The placement after the path string: a `u8` rotation flag, nine `f64`
/// rotation coefficients when the flag is `1`, three `f64` translation
/// components in metres, and an `f64` scale of `1`.
fn record_placement(view: &mut View<'_>) -> Option<Transform> {
    let mut rows = [[0.0_f64; 4]; 3];
    match view.u8()? {
        0 => {
            for (index, row) in rows.iter_mut().enumerate() {
                *row.get_mut(index)? = 1.0;
            }
        }
        1 => {
            // Each stored triple is the image of one local axis: one column.
            for column in 0..3 {
                for row in &mut rows {
                    *row.get_mut(column)? = view.f64_le()?;
                }
            }
        }
        _ => return None,
    }
    for row in &mut rows {
        *row.get_mut(3)? = view.f64_le()? * METRES_TO_MILLIMETRES;
    }
    let scale = view.f64_le()?;
    if scale.to_bits() != 1.0_f64.to_bits() {
        return None;
    }
    Transform::affine(rows).filter(Transform::is_proper_rigid)
}

/// Whether two readings of one placement agree.
fn same_placement(left: Transform, right: Transform) -> bool {
    left.affine_rows()
        .iter()
        .zip(right.affine_rows())
        .all(|(left, right)| {
            left.iter()
                .zip(right)
                .enumerate()
                .all(|(column, (left, right))| {
                    let limit = if column == 3 {
                        EPS_SAME_TRANSLATION_MM
                    } else {
                        EPS_SAME_ROTATION
                    };
                    (left - right).abs() <= limit
                })
        })
}

/// The instances of one assembly instance whose placements, or whose
/// components' placements, differ from the component tree, by the position
/// of the `swReference` in its model.
#[derive(Debug, Default)]
pub(super) struct Arrangement {
    instances: BTreeMap<usize, SolvedInstance>,
}

impl Arrangement {
    pub(super) fn is_empty(&self) -> bool {
        self.instances.is_empty()
    }

    pub(super) fn instance(&self, ordinal: usize) -> Option<&SolvedInstance> {
        self.instances.get(&ordinal)
    }
}

/// One instance of an [`Arrangement`].
#[derive(Debug, Default)]
pub(super) struct SolvedInstance {
    /// The solved placement relative to the containing assembly instance, when
    /// it differs from the `swTransform`.
    pub(super) placement: Option<Transform>,
    pub(super) below: Arrangement,
}

impl SolvedInstance {
    fn is_unchanged(&self) -> bool {
        self.placement.is_none() && self.below.is_empty()
    }
}

/// The placement of the assembly instance that contains an instance.
#[derive(Clone, Copy)]
enum Frame<'p> {
    /// Outside each flexible instance: the product of the `swTransform`
    /// values from the root.
    Saved(Transform),
    /// In the flexible instance that `flexible` names: the placement that the
    /// display data holds.
    Solved {
        parent: Transform,
        flexible: &'p str,
    },
}

/// The solved placements of the active configuration.
#[derive(Debug, Default)]
pub(super) struct Solution {
    pub(super) root: Arrangement,
    /// The path of each flexible instance with a component placement that the
    /// display data does not give, or of the rigid instance above a flexible
    /// one when no record names an instance below it.
    pub(super) unsolved: BTreeSet<String>,
}

/// Resolve the placements below the flexible instances that `root_model`
/// reaches.
pub(super) fn solve<'a>(
    walk: &Walk<'_, 'a>,
    root_model: &'a str,
    display: &DisplayPlacements,
) -> Result<Solution, CodecError> {
    let mut solver = Solver {
        ctx: walk.ctx,
        walk,
        display,
        holds_flexible: BTreeMap::new(),
        models: BTreeSet::new(),
        path: Vec::new(),
        unsolved: BTreeSet::new(),
    };
    if !solver.holds_flexible(root_model)? {
        return Ok(Solution::default());
    }
    solver.models.insert(root_model);
    let root = solver.children(root_model, Frame::Saved(Transform::identity()))?;
    Ok(Solution {
        root,
        unsolved: solver.unsolved,
    })
}

struct Solver<'s, 'w, 'a> {
    ctx: &'s DecodeContext<'s>,
    walk: &'s Walk<'w, 'a>,
    display: &'s DisplayPlacements,
    /// Whether each visited model reaches a flexible instance.
    holds_flexible: BTreeMap<&'a str, bool>,
    /// The models on the current path.
    models: BTreeSet<&'a str>,
    path: InstancePath,
    unsolved: BTreeSet<String>,
}

impl<'a> Solver<'_, '_, 'a> {
    fn model(&self, id: &str) -> Option<&Model<'a>> {
        self.walk.models.get(id)
    }

    fn holds_flexible(&mut self, model: &'a str) -> Result<bool, CodecError> {
        if let Some(known) = self.holds_flexible.get(model) {
            return Ok(*known);
        }
        let _depth = self
            .ctx
            .enter_nested("find SolidWorks flexible instances")?;
        // A model that is being searched holds nothing new through a cycle.
        self.holds_flexible.insert(model, false);
        let references = self
            .model(model)
            .map(|model| model.references.clone())
            .unwrap_or_default();
        let mut holds = false;
        for reference in references {
            if reference.attribute("swSuppressed") == Some("YES") {
                continue;
            }
            holds |= reference.attribute("swFlexible") == Some("YES");
            if let Some(child) = reference.attribute("swModelRef") {
                holds |= self.holds_flexible(child)?;
            }
        }
        self.holds_flexible.insert(model, holds);
        Ok(holds)
    }

    fn children(&mut self, model: &'a str, frame: Frame<'_>) -> Result<Arrangement, CodecError> {
        let _depth = self
            .ctx
            .enter_nested("solve SolidWorks flexible placements")?;
        let references = self
            .model(model)
            .map(|model| model.references.clone())
            .unwrap_or_default();
        let mut arrangement = Arrangement::default();
        for (ordinal, reference) in references.into_iter().enumerate() {
            self.ctx
                .charge_entities(1, "solve SolidWorks component instance")?;
            if reference.attribute("swSuppressed") == Some("YES") {
                continue;
            }
            self.path.push(instance_name(reference));
            let solved = self.instance(reference, frame);
            self.path.pop();
            let solved = solved?;
            if !solved.is_unchanged() {
                arrangement.instances.insert(ordinal, solved);
            }
        }
        Ok(arrangement)
    }

    fn instance(
        &mut self,
        reference: roxmltree::Node<'a, 'a>,
        frame: Frame<'_>,
    ) -> Result<SolvedInstance, CodecError> {
        let unchanged = SolvedInstance::default();
        let Some(saved) = reference.attribute("swTransform").and_then(placement) else {
            return Ok(unchanged);
        };
        let assembly = reference.attribute("swModelRef").filter(|child| {
            self.model(child)
                .is_some_and(|model| self.walk.is_assembly_model(model))
                && !self.models.contains(child)
        });
        match frame {
            Frame::Saved(parent) => {
                let Some(child) = assembly else {
                    return Ok(unchanged);
                };
                let flexible = reference.attribute("swFlexible") == Some("YES");
                if !flexible && !self.holds_flexible(child)? {
                    return Ok(unchanged);
                }
                let name = self.path.join("/");
                let Ok(world) = parent.compose(saved) else {
                    self.unsolved.insert(name);
                    return Ok(unchanged);
                };
                if !flexible {
                    // The search follows the display records, which bound it.
                    if !self.display.reaches_below(&self.path) {
                        self.unsolved.insert(name);
                        return Ok(unchanged);
                    }
                    return self.below(child, Frame::Saved(world), None);
                }
                // The assembly does not solve the flexible instance itself, so
                // its two readings agree when the record places this instance.
                match self.display.get(&self.path) {
                    Some(shown) if same_placement(shown, world) => self.below(
                        child,
                        Frame::Solved {
                            parent: shown,
                            flexible: &name,
                        },
                        None,
                    ),
                    _ => {
                        self.unsolved.insert(name);
                        Ok(unchanged)
                    }
                }
            }
            Frame::Solved { parent, flexible } => {
                let shown = self.display.get(&self.path);
                let local = shown.and_then(|shown| {
                    parent
                        .try_inverse_affine()
                        .and_then(|inverse| inverse.compose(shown))
                        .ok()
                        .filter(Transform::is_proper_rigid)
                });
                let (Some(shown), Some(local)) = (shown, local) else {
                    self.unsolved.insert(flexible.to_string());
                    return Ok(unchanged);
                };
                let moved = (!same_placement(local, saved)).then_some(local);
                match assembly {
                    Some(child) => self.below(
                        child,
                        Frame::Solved {
                            parent: shown,
                            flexible,
                        },
                        moved,
                    ),
                    None => Ok(SolvedInstance {
                        placement: moved,
                        below: Arrangement::default(),
                    }),
                }
            }
        }
    }

    fn below(
        &mut self,
        model: &'a str,
        frame: Frame<'_>,
        placement: Option<Transform>,
    ) -> Result<SolvedInstance, CodecError> {
        self.models.insert(model);
        let below = self.children(model, frame);
        self.models.remove(model);
        Ok(SolvedInstance {
            placement,
            below: below?,
        })
    }
}

#[cfg(test)]
mod tests;
