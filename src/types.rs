use nsh_core::prelude::PropEnum;
use serde::{Deserialize, Serialize};

/// Authorization state for accessing the host OS calendar store.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, PropEnum)]
#[serde(rename_all = "snake_case")]
pub enum PermissionStatus {
    /// Full read and write access to calendars and events.
    Granted,
    /// Write-only access (e.g., iOS 17+ / macOS 14+ add-only access, or Android `WRITE_CALENDAR` without read).
    ///
    /// Permits creating new events, but does not permit listing calendars/events or modifying/deleting
    /// existing events (which require reading the existing event first).
    WriteOnly,
    /// Read-only access (e.g., Android `READ_CALENDAR` without `WRITE_CALENDAR`).
    ReadOnly,
    /// Access was denied by the user or restricted by device policy.
    Denied,
    /// The user has not been prompted for calendar access yet.
    #[default]
    Undetermined,
    /// Calendar access is unavailable on this platform, missing manifest/Info.plist declarations, or headless.
    Unavailable,
}

impl PermissionStatus {
    /// Returns `true` when reading calendars and events is permitted.
    pub const fn can_read(self) -> bool {
        matches!(self, Self::Granted | Self::ReadOnly)
    }

    /// Returns `true` when creating new events is permitted.
    ///
    /// Note that updating or deleting existing events requires [`Self::can_modify_existing`]
    /// (full read and write access), because existing events must be read before mutation.
    pub const fn can_write(self) -> bool {
        matches!(self, Self::Granted | Self::WriteOnly)
    }

    /// Returns `true` when updating or deleting existing events is permitted (requires full access).
    pub const fn can_modify_existing(self) -> bool {
        matches!(self, Self::Granted)
    }

    /// Returns `true` when full read/write access is granted.
    pub const fn is_granted(self) -> bool {
        matches!(self, Self::Granted)
    }

    /// Canonical snake_case representation.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Granted => "granted",
            Self::WriteOnly => "write_only",
            Self::ReadOnly => "read_only",
            Self::Denied => "denied",
            Self::Undetermined => "undetermined",
            Self::Unavailable => "unavailable",
        }
    }

    /// Parses a permission status string, returning [`Self::Unavailable`] for unknown values.
    pub fn from_str_lossy(raw: &str) -> Self {
        match raw.trim() {
            "granted" => Self::Granted,
            "write_only" | "writeOnly" => Self::WriteOnly,
            "read_only" | "readOnly" => Self::ReadOnly,
            "denied" => Self::Denied,
            "undetermined" => Self::Undetermined,
            _ => Self::Unavailable,
        }
    }
}

/// Metadata describing an OS calendar container.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Calendar {
    /// Platform-specific calendar identifier.
    pub id: String,
    /// Human-readable calendar display name.
    pub title: String,
    /// Owning account or source name (e.g. `"iCloud"`, `"user@example.com"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_name: Option<String>,
    /// Account or source type (e.g. `"caldav"`, `"local"`, `"com.google"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account_type: Option<String>,
    /// Calendar tint color formatted as `#RRGGBB`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub color: Option<String>,
    /// Whether the calendar cannot be modified by this app.
    #[serde(default)]
    pub read_only: bool,
    /// Whether this calendar is the user's primary/default calendar for new events.
    #[serde(default)]
    pub is_primary: bool,
}

/// Participation status of an event attendee.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, PropEnum)]
#[serde(rename_all = "snake_case")]
pub enum AttendeeStatus {
    /// Attendee accepted the invitation.
    Accepted,
    /// Attendee declined the invitation.
    Declined,
    /// Attendee tentatively accepted the invitation.
    Tentative,
    /// Attendee has not responded or status is unknown.
    #[default]
    NeedsAction,
}

/// Participant invited to a calendar event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Attendee {
    /// Display name of the attendee, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Email address of the attendee, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Invitation response status.
    #[serde(default)]
    pub status: AttendeeStatus,
}

