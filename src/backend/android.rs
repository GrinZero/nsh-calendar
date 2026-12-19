//! Android `CalendarContract` JNI + `nsh-platform-android` runtime permissions backend.

use std::{ffi::c_void, mem::ManuallyDrop, sync::OnceLock};

use jni::{
    JNIEnv, JavaVM,
    objects::{GlobalRef, JClass, JObject, JString, JValue},
};
use nsh::permissions::{self, Permission, PermissionError};

use crate::{
    Calendar, CalendarError, CalendarEvent, CreateEventRequest, EventQuery, PermissionStatus,
    UpdateEventRequest,
    backend::{BackendFuture, CalendarBackend, run_blocking},
};

const READ_CALENDAR: &str = "android.permission.READ_CALENDAR";
const WRITE_CALENDAR: &str = "android.permission.WRITE_CALENDAR";
const BRIDGE_CLASS_NAME: &str = "dev.nsh.calendar.CalendarBridge";

// Self-contained Application ClassLoader lookup via `ndk-context`; can later switch
// to an upstream `nsh-platform-android` app-classloader helper when one is exposed.
static CLASS_LOADER: OnceLock<GlobalRef> = OnceLock::new();
static BRIDGE_CLASS: OnceLock<GlobalRef> = OnceLock::new();

fn android_context_ptrs() -> Result<(*mut c_void, *mut c_void), CalendarError> {
    let ctx = std::panic::catch_unwind(ndk_context::android_context).map_err(|_| {
        CalendarError::Unsupported(
            "Android ndk-context has not been initialized by the host".into(),
        )
    })?;
    let vm = ctx.vm();
    if vm.is_null() {
        return Err(CalendarError::Unsupported(
            "Android JavaVM is unavailable (ndk-context vm pointer is null)".into(),
        ));
    }
    let context = ctx.context();
    if context.is_null() {
        return Err(CalendarError::Unsupported(
            "Android Application Context is unavailable (ndk-context context pointer is null)"
                .into(),
        ));
    }
    Ok((vm, context))
}

fn app_class_loader(
    env: &mut JNIEnv<'_>,
    context: &JObject<'_>,
) -> jni::errors::Result<&'static GlobalRef> {
    if let Some(loader) = CLASS_LOADER.get() {
        return Ok(loader);
    }
    let loader = env
        .call_method(context, "getClassLoader", "()Ljava/lang/ClassLoader;", &[])?
        .l()?;
    if loader.is_null() {
        return Err(jni::errors::Error::NullPtr("android class loader"));
    }
    let global = env.new_global_ref(loader)?;
    Ok(CLASS_LOADER.get_or_init(|| global))
}

fn bridge_class(
    env: &mut JNIEnv<'_>,
    context: &JObject<'_>,
) -> jni::errors::Result<&'static GlobalRef> {
    if let Some(class) = BRIDGE_CLASS.get() {
        return Ok(class);
    }
    let loader = app_class_loader(env, context)?;
    let class_name = env.new_string(BRIDGE_CLASS_NAME)?;
    let loaded = env
        .call_method(
            loader.as_obj(),
            "loadClass",
            "(Ljava/lang/String;)Ljava/lang/Class;",
            &[JValue::Object(&class_name)],
        )?
        .l()?;
    if loaded.is_null() {
        return Err(jni::errors::Error::NullPtr(BRIDGE_CLASS_NAME));
    }
    let global = env.new_global_ref(loaded)?;
    Ok(BRIDGE_CLASS.get_or_init(|| global))
}

fn extract_java_exception(env: &mut JNIEnv<'_>) -> Option<String> {
    if !env.exception_check().unwrap_or(false) {
        return None;
    }
    let throwable = env.exception_occurred().ok()?;
    let _ = env.exception_clear();
    let is_security = env
        .is_instance_of(&throwable, "java/lang/SecurityException")
        .unwrap_or(false);
    let msg = env
        .call_method(&throwable, "getMessage", "()Ljava/lang/String;", &[])
        .ok()
        .and_then(|v| v.l().ok())
        .filter(|obj| !obj.is_null())
        .and_then(|obj| env.get_string(&JString::from(obj)).ok().map(String::from));

    if is_security {
        let reason = msg.unwrap_or_else(|| "Android calendar permission denied".into());
        return Some(format!("ERR_CALENDAR_PERMISSION_DENIED: {reason}"));
    }
    Some(msg.unwrap_or_else(|| "ERR_CALENDAR_BACKEND: Java exception without message".into()))
}

