Changed: face selections (deleteFace, split, offsetSurface, thicken, mirror, pattern) carry the plane or cylinder origin (mm) and unit normal/axis of their rollback face as the witness point and direction. Spec and ONSHAPE-032 updated (narrowed).
Proved: cargo test -p cadmpeg-codec-onshape passed via buildq (exit 0), including plane, cylinder and unsupported-surface tests.
Left: clippy did not finish (buildq job hit its time limit); CI runs it. The public bodydetails documentation could not be fetched, so the cylinder axis field name and the reference directions stay open.
