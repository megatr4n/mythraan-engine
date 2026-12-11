use mythraan_reflect::Reflect;
use serde::{Deserialize, Serialize};

/// Authored total mass of a prop in kilograms when it participates as Dynamic.
#[derive(Clone, Copy, Debug, PartialEq, Reflect, Deserialize, Serialize)]
#[serde(transparent)]
pub struct ScenePhysicsMass {
    kilograms: f32,
}

impl ScenePhysicsMass {
    /// Minimum supported explicit mass in kilograms.
    pub const MIN_KG: f32 = 0.1;
    /// Maximum supported explicit mass in kilograms.
    pub const MAX_KG: f32 = 100.0;

    /// Creates an explicit mass when it is finite and within 0.10 to 100 kg.
    #[must_use]
    pub fn new(kilograms: f32) -> Option<Self> {
        (Self::MIN_KG..=Self::MAX_KG)
            .contains(&kilograms)
            .then_some(Self { kilograms })
    }

    /// Returns the authored total mass in kilograms.
    #[must_use]
    pub const fn kilograms(self) -> f32 {
        self.kilograms
    }
}
