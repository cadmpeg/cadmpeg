use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::pmi::{PmiDefinition, PmiDimensionKind as DimensionKind};

use crate::test_support::swift::empty_hole_pattern_nominal_fixture;
use crate::SldprtCodec;

#[test]
fn empty_hole_pattern_diameter_does_not_infer_nominal_from_suffix() {
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(empty_hole_pattern_nominal_fixture()),
            &DecodeOptions::default(),
        )
        .expect("empty hole-pattern PMI decodes");

    let native = crate::test_support::native::sldprt_native(decoded.ir());
    let history = &native.feature_histories[0].features;
    assert_eq!(history.len(), 3, "synthetic history has three features");
    let [seed, pattern_feature, hole] = history.as_slice() else {
        panic!("seed, pattern, and hole history features");
    };
    assert_eq!(pattern_feature.name, "LPattern6");
    assert!(seed.ordinal < pattern_feature.ordinal);
    assert!(pattern_feature.ordinal < hole.ordinal);
    assert_eq!(pattern_feature.properties["Seeds"], "1");
    assert_eq!(hole.name, "Hole6");
    assert_eq!(hole.properties["Profile"], "1");
    assert_eq!(hole.parameters["Diameter"], "6mm");

    let annotations = &decoded.ir().model.pmi;
    assert_eq!(
        annotations.len(),
        1,
        "diameter annotation remains projected"
    );
    let annotation = annotations.first().expect("diameter annotation");
    assert_eq!(annotation.id.as_str(), "sldprt:model:pmi#A8");
    let PmiDefinition::Dimension(dimension) = &annotation.definition else {
        panic!("diameter dimension");
    };
    assert_eq!(dimension.dimension, DimensionKind::Diameter);
    assert!(
        dimension.literal_nominal().is_none(),
        "source supplies no nominal"
    );
    assert!(matches!(
        annotation.targets.as_slice(),
        [cadmpeg_ir::references::InstanceTarget { entity, .. }] if entity.unresolved_text() == Some("FP")
    ));
    assert_eq!(
        decoded
            .report()
            .losses
            .iter()
            .filter(|loss| {
                loss.code == crate::loss::SldprtLossCode::PmiSwiftImplicitNominalUnresolved.kind()
            })
            .count(),
        1,
        "unresolved implicit nominal is reported"
    );
}
