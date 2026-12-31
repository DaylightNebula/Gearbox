use std::{collections::LinkedList, f32::consts::PI};

use ahash::AHashMap;
use anarchy::Component;
use getset::Getters;
use anarchy::{Query, Res, SystemPin, pin};
use gearbox_core::{RenderDeltaTime, Transform, system};
use gearbox_asset::{AssetVault, Handle};
use magician_vgpu::glam::{Mat4, Quat, Vec3};

use crate::{data::{Animation, Interpolation, ModelBone, PreProcessAnimation}, model::SkeletalMesh, vault::SkeletalMeshVaultPlugin};

pub mod vault;

pub use vault::*;

/// A basic animator that allows for low level control of the current animation
/// state of a `SkeletalMesh` or anything else that uses this `Animator`.
#[derive(Getters, Component)]
#[getset(get = "pub")]
pub struct Animator {
    animations: AHashMap<String, Animation>,
    load_queue: LinkedList<Handle<AnimationSet>>,
    state: Option<AnimatorState>
}

impl std::fmt::Debug for Animator {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Animator")
            .field("animations", &self.animations.keys().collect::<Vec<_>>())
            .field("queued", &self.load_queue.len())
            .field("state", &self.state)
            .finish()
    }
}

/// The general animation state of the `Animator`.
#[derive(Debug)]
pub struct AnimatorState {
    animation: String,
    /// Seconds played, advanced by `RenderDeltaTime` each frame.
    time: f32,
    is_looping: bool
}

impl Animator {
    /// Create a new `Animator` from the raw animation and state data.
    pub fn from_raw(
        animations: AHashMap<String, Animation>,
        state: Option<AnimatorState>
    ) -> Self {
        Self {
            animations,
            load_queue: LinkedList::new(),
            state
        }
    }

    /// Create a new empty animator with no animations.
    pub fn empty() -> Self {
        Self {
            animations: AHashMap::default(),
            load_queue: LinkedList::new(),
            state: None
        }
    }

    /// Create a new `Animator` for a `SkeletalMesh` and a map of `PreProcessAnimation`.
    /// This allows animations from any source to be applied to any `SkeletalMesh`.  The
    /// mesh provided should at a minimum be using the same skeleton as the object this
    /// `Animator` will be applied too.
    pub fn new(
        mesh: &SkeletalMesh,
        animations: &AHashMap<String, PreProcessAnimation>
    ) -> Self {
        let animations = animations.into_iter()
            .map(|(id, pre_process)| (id.clone(), Animation::from_preprocessed_animation(&pre_process, mesh.node_id_map(), true)))
            .collect::<AHashMap<_, _>>();

        Self {
            animations,
            load_queue: LinkedList::new(),
            state: None
        }
    }

    /// Queue an animation set to be added to this animator.  If an animation from this set is played
    /// before the animation is loaded, no animation will play until it is loaded.
    pub fn load_animations(
        &mut self,
        handle: Handle<AnimationSet>
    ) {
        self.load_queue.push_back(handle);
    }

    /// Add an animation to this `Animator`.
    pub fn add_animation(
        &mut self,
        id: impl Into<String>,
        animation: Animation
    ) {
        self.animations.insert(id.into(), animation);
    }

    /// Add a `PreProcessAnimation` to this `Animator`.  The given mesh should 
    /// at a minimum be using a similar skeleton to the mesh that this `Animator` 
    /// will be applied too.
    pub fn add_preprocessed_animation(
        &mut self,
        mesh: &SkeletalMesh,
        id: impl Into<String>,
        animation: PreProcessAnimation
    ) {
        self.animations.insert(id.into(), Animation::from_preprocessed_animation(&animation, mesh.node_id_map(), true));
    }

    /// Add an iterator of `Animation`s to this `Animator`.
    pub fn add_animations(
        &mut self,
        iter: impl Iterator<Item = (String, Animation)>
    ) {
        self.animations.extend(iter);
    }

    /// Add an iterator of `PreProcessAnimation`s to this `Animator`.  The 
    /// given mesh should at a minimum be using a similar skeleton to the 
    /// mesh that this `Animator` will be applied too.
    pub fn add_preprocessed_animations(
        &mut self,
        mesh: &SkeletalMesh,
        iter: impl Iterator<Item = (String, PreProcessAnimation)>
    ) {
        self.animations.extend(
            iter.map(|(id, pre_process)| {
                (
                    id,
                    Animation::from_preprocessed_animation(&pre_process, mesh.node_id_map(), true)
                )
            })
        );
    }

