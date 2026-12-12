use mythraan_math::{
    glam::{DMat3, DVec3, Quat, Vec3},
    transform::Transform,
};
use rapier3d::{
    parry::query,
    prelude::{ColliderMassProps, Cuboid, Pose},
};
use thiserror::Error;

use crate::{
    BoxStartError, DropSimulation, FallError, FallingBox, Friction, PreviewBody, PreviewGeometry,
    PreviewGeometryBody, PreviewMass, Restitution, box_drop::validate_geometry,
};

#[cfg(test)]
#[path = "fixed_tests.rs"]
mod fixed_tests;

#[cfg(test)]
#[path = "lift_tests.rs"]
mod lift_tests;

#[cfg(test)]
#[path = "mass_tests.rs"]
mod mass_tests;

#[cfg(test)]
#[path = "sphere_tests.rs"]
mod sphere_tests;

#[cfg(test)]
#[path = "capsule_tests.rs"]
mod capsule_tests;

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

/// How an authored cuboid participates in a physics preview.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BoxMotion {
    /// Moves under gravity and responds to contacts.
    Dynamic,
    /// Serves as a fixed obstacle at its authored transform.
    Static,
}

/// Per-body contact settings for a dynamic preview collider.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PreviewSurface {
    /// How much the body rebounds along the contact normal.
    pub restitution: Restitution,
    /// How strongly the body resists tangential sliding.
    pub friction: Friction,
}

/// Settings applied when a preview cuboid participates as Dynamic.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PreviewBodySettings {
    /// Contact coefficients for the collider.
    pub surface: PreviewSurface,
    /// Explicit total mass. `None` uses the cuboid's unit-density mass.
    pub mass: Option<PreviewMass>,
}

/// A preview collider expressed in world units without backend types.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewCuboid {
    /// Center in world space.
    pub center: Vec3,
    /// Rotation from box space to world space.
    pub rotation: Quat,
    /// Positive half-extents in local box space.
    pub half_extents: Vec3,
}

impl PreviewCuboid {
    pub(crate) fn from_valid_transform(transform: Transform) -> Self {
        Self {
            center: transform.translation,
            rotation: transform.rotation,
            half_extents: transform.scale * 0.5,
        }
    }
}

impl BoxMotion {
    /// Describes the collider this role would build at the authored transform.
    ///
    /// # Errors
    ///
    /// Returns the same error as [`Self::validate`] for an invalid starting pose.
    pub fn cuboid(self, transform: Transform) -> Result<PreviewCuboid, BoxStartError> {
        self.validate(transform)?;
        Ok(PreviewCuboid::from_valid_transform(transform))
    }

    /// Checks whether a transform is valid for this role.
    ///
    /// # Errors
    ///
    /// Returns the geometry error or, for a dynamic prop, a floor or mass error.
    pub fn validate(self, transform: Transform) -> Result<(), BoxStartError> {
        match self {
            Self::Dynamic => FallingBox::validate(transform),
            Self::Static => validate_geometry(transform).map(|_| ()),
        }
    }
}

/// Why a mixed group of boxes could not start.
#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum BoxPreviewError {
    /// Every preview needs at least one moving participant.
    #[error("Choose at least one Dynamic prop to start simulation.")]
    NoDynamicBody,
    /// One of the group's transforms or pairs was rejected.
    #[error(transparent)]
    Group(#[from] BoxGroupError),
}

/// Dynamic cuboids and optional obstacles in one world with a static floor at Y = 0.
pub struct FallingBoxes(DropSimulation);

impl FallingBoxes {
    /// Starts with one body per input pose, in slice order and at zero velocity.
    ///
    /// # Errors
    ///
    /// Returns a [BoxGroupError] for an empty group, invalid pose, or initial overlap.
    pub fn new(transforms: &[Transform]) -> Result<Self, BoxGroupError> {
        let inputs = transforms.iter().map(|&pose| {
            (
                pose,
                BoxMotion::Dynamic,
                PreviewBodySettings::default(),
                PreviewGeometry::Cuboid,
            )
        });
        validate_group(inputs.clone())?;
        Ok(Self(DropSimulation::with_platform(inputs, None)))
    }

