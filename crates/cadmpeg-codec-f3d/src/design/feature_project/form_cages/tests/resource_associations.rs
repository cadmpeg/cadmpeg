use super::super as form_cages;
use super::*;
use cadmpeg_ir::ids::SubdId;
use std::collections::BTreeSet;

fn associations(form: &FormConstruction) -> BTreeSet<(String, String, String)> {
    let bindings =
        form.observations()
            .iter()
            .filter_map(|observation| match &observation.binding {
                FormCageBinding::Decoded {
                    cage,
                    resource: Some(resource),
                } => Some((cage, resource)),
                _ => None,
            });
    bindings
        .chain(
            form.inputs()
                .resource_associations
                .iter()
                .map(|association| (&association.cage, &association.resource)),
        )
        .map(|(cage, resource)| {
            (
                cage.as_str().to_owned(),
                resource.source.as_str().to_owned(),
                resource.entry.as_str().to_owned(),
            )
        })
        .collect()
}

#[test]
fn multiple_cages_from_each_serializer_route_keep_all_associations() {
    let uuid = "00000000-0000-4000-8000-000000000099";
    let mut serializer = form_serializer_frame(299, 296, uuid);
    serializer[4..7].copy_from_slice(b"315");
    let bytes = [serializer, indexed_frame(b"258", 300, 15)].concat();
    let records = crate::design::test_support::indexed_record_offsets_for_test(&bytes);
    let mut serializers = parsed_serializers(&bytes, &records);
    let scope = form_scope(201, Vec::new());
    let cages = [
        neutral_form_cage("f3d:model:subd#a", uuid),
        neutral_form_cage("f3d:model:subd#b", uuid),
    ];
    let archive = crate::test_support::zip_fixture::f3d_with_form_body_resource(b"synthetic");
    crate::test_support::zip_fixture::with_scan(&archive, |scan| {
        crate::design::test_support::with_test_decode_context(|ctx| {
            let source = form_cages::FormSource { bytes: &bytes, records: &records, scope: &scope, cages: &cages, stream: "FusionAssetName[Active]/Design1/BulkStream.dat" };
            form_cages::bind_serializers(ctx, source, &mut serializers, &mut form_cages::ReferenceGroups::default())?;
            for surface_route in [false, true] {
                let mut facts = form_cages::FormFacts { inputs: FormInputs::default(), observations: Vec::new(), index: Default::default() };
                if surface_route {
                    facts.surface(ctx, scan, source, form_cages::FormSurface { path: form_cages::input_path(&scope, &[296])?, record: Some(296) }, &serializers, &mut Vec::new())?;
                } else {
                    form_cages::retain_serializer_candidate(ctx, scan, source, &serializers.entries[&296][0], &mut facts)?;
                }
                facts.prepare_resources();
                let form = FormConstruction::try_new(facts.inputs, facts.observations, FormConstruction::default().membership().clone()).unwrap();
                assert_eq!(form.referenced_cages().map(SubdId::as_str).collect::<BTreeSet<_>>(), BTreeSet::from(["f3d:model:subd#a", "f3d:model:subd#b"]));
                assert_eq!(associations(&form), BTreeSet::from([
                    ("f3d:model:subd#a".into(), "f3d:FusionAssetName[Active]/Design1/BulkStream.dat:design-record#299".into(), "FusionAssetName[Active]/TSplines.BlobParts/TSpline.00000000-0000-4000-8000-000000000099.tsm".into()),
                    ("f3d:model:subd#b".into(), "f3d:FusionAssetName[Active]/Design1/BulkStream.dat:design-record#299".into(), "FusionAssetName[Active]/TSplines.BlobParts/TSpline.00000000-0000-4000-8000-000000000099.tsm".into()),
                ]));
            }
            Ok::<_, cadmpeg_core::CodecError>(())
        })
    }).unwrap();
}
