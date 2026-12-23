// SPDX-License-Identifier: Apache-2.0

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::sheet_metal::{SheetMetal, SheetMetalKind};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::report::loss::LossNote;

use super::break_corner;
use crate::loss::SldprtLossCode;
use crate::records::{self, FeatureHistory};

/// The class of a body's sheet-metal record.
const BODY_CLASS: &str = "moSheetMetal_c";
/// The class of a flat pattern's flattened bend.
const FLATTEN_CLASS: &str = "moUiBend_c";
/// The class of a base flange.
const BASE_FLANGE_CLASS: &str = "moSMBaseFlange_c";
/// The source kind name of a break corner.
const BREAK_CORNER_KIND: &str = "break_corner";
/// The type token of a base flange that the source adds to an existing sheet.
const TAB_TOKEN: &str = "Tab";

/// The classes of a flat pattern: a body's and the template's.
const FLAT_PATTERN_CLASSES: [&str; 2] = ["moFlatPattern_c", "moTemplateFlatPattern_c"];

/// The source kind name of a sheet-metal class whose operands no stored file settles.
fn class_kind(class: &str) -> Option<&'static str> {
    Some(match class {
        BODY_CLASS | "moTemplateSheetMetal_c" => "sheet_metal",
        FLATTEN_CLASS => "flatten_bend",
        "moSMBaseFlange_c" => "base_flange",
        "moEdgeFlange_c" => "edge_flange",
        "moSMMiteredFlange_c" => "miter_flange",
        "moTemplateFlatPattern_c" => "flat_pattern",
        "moOneBend_c" => "bend",
        "moSketchBend_c" => "sketched_bend",
        "moSM3dBend_c" => "sketched_bend_3d",
        "moUnFold_c" => "unfold",
        "moFold_c" => "fold",
        "moHem_c" => "hem",
        break_corner::CLASS => BREAK_CORNER_KIND,
        "moCornerFeat_c" => "corner",
        "moCornerRelief_c" => "corner_relief",
        "moWeldCornerFeat_c" => "welded_corner",
        "moSolidToSheetMetal_c" | "moCompSheetmetalFeat_c" => "convert",
        "moFormToolInstance_c" => "form_tool",
        _ => return None,
    })
}

/// The part of a flattened bend's type token before the bend's name.
fn flatten_prefix(kind: &str) -> Option<&str> {
    kind.find('<').map(|at| &kind[..at])
}

/// The source kind name of `record`, a sheet-metal record of `history`. A record whose class is
/// unbound takes the kind of a classed record of the same history: a body record shares the type
/// token of a `moSheetMetal_c` record, a flat pattern the type token that only
/// `moFlatPattern_c` and `moTemplateFlatPattern_c` records of the history bear, a flattened bend the token prefix of a `moUiBend_c`
/// record, and a record of the type token `Tab` in a history with a `moSMBaseFlange_c` record is
/// a base flange added to an existing sheet.
fn kind_of(record: &records::Feature, history: &[records::Feature]) -> Option<&'static str> {
    if let Some(class) = record.input_class.as_deref() {
        return class_kind(class);
    }
    let classed = |class: &'static str| {
        history
            .iter()
            .filter(move |other| other.input_class.as_deref() == Some(class))
    };
    if classed(BODY_CLASS).any(|other| other.kind == record.kind) {
        return Some("sheet_metal");
    }
    let mut same_token = history
        .iter()
        .filter(|other| other.kind == record.kind)
        .filter_map(|other| other.input_class.as_deref())
        .peekable();
    if same_token.peek().is_some() && same_token.all(|class| FLAT_PATTERN_CLASSES.contains(&class))
    {
        return Some("flat_pattern");
    }
    if record.kind == TAB_TOKEN && classed(BASE_FLANGE_CLASS).next().is_some() {
        return Some("base_flange");
    }
    let prefix = flatten_prefix(&record.kind)?;
    classed(FLATTEN_CLASS)
        .any(|other| flatten_prefix(&other.kind) == Some(prefix))
        .then_some("flatten_bend")
}

pub(super) fn is_flat_record(record: &records::Feature, history: &[records::Feature]) -> bool {
    record
        .input_class
        .as_deref()
        .is_some_and(|class| FLAT_PATTERN_CLASSES.contains(&class))
        || (record.input_class.is_none() && kind_of(record, history) == Some("flat_pattern"))
}