fn with_bridge<T>(
    operation: impl FnOnce(&mut JNIEnv<'_>, &JClass<'_>, &JObject<'_>) -> jni::errors::Result<T>,
) -> Result<T, CalendarError> {
    let (raw_vm, raw_context) = android_context_ptrs()?;
    // SAFETY: NSH initializes `ndk-context` with the process JavaVM before app code runs.
    let vm = unsafe { JavaVM::from_raw(raw_vm.cast()) }
        .map_err(|err| CalendarError::Backend(format!("failed to obtain Android JavaVM: {err}")))?;
    let mut env = vm
        .attach_current_thread()
        .map_err(|err| CalendarError::Backend(format!("failed to attach JNI thread: {err}")))?;
    let result = env.with_local_frame(32, |env| {
        // SAFETY: `raw_context` is a process-lifetime borrowed global reference managed by NSH.
        // Wrap in `ManuallyDrop` so we never delete the host's global ref, and derive one
        // frame-scoped local reference via `NewLocalRef` to reuse for all JNI calls in this frame.
        let borrowed_context = ManuallyDrop::new(unsafe { JObject::from_raw(raw_context.cast()) });
        let context = env.new_local_ref(&*borrowed_context)?;
        if context.is_null() {
            return Err(jni::errors::Error::NullPtr("android application context"));
        }
        let class = bridge_class(env, &context)?;
        operation(env, class.as_obj().into(), &context)
    });
    match result {
        Ok(value) => Ok(value),
        Err(jni_err) => {
            let detail = extract_java_exception(&mut env).unwrap_or_else(|| jni_err.to_string());
            let _ = env.exception_clear();
            Err(CalendarError::from_native_detail(&detail))
        }
    }
}

fn decode_json<T: serde::de::DeserializeOwned>(
    raw: &str,
    context: &str,
) -> Result<T, CalendarError> {
    serde_json::from_str(raw)
        .map_err(|err| CalendarError::Backend(format!("failed to decode Android {context}: {err}")))
}

fn map_permission_pair(read: Permission, write: Permission) -> PermissionStatus {
    match (read, write) {
        (Permission::Granted, Permission::Granted) => PermissionStatus::Granted,
        (Permission::Granted, _) => PermissionStatus::ReadOnly,
        (_, Permission::Granted) => PermissionStatus::WriteOnly,
        (Permission::Undeclared, Permission::Undeclared) => PermissionStatus::Unavailable,
        (Permission::Denied, _) | (_, Permission::Denied) => PermissionStatus::Denied,
        (Permission::Default, _) | (_, Permission::Default) => PermissionStatus::Undetermined,
        _ => PermissionStatus::Unavailable,
    }
}

fn map_permission_error(err: PermissionError) -> CalendarError {
    match err {
        PermissionError::NotStarted => {
            CalendarError::Unsupported("Android NSH host has not started yet".into())
        }
        PermissionError::NoActivity(reason) => CalendarError::PermissionDenied(reason),
        PermissionError::InvalidName(name) => {
            CalendarError::InvalidInput(format!("invalid Android permission name: {name}"))
        }
        other => CalendarError::Backend(other.to_string()),
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub(crate) struct AndroidBackend;

impl AndroidBackend {
    fn open_settings_sync() -> Result<bool, CalendarError> {
        with_bridge(|env, class, context| {
            env.call_static_method(
                class,
                "openSettings",
                "(Landroid/content/Context;)Z",
                &[JValue::Object(context)],
            )?
            .z()
        })
    }

    fn list_calendars_sync() -> Result<Vec<Calendar>, CalendarError> {
        let raw = with_bridge(|env, class, context| {
            let obj = env
                .call_static_method(
                    class,
                    "listCalendarsJson",
                    "(Landroid/content/Context;)Ljava/lang/String;",
                    &[JValue::Object(context)],
                )?
                .l()?;
            if obj.is_null() {
                return Ok("[]".to_owned());
            }
            Ok(String::from(env.get_string(&JString::from(obj))?))
        })?;
        decode_json(&raw, "calendars")
    }

    fn list_events_sync(query: &EventQuery) -> Result<Vec<CalendarEvent>, CalendarError> {
        let query_json = serde_json::to_string(query).map_err(|err| {
            CalendarError::Backend(format!("failed to serialize event query: {err}"))
        })?;
        let raw = with_bridge(|env, class, context| {
            let arg = env.new_string(&query_json)?;
            let obj = env
                .call_static_method(
                    class,
                    "listEventsJson",
                    "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(context), JValue::Object(&arg)],
                )?
                .l()?;
            if obj.is_null() {
                return Ok("[]".to_owned());
            }
            Ok(String::from(env.get_string(&JString::from(obj))?))
        })?;
        decode_json(&raw, "events")
    }

    fn create_event_sync(request: &CreateEventRequest) -> Result<CalendarEvent, CalendarError> {
        let input_json = serde_json::to_string(request).map_err(|err| {
            CalendarError::Backend(format!("failed to serialize create event request: {err}"))
        })?;
        let raw = with_bridge(|env, class, context| {
            let arg = env.new_string(&input_json)?;
            let obj = env
                .call_static_method(
                    class,
                    "createEventJson",
                    "(Landroid/content/Context;Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(context), JValue::Object(&arg)],
                )?
                .l()?;
            Ok(String::from(env.get_string(&JString::from(obj))?))
        })?;
        decode_json(&raw, "created event")
    }

    fn update_event_sync(
        event_id: &str,
        patch: &UpdateEventRequest,
    ) -> Result<CalendarEvent, CalendarError> {
        let patch_json = serde_json::to_string(patch).map_err(|err| {
            CalendarError::Backend(format!("failed to serialize update event request: {err}"))
        })?;
        let raw = with_bridge(|env, class, context| {
            let arg_id = env.new_string(event_id)?;
            let arg_patch = env.new_string(&patch_json)?;
            let obj = env
                .call_static_method(
                    class,
                    "updateEventJson",
                    "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[
                        JValue::Object(context),
                        JValue::Object(&arg_id),
                        JValue::Object(&arg_patch),
                    ],
                )?
                .l()?;
            Ok(String::from(env.get_string(&JString::from(obj))?))
        })?;
        decode_json(&raw, "updated event")
    }

    fn delete_event_sync(event_id: &str, calendar_id: Option<&str>) -> Result<(), CalendarError> {
        with_bridge(|env, class, context| {
            let arg_id = env.new_string(event_id)?;
            let arg_cal = env.new_string(calendar_id.unwrap_or(""))?;
            env.call_static_method(
                class,
                "deleteEvent",
                "(Landroid/content/Context;Ljava/lang/String;Ljava/lang/String;)V",
                &[
                    JValue::Object(context),
                    JValue::Object(&arg_id),
                    JValue::Object(&arg_cal),
                ],
            )?;
            Ok(())
        })
    }
}

impl CalendarBackend for AndroidBackend {
    fn check_permission(&self) -> BackendFuture<'_, PermissionStatus> {
        Box::pin(async {
            match permissions::states(&[READ_CALENDAR, WRITE_CALENDAR]) {
                Ok(states) if states.len() == 2 => Ok(map_permission_pair(states[0], states[1])),
                Ok(_) => Ok(PermissionStatus::Unavailable),
                Err(PermissionError::NotStarted) => Ok(PermissionStatus::Unavailable),
                Err(err) => Err(map_permission_error(err)),
            }
        })
    }

    fn request_permission(&self) -> BackendFuture<'_, PermissionStatus> {
        Box::pin(async {
            let states = permissions::request(&[READ_CALENDAR, WRITE_CALENDAR])
                .await
                .map_err(map_permission_error)?;
            if states.len() == 2 {
                Ok(map_permission_pair(states[0], states[1]))
            } else {
                Ok(PermissionStatus::Unavailable)
            }
        })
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
    fn maps_android_permission_pairs() {
        assert_eq!(
            map_permission_pair(Permission::Granted, Permission::Granted),
            PermissionStatus::Granted
        );
        assert_eq!(
            map_permission_pair(Permission::Granted, Permission::Denied),
            PermissionStatus::ReadOnly
        );
        assert_eq!(
            map_permission_pair(Permission::Denied, Permission::Granted),
            PermissionStatus::WriteOnly
        );
        assert_eq!(
            map_permission_pair(Permission::Undeclared, Permission::Undeclared),
            PermissionStatus::Unavailable
        );
        assert_eq!(
            map_permission_pair(Permission::Denied, Permission::Default),
            PermissionStatus::Denied
        );
        assert_eq!(
            map_permission_pair(Permission::Default, Permission::Default),
            PermissionStatus::Undetermined
        );
    }
}
