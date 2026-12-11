//! Versioned source data for Mythraan scenes.

#![forbid(unsafe_code)]

mod codec;
mod document;
mod file;
mod physics_mass;
mod physics_surface;
mod transform;

pub use codec::SceneCodecError;
pub use document::{
    SCENE_FORMAT_VERSION, SceneDocument, SceneObject, ScenePhysicsRole, SceneValidationError,
};
pub use file::SceneFileError;
pub use physics_mass::ScenePhysicsMass;
pub use physics_surface::ScenePhysicsSurface;
pub use transform::{LocalTransformRecord, TransformRecordError};

use mythraan_reflect::{RegisterTypeError, TypeRegistry};

/// Registers the field metadata for the scene document and its records.
///
/// # Errors
///
/// Returns a registration error if a record's type name collides.
pub fn register_scene_types(registry: &mut TypeRegistry) -> Result<(), RegisterTypeError> {
    registry.register::<SceneDocument>()?;
    registry.register::<SceneObject>()?;
    registry.register::<ScenePhysicsRole>()?;
    registry.register::<ScenePhysicsMass>()?;
    registry.register::<ScenePhysicsSurface>()?;
    registry.register::<LocalTransformRecord>()
}
