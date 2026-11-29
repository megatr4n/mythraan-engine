#[derive(Default, Debug, Eq, PartialEq)]
pub(super) struct Difference {
    pub(super) rgb_pixels: usize,
    pub(super) alpha_pixels: usize,
    pub(super) worst_rgb: u8,
}

impl Difference {
    pub(super) fn passes(&self, pixels: usize) -> bool {
        self.alpha_pixels == 0 && self.worst_rgb <= 8 && self.rgb_pixels <= pixels / 1000
    }
}

pub(super) fn measure(expected: &[u8], actual: &[u8]) -> Option<Difference> {
    if expected.len() != actual.len() || expected.is_empty() || !expected.len().is_multiple_of(4) {
        return None;
    }
    let mut result = Difference::default();
    for (e, a) in expected
        .as_chunks::<4>()
        .0
        .iter()
        .zip(actual.as_chunks::<4>().0)
    {
        let rgb = (0..3)
            .map(|channel| e[channel].abs_diff(a[channel]))
            .max()?;
        result.rgb_pixels += usize::from(rgb > 2);
        result.alpha_pixels += usize::from(e[3] != a[3]);
        result.worst_rgb = result.worst_rgb.max(rgb);
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enforces_the_pixel_budget_hard_cap_and_exact_alpha() {
        let expected = [10; 4000];
        let mut actual = [10; 4000];
        actual[0] = 12;
        actual[1] = 18;
        assert!(measure(&expected, &actual).unwrap().passes(1000));
        actual[4] = 13;
        assert!(!measure(&expected, &actual).unwrap().passes(1000));
        actual[4] = 10;
        actual[1] = 19;
        assert!(!measure(&expected, &actual).unwrap().passes(1000));
        actual[1] = 10;
        actual[3] = 11;
        assert!(!measure(&expected, &actual).unwrap().passes(1000));
        assert!(measure(&expected[..3999], &actual).is_none());
    }
}
