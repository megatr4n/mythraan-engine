use mythraan_gpu::DepthFormat;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct DepthKey {
    pub(crate) size: [u32; 2],
    pub(crate) format: DepthFormat,
    samples: u32,
}

impl DepthKey {
    pub(crate) const FORMAT: DepthFormat = DepthFormat::Depth32Float;

    pub(crate) fn replacement(previous: Option<Self>, size: [u32; 2]) -> Option<Self> {
        let current = Self {
            size,
            format: Self::FORMAT,
            samples: 1,
        };
        (!size.contains(&0) && previous != Some(current)).then_some(current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allocates_only_for_nonzero_or_changed_attachment_keys() {
        assert_eq!(DepthKey::replacement(None, [0, 20]), None);
        let first = DepthKey::replacement(None, [16, 20]).unwrap();
        assert_eq!(first.format, DepthFormat::Depth32Float);
        assert_eq!(first.samples, 1);
        assert_eq!(DepthKey::replacement(Some(first), [0, 20]), None);
        assert_eq!(DepthKey::replacement(Some(first), first.size), None);
        let resized = DepthKey::replacement(Some(first), [20, 16]).unwrap();
        assert_eq!(resized.size, [20, 16]);
        let multisampled = DepthKey {
            samples: 4,
            ..first
        };
        assert_eq!(
            DepthKey::replacement(Some(multisampled), first.size),
            Some(first)
        );
    }
}
