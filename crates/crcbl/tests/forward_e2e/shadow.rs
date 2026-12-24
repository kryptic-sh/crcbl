//! Topic 18's shadow maps — the sun's cascades, a shadowed spot and a shadowed
//! point light — on whichever backend `CRCBL_GPU` names.
//!
//! # What this module exists to rule out
//!
//! **A shadow pass that renders nothing produces a frame that looks entirely
//! plausible.** Every surface is lit, no artifact appears anywhere, and a golden
//! blessed from that frame passes for ever. So does a pass that renders into a
//! map nothing ever samples. Neither is visible in a picture, which means a
//! golden image is exactly the wrong instrument here and the assertions below
//! are the right one:
//!
//! * `cascades::the_shadow_atlas_is_written_rather_than_left_at_its_clear_value` copies
//!   the atlas back and looks at the depth in it. The reversed-Z clear is `0.0`;
//!   a caster writes something above it. This is the assertion that separates
//!   "the cascades rendered" from "the cascades exist".
//! * `cascades::a_wall_darkens_the_floor_it_stands_on_and_the_sun_decides_which_half`
//!   is the other half — that the map is *sampled*, and that what it darkens
//!   moves when the light does. A shadow map can be perfectly written and read
//!   through a matrix that disagrees with the one it was rendered with; the
//!   result is a shadow in the wrong place, which only a comparison between two
//!   light directions catches.
//!
//! # The scene, and why it needs no geometry of its own
//!
//! The **cube** is the caster and the **open box's floor** is the receiver, both
//! meshes the engine already has. The cube hangs above and behind the box, the
//! sun comes in over one shoulder, and its shadow falls across one half of the
//! floor; reverse the sun and it falls across the other.
//!
//! The box's *walls* are deliberately not the caster, and the reason is worth
//! writing down because it is the first thing that was tried. Its five faces
//! point **inward**, so a sun outside the box sees every one of them from
//! behind — and the shadow pass rasterises with
//! [`CullMode::Back`](crcbl::hal::CullMode::Back) and, on a device with an
//! amplification stage, rejects clusters whose normal cone faces away from the
//! light. Both are correct for a closed caster and both discard a single-sided
//! wall, so the box casts nothing at all and the floor stayed uniformly lit.
//! That is a property of a single-sided material rather than a defect in the
//! scene: a double-sided one casts from both faces.
//!
//! The spot's scene is separate and its own section below says why: a light that
//! is not the sun needs a caster the *light* can see past and the *camera*
//! cannot, which the sun's overhead arrangement does not give.

mod atlas_view;
mod cascades;
mod casters;
mod filter;
mod harness;
mod pair;
mod point;
mod spot;
