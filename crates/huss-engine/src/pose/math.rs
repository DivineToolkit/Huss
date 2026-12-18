//! three.js (r0.187) math, in f64 like three, so poses match 1.2.7 to the last digit that matters.

use glam::{DMat4, DQuat, DVec3, DVec4};

/// Matrix4.compose(position, quaternion, scale).
pub fn compose(p: DVec3, q: DQuat, s: DVec3) -> DMat4 {
    let (x, y, z, w) = (q.x, q.y, q.z, q.w);
    let (x2, y2, z2) = (x + x, y + y, z + z);
    let (xx, xy, xz) = (x * x2, x * y2, x * z2);
    let (yy, yz, zz) = (y * y2, y * z2, z * z2);
    let (wx, wy, wz) = (w * x2, w * y2, w * z2);
    DMat4::from_cols(
        DVec4::new((1.0 - (yy + zz)) * s.x, (xy + wz) * s.x, (xz - wy) * s.x, 0.0),
        DVec4::new((xy - wz) * s.y, (1.0 - (xx + zz)) * s.y, (yz + wx) * s.y, 0.0),
        DVec4::new((xz + wy) * s.z, (yz - wx) * s.z, (1.0 - (xx + yy)) * s.z, 0.0),
        DVec4::new(p.x, p.y, p.z, 1.0),
    )
}

/// Quaternion.setFromRotationMatrix (upper 3x3 assumed unscaled).
pub fn quat_from_rot(m: &DMat4) -> DQuat {
    let te = m.to_cols_array();
    let (m11, m12, m13) = (te[0], te[4], te[8]);
    let (m21, m22, m23) = (te[1], te[5], te[9]);
    let (m31, m32, m33) = (te[2], te[6], te[10]);
    let trace = m11 + m22 + m33;
    if trace > 0.0 {
        let s = 0.5 / (trace + 1.0).sqrt();
        DQuat::from_xyzw((m32 - m23) * s, (m13 - m31) * s, (m21 - m12) * s, 0.25 / s)
    } else if m11 > m22 && m11 > m33 {
        let s = 2.0 * (1.0 + m11 - m22 - m33).sqrt();
        DQuat::from_xyzw(0.25 * s, (m12 + m21) / s, (m13 + m31) / s, (m32 - m23) / s)
    } else if m22 > m33 {
        let s = 2.0 * (1.0 + m22 - m11 - m33).sqrt();
        DQuat::from_xyzw((m12 + m21) / s, 0.25 * s, (m23 + m32) / s, (m13 - m31) / s)
    } else {
        let s = 2.0 * (1.0 + m33 - m11 - m22).sqrt();
        DQuat::from_xyzw((m13 + m31) / s, (m23 + m32) / s, 0.25 * s, (m21 - m12) / s)
    }
}

/// Matrix4.decompose -> (position, quaternion, scale).
pub fn decompose(m: &DMat4) -> (DVec3, DQuat, DVec3) {
    let p = m.w_axis.truncate();
    let det = glam::DMat3::from_mat4(*m).determinant();
    if det == 0.0 {
        return (p, DQuat::IDENTITY, DVec3::ONE);
    }
    let mut sx = m.x_axis.truncate().length();
    let sy = m.y_axis.truncate().length();
    let sz = m.z_axis.truncate().length();
    if det < 0.0 {
        sx = -sx;
    }
    let mut r = *m;
    r.x_axis *= DVec4::new(1.0 / sx, 1.0 / sx, 1.0 / sx, 1.0);
    r.y_axis *= DVec4::new(1.0 / sy, 1.0 / sy, 1.0 / sy, 1.0);
    r.z_axis *= DVec4::new(1.0 / sz, 1.0 / sz, 1.0 / sz, 1.0);
    (p, quat_from_rot(&r), DVec3::new(sx, sy, sz))
}

/// The rotation part of a world matrix (Object3D.getWorldQuaternion).
pub fn world_quat(m: &DMat4) -> DQuat {
    decompose(m).1
}

/// Quaternion.normalize (zero length gives identity).
pub fn qnorm(q: DQuat) -> DQuat {
    let l = q.length();
    if l == 0.0 { DQuat::IDENTITY } else { DQuat::from_xyzw(q.x / l, q.y / l, q.z / l, q.w / l) }
}

/// Quaternion.invert (conjugate: three assumes unit quaternions).
pub fn qinv(q: DQuat) -> DQuat {
    DQuat::from_xyzw(-q.x, -q.y, -q.z, q.w)
}

