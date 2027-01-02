// SPDX-License-Identifier: Apache-2.0

#[cfg(all(
    feature = "fcstd",
    feature = "step",
    feature = "iges",
    feature = "rhino",
    feature = "usd",
    feature = "f3d"
))]
mod fcstd_gui_state;
#[cfg(any(feature = "nx", feature = "sldprt"))]
mod registry_golden_admissions;

#[cfg(all(feature = "rhino", feature = "inventor", feature = "step"))]
mod container_summaries;

#[cfg(all(feature = "inventor", feature = "sldprt", feature = "solidedge"))]
mod inventor_companion;

mod decode_first;

mod repro;

#[cfg(feature = "brep")]
mod brep;

#[cfg(feature = "onshape")]
mod onshape;

#[cfg(all(feature = "u3d", feature = "prc"))]
mod u3d_prc;

mod scan;
