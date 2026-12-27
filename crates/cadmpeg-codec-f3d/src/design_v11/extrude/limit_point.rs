// SPDX-License-Identifier: Apache-2.0
//! The points at which an Extrude starts or ends (f3d.md §3.1).

use cadmpeg_ir::design::construction::{kinds, Construction, ConstructionInput};
use cadmpeg_ir::design::selection::{OrderedSelection, Picked, Witness};
use cadmpeg_ir::units::FinitePoint3;

use super::super::body::Source;
use super::super::read::named;
use super::super::selections;
use super::Group;

pub(super) struct LimitPoint {
    pub(super) is_vertex: bool,
    selection: OrderedSelection,
    pub(super) position: FinitePoint3,
}

impl LimitPoint {
    pub(super) fn construction(self) -> Construction<kinds::Point> {
        Construction::new(
            vec![ConstructionInput::coincident(self.selection)],
            Some(self.position),
        )
    }
}

/// The vertex or the sketch point that the one member of `group` selects.
pub(super) fn read(group: &Group, source: &Source<'_>) -> Option<LimitPoint> {
    let [member] = group.members() else {
        return None;
    };
    let mut inputs = source.scope.datum_inputs.iter();
    let input = inputs.find(|input| input.record_index == member.value)?;
    if let Some(id) = &input.point_native_id {
        let pick = named(source.read.sketch_entity(id)?, member.value);
        let selection = selections::selection(vec![pick]).ok()?;
        let position = source.read.point_position(&selection)?;
        return Some(LimitPoint {
            is_vertex: false,
            selection,
            position,
        });
    }
    let position = input.position?;
    let pick = Picked {
        witness: Some(Witness {
            point: Some(position),
            ..Witness::default()
        }),
        ..source.read.pick(source.scope, member.value)
    };
    Some(LimitPoint {
        is_vertex: true,
        selection: selections::selection(vec![pick]).ok()?,
        position,
    })
}
