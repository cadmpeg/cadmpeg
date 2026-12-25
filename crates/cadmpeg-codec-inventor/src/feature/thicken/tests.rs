// SPDX-License-Identifier: Apache-2.0

mod controls;

use super::*;
use crate::design::ParameterValue;
use crate::feature::operation::Operation;
use crate::test_support::property_by_reference;

struct Operands {
    source: PmDcFeature,
    properties: Vec<PmDcFeatureProperty>,
    parameters: Vec<crate::design::PmDcParameter>,
    values: Vec<(String, ParameterValue)>,
    dimensions: Vec<super::super::revolve::Dimension>,
}

impl Operands {
    fn new() -> Self {
        use cadmpeg_ir::codec::{Codec, DecodeOptions};
        let bytes = crate::test_support::thicken::offset_fixture();
        let ir = crate::InventorCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .expect("synthetic operands")
            .into_parts()
            .0;
        let native = ir
            .native
            .namespace_any("inventor")
            .expect("Inventor namespace");
        let mut sources: Vec<PmDcFeature> = native.arena_as("pm_dc_features").expect("sources");
        Self {
            source: sources.pop().expect("one source"),
            properties: native
                .arena_as("pm_dc_feature_properties")
                .expect("properties"),
            parameters: native.arena_as("pm_dc_parameters").expect("parameters"),
            dimensions: native
                .arena_as("pm_dc_feature_dimensions")
                .expect("dimensions"),
            values: ir
                .design
                .parameters
                .iter()
                .filter_map(|parameter| {
                    let cadmpeg_ir::design::parameter::ParameterValue::Number(number) =
                        parameter.value.as_ref()?
                    else {
                        return None;
                    };
                    let value = match parameter.kind.as_ref()? {
                        cadmpeg_ir::design::units::ValueKind::Quantity(quantity)
                            if *quantity == cadmpeg_ir::design::units::Quantity::LENGTH =>
                        {
                            ParameterValue::Length(Length::new(number.get())?)
                        }
                        cadmpeg_ir::design::units::ValueKind::Quantity(quantity)
                            if *quantity == cadmpeg_ir::design::units::Quantity::REAL =>
                        {
                            ParameterValue::Real(*number)
                        }
                        _ => return None,
                    };
                    Some((parameter.native_ref.as_ref()?.as_str().to_owned(), value))
                })
                .collect(),
        }
    }

    /// The distance of the offset read from the record.
    fn operation(&self) -> Result<f64, NativeReason> {
        self.raw_operation().map(|operation| match operation {
            Operation::OffsetFaces { distance, .. } => distance.get(),
            _ => panic!("offset operation"),
        })
    }

    fn raw_operation(&self) -> Result<Operation, NativeReason> {
        operation(
            &self.source,
            property_by_reference(&self.properties),
            |reference| {
                let raw = self
                    .parameters
                    .iter()
                    .find(|p| Some(p.identity.record_ordinal) == reference.record_ordinal())?;
                let value = &self
                    .values
                    .iter()
                    .find(|(native, _)| *native == raw.id())?
                    .1;
                Some((raw, value))
            },
            |reference| {
                self.dimensions
                    .iter()
                    .find(|p| Some(p.identity.record_ordinal) == reference.record_ordinal())
            },
            |ordinal| {
                self.properties
                    .iter()
                    .find(|p| p.identity.record_ordinal == ordinal)
                    .map(|p| p.identity.type_id.as_str())
            },
        )
    }

    fn change_slot(&mut self, slot: usize, change: impl FnOnce(&mut PmDcFeaturePropertyKind)) {
        let ordinal = self.source.properties.references()[slot]
            .record_ordinal()
            .expect("slot ordinal");
        let mut property = self
            .properties
            .iter()
            .find(|p| p.identity.record_ordinal == ordinal)
            .expect("slot property")
            .clone();
        let ordinal = self
            .properties
            .iter()
            .map(|p| p.identity.record_ordinal)
            .max()
            .expect("properties")
            + 1;
        property.identity.record_ordinal = ordinal;
        property.edit(|p| change(&mut p.kind));
        self.properties.push(property);
        self.set_slot(slot, PmDcReference::from_packed(ordinal + 1));
    }

    fn set_slot(&mut self, slot: usize, reference: PmDcReference) {
        let mut refs = self.source.properties.references().to_vec();
        refs[slot] = reference;
        self.source.edit(|p| {
            p.properties = crate::pmdc::PmDcReferenceList::new(
                2,
                Some(crate::pmdc::PmDcListMetadata::U32([18, 0])),
                refs,
            )
            .expect("property vector");
        });
    }
}

#[test]
fn offset_uses_the_matching_positive_dimension_parameter() {
    let fixture = Operands::new();
    assert_eq!(fixture.operation(), Ok(4.0));
    for value in [-0.4, 0.0] {
        let mut fixture = Operands::new();
        let parameter = fixture.dimensions[0].parameter;
        let raw = fixture
            .parameters
            .iter_mut()
            .find(|p| Some(p.identity.record_ordinal) == parameter.record_ordinal())
            .expect("dimension parameter");
        raw.edit(|p| p.model_value = cadmpeg_ir::scalar::FiniteReal::new(value).expect("scalar"));
        let id = raw.id();
        fixture
            .values
            .iter_mut()
            .find(|(native, _)| *native == id)
            .expect("dimension")
            .1 = ParameterValue::Length(Length::new(value * 10.0).expect("length"));
        assert_eq!(fixture.operation(), Err(NativeReason::Slot(9)));
    }
    let mut fixture = Operands::new();
    fixture.dimensions[0].edit(|d| d.parameter = fixture.source.properties.references()[6]);
    assert_eq!(fixture.operation(), Err(NativeReason::Slot(9)));
}
