// SPDX-License-Identifier: Apache-2.0
//! The face-extend option of an extrusion that ends at a face (f3d.md §3.1).

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::selection::{Picks, Propagation};
use cadmpeg_ir::scalar::Length;

use super::super::body::{propagated, Source};
use super::Group;
use cadmpeg_f3d_native::records::feature::extrude::{DesignExtrudeExtent, DesignExtrudePrologue};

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
/// where the one member of `target` is a face operand and the group selects no
/// face set of its own. Return whether the end states it.
pub(super) fn state(
    prologue: DesignExtrudePrologue,
    word: u32,
    target: Option<&Group>,
    span: &mut Span<Length>,
    source: &Source<'_>,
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
    if !selects_a_face || !matches!(target.picks, Picks::Named(_)) {
        return false;
    }
    match option {
        FaceExtend::SelectedFace => *extend = Some(Dimension::Literal(true)),
        FaceExtend::AdjoiningFaces => {
            *target = propagated(
                target.clone(),
                Propagation::Connected {
                    continuity: None,
                    angle: None,
                    gap: None,
                },
            );
        }
    }
    true
}
