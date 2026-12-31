// SPDX-License-Identifier: Apache-2.0
//! An assembly is converted with the component files beside it.

use std::fs;
use std::path::{Path, PathBuf};

use tempfile::tempdir;

use crate::binary_support::cadmpeg;

const PLACED: &str = "1 0 0 0 0 1 0 0 0 0 1 0";

/// A `SolidWorks` assembly that places `Pin` twice and `Plate` once, each in
/// its own file below `C:\work`. `plate_suppressed` is `YES` or `NO`.
fn assembly(plate_suppressed: &str) -> Vec<u8> {
    let reference = |id: u32, name: &str, number: u32, model: u32, suppressed: &str, x: &str| {
        format!(
            r#"<swReference id="{id}" swName="{name}" swReferenceNumber="{number}" swModelRef="{model}" swSuppressed="{suppressed}" swHidden="NO" swIsVirtualComponent="NO" swTransform="{PLACED} {x} 0 0 1"/>"#
        )
    };
    let tree = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<swSolidWorks xmlns="http://www.solidworks.com/sw2003/schema" swVersion="17000">
 <swHeader>
  <swFile id="3" swDocType="ASSEMBLY" swPath="C:\work\Top.SLDASM"/>
  <swFile id="9" swDocType="PART" swPath="C:\work\parts\Pin.SLDPRT"/>
  <swFile id="10" swDocType="PART" swPath="C:\work\Plate.SLDPRT"/>
 </swHeader>
 <swModelList>
  <swModel id="8" swName="Pin" swConfigurationName="Default" swFileRef="9"/>
  <swModel id="12" swName="Plate" swConfigurationName="Default" swFileRef="10"/>
  <swModel id="2" swName="Top" swConfigurationName="Default" swFileRef="3">{}{}{}</swModel>
 </swModelList>
 <swConfigurationList>
  <swConfiguration id="1" swName="Default" swMostRecentConfiguration="YES" swModelRef="2"/>
 </swConfigurationList>
</swSolidWorks>"#,
        reference(4, "Pin", 1, 8, "NO", "0.1"),
        reference(5, "Pin", 2, 8, "NO", "0.2"),
        reference(6, "Plate", 1, 12, plate_suppressed, "0.3"),
    );
    let size = u16::try_from(tree.len()).expect("the tree fits one stored block");
    let mut packed = vec![1];
    packed.extend(size.to_le_bytes());
    packed.extend((!size).to_le_bytes());
    packed.extend(tree.as_bytes());
    let name: Vec<u8> = "swXmlContents/COMPINSTANCETREE"
        .bytes()
        .map(|byte| byte.rotate_left(4))
        .collect();
    let mut file = vec![1, 0, 0, 0, 0, 0, 0, 4, 0x14, 0, 6, 0, 8, 0, 0x43, 0, 0, 0];
    file.extend(crc32fast::hash(tree.as_bytes()).to_le_bytes());
    for length in [packed.len(), tree.len(), name.len()] {
        file.extend(u32::try_from(length).expect("a length").to_le_bytes());
    }
    file.extend(name);
    file.extend(packed);
    file
}

fn part() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../corpus/sldprt/Pair1/plane_front_blind.SLDPRT")
}

/// The faces of the part that stands for each component.
const FACES: usize = 6;

fn converted(dir: &Path, source: &str, target: &str) -> (String, String) {
    let output = cadmpeg()
        .current_dir(dir)
        .args(["convert", source, "--force", "--verbose", "-o", target])
        .output()
        .expect("cadmpeg runs");
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    assert!(output.status.success(), "stderr: {stderr}");
    assert!(stderr.contains("check: OK"), "{stderr}");
    let step = fs::read_to_string(dir.join(target)).expect("a written file");
    (step, stderr)
}

#[test]
fn an_assembly_takes_the_part_files_beside_it() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("Top.SLDASM"), assembly("NO")).expect("assembly");
    let (step, stderr) = converted(dir.path(), "Top.SLDASM", "top.step");
    assert!(!step.contains("ADVANCED_FACE"), "{stderr}");
    assert!(stderr.contains("geometry_transferred=false"), "{stderr}");
    assert!(stderr.contains("decode/component.unread"), "{stderr}");
    assert!(stderr.contains("Pin.SLDPRT (not found"), "{stderr}");

    // The folder and the letter case differ from the stored path.
    let part = part();
    fs::create_dir(dir.path().join("Parts")).expect("folder");
    fs::copy(&part, dir.path().join("Parts/PIN.sldprt")).expect("pin");
    let (step, stderr) = converted(dir.path(), "Top.SLDASM", "top.step");
    assert!(stderr.contains("1 component file(s) were read"), "{stderr}");
    assert!(stderr.contains("geometry_transferred=true"), "{stderr}");
    assert!(stderr.contains("Plate.SLDPRT (not found"), "{stderr}");
    assert_eq!(step.matches("= ADVANCED_FACE(").count(), FACES, "{step}");
    let placed = step.matches("NEXT_ASSEMBLY_USAGE_OCCURRENCE(").count();
    assert_eq!(placed, 3, "{step}");

    fs::copy(&part, dir.path().join("Plate.SLDPRT")).expect("plate");
    let (step, stderr) = converted(dir.path(), "Top.SLDASM", "top.step");
    assert!(!stderr.contains("component.unread"), "{stderr}");
    assert!(!stderr.contains("components-external"), "{stderr}");
    assert_eq!(
        step.matches("= ADVANCED_FACE(").count(),
        2 * FACES,
        "{step}"
    );
}

#[test]
fn a_suppressed_component_stays_in_the_report() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("Top.SLDASM"), assembly("YES")).expect("assembly");
    fs::copy(part(), dir.path().join("Pin.SLDPRT")).expect("pin");
    let (step, stderr) = converted(dir.path(), "Top.SLDASM", "top.step");
    assert_eq!(step.matches("= ADVANCED_FACE(").count(), FACES, "{step}");
    assert!(stderr.contains("1 component file(s) were read"), "{stderr}");
    assert!(stderr.contains("Plate.SLDPRT (suppressed"), "{stderr}");
    assert!(stderr.contains("components-external"), "{stderr}");
}

#[test]
fn a_cadir_document_keeps_its_external_components() {
    let dir = tempdir().expect("temporary directory");
    fs::write(dir.path().join("Top.SLDASM"), assembly("NO")).expect("assembly");
    converted(dir.path(), "Top.SLDASM", "top.cadir");
    fs::copy(part(), dir.path().join("Pin.SLDPRT")).expect("pin");
    let (step, stderr) = converted(dir.path(), "top.cadir", "top.step");
    assert!(!step.contains("ADVANCED_FACE"), "{stderr}");
    assert!(!stderr.contains("component file(s) were read"), "{stderr}");
}
