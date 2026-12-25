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
use cadmpeg_ir::design::selection::Picks;

use super::body::Source;
use crate::design::patch::{self, Bounds, Condition};
use cadmpeg_f3d_native::records::feature::surface_ops::DesignSurfacePatchNormalState;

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
            let picks = groups
                .iter()
                .map(|group| {
                    match source
                        .read
                        .profile::<cadmpeg_ir::design::selection::Ordered>(scope, group, None)?
                        .picks
                    {
                        Picks::Named(members) => Some(members.into_vec()),
                        _ => None,
                    }
                })
                .collect::<Option<Vec<_>>>()
                .unwrap_or_default()
                .concat();
            PatchBounds::Profile(source.selection(picks, "the boundary"))
        }
        Some(Bounds::Segments(segments)) => {
            let outer = segments
                .iter()
                .map(|segment| PatchEdge {
                    curve: source.members(Some(segment.curve), "a segment of the boundary"),
                    condition: condition(segment.condition, source),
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
            curve: source.members(Some(group), "the boundary"),
            condition: Some(SectionCondition::Free { support: None }),
        }]),
        None => path(vec![PatchEdge {
            curve: source.unread("the boundary"),
            condition: None,
        }]),
    };
    let passing = stored
        .passing
        .iter()
        .flat_map(|group| source.read.members(scope, group))
        .collect::<Vec<_>>();
    Ok(FeatureOperation::Patch(Box::new(Patch {
        bounds,
        passing: (!passing.is_empty())
            .then(|| source.selection(passing, "the elements that the patch passes through")),
        planar: None,
        simplified: None,
        output: SheetOutput {
            solid: Some(Solidify::Sheet),
            boolean: Some(Boolean::NewBody),
        },
        native_options,
        source_settings: NativeOptions::new(),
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
