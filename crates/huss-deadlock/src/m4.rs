//! The few matrix operations glbhero.js used, written the way three.js computes them (f64, same operation order),
//! so the converted hero matches 1.2.7's to the last bit where it can.

/// Column-major 4x4.
pub type M4 = [f64; 16];

pub const IDENTITY: M4 = [1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1., 0., 0., 0., 0., 1.];

pub fn compose(t: [f64; 3], q: [f64; 4], s: [f64; 3]) -> M4 {
    let [x, y, z, w] = q;
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let (xx, xy, xz) = (x * x2, x * y2, x * z2);
    let (yy, yz, zz) = (y * y2, y * z2, z * z2);
    let (wx, wy, wz) = (w * x2, w * y2, w * z2);
    let [sx, sy, sz] = s;
    [
        (1. - (yy + zz)) * sx,
        (xy + wz) * sx,
        (xz - wy) * sx,
        0.,
        (xy - wz) * sy,
        (1. - (xx + zz)) * sy,
        (yz + wx) * sy,
        0.,
        (xz + wy) * sz,
        (yz - wx) * sz,
        (1. - (xx + yy)) * sz,
        0.,
        t[0],
        t[1],
        t[2],
        1.,
    ]
}

/// a * b
pub fn mul(a: &M4, b: &M4) -> M4 {
    let mut o = [0.; 16];
    for c in 0..4 {
        for r in 0..4 {
            o[c * 4 + r] = a[r] * b[c * 4] + a[4 + r] * b[c * 4 + 1] + a[8 + r] * b[c * 4 + 2] + a[12 + r] * b[c * 4 + 3];
        }
    }
    o
}

pub fn determinant(te: &M4) -> f64 {
    let (n11, n12, n13, n14) = (te[0], te[4], te[8], te[12]);
    let (n21, n22, n23, n24) = (te[1], te[5], te[9], te[13]);
    let (n31, n32, n33, n34) = (te[2], te[6], te[10], te[14]);
    let (n41, n42, n43, n44) = (te[3], te[7], te[11], te[15]);
    n41 * (n14 * n23 * n32 - n13 * n24 * n32 - n14 * n22 * n33 + n12 * n24 * n33 + n13 * n22 * n34 - n12 * n23 * n34)
        + n42 * (n11 * n23 * n34 - n11 * n24 * n33 + n14 * n21 * n33 - n13 * n21 * n34 + n13 * n24 * n31 - n14 * n23 * n31)
        + n43 * (n11 * n24 * n32 - n11 * n22 * n34 - n14 * n21 * n32 + n12 * n21 * n34 + n14 * n22 * n31 - n12 * n24 * n31)
        + n44 * (-n13 * n22 * n31 - n11 * n23 * n32 + n11 * n22 * n33 + n13 * n21 * n32 - n12 * n21 * n33 + n12 * n23 * n31)
}

fn quat_from_rotation(te: &M4) -> [f64; 4] {
    let (m11, m12, m13) = (te[0], te[4], te[8]);
    let (m21, m22, m23) = (te[1], te[5], te[9]);
    let (m31, m32, m33) = (te[2], te[6], te[10]);
    let trace = m11 + m22 + m33;
    if trace > 0. {
        let s = 0.5 / (trace + 1.0).sqrt();
        [(m32 - m23) * s, (m13 - m31) * s, (m21 - m12) * s, 0.25 / s]
    } else if m11 > m22 && m11 > m33 {
        let s = 2.0 * (1.0 + m11 - m22 - m33).sqrt();
        [0.25 * s, (m12 + m21) / s, (m13 + m31) / s, (m32 - m23) / s]
    } else if m22 > m33 {
        let s = 2.0 * (1.0 + m22 - m11 - m33).sqrt();
        [(m12 + m21) / s, 0.25 * s, (m23 + m32) / s, (m13 - m31) / s]
    } else {
        let s = 2.0 * (1.0 + m33 - m11 - m22).sqrt();
        [(m13 + m31) / s, (m23 + m32) / s, 0.25 * s, (m21 - m12) / s]
    }
}

