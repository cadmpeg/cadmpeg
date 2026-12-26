use super::super::M12345;
use crate::test_support::carchive::declaration;
use crate::test_support::carchive::read_with;

fn long_block(version: u32) -> Vec<u8> {
    let mut bytes = M12345.to_vec();
    bytes.extend([0; 4]);
    bytes.extend(version.to_le_bytes());
    bytes.extend([0; 12]);
    bytes.extend([0xff; 4]);
    bytes
}

fn plane_geometry(block: &[u8], flag: u8, identifier: u32) -> Vec<u8> {
    let mut bytes = declaration("moRefPlaneMidPlaneGeom_c");
    bytes.extend(declaration("moAbsolutePoint_c"));
    for value in [0.25_f64, -3.5, 2.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend([0, 0]);
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(identifier.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend(block);
    for value in [-1.0_f64, 1.0, 1.0, -1.0] {
        bytes.extend(value.to_le_bytes());
    }
    for value in [0.5_f64, 0.75, -0.125, 0.0, 0.0, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(flag);
    for index in 0..if flag == 0 { 3 } else { 12 } {
        bytes.extend(f64::from(index).to_le_bytes());
    }
    bytes.extend(1.0_f64.to_le_bytes());
    bytes.extend([0; 21]);
    bytes.extend([0; 4]);
    bytes.extend(0.5_f64.to_le_bytes());
    bytes.extend(1.5_f64.to_le_bytes());
    bytes.extend([0; 24]);
    bytes
}

/// The object of the constraints of a plane names the plane whose object is the last one before
/// it, and what each of its three references names.
#[test]
fn the_constraints_of_a_plane_keep_what_their_references_name() {
    use crate::carchive::reader::{PlaneRelation, Trace, WalkedEntity};
    use crate::test_support::carchive::{inline_declaration, read_with};

    let mut bytes = Vec::new();
    for class in ["moRefPlaneCoincidentGeom_c", "moRefPlaneParallelGeom_c"] {
        bytes.extend(inline_declaration(class));
        bytes.extend_from_slice(&30_u16.to_le_bytes());
    }
    bytes.extend(inline_declaration("moRefPlanePerpendicularGeom_c"));
    bytes.extend_from_slice(&31_u16.to_le_bytes());
    bytes.extend(inline_declaration("moX_c"));
    // Two planes stand before the constraints.
    let start = 100;
    let shifted = [vec![0; start], bytes].concat();
    read_with(&shifted, Some(19000), |reader| {
        reader.p = start;
        for (at, name) in [(10, "Plane1"), (20, "Plane2")] {
            reader.trace.push(Trace {
                class: "moRefPlane_c".into(),
                body: at,
                at,
            });
            reader.names.insert(at, name.to_owned());
        }
        reader.positions.insert(30, 40);
        reader.positions.insert(31, 50);
        reader.entities.insert(40, Some(WalkedEntity::Datum(7)));
        reader.entities.insert(50, None);
        super::super::ref_plane::planeiface(reader).expect("the constraints read");
        let [plane] = &reader.plane_references[..] else {
            panic!("one plane")
        };
        assert_eq!(plane.name, "Plane2");
        let references = plane.references.iter();
        let references = references.map(|reference| (reference.relation, reference.entity.clone()));
        assert_eq!(
            references.collect::<Vec<_>>(),
            [
                (
                    Some(PlaneRelation::Coincident),
                    Some(WalkedEntity::Datum(7))
                ),
                (Some(PlaneRelation::Parallel), Some(WalkedEntity::Datum(7))),
                (Some(PlaneRelation::Perpendicular), None),
            ]
        );
    });
}

/// The angle of the angle plane geometry at the start of `bytes`, which ends at the object after
/// it.
fn angle_of(bytes: &[u8]) -> Option<f64> {
    let bytes = [bytes, &declaration("moX_c")].concat();
    read_with(&bytes, None, |reader| {
        let value = super::super::ref_plane::angleplanegeom(reader).expect("the geometry");
        value.get("angle").as_f64()
    })
}

#[test]
fn an_angle_plane_reads_its_angle_after_the_plane_geometry() {
    let lead = declaration("moRefPlaneMidPlaneGeom_c").len();
    let mut bytes = plane_geometry(&long_block(16000), 0, 41).split_off(lead);
    bytes.extend(0.5_f64.to_le_bytes());
    bytes.push(0);
    assert_eq!(angle_of(&bytes), Some(0.5));
}

#[test]
fn the_values_in_place_of_a_plane_frame_hold_no_angle() {
    let mut bytes = [declaration("moAbsolutePoint_c"), vec![0; 26]].concat();
    bytes.extend([1, 0, 0, 0, 0, 0, 0, 0]);
    bytes.extend(41_u32.to_le_bytes());
    bytes.extend([0; 6]);
    bytes.extend(long_block(16000));
    for value in [-1.0_f64, 1.0, 1.0, -1.0, 0.5, 0.75, -0.125, 0.0, 0.0, 1.0] {
        bytes.extend(value.to_le_bytes());
    }
    // The first byte is no flag.
    bytes.extend(0.1_f64.to_le_bytes());
    bytes.extend([0; 2]);
    for value in [0.1_f64, 0.2, 0.3, 0.4, 0.5] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    assert_eq!(angle_of(&bytes), None);
}

/// The object of the reference can hold the plane geometry and the angle after it. Without the
/// end of the geometry before it, the last value is no angle.
#[test]
fn the_angle_after_a_geometry_in_the_object_of_the_reference_is_read() {
    let geometry = |zeros: usize| {
        let mut bytes = vec![9; 5];
        for value in [0.5_f64, 0.5] {
            bytes.extend(value.to_le_bytes());
        }
        bytes.extend(vec![0; zeros]);
        bytes.extend(0.25_f64.to_le_bytes());
        bytes.push(0);
        bytes
    };
    for (zeros, angle) in [(24, Some(0.25)), (16, None)] {
        let bytes = geometry(zeros);
        let read = read_with(&bytes, None, |reader| {
            super::super::ref_plane::angle_in(reader, 0..bytes.len())
        });
        assert_eq!(read, angle);
    }
}

/// A reference to an earlier object ends at its index: the bytes before it are those of another
/// object, and hold no angle of this plane.
#[test]
fn the_angle_of_a_plane_is_not_read_before_a_reference_to_an_earlier_object() {
    let mut bytes = Vec::new();
    for value in [0.5_f64, 0.5, 0.0, 0.0, 0.0, 0.25] {
        bytes.extend(value.to_le_bytes());
    }
    bytes.push(0);
    let start = bytes.len() - 2;
    // The index 1 of the reference reads as the last bytes of an angle.
    bytes[start..].copy_from_slice(&1_u16.to_le_bytes());
    bytes.extend(declaration("moX_c"));
    let angle = read_with(&bytes, None, |reader| {
        reader.objs.insert(1, "moCompRefPlane_c".into());
        reader.p = start;
        let value = super::super::ref_plane::angleplanegeom(reader).expect("the geometry");
        assert_eq!(reader.p, start + 2);
        value.get("angle").as_f64()
    });
    assert_eq!(angle, None);
}
