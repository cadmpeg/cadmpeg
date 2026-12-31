// SPDX-License-Identifier: Apache-2.0
//! The lengths that a source tolerance states beside its value
//! (`catia.md` §7.3.1).

use cadmpeg_ir::pmi::modifiers::DefinedAreaUnit;
use cadmpeg_ir::pmi::{PmiQuantity, PmiValue};
use cadmpeg_ir::scalar::{Length, PositiveLength};

use super::{scalar_declaration, Graph, Group, ReferenceSlot};
use crate::native::entity_record::CatiaEntityRecord;
use crate::native::named_records::NamedRecords;

const EXTENDED_CYLINDER: &str = "TPSCGExtendedCylinder";

/// The size of the length or the area that a tolerance applies to.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct UnitBasis {
    pub(super) size: PmiValue,
    pub(super) area: Option<DefinedAreaUnit>,
    pub(super) second: Option<PmiValue>,
}

/// The lengths of a tolerance in millimetres. The source also keeps lengths
/// that a tolerance does not use.
#[derive(Default)]
pub(super) struct Lengths {
    pub(super) unit: Option<UnitBasis>,
    pub(super) displacement: Option<Length>,
    pub(super) projection: Option<PositiveLength>,
}

impl Lengths {
    /// The lengths of the lower segment. The source states one projection for
    /// both segments and the other lengths for the upper one.
    pub(super) fn lower(&self) -> Self {
        Self {
            projection: self.projection,
            ..Self::default()
        }
    }
}

impl Graph<'_, '_, '_> {
    pub(super) fn lengths(&self, named: &NamedRecords<'_>, entity: &CatiaEntityRecord) -> Lengths {
        let projected = self.selected(
            entity.entity_id,
            ["TolWithDRFProjExtBloc", "CATTPSDatumProjectedModifierData"],
        );
        Lengths {
            unit: self.unit_basis(entity),
            displacement: self.displacement(entity),
            projection: projected
                .and_then(|field| projection(named, &self.root.id, field.references)),
        }
    }

    fn unit_basis(&self, entity: &CatiaEntityRecord) -> Option<UnitBasis> {
        let field = self.selected(
            entity.entity_id,
            ["UnitBasisBloc", "CATTPSTolUnitBasisData"],
        )?;
        let length = |at, role| {
            let id = field.parameters.reference(at)?.entity()?;
            let (length, _) = self.magnitude(id, entity.entity_id, role)?;
            let length = length?.get().value.get();
            PmiValue::new(PositiveLength::new(length)?.get(), PmiQuantity::Length)
        };
        let declaration = scalar_declaration(entity, &field).filter(|it| it.count == 2)?;
        let (area, second) = match declaration.values[1] {
            1 => (Some(DefinedAreaUnit::Circular), None),
            2 => (None, None),
            3 => (
                Some(DefinedAreaUnit::Rectangular),
                Some(length(3, "UnitBasisLength2")?),
            ),
            _ => return None,
        };
        Some(UnitBasis {
            size: length(2, "UnitBasisLength1")?,
            area,
            second,
        })
    }

    fn displacement(&self, entity: &CatiaEntityRecord) -> Option<Length> {
        let field = self.selected(
            entity.entity_id,
            ["ShiftedProfBloc", "CATTPSShiftedProfData"],
        )?;
        let id = field.parameters.reference(0)?.entity()?;
        let (length, _) = self.magnitude(id, entity.entity_id, "ProfNumValue")?;
        Length::new(length?.get().value.get())
    }
}

/// The one length of the extended cylinders `cylinders`, each of which starts
/// at its reference plane.
fn projection(
    named: &NamedRecords<'_>,
    graph: &str,
    cylinders: Group<'_>,
) -> Option<PositiveLength> {
    let mut found = None;
    for at in 0..cylinders.count {
        let cylinder = cylinders.reference(at).and_then(ReferenceSlot::entity)?;
        let cylinder = named
            .record(graph, cylinder)
            .filter(|it| it.class() == EXTENDED_CYLINDER)?;
        let length = |name| {
            let length = named.target(cylinder, name)?.value()?;
            (length.class?.value == "LENGTH").then_some(())?;
            length.real()
        };
        let extent = PositiveLength::new(length("Length")?)?;
        if length("Offset")? != 0.0 || *found.get_or_insert(extent) != extent {
            return None;
        }
    }
    found
}

#[cfg(test)]
mod tests;