/// Translation, rotation (xyzw), scale.
pub fn decompose(te: &M4) -> ([f64; 3], [f64; 4], [f64; 3]) {
    let len = |a: f64, b: f64, c: f64| (a * a + b * b + c * c).sqrt();
    let mut sx = len(te[0], te[1], te[2]);
    let sy = len(te[4], te[5], te[6]);
    let sz = len(te[8], te[9], te[10]);
    if determinant(te) < 0. {
        sx = -sx;
    }
    let mut m = *te;
    let (ix, iy, iz) = (1. / sx, 1. / sy, 1. / sz);
    for k in 0..3 {
        m[k] *= ix;
        m[4 + k] *= iy;
        m[8 + k] *= iz;
    }
    ([te[12], te[13], te[14]], quat_from_rotation(&m), [sx, sy, sz])
}

pub fn apply_point(e: &M4, v: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = v;
    let w = 1. / (e[3] * x + e[7] * y + e[11] * z + e[15]);
    [
        (e[0] * x + e[4] * y + e[8] * z + e[12]) * w,
        (e[1] * x + e[5] * y + e[9] * z + e[13]) * w,
        (e[2] * x + e[6] * y + e[10] * z + e[14]) * w,
    ]
}

/// three.js Matrix3.getNormalMatrix: inverse transpose of the upper 3x3 (column-major 3x3).
pub fn normal_matrix(m: &M4) -> [f64; 9] {
    let te = [m[0], m[1], m[2], m[4], m[5], m[6], m[8], m[9], m[10]];
    let (n11, n21, n31) = (te[0], te[1], te[2]);
    let (n12, n22, n32) = (te[3], te[4], te[5]);
    let (n13, n23, n33) = (te[6], te[7], te[8]);
    let t11 = n33 * n22 - n32 * n23;
    let t12 = n32 * n13 - n33 * n12;
    let t13 = n23 * n12 - n22 * n13;
    let det = n11 * t11 + n21 * t12 + n31 * t13;
    if det == 0. {
        return [0.; 9];
    }
    let d = 1. / det;
    let inv = [
        t11 * d,
        (n31 * n23 - n33 * n21) * d,
        (n32 * n21 - n31 * n22) * d,
        t12 * d,
        (n33 * n11 - n31 * n13) * d,
        (n31 * n12 - n32 * n11) * d,
        t13 * d,
        (n21 * n13 - n23 * n11) * d,
        (n22 * n11 - n21 * n12) * d,
    ];
    // transpose
    [inv[0], inv[3], inv[6], inv[1], inv[4], inv[7], inv[2], inv[5], inv[8]]
}

/// applyMatrix3 then normalize, as three.js.
pub fn apply_normal(e: &[f64; 9], v: [f64; 3]) -> [f64; 3] {
    let [x, y, z] = v;
    let o = [e[0] * x + e[3] * y + e[6] * z, e[1] * x + e[4] * y + e[7] * z, e[2] * x + e[5] * y + e[8] * z];
    let l = (o[0] * o[0] + o[1] * o[1] + o[2] * o[2]).sqrt();
    let l = if l == 0. { 1. } else { l };
    let k = 1. / l;
    [o[0] * k, o[1] * k, o[2] * k]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn compose_decompose_round_trip() {
        let q = {
            let (x, y, z, w) = (0.1f64, -0.3, 0.2, 0.9);
            let l = (x * x + y * y + z * z + w * w).sqrt();
            [x / l, y / l, z / l, w / l]
        };
        let m = compose([1., 2., 3.], q, [2., 2., 2.]);
        let (t, r, s) = decompose(&m);
        assert!((t[2] - 3.).abs() < 1e-12 && (s[0] - 2.).abs() < 1e-12);
        for k in 0..4 {
            assert!((r[k] - q[k]).abs() < 1e-12, "{r:?} {q:?}");
        }
        let p = apply_point(&mul(&m, &IDENTITY), [1., 0., 0.]);
        assert!((p[0] - m[0] - 1.).abs() < 1e-12);
    }
}
