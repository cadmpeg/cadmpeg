use super::{exact_hem_operation, fixed_hem_operation};
use crate::records::feature::sheet_metal::{
    DesignHemForm, DesignHemFrame, DesignHemOperation, DesignHemParameterOwners,
    SheetMetalHemBendPosition,
};
use cadmpeg_core::decode::View;

const WRAPPER: u32 = 308;
const SETTINGS: u32 = 311;
const AGGREGATE_GROUP: u32 = 240;
const EDGE_GROUP: u32 = 251;
const KINDS: [&str; 5] = ["HemAngle", "HemGap", "HemLength", "HemRadius", "HemSetback"];

/// A hem frame from its indexed header to its reference count.
#[derive(Clone, Copy)]
struct Hem {
    header_shift: usize,
    version: u32,
    position: u32,
    flip: u8,
    /// Owners in slot order: angle, gap, length, radius and setback.
    owners: [Option<u32>; 5],
    form: u32,
    results: u32,
}

const OPEN: Hem = Hem {
    header_shift: 0,
    version: 7,
    position: 3,
    flip: 0,
    owners: [None, Some(301), Some(304), None, None],
    form: 1,
    results: 1,
};

fn reference(bytes: &mut Vec<u8>, record: Option<u32>) {
    let Some(record) = record else {
        bytes.push(0);
        return;
    };
    bytes.push(1);
    bytes.extend(u64::from(record).to_le_bytes());
    bytes.extend([0, 0]);
}

impl Hem {
    fn bytes(self) -> Vec<u8> {
        let mut bytes = vec![0; super::OPERATION + self.header_shift];
        bytes.extend(self.position.to_le_bytes());
        bytes.extend(1_u32.to_le_bytes());
        reference(&mut bytes, Some(WRAPPER));
        reference(&mut bytes, Some(SETTINGS));
        bytes.extend(1_u32.to_le_bytes());
        bytes.extend([0, 0]);
        bytes.extend(4_u32.to_le_bytes());
        bytes.push(self.flip);
        for owner in self.owners {
            reference(&mut bytes, owner);
        }
        bytes.extend(self.form.to_le_bytes());
        bytes.push(0);
        bytes.extend(0.25_f64.to_le_bytes());
        if self.version == 7 {
            bytes.extend(2_u32.to_le_bytes());
        }
        bytes.extend([0; 6]);
        bytes.extend(self.results.to_le_bytes());
        for ordinal in 0..self.results {
            reference(&mut bytes, Some(900 + ordinal));
            bytes.extend(u32::from(ordinal + 1 < self.results).to_le_bytes());
        }
        bytes.extend(1_u32.to_le_bytes());
        reference(&mut bytes, Some(AGGREGATE_GROUP));
        bytes.extend([0; 12]);
        bytes.extend(1_u32.to_le_bytes());
        reference(&mut bytes, Some(EDGE_GROUP));
        crate::test_support::lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
        bytes.extend([0; 3]);
        bytes
    }

    fn read(self) -> Option<DesignHemOperation> {
        self.read_bytes(&self.bytes())
    }

    /// Read `bytes`, filled up to the length `len` of the primary frame, by
    /// that length.
    fn read_fixed(self, bytes: &[u8], len: usize) -> Option<DesignHemOperation> {
        let mut bytes = bytes.to_vec();
        bytes.resize(len + self.header_shift, 0);
        fixed_hem_operation(
            View::over_retained(&bytes),
            &self.references(),
            &self.kinds(),
        )
    }

    fn read_bytes(self, bytes: &[u8]) -> Option<DesignHemOperation> {
        exact_hem_operation(
            View::over_retained(bytes),
            Some(self.version),
            &self.references(),
            &self.kinds(),
        )
    }

    fn references(self) -> Vec<u32> {
        let mut references = vec![
            AGGREGATE_GROUP,
            AGGREGATE_GROUP + 3,
            EDGE_GROUP,
            EDGE_GROUP + 3,
            WRAPPER,
            SETTINGS,
        ];
        references.extend(self.owners.into_iter().flatten());
        references.sort_unstable();
        references
    }

    fn kinds(self) -> impl Fn(u32, &str) -> bool {
        move |record, kind| {
            let slot = self.owners.iter().position(|owner| *owner == Some(record));
            slot.is_some_and(|slot| KINDS[slot] == kind)
        }
    }
}

#[test]
fn a_hem_reads_its_slots_under_each_version_shift_and_result_count() {
    for header_shift in [0, 4] {
        for version in [4, 6, 7] {
            for results in [0, 1, 2] {
                let hem = Hem {
                    header_shift,
                    version,
                    results,
                    ..OPEN
                };
                let operation = hem.read().expect("hem operation");
                assert_eq!(operation.edge_wrapper_record_index, WRAPPER);
                assert_eq!(operation.settings_record_index, SETTINGS);
                assert_eq!(
                    operation.aggregate_group_record_index.get(),
                    AGGREGATE_GROUP
                );
                assert_eq!(operation.edge_group_record_index.get(), EDGE_GROUP);
                assert_eq!(operation.form, DesignHemForm::Open);
                assert_eq!(operation.frame.is_assumed(), version != 7);
                assert_eq!(operation.thickness_copy.get(), 0.25);
                let bytes = hem.bytes();
                let at = usize::try_from(operation.thickness_copy_offset).unwrap();
                assert_eq!(bytes[at..at + 8], 0.25_f64.to_le_bytes());
            }
        }
    }
}

