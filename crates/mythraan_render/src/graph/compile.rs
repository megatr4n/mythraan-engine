use super::*;
use std::{cmp::Reverse, collections::BinaryHeap};

pub(crate) struct Schedule {
    pub(crate) order: Vec<usize>,
    pub(crate) dependencies: Vec<Vec<usize>>,
    pub(crate) roots: Vec<usize>,
}

impl Graph {
    pub(super) fn schedule(&self, drawable: [u32; 2]) -> Result<Schedule, GraphError> {
        for resource in &self.resources {
            let valid = match resource.desc {
                Desc::Texture(desc) => {
                    !desc.dimensions(drawable).contains(&0)
                        && matches!(desc.samples, 1 | 4)
                        && desc.usage.0 != 0
                        && (!desc.usage.allows(TextureUse::PRESENT)
                            || (resource.origin == Origin::Output
                                && matches!(desc.format, Format::Color(_))
                                && desc.samples == 1
                                && (desc.usage == TextureUse::COLOR.also(TextureUse::PRESENT)
                                    || desc.usage
                                        == TextureUse::RESOLVE.also(TextureUse::PRESENT))))
                        && (!desc.usage.allows(TextureUse::COLOR)
                            || matches!(desc.format, Format::Color(_)))
                        && (!desc.usage.allows(TextureUse::DEPTH)
                            || matches!(desc.format, Format::Depth(_)))
                }
                Desc::Buffer(desc) => desc.bytes > 0 && desc.usage.0 != 0,
            };
            if !valid {
                return Err(GraphError::InvalidDescriptor(resource.name));
            }
        }

        let mut writers = vec![None; self.resources.len()];
        for (index, pass) in self.passes.iter().enumerate() {
            let mut attachments = None;
            let mut has_depth = false;
            let mut colors = 0;
            let mut color = None;
            let mut resolve = None;
            for write in &pass.writes {
                let resource = self.resource(write.access, Role::Write)?;
                if resource.origin == Origin::Input {
                    return Err(GraphError::WritesInput(resource.name));
                }
                let slot = &mut writers[write.access.index()];
                if slot.replace((index, write.store)).is_some() {
                    return Err(GraphError::MultipleWriters(resource.name));
                }
                if write.load {
                    return Err(GraphError::Uninitialized(resource.name));
                }
                if let (
                    Access::Texture(_, TextureUse::COLOR | TextureUse::DEPTH),
                    Desc::Texture(desc),
                ) = (write.access, resource.desc)
                {
                    if matches!(write.access, Access::Texture(_, TextureUse::COLOR)) {
                        colors += 1;
                        color = Some(desc);
                    }
                    if matches!(write.access, Access::Texture(_, TextureUse::DEPTH))
                        && std::mem::replace(&mut has_depth, true)
                    {
                        return Err(GraphError::InvalidAttachments(pass.name));
                    }
                    let shape = (desc.dimensions(drawable), desc.samples);
                    if attachments
                        .replace(shape)
                        .is_some_and(|other| other != shape)
                    {
                        return Err(GraphError::InvalidAttachments(pass.name));
                    }
                }
                if let (Access::Texture(_, TextureUse::RESOLVE), Desc::Texture(desc)) =
                    (write.access, resource.desc)
                    && (resolve.replace(desc).is_some() || write.store != Store::Keep)
                {
                    return Err(GraphError::InvalidAttachments(pass.name));
                }
            }
            if let Some(destination) = resolve
                && (colors != 1
                    || !color.is_some_and(|source| {
                        source.samples == 4
                            && destination.samples == 1
                            && source.format == destination.format
                            && source.dimensions(drawable) == destination.dimensions(drawable)
                    }))
            {
                return Err(GraphError::InvalidAttachments(pass.name));
            }
        }
        let mut dependencies = vec![Vec::new(); self.passes.len()];
        let mut consumers = vec![Vec::new(); self.passes.len()];
        for (index, pass) in self.passes.iter().enumerate() {
            for &access in &pass.reads {
                let resource = self.resource(access, Role::Read)?;
                if resource.origin == Origin::Input {
                    continue;
                }
                let (writer, store) =
                    writers[access.index()].ok_or(GraphError::Uninitialized(resource.name))?;
                if writer == index {
                    return Err(GraphError::InPlace(resource.name));
                }
                if store == Store::Discard {
                    return Err(GraphError::Discarded(resource.name));
                }
                if !dependencies[index].contains(&writer) {
                    dependencies[index].push(writer);
                    consumers[writer].push(index);
                }
            }
        }
        let mut roots = Vec::with_capacity(self.exports.len());
        for &access in &self.exports {
            let resource = self.resource(access, Role::Export)?;
            if matches!(access, Access::Texture(_, TextureUse::COPY_SRC))
                && matches!(resource.desc, Desc::Texture(desc) if desc.samples != 1)
            {
                return Err(GraphError::InvalidExport(resource.name));
            }
            if resource.origin != Origin::Output {
                return Err(GraphError::InvalidExport(resource.name));
            }
            let (writer, store) =
                writers[access.index()].ok_or(GraphError::Uninitialized(resource.name))?;
            if store == Store::Discard {
                return Err(GraphError::Discarded(resource.name));
            }
            roots.push(writer);
        }

        let mut degree: Vec<_> = dependencies.iter().map(Vec::len).collect();
        let mut ready: BinaryHeap<_> = degree
            .iter()
            .enumerate()
            .filter(|&(_, count)| *count == 0)
            .map(|(index, _)| Reverse(index))
            .collect();
        let mut order = Vec::with_capacity(degree.len());
        while let Some(Reverse(index)) = ready.pop() {
            order.push(index);
            for &next in &consumers[index] {
                degree[next] -= 1;
                if degree[next] == 0 {
                    ready.push(Reverse(next));
                }
            }
        }
        if order.len() != self.passes.len() {
            let blocked = self
                .passes
                .iter()
                .zip(&degree)
                .filter(|&(_, count)| *count != 0)
                .map(|(pass, _)| pass.name)
                .collect();
            return Err(GraphError::Cycle(blocked));
        }
        Ok(Schedule {
            order,
            dependencies,
            roots,
        })
    }
}
