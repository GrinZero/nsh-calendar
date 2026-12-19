//! Scriptable in-memory calendar backend for tests and headless environments.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    sync::Mutex,
};

use crate::{
    Calendar, CalendarError, CalendarEvent, CreateEventRequest, EventQuery, EventStatus,
    PermissionStatus, UpdateEventRequest,
    backend::{BackendFuture, CalendarBackend},
};

/// Operation identifier used for error injection and call history inspection in [`FakeCalendarBackend`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FakeOperation {
    /// Matches any operation when used for error injection.
    Any,
    /// [`CalendarBackend::check_permission`]
    CheckPermission,
    /// [`CalendarBackend::request_permission`]
    RequestPermission,
    /// [`CalendarBackend::open_settings`]
    OpenSettings,
    /// [`CalendarBackend::list_calendars`]
    ListCalendars,
    /// [`CalendarBackend::list_events`]
    ListEvents,
    /// [`CalendarBackend::create_event`]
    CreateEvent,
    /// [`CalendarBackend::update_event`]
    UpdateEvent,
    /// [`CalendarBackend::delete_event`]
    DeleteEvent,
}

#[derive(Debug)]
struct FakeState {
    permission: PermissionStatus,
    request_outcome: Option<PermissionStatus>,
    open_settings_result: bool,
    calendars: Vec<Calendar>,
    events: Vec<CalendarEvent>,
    next_event_seq: u64,
    injected_errors: HashMap<FakeOperation, VecDeque<CalendarError>>,
    recorded_ops: Vec<FakeOperation>,
}

/// Scriptable in-memory [`CalendarBackend`] supporting permission toggling, seeded calendars,
/// full event CRUD, call recording, and deterministic error injection.
#[derive(Debug)]
pub struct FakeCalendarBackend {
    state: Mutex<FakeState>,
}

impl Default for FakeCalendarBackend {
    fn default() -> Self {
        Self::new()
    }
}

impl FakeCalendarBackend {
    /// Creates a fake backend seeded with one primary writable calendar (`"primary"`) and
    /// [`PermissionStatus::Granted`].
    pub fn new() -> Self {
        Self::with_calendars(vec![Calendar {
            id: "primary".into(),
            title: "Personal".into(),
            account_name: Some("local@example.com".into()),
            account_type: Some("local".into()),
            color: Some("#2563EB".into()),
            read_only: false,
            is_primary: true,
        }])
    }

    /// Creates an empty fake backend with no calendars and [`PermissionStatus::Undetermined`].
    pub fn empty() -> Self {
        Self {
            state: Mutex::new(FakeState {
                permission: PermissionStatus::Undetermined,
                request_outcome: Some(PermissionStatus::Granted),
                open_settings_result: true,
                calendars: Vec::new(),
                events: Vec::new(),
                next_event_seq: 1,
                injected_errors: HashMap::new(),
                recorded_ops: Vec::new(),
            }),
        }
    }

