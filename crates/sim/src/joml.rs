//! The few JOML float operations the game turns shots with, step for step as JOML 1.10.9 does
//! them with its default options (no fast math, no fused multiply-add): `Math.sin` and
//! `Math.cosFromSin`, `Vector3f.normalize`, `cross`, `rotateAxis` (with its turns about a
//! single axis), and `Quaternionf.setAngleAxis` and `transform`.

/// `Math.sin(float)`: `(float) java.lang.Math.sin(x)`.
fn sin(x: f32) -> f32 {
    (x as f64).sin() as f32
}

/// `Math.cosFromSin(float sin, float angle)`: the cosine from the sine, its sign by the
/// quarter the angle falls in.
fn cos_from_sin(s: f32, angle: f32) -> f32 {
    let cos = (1.0f32 - s * s).sqrt();
    let a = angle + 1.570_796_4_f32;
    let mut b = a - ((a / 6.283_185_5_f32) as i32) as f32 * 6.283_185_5_f32;
    if (b as f64) < 0.0 {
        b += 6.283_185_5_f32;
    }
    if b >= std::f32::consts::PI { -cos } else { cos }
}

/// `Math.cosFromSin(double sin, double angle)`.
fn cos_from_sin_d(s: f64, angle: f64) -> f64 {
    let cos = (1.0 - s * s).sqrt();
    let a = angle + std::f64::consts::FRAC_PI_2;
    let mut b = a - ((a / std::f64::consts::TAU) as i32) as f64 * std::f64::consts::TAU;
    if b < 0.0 {
        b += std::f64::consts::TAU;
    }
    if b >= std::f64::consts::PI { -cos } else { cos }
}

/// `Math.absEqualsOne(float)`: the bits of 1 or -1.
fn abs_equals_one(v: f32) -> bool {
    v.to_bits() & 0x7fff_ffff == 0x3f80_0000
}

/// `Vector3f.normalize()`: by `invsqrt(fma(x, x, fma(y, y, z * z)))`.
pub(crate) fn normalize(v: [f32; 3]) -> [f32; 3] {
    let l = v[0] * v[0] + (v[1] * v[1] + v[2] * v[2]);
    let s = 1.0f32 / (l as f64).sqrt() as f32;
    [v[0] * s, v[1] * s, v[2] * s]
}

/// `Vector3f.lengthSquared()`.
pub(crate) fn length_squared(v: [f32; 3]) -> f32 {
    v[0] * v[0] + (v[1] * v[1] + v[2] * v[2])
}

/// `Vector3f.cross(v)`.
pub(crate) fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [a[1] * b[2] + -a[2] * b[1], a[2] * b[0] + -a[0] * b[2], a[0] * b[1] + -a[1] * b[0]]
}

/// `Vector3f.rotateAxis(angle, x, y, z)`.
pub(crate) fn rotate_axis(v: [f32; 3], angle: f32, ax: f32, ay: f32, az: f32) -> [f32; 3] {
    if ay == 0.0 && az == 0.0 && abs_equals_one(ax) {
        let a = ax * angle;
        let (s, c) = (sin(a), cos_from_sin(sin(a), a));
        return [v[0], v[1] * c - v[2] * s, v[1] * s + v[2] * c];
    }
    if ax == 0.0 && az == 0.0 && abs_equals_one(ay) {
        let a = ay * angle;
        let (s, c) = (sin(a), cos_from_sin(sin(a), a));
        return [v[0] * c + v[2] * s, v[1], -v[0] * s + v[2] * c];
    }
    if ax == 0.0 && ay == 0.0 && abs_equals_one(az) {
        let a = az * angle;
        let (s, c) = (sin(a), cos_from_sin(sin(a), a));
        return [v[0] * c - v[1] * s, v[0] * s + v[1] * c, v[2]];
    }
    // `rotateAxisInternal`.
    let h = angle * 0.5;
    let s = sin(h);
    let (qx, qy, qz) = (ax * s, ay * s, az * s);
    let qw = cos_from_sin(s, h);
    let (w2, x2, y2, z2) = (qw * qw, qx * qx, qy * qy, qz * qz);
    let (zw, xy, xz, yw, yz, xw) = (qz * qw, qx * qy, qx * qz, qy * qw, qy * qz, qx * qw);
    let (x, y, z) = (v[0], v[1], v[2]);
    [
        (w2 + x2 - z2 - y2) * x + (-zw + xy - zw + xy) * y + (yw + xz + xz + yw) * z,
        (xy + zw + zw + xy) * x + (y2 - z2 + w2 - x2) * y + (yz + yz - xw - xw) * z,
        (xz - yw + xz - yw) * x + (yz + yz + xw + xw) * y + (z2 - y2 - x2 + w2) * z,
    ]
}