/// Scheduling status of a calendar event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, PropEnum)]
#[serde(rename_all = "lowercase")]
pub enum EventStatus {
    /// Event is confirmed.
    #[default]
    Confirmed,
    /// Event is tentative.
    Tentative,
    /// Event is cancelled.
    Cancelled,
}

/// A calendar event or expanded recurring event occurrence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CalendarEvent {
    /// Platform-specific event identifier.
    pub id: String,
    /// Identifier of the calendar containing this event.
    pub calendar_id: String,
    /// Event title/summary (may be empty if the OS event has no title).
    #[serde(default)]
    pub title: String,
    /// Optional notes or description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional location text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// Start timestamp in Unix epoch milliseconds.
    pub start_ms: i64,
    /// End timestamp in Unix epoch milliseconds.
    pub end_ms: i64,
    /// Whether this event spans whole days.
    #[serde(default)]
    pub all_day: bool,
    /// Whether this event belongs to a recurring series or detached recurrence.
    ///
    /// Updating or deleting recurring events is currently rejected with
    /// [`crate::CalendarError::Unsupported`] until occurrence-scope selection is supported.
    #[serde(default)]
    pub recurring: bool,
    /// Optional IANA time zone identifier (e.g. `"America/Los_Angeles"`, `"UTC"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
    /// Optional URL associated with the event (Apple EventKit only; omitted on Android).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Occurrence start timestamp in Unix epoch milliseconds for expanded instances.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub occurrence_start_ms: Option<i64>,
    /// Event status (`confirmed`, `tentative`, or `cancelled`).
    #[serde(default)]
    pub status: EventStatus,
    /// Organizer display name or address, if available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organizer: Option<String>,
    /// Attendees attached to the event, if available.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attendees: Vec<Attendee>,
}

/// Query parameters for listing events within a time window.
///
/// Overlap semantics are consistent across Apple, Android, and fake backends:
/// - For non-empty intervals (`start_ms < end_ms`): matches non-zero events with
///   `event.end_ms > start_ms && event.start_ms < end_ms`, and zero-duration events with
///   `event.start_ms >= start_ms && event.start_ms <= end_ms`.
/// - For point-in-time queries (`start_ms == end_ms`): matches any event with
///   `event.start_ms <= start_ms && event.end_ms >= start_ms`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventQuery {
    /// Start of the query window in Unix epoch milliseconds.
    pub start_ms: i64,
    /// End of the query window in Unix epoch milliseconds (must be `>= start_ms`).
    pub end_ms: i64,
    /// Optional calendar ID filter (`None` queries all visible calendars; `Some(vec![])` returns empty).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar_ids: Option<Vec<String>>,
}

impl EventQuery {
    /// Creates a new query covering `[start_ms, end_ms]` across all calendars.
    pub const fn new(start_ms: i64, end_ms: i64) -> Self {
        Self {
            start_ms,
            end_ms,
            calendar_ids: None,
        }
    }

    /// Restricts the query to the provided calendar identifiers.
    pub fn with_calendar_ids(mut self, ids: impl IntoIterator<Item = impl Into<String>>) -> Self {
        self.calendar_ids = Some(ids.into_iter().map(Into::into).collect());
        self
    }

    /// Restricts the query to a single calendar identifier.
    pub fn with_calendar_id(mut self, id: impl Into<String>) -> Self {
        self.calendar_ids = Some(vec![id.into()]);
        self
    }
}

