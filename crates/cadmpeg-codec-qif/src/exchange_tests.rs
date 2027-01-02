// SPDX-License-Identifier: Apache-2.0
//! Comprehensive tests for QIF 3.0 inspection exchange, round-trip identity,
//! device substitution, positional vs ID exclusions, offline validation,
//! signature verification invalidation, and cross-file bindings.

use std::io::Cursor;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::codec::write::target::TargetRequest;
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::encode::write_exchange_xml;
use crate::loss::QifLossCode;
use crate::model::{QifReadingSet, QifVerificationState};
use crate::validate::{
    check_cross_file_bindings, compare_exchange, export_study_with_dependencies,
    record_observation_edit, validate_offline, OfflineSchemaCatalog, XMLDSIG_SCHEMA_URI,
};
use crate::xml::parse_qif_document;
use crate::QifCodec;

fn parse_exchange(bytes: &[u8]) -> crate::model::QifExchangeDocument {
    let arena = DecodeArena::new();
    let (ctx, _) =
        DecodeContext::from_root_bytes(bytes, &arena, &DecodePolicy::default()).expect("ctx");
    let doc = parse_qif_document(&ctx, bytes).expect("parse");
    ctx.finish_session().expect("session");
    doc.exchange
}

fn roundtrip_via_codec(bytes: &[u8]) -> (Vec<u8>, cadmpeg_ir::codec::DecodeResult) {
    let decoded = QifCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("initial decode");
    let plan = QifCodec
        .plan(EncodeInput::new(decoded.ir(), None).with_target(TargetRequest::Explicit("qif:3.0")))
        .expect("encode plan");
    let mut out_bytes = Vec::new();
    plan.write_to(&mut out_bytes).expect("write qif");
    let redecoded = QifCodec
        .decode(&mut Cursor::new(&out_bytes), &DecodeOptions::default())
        .expect("redecode");
    (out_bytes, redecoded)
}

