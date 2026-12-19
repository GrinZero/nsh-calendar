use crate::{CalendarError, CreateEventRequest, EventQuery, UpdateEventRequest};

/// Validates an [`EventQuery`] before dispatching to a backend.
pub(crate) fn validate_query(query: &EventQuery) -> Result<(), CalendarError> {
    if query.end_ms < query.start_ms {
        return Err(CalendarError::InvalidInput(
            "end_ms must be greater than or equal to start_ms".into(),
        ));
    }
    if let Some(ids) = &query.calendar_ids {
        for id in ids {
            check_no_nul("calendar_ids entry", id)?;
        }
    }
    Ok(())
}

/// Validates and normalizes a [`CreateEventRequest`] before dispatching to a backend.
pub(crate) fn validate_create_request(
    request: &CreateEventRequest,
) -> Result<CreateEventRequest, CalendarError> {
    let title = request.title.trim();
    if title.is_empty() {
        return Err(CalendarError::InvalidInput(
            "event title must not be empty".into(),
        ));
    }
    check_no_nul("title", title)?;
    if request.end_ms < request.start_ms {
        return Err(CalendarError::InvalidInput(
            "end_ms must be greater than or equal to start_ms".into(),
        ));
    }

    let calendar_id = match &request.calendar_id {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                None
            } else {
                check_no_nul("calendar_id", trimmed)?;
                Some(trimmed.to_owned())
            }
        }
        None => None,
    };

    if let Some(desc) = &request.description {
        check_no_nul("description", desc)?;
    }
    if let Some(loc) = &request.location {
        check_no_nul("location", loc)?;
    }
    let time_zone = normalize_optional_timezone(request.time_zone.as_deref())?;
    let url = normalize_optional_url(request.url.as_deref())?;

    Ok(CreateEventRequest {
        calendar_id,
        title: title.to_owned(),
        description: request.description.clone(),
        location: request.location.clone(),
        start_ms: request.start_ms,
        end_ms: request.end_ms,
        all_day: request.all_day,
        time_zone,
        url,
    })
}

/// Validates and normalizes an event ID and [`UpdateEventRequest`] patch.
pub(crate) fn validate_update_request(
    event_id: &str,
    patch: &UpdateEventRequest,
) -> Result<(String, UpdateEventRequest), CalendarError> {
    let id = validate_event_id(event_id)?;

    if let Some(title) = &patch.title {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return Err(CalendarError::InvalidInput(
                "updated event title must not be empty".into(),
            ));
        }
        check_no_nul("title", trimmed)?;
    }
    if let (Some(start_ms), Some(end_ms)) = (patch.start_ms, patch.end_ms)
        && end_ms < start_ms
    {
        return Err(CalendarError::InvalidInput(
            "end_ms must be greater than or equal to start_ms".into(),
        ));
    }

    let calendar_id = match &patch.calendar_id {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                return Err(CalendarError::InvalidInput(
                    "calendar_id patch must not be empty".into(),
                ));
            }
            check_no_nul("calendar_id", trimmed)?;
            Some(trimmed.to_owned())
        }
        None => None,
    };

    if let Some(desc) = &patch.description {
        check_no_nul("description", desc)?;
    }
    if let Some(loc) = &patch.location {
        check_no_nul("location", loc)?;
    }
    let time_zone = normalize_optional_timezone(patch.time_zone.as_deref())?;
    let url = normalize_optional_url_patch(patch.url.as_deref())?;

    let normalized = UpdateEventRequest {
        calendar_id,
        title: patch.title.as_deref().map(|t| t.trim().to_owned()),
        description: patch.description.clone(),
        location: patch.location.clone(),
        start_ms: patch.start_ms,
        end_ms: patch.end_ms,
        all_day: patch.all_day,
        time_zone,
        url,
    };

    Ok((id, normalized))
}

/// Validates and trims an event ID.
pub(crate) fn validate_event_id(event_id: &str) -> Result<String, CalendarError> {
    let trimmed = event_id.trim();
    if trimmed.is_empty() {
        return Err(CalendarError::InvalidInput(
            "event_id must not be empty".into(),
        ));
    }
    check_no_nul("event_id", trimmed)?;
    Ok(trimmed.to_owned())
}

/// Validates and trims an optional calendar ID for delete operations.
pub(crate) fn validate_optional_calendar_id(
    calendar_id: Option<&str>,
) -> Result<Option<String>, CalendarError> {
    match calendar_id {
        Some(raw) => {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                Ok(None)
            } else {
                check_no_nul("calendar_id", trimmed)?;
                Ok(Some(trimmed.to_owned()))
            }
        }
        None => Ok(None),
    }
}

