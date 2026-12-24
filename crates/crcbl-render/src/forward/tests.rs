//! Unit tests for [`super::ForwardRenderer`].

mod atmosphere;
mod draw_pipelines;
mod effect_passes;
mod frame_blocks;
mod frame_extents;
mod geometry_paths;
mod harness;
mod instance_upload;
pub(super) mod lazy_content;
mod lazy_passes;
mod load_service;
mod materials;
mod mesh_variants;
mod page_reload;
mod partial_builds;
mod quality;
mod recording;
mod scene_description;
mod shadow_atlas;
mod shadow_reach;
mod skin_cull;
mod skinned;
mod upload_waits;
mod view_pipelines;

use super::*;
use crate::effects::{Antialiasing, EffectOverride};
use crate::scene::{
    DEMO_CUBE, DEMO_DUNES, DEMO_OPEN_BOX, DEMO_PYRAMID, DEMO_TEXTURED, DEMO_TINTED, DEMO_UNTINTED,
};
use crcbl_hal::null::{Event, NullInstance, ObjectKind, Recorder};
use crcbl_hal::{DeviceDesc, DrawIndirect, Features, Instance, QueueKind};
pub(super) use harness::*;