    /// Starts one world with dynamic bodies and fixed colliders in input order.
    ///
    /// # Errors
    ///
    /// Returns a [BoxPreviewError] for an invalid group or a group without a dynamic body.
    pub fn with_bodies(bodies: &[(Transform, BoxMotion)]) -> Result<Self, BoxPreviewError> {
        Self::preview(
            bodies
                .iter()
                .map(|&(pose, motion)| (pose, motion, PreviewBodySettings::default())),
            None,
        )
    }

    /// Replaces one `Static` slot with a platform that rises one metre after two seconds.
    ///
    /// The platform takes two seconds to rise and then holds its height. Its pose
    /// can be sampled by input index in the same way as a dynamic body.
    ///
    /// # Errors
    ///
    /// Returns [`BoxPreviewError`] for an invalid group, an invalid lift slot or pose,
    /// or a group without a dynamic body.
    pub fn with_lift(
        bodies: &[(Transform, BoxMotion)],
        lift_index: usize,
    ) -> Result<Self, BoxPreviewError> {
        Self::preview(
            bodies
                .iter()
                .map(|&(pose, motion)| (pose, motion, PreviewBodySettings::default())),
            Some(lift_index),
        )
    }

    /// Starts a preview with per-body restitution. Only Dynamic bodies use their coefficient.
    ///
    /// The optional lift index selects a Static body to drive with the lift preset.
    /// Input order is preserved when sampling poses.
    ///
    /// # Errors
    ///
    /// Returns [`BoxPreviewError`] for invalid bodies, overlap, or an invalid lift.
    pub fn with_restitution(
        bodies: &[(Transform, BoxMotion, Restitution)],
        lift_index: Option<usize>,
    ) -> Result<Self, BoxPreviewError> {
        Self::preview(
            bodies.iter().map(|&(pose, motion, restitution)| {
                let surface = PreviewSurface {
                    restitution,
                    ..PreviewSurface::default()
                };
                (
                    pose,
                    motion,
                    PreviewBodySettings {
                        surface,
                        ..PreviewBodySettings::default()
                    },
                )
            }),
            lift_index,
        )
    }

    /// Starts a preview with contact settings for each Dynamic body.
    ///
    /// Static bodies, including an optional lift, retain the default contact
    /// settings. Input order is preserved when sampling poses.
    ///
    /// # Errors
    ///
    /// Returns [`BoxPreviewError`] for invalid bodies, overlap, or an invalid lift.
    pub fn with_surfaces(
        bodies: &[(Transform, BoxMotion, PreviewSurface)],
        lift_index: Option<usize>,
    ) -> Result<Self, BoxPreviewError> {
        Self::preview(
            bodies.iter().map(|&(pose, motion, surface)| {
                (
                    pose,
                    motion,
                    PreviewBodySettings {
                        surface,
                        ..PreviewBodySettings::default()
                    },
                )
            }),
            lift_index,
        )
    }

    /// Starts one world with per-body settings and an optional Static slot driven as a lift.
    ///
    /// Input order is preserved. Only Dynamic bodies use the supplied settings.
    ///
    /// # Errors
    ///
    /// Returns [`BoxPreviewError`] for invalid bodies, overlap, or an invalid lift.
    pub fn with_body_settings(
        bodies: &[(Transform, BoxMotion, PreviewBodySettings)],
        lift_index: Option<usize>,
    ) -> Result<Self, BoxPreviewError> {
        Self::preview(bodies.iter().copied(), lift_index)
    }

    /// Starts a preview with explicit collider shapes in input order.
    ///
    /// # Errors
    ///
    /// Rejects invalid geometry, initial penetration, an invalid lift, or a group with no Dynamic body.
    pub fn with_shapes(
        bodies: &[PreviewBody],
        lift_index: Option<usize>,
    ) -> Result<Self, BoxPreviewError> {
        Self::preview_shapes(
            bodies
                .iter()
                .map(|&(pose, motion, settings, shape)| (pose, motion, settings, shape.into())),
            lift_index,
        )
    }

