//! Cross-platform system calendar `nshm` for Native Shell (NSH) apps.
//!
//! `nsh-calendar` provides a strongly-typed Rust API and NSH `#[native_module("nsh-calendar")]`
//! bindings over each platform's native calendar store:
//!
//! - **iOS & macOS**: Apple `EventKit` (`requestFullAccessToEventsWithCompletion:` on iOS 17+ /
//!   macOS 14+ with automatic fallback on earlier OS versions)
//! - **Android**: `CalendarContract` over JNI with `ndk-context` and `nsh-platform-android`
//!   runtime permissions (`READ_CALENDAR` / `WRITE_CALENDAR`)
//! - **Testing / Headless**: [`FakeCalendarBackend`] (enabled by default via the `fake` feature)
//! - **Linux / Windows / Web**: Compiles cleanly and returns [`CalendarError::Unsupported`]
//!
//! # Quick Start (Rust)
//!
//! ```no_run
//! use nsh_calendar::{CreateEventRequest, EventQuery, PermissionStatus};
//!
//! # async fn example() -> Result<(), nsh_calendar::CalendarError> {
//! if nsh_calendar::check_permission().await? == PermissionStatus::Undetermined {
//!     nsh_calendar::request_permission().await?;
//! }
//! let calendars = nsh_calendar::list_calendars().await?;
//! let events = nsh_calendar::list_events(&EventQuery::new(1_700_000_000_000, 1_700_086_400_000)).await?;
//! let created = nsh_calendar::create_event(
//!     &CreateEventRequest::new("Team Sync", 1_700_003_600_000, 1_700_007_200_000)
//!         .location("Room 4B"),
//! ).await?;
//! let _ = (calendars, events, created);
//! # Ok(())
//! # }
//! ```

#![warn(missing_docs)]

mod backend;
mod error;
mod nsh_module;
mod types;
mod validation;

use std::sync::{Arc, RwLock};

use nsh_core::prelude::*;

pub use backend::{BackendFuture, CalendarBackend, PlatformBackend};
#[cfg(any(feature = "fake", test))]
pub use backend::{FakeCalendarBackend, FakeOperation};
pub use error::CalendarError;
pub use types::{
    Attendee, AttendeeStatus, Calendar, CalendarEvent, CreateEventRequest, EventQuery, EventStatus,
    PermissionStatus, UpdateEventRequest,
};

static OVERRIDE_BACKEND: RwLock<Option<Arc<dyn CalendarBackend>>> = RwLock::new(None);

/// Installs a custom process-wide [`CalendarBackend`] override for the top-level convenience
/// functions and the `#[native_module("nsh-calendar")]` TSX bindings.
///
/// Useful in headless tests or embedding hosts that want to intercept system calendar calls.
pub fn set_backend(backend: Arc<dyn CalendarBackend>) {
    *OVERRIDE_BACKEND
        .write()
        .unwrap_or_else(|err| err.into_inner()) = Some(backend);
}

/// Removes any backend installed via [`set_backend`], restoring [`PlatformBackend`].
pub fn clear_backend() {
    *OVERRIDE_BACKEND
        .write()
        .unwrap_or_else(|err| err.into_inner()) = None;
}

fn active_client() -> CalendarClient {
    let custom = OVERRIDE_BACKEND
        .read()
        .unwrap_or_else(|err| err.into_inner())
        .clone();
    match custom {
        Some(backend) => CalendarClient::with_backend(backend),
        None => CalendarClient::system(),
    }
}

/// Ergonomic client handle wrapping a [`CalendarBackend`] with shared input validation.
///
/// Use [`CalendarClient::system`] for the host OS calendar store or
/// [`CalendarClient::with_backend`] with [`FakeCalendarBackend`] for isolated parallel tests.
#[derive(Clone)]
pub struct CalendarClient {
    backend: Arc<dyn CalendarBackend>,
}

impl std::fmt::Debug for CalendarClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CalendarClient").finish_non_exhaustive()
    }
}

impl CalendarClient {
    /// Creates a client backed by the host platform's native calendar store ([`PlatformBackend`]).
    pub fn system() -> Self {
        Self {
            backend: Arc::new(PlatformBackend),
        }
    }

    /// Creates a client backed by a caller-supplied [`CalendarBackend`] (such as [`FakeCalendarBackend`]).
    pub fn with_backend(backend: Arc<dyn CalendarBackend>) -> Self {
        Self { backend }
    }

