//! Skeletal animation: clip sampling, joint palettes, and the state machine
//! above them. [`ragdoll`] reconstructs skeletal poses from rigid bodies at
//! the animation-to-physics handoff.
//!
//! The animation evaluation stack recorded in `docs/notes/simulation.md` (_What
//! the deleted 17-animation plan left behind_) — its clip-sampling step, the
//! palette the stack ends at, and the blending above them; two-bone IK
//! ([`ik`]), the one post op a caller has asked for, by EW, whose character rig
//! is to place its hands with it; and the state machine ([`machine`]) with its
//! animation events and root motion, which `apps/puppet`'s idle, run and jump
//! are the consumer of. There is no GPU skinning here — the skinning dispatch
//! is `crcbl-render`'s (`skinning.rs`), and it takes a [`Palette`] this crate
//! produced. Blend layers, masks, additive layers, 2D blend spaces and the
//! remaining post ops (sockets, look-at) are not here;
//! `docs/backlog/anim-state-machine-gaps.md` carries them.
//!
//! ```text
//! Skeleton   joints in palette order — parent index, inverse bind, rest pose
//! Clip       channels of keyframes over that skeleton
//! Pose       one local Trs per joint, the result of sampling a clip
//! Palette    those composed down the hierarchy and folded against the binds
//!
//! blend_into      two poses mixed by weight, rotations along the shorter arc
//! BlendSpace1d    clips on one axis — idle, walk, run — picked by speed
//!
//! rotate_joint    one joint turned by a rotation spelled in model space
//! rotate_joints   several of those in order, for one palette update
//! solve_two_bone  a limb's end put on a target, bent towards a pole
//!
//! StateMachine    the RON asset: states, transitions, parameters, events
//! Machine         that asset bound to its clips; steps a MachineState
//! MachineState    one character's state, time, fade and parameters — POD
//! Sampler         a MachineState becomes a Pose, root motion stripped
//! ```
//!
//! # A frame
//!
//! ```
//! use crcbl_anim::{Channel, Clip, Interpolation, Joint, Palette, Pose, Skeleton, Track, Trs};
//! use glam::{Mat4, Quat, Vec3};
//!
//! let skeleton = Skeleton::new(vec![
//!     Joint { parent: None, inverse_bind: Mat4::IDENTITY, rest: Trs::IDENTITY },
//!     Joint {
//!         parent: Some(0),
//!         inverse_bind: Mat4::from_translation(Vec3::new(0.0, -2.0, 0.0)),
//!         rest: Trs { translation: Vec3::new(0.0, 2.0, 0.0), ..Trs::IDENTITY },
//!     },
//! ])?;
//!
//! let spin = Channel::new(
//!     0,
//!     vec![0.0, 1.0],
//!     Interpolation::Linear,
//!     Track::Rotation(vec![Quat::IDENTITY, Quat::from_rotation_z(std::f32::consts::PI)]),
//! )?;
//! let clip = Clip::new(vec![spin]);
//!
//! // Built once, refilled every frame: sampling allocates nothing.
//! let mut pose = Pose::new(&skeleton);
//! let mut palette = Palette::new(&skeleton);
//!
//! clip.sample_into(0.5, &skeleton, &mut pose);
//! palette.compute(&skeleton, &pose);
//! assert_eq!(palette.matrices().len(), skeleton.len());
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```
//!
//! # This crate does not import glTF
//!
//! It depends on `glam`, and on `serde` and `ron` for the state machine's file
//! format — in particular not on `crcbl-scene`, which is where the glTF parse
//! lives. `crates/crcbl-scene/src/gltf_import.rs`
//! hands out `GltfSkin`, `GltfClip` and `GltfChannel`; turning those into a
//! [`Skeleton`] and a [`Clip`] is index bookkeeping that belongs to whoever
//! holds both, and a *second* consumer needing the same conversion is what
//! would justify extracting it. Meanwhile the arrow that is not here is what
//! keeps a glTF parser out of a browser build that only plays cooked clips.
//!
//! The maths, though, is glTF's, because the source format is: every formula
//! below is checked against the 2.0 specification and quoted where it is
//! implemented. Section numbers in the doc comments are that document's —
//! §3.7.3.2 Transformations, §3.7.4 Skins, and Appendix C on the interpolation
//! modes.
//!
//! # Determinism
//!
//! None is claimed for pose evaluation. The animation rules in
//! `docs/notes/simulation.md` put it on the client — pose math is client
//! presentation and free to vary — and this crate is `f32` throughout, with a
//! slerp that goes through a transcendental. A pose belongs in no tick hash.
//!
//! **The state machine's stepping is the exception**: it is the server's, and
//! it is deterministic by construction — see [`machine`] for why, and for the
//! field-by-field hash of [`MachineState`] that folds into a tick hash.

pub mod blend;
pub mod clip;
pub mod ik;
pub mod machine;
pub mod palette;
pub mod ragdoll;
pub mod sample;
pub mod skeleton;
pub mod trs;

pub use blend::{Blend, BlendSpace1d, BlendSpaceError, blend_into};
pub use clip::{Channel, Clip, ClipError, Interpolation, Track};
pub use ik::{
    FRAME_TOLERANCE, IkError, IkInput, PARALLEL_TOLERANCE, rotate_joint, rotate_joints,
    solve_two_bone,
};
pub use machine::{
    Advance, BoolParam, EventId, Fade, FloatParam, MAX_PARAMETERS, Machine, MachineError,
    MachineState, ParameterKind, Sampler, Span, StateId, StateMachine, TriggerParam,
};
pub use palette::Palette;
pub use sample::Pose;
pub use skeleton::{Joint, Skeleton, SkeletonError};
pub use trs::Trs;
