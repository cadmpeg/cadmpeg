//! Native lane validation findings.

use crate::resolved_features::assembly::is_supplemental_config_lane;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::native::NativeToken;
use cadmpeg_ir::report::{
    check::{Check, Finding},
    Severity,
};
use std::collections::HashSet;

pub(crate) fn validate_native(
    ctx: &DecodeContext<'_>,
    token: NativeToken,
    ir: &cadmpeg_ir::CadIr,
) -> Result<Vec<Finding>, CodecError> {
    let Some(namespace) = ir.native.own(token) else {
        return Ok(Vec::new());
    };
    let native = match crate::native::SldprtNative::load_with_context(
        ctx,
        namespace,
        ir.tolerances.linear,
    ) {
        Ok(native) => native,
        Err(error) => {
            return Ok(vec![error.into_finding(
                cadmpeg_ir::rule_name!("sldprt/validate.invalid-solidworks-native-namespace"),
                "invalid SolidWorks native namespace",
            )?]);
        }
    };
    let mut findings = Vec::new();
    for history in &native.feature_histories {
        if let Err(error) = crate::history::validate_feature_graph(&history.features) {
            findings.push(Finding {
                entity: Some(history.id.clone()),
                ..Finding::new(
                    Check::NativeLinks,
                    cadmpeg_ir::rule_name!("sldprt/validate.feature-history-graph"),
                    Severity::Error,
                    error.to_string(),
                )
            });
        }
        if !history.content.is_empty() {
            let configurations = history
                .configurations
                .iter()
                .map(|configuration| configuration.id.as_str())
                .collect::<HashSet<_>>();
            let root_features = history
                .features
                .iter()
                .filter(|feature| feature.tree_parent.is_none())
                .map(|feature| feature.id.as_str())
                .collect::<HashSet<_>>();
            let all_features = history
                .features
                .iter()
                .map(|feature| feature.id.as_str())
                .collect::<HashSet<_>>();
            let mut seen_configurations = HashSet::new();
            let mut seen_features = HashSet::new();
            for item in &history.content {
                let error = match item {
                    crate::records::HistoryContent::Configuration(id) => {
                        if !configurations.contains(id.as_str()) {
                            Some((
                                format!(
                                    "SolidWorks history root references missing configuration {id}"
                                ),
                                None,
                            ))
                        } else if !seen_configurations.insert(id.as_str()) {
                            Some((
                                format!("SolidWorks history root repeats configuration {id}"),
                                Some(id),
                            ))
                        } else {
                            None
                        }
                    }
                    crate::records::HistoryContent::Feature(id) => {
                        if !all_features.contains(id.as_str()) {
                            Some((
                                format!("SolidWorks history root references missing feature {id}"),
                                None,
                            ))
                        } else if !root_features.contains(id.as_str()) {
                            Some((
                                format!("SolidWorks history root references nested feature {id}"),
                                Some(id),
                            ))
                        } else if !seen_features.insert(id.as_str()) {
                            Some((
                                format!("SolidWorks history root repeats feature {id}"),
                                Some(id),
                            ))
                        } else {
                            None
                        }
                    }
                    crate::records::HistoryContent::Text(_)
                    | crate::records::HistoryContent::Element(_) => None,
                };
                if let Some((message, related)) = error {
                    findings.push(Finding {
                        related: related
                            .filter(|id| *id != &history.id)
                            .cloned()
                            .into_iter()
                            .collect(),
                        entity: Some(history.id.clone()),
                        ..Finding::new(
                            Check::NativeLinks,
                            cadmpeg_ir::rule_name!("sldprt/validate.history-content"),
                            Severity::Error,
                            message,
                        )
                    });
                }
            }
            for missing in history
                .configurations
                .iter()
                .map(|configuration| configuration.id.as_str())
                .filter(|id| seen_configurations.insert(*id))
            {
                findings.push(Finding {
                    related: (missing != history.id.as_str())
                        .then(|| missing.to_owned())
                        .into_iter()
                        .collect(),
                    entity: Some(history.id.clone()),
                    ..Finding::new(
                        Check::NativeLinks,
                        cadmpeg_ir::rule_name!(
                            "sldprt/validate.solidworks-history-root-omits-configuration"
                        ),
                        Severity::Error,
                        format!("SolidWorks history root omits configuration {missing}"),
                    )
                });
            }
            for missing in history
                .features
                .iter()
                .filter(|feature| feature.tree_parent.is_none())
                .map(|feature| feature.id.as_str())
                .filter(|id| seen_features.insert(*id))
            {
                findings.push(Finding {
                    related: (missing != history.id.as_str())
                        .then(|| missing.to_owned())
                        .into_iter()
                        .collect(),
                    entity: Some(history.id.clone()),
                    ..Finding::new(
                        Check::NativeLinks,
                        cadmpeg_ir::rule_name!(
                            "sldprt/validate.solidworks-history-root-omits-feature"
                        ),
                        Severity::Error,
                        format!("SolidWorks history root omits feature {missing}"),
                    )
                });
            }
        }
    }
    let history_lanes = native
        .feature_input_lanes
        .iter()
        .filter(|lane| !is_supplemental_config_lane(lane))
        .collect::<Vec<_>>();
    let expected_classes = crate::resolved_features::classes::history_classes(
        &native.feature_histories,
        &history_lanes,
    );
    let features = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .collect::<Vec<_>>();
    if features.len() != expected_classes.classes.len() {
        findings.push(Finding::new(
            Check::NativeLinks,
            cadmpeg_ir::rule_name!("sldprt/validate.solidworks-history-feature-class-does-not"),
            Severity::Error,
            "SolidWorks history feature count does not match its feature-input index".into(),
        ));
    }
    for (feature, expected_class) in features.into_iter().zip(expected_classes.classes) {
        if feature.input_class.as_deref() != expected_class {
            findings.push(Finding {
                entity: Some(feature.id.clone()),
                ..Finding::new(
                    Check::NativeLinks,
                    cadmpeg_ir::rule_name!(
                        "sldprt/validate.solidworks-history-feature-class-does-not"
                    ),
                    Severity::Error,
                    "SolidWorks history feature class does not match its feature-input index"
                        .into(),
                )
            });
        }
    }
    for (lane, expected_lane) in
        crate::native::lanes::expected_lanes(ctx, &native, ir.tolerances.linear)?
    {
        if lane.sketch_entities.len() != expected_lane.sketch_entities.len() {
            findings.push(Finding {
                entity: Some(lane.id.clone()),
                ..Finding::new(
                    Check::NativeLinks,
                    cadmpeg_ir::rule_name!(
                        "sldprt/validate.solidworks-sketch-input-marker-inconsistent-feature"
                    ),
                    Severity::Error,
                    "SolidWorks sketch-input marker count does not match its feature-input lane"
                        .into(),
                )
            });
        }
        for (entity, expected_entity) in lane
            .sketch_entities
            .iter()
            .zip(&expected_lane.sketch_entities)
        {
            if entity.feature_ref != expected_entity.feature_ref {
                findings.push(Finding {
                    entity: Some(entity.id().to_owned()),
                    ..Finding::new(
                        Check::NativeLinks,
                        cadmpeg_ir::rule_name!(
                            "sldprt/validate.solidworks-sketch-input-marker-inconsistent-feature"
                        ),
                        Severity::Error,
                        "SolidWorks sketch-input marker has inconsistent feature ownership".into(),
                    )
                });
            }
            if entity.links != expected_entity.links {
                findings.push(Finding {
                    entity: Some(entity.id().to_owned()),
                    ..Finding::new(
                        Check::NativeLinks,
                        cadmpeg_ir::rule_name!(
                            "sldprt/validate.solidworks-sketch-input-marker-inconsistent-local"
                        ),
                        Severity::Error,
                        "SolidWorks sketch-input marker has inconsistent local links".into(),
                    )
                });
            }
        }
    }

    Ok(findings)
}

#[cfg(test)]
mod tests;
