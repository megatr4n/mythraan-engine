use std::time::{Duration, Instant};

use mythraan_ecs::World;
use mythraan_gpu::GpuError;
use mythraan_math::{aabb::Aabb, frustum::Frustum, transform::GlobalTransform};

use super::{
    BatchKey, INSTANCE_BYTES, Instance, InstanceBatch, MaterialRef, MeshRef, SceneResources,
    sort_instances, visit_batches,
};

struct Candidate {
    key: BatchKey,
    entity: (u32, u32),
    model: GlobalTransform,
    bounds: Aabb,
}

/// CPU scratch, packed instance bytes and draw ranges for scene extraction.
#[derive(Default)]
pub struct SceneExtraction {
    candidates: Vec<Candidate>,
    visible: Vec<Instance>,
    casters: Vec<Instance>,
    shadow_batches: Vec<InstanceBatch>,
    shadow_capacity: usize,
    bytes: Vec<u8>,
    batches: Vec<InstanceBatch>,
    capacity: usize,
}

/// Measurements from a scene extraction.
#[derive(Clone, Copy, Debug, Default)]
pub struct ExtractionStats {
    /// Elapsed time reading the ECS and resolving resource references.
    pub ecs: Duration,
    /// Total CPU collection time.
    pub collect: Duration,
    /// Time transforming local bounds and dropping invalid boxes.
    pub bounds: Duration,
    /// Time testing world-space boxes and removing culled candidates.
    pub cull: Duration,
    /// Time computing normal matrices and building the visible instance list.
    pub normal: Duration,
    /// Time packing sorted instances into storage-buffer bytes.
    pub pack: Duration,
    /// Time grouping visible instances by sorting.
    pub sort: Duration,
    /// CPU time fitting the light volume and preparing the shadow caster range.
    pub shadow_collect: Duration,
    /// Instances in the appended shadow range.
    pub casters: usize,
    /// Number of complete ECS query rows.
    pub objects: usize,
    /// Number of valid objects chosen for drawing.
    pub visible: usize,
    /// Rows skipped for stale data or invalid transforms.
    pub invalid: usize,
}

impl SceneExtraction {
    /// Counts complete ECS tuples. Use the query's upper bound when it fits.
    #[must_use]
    pub fn required_capacity(&self, world: &World) -> usize {
        let query = world.query::<(&GlobalTransform, &MeshRef, &MaterialRef)>();
        match query.size_hint().1 {
            Some(candidates) if candidates <= self.capacity => candidates,
            _ => query.count(),
        }
    }

    /// Reserves the complete extraction working set at a sync point.
    pub fn ensure_capacity(&mut self, required: usize) -> Result<bool, GpuError> {
        if required <= self.capacity {
            return Ok(false);
        }
        let bytes = required
            .checked_mul(INSTANCE_BYTES)
            .filter(|_| u32::try_from(required).is_ok())
            .ok_or(GpuError::InvalidDescriptor(
                "scene exceeds the instance index range",
            ))?;
        let allocation =
            |_| GpuError::InvalidDescriptor("could not reserve scene extraction scratch");
        self.candidates
            .try_reserve_exact(required - self.candidates.len())
            .map_err(allocation)?;
        self.visible
            .try_reserve_exact(required - self.visible.len())
            .map_err(allocation)?;
        self.bytes
            .try_reserve_exact(bytes.saturating_sub(self.bytes.len()))
            .map_err(allocation)?;
        self.batches
            .try_reserve_exact(required - self.batches.len())
            .map_err(allocation)?;
        self.capacity = required;
        Ok(true)
    }

    /// Reserves camera and caster ranges in one packed instance table.
    pub fn ensure_shadow_capacity(&mut self, required: usize) -> Result<(), GpuError> {
        let bytes = required
            .checked_mul(2)
            .filter(|n| u32::try_from(*n).is_ok())
            .and_then(|n| n.checked_mul(INSTANCE_BYTES))
            .ok_or(GpuError::InvalidDescriptor(
                "shadow table capacity overflow",
            ))?;
        self.ensure_capacity(required)?;
        if required > self.shadow_capacity {
            let failed = |_| GpuError::InvalidDescriptor("shadow scratch capacity exceeded");
            self.casters
                .try_reserve_exact(required.saturating_sub(self.casters.len()))
                .map_err(failed)?;
            self.shadow_batches
                .try_reserve_exact(required.saturating_sub(self.shadow_batches.len()))
                .map_err(failed)?;
            self.bytes
                .try_reserve_exact(bytes.saturating_sub(self.bytes.len()))
                .map_err(failed)?;
            self.shadow_capacity = required;
        }
        Ok(())
    }