    /// Play a specific animation associated with the given ID.  If no animation
    /// with the given ID exists, no animation will play.  The `looping` flag
    /// determines if the animation should loop or should stop when the animation 
    /// is over.
    pub fn play(&mut self, anim_id: impl Into<String>, looping: bool) {
        self.state = Some(AnimatorState { 
            animation: anim_id.into(), 
            time: 0.0,
            is_looping: looping 
        })
    }

    /// Stop any active animations in this `Animator`.
    pub fn stop(&mut self) {
        self.state = None;
    }

    /// Internal function to drain and load the animation `load_queue`.  `AnimationSet` handles may
    /// be added back to the `load_queue` if the animations where not loaded into the vault yet.
    pub(crate) fn exec_anim_queue(&mut self, vault: &AnimationVault, parent: &SkeletalMesh) {
        // drain and load all queued animation handles
        let anim_handles = self.load_queue.clone();
        self.load_queue.clear();
        for handle in anim_handles.into_iter() {
            // get animations, add back to load queue on fail (implied not loaded yet)
            let Some(animations) = vault.get(&handle) else {
                self.load_queue.push_back(handle);
                continue;
            };

            for (anim_id, anim) in animations.iter() {
                let anim = Animation::from_preprocessed_animation(&anim, parent.node_id_map(), true);
                self.animations.insert(anim_id.clone(), anim);
            }
        }
    }

    /// Internal function for calculation the transform matrices of each `ModelBone`
    /// in a `SkeletalMesh` during rendering.  Takes all of the mesh's top-level bones, as its skin
    /// can use joints from any of them.  The matrices are indexed by node id.
    pub(crate) fn animate(&mut self, bones: &[ModelBone]) -> Option<Vec<Mat4>> {
        // get animation, animation state, and run time
        let Some(state) = self.state.as_ref() else { return None };
        let Some(animation) = self.animations.get(&state.animation) else { return None };
        let anim_time = state.time;

        // is not looping and the animation is over, cancel it
        if !state.is_looping && anim_time > animation.length {
            self.state = None;
            return None;
        }

        // loop the time, poses have no length to loop over
        let time = if animation.length > 0.0 { anim_time % animation.length } else { 0.0 };

        // animate bone matrices
        let mut nodes = Vec::new();
        for bone in bones {
            animate_matrices(&mut nodes, bone, animation, &Mat4::IDENTITY, time);
        }
        return Some(nodes);
    }
}

/// Render system that advances every playing `Animator` by `RenderDeltaTime`, so playback
/// follows the app's clock (and is repeatable with a fixed time step).
#[system(SkeletalMeshVaultPlugin, Render, pin(SystemPin::Start))]
pub fn advance_animators(mut animators: Query<&'static mut Animator>, delta_time: Res<RenderDeltaTime>) {
    while let Some((_id, mut animator)) = animators.next().unwrap() {
        if let Some(state) = animator.state.as_mut() { state.time += delta_time.0; }
    }
}

/// For each node in the node tree, its global matrix is added to the node_matrices list
pub fn animate_matrices(
    node_matrices: &mut Vec<Mat4>,
    node: &ModelBone,
    animation: &Animation,
    parent: &Mat4,
    time: f32
) {
    // calculate animated matrix, falling back to the node's authored rest pose
    // (not identity) for anything that isn't animated - this keeps
    // unanimated attachment nodes (props parented to a bone) at their correct
    // offset instead of snapping to their parent bone's origin.
    let local_matrix = animation.channels
        .get(&(node.id as usize)).map(|channel| {
            let (rest_scale, rest_rotation, rest_translation) = node.transform.to_scale_rotation_translation();
            let translation = channel.positions
                .as_ref()
                .and_then(|(a, b, c)| compute_vector_interpolation(a, b, c, time))
                .unwrap_or(rest_translation);
            let rotation = channel.rotations
                .as_ref()
                .and_then(|(a, b, c)| compute_rotation_interpolation(a, b, c, time))
                .unwrap_or(rest_rotation);
            let scale = channel.scale
                .as_ref()
                .and_then(|(a, b, c)| compute_vector_interpolation(a, b, c, time))
                .unwrap_or(rest_scale);

            Transform::new(translation, rotation, scale).as_matix()
        }).unwrap_or(node.transform);

    // calculate final matrix
    let matrix = parent * local_matrix;

    // animate children
    for node in &node.children {
        animate_matrices(node_matrices, node, animation, &matrix, time);
    }

    // save bone
    if node.id as usize >= node_matrices.len() {
        node_matrices.resize(node.id as usize + 1, Mat4::IDENTITY);
    }
    node_matrices[node.id as usize] = matrix;
}