/// Input payload for creating a new calendar event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateEventRequest {
    /// Target calendar identifier (`None` selects the OS default writable calendar).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar_id: Option<String>,
    /// Non-empty event title.
    pub title: String,
    /// Optional event notes/description.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Optional event location.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// Start timestamp in Unix epoch milliseconds.
    pub start_ms: i64,
    /// End timestamp in Unix epoch milliseconds (must be `>= start_ms`).
    pub end_ms: i64,
    /// Whether this event is an all-day event.
    #[serde(default)]
    pub all_day: bool,
    /// Optional IANA time zone identifier (e.g. `"UTC"`, `"Asia/Shanghai"`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
    /// Optional URL associated with the event (Apple EventKit only; ignored on Android).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl CreateEventRequest {
    /// Creates a new event request with the required title and time range.
    pub fn new(title: impl Into<String>, start_ms: i64, end_ms: i64) -> Self {
        Self {
            calendar_id: None,
            title: title.into(),
            description: None,
            location: None,
            start_ms,
            end_ms,
            all_day: false,
            time_zone: None,
            url: None,
        }
    }

    /// Sets the target calendar ID.
    pub fn calendar_id(mut self, calendar_id: impl Into<String>) -> Self {
        self.calendar_id = Some(calendar_id.into());
        self
    }

    /// Sets the event description/notes.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Sets the event location.
    pub fn location(mut self, location: impl Into<String>) -> Self {
        self.location = Some(location.into());
        self
    }

    /// Marks whether this event is an all-day event.
    pub const fn all_day(mut self, all_day: bool) -> Self {
        self.all_day = all_day;
        self
    }

    /// Sets the IANA time zone identifier for this event.
    pub fn time_zone(mut self, time_zone: impl Into<String>) -> Self {
        self.time_zone = Some(time_zone.into());
        self
    }

    /// Sets the URL associated with this event (Apple EventKit only; ignored on Android).
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }
}

/// Partial patch for updating an existing calendar event.
///
/// Only fields set to `Some(...)` are modified; omitted (`None`) fields keep their existing values.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateEventRequest {
    /// Move the event to a different writable calendar.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub calendar_id: Option<String>,
    /// New non-empty title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Updated description/notes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Updated location.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    /// Updated start timestamp in Unix epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_ms: Option<i64>,
    /// Updated end timestamp in Unix epoch milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub end_ms: Option<i64>,
    /// Updated all-day flag.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub all_day: Option<bool>,
    /// Updated IANA time zone identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_zone: Option<String>,
    /// Updated URL (empty string clears the URL on Apple platforms; ignored on Android).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

impl UpdateEventRequest {
    /// Creates an empty patch with no fields set.
    pub fn new() -> Self {
        Self::default()
    }

    /// Moves the event to `calendar_id`.
    pub fn calendar_id(mut self, calendar_id: impl Into<String>) -> Self {
        self.calendar_id = Some(calendar_id.into());
        self
    }

    /// Updates the title.
    pub fn title(mut self, title: impl Into<String>) -> Self {
        self.title = Some(title.into());
        self
    }

    /// Updates the description/notes.
    pub fn description(mut self, description: impl Into<String>) -> Self {
        self.description = Some(description.into());
        self
    }

    /// Updates the location.
    pub fn location(mut self, location: impl Into<String>) -> Self {
        self.location = Some(location.into());
        self
    }

    /// Updates the start timestamp in Unix epoch milliseconds.
    pub const fn start_ms(mut self, start_ms: i64) -> Self {
        self.start_ms = Some(start_ms);
        self
    }

    /// Updates the end timestamp in Unix epoch milliseconds.
    pub const fn end_ms(mut self, end_ms: i64) -> Self {
        self.end_ms = Some(end_ms);
        self
    }

    /// Updates the all-day flag.
    pub const fn all_day(mut self, all_day: bool) -> Self {
        self.all_day = Some(all_day);
        self
    }

    /// Updates the IANA time zone identifier.
    pub fn time_zone(mut self, time_zone: impl Into<String>) -> Self {
        self.time_zone = Some(time_zone.into());
        self
    }

    /// Updates the URL (Apple EventKit only; ignored on Android).
    pub fn url(mut self, url: impl Into<String>) -> Self {
        self.url = Some(url.into());
        self
    }
}