    /// Collects camera and light visibility independently from the same world bounds.
    pub fn collect_with_light(
        &mut self,
        world: &World,
        resources: &SceneResources,
        frustum: Option<&Frustum>,
        stable_order: bool,
        light: &mut crate::shadow::ShadowFit,
    ) -> Result<ExtractionStats, GpuError> {
        self.collect_timed(
            world,
            resources,
            frustum,
            stable_order,
            Some(light),
            Instant::now,
        )
    }

    /// Mesh batches in the caster range, rebased past the camera range.
    pub fn shadow_batches(&self) -> &[InstanceBatch] {
        &self.shadow_batches
    }

    /// Extracts, culls and groups one frame into the reserved storage.
    ///
    /// Supply no frustum to collect the scene without culling.
    pub fn collect(
        &mut self,
        world: &World,
        resources: &SceneResources,
        frustum: Option<&Frustum>,
        stable_order: bool,
    ) -> Result<ExtractionStats, GpuError> {
        self.collect_timed(world, resources, frustum, stable_order, None, Instant::now)
    }

    fn collect_timed(
        &mut self,
        world: &World,
        resources: &SceneResources,
        frustum: Option<&Frustum>,
        stable_order: bool,
        light: Option<&mut crate::shadow::ShadowFit>,
        mut now: impl FnMut() -> Instant,
    ) -> Result<ExtractionStats, GpuError> {
        let started = now();
        self.candidates.clear();
        self.visible.clear();
        self.casters.clear();
        self.shadow_batches.clear();
        self.bytes.clear();
        self.batches.clear();
        let mut stats = ExtractionStats::default();
        for (entity, (&model, mesh_ref, material)) in
            world.query::<(&GlobalTransform, &MeshRef, &MaterialRef)>()
        {
            stats.objects += 1;
            let Some(mesh) = resources
                .mesh(mesh_ref)
                .filter(|_| resources.material(material).is_some())
            else {
                stats.invalid += 1;
                continue;
            };
            if self.candidates.len() == self.capacity {
                return Err(GpuError::InvalidDescriptor(
                    "scene extraction requires capacity at a sync point",
                ));
            }
            self.candidates.push(Candidate {
                key: BatchKey {
                    mesh: mesh_ref.slot(),
                    material: material.slot(),
                },
                entity: (entity.index(), entity.generation()),
                model,
                bounds: mesh.bounds,
            });
        }
        stats.ecs = now().duration_since(started);

        if !self.candidates.is_empty() {
            let start = now();
            self.candidates.retain_mut(|candidate| {
                if !candidate.model.0.is_finite() {
                    stats.invalid += 1;
                    return false;
                }
                candidate.bounds = candidate.bounds.transformed(&candidate.model.0);
                let valid = candidate.bounds.min.is_finite() && candidate.bounds.max.is_finite();
                stats.invalid += usize::from(!valid);
                valid
            });
            stats.bounds = now().duration_since(start);
        }

        if let Some(light) = light {
            if self.candidates.len() > self.shadow_capacity {
                return Err(GpuError::InvalidDescriptor(
                    "shadow scratch requires capacity at a sync point",
                ));
            }
            let started = now();
            for c in &self.candidates {
                if let Some(normal) = c.model.normal_matrix()
                    && light.include_caster(&c.bounds)
                {
                    self.casters.push(Instance {
                        key: c.key,
                        entity: c.entity,
                        model: c.model,
                        normal,
                    });
                }
            }
            if stable_order {
                self.casters
                    .sort_unstable_by_key(|c| (c.key.mesh, c.entity));
            } else {
                self.casters.sort_unstable_by_key(|c| c.key.mesh);
            }
            stats.shadow_collect = now().duration_since(started);
        }

        if let Some(frustum) = frustum.filter(|_| !self.candidates.is_empty()) {
            let start = now();
            self.candidates
                .retain(|candidate| frustum.intersects_aabb(&candidate.bounds));
            stats.cull = now().duration_since(start);
        }

        if !self.candidates.is_empty() {
            let start = now();
            for candidate in &self.candidates {
                let Some(normal) = candidate.model.normal_matrix() else {
                    stats.invalid += 1;
                    continue;
                };
                self.visible.push(Instance {
                    key: candidate.key,
                    entity: candidate.entity,
                    model: candidate.model,
                    normal,
                });
            }
            stats.normal = now().duration_since(start);
        }

        if !self.visible.is_empty() {
            let start = now();
            sort_instances(&mut self.visible, stable_order);
            let pack_started = now();
            stats.sort = pack_started.duration_since(start);
            for instance in &self.visible {
                instance.append_bytes(&mut self.bytes);
            }
            stats.pack = now().duration_since(pack_started);
        }
        visit_batches(&self.visible, |key, range| {
            // Capacity is checked against the u32 instance range on reservation.
            self.batches.push(InstanceBatch {
                key,
                instances: range.start as u32..range.end as u32,
            });
        });
        stats.visible = self.visible.len();
        if !self.casters.is_empty() {
            let started = now();
            let mut first = stats.visible as u32;
            for batch in self.casters.chunk_by(|a, b| a.key.mesh == b.key.mesh) {
                if let Some(instance) = batch.first() {
                    let end = first + batch.len() as u32;
                    self.shadow_batches.push(InstanceBatch {
                        key: instance.key,
                        instances: first..end,
                    });
                    first = end;
                }
                for instance in batch {
                    instance.append_bytes(&mut self.bytes);
                }
            }
            stats.casters = self.casters.len();
            stats.shadow_collect += now().duration_since(started);
        }
        stats.collect = now().duration_since(started);
        Ok(stats)
    }

