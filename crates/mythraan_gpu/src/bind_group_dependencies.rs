use crate::slots::{Key, Slots};

pub(crate) enum BoundResource {
    Buffer(Key),
    Texture(Key),
    Sampler(Key),
    DepthTexture(Key),
}

pub(crate) struct BindGroupDependencies {
    pub(crate) layout: Key,
    pub(crate) resources: Box<[BoundResource]>,
}

impl BindGroupDependencies {
    pub(crate) fn validate(
        &self,
        layouts: &Slots<impl Sized>,
        buffers: &Slots<impl Sized>,
        textures: &Slots<impl Sized>,
        samplers: &Slots<impl Sized>,
        depths: &Slots<impl Sized>,
    ) -> Result<(), &'static str> {
        layouts.get(&self.layout).ok_or("bind group layout")?;
        for resource in &self.resources {
            match resource {
                BoundResource::Buffer(key) => {
                    buffers.get(key).ok_or("buffer")?;
                }
                BoundResource::Texture(key) => {
                    textures.get(key).ok_or("texture")?;
                }
                BoundResource::DepthTexture(key) => {
                    depths.get(key).ok_or("depth texture")?;
                }
                BoundResource::Sampler(key) => {
                    samplers.get(key).ok_or("sampler")?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn destroying_any_dependency_invalidates_the_group_even_after_slot_reuse() {
        for kind in [
            "bind group layout",
            "buffer",
            "texture",
            "sampler",
            "depth texture",
        ] {
            let mut layouts = Slots::default();
            let mut buffers = Slots::default();
            let mut textures = Slots::default();
            let mut samplers = Slots::default();
            let layout = layouts.insert(());
            let mut depths = Slots::default();
            let depth = depths.insert(());
            let buffer = buffers.insert(());
            let texture = textures.insert(());
            let sampler = samplers.insert(());
            let group = BindGroupDependencies {
                layout: layout.clone(),
                resources: [
                    BoundResource::DepthTexture(depth.clone()),
                    BoundResource::Buffer(buffer.clone()),
                    BoundResource::Texture(texture.clone()),
                    BoundResource::Sampler(sampler.clone()),
                ]
                .into(),
            };
            assert_eq!(
                group.validate(&layouts, &buffers, &textures, &samplers, &depths),
                Ok(())
            );

            let (slots, key) = match kind {
                "bind group layout" => (&mut layouts, &layout),
                "depth texture" => (&mut depths, &depth),
                "buffer" => (&mut buffers, &buffer),
                "texture" => (&mut textures, &texture),
                "sampler" => (&mut samplers, &sampler),
                _ => unreachable!(),
            };
            assert!(slots.retire(key, 1));
            let replacement = slots.insert(());
            assert_ne!(key, &replacement);
            assert_eq!(
                group.validate(&layouts, &buffers, &textures, &samplers, &depths),
                Err(kind)
            );
        }
    }

    #[test]
    fn an_empty_group_still_depends_on_its_original_layout_store() {
        let mut layouts = Slots::default();
        let mut foreign_layouts = Slots::default();
        let group = BindGroupDependencies {
            layout: layouts.insert(()),
            resources: [].into(),
        };
        foreign_layouts.insert(());
        let empty = Slots::<()>::default();
        assert_eq!(
            group.validate(&layouts, &empty, &empty, &empty, &empty),
            Ok(())
        );
        assert_eq!(
            group.validate(&foreign_layouts, &empty, &empty, &empty, &empty),
            Err("bind group layout")
        );
    }
}