fn check_no_nul(field: &str, value: &str) -> Result<(), CalendarError> {
    if value.contains('\0') {
        return Err(CalendarError::InvalidInput(format!(
            "{field} must not contain NUL bytes"
        )));
    }
    Ok(())
}

fn normalize_optional_timezone(raw: Option<&str>) -> Result<Option<String>, CalendarError> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Err(CalendarError::InvalidInput(
            "time_zone must not be empty".into(),
        ));
    }
    check_no_nul("time_zone", trimmed)?;
    if trimmed.chars().any(char::is_whitespace) {
        return Err(CalendarError::InvalidInput(format!(
            "time_zone '{trimmed}' must not contain whitespace"
        )));
    }
    Ok(Some(trimmed.to_owned()))
}

fn normalize_optional_url(raw: Option<&str>) -> Result<Option<String>, CalendarError> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    validate_url_syntax(trimmed)?;
    Ok(Some(trimmed.to_owned()))
}

fn normalize_optional_url_patch(raw: Option<&str>) -> Result<Option<String>, CalendarError> {
    let Some(value) = raw else {
        return Ok(None);
    };
    let trimmed = value.trim();
    if trimmed.is_empty() {
        // Explicit empty string clears the URL.
        return Ok(Some(String::new()));
    }
    validate_url_syntax(trimmed)?;
    Ok(Some(trimmed.to_owned()))
}

fn validate_url_syntax(url: &str) -> Result<(), CalendarError> {
    check_no_nul("url", url)?;
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(CalendarError::InvalidInput(
            "url must not contain whitespace or control characters".into(),
        ));
    }
    let Some((scheme, rest)) = url.split_once(':') else {
        return Err(CalendarError::InvalidInput(format!(
            "url '{url}' must include a scheme (for example https://)"
        )));
    };
    if scheme.is_empty()
        || !scheme
            .chars()
            .next()
            .is_some_and(|c| c.is_ascii_alphabetic())
        || !scheme
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
        || rest.is_empty()
    {
        return Err(CalendarError::InvalidInput(format!(
            "url '{url}' has an invalid scheme"
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_invalid_query_range() {
        let err = validate_query(&EventQuery::new(2_000, 1_000)).unwrap_err();
        assert!(matches!(err, CalendarError::InvalidInput(_)));
        assert!(validate_query(&EventQuery::new(1_000, 1_000)).is_ok());
    }

    #[test]
    fn rejects_empty_title_or_reversed_times_on_create() {
        let empty = CreateEventRequest::new("   ", 100, 200);
        assert!(matches!(
            validate_create_request(&empty),
            Err(CalendarError::InvalidInput(_))
        ));

        let reversed = CreateEventRequest::new("Standup", 200, 100);
        assert!(matches!(
            validate_create_request(&reversed),
            Err(CalendarError::InvalidInput(_))
        ));
    }

    #[test]
    fn validates_timezone_and_url_inputs() {
        let bad_tz = CreateEventRequest::new("Sync", 100, 200).time_zone("America/New York");
        assert!(matches!(
            validate_create_request(&bad_tz),
            Err(CalendarError::InvalidInput(_))
        ));

        let bad_url = CreateEventRequest::new("Sync", 100, 200).url("not a url");
        assert!(matches!(
            validate_create_request(&bad_url),
            Err(CalendarError::InvalidInput(_))
        ));

        let ok = CreateEventRequest::new("  Sync  ", 100, 200)
            .time_zone("UTC")
            .url("https://example.com/meeting");
        let normalized = validate_create_request(&ok).unwrap();
        assert_eq!(normalized.title, "Sync");
        assert_eq!(normalized.time_zone.as_deref(), Some("UTC"));
        assert_eq!(
            normalized.url.as_deref(),
            Some("https://example.com/meeting")
        );
    }

    #[test]
    fn rejects_nul_bytes_and_empty_event_ids() {
        assert!(matches!(
            validate_event_id("  "),
            Err(CalendarError::InvalidInput(_))
        ));
        assert!(matches!(
            validate_event_id("evt\0id"),
            Err(CalendarError::InvalidInput(_))
        ));
        assert!(matches!(
            validate_update_request("evt-1", &UpdateEventRequest::new().title("   ")),
            Err(CalendarError::InvalidInput(_))
        ));
    }
}