/// Hamilton product a * b (Quaternion.multiplyQuaternions).
pub fn qmul(a: DQuat, b: DQuat) -> DQuat {
    DQuat::from_xyzw(
        a.x * b.w + a.w * b.x + a.y * b.z - a.z * b.y,
        a.y * b.w + a.w * b.y + a.z * b.x - a.x * b.z,
        a.z * b.w + a.w * b.z + a.x * b.y - a.y * b.x,
        a.w * b.w - a.x * b.x - a.y * b.y - a.z * b.z,
    )
}

/// Vector3.applyQuaternion.
pub fn qrot(q: DQuat, v: DVec3) -> DVec3 {
    let (vx, vy, vz) = (v.x, v.y, v.z);
    let (qx, qy, qz, qw) = (q.x, q.y, q.z, q.w);
    let tx = 2.0 * (qy * vz - qz * vy);
    let ty = 2.0 * (qz * vx - qx * vz);
    let tz = 2.0 * (qx * vy - qy * vx);
    DVec3::new(vx + qw * tx + qy * tz - qz * ty, vy + qw * ty + qz * tx - qx * tz, vz + qw * tz + qx * ty - qy * tx)
}

/// Quaternion.setFromAxisAngle (axis assumed normalised).
pub fn axis_angle(axis: DVec3, angle: f64) -> DQuat {
    let h = angle / 2.0;
    let s = h.sin();
    DQuat::from_xyzw(axis.x * s, axis.y * s, axis.z * s, h.cos())
}

/// Quaternion.setFromEuler with order XYZ.
pub fn euler_xyz(x: f64, y: f64, z: f64) -> DQuat {
    let (c1, c2, c3) = ((x / 2.0).cos(), (y / 2.0).cos(), (z / 2.0).cos());
    let (s1, s2, s3) = ((x / 2.0).sin(), (y / 2.0).sin(), (z / 2.0).sin());
    DQuat::from_xyzw(
        s1 * c2 * c3 + c1 * s2 * s3,
        c1 * s2 * c3 - s1 * c2 * s3,
        c1 * c2 * s3 + s1 * s2 * c3,
        c1 * c2 * c3 - s1 * s2 * s3,
    )
}

/// Quaternion.slerp as of r0.187 (acos path below 0.9995, else lerp + normalise).
pub fn slerp(a: DQuat, b: DQuat, t: f64) -> DQuat {
    let (mut x, mut y, mut z, mut w) = (b.x, b.y, b.z, b.w);
    let mut dot = a.dot(b);
    if dot < 0.0 {
        x = -x;
        y = -y;
        z = -z;
        w = -w;
        dot = -dot;
    }
    let mut s = 1.0 - t;
    let mut t = t;
    if dot < 0.9995 {
        let theta = dot.acos();
        let sin = theta.sin();
        s = (s * theta).sin() / sin;
        t = (t * theta).sin() / sin;
        DQuat::from_xyzw(a.x * s + x * t, a.y * s + y * t, a.z * s + z * t, a.w * s + w * t)
    } else {
        qnorm(DQuat::from_xyzw(a.x * s + x * t, a.y * s + y * t, a.z * s + z * t, a.w * s + w * t))
    }
}

/// Matrix4.lookAt(eye, target, up) turned into the camera's quaternion (it looks down its own -Z).
pub fn look_at_quat(eye: DVec3, target: DVec3, up: DVec3) -> DQuat {
    let mut z = eye - target;
    if z.length_squared() == 0.0 {
        z.z = 1.0;
    }
    z = z.normalize();
    let mut x = up.cross(z);
    if x.length_squared() == 0.0 {
        if up.z.abs() == 1.0 {
            z.x += 0.0001;
        } else {
            z.z += 0.0001;
        }
        z = z.normalize();
        x = up.cross(z);
    }
    x = x.normalize();
    let y = z.cross(x);
    let m = DMat4::from_cols(x.extend(0.0), y.extend(0.0), z.extend(0.0), DVec4::W);
    quat_from_rot(&m)
}

/// Matrix4 * point (affine).
pub fn xform(m: &DMat4, v: DVec3) -> DVec3 {
    m.transform_point3(v)
}

/// JS Math.round (halves go up).
pub fn js_round(x: f64) -> f64 {
    (x + 0.5).floor()
}
