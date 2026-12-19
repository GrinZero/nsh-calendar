//! Shared iOS and macOS EventKit FFI backend.

use std::ffi::{CStr, CString, c_char};

use crate::{
    Calendar, CalendarError, CalendarEvent, CreateEventRequest, EventQuery, PermissionStatus,
    UpdateEventRequest,
    backend::{BackendFuture, CalendarBackend, run_blocking},
};

unsafe extern "C" {
    fn nsh_calendar_permission_status() -> i32;
    fn nsh_calendar_request_permission(error_out: *mut *mut c_char) -> i32;
    fn nsh_calendar_open_settings() -> i32;
    fn nsh_calendar_list_calendars(error_out: *mut *mut c_char) -> *mut c_char;
    fn nsh_calendar_list_events(
        query_json: *const c_char,
        error_out: *mut *mut c_char,
    ) -> *mut c_char;
    fn nsh_calendar_create_event(
        input_json: *const c_char,
        error_out: *mut *mut c_char,
    ) -> *mut c_char;
    fn nsh_calendar_update_event(
        event_id: *const c_char,
        patch_json: *const c_char,
        error_out: *mut *mut c_char,
    ) -> *mut c_char;
    fn nsh_calendar_delete_event(
        event_id: *const c_char,
        calendar_id: *const c_char,
        error_out: *mut *mut c_char,
    ) -> i32;
    fn nsh_calendar_free_string(ptr: *mut c_char);
    #[cfg(test)]
    fn nsh_calendar_serialize_sample_calendars_json(error_out: *mut *mut c_char) -> *mut c_char;
}

/// Takes ownership of a heap-allocated C string from `CalendarNative.m` and frees it.
unsafe fn take_c_string(ptr: *mut c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: The Objective-C side allocates NUL-terminated UTF-8 strings via `malloc`
    // and expects Rust to release them with `nsh_calendar_free_string`.
    let text = unsafe { CStr::from_ptr(ptr).to_string_lossy().into_owned() };
    unsafe { nsh_calendar_free_string(ptr) };
    Some(text)
}

const fn map_permission_code(code: i32) -> PermissionStatus {
    match code {
        1 => PermissionStatus::Granted,
        2 => PermissionStatus::WriteOnly,
        3 => PermissionStatus::Denied,
        4 => PermissionStatus::Unavailable,
        _ => PermissionStatus::Undetermined,
    }
}

fn c_string(field: &str, value: &str) -> Result<CString, CalendarError> {
    CString::new(value)
        .map_err(|_| CalendarError::InvalidInput(format!("{field} contains interior NUL byte")))
}