    /// Starts a preview with explicit geometry, including capsules, in input order.
    ///
    /// # Errors
    ///
    /// Rejects invalid geometry, initial penetration, an invalid lift, or a group with no Dynamic body.
    pub fn with_geometry(
        bodies: &[PreviewGeometryBody],
        lift_index: Option<usize>,
    ) -> Result<Self, BoxPreviewError> {
        Self::preview_shapes(bodies.iter().copied(), lift_index)
    }

    fn preview(
        bodies: impl Iterator<Item = (Transform, BoxMotion, PreviewBodySettings)> + Clone,
        lift_index: Option<usize>,
    ) -> Result<Self, BoxPreviewError> {
        Self::preview_shapes(
            bodies
                .map(|(pose, motion, settings)| (pose, motion, settings, PreviewGeometry::Cuboid)),
            lift_index,
        )
    }

    fn preview_shapes(
        bodies: impl Iterator<Item = PreviewGeometryBody> + Clone,
        lift_index: Option<usize>,
    ) -> Result<Self, BoxPreviewError> {
        if !bodies
            .clone()
            .any(|(_, motion, _, _)| motion == BoxMotion::Dynamic)
        {
            return Err(BoxPreviewError::NoDynamicBody);
        }
        validate_group(bodies.clone())?;
        if let Some(index) = lift_index {
            let invalid = BoxGroupError::InvalidBox {
                index,
                source: BoxStartError::InvalidPose,
            };
            let Some((transform, BoxMotion::Static, _, PreviewGeometry::Cuboid)) =
                bodies.clone().nth(index)
            else {
                return Err(invalid.into());
            };
            let end = Transform {
                translation: transform.translation + mythraan_math::glam::Vec3::Y,
                ..transform
            };
            if end.translation.y <= transform.translation.y || validate_geometry(end).is_err() {
                return Err(invalid.into());
            }
        }
        Ok(Self(DropSimulation::with_platform(bodies, lift_index)))
    }

    /// Advances every body by one 60 Hz tick in the same physics world.
    pub fn step(&mut self) {
        self.0.step();
    }

    /// Samples a dynamic body or lift at the given input index between the last two ticks.
    ///
    /// # Errors
    ///
    /// Returns [FallError::InvalidPose] for a fixed or invalid index, an invalid blend, or solver failure.
    pub fn pose(&self, index: usize, alpha: f32) -> Result<Transform, FallError> {
        self.0.pose(index, alpha)
    }
}

fn validate_group(inputs: impl Iterator<Item = PreviewGeometryBody>) -> Result<(), BoxGroupError> {
    let bodies: Vec<_> = inputs
        .enumerate()
        .map(|(index, (transform, motion, settings, shape))| {
            shape
                .validate(transform, motion)
                .map_err(|source| BoxGroupError::InvalidBox { index, source })?;
            if motion == BoxMotion::Dynamic
                && let Some(mass) = settings.mass
                && (shape != PreviewGeometry::Cuboid
                    || !valid_explicit_mass(transform.scale * 0.5, mass))
            {
                return Err(BoxGroupError::InvalidBox {
                    index,
                    source: BoxStartError::InvalidPose,
                });
            }
            let bounds = match shape {
                PreviewGeometry::Cuboid => Some(Bounds::Cuboid(OrientedBox::new(transform))),
                PreviewGeometry::Sphere(radius) => Some(Bounds::Sphere(
                    transform.translation.as_dvec3(),
                    f64::from(radius),
                )),
                PreviewGeometry::Capsule { .. } => None,
            };
            Ok((bounds, motion, transform, shape))
        })
        .collect::<Result<_, _>>()?;
    if bodies.is_empty() {
        return Err(BoxGroupError::Empty);
    }
    for (second, (right, right_motion, right_pose, right_shape)) in bodies.iter().enumerate() {
        for (first, (left, left_motion, left_pose, left_shape)) in
            bodies.iter().take(second).enumerate()
        {
            if *left_motion != BoxMotion::Dynamic && *right_motion != BoxMotion::Dynamic {
                continue;
            }
            let overlap = match (left, right) {
                (Some(left), Some(right)) => left.penetrates(right),
                _ => capsule_penetrates((*left_pose, *left_shape), (*right_pose, *right_shape)),
            };
            if overlap {
                return Err(BoxGroupError::Overlap { first, second });
            }
        }
    }
    Ok(())
}

