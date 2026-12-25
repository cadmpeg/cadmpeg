// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::feature::loft_sweep::tests::edited;
use crate::feature::tests::{
    raw_parameter, reference, reference_list, test_feature, test_property,
};
use crate::feature::PmDcFeatureEnumFamily;
use crate::record_identity::RecordTypeId;
use crate::test_support::property_by_reference;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};

struct Fixture {
    source: PmDcFeature,
    properties: Vec<PmDcFeatureProperty>,
    parameters: [PmDcParameter; 2],
    values: [ParameterValue; 2],
}

impl Fixture {
    fn new() -> Self {
        let enumeration = |family, type_value, value| PmDcFeaturePropertyKind::Enumeration {
            family,
            type_value,
            value,
        };
        let boolean = PmDcFeaturePropertyKind::Boolean {
            name: String::new(),
            name_value: 0,
            value: false,
        };
        let section = |entity| PmDcFeaturePropertyKind::LoftSection {
            entity_link: reference(entity),
            value: 0,
            condition: reference(9),
            parameters: [reference(10), reference(11)],
            map_value: 0,
            source_value: 1,
            option: reference(0),
        };
        let mut properties = vec![
            test_property(
                0,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::LoftSections,
                    items: reference_list(&[7, 8]),
                },
            ),
            test_property(1, enumeration(PmDcFeatureEnumFamily::PartOperation, 5, 1)),
            test_property(2, boolean.clone()),
            test_property(3, boolean),
            test_property(4, enumeration(PmDcFeatureEnumFamily::Auxiliary, 2, 0)),
            test_property(
                5,
                PmDcFeaturePropertyKind::References {
                    family: PmDcFeatureReferenceFamily::ObjectCollection,
                    items: reference_list(&[100]),
                },
            ),
            test_property(6, section(100)),
            test_property(7, section(101)),
            test_property(8, enumeration(PmDcFeatureEnumFamily::Auxiliary, 2, 0)),
        ];
        for (ordinal, type_id) in [
            (4, LOFT_MODE_TYPE),
            (6, SECTION_TYPE),
            (7, SECTION_TYPE),
            (8, SECTION_CONDITION_TYPE),
        ] {
            properties[ordinal].identity.type_id = RecordTypeId::from_bytes(type_id);
        }
        let first = raw_parameter(9);
        let second = edited(&raw_parameter(10), |p| {
            p.nominal_value = FiniteReal::new(std::f64::consts::FRAC_PI_2).expect("right angle");
            p.model_value = p.nominal_value;
        });
        Self {
            source: test_feature(20, 14, &[(0, 0), (1, 1), (2, 2), (9, 3), (10, 4), (13, 5)]),
            properties,
            parameters: [first, second],
            values: [
                ParameterValue::Real(FiniteReal::ZERO),
                ParameterValue::Angle(Angle::from_assigned_real(
                    FiniteReal::new(std::f64::consts::FRAC_PI_2).expect("right angle"),
                )),
            ],
        }
    }

    fn admitted(&self) -> Result<[PmDcReference; 2], NativeReason> {
        let (SolidSections::Sketches(links), _) = self.admitted_with_op()? else {
            return Err(NativeReason::SectionRecord);
        };
        Ok(links)
    }

    fn admitted_solid(&self) -> Result<(SolidSections, BodyBoolean), NativeReason> {
        self.admitted_with_op()
    }

    fn admitted_with_op(&self) -> Result<(SolidSections, BodyBoolean), NativeReason> {
        sections(&self.source, property_by_reference(&self.properties), |r| {
            let ordinal = usize::try_from(r.record_ordinal()?).ok()?.checked_sub(9)?;
            Some((self.parameters.get(ordinal)?, self.values.get(ordinal)?))
        })
    }
}

#[test]
fn positional_sections_check_both_scalar_operands_and_their_units() {
    assert_eq!(
        Fixture::new().admitted(),
        Ok([reference(100), reference(101)])
    );
    for parameter in 0..2 {
        for field in 0..4 {
            let mut f = Fixture::new();
            if field == 2 {
                f.values[parameter] = ParameterValue::Length(Length::ZERO);
            } else if field == 3 {
                let value = FiniteReal::new(2.0).expect("scalar");
                f.values[parameter] = if parameter == 0 {
                    ParameterValue::Real(value)
                } else {
                    ParameterValue::Angle(Angle::from_assigned_real(value))
                };
            } else {
                f.parameters[parameter] = edited(&f.parameters[parameter], |p| {
                    if field == 0 {
                        p.nominal_value = FiniteReal::new(2.0).expect("scalar");
                    } else {
                        p.model_value = FiniteReal::new(2.0).expect("scalar");
                    }
                });
            }
            assert_eq!(f.admitted(), Err(NativeReason::SectionParameters));
        }
    }
}

/// A surface loft fixture: slot 6 holds the result wrapper, slot 13 is null,
/// the first section is the face loop (its `source_value` is its own source
/// index), and the second section selects a sketch wire.
fn surface_fixture() -> Fixture {
    let mut f = Fixture::new();
    f.source = test_feature(20, 14, &[(0, 0), (1, 1), (2, 2), (9, 3), (10, 4), (6, 5)]);
    f.properties[1] = edited(&f.properties[1], |p| {
        let PmDcFeaturePropertyKind::Enumeration { value, .. } = &mut p.kind else {
            panic!("part operation");
        };
        *value = 5;
    });
    f.properties[5] = edited(&f.properties[5], |p| {
        p.kind = PmDcFeaturePropertyKind::SurfaceBody { body: reference(0) };
    });
    f.properties[6] = edited(&f.properties[6], |p| {
        p.header.source_index = 7;
        let PmDcFeaturePropertyKind::LoftSection { source_value, .. } = &mut p.kind else {
            panic!("section");
        };
        *source_value = 7;
    });
    f
}

