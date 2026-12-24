//! Posing and animation, pure maths (no GPU): the 1.2.7 character.js rig, skinfix.js delta mush,
//! shots.js camera moves and the framing / timing maths from app.js and video.js.
//!
//! Typical frame:
//! ```ignore
//! let mut rig = Rig::new(&model);
//! rig.clip = Some(clip.clone()); rig.time = t;
//! rig.apply_pose();                       // or rig.pose_from(Some(&clip), t, Some(Blend { .. }))
//! upload(rig.skin_matrices());            // GPU linear blend skinning
//! if rig.refine(settings.model.smooth) { draw(rig.refined_mesh()) } // "Smooth bends"
//! ```

pub mod analysis;
pub mod framing;
pub mod math;
pub mod rig;
pub mod shots;
pub mod skinfix;
pub mod video;

pub use analysis::{animations_showing, best_time, find_idle, loop_gap, pose_group, rank_poses, BestFrame, PoseGroup, Showing};
pub use framing::{angle_dir, frame_shot, Framing, ANGLES, FRAMINGS};
pub use rig::{Adjust, Arm, Blend, BoneInfo, Landmarks, Rig, Trs, SPREAD_DIRS};
pub use shots::{shot, shot_camera, HeightMap, Shot, ShotCamera, ShotFrame, ShotOptions, Subject, SHOTS};
pub use skinfix::SkinFix;
pub use video::{anim_at, measure, AnimAt, AnimEnd, VideoAnim, VideoTiming, Which};
