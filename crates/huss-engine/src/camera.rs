//! Orbit camera around the character (replaces three.js OrbitControls).

use glam::{Mat4, Vec3};

#[derive(Debug, Clone, Copy)]
pub struct Orbit {
    pub target: Vec3,
    /// Radians around +Y; 0 looks at the character's front (+Z).
    pub yaw: f32,
    /// Radians up from the horizon.
    pub pitch: f32,
    pub distance: f32,
    /// Lens focal length in mm (35 mm full frame, 24 mm tall), 1.2.7 default 70.
    pub focal: f32,
    /// Size of the subject, for clip planes and pan speed.
    pub radius: f32,
}

impl Default for Orbit {
    fn default() -> Self {
        Self {
            target: Vec3::ZERO,
            yaw: 0.0,
            pitch: 0.05,
            distance: 500.0,
            focal: 70.0,
            radius: 100.0,
        }
    }
}

impl Orbit {
    pub fn fov_y(&self) -> f32 {
        2.0 * (12.0 / self.focal).atan()
    }

    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(sy * cp, sp, cy * cp) * self.distance
    }

    pub fn view(&self) -> Mat4 {
        look_at(self.eye(), self.target, Vec3::Y)
    }

    pub fn proj(&self, aspect: f32) -> Mat4 {
        let near = (0.05 * self.distance).min(0.05 * self.radius).max(0.01);
        let far = (self.distance + 12.0 * self.radius) * 4.0;
        perspective(self.fov_y(), aspect, near, far)
    }

    /// Frames a box so it fills the view height with a little room ("Full body").
    pub fn frame(&mut self, min: Vec3, max: Vec3, aspect: f32) {
        let size = max - min;
        self.radius = (size.length() * 0.5).max(1e-3);
        self.target = (min + max) * 0.5;
        let half_h = size.y * 0.5 * 1.12;
        let half_w = size.x.max(size.z) * 0.5 * 1.12;
        let t = (self.fov_y() * 0.5).tan();
        let need = (half_h / t).max(half_w / (t * aspect.max(0.1)));
        self.distance = need + size.z * 0.5;
    }

    pub fn rotate(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx;
        self.pitch = (self.pitch + dy).clamp(-1.5, 1.5);
    }

    pub fn zoom(&mut self, factor: f32) {
        self.distance = (self.distance * factor).clamp(self.radius * 0.05, self.radius * 60.0);
    }

    /// Moves the target in the view plane; dx/dy are fractions of the view height.
    pub fn pan(&mut self, dx: f32, dy: f32) {
        let view_h = 2.0 * self.distance * (self.fov_y() * 0.5).tan();
        let v = self.view().inverse();
        let right = v.x_axis.truncate();
        let up = v.y_axis.truncate();
        self.target += (-right * dx + up * dy) * view_h;
    }
}

/// Right-handed view matrix (camera looks down -Z).
pub fn look_at(eye: Vec3, target: Vec3, up: Vec3) -> Mat4 {
    let f = (target - eye).normalize();
    let s = f.cross(up).normalize();
    let u = s.cross(f);
    Mat4::from_cols(
        glam::Vec4::new(s.x, u.x, -f.x, 0.0),
        glam::Vec4::new(s.y, u.y, -f.y, 0.0),
        glam::Vec4::new(s.z, u.z, -f.z, 0.0),
        glam::Vec4::new(-s.dot(eye), -u.dot(eye), f.dot(eye), 1.0),
    )
}

/// Right-handed perspective with WebGPU's 0..1 depth range.
pub fn perspective(fov_y: f32, aspect: f32, near: f32, far: f32) -> Mat4 {
    let h = 1.0 / (fov_y * 0.5).tan();
    let w = h / aspect;
    let r = far / (near - far);
    Mat4::from_cols(
        glam::Vec4::new(w, 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, h, 0.0, 0.0),
        glam::Vec4::new(0.0, 0.0, r, -1.0),
        glam::Vec4::new(0.0, 0.0, r * near, 0.0),
    )
}

/// Right-handed orthographic projection with WebGPU's 0..1 depth (near -> 0, far -> 1).
pub fn orthographic(left: f32, right: f32, bottom: f32, top: f32, near: f32, far: f32) -> Mat4 {
    let rl = 1.0 / (right - left);
    let tb = 1.0 / (top - bottom);
    let r = 1.0 / (near - far);
    Mat4::from_cols(
        glam::Vec4::new(2.0 * rl, 0.0, 0.0, 0.0),
        glam::Vec4::new(0.0, 2.0 * tb, 0.0, 0.0),
        glam::Vec4::new(0.0, 0.0, r, 0.0),
        glam::Vec4::new(-(right + left) * rl, -(top + bottom) * tb, r * near, 1.0),
    )
}
