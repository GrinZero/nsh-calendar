//! Fallback backend for targets without a native system calendar bridge (Linux, Windows, Web).

use crate::{
    Calendar, CalendarError, CalendarEvent, CreateEventRequest, EventQuery, PermissionStatus,
    UpdateEventRequest,
    backend::{BackendFuture, CalendarBackend},
};

const UNSUPPORTED_MSG: &str = "system calendar is only supported on iOS, macOS, and Android (use FakeCalendarBackend for tests)";

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct UnsupportedBackend;

impl CalendarBackend for UnsupportedBackend {
    fn check_permission(&self) -> BackendFuture<'_, PermissionStatus> {
        Box::pin(async { Ok(PermissionStatus::Unavailable) })
    }

    fn request_permission(&self) -> BackendFuture<'_, PermissionStatus> {
        Box::pin(async { Ok(PermissionStatus::Unavailable) })
    }

    fn open_settings(&self) -> BackendFuture<'_, bool> {
        Box::pin(async { Ok(false) })
    }

    fn list_calendars(&self) -> BackendFuture<'_, Vec<Calendar>> {
        Box::pin(async { Err(CalendarError::Unsupported(UNSUPPORTED_MSG.into())) })
    }

    fn list_events<'a>(&'a self, _query: &'a EventQuery) -> BackendFuture<'a, Vec<CalendarEvent>> {
        Box::pin(async { Err(CalendarError::Unsupported(UNSUPPORTED_MSG.into())) })
    }

    fn create_event<'a>(
        &'a self,
        _request: &'a CreateEventRequest,
    ) -> BackendFuture<'a, CalendarEvent> {
        Box::pin(async { Err(CalendarError::Unsupported(UNSUPPORTED_MSG.into())) })
    }

    fn update_event<'a>(
        &'a self,
        _event_id: &'a str,
        _patch: &'a UpdateEventRequest,
    ) -> BackendFuture<'a, CalendarEvent> {
        Box::pin(async { Err(CalendarError::Unsupported(UNSUPPORTED_MSG.into())) })
    }

    fn delete_event<'a>(
        &'a self,
        _event_id: &'a str,
        _calendar_id: Option<&'a str>,
    ) -> BackendFuture<'a, ()> {
        Box::pin(async { Err(CalendarError::Unsupported(UNSUPPORTED_MSG.into())) })
    }
}