const MINIMAL_EXCHANGE_XML: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="300" revision="A">
  <QPId>11111111-1111-4111-8111-111111111111</QPId>
  <ReportNumber>DOC-RPT-001</ReportNumber>
  <Version><Revision>A</Revision><TimeCreated>2026-10-01T08:00:00Z</TimeCreated></Version>
  <Header>
    <Application><Name>QifExchangeTest</Name><Organization>CleanRoom</Organization></Application>
    <Name>DualPlacementBore</Name>
  </Header>
  <FileUnits>
    <PrimaryUnits>
      <LinearUnit>
        <SIUnitName>meter</SIUnitName>
        <UnitName>mm</UnitName>
        <UnitConversion><Factor>0.001</Factor></UnitConversion>
      </LinearUnit>
      <AngularUnit>
        <SIUnitName>radian</SIUnitName>
        <UnitName>degree</UnitName>
        <UnitConversion><Factor>0.017453292519943295</Factor></UnitConversion>
      </AngularUnit>
    </PrimaryUnits>
  </FileUnits>
  <DatumDefinitions n="3">
    <DatumDefinition id="1"><DatumLabel>A</DatumLabel><DatumTargetIds n="1"><Id>4</Id></DatumTargetIds></DatumDefinition>
    <DatumDefinition id="2"><DatumLabel>B</DatumLabel></DatumDefinition>
    <DatumDefinition id="3"><DatumLabel>C</DatumLabel></DatumDefinition>
  </DatumDefinitions>
  <DatumTargets n="1">
    <DatumTargetPoint id="4">
      <DatumTargetLabel>A1</DatumTargetLabel>
      <DatumDefinitionId><Id>1</Id></DatumDefinitionId>
    </DatumTargetPoint>
  </DatumTargets>
  <DatumReferenceFrames n="1">
    <DatumReferenceFrame id="10">
      <Name>A-B-C</Name>
      <Datums n="3">
        <Datum><Precedence>1</Precedence><SimpleDatum><DatumDefinitionId><Id>1</Id></DatumDefinitionId></SimpleDatum></Datum>
        <Datum><Precedence>2</Precedence><SimpleDatum><DatumDefinitionId><Id>2</Id></DatumDefinitionId><MaterialModifier>MAX</MaterialModifier></SimpleDatum></Datum>
        <Datum><Precedence>3</Precedence><SimpleDatum><DatumDefinitionId><Id>3</Id></DatumDefinitionId></SimpleDatum></Datum>
      </Datums>
    </DatumReferenceFrame>
  </DatumReferenceFrames>
  <Product>
    <PartSet n="1">
      <Part id="11">
        <Name>Bracket</Name>
        <QPId>aaaaaaaa-aaaa-4aaa-8aaa-aaaaaaaaaaaa</QPId>
        <Version>A</Version>
        <DefinitionInternal><BodyIds n="1"><Id>500</Id></BodyIds></DefinitionInternal>
      </Part>
    </PartSet>
    <AssemblySet n="1">
      <Assembly id="12">
        <Name>TopAsm</Name>
        <Version>A</Version>
        <DefinitionInternal><ComponentIds n="2"><Id>21</Id><Id>22</Id></ComponentIds></DefinitionInternal>
      </Assembly>
    </AssemblySet>
    <ComponentSet n="2">
      <Component id="21"><Name>LeftBracket</Name><QPId>bbbbbbbb-0001-4bbb-8bbb-bbbbbbbbbbbb</QPId><Part><Id>11</Id></Part></Component>
      <Component id="22"><Name>RightBracket</Name><QPId>bbbbbbbb-0002-4bbb-8bbb-bbbbbbbbbbbb</QPId><Part><Id>11</Id></Part></Component>
    </ComponentSet>
    <AssemblyPathSet n="2">
      <AssemblyPath id="71">
        <Name>PathLeft</Name>
        <ComponentIds n="1"><Id>21</Id></ComponentIds>
        <ComponentQPIds n="1"><QPId>bbbbbbbb-0001-4bbb-8bbb-bbbbbbbbbbbb</QPId></ComponentQPIds>
      </AssemblyPath>
      <AssemblyPath id="72">
        <Name>PathRight</Name>
        <ComponentIds n="1"><Id>22</Id></ComponentIds>
        <ComponentQPIds n="1"><QPId>bbbbbbbb-0002-4bbb-8bbb-bbbbbbbbbbbb</QPId></ComponentQPIds>
      </AssemblyPath>
    </AssemblyPathSet>
  </Product>
  <Features>
    <FeatureDefinitions n="1">
      <CylinderFeatureDefinition id="40"><Diameter>12.0</Diameter><UnitName>mm</UnitName></CylinderFeatureDefinition>
    </FeatureDefinitions>
    <FeatureNominals n="1">
      <CylinderFeatureNominal id="41">
        <Name>SplitBore</Name>
        <QPId>cccccccc-0001-4ccc-8ccc-cccccccccccc</QPId>
        <FeatureDefinitionId><Id>40</Id></FeatureDefinitionId>
        <EntityInternalIds n="2"><Id>501</Id><Id>502</Id></EntityInternalIds>
        <EntityExternalIds n="1">
          <EntityExternalId schema="AP242" scope="bore-axis">
            <EntityId>pid-ap242-bore-001</EntityId>
          </EntityExternalId>
        </EntityExternalIds>
      </CylinderFeatureNominal>
    </FeatureNominals>
    <FeatureItems n="2">
      <CylinderFeatureItem id="42"><FeatureNominalId><Id>41</Id></FeatureNominalId><AssemblyPathId><Id>71</Id></AssemblyPathId></CylinderFeatureItem>
      <CylinderFeatureItem id="43"><FeatureNominalId><Id>41</Id></FeatureNominalId><AssemblyPathId><Id>72</Id></AssemblyPathId></CylinderFeatureItem>
    </FeatureItems>
  </Features>
  <Characteristics>
    <CharacteristicDefinitions n="1">
      <PositionCharacteristicDefinition id="50">
        <Name>BorePositionZone</Name>
        <ToleranceValue linearUnit="mm">0.100</ToleranceValue>
        <ZoneShape><Diametrical/></ZoneShape>
        <DatumReferenceFrameId><Id>10</Id></DatumReferenceFrameId>
      </PositionCharacteristicDefinition>
    </CharacteristicDefinitions>
    <CharacteristicNominals n="1">
      <PositionCharacteristicNominal id="55">
        <Name>BorePosNominal</Name>
        <QPId>dddddddd-0055-4ddd-8ddd-dddddddddddd</QPId>
        <CharacteristicDefinitionId><Id>50</Id></CharacteristicDefinitionId>
        <DatumReferenceFrameId><Id>10</Id></DatumReferenceFrameId>
        <FeatureNominalIds n="1"><Id>41</Id></FeatureNominalIds>
        <Revision>A</Revision>
      </PositionCharacteristicNominal>
    </CharacteristicNominals>
    <CharacteristicItems n="2">
      <PositionCharacteristicItem id="101">
        <Name>BorePosLeft</Name>
        <CharacteristicNominalId><Id>55</Id></CharacteristicNominalId>
        <FeatureItemIds n="1"><Id>42</Id></FeatureItemIds>
        <AssemblyPathId><Id>71</Id></AssemblyPathId>
        <Revision>A</Revision>
      </PositionCharacteristicItem>
      <PositionCharacteristicItem id="102">
        <Name>BorePosRight</Name>
        <CharacteristicNominalId><Id>55</Id></CharacteristicNominalId>
        <FeatureItemIds n="1"><Id>43</Id></FeatureItemIds>
        <AssemblyPathId><Id>72</Id></AssemblyPathId>
        <Revision>A</Revision>
      </PositionCharacteristicItem>
    </CharacteristicItems>
  </Characteristics>
  <Plan id="80">
    <Version>1.0</Version>
    <PlanElements n="1">
      <OrderedPlanElement id="81" ordered="true">
        <CharacteristicItemIds n="2"><Id>101</Id><Id>102</Id></CharacteristicItemIds>
      </OrderedPlanElement>
    </PlanElements>
  </Plan>
  <Results>
    <MeasurementResultsSet n="1">
      <MeasurementResults id="90">
        <ReportNumber>SET-RPT-900</ReportNumber>
        <PlanId><Id>80</Id></PlanId>
        <ActualComponentSet n="2">
          <ActualComponent id="91"><SerialNumber>SN-L</SerialNumber><AssemblyPathId><Id>71</Id></AssemblyPathId></ActualComponent>
          <ActualComponent id="92"><SerialNumber>SN-R</SerialNumber><AssemblyPathId><Id>72</Id></AssemblyPathId></ActualComponent>
        </ActualComponentSet>
        <MeasuredCharacteristics>
          <CharacteristicMeasurements n="2">
            <PositionCharacteristicMeasurement id="202">
              <CharacteristicItemId><Id>102</Id></CharacteristicItemId>
              <AssemblyPathId><Id>72</Id></AssemblyPathId>
              <ActualComponentId><Id>92</Id></ActualComponentId>
              <Value linearUnit="mm">0.102</Value>
              <Status><CharacteristicStatusEnum>FAIL</CharacteristicStatusEnum></Status>
              <Revision>A</Revision>
            </PositionCharacteristicMeasurement>
            <PositionCharacteristicMeasurement id="201">
              <CharacteristicItemId><Id>101</Id></CharacteristicItemId>
              <AssemblyPathId><Id>71</Id></AssemblyPathId>
              <ActualComponentId><Id>91</Id></ActualComponentId>
              <Value linearUnit="mm">0.060</Value>
              <Status><CharacteristicStatusEnum>PASS</CharacteristicStatusEnum></Status>
              <Revision>A</Revision>
            </PositionCharacteristicMeasurement>
          </CharacteristicMeasurements>
        </MeasuredCharacteristics>
      </MeasurementResults>
    </MeasurementResultsSet>
  </Results>