    /// Creates a fake backend seeded with `calendars` and [`PermissionStatus::Granted`].
    pub fn with_calendars(calendars: Vec<Calendar>) -> Self {
        Self {
            state: Mutex::new(FakeState {
                permission: PermissionStatus::Granted,
                request_outcome: None,
                open_settings_result: true,
                calendars,
                events: Vec::new(),
                next_event_seq: 1,
                injected_errors: HashMap::new(),
                recorded_ops: Vec::new(),
            }),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(|err| err.into_inner())
    }

    /// Sets the current permission status returned by `check_permission`.
    pub fn set_permission(&self, status: PermissionStatus) {
        self.lock().permission = status;
    }

    /// Configures what permission status `request_permission` transitions to when called.
    ///
    /// Pass `None` to keep the current permission unchanged on request.
    pub fn set_request_permission_outcome(&self, outcome: Option<PermissionStatus>) {
        self.lock().request_outcome = outcome;
    }

    /// Configures the boolean returned by `open_settings`.
    pub fn set_open_settings_result(&self, opened: bool) {
        self.lock().open_settings_result = opened;
    }

    /// Inserts or replaces a calendar by `calendar.id`.
    pub fn add_calendar(&self, calendar: Calendar) {
        let mut state = self.lock();
        if let Some(existing) = state.calendars.iter_mut().find(|c| c.id == calendar.id) {
            *existing = calendar;
        } else {
            state.calendars.push(calendar);
        }
    }

    /// Seeds a pre-existing event directly into the in-memory store (bypassing permission checks).
    pub fn seed_event(&self, event: CalendarEvent) {
        let mut state = self.lock();
        if let Some(existing) = state.events.iter_mut().find(|e| e.id == event.id) {
            *existing = event;
        } else {
            state.events.push(event);
        }
    }

    /// Returns a snapshot of all calendars currently stored in the fake backend.
    pub fn calendars(&self) -> Vec<Calendar> {
        self.lock().calendars.clone()
    }

    /// Returns a snapshot of all events currently stored in the fake backend.
    pub fn events(&self) -> Vec<CalendarEvent> {
        self.lock().events.clone()
    }

    /// Enqueues a one-shot error to be returned on the next call to `op` (or [`FakeOperation::Any`]).
    pub fn inject_next_error(&self, op: FakeOperation, error: CalendarError) {
        self.lock()
            .injected_errors
            .entry(op)
            .or_default()
            .push_back(error);
    }

    /// Clears all pending injected errors.
    pub fn clear_injected_errors(&self) {
        self.lock().injected_errors.clear();
    }

    /// Returns the sequence of operations invoked against this fake backend so far.
    pub fn recorded_operations(&self) -> Vec<FakeOperation> {
        self.lock().recorded_ops.clone()
    }

    /// Clears the recorded operation log.
    pub fn clear_recorded_operations(&self) {
        self.lock().recorded_ops.clear();
    }
}

fn take_injected_error(state: &mut FakeState, op: FakeOperation) -> Option<CalendarError> {
    if let Some(queue) = state.injected_errors.get_mut(&op)
        && let Some(err) = queue.pop_front()
    {
        return Some(err);
    }
    if let Some(queue) = state.injected_errors.get_mut(&FakeOperation::Any)
        && let Some(err) = queue.pop_front()
    {
        return Some(err);
    }
    None
}

fn resolve_target_calendar<'a>(
    calendars: &'a [Calendar],
    requested: Option<&str>,
) -> Result<&'a Calendar, CalendarError> {
    if let Some(id) = requested {
        let cal = calendars
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| CalendarError::NotFound(format!("calendar '{id}' not found")))?;
        if cal.read_only {
            return Err(CalendarError::ReadOnlyCalendar(format!(
                "calendar '{id}' is read-only"
            )));
        }
        return Ok(cal);
    }
    if let Some(primary) = calendars.iter().find(|c| c.is_primary && !c.read_only) {
        return Ok(primary);
    }
    if let Some(writable) = calendars.iter().find(|c| !c.read_only) {
        return Ok(writable);
    }
    if calendars.iter().any(|c| c.read_only) {
        return Err(CalendarError::ReadOnlyCalendar(
            "no writable calendar available".into(),
        ));
    }
    Err(CalendarError::NotFound(
        "no writable calendar available".into(),
    ))
}

fn overlaps_query(event: &CalendarEvent, query: &EventQuery) -> bool {
    if event.start_ms == event.end_ms {
        event.start_ms >= query.start_ms && event.start_ms <= query.end_ms
    } else if query.start_ms == query.end_ms {
        event.start_ms <= query.start_ms && event.end_ms >= query.start_ms
    } else {
        event.end_ms > query.start_ms && event.start_ms < query.end_ms
    }
}

