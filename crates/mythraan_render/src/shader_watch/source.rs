use std::io;

pub(super) fn read_candidate(
    last_candidate: &mut Option<String>,
    active_source: &str,
    read: io::Result<Vec<u8>>,
) -> io::Result<Option<String>> {
    let bytes = read.inspect_err(|error| {
        if error.kind() == io::ErrorKind::NotFound {
            *last_candidate = None;
        }
    })?;
    let source = String::from_utf8(bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    Ok(next_candidate(last_candidate, active_source, source))
}

fn next_candidate(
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
    use super::{io, next_candidate, read_candidate};

    #[test]
    fn absence_invalidates_the_previous_candidate() {
        let mut last = None;
        let candidate = || Ok(b"candidate".to_vec());
        assert_eq!(
            read_candidate(&mut last, "active", candidate())
                .unwrap()
                .as_deref(),
            Some("candidate")
        );
        let missing = io::ErrorKind::NotFound;
        assert_eq!(
            read_candidate(&mut last, "active", Err(missing.into()))
                .unwrap_err()
                .kind(),
            missing
        );
        assert_eq!(
            read_candidate(&mut last, "active", candidate())
                .unwrap()
                .as_deref(),
            Some("candidate")
        );
        assert_eq!(
            read_candidate(&mut last, "active", candidate()).unwrap(),
            None
        );
    }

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