</QIFDocument>
"#;

#[test]
fn minimal_round_trip_preserves_occurrence_associations_under_reorder_and_renumber() {
    let orig = parse_exchange(MINIMAL_EXCHANGE_XML);
    assert_eq!(orig.context.report_number.as_deref(), Some("DOC-RPT-001"));
    assert_eq!(
        orig.results[0].report_number.as_deref(),
        Some("SET-RPT-900")
    );
    assert_eq!(
        orig.features.nominals[0].entity_internal_ids,
        vec![501, 502]
    );
    assert_eq!(
        orig.features.nominals[0].entity_external_ids[0].entity_id,
        "pid-ap242-bore-001"
    );
    assert_eq!(
        orig.datums.reference_frames[0]
            .datums
            .iter()
            .map(|d| (d.precedence, d.datum_id))
            .collect::<Vec<_>>(),
        vec![(Some(1), 1), (Some(2), 2), (Some(3), 3)]
    );
    assert_eq!(orig.datums.targets.len(), 1);
    assert_eq!(orig.datums.targets[0].label.as_deref(), Some("A1"));

    let (exported_xml, redecoded) = roundtrip_via_codec(MINIMAL_EXCHANGE_XML);
    assert!(
        redecoded.report().losses.iter().all(|l| {
            !QifLossCode::PlanReferenceUnresolved.matches_kind(&l.code)
                && !QifLossCode::ActualComponentInvalid.matches_kind(&l.code)
                && !QifLossCode::RevisionMismatch.matches_kind(&l.code)
        }),
        "unexpected validation losses: {:?}",
        redecoded.report().losses
    );

    let rt = parse_exchange(&exported_xml);
    assert_eq!(rt.datums.targets.len(), 1);
    assert_eq!(rt.datums.targets[0].label.as_deref(), Some("A1"));
    let cmp = compare_exchange(&orig, &rt);
    assert!(cmp.equivalent, "roundtrip mismatch: {:?}", cmp.differences);

    // Reorder measurements and renumber local IDs (101->1101, 102->1102, 71->1071, 72->1072, 201->2201, 202->2202).
    let mut renumbered = rt.clone();
    renumbered.product_meta.assembly_paths[0].id = 1071;
    renumbered.product_meta.assembly_paths[1].id = 1072;
    renumbered.characteristics.items[0].id = 1101;
    renumbered.characteristics.items[0].assembly_path_id = Some(1071);
    renumbered.characteristics.items[1].id = 1102;
    renumbered.characteristics.items[1].assembly_path_id = Some(1072);
    renumbered.results[0].characteristic_measurements.reverse();
    for m in &mut renumbered.results[0].characteristic_measurements {
        m.id += 2000;
        if m.characteristic_item_id == Some(101) {
            m.characteristic_item_id = Some(1101);
            m.assembly_path_id = Some(1071);
        } else {
            m.characteristic_item_id = Some(1102);
            m.assembly_path_id = Some(1072);
        }
    }
    let cmp_renum = compare_exchange(&orig, &renumbered);
    assert!(
        cmp_renum.equivalent,
        "renumber/reorder should stay equivalent: {:?}",
        cmp_renum.differences
    );

    // Changed revision must NOT silently inherit old decision.
    let mut rev_b = rt.clone();
    rev_b.context.revision = Some("B".to_owned());
    rev_b.characteristics.items[0].revision = Some("B".to_owned());
    let cmp_rev = compare_exchange(&orig, &rev_b);
    assert!(!cmp_rev.equivalent);
    assert!(!cmp_rev.revision_warnings.is_empty());
    let rev_report = validate_offline(&rev_b, &OfflineSchemaCatalog::default_qif3());
    assert!(rev_report
        .diagnostics
        .iter()
        .any(|d| d.code == QifLossCode::RevisionMismatch));
}

