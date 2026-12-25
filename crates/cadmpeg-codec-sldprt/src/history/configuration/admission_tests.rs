// SPDX-License-Identifier: Apache-2.0

use crate::history::tests::feature_input_lane;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;

fn read_configuration(
    name: &str,
    ordinal: u32,
) -> crate::design_read::configurations::Configuration {
    crate::design_read::configurations::Configuration {
        id: cadmpeg_ir::design::ids::ConfigurationId::mint(format!(
            "test:model:configuration#{name}"
        ))
        .unwrap(),
        ordinal,
        active: false,
        source_index: Some(ordinal),
        name: Some(name.to_owned()),
        material: None,
        properties: std::collections::BTreeMap::default(),
        bodies: None,
        native_ref: None,
    }
}

#[test]
fn configuration_projection_cap_leaves_later_configurations_empty() -> Result<(), CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())?;
    let mut feature = crate::history::tests::feature("feature", None, 0);
    feature
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("Length"), "12mm".into());
    let histories = [crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: std::collections::BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature],
    }];
    let lanes = [
        feature_input_lane("lane", Some("0")),
        feature_input_lane("lane-1", Some("1")),
    ];
    let configurations = [
        read_configuration("first", 0),
        read_configuration("second", 1),
    ];
    let parameters = super::project_parameters(&ctx, &histories)?;
    let sources = super::ConfigurationSources {
        configurations: &configurations,
        histories: &histories,
        lanes: &lanes,
        pmi_dimensions: &[],
        part: crate::history::configuration::PartStatement::default(),
        nodes: &[],
        walked_starts: &crate::resolved_features::extrusion_start::WalkedStartTags::default(),
    };

    let uncapped = super::project_configuration_design_states_within(
        &ctx,
        &parameters,
        sources,
        super::CONFIGURATION_PROJECTION_WORK,
    )?;
    assert_eq!(uncapped.unprojected, 0);
    assert!(configurations
        .iter()
        .all(|configuration| uncapped.values[&configuration.id].len() == 1));

    let one_pass = super::configuration_history_units(&histories).unwrap();
    let projection =
        super::project_configuration_design_states_within(&ctx, &parameters, sources, one_pass)?;
    assert_eq!(projection.unprojected, 1);
    assert_eq!(
        projection.values[&configurations[0].id],
        uncapped.values[&configurations[0].id]
    );
    assert!(!projection.values.contains_key(&configurations[1].id));
    let loss = super::configuration_projection_capped_loss(
        projection.unprojected,
        super::CONFIGURATION_PROJECTION_WORK,
    );
    assert_eq!(
        loss.code,
        crate::loss::SldprtLossCode::ConfigProjectionWorkCapped.kind()
    );
    assert_eq!(
        loss.message,
        "1 configuration(s) were left without lane parameter values and datum readings \
         because the configuration pass exceeded the local work cap \
         CONFIGURATION_PROJECTION_WORK (67108864)."
    );
    Ok(())
}

#[test]
fn configuration_projection_work_scales_with_rows_above_the_floor() {
    use super::{
        projection_work_limit, CONFIGURATION_PROJECTION_WORK, CONFIGURATION_PROJECTION_WORK_PER_ROW,
    };
    let past_floor = CONFIGURATION_PROJECTION_WORK / CONFIGURATION_PROJECTION_WORK_PER_ROW * 4;
    assert_eq!(
        projection_work_limit(Some(10)),
        CONFIGURATION_PROJECTION_WORK
    );
    assert_eq!(
        projection_work_limit(Some(past_floor)),
        past_floor * CONFIGURATION_PROJECTION_WORK_PER_ROW
    );
    assert_eq!(
        projection_work_limit(Some(usize::MAX)),
        CONFIGURATION_PROJECTION_WORK
    );
    assert_eq!(projection_work_limit(None), CONFIGURATION_PROJECTION_WORK);
}