/// `new Quaternionf().setAngleAxis(double angle, double x, double y, double z)`, as
/// `(x, y, z, w)`.
pub(crate) fn angle_axis(angle: f64, x: f64, y: f64, z: f64) -> [f32; 4] {
    let s = (angle * 0.5).sin();
    [(x * s) as f32, (y * s) as f32, (z * s) as f32, cos_from_sin_d(s, angle * 0.5) as f32]
}

/// `Quaternionf.transform(x, y, z, dest)`.
pub(crate) fn transform(q: [f32; 4], v: [f32; 3]) -> [f32; 3] {
    let [qx, qy, qz, qw] = q;
    let (xx, yy, zz, ww) = (qx * qx, qy * qy, qz * qz, qw * qw);
    let (xy, xz, yz, xw, zw, yw) = (qx * qy, qx * qz, qy * qz, qx * qw, qz * qw, qy * qw);
    let k = 1.0f32 / (xx + yy + zz + ww);
    let (x, y, z) = (v[0], v[1], v[2]);
    [
        (xx - yy - zz + ww) * k * x + (2.0 * (xy - zw) * k * y + 2.0 * (xz + yw) * k * z),
        2.0 * (xy + zw) * k * x + ((yy - xx - zz + ww) * k * y + 2.0 * (yz - xw) * k * z),
        2.0 * (xz - yw) * k * x + (2.0 * (yz + xw) * k * y + (zz - xx - yy + ww) * k * z),
    ]
}

/// `Entity.calculateViewQuaternion(xRot, yRot)`: `new Quaternionf().rotationY(-yRot * deg)`
/// then `rotateX(xRot * deg)`, as `(x, y, z, w)`.
pub(crate) fn look_quaternion(x_rot: f32, y_rot: f32) -> [f32; 4] {
    let deg = (std::f64::consts::PI / 180.0) as f32;
    // `rotationY`: (0, sin, 0, cos) of half the angle.
    let a = -y_rot * deg;
    let sy = sin(a * 0.5f32);
    let cy = cos_from_sin(sy, a * 0.5f32);
    let (x, y, z, w) = (0.0f32, sy, 0.0f32, cy);
    // `rotateX(angle, this)`.
    let b = x_rot * deg;
    let s = sin(b * 0.5f32);
    let c = cos_from_sin(s, b * 0.5f32);
    [w * s + x * c, y * c + z * s, z * c - y * s, w * c - x * s]
}

/// `Quaternionf.transform(double x, double y, double z, Vector3d dest)`: the float matrix
/// terms widened, each row `fma(a, x, fma(b, y, c * z))`.
pub(crate) fn transform_d(q: [f32; 4], v: [f64; 3]) -> [f64; 3] {
    let [qx, qy, qz, qw] = q;
    let (xx, yy, zz, ww) = (qx * qx, qy * qy, qz * qz, qw * qw);
    let (xy, xz, yz, xw, zw, yw) = (qx * qy, qx * qz, qy * qz, qx * qw, qz * qw, qy * qw);
    let k = 1.0f32 / (xx + yy + zz + ww);
    let (x, y, z) = (v[0], v[1], v[2]);
    let row = |a: f32, b: f32, c: f32| a as f64 * x + (b as f64 * y + c as f64 * z);
    [
        row((xx - yy - zz + ww) * k, 2.0 * (xy - zw) * k, 2.0 * (xz + yw) * k),
        row(2.0 * (xy + zw) * k, (yy - xx - zz + ww) * k, 2.0 * (yz - xw) * k),
        row(2.0 * (xz - yw) * k, 2.0 * (yz + xw) * k, (zz - xx - yy + ww) * k),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_turn_of_nothing_leaves_a_vector_as_it_was() {
        let v = normalize([0.3, -0.2, 0.9]);
        assert_eq!(rotate_axis(v, 0.0, 0.1, 0.7, -0.2), v);
    }

    #[test]
    fn looking_straight_ahead_south_keeps_south() {
        let v = transform_d(look_quaternion(0.0, 0.0), [0.0, 0.0, 1.0]);
        assert_eq!(v, [0.0, 0.0, 1.0]);
        // Facing west (yaw 90) turns south into west.
        let v = transform_d(look_quaternion(0.0, 90.0), [0.0, 0.0, 1.0]);
        assert!((v[0] + 1.0).abs() < 1e-6 && v[2].abs() < 1e-6, "{v:?}");
    }

    #[test]
    fn a_quarter_turn_about_up_sends_south_to_east() {
        let v = rotate_axis([0.0, 0.0, 1.0], std::f32::consts::FRAC_PI_2, 0.0, 1.0, 0.0);
        assert!((v[0] - 1.0).abs() < 1e-6 && v[2].abs() < 1e-6, "{v:?}");
    }
}