#[test]
fn plan_references_distinguish_reevaluation_and_flag_missing_items_and_external_docs() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="400">
  <QPId>22222222-2222-4222-8222-222222222222</QPId>
  <ExternalQIFDocumentReferences n="1">
    <ExternalQIFDocumentReference id="50">
      <QPId>99999999-9999-4999-8999-999999999999</QPId>
      <URI>absent_external_plan.qif</URI>
    </ExternalQIFDocumentReference>
  </ExternalQIFDocumentReferences>
  <Characteristics>
    <CharacteristicItems n="1">
      <PositionCharacteristicItem id="101"/>
    </CharacteristicItems>
  </Characteristics>
  <Plan id="10">
    <PlanElements n="4">
      <OrderedPlanElement id="11" ordered="true">
        <CharacteristicItemIds n="2"><Id>101</Id><Id>399</Id></CharacteristicItemIds>
      </OrderedPlanElement>
      <UnorderedPlanElement id="12" ordered="false">
        <CharacteristicItemIds n="2"><Id>101</Id><Id>399</Id></CharacteristicItemIds>
      </UnorderedPlanElement>
      <MeasureFeatureAction id="13"/>
      <ReEvaluateCharacteristicAction id="14" reEvaluation="true"/>
    </PlanElements>
  </Plan>
  <Results>
    <MeasurementResultsSet n="2">
      <MeasurementResults id="20">
        <ReportNumber>RPT-LOCAL</ReportNumber>
        <PlanId><Id>10</Id></PlanId>
      </MeasurementResults>
      <MeasurementResults id="21" reEvaluation="true">
        <ReportNumber>RPT-EXTERNAL</ReportNumber>
        <ExternalPlanRef>
          <DocumentRefId><Id>50</Id></DocumentRefId>
          <PlanQPId>88888888-8888-4888-8888-888888888888</PlanQPId>
        </ExternalPlanRef>
      </MeasurementResults>
    </MeasurementResultsSet>
  </Results>
</QIFDocument>
"#;
    let doc = parse_exchange(xml);
    assert_eq!(doc.context.external_documents.len(), 1);
    assert!(!doc.context.external_documents[0].resolved_offline);
    assert!(!doc.plans[0].elements[2].is_reevaluation);
    assert!(doc.plans[0].elements[3].is_reevaluation);
    assert!(!doc.results[0].is_reevaluation);
    assert!(doc.results[1].is_reevaluation);

    let report = validate_offline(&doc, &OfflineSchemaCatalog::default_qif3());
    assert!(!report.network_used);
    let unresolved_plan: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == QifLossCode::PlanReferenceUnresolved)
        .collect();
    assert_eq!(
        unresolved_plan.len(),
        2,
        "both ordered and unordered plans must report missing item 399: {unresolved_plan:?}"
    );
    assert!(unresolved_plan[0].message.contains("ordered"));
    assert!(unresolved_plan[1].message.contains("unordered"));
    assert!(report
        .diagnostics
        .iter()
        .any(|d| d.code == QifLossCode::ExternalReferenceUnresolved));
}

#[test]
fn device_substitution_preserves_independent_studies_and_flags_swaps_and_missing_fixtures() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="100">
  <QPId>33333333-3333-4333-8333-333333333333</QPId>
  <MeasurementResources>
    <MeasurementDevices n="2">
      <MeasurementDevice id="17">
        <QPId>dev-aaaa</QPId>
        <Name>GaugeDisplay</Name>
        <Manufacturer>Acme</Manufacturer>
        <ModelNumber>G</ModelNumber>
        <SerialNumber>A</SerialNumber>
        <Calibrations n="2">
          <Calibration id="1" isCurrent="false"><Date>2025-01-10</Date></Calibration>
          <Calibration id="2" isCurrent="true"><Date>2026-01-10</Date></Calibration>
        </Calibrations>
      </MeasurementDevice>
      <MeasurementDevice id="18">
        <QPId>dev-bbbb</QPId>
        <Name>GaugeDisplay</Name>
        <Manufacturer>Acme</Manufacturer>
        <ModelNumber>G</ModelNumber>
        <SerialNumber>B</SerialNumber>
        <Calibrations n="1">
          <Calibration id="3" isCurrent="true"><Date>2026-06-01</Date></Calibration>
        </Calibrations>
      </MeasurementDevice>
    </MeasurementDevices>
    <Fixtures n="1">
      <Fixture id="30"><Name>FixturePreferred</Name></Fixture>
    </Fixtures>
  </MeasurementResources>
  <Rules>
    <PlanCreationRules n="1">
      <RuleGroup id="40"><Name>CreateRule</Name><Rule><Name>R1</Name></Rule></RuleGroup>
    </PlanCreationRules>
    <RefinementRules n="1">
      <RuleGroup id="41"><Name>RefineRule</Name><Rule><Name>R2</Name></Rule></RuleGroup>
    </RefinementRules>
  </Rules>
  <Plan id="50">
    <Version>2.0</Version>
    <PlanCreationRuleIds n="1"><Id>40</Id></PlanCreationRuleIds>
    <RefinementRuleIds n="1"><Id>41</Id></RefinementRuleIds>
    <ActionMethods n="2">
      <ActionMethod id="60" preferred="true" selected="false">
        <Name>PreferredMethod</Name>
        <FixtureIds n="1"><Id>30</Id></FixtureIds>
        <AlternateMethodIds n="1"><Id>61</Id></AlternateMethodIds>
      </ActionMethod>
      <ActionMethod id="61" preferred="false" selected="true">
        <Name>AlternateMethod</Name>
        <FixtureIds n="1"><Id>999</Id></FixtureIds>
      </ActionMethod>
    </ActionMethods>
  </Plan>
  <Statistics>
    <StatisticalStudiesResults n="2">
      <LinearityStudy id="71">
        <QPId>study-s1</QPId>
        <PlanId><Id>50</Id></PlanId>
        <PlanVersion>1.0</PlanVersion>
        <PlannedDeviceIds n="1"><Id>17</Id></PlannedDeviceIds>
        <ActualDeviceIds n="1"><Id>17</Id></ActualDeviceIds>
        <DeviceEvidence n="1">
          <Evidence><Role>gauge</Role><DeviceId><Id>17</Id></DeviceId><CalibrationId><Id>1</Id></CalibrationId><CalibrationDate>2025-01-10</CalibrationDate><IsActual>true</IsActual></Evidence>
        </DeviceEvidence>
        <ReportedStatistics><Bias>0.002</Bias></ReportedStatistics>
      </LinearityStudy>
      <LinearityStudy id="72">
        <QPId>study-s2</QPId>
        <PlanId><Id>50</Id></PlanId>
        <PlanVersion>2.0</PlanVersion>
        <PlannedDeviceIds n="1"><Id>17</Id></PlannedDeviceIds>
        <ActualDeviceIds n="1"><Id>18</Id></ActualDeviceIds>
        <DeviceEvidence n="1">
          <Evidence><Role>gauge</Role><DeviceId><Id>18</Id></DeviceId><CalibrationId><Id>3</Id></CalibrationId><CalibrationDate>2026-06-01</CalibrationDate><IsActual>true</IsActual></Evidence>
        </DeviceEvidence>
        <ReportedStatistics><Bias>0.002</Bias></ReportedStatistics>
      </LinearityStudy>
    </StatisticalStudiesResults>
  </Statistics>
