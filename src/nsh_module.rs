//! NSH `#[native_module("nsh-calendar")]` JavaScript/TSX bindings.

use nsh_core::{element::JsError, prelude::*};

use crate::{
    Attendee, AttendeeStatus, Calendar as CalendarInfo, CalendarError, CalendarEvent,
    CreateEventRequest, EventQuery, EventStatus, PermissionStatus, UpdateEventRequest,
};

const MAX_SAFE_JS_INTEGER: f64 = 9_007_199_254_740_991.0;

fn millis_from_js(field: &str, value: f64) -> Result<i64, JsError> {
    if !value.is_finite() || value.fract() != 0.0 || value.abs() > MAX_SAFE_JS_INTEGER {
        return Err(JsError::Range(format!(
            "{field} must be a finite integer epoch millisecond timestamp"
        ))
        .with_code("ERR_CALENDAR_INVALID_INPUT"));
    }
    Ok(value as i64)
}

fn to_js_error(error: CalendarError) -> JsError {
    let code = error.code();
    match &error {
        CalendarError::InvalidInput(_) => JsError::Range(error.to_string()).with_code(code),
        _ => JsError::Error(error.to_string()).with_code(code),
    }
}

/// System calendar info returned to TSX callers.
#[derive(Debug, Clone, PartialEq, Eq, JsObject)]
pub(crate) struct JsCalendar {
    id: String,
    title: String,
    account_name: Option<String>,
    account_type: Option<String>,
    color: Option<String>,
    read_only: bool,
    is_primary: bool,
}

impl From<CalendarInfo> for JsCalendar {
    fn from(cal: CalendarInfo) -> Self {
        Self {
            id: cal.id,
            title: cal.title,
            account_name: cal.account_name,
            account_type: cal.account_type,
            color: cal.color,
            read_only: cal.read_only,
            is_primary: cal.is_primary,
        }
    }
}

/// Event attendee returned to TSX callers.
#[derive(Debug, Clone, PartialEq, Eq, JsObject)]
pub(crate) struct JsAttendee {
    name: Option<String>,
    email: Option<String>,
    status: AttendeeStatus,
}

impl From<Attendee> for JsAttendee {
    fn from(attendee: Attendee) -> Self {
        Self {
            name: attendee.name,
            email: attendee.email,
            status: attendee.status,
        }
    }
}

/// System calendar event returned to TSX callers.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub(crate) struct JsCalendarEvent {
    id: String,
    calendar_id: String,
    title: String,
    description: Option<String>,
    location: Option<String>,
    start_ms: f64,
    end_ms: f64,
    all_day: bool,
    recurring: bool,
    time_zone: Option<String>,
    url: Option<String>,
    occurrence_start_ms: Option<f64>,
    status: EventStatus,
    organizer: Option<String>,
    attendees: Vec<JsAttendee>,
}

impl From<CalendarEvent> for JsCalendarEvent {
    fn from(ev: CalendarEvent) -> Self {
        Self {
            id: ev.id,
            calendar_id: ev.calendar_id,
            title: ev.title,
            description: ev.description,
            location: ev.location,
            start_ms: ev.start_ms as f64,
            end_ms: ev.end_ms as f64,
            all_day: ev.all_day,
            recurring: ev.recurring,
            time_zone: ev.time_zone,
            url: ev.url,
            occurrence_start_ms: ev.occurrence_start_ms.map(|ms| ms as f64),
            status: ev.status,
            organizer: ev.organizer,
            attendees: ev.attendees.into_iter().map(JsAttendee::from).collect(),
        }
    }
}

/// Query options passed to `Calendar.listEvents(query)`.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub(crate) struct JsEventQuery {
    start_ms: f64,
    end_ms: f64,
    calendar_ids: Option<Vec<String>>,
}

/// Input options passed to `Calendar.createEvent(request)`.
#[derive(Debug, Clone, PartialEq, JsObject)]
pub(crate) struct JsCreateEventRequest {
    calendar_id: Option<String>,
    title: String,
    description: Option<String>,
    location: Option<String>,
    start_ms: f64,
    end_ms: f64,
    all_day: Option<bool>,
    time_zone: Option<String>,
    url: Option<String>,
}

/// Partial patch passed to `Calendar.updateEvent(eventId, patch)`.
#[derive(Debug, Clone, Default, PartialEq, JsObject)]
pub(crate) struct JsUpdateEventRequest {
    calendar_id: Option<String>,
    title: Option<String>,
    description: Option<String>,
    location: Option<String>,
    start_ms: Option<f64>,
    end_ms: Option<f64>,
    all_day: Option<bool>,
    time_zone: Option<String>,
    url: Option<String>,
}

