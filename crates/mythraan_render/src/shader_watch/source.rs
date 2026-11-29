pub(super) fn next_candidate(
    last_candidate: &mut Option<String>,
    active_source: &str,
    source: String,
) -> Option<String> {
    if source == active_source {
        *last_candidate = None;
        return None;
    }
    // A rejected edit can remain on disk. Do not resend it until the
    // file changes or a successful replacement updates the active source.
    if last_candidate.as_ref() == Some(&source) {
        return None;
    }
    *last_candidate = Some(source.clone());
    Some(source)
}

#[cfg(test)]
mod tests {
    use super::next_candidate;

    #[test]
    fn rejected_candidate_does_not_replace_the_active_source() {
        let mut last = None;
        assert_eq!(
            next_candidate(&mut last, "active", "rejected".into()),
            Some("rejected".into())
        );
        assert_eq!(next_candidate(&mut last, "active", "rejected".into()), None);
        assert_eq!(next_candidate(&mut last, "active", "active".into()), None);
        assert_eq!(last, None);
        assert_eq!(
            next_candidate(&mut last, "active", "rejected".into()),
            Some("rejected".into())
        );
    }
}