</QIFDocument>
"#;
    let doc = parse_exchange(xml);
    // Rules kept separate.
    assert_eq!(doc.rules.plan_creation_rules.len(), 1);
    assert_eq!(doc.rules.refinement_rules.len(), 1);
    assert!(!doc.rules.plan_creation_rules[0].is_refinement);
    assert!(doc.rules.refinement_rules[0].is_refinement);

    // Export S1 and S2 independently; change current calibration on B and verify S1 still points to A.
    let s1 = export_study_with_dependencies(&doc, 71).expect("export S1");
    let s2 = export_study_with_dependencies(&doc, 72).expect("export S2");
    let s1_rt = parse_exchange(write_exchange_xml(&s1).as_bytes());
    let mut s2_mut = s2.clone();
    // Change current calibration specifically on B, reverse device order, and renumber IDs.
    let dev_b = s2_mut
        .resources
        .devices
        .iter_mut()
        .find(|d| d.serial_number.as_deref() == Some("B"))
        .expect("serial B device");
    dev_b.calibrations[0].is_current = false;
    s2_mut.resources.devices.reverse();
    for dev in &mut s2_mut.resources.devices {
        dev.id += 1000;
    }
    for id in &mut s2_mut.statistics[0].planned_device_ids {
        *id += 1000;
    }
    for id in &mut s2_mut.statistics[0].actual_device_ids {
        *id += 1000;
    }
    for ev in &mut s2_mut.statistics[0].device_evidence {
        if let Some(id) = &mut ev.device_id {
            *id += 1000;
        }
    }
    let s2_rt = parse_exchange(write_exchange_xml(&s2_mut).as_bytes());

    let s1_dev = s1_rt
        .resources
        .devices
        .iter()
        .find(|d| Some(d.id) == s1_rt.statistics[0].actual_device_ids.first().copied())
        .expect("S1 actual device");
    assert_eq!(s1_dev.serial_number.as_deref(), Some("A"));
    assert_eq!(s1_dev.calibrations.len(), 2);
    assert!(s1_dev.calibrations[1].is_current);

    let s2_actual = s2_rt
        .resources
        .devices
        .iter()
        .find(|d| Some(d.id) == s2_rt.statistics[0].actual_device_ids.first().copied())
        .expect("S2 actual device");
    let s2_planned = s2_rt
        .resources
        .devices
        .iter()
        .find(|d| Some(d.id) == s2_rt.statistics[0].planned_device_ids.first().copied())
        .expect("S2 planned device");
    assert_eq!(s2_actual.serial_number.as_deref(), Some("B"));
    assert!(!s2_actual.calibrations[0].is_current);
    assert_eq!(s2_planned.serial_number.as_deref(), Some("A"));
    assert_ne!(s1_dev.semantic_key(), s2_actual.semantic_key());
    assert!(
        compare_exchange(&s2, &s2_rt).equivalent,
        "reversing device order and renumbering references should preserve S2 equivalence"
    );

    // Repeated local device id="17" and identical display name in a separate document
    // must never establish equivalence with serial A.
    let doc_b_same_local_id = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="100">
  <QPId>33333333-3333-4333-8333-333333333334</QPId>
  <MeasurementResources>
    <MeasurementDevices n="1">
      <MeasurementDevice id="17">
        <QPId>dev-bbbb</QPId>
        <Name>GaugeDisplay</Name>
        <Manufacturer>Acme</Manufacturer>
        <ModelNumber>G</ModelNumber>
        <SerialNumber>B</SerialNumber>
        <Calibrations n="1">
          <Calibration id="1" isCurrent="true"><Date>2026-06-01</Date></Calibration>
        </Calibrations>
      </MeasurementDevice>
    </MeasurementDevices>
  </MeasurementResources>
  <Statistics>
    <StatisticalStudiesResults n="1">
      <LinearityStudy id="71">
        <QPId>study-s1</QPId>
        <PlanVersion>1.0</PlanVersion>
        <PlannedDeviceIds n="1"><Id>17</Id></PlannedDeviceIds>
        <ActualDeviceIds n="1"><Id>17</Id></ActualDeviceIds>
        <ReportedStatistics><Bias>0.002</Bias></ReportedStatistics>
      </LinearityStudy>
    </StatisticalStudiesResults>
  </Statistics>