#[test]
fn a_hem_reads_the_owners_of_each_form() {
    let [angle, gap, length, radius, setback] = [301, 304, 313, 316, 319].map(Some);
    for (form, expected, owners) in [
        (1, DesignHemForm::Open, [None, gap, length, None, None]),
        (2, DesignHemForm::Rolled, [angle, None, None, radius, None]),
        (3, DesignHemForm::Double, [None, gap, length, None, setback]),
        (
            4,
            DesignHemForm::Teardrop,
            [None, gap, length, radius, None],
        ),
        (6, DesignHemForm::Flat, [None, gap, length, None, None]),
        (
            5,
            DesignHemForm::Unknown(5),
            [None, gap, length, radius, None],
        ),
        (0, DesignHemForm::Unstated, [None, gap, length, None, None]),
        (
            0,
            DesignHemForm::Unstated,
            [angle, None, None, radius, None],
        ),
        (
            0,
            DesignHemForm::Unstated,
            [None, gap, length, radius, None],
        ),
    ] {
        let operation = Hem {
            owners,
            form,
            ..OPEN
        }
        .read()
        .expect("hem operation");
        assert_eq!(operation.form, expected);
        assert_eq!(
            operation.parameter_owners,
            DesignHemParameterOwners {
                angle: owners[0],
                gap: owners[1],
                length: owners[2],
                radius: owners[3],
                setback: owners[4],
            }
        );
    }
}

#[test]
fn a_hem_reads_its_position_and_flip() {
    for (position, expected) in [
        (3, Some(SheetMetalHemBendPosition::Adjacent)),
        (4, Some(SheetMetalHemBendPosition::Tangent)),
        (1, None),
        (5, None),
    ] {
        let read = Hem { position, ..OPEN }.read();
        assert_eq!(read.map(|operation| operation.bend_position), expected);
    }
    for (flip, expected) in [(0, Some(false)), (1, Some(true)), (2, None)] {
        let read = Hem { flip, ..OPEN }.read();
        assert_eq!(read.map(|operation| operation.flipped), expected);
    }
}

#[test]
fn a_hem_whose_owners_disagree_with_its_form_or_kinds_is_refused() {
    assert!(Hem { form: 2, ..OPEN }.read().is_none());
    assert!(Hem { form: 4, ..OPEN }.read().is_none());
    let double = Hem {
        version: 6,
        owners: [None, Some(301), Some(304), None, Some(313)],
        ..OPEN
    };
    assert!(double.read().is_none());
    let bytes = OPEN.bytes();
    let swapped = Hem {
        owners: [None, Some(304), Some(301), None, None],
        ..OPEN
    };
    assert!(swapped.read_bytes(&bytes).is_none());
}

#[test]
fn an_earlier_hem_whose_owners_disagree_with_its_word_leaves_the_form_to_them() {
    let gap_length = OPEN.owners;
    let rolled = [Some(301), None, None, Some(304), None];
    let teardrop = [None, Some(301), Some(304), Some(313), None];
    for (form, owners, takes_gap_form) in [
        (2, gap_length, true),
        (1, rolled, false),
        (6, teardrop, false),
    ] {
        let hem = Hem {
            version: 6,
            form,
            owners,
            ..OPEN
        };
        let operation = hem.read().expect("hem operation");
        assert_eq!(operation.form, DesignHemForm::Unknown(form));
        assert!(operation.form_is_derived());
        assert_eq!(operation.takes_gap_form(), takes_gap_form);
    }
}

#[test]
fn a_hem_frame_of_a_fixed_length_reads_where_its_grammar_does_not_close() {
    for header_shift in [0, 4] {
        for (form, owners, len, thickness) in [
            (1, OPEN.owners, 494, 71),
            (2, [Some(301), None, None, Some(304), None], 494, 71),
            (4, [None, Some(301), Some(304), Some(313), None], 515, 81),
        ] {
            let hem = Hem {
                header_shift,
                version: 6,
                form,
                owners,
                ..OPEN
            };
            let bytes = hem.bytes();
            let expected = DesignHemOperation {
                frame: DesignHemFrame::Fixed,
                ..hem.read_bytes(&bytes).expect("hem operation")
            };
            let base = super::OPERATION + header_shift + thickness;
            // The zero run, the result count, the result trailer, the
            // separator, the second zero run and the group count.
            for offset in [8, 14, 29, 33, 48, 60] {
                let mut other = bytes.clone();
                other[base + offset] ^= 2;
                assert!(hem.read_bytes(&other).is_none(), "{offset}");
                assert_eq!(hem.read_fixed(&other, len), Some(expected), "{offset}");
                assert!(hem.read_fixed(&other, len + 1).is_none());
            }
        }
    }
}

#[test]
fn a_hem_frame_reads_only_when_its_grammar_closes_it() {
    let bytes = OPEN.bytes();
    assert!(OPEN.read_bytes(&bytes).is_some());
    assert!(OPEN.read_bytes(&bytes[..bytes.len() - 1]).is_none());
    let mut longer = bytes.clone();
    longer.push(0);
    assert!(OPEN.read_bytes(&longer).is_none());
    for (offset, value) in [(4, 2), (30, 2), (34, 1), (35, 1), (36, 3)] {
        let mut invalid = bytes.clone();
        invalid[super::OPERATION + offset] = value;
        assert!(OPEN.read_bytes(&invalid).is_none(), "{offset}");
    }
    let older = Hem { version: 6, ..OPEN };
    assert!(older.read_bytes(&bytes).is_none());
}