/// States each sheet-metal feature that keeps its native operation as a sheet-metal operation of
/// its source kind (`SheetMetalKind::Native`), with its native values. `corners_unproven` states
/// what each break corner lacks.
pub(super) fn project(
    features: &mut [Feature],
    histories: &[FeatureHistory],
    corners_unproven: &BTreeMap<FeatureId, &'static str>,
    losses: &mut Vec<LossNote>,
) {
    let mut stated = Vec::new();
    for history in histories {
        for record in &history.features {
            let Some(kind) = kind_of(record, &history.features) else {
                continue;
            };
            let mut matching = features.iter_mut().filter(|feature| {
                feature.native_ref.as_ref().map(Identity::as_str) == Some(record.id.as_str())
            });
            let Some(feature) = matching.next() else {
                continue;
            };
            if matching.next().is_some() {
                continue;
            }
            if state(&mut feature.definition.operation, kind) {
                if kind == BREAK_CORNER_KIND {
                    let reason = corners_unproven
                        .get(&feature.id)
                        .copied()
                        .unwrap_or("its record is not read");
                    losses.push(SldprtLossCode::DesignSheetBreakCornerUnproven.note(format!(
                        "{}: the break corner keeps its source kind and its native values, as \
                         {reason}",
                        feature.id.as_str()
                    )));
                } else {
                    stated.push(feature.id.as_str().to_owned());
                }
            }
        }
    }
    if !stated.is_empty() {
        losses.push(SldprtLossCode::DesignSheetKindNative.note(format!(
            "{} sheet-metal features state their source kind, as no stored file settles their \
             operands and the shape they make; their native values are kept: {}",
            stated.len(),
            stated.join(", ")
        )));
    }
}

fn state(operation: &mut FeatureOperation, kind: &str) -> bool {
    let FeatureOperation::Native {
        native_options,
        source_settings,
        marker: None,
        ..
    } = operation
    else {
        return false;
    };
    let Some(kind) = NonBlankString::new(format!("sldprt:{kind}")) else {
        return false;
    };
    *operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
        kind: SheetMetalKind::Native(kind),
        native_options: std::mem::take(native_options),
        source_settings: std::mem::take(source_settings),
    }));
    true
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{kind_of, state};
    use crate::records::{Feature as Record, FeatureHistory};
    use cadmpeg_ir::design::feature::FeatureOperation;
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;

    fn record(id: u32, kind: &str, class: Option<&str>) -> Record {
        Record {
            id: format!("sldprt:history:feature#{id}"),
            parent: "history".into(),
            xml_tag: "Feature".into(),
            tree_parent: None,
            source_id: None,
            ordinal: id,
            name: format!("Name{id}"),
            kind: kind.into(),
            input_class: class.map(str::to_owned),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }
    }

    fn history(features: Vec<Record>) -> FeatureHistory {
        FeatureHistory {
            id: "history".into(),
            part_name: None,
            properties: BTreeMap::new(),
            content: Vec::new(),
            configurations: Vec::new(),
            features,
        }
    }

    #[test]
    fn a_classless_record_takes_the_kind_of_a_classed_sibling() {
        let history = history(vec![
            record(1, "Localized", Some("moSheetMetal_c")),
            record(2, "Localized", None),
            record(3, "Flatten-<Bend1>", Some("moUiBend_c")),
            record(4, "Flatten-<Bend2>", None),
            record(5, "Other", None),
            record(6, "Base-Flange", Some("moSMBaseFlange_c")),
            record(7, "Boss", Some("moExtrusion_c")),
            record(8, "Tab", None),
        ]);
        let kinds = history
            .features
            .iter()
            .map(|record| kind_of(record, &history.features))
            .collect::<Vec<_>>();
        assert_eq!(
            kinds,
            [
                Some("sheet_metal"),
                Some("sheet_metal"),
                Some("flatten_bend"),
                Some("flatten_bend"),
                None,
                Some("base_flange"),
                None,
                Some("base_flange"),
            ]
        );
        let alone = super::FeatureHistory {
            features: vec![record(1, "Tab", None)],
            ..history
        };
        assert_eq!(kind_of(&alone.features[0], &alone.features), None);
    }

    #[test]
    fn a_classless_record_is_a_flat_pattern_where_only_flat_pattern_classes_bear_its_token() {
        let kinds = |classes: &[&str]| {
            let mut features = vec![record(1, "Localized", None)];
            features.extend(
                (2_u32..)
                    .zip(classes)
                    .map(|(id, class)| record(id, "Localized", Some(class))),
            );
            let history = history(features);
            kind_of(&history.features[0], &history.features)
        };
        let flat = Some("flat_pattern");
        assert_eq!(kinds(&["moFlatPattern_c", "moTemplateFlatPattern_c"]), flat);
        assert_eq!(kinds(&["moTemplateFlatPattern_c"]), flat);
        assert_eq!(kinds(&["moFlatPattern_c", "moRefPlane_c"]), None);
        assert_eq!(kinds(&[]), None);
    }

    #[test]
    fn a_native_operation_becomes_a_sheet_metal_operation_of_its_source_kind() {
        let options = [(
            cadmpeg_ir::codec_name!("sldprt:D1"),
            cadmpeg_ir::design::options::NativeOption::Bool(
                cadmpeg_ir::design::dimension::Dimension::Literal(true),
            ),
        )]
        .into_iter()
        .collect::<cadmpeg_ir::design::options::NativeOptions>();
        let mut operation = FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("sldprt:Edge-Flange"),
            marker: None,
            native_options: options.clone(),
            source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
        };
        assert!(state(&mut operation, "edge_flange"));
        let FeatureOperation::SheetMetal(sheet) = &operation else {
            panic!("sheet metal: {operation:?}")
        };
        assert!(
            matches!(&sheet.kind, SheetMetalKind::Native(kind) if kind.as_str() == "sldprt:edge_flange")
        );
        assert_eq!(sheet.native_options, options);
        assert!(!state(&mut operation, "edge_flange"));
    }
}