</QIFDocument>
"#;
    let doc_b = parse_exchange(doc_b_same_local_id);
    assert!(
        !compare_exchange(&s1_rt, &doc_b).equivalent,
        "shared display name and local id=17 must not equate serial A and serial B"
    );

    // Swapping only instrument references with identical reported statistics MUST be detected.
    let mut swapped = doc.clone();
    swapped.statistics[0].actual_device_ids = vec![18];
    swapped.statistics[1].actual_device_ids = vec![17];
    let cmp = compare_exchange(&doc, &swapped);
    assert!(
        !cmp.equivalent,
        "device swap must fail semantic equivalence even with same display name and stats"
    );

    // Missing selected fixture 999 produces specific FixtureReferenceUnresolved diagnostic.
    let report = validate_offline(&doc, &OfflineSchemaCatalog::default_qif3());
    assert!(report
        .diagnostics
        .iter()
        .any(|d| d.code == QifLossCode::FixtureReferenceUnresolved && d.message.contains("999")));

    // Changing the preferred method must not rewrite the alternate method.
    let mut edited_method = doc.clone();
    edited_method.plans[0].action_methods[0].fixture_ids = vec![30, 31];
    assert_eq!(
        edited_method.plans[0].action_methods[1].fixture_ids,
        vec![999]
    );

    // Absent actual-device evidence stays unknown rather than substituting planned device.
    let mut missing_actual = doc.clone();
    missing_actual.statistics[0].actual_device_ids = vec![777];
    missing_actual.statistics[0].device_evidence[0].device_id = None;
    let miss_report = validate_offline(&missing_actual, &OfflineSchemaCatalog::default_qif3());
    assert!(miss_report
        .diagnostics
        .iter()
        .any(|d| d.code == QifLossCode::DeviceReferenceUnresolved));
}

#[test]
fn statistics_distinguish_exclusion_by_position_vs_id_and_localize_invalid_cases() {
    let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="300">
  <QPId>44444444-4444-4444-8444-444444444444</QPId>
  <Statistics>
    <StatisticalStudiesResults n="2">
      <LinearityStudy id="1">
        <MeasuredValues>
          <Value linearUnit="mm" tag="201">0.060</Value>
          <Value linearUnit="mm" tag="202">0.102</Value>
          <Value linearUnit="mm" tag="203">0.072</Value>
          <Exclusions n="1">
            <Exclusion index="2"><Index>2</Index><Reason>outlier spike</Reason></Exclusion>
          </Exclusions>
        </MeasuredValues>
        <ReportedStatistics><SupplierMean>0.078</SupplierMean></ReportedStatistics>
      </LinearityStudy>
      <LinearityStudy id="2">
        <MeasuredIds>
          <Id value="0.060" linearUnit="mm">201</Id>
          <Id value="0.102" linearUnit="mm">202</Id>
          <Id value="0.072" linearUnit="mm">203</Id>
          <Exclusions n="1">
            <Exclusion measurementId="202"><MeasurementId><Id>202</Id></MeasurementId><Reason>outlier spike</Reason></Exclusion>
          </Exclusions>
        </MeasuredIds>
        <ReportedStatistics><SupplierMean>0.078</SupplierMean></ReportedStatistics>
      </LinearityStudy>
    </StatisticalStudiesResults>
  </Statistics>
</QIFDocument>
"#;
    let mut doc = parse_exchange(xml);

    // Move second reading (0.102 / id 202) to front in both alternatives.
    doc.statistics[0].reading_sets[0].move_reading(1, 0);
    doc.statistics[1].reading_sets[0].move_reading(1, 0);

    match &doc.statistics[0].reading_sets[0] {
        QifReadingSet::MeasuredValues { values, exclusions } => {
            assert!((values[0].value - 0.102).abs() < 1e-12);
            assert_eq!(exclusions[0].index, 1, "1-based index must update 2 -> 1");
            assert_eq!(exclusions[0].reason.as_deref(), Some("outlier spike"));
        }
        QifReadingSet::MeasuredIds { .. } => panic!("expected MeasuredValues"),
    }
    match &doc.statistics[1].reading_sets[0] {
        QifReadingSet::MeasuredIds {
            measurements,
            exclusions,
        } => {
            assert_eq!(measurements[0].measurement_id, 202);
            assert_eq!(
                exclusions[0].measurement_id, 202,
                "ID exclusion must remain attached to 202"
            );
            assert_eq!(exclusions[0].reason.as_deref(), Some("outlier spike"));
        }
        QifReadingSet::MeasuredValues { .. } => panic!("expected MeasuredIds"),
    }

    // Check mean of retained readings (0.060 and 0.072) is 0.066 mm; supplier reported stats untouched.
    for st in &doc.statistics {
        let (retained, mean) = st.reading_sets[0].evaluate_retained();
        assert_eq!(retained.len(), 2);
        assert!((mean.expect("mean") - 0.066).abs() < 1e-12);
        assert_eq!(
            st.reported_statistics
                .get("SupplierMean")
                .map(String::as_str),
            Some("0.078")
        );
    }

    // Re-export and re-parse both alternatives independently; verify exclusions and mean survive XML.
    let s_val = export_study_with_dependencies(&doc, 1).expect("export values study");
    let s_val_rt = parse_exchange(write_exchange_xml(&s_val).as_bytes());
    match &s_val_rt.statistics[0].reading_sets[0] {
        QifReadingSet::MeasuredValues { exclusions, .. } => {
            assert_eq!(exclusions[0].index, 1);
            assert_eq!(exclusions[0].reason.as_deref(), Some("outlier spike"));
        }
        QifReadingSet::MeasuredIds { .. } => panic!("expected MeasuredValues after roundtrip"),
    }
    let (_, val_mean) = s_val_rt.statistics[0].reading_sets[0].evaluate_retained();
    assert!((val_mean.expect("val mean") - 0.066).abs() < 1e-12);

    let s_id = export_study_with_dependencies(&doc, 2).expect("export ids study");
    let s_id_rt = parse_exchange(write_exchange_xml(&s_id).as_bytes());
    match &s_id_rt.statistics[0].reading_sets[0] {
        QifReadingSet::MeasuredIds { exclusions, .. } => {
            assert_eq!(exclusions[0].measurement_id, 202);
            assert_eq!(exclusions[0].reason.as_deref(), Some("outlier spike"));
        }
        QifReadingSet::MeasuredValues { .. } => panic!("expected MeasuredIds after roundtrip"),
    }
    let (_, id_mean) = s_id_rt.statistics[0].reading_sets[0].evaluate_retained();
    assert!((id_mean.expect("id mean") - 0.066).abs() < 1e-12);

    // Invalid indices 0 and 4, cross-subgroup exclusion, and ActualComponent pointing to plan item.
    let bad_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="300">
  <Characteristics>
    <CharacteristicItems n="1"><PositionCharacteristicItem id="101"/></CharacteristicItems>
  </Characteristics>
  <Results>
    <MeasurementResultsSet n="1">
      <MeasurementResults id="10">
        <MeasuredCharacteristics>
          <CharacteristicMeasurements n="1">
            <PositionCharacteristicMeasurement id="201">
              <CharacteristicItemId><Id>101</Id></CharacteristicItemId>
              <ActualComponentId><Id>101</Id></ActualComponentId>
              <Value>0.055</Value>
              <Status><CharacteristicStatusEnum>PASS</CharacteristicStatusEnum></Status>
            </PositionCharacteristicMeasurement>
          </CharacteristicMeasurements>
        </MeasuredCharacteristics>
      </MeasurementResults>
    </MeasurementResultsSet>
  </Results>
  <Statistics>
    <StatisticalStudiesResults n="3">
      <LinearityStudy id="1">
        <MeasuredValues>
          <Value>0.060</Value><Value>0.102</Value><Value>0.072</Value>
          <Exclusions n="1"><Exclusion index="0"><Index>0</Index></Exclusion></Exclusions>
        </MeasuredValues>
      </LinearityStudy>
      <LinearityStudy id="2">
        <MeasuredValues>
          <Value>0.060</Value><Value>0.102</Value><Value>0.072</Value>
          <Exclusions n="1"><Exclusion index="4"><Index>4</Index></Exclusion></Exclusions>
        </MeasuredValues>
      </LinearityStudy>
      <LinearityStudy id="3">
        <Subgroups n="2">
          <Subgroup id="51">
            <MeasurementIds n="1"><Id>201</Id></MeasurementIds>
            <Exclusions n="1"><Exclusion measurementId="202"><MeasurementId><Id>202</Id></MeasurementId></Exclusion></Exclusions>
          </Subgroup>
          <Subgroup id="52">
            <MeasurementIds n="1"><Id>202</Id></MeasurementIds>
          </Subgroup>
        </Subgroups>
      </LinearityStudy>
    </StatisticalStudiesResults>
  </Statistics>
</QIFDocument>
"#;
    let bad = parse_exchange(bad_xml);
    let report = validate_offline(&bad, &OfflineSchemaCatalog::default_qif3());
    let ex_errs: Vec<_> = report
        .diagnostics
        .iter()
        .filter(|d| d.code == QifLossCode::StatisticExclusionInvalid)
        .collect();
    assert_eq!(
        ex_errs.len(),
        3,
        "expected idx 0, idx 4, sibling subgroup errors: {ex_errs:?}"
    );
    assert!(ex_errs
        .iter()
        .any(|d| d.record_id.as_deref() == Some("subgroup:51") && d.message.contains("sibling")));
    assert!(report.diagnostics.iter().any(|d| {
        d.code == QifLossCode::ActualComponentInvalid && d.message.contains("plan/item")
    }));
    // Never recompute reported decision.
    assert_eq!(
        bad.results[0].characteristic_measurements[0]
            .reported_decision
            .as_deref(),
        Some("PASS")
    );
}

