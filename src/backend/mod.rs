#[cfg(target_os = "android")]
mod android;
#[cfg(any(target_os = "ios", target_os = "macos"))]
mod apple;
#[cfg(any(feature = "fake", test))]
mod fake;
#[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
mod unsupported;

use std::{future::Future, pin::Pin};

use crate::{
    Calendar, CalendarError, CalendarEvent, CreateEventRequest, EventQuery, PermissionStatus,
    UpdateEventRequest,
};

#[cfg(any(feature = "fake", test))]
pub use self::fake::{FakeCalendarBackend, FakeOperation};

/// Boxed sendable future returned by [`CalendarBackend`] implementations.
pub type BackendFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, CalendarError>> + Send + 'a>>;

/// Abstraction over a platform or test calendar store.
pub trait CalendarBackend: Send + Sync {
    /// Synchronously checks the current calendar permission status without prompting the user.
    fn check_permission_sync(&self) -> Result<PermissionStatus, CalendarError>;

    /// Checks the current calendar permission status without prompting the user.
    fn check_permission(&self) -> BackendFuture<'_, PermissionStatus> {
        let res = self.check_permission_sync();
        Box::pin(async move { res })
    }

    /// Requests calendar permission from the user and returns the resulting status.
    fn request_permission(&self) -> BackendFuture<'_, PermissionStatus>;

    /// Opens the OS settings page for calendar permissions, returning `true` if launched.
    fn open_settings(&self) -> BackendFuture<'_, bool>;

    /// Lists visible calendars available in the store.
    fn list_calendars(&self) -> BackendFuture<'_, Vec<Calendar>>;

    /// Queries events overlapping the validated [`EventQuery`] window.
    fn list_events<'a>(&'a self, query: &'a EventQuery) -> BackendFuture<'a, Vec<CalendarEvent>>;

    /// Creates a new event from a validated [`CreateEventRequest`].
    fn create_event<'a>(
        &'a self,
        request: &'a CreateEventRequest,
    ) -> BackendFuture<'a, CalendarEvent>;

    /// Updates an existing event identified by `event_id` with a validated patch.
    fn update_event<'a>(
        &'a self,
        event_id: &'a str,
        patch: &'a UpdateEventRequest,
    ) -> BackendFuture<'a, CalendarEvent>;

    /// Deletes an existing event identified by `event_id` (optionally scoped to `calendar_id`).
    fn delete_event<'a>(
        &'a self,
        event_id: &'a str,
        calendar_id: Option<&'a str>,
    ) -> BackendFuture<'a, ()>;
}

/// Runs a blocking OS calendar operation on a dedicated worker thread without requiring
/// a specific async runtime's blocking pool.
#[cfg(any(target_os = "ios", target_os = "macos", target_os = "android"))]
pub(crate) async fn run_blocking<T, F>(op: F) -> Result<T, CalendarError>
where
    T: Send + 'static,
    F: FnOnce() -> Result<T, CalendarError> + Send + 'static,
{
    let (tx, rx) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("nsh-calendar-io".into())
        .spawn(move || {
            let _ = tx.send(op());
        })
        .map_err(|err| {
            CalendarError::Backend(format!("failed to spawn calendar worker thread: {err}"))
        })?;
    rx.await.map_err(|_| {
        CalendarError::Backend("calendar worker thread terminated unexpectedly".into())
    })?
}

/// Default calendar backend for the current compilation target.
///
/// - iOS / macOS: Apple `EventKit`
/// - Android: `CalendarContract` via JNI + `nsh-platform-android` runtime permissions
/// - Other targets (Linux, Windows, Web): unsupported stub returning [`CalendarError::Unsupported`]
#[derive(Debug, Default, Clone, Copy)]
pub struct PlatformBackend;

impl CalendarBackend for PlatformBackend {
    fn check_permission_sync(&self) -> Result<PermissionStatus, CalendarError> {
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        {
            apple::AppleBackend.check_permission_sync()
        }
        #[cfg(target_os = "android")]
        {
            android::AndroidBackend.check_permission_sync()
        }
        #[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
        {
            unsupported::UnsupportedBackend.check_permission_sync()
        }
    }

    fn check_permission(&self) -> BackendFuture<'_, PermissionStatus> {
        let res = self.check_permission_sync();
        Box::pin(async move { res })
    }

    fn request_permission(&self) -> BackendFuture<'_, PermissionStatus> {
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        {
            apple::AppleBackend.request_permission()
        }
        #[cfg(target_os = "android")]
        {
            android::AndroidBackend.request_permission()
        }
        #[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
        {
            unsupported::UnsupportedBackend.request_permission()
        }
    }

    fn open_settings(&self) -> BackendFuture<'_, bool> {
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        {
            apple::AppleBackend.open_settings()
        }
        #[cfg(target_os = "android")]
        {
            android::AndroidBackend.open_settings()
        }
        #[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
        {
            unsupported::UnsupportedBackend.open_settings()
        }
    }

    fn list_calendars(&self) -> BackendFuture<'_, Vec<Calendar>> {
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        {
            apple::AppleBackend.list_calendars()
        }
        #[cfg(target_os = "android")]
        {
            android::AndroidBackend.list_calendars()
        }
        #[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
        {
            unsupported::UnsupportedBackend.list_calendars()
        }
    }

    fn list_events<'a>(&'a self, query: &'a EventQuery) -> BackendFuture<'a, Vec<CalendarEvent>> {
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        {
            apple::AppleBackend.list_events(query)
        }
        #[cfg(target_os = "android")]
        {
            android::AndroidBackend.list_events(query)
        }
        #[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
        {
            unsupported::UnsupportedBackend.list_events(query)
        }
    }

    fn create_event<'a>(
        &'a self,
        request: &'a CreateEventRequest,
    ) -> BackendFuture<'a, CalendarEvent> {
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        {
            apple::AppleBackend.create_event(request)
        }
        #[cfg(target_os = "android")]
        {
            android::AndroidBackend.create_event(request)
        }
        #[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
        {
            unsupported::UnsupportedBackend.create_event(request)
        }
    }

    fn update_event<'a>(
        &'a self,
        event_id: &'a str,
        patch: &'a UpdateEventRequest,
    ) -> BackendFuture<'a, CalendarEvent> {
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        {
            apple::AppleBackend.update_event(event_id, patch)
        }
        #[cfg(target_os = "android")]
        {
            android::AndroidBackend.update_event(event_id, patch)
        }
        #[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
        {
            unsupported::UnsupportedBackend.update_event(event_id, patch)
        }
    }

    fn delete_event<'a>(
        &'a self,
        event_id: &'a str,
        calendar_id: Option<&'a str>,
    ) -> BackendFuture<'a, ()> {
        #[cfg(any(target_os = "ios", target_os = "macos"))]
        {
            apple::AppleBackend.delete_event(event_id, calendar_id)
        }
        #[cfg(target_os = "android")]
        {
            android::AndroidBackend.delete_event(event_id, calendar_id)
        }
        #[cfg(not(any(target_os = "ios", target_os = "macos", target_os = "android")))]
        {
            unsupported::UnsupportedBackend.delete_event(event_id, calendar_id)
        }
    }
}
