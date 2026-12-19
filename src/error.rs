use thiserror::Error;

/// Structured errors returned by calendar operations across all backends.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CalendarError {
    /// The user or OS denied the required calendar permission.
    #[error("calendar permission denied: {0}")]
    PermissionDenied(String),

    /// The requested calendar or event does not exist.
    #[error("calendar resource not found: {0}")]
    NotFound(String),

    /// Caller supplied an invalid query, event ID, time range, or field value.
    #[error("invalid calendar input: {0}")]
    InvalidInput(String),

    /// Attempted to create, modify, or delete an event on a read-only calendar.
    #[error("calendar is read-only: {0}")]
    ReadOnlyCalendar(String),

    /// An interactive OS call (such as permission prompt) timed out.
    #[error("calendar operation timed out: {0}")]
    Timeout(String),

    /// System calendar access is unavailable on this platform or runtime environment.
    #[error("system calendar is unsupported: {0}")]
    Unsupported(String),

    /// An unexpected OS or serialization failure occurred in the backend.
    #[error("calendar backend error: {0}")]
    Backend(String),
}

impl CalendarError {
    /// Stable machine-readable error code for JS/TSX callers and telemetry.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::PermissionDenied(_) => "ERR_CALENDAR_PERMISSION_DENIED",
            Self::NotFound(_) => "ERR_CALENDAR_NOT_FOUND",
            Self::InvalidInput(_) => "ERR_CALENDAR_INVALID_INPUT",
            Self::ReadOnlyCalendar(_) => "ERR_CALENDAR_READ_ONLY",
            Self::Timeout(_) => "ERR_CALENDAR_TIMEOUT",
            Self::Unsupported(_) => "ERR_CALENDAR_UNSUPPORTED",
            Self::Backend(_) => "ERR_CALENDAR_BACKEND",
        }
    }

    /// Parses a native error string prefixed with a known `ERR_CALENDAR_*` code into a typed error.
    pub fn from_native_detail(detail: &str) -> Self {
        let trimmed = detail.trim();
        let (code, message) = split_error_code(trimmed);
        let reason = if message.is_empty() {
            trimmed.to_owned()
        } else {
            message.to_owned()
        };

        match code {
            Some("ERR_CALENDAR_PERMISSION_DENIED") => Self::PermissionDenied(reason),
            Some("ERR_CALENDAR_NOT_FOUND") => Self::NotFound(reason),
            Some("ERR_CALENDAR_INVALID_INPUT") => Self::InvalidInput(reason),
            Some("ERR_CALENDAR_READ_ONLY") => Self::ReadOnlyCalendar(reason),
            Some("ERR_CALENDAR_TIMEOUT") => Self::Timeout(reason),
            Some("ERR_CALENDAR_UNSUPPORTED") => Self::Unsupported(reason),
            Some("ERR_CALENDAR_BACKEND") => Self::Backend(reason),
            _ => Self::Backend(if trimmed.is_empty() {
                "unknown native calendar failure".to_owned()
            } else {
                trimmed.to_owned()
            }),
        }
    }
}

fn split_error_code(raw: &str) -> (Option<&str>, &str) {
    let Some(rest) = raw.strip_prefix("ERR_") else {
        return (None, raw);
    };
    let split_at = rest
        .find(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
        .unwrap_or(rest.len());
    let code = &raw[..4 + split_at];
    let message = raw[4 + split_at..].trim_start_matches(':').trim();
    (Some(code), message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_native_error_codes_to_typed_variants() {
        assert_eq!(
            CalendarError::from_native_detail("ERR_CALENDAR_PERMISSION_DENIED: access denied"),
            CalendarError::PermissionDenied("access denied".into())
        );
        assert_eq!(
            CalendarError::from_native_detail("ERR_CALENDAR_NOT_FOUND: missing event"),
            CalendarError::NotFound("missing event".into())
        );
        assert_eq!(
            CalendarError::from_native_detail("ERR_CALENDAR_READ_ONLY: subscribed calendar"),
            CalendarError::ReadOnlyCalendar("subscribed calendar".into())
        );
        assert_eq!(
            CalendarError::from_native_detail("ERR_CALENDAR_INVALID_INPUT: bad time range"),
            CalendarError::InvalidInput("bad time range".into())
        );
        assert_eq!(
            CalendarError::from_native_detail("ERR_CALENDAR_TIMEOUT: timed out"),
            CalendarError::Timeout("timed out".into())
        );
        assert_eq!(
            CalendarError::from_native_detail("ERR_CALENDAR_UNSUPPORTED: no bundle id"),
            CalendarError::Unsupported("no bundle id".into())
        );
        assert_eq!(
            CalendarError::from_native_detail("ERR_CALENDAR_BACKEND: sqlite busy"),
            CalendarError::Backend("sqlite busy".into())
        );
        assert_eq!(
            CalendarError::from_native_detail("unexpected failure"),
            CalendarError::Backend("unexpected failure".into())
        );
        assert_eq!(
            CalendarError::from_native_detail("   "),
            CalendarError::Backend("unknown native calendar failure".into())
        );
    }

    #[test]
    fn exposes_stable_error_codes() {
        assert_eq!(
            CalendarError::PermissionDenied("x".into()).code(),
            "ERR_CALENDAR_PERMISSION_DENIED"
        );
        assert_eq!(
            CalendarError::NotFound("x".into()).code(),
            "ERR_CALENDAR_NOT_FOUND"
        );
        assert_eq!(
            CalendarError::InvalidInput("x".into()).code(),
            "ERR_CALENDAR_INVALID_INPUT"
        );
        assert_eq!(
            CalendarError::ReadOnlyCalendar("x".into()).code(),
            "ERR_CALENDAR_READ_ONLY"
        );
        assert_eq!(
            CalendarError::Timeout("x".into()).code(),
            "ERR_CALENDAR_TIMEOUT"
        );
        assert_eq!(
            CalendarError::Unsupported("x".into()).code(),
            "ERR_CALENDAR_UNSUPPORTED"
        );
        assert_eq!(
            CalendarError::Backend("x".into()).code(),
            "ERR_CALENDAR_BACKEND"
        );
    }
}