#[test]
fn offline_schema_validation_signature_invalidation_and_cross_file_bindings() {
    let unsigned = parse_exchange(MINIMAL_EXCHANGE_XML);
    assert!(validate_offline(&unsigned, &OfflineSchemaCatalog::default_qif3()).is_clean());

    let empty_report = validate_offline(&unsigned, &OfflineSchemaCatalog::empty());
    assert!(!empty_report.schema_dependencies_ok);
    assert!(!empty_report.network_used);

    let mut no_xmldsig = OfflineSchemaCatalog::default_qif3();
    no_xmldsig.remove(XMLDSIG_SCHEMA_URI);
    let xmldsig_report = validate_offline(&unsigned, &no_xmldsig);
    assert!(!xmldsig_report.schema_dependencies_ok);
    assert!(xmldsig_report
        .diagnostics
        .iter()
        .any(|d| d.code == QifLossCode::SchemaDependencyUnresolved
            && d.message.contains("xmldsig-core-schema.xsd")));

    // Structurally signed document is NOT cryptographically verified; editing invalidates caller verification.
    let signed_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="10">
  <QPId>55555555-5555-4555-8555-555555555555</QPId>
  <Signature xmlns="http://www.w3.org/2000/09/xmldsig#" Id="sig-1">
    <SignedInfo>
      <SignatureMethod Algorithm="http://www.w3.org/2001/04/xmldsig-more#rsa-sha256"/>
      <Reference URI=""><DigestMethod Algorithm="http://www.w3.org/2001/04/xmlenc#sha256"/></Reference>
    </SignedInfo>
  </Signature>
</QIFDocument>
"#;
    let mut signed = parse_exchange(signed_xml);
    assert_eq!(
        signed.context.verification_state,
        QifVerificationState::StructurallySignedNotVerified
    );
    let signed_decoded = QifCodec
        .decode(&mut Cursor::new(signed_xml), &DecodeOptions::default())
        .expect("decode signed");
    assert!(signed_decoded
        .report()
        .losses
        .iter()
        .any(|l| QifLossCode::SignatureNotVerified.matches_kind(&l.code)));
    let orig_sha = signed.context.original_bytes_sha256.clone();
    signed.context.verification_state = QifVerificationState::VerifiedByCaller;
    if let Some(sig) = signed.context.signature.as_mut() {
        sig.verification_state = QifVerificationState::VerifiedByCaller;
    }
    record_observation_edit(&mut signed, b"edited-bytes");
    assert_eq!(
        signed.context.verification_state,
        QifVerificationState::InvalidatedByEdit
    );
    assert_eq!(signed.context.original_bytes_sha256, orig_sha);
    assert_ne!(signed.context.current_bytes_sha256, orig_sha);

    // Cross-file binding check: diameter measurement pointing to position item 22 at doc ref 101.
    let mbd_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="30">
  <QPId>aaaa0000-0000-4000-8000-000000000001</QPId>
  <Characteristics>
    <CharacteristicItems n="2">
      <DiameterCharacteristicItem id="21"/>
      <PositionCharacteristicItem id="22"/>
    </CharacteristicItems>
  </Characteristics>
</QIFDocument>
"#;
    let res_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="110">
  <QPId>bbbb0000-0000-4000-8000-000000000002</QPId>
  <ExternalQIFDocumentReferences n="1">
    <ExternalQIFDocumentReference id="101">
      <QPId>aaaa0000-0000-4000-8000-000000000001</QPId>
    </ExternalQIFDocumentReference>
  </ExternalQIFDocumentReferences>
  <Results>
    <MeasurementResultsSet n="1">
      <MeasurementResults id="1">
        <MeasuredCharacteristics>
          <CharacteristicMeasurements n="2">
            <DiameterCharacteristicMeasurement id="11">
              <ExternalItem><DocumentRefId><Id>101</Id></DocumentRefId><ItemId><Id>22</Id></ItemId></ExternalItem>
            </DiameterCharacteristicMeasurement>
            <DiameterCharacteristicMeasurement id="12">
              <ExternalItem><DocumentRefId><Id>101</Id></DocumentRefId><ItemId><Id>21</Id></ItemId></ExternalItem>
            </DiameterCharacteristicMeasurement>
          </CharacteristicMeasurements>
        </MeasuredCharacteristics>
      </MeasurementResults>
    </MeasurementResultsSet>
  </Results>
</QIFDocument>
"#;
    let mbd = parse_exchange(mbd_xml);
    let res = parse_exchange(res_xml);
    let diags = check_cross_file_bindings(&[&mbd, &res]);
    assert_eq!(diags.len(), 1, "expected only one mismatch: {diags:?}");
    assert_eq!(diags[0].code, QifLossCode::ExternalItemMismatch);
    assert_eq!(diags[0].record_id.as_deref(), Some("doc-ref:101"));

    // Shared QPId with differing content delivered in BOTH orders flags conflict without overwriting.
    let mut res_alt = res.clone();
    res_alt.context.revision = Some("R2".to_owned());
    let conflict_ab = check_cross_file_bindings(&[&res, &res_alt]);
    let conflict_ba = check_cross_file_bindings(&[&res_alt, &res]);
    assert!(conflict_ab
        .iter()
        .any(|d| d.code == QifLossCode::SharedQpidConflict));
    assert!(conflict_ba
        .iter()
        .any(|d| d.code == QifLossCode::SharedQpidConflict));
}

