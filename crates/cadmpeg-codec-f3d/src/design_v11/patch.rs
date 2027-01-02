// SPDX-License-Identifier: Apache-2.0
//! Surface patches in the v11 design layer (§6.6).

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::surface::{Patch, PatchBounds, PatchEdge};
use cadmpeg_ir::design::options::{
    Boolean, NativeOption, NativeOptions, SectionCondition, SheetOutput, Solidify,
};
use cadmpeg_ir::design::selection::{Ordered, Picks, Unordered};

use super::body::{Listed, Source};
use super::read::{Read, Together};
use crate::design::patch::{self, Bounds, Condition};
use cadmpeg_f3d_native::records::feature::surface_ops::DesignSurfacePatchNormalState;

mod spatial_loop;

pub(super) fn patch(
    ctx: &DecodeContext<'_>,
    source: &mut Source<'_>,
) -> Result<FeatureOperation, CodecError> {
    let scope = source.scope;
    let groups = source.read.groups(scope);
    let stored = patch::read(ctx, scope, groups, &mut source.assumed)?;
    let mut native_options = NativeOptions::new();
    match stored.normal {
        Some(DesignSurfacePatchNormalState::Explicit { reversed }) => {
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:patch_reverse_normal"),
                flag(reversed.value),
            );
        }
        Some(DesignSurfacePatchNormalState::Unsupported) => {
            source.unstated("the side of the normal");
        }
        None => {}
    }
    let bounds = match &stored.bounds {
        Some(Bounds::Sketch(groups)) => {
            let loops = groups
                .iter()
                .map(|group| spatial_loop::of_group(ctx, source, group))
                .collect::<Result<Vec<_>, _>>()?;
            let mut listed = Listed::default();
            let complete = groups.iter().zip(&loops).all(|(group, held)| {
                // The curves of several loops in one list do not keep the
                // loops apart.
                if let (Some(held), [_]) = (held, loops.as_slice()) {
                    listed.add::<Ordered>(held.picks(), Together::Alone);
                    return true;
                }
                let Some(profile) = source.read.profile::<Ordered>(scope, group, None) else {
                    return false;
                };
                match profile.picks {
                    Picks::Named(members) => {
                        let mut picks = members.into_vec();
                        if let (Some(held), [pick]) = (held, picks.as_mut_slice()) {
                            pick.witness = Some(held.witness());
                        }
                        listed.add::<Ordered>(picks, Together::Alone);
                    }
                    // A boundary group that selects more than its members name.
                    Picks::Rule {
                        terms, resolved, ..
                    } => {
                        let seeds = terms
                            .into_iter()
                            .flat_map(|term| term.seeds.into_vec())
                            .collect();
                        listed.add(seeds, resolved.map_or(Together::Unheld, Together::Held));
                    }
                    Picks::Unread => return false,
                }
                true
            });
            if !complete {
                listed = Listed::default();
            }
            PatchBounds::Profile(source.combined(listed, true, "the boundary"))
        }
        Some(Bounds::Segments(segments)) => {
            let outer = segments
                .iter()
                .map(|segment| PatchEdge {
                    condition: condition(segment.condition, source),
                    ..PatchEdge::new(
                        source.members(Some(segment.curve), "a segment of the boundary"),
                    )
                })
                .collect();
            let sides = segments
                .iter()
                .map(|segment| NativeOption::Integer(Dimension::Literal(segment.side.into())));
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:patch_flip"),
                NativeOption::List(sides.collect()),
            );
            native_options.insert(
                cadmpeg_ir::codec_name!("f3d:patch_seed_selection"),
                NativeOption::List(segments.iter().map(|segment| flag(segment.seed)).collect()),
            );
            path(outer)
        }
        Some(Bounds::Path(group)) => path(vec![PatchEdge {
            condition: Some(SectionCondition::Free { support: None }),
            ..PatchEdge::new(source.members(Some(group), "the boundary"))
        }]),
        None => path(vec![PatchEdge::new(source.unread("the boundary"))]),
    };
    let mut passing = Listed::default();
    for group in &stored.passing {
        passing.add(
            source.read.members(scope, group),
            Read::together::<Unordered>(scope, group),
        );
    }
    Ok(FeatureOperation::Patch(Box::new(Patch {
        passing: (!passing.is_empty())
            .then(|| source.combined(passing, true, "the elements that the patch passes through")),
        native_options,
        ..Patch::new(
            bounds,
            SheetOutput {
                solid: Some(Solidify::Sheet),
                boolean: Some(Boolean::NewBody),
                ..SheetOutput::new()
            },
        )
    })))
}

fn flag(value: bool) -> NativeOption {
    NativeOption::Bool(Dimension::Literal(value))
}

fn path(outer: Vec<PatchEdge>) -> PatchBounds {
    PatchBounds::Loops {
        outer,
        inner: Vec::new(),
    }
}

fn condition(stored: Condition, source: &mut Source<'_>) -> Option<SectionCondition> {
    if let Condition::Tangent(None) | Condition::Curvature(None) = stored {
        source.unstated("the weight of a boundary condition");
    }
    Some(match stored {
        Condition::Contact => SectionCondition::Free { support: None },
        Condition::Tangent(weight) => SectionCondition::Tangent {
            support: None,
            weight: weight.map(Dimension::Literal),
            flip: None,
        },
        Condition::Curvature(weight) => SectionCondition::Curvature {
            support: None,
            weight: weight.map(Dimension::Literal),
            flip: None,
        },
        Condition::Unknown(code) => {
            SectionCondition::Native(NonBlankString::new(format!("f3d:patch-continuity-{code}"))?)
        }
    })
}

#[cfg(test)]
mod tests;