/// Gets the before and after frame using the timing array
/// The frames are selected at the same indices that the given time value is between in the timing array
/// Times before the first frame or after the last one hold that frame
/// 
/// Returns (the before frame, the after frame, the time in the frame as a percentage), or `None` if there are no frames
fn get_timed_first_last<'a, T>(
    timing: &[f32],
    values: &'a [T],
    time: f32
) -> Option<(&'a T, &'a T, f32)> {
    // get indices, both are the same frame when outside of the timing array
    let next_idx = timing.partition_point(|frame| *frame <= time);
    let first_idx = next_idx.saturating_sub(1);
    let last_idx = next_idx.min(timing.len().checked_sub(1)?);

    // get how far between the frames the time is
    let length = timing[last_idx] - timing[first_idx];
    let percent = if length > 0.0 { (time - timing[first_idx]) / length } else { 0.0 };

    // compile results
    Some((values.get(first_idx)?, values.get(last_idx)?, percent))
}

/// Computes the animated interpolation of a list of vectors, `None` if there are no keyframes
fn compute_vector_interpolation(
    interpolation: &Interpolation,
    timing: &[f32],
    vectors: &[Vec3],
    time: f32
) -> Option<Vec3> {
    let (first, last, time) = get_timed_first_last(timing, vectors, time)?;

    // return interpolated vectors
    Some(match interpolation {
        Interpolation::Linear => (*first * (1.0 - time)) + (*last * time),
        Interpolation::Wave => {
            let time = ((time - 0.5) * PI).sin() * 0.5 + 0.5;
            (*first * (1.0 - time)) + (*last * time)
        },
        Interpolation::Step => *first
    })
}

/// Computes the animated interpolation of a list of quaternion, `None` if there are no keyframes
fn compute_rotation_interpolation(
    interpolation: &Interpolation,
    timing: &[f32],
    rotations: &[Quat],
    time: f32
) -> Option<Quat> {
    let (first, last, time) = get_timed_first_last(timing, rotations, time)?;

    // return interpolated rotations
    // https://registry.khronos.org/glTF/specs/2.0/glTF-2.0.html#appendix-c-interpolation
    Some(match interpolation {
        Interpolation::Linear => first.slerp(*last, time),
        Interpolation::Wave => {
            // calculate time values then slerp the final rotation
            let time = ((time - 0.5) * PI).sin() * 0.5 + 0.5;
            first.slerp(*last, time)
        },
        Interpolation::Step => *first
    })
}

#[cfg(test)]
mod tests {
    use std::f32::consts::FRAC_PI_2;

    use crate::data::Channel;

    use super::*;

    /// Makes a bone 1 up from its parent, which is node 0.
    fn bone() -> ModelBone {
        ModelBone { id: 0, transform: Mat4::from_translation(Vec3::Y), mesh: None, children: vec![] }
    }

    /// Makes an animation of `length` seconds that moves node 0 along X, with a key at each `(time, x)`.
    fn slide(interpolation: Interpolation, length: f32, keys: &[(f32, f32)]) -> Animation {
        let times = keys.iter().map(|(time, _)| *time).collect();
        let positions = keys.iter().map(|(_, x)| Vec3::X * *x).collect();
        let channel = Channel { id: 0, positions: Some((interpolation, times, positions)), rotations: None, scale: None };
        Animation { name: None, channels: AHashMap::from_iter([(0, channel)]), length }
    }

    /// Makes an animator playing `animation`, `time` seconds in.
    fn playing(animation: Animation, time: f32, is_looping: bool) -> Animator {
        let state = AnimatorState { animation: "slide".into(), time, is_looping };
        Animator::from_raw(AHashMap::from_iter([("slide".into(), animation)]), Some(state))
    }

    /// Gets where `animation` puts node 0 at `time`.
    fn position(animation: &Animation, time: f32) -> Vec3 {
        let mut nodes = Vec::new();
        animate_matrices(&mut nodes, &bone(), animation, &Mat4::IDENTITY, time);
        nodes[0].w_axis.truncate()
    }