#[test]
fn cadir_to_qif_synthesis_without_native_records_succeeds() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut root = cadmpeg_ir::products::ProductDefinition::root(
        crate::ids::part(1),
        cadmpeg_ir::ExternalDocument::default(),
    );
    root.source_name = Some("NeutralPart".to_owned());
    ir.model.product_definitions.push(root);
    ir.finalize();

    let plan = QifCodec
        .plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("qif:3.0")))
        .expect("encode neutral ir");
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes).expect("write synthesized qif");
    let redecoded = QifCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("redecode synthesized qif");
    assert_eq!(
        redecoded.ir().model.product_definitions[0]
            .source_name
            .as_deref(),
        Some("NeutralPart")
    );
}

#[test]
fn a_name_holding_a_character_without_an_xml_form_is_written_without_it() {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut root = cadmpeg_ir::products::ProductDefinition::root(
        crate::ids::part(1),
        cadmpeg_ir::ExternalDocument::default(),
    );
    root.source_name = Some("Neutral\u{1}Part".to_owned());
    ir.model.product_definitions.push(root);
    ir.finalize();

    let plan = QifCodec
        .plan(EncodeInput::new(&ir, None).with_target(TargetRequest::Explicit("qif:3.0")))
        .expect("encode neutral ir");
    let mut bytes = Vec::new();
    let report = plan.write_to(&mut bytes).expect("write synthesized qif");
    let redecoded = QifCodec
        .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
        .expect("redecode synthesized qif");
    assert_eq!(
        redecoded.ir().model.product_definitions[0]
            .source_name
            .as_deref(),
        Some("NeutralPart")
    );
    assert!(report
        .losses
        .iter()
        .any(|loss| loss.code.local_code() == "text.characters-omitted"));
}