fn decode_json<T: serde::de::DeserializeOwned>(
    raw: &str,
    context: &str,
) -> Result<T, CalendarError> {
    serde_json::from_str(raw)
        .map_err(|err| CalendarError::Backend(format!("failed to decode {context}: {err}")))
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct AppleBackend;

impl AppleBackend {
    fn permission_status_sync() -> PermissionStatus {
        // SAFETY: Pure read of EventKit authorization state and main bundle Info.plist.
        map_permission_code(unsafe { nsh_calendar_permission_status() })
    }

    fn request_permission_sync() -> Result<PermissionStatus, CalendarError> {
        let mut err_ptr: *mut c_char = std::ptr::null_mut();
        // SAFETY: `err_ptr` is a valid out-pointer freed via `take_c_string`.
        let code = unsafe { nsh_calendar_request_permission(&mut err_ptr) };
        let detail = unsafe { take_c_string(err_ptr) };
        if code < 0 {
            return Err(CalendarError::from_native_detail(
                detail
                    .as_deref()
                    .unwrap_or("ERR_CALENDAR_BACKEND: authorization failed"),
            ));
        }
        Ok(map_permission_code(code))
    }

    fn open_settings_sync() -> Result<bool, CalendarError> {
        // SAFETY: Dispatches settings open on main queue via UIKit/AppKit.
        Ok(unsafe { nsh_calendar_open_settings() } == 1)
    }

    fn list_calendars_sync() -> Result<Vec<Calendar>, CalendarError> {
        let mut err_ptr: *mut c_char = std::ptr::null_mut();
        // SAFETY: Returned pointer and `err_ptr` are freed via `take_c_string`.
        let ptr = unsafe { nsh_calendar_list_calendars(&mut err_ptr) };
        let out = unsafe { take_c_string(ptr) };
        let detail = unsafe { take_c_string(err_ptr) };
        match out {
            Some(json) => decode_json(&json, "calendars"),
            None => Err(CalendarError::from_native_detail(
                detail
                    .as_deref()
                    .unwrap_or("ERR_CALENDAR_BACKEND: failed to list calendars"),
            )),
        }
    }

    fn list_events_sync(query: &EventQuery) -> Result<Vec<CalendarEvent>, CalendarError> {
        let json = serde_json::to_string(query).map_err(|err| {
            CalendarError::Backend(format!("failed to serialize event query: {err}"))
        })?;
        let c_json = c_string("query", &json)?;
        let mut err_ptr: *mut c_char = std::ptr::null_mut();
        // SAFETY: `c_json` stays alive for the call; output pointers are freed via `take_c_string`.
        let ptr = unsafe { nsh_calendar_list_events(c_json.as_ptr(), &mut err_ptr) };
        let out = unsafe { take_c_string(ptr) };
        let detail = unsafe { take_c_string(err_ptr) };
        match out {
            Some(raw) => decode_json(&raw, "events"),
            None => Err(CalendarError::from_native_detail(
                detail
                    .as_deref()
                    .unwrap_or("ERR_CALENDAR_BACKEND: failed to list events"),
            )),
        }
    }

    fn create_event_sync(request: &CreateEventRequest) -> Result<CalendarEvent, CalendarError> {
        let json = serde_json::to_string(request).map_err(|err| {
            CalendarError::Backend(format!("failed to serialize create event request: {err}"))
        })?;
        let c_json = c_string("create_event", &json)?;
        let mut err_ptr: *mut c_char = std::ptr::null_mut();
        // SAFETY: `c_json` stays alive for the call; output pointers are freed via `take_c_string`.
        let ptr = unsafe { nsh_calendar_create_event(c_json.as_ptr(), &mut err_ptr) };
        let out = unsafe { take_c_string(ptr) };
        let detail = unsafe { take_c_string(err_ptr) };
        match out {
            Some(raw) => decode_json(&raw, "created event"),
            None => Err(CalendarError::from_native_detail(
                detail
                    .as_deref()
                    .unwrap_or("ERR_CALENDAR_BACKEND: failed to create event"),
            )),
        }
    }

    fn update_event_sync(
        event_id: &str,
        patch: &UpdateEventRequest,
    ) -> Result<CalendarEvent, CalendarError> {
        let c_id = c_string("event_id", event_id)?;
        let json = serde_json::to_string(patch).map_err(|err| {
            CalendarError::Backend(format!("failed to serialize update event request: {err}"))
        })?;
        let c_patch = c_string("patch", &json)?;
        let mut err_ptr: *mut c_char = std::ptr::null_mut();
        // SAFETY: `c_id` and `c_patch` stay alive for the call; output pointers are freed via `take_c_string`.
        let ptr =
            unsafe { nsh_calendar_update_event(c_id.as_ptr(), c_patch.as_ptr(), &mut err_ptr) };
        let out = unsafe { take_c_string(ptr) };
        let detail = unsafe { take_c_string(err_ptr) };
        match out {
            Some(raw) => decode_json(&raw, "updated event"),
            None => Err(CalendarError::from_native_detail(
                detail
                    .as_deref()
                    .unwrap_or("ERR_CALENDAR_BACKEND: failed to update event"),
            )),
        }
    }

    fn delete_event_sync(event_id: &str, calendar_id: Option<&str>) -> Result<(), CalendarError> {
        let c_id = c_string("event_id", event_id)?;
        let c_cal = c_string("calendar_id", calendar_id.unwrap_or(""))?;
        let mut err_ptr: *mut c_char = std::ptr::null_mut();
        // SAFETY: `c_id` and `c_cal` stay alive for the call; `err_ptr` is freed via `take_c_string`.
        let ok = unsafe { nsh_calendar_delete_event(c_id.as_ptr(), c_cal.as_ptr(), &mut err_ptr) };
        let detail = unsafe { take_c_string(err_ptr) };
        if ok == 1 {
            return Ok(());
        }
        Err(CalendarError::from_native_detail(
            detail
                .as_deref()
                .unwrap_or("ERR_CALENDAR_BACKEND: failed to delete event"),
        ))
    }
}

impl CalendarBackend for AppleBackend {
    fn check_permission_sync(&self) -> Result<PermissionStatus, CalendarError> {
        Ok(Self::permission_status_sync())
    }

    fn request_permission(&self) -> BackendFuture<'_, PermissionStatus> {
        Box::pin(run_blocking(Self::request_permission_sync))
    }

    fn open_settings(&self) -> BackendFuture<'_, bool> {
        Box::pin(run_blocking(Self::open_settings_sync))
    }

    fn list_calendars(&self) -> BackendFuture<'_, Vec<Calendar>> {
        Box::pin(run_blocking(Self::list_calendars_sync))
    }

    fn list_events<'a>(&'a self, query: &'a EventQuery) -> BackendFuture<'a, Vec<CalendarEvent>> {
        let query = query.clone();
        Box::pin(run_blocking(move || Self::list_events_sync(&query)))
    }

    fn create_event<'a>(
        &'a self,
        request: &'a CreateEventRequest,
    ) -> BackendFuture<'a, CalendarEvent> {
        let request = request.clone();
        Box::pin(run_blocking(move || Self::create_event_sync(&request)))
    }

    fn update_event<'a>(
        &'a self,
        event_id: &'a str,
        patch: &'a UpdateEventRequest,
    ) -> BackendFuture<'a, CalendarEvent> {
        let event_id = event_id.to_owned();
        let patch = patch.clone();
        Box::pin(run_blocking(move || {
            Self::update_event_sync(&event_id, &patch)
        }))
    }

    fn delete_event<'a>(
        &'a self,
        event_id: &'a str,
        calendar_id: Option<&'a str>,
    ) -> BackendFuture<'a, ()> {
        let event_id = event_id.to_owned();
        let calendar_id = calendar_id.map(str::to_owned);
        Box::pin(run_blocking(move || {
            Self::delete_event_sync(&event_id, calendar_id.as_deref())
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_apple_permission_codes() {
        assert_eq!(map_permission_code(0), PermissionStatus::Undetermined);
        assert_eq!(map_permission_code(1), PermissionStatus::Granted);
        assert_eq!(map_permission_code(2), PermissionStatus::WriteOnly);
        assert_eq!(map_permission_code(3), PermissionStatus::Denied);
        assert_eq!(map_permission_code(4), PermissionStatus::Unavailable);
        assert_eq!(map_permission_code(99), PermissionStatus::Undetermined);
    }

    #[test]
    fn bare_test_binary_reports_unavailable_without_crashing_tcc() {
        // Cargo test binaries have no app bundle identifier or Info.plist usage description.
        assert_eq!(
            AppleBackend::permission_status_sync(),
            PermissionStatus::Unavailable
        );
        assert_eq!(
            AppleBackend.check_permission_sync().unwrap(),
            PermissionStatus::Unavailable
        );
        assert_eq!(
            AppleBackend::request_permission_sync().unwrap(),
            PermissionStatus::Unavailable
        );
        let err = AppleBackend::list_calendars_sync().unwrap_err();
        assert!(matches!(err, CalendarError::Unsupported(_)));
    }

    #[test]
    fn decodes_real_foundation_serialized_calendar_booleans() {
        let mut err_ptr: *mut c_char = std::ptr::null_mut();
        let ptr = unsafe { nsh_calendar_serialize_sample_calendars_json(&mut err_ptr) };
        let raw = unsafe { take_c_string(ptr) }.expect("Foundation JSON output");
        let _ = unsafe { take_c_string(err_ptr) };

        assert!(raw.contains("\"readOnly\":false"), "raw JSON: {raw}");
        assert!(raw.contains("\"isPrimary\":true"), "raw JSON: {raw}");
        assert!(raw.contains("\"readOnly\":true"), "raw JSON: {raw}");
        assert!(raw.contains("\"isPrimary\":false"), "raw JSON: {raw}");

        let calendars: Vec<Calendar> = decode_json(&raw, "sample calendars").unwrap();
        assert_eq!(calendars.len(), 2);
        assert!(!calendars[0].read_only);
        assert!(calendars[0].is_primary);
        assert!(calendars[1].read_only);
        assert!(!calendars[1].is_primary);
    }
}