    /// Packed instance table for the last collected frame.
    #[must_use]
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Opaque draw batches for the last collected frame.
    #[must_use]
    pub fn batches(&self) -> &[InstanceBatch] {
        &self.batches
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::{Material, Mesh};
    use mythraan_math::{
        camera::reversed_perspective,
        glam::{Mat4, Vec3},
    };

    fn mesh() -> Mesh {
        Mesh {
            vertices: [].into(),
            indices: [].into(),
            bounds: Aabb {
                min: Vec3::splat(-0.5),
                max: Vec3::splat(0.5),
            },
        }
    }

    #[test]
    fn extraction_reuses_scratch_and_rejects_foreign_and_stale_references() {
        let mut resources = SceneResources::default();
        let live = resources.insert_mesh(mesh());
        let stale = resources.insert_mesh(mesh());
        let _ = resources.remove_mesh(&stale);
        let replacement = resources.insert_mesh(mesh());
        assert_eq!(stale.slot(), replacement.slot());
        let foreign = SceneResources::default().insert_mesh(mesh());
        let white = resources.insert_material(Material { base: [1.0; 4] });
        let mut world = World::new();
        let mut add = |mesh| {
            let entity = world.spawn().unwrap();
            world.insert(entity, mesh).unwrap();
            world.insert(entity, white.clone()).unwrap();
            world
                .insert(
                    entity,
                    GlobalTransform(Mat4::from_translation(Vec3::NEG_Z * 3.0)),
                )
                .unwrap();
            entity
        };
        let entity = add(live);
        add(stale);
        add(foreign);
        let mut extraction = SceneExtraction::default();
        assert_eq!(extraction.required_capacity(&world), 3);
        assert!(extraction.ensure_capacity(3).unwrap());
        let stable = |e: &SceneExtraction| {
            (
                e.candidates.as_ptr(),
                e.visible.as_ptr(),
                e.bytes.as_ptr(),
                e.batches.as_ptr(),
                e.candidates.capacity(),
                e.visible.capacity(),
                e.bytes.capacity(),
                e.batches.capacity(),
            )
        };
        let before = stable(&extraction);
        let projection = reversed_perspective(1.0, 1.0, 0.1).unwrap();
        let frustum = Frustum::from_infinite_reversed_view_projection(&projection).unwrap();
        let iterations = if cfg!(miri) { 8 } else { 256 };
        for i in 0..iterations {
            let visible = if i % 2 == 0 {
                Vec3::NEG_Z * 3.0
            } else {
                Vec3::Z
            };
            *world.get_mut::<GlobalTransform>(entity).unwrap() =
                GlobalTransform(Mat4::from_translation(visible));
            assert!(
                !extraction
                    .ensure_capacity(extraction.required_capacity(&world))
                    .unwrap()
            );
            let elapsed = Duration::from_nanos(10);
            let mut time = Instant::now();
            let result = extraction
                .collect_timed(&world, &resources, Some(&frustum), true, None, || {
                    time += elapsed;
                    time
                })
                .unwrap();
            assert_eq!((result.bounds, result.cull), (elapsed, elapsed));
            let visible_phase = if i % 2 == 0 { elapsed } else { Duration::ZERO };
            assert_eq!((result.normal, result.pack), (visible_phase, visible_phase));
            assert_eq!(result.objects, 3);
            assert_eq!(result.invalid, 2);
            assert_eq!(result.visible, usize::from(i % 2 == 0));
            assert_eq!(extraction.bytes().len(), result.visible * INSTANCE_BYTES);
            assert_eq!(stable(&extraction), before);
        }
        let without_culling = extraction.collect(&world, &resources, None, true).unwrap();
        assert_eq!(without_culling.visible, 1);
        assert_eq!(without_culling.cull, Duration::ZERO);
        world.despawn(entity);
        let new = world.spawn().unwrap();
        assert_eq!(new.index(), entity.index());
        assert_ne!(new.generation(), entity.generation());
        world.insert(new, white).unwrap();
        assert_eq!(
            extraction
                .collect(&world, &resources, Some(&frustum), true)
                .unwrap()
                .objects,
            2
        );
    }

    #[test]
    fn extraction_hot_path_has_no_heap_constructors() {
        let source = include_str!("extract.rs");
        let (_, tail) = source.split_once("pub fn collect(").unwrap();
        let (body, _) = tail.split_once("/// Packed instance table").unwrap();
        let forbidden = [
            "Box",
            "Vec",
            "String",
            "to_vec",
            "to_owned",
            "reserve",
            "try_reserve",
            "format",
            "vec",
        ];
        assert!(!body.contains(".collect(") && !body.contains(".collect::<"));
        for token in body.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
            assert!(
                !forbidden.contains(&token),
                "heap operation in collector: {token}"
            );
        }
    }

