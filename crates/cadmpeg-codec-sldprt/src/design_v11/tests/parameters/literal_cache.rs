// SPDX-License-Identifier: Apache-2.0
//! Literal dimension caches and equation cache losses.

use super::*;

/// An angle dimension whose text is a literal in degrees and whose bound
/// scalar stores the angle caches the stored value, which differs from the
/// literal's exact conversion in its last digits, and a CADIR write carries
/// the record's value.
#[test]
fn a_literal_dimension_caches_the_value_its_bound_scalar_stores() {
    use crate::design_read::parameters::ParameterValue as Stored;
    use crate::records::ArchiveParameterClass;
    use cadmpeg_ir::design::parameter::ParameterValue;
    use cadmpeg_ir::scalar::Angle;

    let stored = 0.785_398_163_397_446_7;
    assert_ne!(stored, 45f64.to_radians());
    let (ir, parameters, _) = parameters_with_readings(
        r#"<Keywords Name="Bracket">
            <Feature Name="Chamfer" Type="Chamfer" id="7">
                <Dimension Name="D1">45°</Dimension>
            </Feature>
        </Keywords>"#
            .as_bytes(),
        &[(
            "Chamfer",
            "D1",
            Stored::Angle(Angle::new(stored).unwrap()),
            Some("scalar-angle"),
        )],
        &[("scalar-angle", ArchiveParameterClass::Angle)],
        None,
    );
    let owner = feature_named(&ir, "Chamfer").id.clone();
    let design = parameters
        .iter()
        .find(|parameter| {
            parameter.owner
                == Some(cadmpeg_ir::design::parameter::ParameterOwner::Feature(
                    owner.clone(),
                ))
        })
        .unwrap()
        .clone();
    assert!(
        matches!(&design.value, Some(ParameterValue::Number(value)) if value.get() == stored),
        "{design:#?}"
    );
}

#[test]
fn equation_loss_distinguishes_refused_cache_from_no_cache() {
    use super::super::super::parameters::{Decoded, Entries, Readings};
    let ir = part_with_history(
        br#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="7"><Dimension Name="Width">4mm</Dimension><Dimension Name="Cached">Width * 2</Dimension><Dimension Name="Uncached">Width * 3</Dimension></Feature></Keywords>"#,
        &[],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let read = parameter_readings(&native);
    let cached = read
        .iter()
        .find(|parameter| parameter.name == "Cached")
        .unwrap()
        .id
        .clone();
    let uncached = read
        .iter()
        .find(|parameter| parameter.name == "Uncached")
        .unwrap()
        .id
        .clone();
    let timeline = super::super::super::tree::timeline(&native.feature_histories).unwrap();
    let entries = Entries::new(
        &native.feature_histories,
        &native.feature_histories,
        &timeline,
    )
    .unwrap();
    let decoded = Decoded::new(
        &read,
        &[],
        &crate::resolved_features::assembly::ConfigurationMaps::new(),
    );
    let readings = Readings::new(
        decoded,
        None,
        None,
        std::collections::HashMap::from([(cached.clone(), 0.008)]),
    );
    let (mut parameters, _, _) = entries.parameters(&ir.design.scopes[0].definition, &readings);
    for parameter in &mut parameters {
        if parameter.id == cached || parameter.id == uncached {
            parameter.value = None;
        }
    }
    let losses = entries.uncached_equations(
        &parameters,
        &readings,
        &crate::design_read::ConfigurationValues::default(),
    );
    assert!(losses
        .iter()
        .any(|loss| loss.message.contains(cached.as_str())
            && loss.message.contains("source value whose kind")));
    assert!(losses
        .iter()
        .any(|loss| loss.message.contains(uncached.as_str())
            && loss.message.contains("source does not cache")));
    assert!(!losses
        .iter()
        .any(|loss| loss.message.contains(cached.as_str())
            && loss.message.contains("source does not cache")));
}
