// SPDX-License-Identifier: Apache-2.0

use crate::loss::StepLossCode;
use crate::test_support::exchange::decode_inline;

#[test]
fn a_theoretical_note_is_basic_only_where_the_source_states_no_other_tolerance() {
    use cadmpeg_ir::design::parameter::Tolerance;
    use cadmpeg_ir::pmi::{DimensionModifier, PmiDefinition};
    const PART: &str = "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1)) REPRESENTATION_CONTEXT('model','3D'));
#5=PRODUCT_DEFINITION_SHAPE('PMI shape','',#99);
#6=SHAPE_ASPECT('hole','',#5,.T.);
#10=DIMENSIONAL_SIZE(#6,'diameter');
#12=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(34.),#1) REPRESENTATION_ITEM('lower limit'));
#13=(LENGTH_MEASURE_WITH_UNIT() MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(LENGTH_MEASURE(36.),#1) REPRESENTATION_ITEM('upper limit'));
#14=DESCRIPTIVE_REPRESENTATION_ITEM('dimensional note','Theoretical');
#20=DIMENSIONAL_CHARACTERISTIC_REPRESENTATION(#10,#21);
#99=UNRESOLVED_PRODUCT();";
    let deviations = "#30=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(-0.1),#1);
#31=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.2),#1);
#32=TOLERANCE_VALUE(#30,#31);
#33=PLUS_MINUS_TOLERANCE(#32,#10);";
    let stated = DimensionModifier::TheoreticallyExact;
    let word = crate::pmi_words::native("Theoretical").map(DimensionModifier::Native);
    for (items, more, basic, modifier) in [
        ("#14", "", true, None),
        ("#14", deviations, false, Some(stated)),
        ("#12,#13,#14", "", false, word),
    ] {
        let result = decode_inline(&format!(
            "{PART}\n#21=SHAPE_DIMENSION_REPRESENTATION('',({items}),#2);\n{more}"
        ));
        let annotations = &result.ir().model.pmi;
        let dimension = annotations.iter().find_map(|row| match &row.definition {
            PmiDefinition::Dimension(dimension) => Some(dimension),
            _ => None,
        });
        let dimension = dimension.expect("dimension");
        assert_eq!(
            dimension.tolerance == Some(Tolerance::Basic),
            basic,
            "{items} {more}"
        );
        let modifiers = modifier.into_iter().collect();
        assert_eq!(dimension.modifiers, modifiers, "{items} {more}");
    }
}

#[test]
fn a_datum_modifier_with_a_value_that_it_cannot_have_is_charged() {
    use cadmpeg_ir::pmi::modifiers::DatumModifier;
    use cadmpeg_ir::pmi::PmiDefinition;
    let length = |value: f64| cadmpeg_ir::scalar::PositiveLength::new(value).expect("positive");
    let vendor = crate::pmi_words::native("VENDOR").expect("a name");
    for (word, value, expected, charged) in [
        (
            "SPHERICAL",
            "LENGTH_MEASURE(0.2),#1",
            vec![DatumModifier::Spherical {
                diameter: length(0.2),
            }],
            false,
        ),
        ("SPHERICAL", "LENGTH_MEASURE(-0.2),#1", Vec::new(), true),
        ("PROJECTED", "PLANE_ANGLE_MEASURE(0.2),#3", Vec::new(), true),
        (
            "VENDOR",
            "LENGTH_MEASURE(0.2),#1",
            vec![DatumModifier::Native(vendor)],
            true,
        ),
    ] {
        let result = decode_inline(&format!(
            "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#3=(NAMED_UNIT(*) PLANE_ANGLE_UNIT() SI_UNIT($,.RADIAN.));
#2=(GEOMETRIC_REPRESENTATION_CONTEXT(3) GLOBAL_UNIT_ASSIGNED_CONTEXT((#1,#3)) REPRESENTATION_CONTEXT('model','3D'));
#5=PRODUCT_DEFINITION_SHAPE('PMI shape','',#99);
#7=DATUM('datum','',#5,.F.,'A');
#8=DATUM_SYSTEM('system','',#5,.F.,(#20));
#20=DATUM_REFERENCE_COMPARTMENT('','',#5,.F.,#7,(#22));
#22=DATUM_REFERENCE_MODIFIER_WITH_VALUE(.{word}.,#23);
#23=MEASURE_WITH_UNIT({value});
#99=UNRESOLVED_PRODUCT();"
        ));
        let annotations = &result.ir().model.pmi;
        let references = annotations.iter().find_map(|row| match &row.definition {
            PmiDefinition::DatumSystem { references } => Some(references),
            _ => None,
        });
        let references = references.expect("system");
        assert_eq!(references[0].modifiers, expected, "{word} {value}");
        let code = StepLossCode::PmiDatumModifierUnread.kind();
        let losses = &result.report().losses;
        assert_eq!(
            losses.iter().any(|loss| loss.code == code),
            charged,
            "{word} {value}"
        );
    }
}
