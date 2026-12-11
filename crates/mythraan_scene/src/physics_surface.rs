use mythraan_reflect::Reflect;
use serde::{Deserialize, Serialize};

/// Authored contact coefficients for a prop when it is simulated as Dynamic.
#[derive(Clone, Copy, Debug, PartialEq, Reflect, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ScenePhysicsSurface {
    friction: f32,
    restitution: f32,
}

impl Default for ScenePhysicsSurface {
    fn default() -> Self {
        Self {
            friction: 0.5,
            restitution: 0.0,
        }
    }
}

impl ScenePhysicsSurface {
    /// Creates a surface when both coefficients are finite and in the range 0 to 1.
    #[must_use]
    pub fn new(friction: f32, restitution: f32) -> Option<Self> {
        let surface = Self {
            friction,
            restitution,
        };
        surface.invalid_field().is_none().then_some(surface)
    }

    /// Returns the authored friction coefficient.
    #[must_use]
    pub const fn friction(self) -> f32 {
        self.friction
    }

    /// Returns the authored restitution coefficient.
    #[must_use]
    pub const fn restitution(self) -> f32 {
        self.restitution
    }

    pub(super) fn invalid_field(self) -> Option<&'static str> {
        [
            (self.friction, "friction"),
            (self.restitution, "restitution"),
        ]
        .into_iter()
        .find_map(|(value, field)| (!(0.0..=1.0).contains(&value)).then_some(field))
    }
}