    #[test]
    fn off_camera_caster_is_packed_after_the_visible_range() {
        use mythraan_math::{camera::Camera, glam::DVec3};
        let mut resources = SceneResources::default();
        let mesh = resources.insert_mesh(mesh());
        let mat = resources.insert_material(Material { base: [1.; 4] });
        let mut world = World::new();
        for position in [Vec3::NEG_Z * 2., Vec3::new(12., 0., -2.)] {
            let entity = world.spawn().unwrap();
            world.insert(entity, mesh.clone()).unwrap();
            world.insert(entity, mat.clone()).unwrap();
            world
                .insert(entity, GlobalTransform(Mat4::from_translation(position)))
                .unwrap();
        }
        let camera = Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z, 1.).unwrap();
        let mut light = crate::shadow::ShadowFit::new(camera, 1., 5., DVec3::X, 2048).unwrap();
        let projection = reversed_perspective(60_f32.to_radians(), 1., 0.1).unwrap();
        let frustum = Frustum::from_infinite_reversed_view_projection(&projection).unwrap();
        let mut collection = SceneExtraction::default();
        collection.ensure_shadow_capacity(2).unwrap();
        let stats = collection
            .collect_with_light(&world, &resources, Some(&frustum), true, &mut light)
            .unwrap();
        assert_eq!((stats.visible, stats.casters), (1, 2));
        assert_eq!(collection.batches()[0].instances, 0..1);
        assert_eq!(collection.shadow_batches()[0].instances, 1..3);
        assert_eq!(collection.bytes().len(), 3 * INSTANCE_BYTES);
    }

    #[test]
    fn shadow_capacity_grows_and_shrinks_between_frames() -> Result<(), GpuError> {
        use mythraan_math::{camera::Camera, glam::DVec3};

        let camera = Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z, 1.0).unwrap();
        let mut extraction = SceneExtraction::default();
        shadow_growth_frames(|world, count, resources| {
            let mut light =
                crate::shadow::ShadowFit::new(camera, 1.0, 10.0, DVec3::Y, 2048).unwrap();
            extraction.ensure_shadow_capacity(count)?;
            let stats = extraction.collect_with_light(world, resources, None, true, &mut light)?;
            assert_eq!((stats.visible, stats.casters), (count, count));
            assert_eq!(extraction.bytes().len(), 2 * count * INSTANCE_BYTES);
            let n = count as u32;
            assert_eq!(
                extraction.batches().first().map(|b| b.instances.clone()),
                (n > 0).then_some(0..n)
            );
            assert_eq!(
                extraction
                    .shadow_batches()
                    .first()
                    .map(|b| b.instances.clone()),
                (n > 0).then_some(n..n * 2)
            );
            Ok(())
        })
    }

    #[test]
    fn rejected_shadow_candidates_cannot_extend_light_depth() -> Result<(), GpuError> {
        use mythraan_math::{camera::Camera, glam::DVec3};

        let mut resources = SceneResources::default();
        let mesh = resources.insert_mesh(mesh());
        let material = resources.insert_material(Material { base: [1.0; 4] });
        let mut world = World::new();
        let entity = world.spawn().unwrap();
        world.insert(entity, mesh).unwrap();
        world.insert(entity, material).unwrap();
        let mut extraction = SceneExtraction::default();
        extraction.ensure_shadow_capacity(1)?;
        let camera = Camera::looking_at(Vec3::ZERO, Vec3::NEG_Z, 1.0).unwrap();
        for z in [65_536.0, 4_194_304.0, 1e9] {
            let mut light =
                crate::shadow::ShadowFit::new(camera, 1.0, 10.0, DVec3::Z, 2048).unwrap();
            let original = light.matrix();
            world
                .insert(
                    entity,
                    GlobalTransform(
                        Mat4::from_translation(Vec3::Z * z) * Mat4::from_scale(Vec3::ZERO),
                    ),
                )
                .unwrap();
            let stats =
                extraction.collect_with_light(&world, &resources, None, true, &mut light)?;
            assert_eq!((stats.visible, stats.casters, stats.invalid), (0, 0, 1));
            assert_eq!(light.matrix(), original);
        }
        Ok(())
    }

    #[test]
    fn collect_errors_when_reservation_cannot_hold_valid_rows() {
        let mut resources = SceneResources::default();
        let mesh = resources.insert_mesh(mesh());
        let material = resources.insert_material(Material { base: [1.0; 4] });
        let mut world = World::new();
        for _ in 0..2 {
            let entity = world.spawn().unwrap();
            world.insert(entity, mesh.clone()).unwrap();
            world.insert(entity, material.clone()).unwrap();
            world
                .insert(entity, GlobalTransform(Mat4::IDENTITY))
                .unwrap();
        }
        let mut extraction = SceneExtraction::default();
        extraction.ensure_capacity(1).unwrap();
        assert!(matches!(
            extraction.collect(&world, &resources, None, true),
            Err(GpuError::InvalidDescriptor(
                "scene extraction requires capacity at a sync point"
            ))
        ));
        extraction.ensure_capacity(2).unwrap();
        let retry = extraction.collect(&world, &resources, None, true).unwrap();
        assert_eq!((retry.objects, retry.visible), (2, 2));
    }
}