impl CalendarBackend for FakeCalendarBackend {
    fn check_permission(&self) -> BackendFuture<'_, PermissionStatus> {
        let res = {
            let mut state = self.lock();
            state.recorded_ops.push(FakeOperation::CheckPermission);
            match take_injected_error(&mut state, FakeOperation::CheckPermission) {
                Some(err) => Err(err),
                None => Ok(state.permission),
            }
        };
        Box::pin(async move { res })
    }

    fn request_permission(&self) -> BackendFuture<'_, PermissionStatus> {
        let res = {
            let mut state = self.lock();
            state.recorded_ops.push(FakeOperation::RequestPermission);
            if let Some(err) = take_injected_error(&mut state, FakeOperation::RequestPermission) {
                Err(err)
            } else {
                if let Some(outcome) = state.request_outcome {
                    state.permission = outcome;
                }
                Ok(state.permission)
            }
        };
        Box::pin(async move { res })
    }

    fn open_settings(&self) -> BackendFuture<'_, bool> {
        let res = {
            let mut state = self.lock();
            state.recorded_ops.push(FakeOperation::OpenSettings);
            match take_injected_error(&mut state, FakeOperation::OpenSettings) {
                Some(err) => Err(err),
                None => Ok(state.open_settings_result),
            }
        };
        Box::pin(async move { res })
    }

    fn list_calendars(&self) -> BackendFuture<'_, Vec<Calendar>> {
        let res = {
            let mut state = self.lock();
            state.recorded_ops.push(FakeOperation::ListCalendars);
            if let Some(err) = take_injected_error(&mut state, FakeOperation::ListCalendars) {
                Err(err)
            } else if !state.permission.can_read() {
                Err(CalendarError::PermissionDenied(
                    "calendar read permission is not granted".into(),
                ))
            } else {
                Ok(state.calendars.clone())
            }
        };
        Box::pin(async move { res })
    }

    fn list_events<'a>(&'a self, query: &'a EventQuery) -> BackendFuture<'a, Vec<CalendarEvent>> {
        let res = {
            let mut state = self.lock();
            state.recorded_ops.push(FakeOperation::ListEvents);
            if let Some(err) = take_injected_error(&mut state, FakeOperation::ListEvents) {
                Err(err)
            } else if !state.permission.can_read() {
                Err(CalendarError::PermissionDenied(
                    "calendar read permission is not granted".into(),
                ))
            } else {
                let filter: Option<HashSet<&str>> = query
                    .calendar_ids
                    .as_ref()
                    .map(|ids| ids.iter().map(String::as_str).collect());
                let mut matched: Vec<CalendarEvent> = state
                    .events
                    .iter()
                    .filter(|ev| {
                        if let Some(ids) = &filter
                            && !ids.contains(ev.calendar_id.as_str())
                        {
                            return false;
                        }
                        overlaps_query(ev, query)
                    })
                    .cloned()
                    .collect();
                matched.sort_by(|a, b| a.start_ms.cmp(&b.start_ms).then_with(|| a.id.cmp(&b.id)));
                Ok(matched)
            }
        };
        Box::pin(async move { res })
    }

    fn create_event<'a>(
        &'a self,
        request: &'a CreateEventRequest,
    ) -> BackendFuture<'a, CalendarEvent> {
        let res = {
            let mut state = self.lock();
            state.recorded_ops.push(FakeOperation::CreateEvent);
            if let Some(err) = take_injected_error(&mut state, FakeOperation::CreateEvent) {
                Err(err)
            } else if !state.permission.can_write() {
                Err(CalendarError::PermissionDenied(
                    "calendar write permission is not granted".into(),
                ))
            } else {
                match resolve_target_calendar(&state.calendars, request.calendar_id.as_deref()) {
                    Ok(cal) => {
                        let cal_id = cal.id.clone();
                        let id = loop {
                            let seq = state.next_event_seq;
                            state.next_event_seq += 1;
                            let candidate = format!("fake-event-{seq}");
                            if !state.events.iter().any(|e| e.id == candidate) {
                                break candidate;
                            }
                        };
                        let event = CalendarEvent {
                            id,
                            calendar_id: cal_id,
                            title: request.title.clone(),
                            description: request.description.clone(),
                            location: request.location.clone(),
                            start_ms: request.start_ms,
                            end_ms: request.end_ms,
                            all_day: request.all_day,
                            recurring: false,
                            time_zone: request.time_zone.clone(),
                            url: request.url.clone(),
                            occurrence_start_ms: Some(request.start_ms),
                            status: EventStatus::Confirmed,
                            organizer: None,
                            attendees: Vec::new(),
                        };
                        state.events.push(event.clone());
                        Ok(event)
                    }
                    Err(err) => Err(err),
                }
            }
        };
        Box::pin(async move { res })
    }

    fn update_event<'a>(
        &'a self,
        event_id: &'a str,
        patch: &'a UpdateEventRequest,
    ) -> BackendFuture<'a, CalendarEvent> {
        let res = {
            let mut state = self.lock();
            state.recorded_ops.push(FakeOperation::UpdateEvent);
            if let Some(err) = take_injected_error(&mut state, FakeOperation::UpdateEvent) {
                Err(err)
            } else if !state.permission.can_modify_existing() {
                Err(CalendarError::PermissionDenied(
                    "full calendar read/write permission is required to update events".into(),
                ))
            } else {
                let idx = state.events.iter().position(|e| e.id == event_id);
                match idx {
                    None => Err(CalendarError::NotFound(format!(
                        "event '{event_id}' not found"
                    ))),
                    Some(index) => {
                        if state.events[index].recurring {
                            return Box::pin(async {
                                Err(CalendarError::Unsupported(
                                    "updating recurring events is not supported yet (occurrence scope selection is required)"
                                        .into(),
                                ))
                            });
                        }
                        let current_cal_id = state.events[index].calendar_id.clone();
                        let current_is_ro = state
                            .calendars
                            .iter()
                            .find(|c| c.id == current_cal_id)
                            .is_some_and(|c| c.read_only);
                        if current_is_ro {
                            Err(CalendarError::ReadOnlyCalendar(format!(
                                "source calendar '{current_cal_id}' is read-only"
                            )))
                        } else if let Some(target_cal_id) = patch.calendar_id.as_deref()
                            && let Err(err) =
                                resolve_target_calendar(&state.calendars, Some(target_cal_id))
                        {
                            Err(err)
                        } else {
                            let existing = &state.events[index];
                            let next_start = patch.start_ms.unwrap_or(existing.start_ms);
                            let next_end = patch.end_ms.unwrap_or(existing.end_ms);
                            if next_end < next_start {
                                Err(CalendarError::InvalidInput(
                                    "end_ms must be greater than or equal to start_ms".into(),
                                ))
                            } else {
                                let event = &mut state.events[index];
                                if let Some(cal_id) = &patch.calendar_id {
                                    event.calendar_id = cal_id.clone();
                                }
                                if let Some(title) = &patch.title {
                                    event.title = title.clone();
                                }
                                if let Some(desc) = &patch.description {
                                    event.description = if desc.is_empty() {
                                        None
                                    } else {
                                        Some(desc.clone())
                                    };
                                }
                                if let Some(loc) = &patch.location {
                                    event.location = if loc.is_empty() {
                                        None
                                    } else {
                                        Some(loc.clone())
                                    };
                                }
                                if let Some(all_day) = patch.all_day {
                                    event.all_day = all_day;
                                }
                                event.start_ms = next_start;
                                event.end_ms = next_end;
                                event.occurrence_start_ms = Some(next_start);
                                if let Some(tz) = &patch.time_zone {
                                    event.time_zone = Some(tz.clone());
                                }
                                if let Some(url) = &patch.url {
                                    event.url = if url.is_empty() {
                                        None
                                    } else {
                                        Some(url.clone())
                                    };
                                }
                                Ok(event.clone())
                            }
                        }
                    }
                }
            }
        };
        Box::pin(async move { res })
    }

    fn delete_event<'a>(
        &'a self,
        event_id: &'a str,
        calendar_id: Option<&'a str>,
    ) -> BackendFuture<'a, ()> {
        let res = {
            let mut state = self.lock();
            state.recorded_ops.push(FakeOperation::DeleteEvent);
            if let Some(err) = take_injected_error(&mut state, FakeOperation::DeleteEvent) {
                Err(err)
            } else if !state.permission.can_modify_existing() {
                Err(CalendarError::PermissionDenied(
                    "full calendar read/write permission is required to delete events".into(),
                ))
            } else {
                let idx = state.events.iter().position(|e| {
                    e.id == event_id && calendar_id.is_none_or(|expected| e.calendar_id == expected)
                });
                match idx {
                    None => Err(CalendarError::NotFound(format!(
                        "event '{event_id}' not found"
                    ))),
                    Some(index) => {
                        if state.events[index].recurring {
                            return Box::pin(async {
                                Err(CalendarError::Unsupported(
                                    "deleting recurring events is not supported yet (occurrence scope selection is required)"
                                        .into(),
                                ))
                            });
                        }
                        let cal_id = state.events[index].calendar_id.clone();
                        let is_ro = state
                            .calendars
                            .iter()
                            .find(|c| c.id == cal_id)
                            .is_some_and(|c| c.read_only);
                        if is_ro {
                            Err(CalendarError::ReadOnlyCalendar(format!(
                                "calendar '{cal_id}' is read-only"
                            )))
                        } else {
                            state.events.remove(index);
                            Ok(())
                        }
                    }
                }
            }
        };
        Box::pin(async move { res })
    }
}