impl Fixture {
    fn admitted_surface(&self) -> Result<FaceLoopSections, NativeReason> {
        surface_sections(&self.source, property_by_reference(&self.properties), |r| {
            let ordinal = usize::try_from(r.record_ordinal()?).ok()?.checked_sub(9)?;
            Some((self.parameters.get(ordinal)?, self.values.get(ordinal)?))
        })
    }
}

#[test]
fn surface_loft_admits_one_sketch_section_and_one_face_loop_in_either_order() {
    let f = surface_fixture();
    let admitted = f.admitted_surface().expect("surface loft");
    assert!(!admitted.sketch_first);
    assert_eq!(admitted.face_loop.entity_link, reference(100));
    assert_eq!(admitted.sketch.entity_link, reference(101));
    assert_eq!(admitted.face_loop.record, reference(7));
    let mut swapped = surface_fixture();
    swapped.properties[0] = edited(&swapped.properties[0], |p| {
        p.kind = PmDcFeaturePropertyKind::References {
            family: PmDcFeatureReferenceFamily::LoftSections,
            items: reference_list(&[8, 7]),
        };
    });
    assert!(swapped.admitted_surface().expect("swapped").sketch_first);
}

#[test]
fn a_section_with_source_index_1_is_refused_in_either_surface_form() {
    // A sketch section with source index 1 stores source_value 1, which is
    // also its own index: it would read as a face loop.
    let mut sketch = surface_fixture();
    sketch.properties[7] = edited(&sketch.properties[7], |p| p.header.source_index = 1);
    assert_eq!(sketch.admitted_surface(), Err(NativeReason::SectionRecord));
    // A face-loop section with source index 1 stores the same value.
    let mut face_loop = surface_fixture();
    face_loop.properties[6] = edited(&face_loop.properties[6], |p| {
        p.header.source_index = 1;
        let PmDcFeaturePropertyKind::LoftSection { source_value, .. } = &mut p.kind else {
            panic!("section");
        };
        *source_value = 1;
    });
    assert_eq!(
        face_loop.admitted_surface(),
        Err(NativeReason::SectionRecord)
    );
}

#[test]
fn solid_loft_admits_one_sketch_and_one_face_loop_section_in_either_order() {
    let section_at = |f: &mut Fixture, ordinal: usize, source_index: u32, source_value: u32| {
        f.properties[ordinal] = edited(&f.properties[ordinal], |p| {
            p.header.source_index = source_index;
            let PmDcFeaturePropertyKind::LoftSection {
                source_value: field,
                ..
            } = &mut p.kind
            else {
                panic!("section");
            };
            *field = source_value;
        });
    };
    let set_join = |f: &mut Fixture, op_value: u16| {
        f.properties[1] = edited(&f.properties[1], |p| {
            let PmDcFeaturePropertyKind::Enumeration { value, .. } = &mut p.kind else {
                panic!("op");
            };
            *value = op_value;
        });
    };

    for (op_value, expected_op) in [(1, BodyBoolean::NewBody), (3, BodyBoolean::Join)] {
        let mut sketch_first = Fixture::new();
        set_join(&mut sketch_first, op_value);
        section_at(&mut sketch_first, 7, 653, 653);
        let Ok((SolidSections::FaceLoop(pair), op)) = sketch_first.admitted_solid() else {
            panic!("expected FaceLoop solid sections");
        };
        assert_eq!(op, expected_op);
        assert!(pair.sketch_first);
        assert_eq!(pair.sketch.entity_link, reference(100));
        assert_eq!(pair.face_loop.entity_link, reference(101));
        assert_eq!(pair.face_loop.source_index, 653);

        let mut loop_first = Fixture::new();
        set_join(&mut loop_first, op_value);
        section_at(&mut loop_first, 6, 653, 653);
        let Ok((SolidSections::FaceLoop(pair), op)) = loop_first.admitted_solid() else {
            panic!("expected reversed FaceLoop solid sections");
        };
        assert_eq!(op, expected_op);
        assert!(!pair.sketch_first);
        assert_eq!(pair.face_loop.entity_link, reference(100));
        assert_eq!(pair.sketch.entity_link, reference(101));
    }

    // Double face-loop sections remain native.
    let mut double_loop = Fixture::new();
    section_at(&mut double_loop, 6, 652, 652);
    section_at(&mut double_loop, 7, 653, 653);
    assert_eq!(
        double_loop.admitted_solid(),
        Err(NativeReason::SectionRecord)
    );

    // A face-loop section whose header source index is 1 is ambiguous and refused.
    let mut index_one = Fixture::new();
    section_at(&mut index_one, 7, 1, 1);
    assert_eq!(index_one.admitted_solid(), Err(NativeReason::SectionRecord));

    // A mismatched source_value is refused.
    let mut mismatched = Fixture::new();
    section_at(&mut mismatched, 7, 653, 654);
    assert_eq!(
        mismatched.admitted_solid(),
        Err(NativeReason::SectionRecord)
    );
}
