// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal corner reliefs and flat patterns stated from the records their
//! properties stored.

use cadmpeg_ir::design::ops::sheet_metal::{
    BendAllowance, CornerRelief, CornerReliefCentre, SheetMetal, SheetMetalKind,
};

use crate::design::corner_relief::{ReadCut, ReliefForm};
use crate::design::unfold::ReadFlat;

use super::{Dimension, FeatureOperation, LossNote, NativeOption, NativeOptions, Stating};

pub(super) fn corner_relief(
    read: &ReadCut,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    if stating.is_driven("Size") {
        stating.note(&["expression of the relief size"], losses);
    }
    let measure = Some(Dimension::Literal(read.measure));
    let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
        allowance: Some(BendAllowance::KFactor(stating.dimension(
            "kfactor",
            read.k_factor,
            read.k_factor.get(),
        ))),
        native_options: NativeOptions::from([(
            cadmpeg_ir::codec_name!("fcstd:Size"),
            NativeOption::Length(stating.dimension("Size", read.size.into(), read.size.get())),
        )]),
        ..SheetMetal::new(SheetMetalKind::CornerRelief {
            corners: vec![read
                .edges
                .each_ref()
                .map(|edge| stating.ordered_selection(edge))],
            relief: match read.form {
                ReliefForm::Round => CornerRelief::Round { diameter: measure },
                ReliefForm::Square => CornerRelief::Square { width: measure },
            },
            centre: CornerReliefCentre::BendCentreLines,
        })
    }));
    (operation, false)
}

pub(super) fn flat_pattern(
    read: &ReadFlat,
    stating: &Stating<'_>,
    losses: &mut Vec<LossNote>,
) -> (FeatureOperation, bool) {
    if read.sketches {
        stating.note(&["sketch of the flat pattern"], losses);
    }
    let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
        allowance: Some(BendAllowance::KFactor(stating.dimension(
            "KFactor",
            read.k_factor,
            read.k_factor.get(),
        ))),
        ..SheetMetal::new(SheetMetalKind::FlatPattern {
            fixed: Some(stating.ordered_selection(&read.face)),
        })
    }));
    (operation, false)
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::{Codec, DecodeOptions};

    use crate::test_support::test_archive::archive;
    use crate::FcstdCodec;

    #[test]
    fn unfold_with_kfactor_above_one_keeps_native_option_and_charges_loss() {
        let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="2">
 <Object type="Part::Box" name="Box"/>
 <Object type="Part::FeaturePython" name="Unfold"/>
</Objects>
<ObjectData Count="2">
 <Object name="Box"><Properties Count="3">
  <Property name="Length" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Width" type="App::PropertyLength"><Float value="10"/></Property>
  <Property name="Height" type="App::PropertyLength"><Float value="2"/></Property>
 </Properties></Object>
 <Object name="Unfold"><Properties Count="5">
  <Property name="Proxy" type="App::PropertyPythonObject"><Python value="e30=" module="SheetMetalUnfoldCmd" class="SMUnfold"/></Property>
  <Property name="KFactorStandard" type="App::PropertyEnumeration"><Integer value="0"/></Property>
  <Property name="KFactor" type="App::PropertyFloat"><Float value="1.5"/></Property>
  <Property name="MaterialSheet" type="App::PropertyString"><String value="_manual"/></Property>
  <Property name="baseObject" type="App::PropertyLinkSub"><LinkSub value="Box" count="1"><Sub value="Face1"/></LinkSub></Property>
 </Properties></Object>
</ObjectData></Document>"#;
        let decoded = FcstdCodec
            .decode(
                &mut Cursor::new(archive(document)),
                &DecodeOptions::default(),
            )
            .expect("decode");
        let feature = decoded
            .ir()
            .design
            .features
            .iter()
            .find(|f| crate::test_support::of_object(f, "Unfold"))
            .expect("Unfold feature");
        if let FeatureOperation::SheetMetal(sheet) = &feature.definition.operation {
            assert!(
                sheet.allowance.is_none(),
                "KFactor 1.5 must not become BendAllowance::KFactor"
            );
            assert!(
                sheet
                    .native_options
                    .contains_key(&cadmpeg_ir::codec_name!("fcstd:KFactor")),
                "expected fcstd:KFactor native option"
            );
            assert!(decoded
                .report()
                .losses
                .iter()
                .any(|loss| loss.code.local_code() == "feature.operand-not-transferred"));
        }
    }
}