#[cfg(test)]
pub(super) fn shadow_growth_frames(
    mut frame: impl FnMut(&World, usize, &mut SceneResources) -> Result<(), GpuError>,
) -> Result<(), GpuError> {
    use mythraan_ecs::Entity;
    use mythraan_math::glam::{Mat4, Vec3};

    let mut resources = SceneResources::default();
    let mesh = resources.insert_mesh(super::Mesh::unit_cube());
    let material = resources.insert_material(super::Material { base: [1.0; 4] });
    let mut world = World::new();
    let mut entities: Vec<Entity> = Vec::new();
    let largest = if cfg!(miri) { 128 } else { 10_000 };
    for count in [0, 1, 2, 3, 4, 100, largest, 100, 4, 3, 2, 1, 0] {
        while entities.len() > count {
            world.despawn(entities.pop().unwrap());
        }
        while entities.len() < count {
            let entity = world.spawn().unwrap();
            world.insert(entity, mesh.clone()).unwrap();
            world.insert(entity, material.clone()).unwrap();
            world
                .insert(
                    entity,
                    GlobalTransform(Mat4::from_translation(Vec3::NEG_Z * 3.0)),
                )
                .unwrap();
            entities.push(entity);
        }
        frame(&world, count, &mut resources)?;
    }
    Ok(())
}
