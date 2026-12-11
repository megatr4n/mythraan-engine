use mythraan_math::{
    glam::{DMat3, DVec3},
    transform::Transform,
};
use thiserror::Error;

use crate::{BoxStartError, DropSimulation, FallError, FallingBox};

/// Why a group of boxes could not begin simulation.
#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum BoxGroupError {
    /// At least one body is required.
    #[error("Choose at least one prop to simulate.")]
    Empty,
    /// One input box could not be placed.
    #[error("Box {index}: {source}")]
    InvalidBox {
        /// Index in the input slice.
        index: usize,
        /// Failed pose check.
        source: BoxStartError,
    },
    /// Two input boxes already penetrate each other.
    #[error("Boxes {first} and {second} already overlap.")]
    Overlap {
        /// Index of the earlier box in the input slice.
        first: usize,
        /// Index of the later box in the input slice.
        second: usize,
    },
}

/// Dynamic cuboids in one fixed-step physics world with a static floor at Y = 0.
pub struct FallingBoxes(DropSimulation);

impl FallingBoxes {
    /// Starts with one body per input pose, in slice order and at zero velocity.
    ///
    /// # Errors
    ///
    /// Returns a [BoxGroupError] for an empty group, invalid pose, or initial overlap.
    pub fn new(transforms: &[Transform]) -> Result<Self, BoxGroupError> {
        if transforms.is_empty() {
            return Err(BoxGroupError::Empty);
        }
        let boxes: Vec<_> = transforms
            .iter()
            .enumerate()
            .map(|(index, &transform)| {
                FallingBox::validate(transform)
                    .map_err(|source| BoxGroupError::InvalidBox { index, source })?;
                Ok(OrientedBox::new(transform))
            })
            .collect::<Result<_, _>>()?;
        for (second, right) in boxes.iter().enumerate() {
            for (first, left) in boxes.iter().take(second).enumerate() {
                if left.penetrates(right) {
                    return Err(BoxGroupError::Overlap { first, second });
                }
            }
        }
        Ok(Self(DropSimulation::with_boxes(transforms)))
    }

    /// Advances every body by one 60 Hz tick in the same physics world.
    pub fn step(&mut self) {
        self.0.step();
    }

    /// Samples the body at the given input index between the last two ticks.
    ///
    /// # Errors
    ///
    /// Returns [FallError::InvalidPose] for an invalid index or blend, or if the solver failed.
    pub fn pose(&self, index: usize, alpha: f32) -> Result<Transform, FallError> {
        self.0.pose(index, alpha)
    }
}

struct OrientedBox {
    center: DVec3,
    axes: [DVec3; 3],
    half: DVec3,
}

impl OrientedBox {
    fn new(transform: Transform) -> Self {
        let rotation = DMat3::from_quat(transform.rotation.as_dquat().normalize());
        Self {
            center: transform.translation.as_dvec3(),
            axes: [rotation.x_axis, rotation.y_axis, rotation.z_axis],
            half: transform.scale.as_dvec3() * 0.5,
        }
    }

    fn radius(&self, axis: DVec3) -> f64 {
        DVec3::new(
            axis.dot(self.axes[0]),
            axis.dot(self.axes[1]),
            axis.dot(self.axes[2]),
        )
        .abs()
        .dot(self.half)
    }

    fn penetrates(&self, other: &Self) -> bool {
        let offset = other.center - self.center;
        // The authored transform and solver use f32. Scale contact slack by local box size.
        let slack =
            4.0 * f64::from(f32::EPSILON) * self.half.max_element().max(other.half.max_element());
        let overlaps = |axis: DVec3| {
            let length = axis.length();
            length <= f64::EPSILON
                || self.radius(axis) + other.radius(axis) - axis.dot(offset).abs() > slack * length
        };
        // The six face normals and nine edge cross products form the complete SAT test.
        self.axes.into_iter().chain(other.axes).all(overlaps)
            && self.axes.into_iter().all(|left| {
                other
                    .axes
                    .into_iter()
                    .all(|right| overlaps(left.cross(right)))
            })
    }
}
