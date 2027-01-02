use super::{move_face_motion, FaceMotion};

#[test]
fn a_turn_about_a_tilted_axis_keeps_its_rotation_form() {
    let k = [3.0_f64.sqrt().recip(); 3];
    let (sin, cos) = 0.5_f64.sin_cos();
    let cross = [[0.0, -k[2], k[1]], [k[2], 0.0, -k[0]], [-k[1], k[0], 0.0]];
    let through = [10.0, 0.0, 0.0];
    let mut matrix = [[0.0; 4]; 4];
    for row in 0..3 {
        for column in 0..3 {
            let unit = if row == column { cos } else { 0.0 };
            matrix[row][column] =
                unit + sin * cross[row][column] + (1.0 - cos) * k[row] * k[column];
        }
        matrix[row][3] = through[row] - matrix[row][0] * through[0];
    }
    matrix[3][3] = 1.0;
    let Some(FaceMotion::Rotate { angle, .. }) = move_face_motion(&matrix) else {
        panic!("a pure rotation is a rotation");
    };
    assert!((angle.get() - 0.5).abs() < 1.0e-12);
}
