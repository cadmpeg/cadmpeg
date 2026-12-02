// SPDX-License-Identifier: Apache-2.0

use super::super::thread_nominal_diameter;
use crate::records::feature::thread::{
    DesignThreadAngle, DesignThreadConstruction, DesignThreadDiameters, DesignThreadForm,
    DesignThreadNominalSize,
};

/// Millimetre tolerance of a converted thread diameter.
const EPS_DIAMETER_MM: f64 = 1e-9;

fn construction(nominal_size: &str, angle: f64) -> DesignThreadConstruction {
    DesignThreadConstruction {
        form: DesignThreadForm::Standard,
        designation_offset: 0,
        designation: cadmpeg_core::text::NonBlankString::new("G1/8").unwrap(),
        nominal_size: DesignThreadNominalSize::try_from(nominal_size.to_owned()).unwrap(),
        profile: cadmpeg_core::text::NonBlankString::new("BSP").unwrap(),
        diameters: DesignThreadDiameters::new(0.9728, 0.8566, 0.9147).unwrap(),
        pitch: cadmpeg_ir::scalar::PositiveReal::new(0.0907).unwrap(),
        modeled: false,
        angle: DesignThreadAngle::new(angle).unwrap(),
        face_group_record_indices: vec![20],
        extended: None,
    }
}

#[test]
fn a_fractional_size_reads_the_major_diameter() {
    let size = thread_nominal_diameter(&construction("1/8", 60.0)).expect("thread diameter");
    assert!((size.get() - 9.728).abs() < EPS_DIAMETER_MM);
    let size = thread_nominal_diameter(&construction("10", 60.0)).expect("thread diameter");
    assert!((size.get() - 10.0).abs() < EPS_DIAMETER_MM);
}
