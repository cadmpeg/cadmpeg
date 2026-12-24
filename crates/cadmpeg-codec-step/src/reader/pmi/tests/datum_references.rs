// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::pmi::modifiers::ToleranceModifier;
use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition};

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_inline;

fn definition<'a>(pmi: &'a [PmiAnnotation], id: &PmiId) -> &'a PmiDefinition {
    let annotation = pmi.iter().find(|annotation| &annotation.id == id);
    &annotation.expect("referenced annotation").definition
}

/// The datum letters, precedences and modifier counts of the tolerance `name`.
fn frame<'a>(pmi: &'a [PmiAnnotation], name: &str) -> Vec<(&'a str, u32, usize)> {
    let tolerance = pmi
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some(name))
        .expect("named tolerance");
    let PmiDefinition::GeometricTolerance { datum_system, .. } = &tolerance.definition else {
        panic!("a tolerance");
    };
    let Some(system) = datum_system else {
        return Vec::new();
    };
    let PmiDefinition::DatumSystem { references } = definition(pmi, system) else {
        panic!("a datum system");
    };
    references
        .iter()
        .map(|reference| {
            let PmiDefinition::Datum {
                identification: Some(letter),
            } = definition(pmi, &reference.datum)
            else {
                panic!("a datum with a letter");
            };
            (
                letter.as_str(),
                reference.precedence.get(),
                reference.modifiers.len(),
            )
        })
        .collect()
}

#[test]
fn a_tolerance_that_lists_datum_references_has_their_datum_system_and_its_condition() {
    use cadmpeg_ir::topology::Unstated;

    let result = decode_inline(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#5=PRODUCT_DEFINITION_SHAPE('PMI shape','',#99);
#6=SHAPE_ASPECT('face','',#5,.T.);
#7=DATUM('',$,#5,.F.,'A');
#8=DATUM('',$,#5,.F.,'B');
#9=DATUM('',$,#5,.F.,'C');
#10=COMMON_DATUM('',$,#5,.F.,'B-C');
#11=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(1.5),#1) REPRESENTATION_ITEM(''));
#12=SHAPE_ASPECT_RELATIONSHIP('','',#10,#8);
#13=SHAPE_ASPECT_RELATIONSHIP('','',#10,#9);
#20=DATUM_REFERENCE(1,#7);
#21=REFERENCED_MODIFIED_DATUM(2,#8,.MAXIMUM_MATERIAL_CONDITION.);
#22=REFERENCED_MODIFIED_DATUM(3,#9,.REGARDLESS_OF_FEATURE_SIZE.);
#23=DATUM_REFERENCE(2,#10);
#24=DATUM_REFERENCE(2,#6);
#25=DATUM_REFERENCE(1,#8);
#30=(GEOMETRIC_TOLERANCE('three','',#11,#6) GEOMETRIC_TOLERANCE_WITH_DATUM_REFERENCE((#22,#21,#20)) MODIFIED_GEOMETRIC_TOLERANCE(.LEAST_MATERIAL_CONDITION.) POSITION_TOLERANCE());
#31=PERPENDICULARITY_TOLERANCE('common','',#11,#6,(#20,#23));
#32=PERPENDICULARITY_TOLERANCE('no datum','',#11,#6,(#20,#24));
#33=PERPENDICULARITY_TOLERANCE('one precedence','',#11,#6,(#20,#25));
#99=UNRESOLVED_PRODUCT();",
    );
    let pmi = &result.ir().model.pmi;
    let modifiers = pmi
        .iter()
        .filter_map(|annotation| match &annotation.definition {
            PmiDefinition::GeometricTolerance { modifiers, .. } => Some(modifiers.as_slice()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        modifiers,
        [
            &[ToleranceModifier::LeastMaterialRequirement][..],
            &[],
            &[],
            &[]
        ]
    );
    assert_eq!(frame(pmi, "three"), [("A", 1, 0), ("B", 2, 1), ("C", 3, 0)]);
    assert_eq!(
        frame(pmi, "common"),
        [("A", 1, 0), ("B", 2, 0), ("C", 2, 0)]
    );
    assert_eq!(frame(pmi, "no datum"), []);
    assert_eq!(frame(pmi, "one precedence"), []);
    let marked: Vec<_> = pmi
        .iter()
        .filter(|annotation| annotation.unstated == Some(Unstated::Members))
        .filter_map(|annotation| annotation.name.as_deref())
        .collect();
    assert_eq!(marked, ["no datum", "one precedence"]);
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| loss.code == StepLossCode::PmiDatumSystemUnresolved.kind())
            .count(),
        2
    );
}
