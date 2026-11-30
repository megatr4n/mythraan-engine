use std::ops::Range;

use super::INSTANCE_BYTES;

pub(super) fn upload_range(current: &[u8], previous: &[u8]) -> Range<usize> {
    let current_rows = current.as_chunks::<INSTANCE_BYTES>().0.iter();
    let mut changed = current_rows
        .zip(previous.as_chunks::<INSTANCE_BYTES>().0)
        .enumerate()
        .filter(|(_, (current, old))| current != old)
        .map(|(index, _)| index);
    let first = changed.next().map(|index| index * INSTANCE_BYTES);
    let end = if current.len() > previous.len() {
        current.len()
    } else {
        changed.next_back().map_or_else(
            || first.map_or(0, |start| start + INSTANCE_BYTES),
            |index| (index + 1) * INSTANCE_BYTES,
        )
    };
    first.unwrap_or(previous.len().min(end))..end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dirty_upload_covers_modified_rows_and_growth() {
        let previous = [0u8; INSTANCE_BYTES * 5];
        let mut next = previous;
        assert!(upload_range(&next, &previous).is_empty());
        next[INSTANCE_BYTES + 6] = 1;
        next[INSTANCE_BYTES * 3 + 6] = 2;
        assert_eq!(
            upload_range(&next, &previous),
            INSTANCE_BYTES..INSTANCE_BYTES * 4
        );
        assert_eq!(
            upload_range(&next, &previous[..INSTANCE_BYTES]),
            INSTANCE_BYTES..next.len()
        );
        assert!(upload_range(&next[..INSTANCE_BYTES], &previous).is_empty());
        assert_eq!(upload_range(&next, &[]), 0..next.len());
    }
}
