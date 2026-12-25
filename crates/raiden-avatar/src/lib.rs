//! Offline avatar validation and fallback for raiden-health.
//!
//! This crate is the pure boundary between "a user picked a `.glb`" and
//! "Bevy should spawn it". It has no window, GPU or Bevy dependency, so every
//! fallback branch can be tested with `cargo test`:
//!
//! - the file is missing or unreadable;
//! - the GLB container or glTF JSON is corrupt;
//! - the skeleton is not a humanoid the squat demo can drive;
//! - the file is valid, in which case its bytes and bone mapping are returned.
//!
//! The app copies the returned bytes into its own asset cache and hands them to
//! Bevy's glTF loader. Bevy errors are treated as another fallback trigger.

mod builtin;
mod error;
mod glb;
mod loader;
mod skeleton;

pub mod springbone;
pub mod synthetic;

pub use builtin::{DEFAULT_AVATAR_CREDIT, DEFAULT_AVATAR_FILE_NAME, DEFAULT_AVATAR_GLB};
pub use error::AvatarError;
pub use glb::{ValidatedAvatar, validate_glb};
pub use loader::{
    AvatarLoadOutcome, AvatarLoadStatus, AvatarLoader, DEFAULT_MAX_AVATAR_BYTES, GlbAvatarLoader,
};
pub use skeleton::{BoneRole, CORE_BONES, REQUIRED_BONES, SkeletonProfile, classify_bone};

#[cfg(test)]
mod test_support {
    pub use crate::synthetic::minimal_glb;
}