fn capsule_penetrates(
    (left, left_shape): (Transform, PreviewGeometry),
    (right, right_shape): (Transform, PreviewGeometry),
) -> bool {
    if left_shape == PreviewGeometry::Cuboid {
        return capsule_crosses_box(right, right_shape, left);
    }
    if right_shape == PreviewGeometry::Cuboid {
        return capsule_crosses_box(left, left_shape, right);
    }
    let radius = |shape| match shape {
        PreviewGeometry::Capsule { radius, .. } => radius,
        _ => f32::INFINITY,
    };
    let slack = 16.0 * f32::EPSILON * radius(left_shape).min(radius(right_shape));
    let left_shape = left_shape.backend_shape(left.scale);
    let right_shape = right_shape.backend_shape(right.scale);
    query::contact(
        &Pose::from_parts(left.translation, left.rotation),
        left_shape.as_ref(),
        &Pose::from_parts(right.translation, right.rotation),
        right_shape.as_ref(),
        0.0,
    )
    .map_or(true, |contact| {
        contact.is_some_and(|contact| contact.dist < -slack)
    })
}

fn capsule_crosses_box(capsule: Transform, geometry: PreviewGeometry, cuboid: Transform) -> bool {
    let PreviewGeometry::Capsule {
        half_segment,
        radius,
    } = geometry
    else {
        return true;
    };
    let inverse = cuboid.rotation.as_dquat().normalize().conjugate();
    let center = inverse * (capsule.translation.as_dvec3() - cuboid.translation.as_dvec3());
    let half = cuboid.scale.as_dvec3() * 0.5;
    // Keep the capsule's entire neighborhood while bounding the support-map coordinates.
    let limit = DVec3::splat(f64::from(half_segment) + 2.0 * f64::from(radius));
    let min = (-half - center).max(-limit);
    let max = (half - center).min(limit);
    if !max.cmpgt(min).all() {
        return false;
    }
    let cropped = Cuboid::new(((max - min) * 0.5).as_vec3());
    let shape = geometry.backend_shape(Vec3::ONE);
    query::contact(
        &Pose::from_translation(((max + min) * 0.5).as_vec3()),
        &cropped,
        &Pose::from_parts(
            Vec3::ZERO,
            (inverse * capsule.rotation.as_dquat()).as_quat(),
        ),
        shape.as_ref(),
        0.0,
    )
    .map_or(true, |contact| {
        contact.is_some_and(|contact| contact.dist < -16.0 * f32::EPSILON * radius)
    })
}

fn valid_explicit_mass(half: Vec3, mass: PreviewMass) -> bool {
    // Check the same scaled shape and inverse inertia that Rapier will use.
    let properties = ColliderMassProps::Mass(mass.kilograms()).mass_properties(&Cuboid::new(half));
    properties.mass().is_normal()
        && properties
            .principal_inertia()
            .to_array()
            .into_iter()
            .all(f32::is_normal)
        && properties
            .inv_principal_inertia
            .to_array()
            .into_iter()
            .all(f32::is_normal)
}

enum Bounds {
    Cuboid(OrientedBox),
    Sphere(DVec3, f64),
}

impl Bounds {
    fn penetrates(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Cuboid(left), Self::Cuboid(right)) => left.penetrates(right),
            (Self::Sphere(center, radius), Self::Cuboid(boxed))
            | (Self::Cuboid(boxed), Self::Sphere(center, radius)) => {
                let offset = *center - boxed.center;
                let local = DVec3::from_array(boxed.axes.map(|axis| offset.dot(axis)));
                let distance = (local.abs() - boxed.half).max(DVec3::ZERO).length();
                let slack = 4.0 * f64::from(f32::EPSILON) * radius;
                distance < radius - slack
            }
            (Self::Sphere(left, left_radius), Self::Sphere(right, right_radius)) => {
                let slack = 4.0 * f64::from(f32::EPSILON) * left_radius.max(*right_radius);
                left.distance(*right) < left_radius + right_radius - slack
            }
        }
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
