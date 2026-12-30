// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::decode::feature_history::class_steps::ClassStep;
use crate::feature::operations::lists::SketchLoops;

#[test]
fn designated_area_projects_loops_without_reassigning_the_sketch() {
    for source in [10, 99] {
        let value = project(Operation::ClassStep(ClassStep::DesignatedArea {
            face: Operand::Native("creo:visibgeom:surface#7".to_owned()),
            made: vec![8],
            loops: Some(SketchLoops {
                feature: source,
                loops: vec![20],
                curves: vec![21, 22],
            }),
        }));
        let FeatureOperation::Native {
            kind,
            native_options,
            ..
        } = value.operation
        else {
            panic!("native area");
        };
        assert_eq!(kind, options::key("designated_area").expect("key"));
        assert_eq!(
            native_options.get(&options::key("sketch_loop_ids").expect("key")),
            Some(&NativeOption::List(vec![options::integer(20)]))
        );
        assert_eq!(
            native_options.get(&options::key("sketch_loop_curve_ids").expect("key")),
            Some(&NativeOption::List(vec![
                options::integer(21),
                options::integer(22)
            ]))
        );
        let option = native_options
            .get(&options::key("sketch_loop_feature").expect("key"))
            .expect("feature");
        if source == 99 {
            assert_eq!(option, &options::integer(99));
        } else {
            assert!(matches!(option, NativeOption::OrderedSelection(_)));
        }
    }
}

#[test]
fn class_geometry_projects_stored_split_region_and_rib() {
    let face = || Operand::Native("creo:visibgeom:surface#7".to_owned());
    let imported = project(Operation::ClassStep(ClassStep::Import {
        bodies: Vec::new(),
        made: vec![8],
    }));
    assert!(imported.partial);
    assert!(matches!(
        imported.operation,
        FeatureOperation::Stored {
            origin: cadmpeg_ir::design::feature::StoredOrigin::Imported {},
            ..
        }
    ));
    let divided = project(Operation::ClassStep(ClassStep::DivideSurface {
        face: face(),
        made: vec![8],
        sketch: None,
        both_kept: true,
    }));
    assert!(divided.partial);
    let FeatureOperation::Split(split) = divided.operation else {
        panic!("split");
    };
    assert!(matches!(
        split.mode,
        cadmpeg_ir::design::ops::body::SplitMode::ByTools { kept: Some(_), .. }
    ));
    let region = project(Operation::ClassStep(ClassStep::SeparateRegion {
        face: face(),
        made: vec![8],
    }));
    assert!(region.partial);
    assert!(matches!(
        region.operation,
        FeatureOperation::Unresolved {
            family: OperationFamily::Split,
            ..
        }
    ));
    let rib = project(Operation::ClassStep(ClassStep::ProfileRib {
        profile: Profile::Unread,
    }));
    let FeatureOperation::Rib(rib) = rib.operation else {
        panic!("rib");
    };
    assert_eq!(rib.thickness, None);
}

#[test]
fn cosmetic_thread_projects_symbol_sizes_without_modeled_geometry() {
    let projected = project(Operation::ClassStep(ClassStep::CosmeticThread {
        faces: None,
        major: Some(positive(3.0)),
        minor: Some(positive(2.5)),
        pitch: Some(positive(0.5)),
    }));
    let FeatureOperation::Thread(thread) = projected.operation else {
        panic!("thread");
    };
    assert_eq!(
        thread.spec.major_diameter,
        Some(Dimension::Literal(positive(3.0)))
    );
    assert_eq!(thread.spec.pitch, Some(Dimension::Literal(positive(0.5))));
    assert_eq!(thread.spec.modeled, Some(Dimension::Literal(false)));
    assert_eq!(thread.spec.length, None);
    assert!(projected.partial);
}

#[test]
fn divide_surface_marks_an_unread_target_as_partial() {
    for (face, partial) in [
        (
            Operand::Native("creo:visibgeom:surface#7".to_owned()),
            false,
        ),
        (Operand::Unread, true),
    ] {
        let scan = crate::test_support::empty_container_scan();
        let sections = [crate::decode::section::test_support::section(
            &sketch(),
            Vec::new(),
            Vec::new(),
        )];
        let record = FeatureRecord::new(
            feature(50),
            Operation::ClassStep(ClassStep::DivideSurface {
                face,
                made: vec![8],
                sketch: Some(sketch()),
                both_kept: true,
            }),
        );
        let owners = Owners::new(&scan, &[&record], &sections).expect("owners");
        let owner = owners
            .owner(&sections.first().expect("section").id)
            .expect("owner");
        let order = [owner.clone(), feature(50)];
        let names = Names::new(&scan, order.iter());
        let stated = Stated::new(&[], &owners, &names);
        let projected = super::super::operation(&record, &stated).expect("operation");
        assert_eq!(projected.partial, partial);
    }
}