    #[test]
    fn keyframes_are_interpolated() {
        let keys = [(0.0, 0.0), (1.0, 4.0), (2.0, 0.0)];
        for (interpolation, time, x) in [
            (Interpolation::Linear, 0.0, 0.0),
            (Interpolation::Linear, 0.25, 1.0),
            (Interpolation::Linear, 1.5, 2.0),
            (Interpolation::Step, 0.99, 0.0),
            (Interpolation::Step, 1.0, 4.0),
            (Interpolation::Wave, 0.5, 2.0),
            (Interpolation::Wave, 1.0, 4.0)
        ] {
            let actual = position(&slide(interpolation, 2.0, &keys), time).x;
            assert!((actual - x).abs() < 1e-5, "{interpolation:?} at {time}: {actual}, not {x}");
        }
    }

    #[test]
    fn children_follow_their_animated_parent() {
        let mut parent = bone();
        parent.children = vec![ModelBone { id: 1, ..bone() }];
        let channel = Channel {
            id: 0,
            positions: Some((Interpolation::Linear, vec![0.0, 1.0], vec![Vec3::X; 2])),
            rotations: Some((Interpolation::Linear, vec![0.0, 1.0], vec![Quat::IDENTITY, Quat::from_rotation_z(FRAC_PI_2 * 2.0 - 0.01)])),
            scale: None
        };
        let animation = Animation { name: None, channels: AHashMap::from_iter([(0, channel)]), length: 1.0 };

        // halfway, the parent has turned about 90 degrees, so the child is to its left
        let mut nodes = Vec::new();
        animate_matrices(&mut nodes, &parent, &animation, &Mat4::IDENTITY, 0.5);
        assert!(nodes[1].w_axis.truncate().abs_diff_eq(Vec3::ZERO, 0.01), "{}", nodes[1]);
    }

    #[test]
    fn looping_animations_repeat_and_others_stop() {
        let animation = || slide(Interpolation::Linear, 1.0, &[(0.0, 0.0), (1.0, 4.0)]);

        // 1.25 seconds in is 0.25 seconds into the second loop
        let mut looping = playing(animation(), 1.25, true);
        let nodes = looping.animate(&[bone()]).unwrap();
        assert!((nodes[0].w_axis.x - 1.0).abs() < 1e-5);

        let mut once = playing(animation(), 0.25, false);
        assert!(once.animate(&[bone()]).is_some());
        let mut finished = playing(animation(), 1.25, false);
        assert!(finished.animate(&[bone()]).is_none());
        assert!(finished.state().is_none());
    }

    #[test]
    fn all_top_level_bones_are_animated_together() {
        // FBX files keep the skeleton and the meshes in separate top-level nodes
        let mesh = ModelBone { id: 1, ..bone() };
        let mut animator = playing(slide(Interpolation::Linear, 1.0, &[(0.0, 0.0), (1.0, 4.0)]), 0.5, true);
        let nodes = animator.animate(&[bone(), mesh]).unwrap();

        assert_eq!(nodes.len(), 2);
        assert_eq!(nodes[0].w_axis.truncate(), Vec3::X * 2.0);
        assert_eq!(nodes[1].w_axis.truncate(), Vec3::Y);
    }

    #[test]
    fn unknown_animations_do_not_play() {
        let mut animator = playing(slide(Interpolation::Linear, 1.0, &[(0.0, 0.0), (1.0, 4.0)]), 0.0, true);
        animator.play("missing", true);
        assert!(animator.animate(&[bone()]).is_none());
    }

    #[test]
    fn single_keyframe_poses_are_held() {
        let mut animator = playing(slide(Interpolation::Linear, 0.0, &[(0.0, 4.0)]), 0.5, true);
        let nodes = animator.animate(&[bone()]).unwrap();
        assert_eq!(nodes[0].w_axis.x, 4.0);
    }

    #[test]
    fn channels_that_start_late_hold_their_first_keyframe() {
        let animation = slide(Interpolation::Linear, 2.0, &[(1.0, 4.0), (2.0, 8.0)]);
        assert_eq!(position(&animation, 0.5).x, 4.0);
    }

    #[test]
    fn channels_that_end_early_hold_their_last_keyframe() {
        let animation = slide(Interpolation::Linear, 2.0, &[(0.0, 0.0), (1.0, 4.0)]);
        assert_eq!(position(&animation, 1.5).x, 4.0);
    }

    #[test]
    fn properties_without_keyframes_keep_the_rest_pose() {
        // only the rotation is animated, so the bone should stay 1 up
        let channel = Channel {
            id: 0,
            positions: None,
            rotations: Some((Interpolation::Linear, vec![0.0, 1.0], vec![Quat::IDENTITY; 2])),
            scale: None
        };
        let animation = Animation { name: None, channels: AHashMap::from_iter([(0, channel)]), length: 1.0 };
        assert_eq!(position(&animation, 0.5), Vec3::Y);
    }
}
