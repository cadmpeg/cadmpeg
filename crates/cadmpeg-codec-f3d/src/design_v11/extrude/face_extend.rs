// SPDX-License-Identifier: Apache-2.0
//! The face-extend option of an extrusion that ends at a face (f3d.md §3.1).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::selection::{Picks, Propagation, RuleTerm, SelectionRule};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::Exactness;

use super::super::body::Source;
use super::Group;
use crate::loss::F3dLossCode;
use crate::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudePrologue};

/// The faces that end an extrusion at a face.
#[derive(Clone, Copy)]
enum FaceExtend {
    /// The selected face alone, extended past its bounds.
    SelectedFace,
    /// The selected face and the faces that adjoin it.
    AdjoiningFaces,
}

impl FaceExtend {
    fn new(word: u32) -> Option<Self> {
        match word {
            1 => Some(Self::SelectedFace),
            2 => Some(Self::AdjoiningFaces),
            _ => None,
        }
    }
}

/// State the option `word` of a one-sided extrusion on the end of `span`,
/// where `target` selects one face. Return whether the end states it.
pub(super) fn state(
    prologue: DesignExtrudePrologue,
    word: u32,
    target: Option<&Group>,
    span: &mut Span<Length>,
    source: &mut Source<'_>,
    losses: &mut Vec<LossNote>,
) -> bool {
    let (Some(DesignExtrudeExtent::OneSidedToFace), Some(option)) =
        (prologue.extent(), FaceExtend::new(word))
    else {
        return false;
    };
    let selects_a_face = target.is_some_and(|group| {
        matches!(group.members(), [member] if source.read.face(source.scope, member.value).is_some())
    });
    let Span::Between { end, .. } = span else {
        return false;
    };
    let Limit::ToGeometry { target, extend, .. } = &mut **end else {
        return false;
    };
    let Picks::Named(seeds) = &target.picks else {
        return false;
    };
    if !selects_a_face {
        return false;
    }
    let faces = match option {
        FaceExtend::SelectedFace => {
            *extend = Some(Dimension::Literal(true));
            source.mark("value.span.end.value.extend", Exactness::Inferred);
            "the selected face alone, extended past its bounds"
        }
        FaceExtend::AdjoiningFaces => {
            target.picks = Picks::Rule {
                terms: vec![RuleTerm {
                    rule: SelectionRule::Explicit,
                    seeds: seeds.clone(),
                    propagation: Some(Propagation::Connected {
                        continuity: None,
                        angle: None,
                        gap: None,
                    }),
                }],
                excluded: Vec::new(),
                resolved: None,
            };
            source.mark("value.span.end.value.target.picks", Exactness::Inferred);
            "the selected face and the faces that adjoin it"
        }
    };
    losses.push(F3dLossCode::FeatureExtrudeFaceExtendAssumed.note(format!(
        "Extrude {} assumes that face-extend option {word} ends it at {faces} (DR-4774).",
        source.feature
    )));
    true
}