/// System calendar module exposed to TSX as `import { Calendar } from "nsh-calendar"`.
#[module]
pub(crate) struct Calendar;

#[module]
impl Calendar {
    /// Synchronously checks the current OS calendar permission status without prompting the user.
    pub(crate) fn check_permission_sync() -> Result<PermissionStatus, JsError> {
        crate::check_permission_sync().map_err(to_js_error)
    }

    /// Checks the current OS calendar permission status without prompting the user.
    pub(crate) async fn check_permission() -> Result<PermissionStatus, JsError> {
        crate::check_permission().await.map_err(to_js_error)
    }

    /// Requests OS calendar permission from the user.
    pub(crate) async fn request_permission() -> Result<PermissionStatus, JsError> {
        crate::request_permission().await.map_err(to_js_error)
    }

    /// Opens the OS settings page for calendar permissions.
    pub(crate) async fn open_settings() -> Result<bool, JsError> {
        crate::open_settings().await.map_err(to_js_error)
    }

    /// Lists visible system calendars.
    pub(crate) async fn list_calendars() -> Result<Vec<JsCalendar>, JsError> {
        crate::list_calendars()
            .await
            .map(|cals| cals.into_iter().map(JsCalendar::from).collect())
            .map_err(to_js_error)
    }

    /// Lists system calendar events overlapping `query`.
    pub(crate) async fn list_events(query: JsEventQuery) -> Result<Vec<JsCalendarEvent>, JsError> {
        let query = EventQuery {
            start_ms: millis_from_js("startMs", query.start_ms)?,
            end_ms: millis_from_js("endMs", query.end_ms)?,
            calendar_ids: query.calendar_ids,
        };
        crate::list_events(&query)
            .await
            .map(|events| events.into_iter().map(JsCalendarEvent::from).collect())
            .map_err(to_js_error)
    }

    /// Creates a new system calendar event.
    pub(crate) async fn create_event(
        request: JsCreateEventRequest,
    ) -> Result<JsCalendarEvent, JsError> {
        let request = CreateEventRequest {
            calendar_id: request.calendar_id,
            title: request.title,
            description: request.description,
            location: request.location,
            start_ms: millis_from_js("startMs", request.start_ms)?,
            end_ms: millis_from_js("endMs", request.end_ms)?,
            all_day: request.all_day.unwrap_or(false),
            time_zone: request.time_zone,
            url: request.url,
        };
        crate::create_event(&request)
            .await
            .map(JsCalendarEvent::from)
            .map_err(to_js_error)
    }

    /// Updates an existing system calendar event.
    pub(crate) async fn update_event(
        event_id: String,
        patch: JsUpdateEventRequest,
    ) -> Result<JsCalendarEvent, JsError> {
        let patch = UpdateEventRequest {
            calendar_id: patch.calendar_id,
            title: patch.title,
            description: patch.description,
            location: patch.location,
            start_ms: patch
                .start_ms
                .map(|v| millis_from_js("startMs", v))
                .transpose()?,
            end_ms: patch
                .end_ms
                .map(|v| millis_from_js("endMs", v))
                .transpose()?,
            all_day: patch.all_day,
            time_zone: patch.time_zone,
            url: patch.url,
        };
        crate::update_event(&event_id, &patch)
            .await
            .map(JsCalendarEvent::from)
            .map_err(to_js_error)
    }

    /// Deletes an existing system calendar event.
    pub(crate) async fn delete_event(
        event_id: String,
        calendar_id: Option<String>,
    ) -> Result<(), JsError> {
        crate::delete_event(&event_id, calendar_id.as_deref())
            .await
            .map_err(to_js_error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_non_finite_and_fractional_js_timestamps() {
        assert!(millis_from_js("startMs", f64::NAN).is_err());
        assert!(millis_from_js("startMs", f64::INFINITY).is_err());
        assert!(millis_from_js("startMs", 1234.5).is_err());
        assert!(millis_from_js("startMs", MAX_SAFE_JS_INTEGER + 1024.0).is_err());
        assert_eq!(
            millis_from_js("startMs", 1_700_000_000_000.0).unwrap(),
            1_700_000_000_000
        );
        assert_eq!(
            millis_from_js("startMs", -86_400_000.0).unwrap(),
            -86_400_000
        );
    }
}