    /// Synchronously checks the current OS calendar permission status without prompting the user.
    pub fn check_permission_sync(&self) -> Result<PermissionStatus, CalendarError> {
        self.backend.check_permission_sync()
    }

    /// Checks the current OS calendar permission status without prompting the user.
    pub async fn check_permission(&self) -> Result<PermissionStatus, CalendarError> {
        self.backend.check_permission().await
    }

    /// Requests OS calendar permission from the user and resolves with the updated status.
    pub async fn request_permission(&self) -> Result<PermissionStatus, CalendarError> {
        self.backend.request_permission().await
    }

    /// Opens the host OS settings screen for calendar permissions (`false` when unavailable).
    pub async fn open_settings(&self) -> Result<bool, CalendarError> {
        self.backend.open_settings().await
    }

    /// Lists visible system calendars.
    pub async fn list_calendars(&self) -> Result<Vec<Calendar>, CalendarError> {
        self.backend.list_calendars().await
    }

    /// Lists events overlapping `query`, validating the query range before invoking the backend.
    pub async fn list_events(
        &self,
        query: &EventQuery,
    ) -> Result<Vec<CalendarEvent>, CalendarError> {
        validation::validate_query(query)?;
        self.backend.list_events(query).await
    }

    /// Creates a new event after validating and normalizing `request`.
    pub async fn create_event(
        &self,
        request: &CreateEventRequest,
    ) -> Result<CalendarEvent, CalendarError> {
        let normalized = validation::validate_create_request(request)?;
        self.backend.create_event(&normalized).await
    }

    /// Updates an existing event after validating `event_id` and `patch`.
    pub async fn update_event(
        &self,
        event_id: &str,
        patch: &UpdateEventRequest,
    ) -> Result<CalendarEvent, CalendarError> {
        let (id, normalized) = validation::validate_update_request(event_id, patch)?;
        self.backend.update_event(&id, &normalized).await
    }

    /// Deletes an existing event by `event_id`, optionally constrained to `calendar_id`.
    pub async fn delete_event(
        &self,
        event_id: &str,
        calendar_id: Option<&str>,
    ) -> Result<(), CalendarError> {
        let id = validation::validate_event_id(event_id)?;
        let cal_id = validation::validate_optional_calendar_id(calendar_id)?;
        self.backend.delete_event(&id, cal_id.as_deref()).await
    }
}

/// Synchronously checks the current OS calendar permission status without prompting the user.
pub fn check_permission_sync() -> Result<PermissionStatus, CalendarError> {
    active_client().check_permission_sync()
}

/// Checks the current OS calendar permission status without prompting the user.
pub async fn check_permission() -> Result<PermissionStatus, CalendarError> {
    active_client().check_permission().await
}

/// Requests OS calendar permission from the user and resolves with the resulting status.
pub async fn request_permission() -> Result<PermissionStatus, CalendarError> {
    active_client().request_permission().await
}

/// Opens the OS settings page for calendar permissions (`false` when unavailable).
pub async fn open_settings() -> Result<bool, CalendarError> {
    active_client().open_settings().await
}

/// Lists visible system calendars.
pub async fn list_calendars() -> Result<Vec<Calendar>, CalendarError> {
    active_client().list_calendars().await
}

/// Lists system calendar events overlapping `query`.
pub async fn list_events(query: &EventQuery) -> Result<Vec<CalendarEvent>, CalendarError> {
    active_client().list_events(query).await
}

/// Creates a new system calendar event.
pub async fn create_event(request: &CreateEventRequest) -> Result<CalendarEvent, CalendarError> {
    active_client().create_event(request).await
}

/// Updates an existing system calendar event identified by `event_id`.
pub async fn update_event(
    event_id: &str,
    patch: &UpdateEventRequest,
) -> Result<CalendarEvent, CalendarError> {
    active_client().update_event(event_id, patch).await
}

/// Deletes an existing system calendar event identified by `event_id`.
pub async fn delete_event(event_id: &str, calendar_id: Option<&str>) -> Result<(), CalendarError> {
    active_client().delete_event(event_id, calendar_id).await
}

#[native_module("nsh-calendar")]
fn native(registry: &mut Registry) {
    registry.module::<nsh_module::Calendar>();
}
