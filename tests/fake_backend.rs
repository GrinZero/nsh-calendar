#![cfg(feature = "fake")]

use std::sync::Arc;

use nsh_calendar::{
    Attendee, AttendeeStatus, Calendar, CalendarClient, CalendarError, CalendarEvent,
    CreateEventRequest, EventQuery, EventStatus, FakeCalendarBackend, FakeOperation,
    PermissionStatus, UpdateEventRequest,
};

fn work_calendar() -> Calendar {
    Calendar {
        id: "work".into(),
        title: "Work".into(),
        account_name: Some("dev@example.com".into()),
        account_type: Some("caldav".into()),
        color: Some("#059669".into()),
        read_only: false,
        is_primary: false,
    }
}

fn holidays_calendar() -> Calendar {
    Calendar {
        id: "holidays".into(),
        title: "Public Holidays".into(),
        account_name: Some("Subscribed".into()),
        account_type: Some("subscribed".into()),
        color: Some("#DC2626".into()),
        read_only: true,
        is_primary: false,
    }
}

#[tokio::test]
async fn permission_lifecycle_and_settings() {
    let backend = Arc::new(FakeCalendarBackend::empty());
    backend.add_calendar(work_calendar());
    backend.set_permission(PermissionStatus::Undetermined);
    backend.set_request_permission_outcome(Some(PermissionStatus::Granted));
    backend.set_open_settings_result(true);

    let client = CalendarClient::with_backend(backend.clone());

    assert_eq!(
        client.check_permission().await.unwrap(),
        PermissionStatus::Undetermined
    );
    assert!(matches!(
        client.list_calendars().await,
        Err(CalendarError::PermissionDenied(_))
    ));

    assert_eq!(
        client.request_permission().await.unwrap(),
        PermissionStatus::Granted
    );
    assert_eq!(
        client.check_permission().await.unwrap(),
        PermissionStatus::Granted
    );
    assert_eq!(client.list_calendars().await.unwrap().len(), 1);
    assert!(client.open_settings().await.unwrap());

    backend.set_open_settings_result(false);
    assert!(!client.open_settings().await.unwrap());

    assert_eq!(
        backend.recorded_operations(),
        vec![
            FakeOperation::CheckPermission,
            FakeOperation::ListCalendars,
            FakeOperation::RequestPermission,
            FakeOperation::CheckPermission,
            FakeOperation::ListCalendars,
            FakeOperation::OpenSettings,
            FakeOperation::OpenSettings,
        ]
    );
}

#[tokio::test]
async fn read_only_and_write_only_permission_boundaries() {
    let backend = Arc::new(FakeCalendarBackend::new());
    let client = CalendarClient::with_backend(backend.clone());

    // Read-only permits listing calendars/events, rejects mutations.
    backend.set_permission(PermissionStatus::ReadOnly);
    assert!(PermissionStatus::ReadOnly.can_read());
    assert!(!PermissionStatus::ReadOnly.can_write());
    assert!(!PermissionStatus::ReadOnly.can_modify_existing());
    assert_eq!(client.list_calendars().await.unwrap().len(), 1);
    assert!(
        client
            .list_events(&EventQuery::new(0, 10_000))
            .await
            .is_ok()
    );
    assert!(matches!(
        client
            .create_event(&CreateEventRequest::new("Blocked", 100, 200))
            .await,
        Err(CalendarError::PermissionDenied(_))
    ));

    // Write-only permits creating new events, but rejects reads, updates, and deletes
    // (updating/deleting existing events requires reading them first).
    backend.set_permission(PermissionStatus::WriteOnly);
    assert!(!PermissionStatus::WriteOnly.can_read());
    assert!(PermissionStatus::WriteOnly.can_write());
    assert!(!PermissionStatus::WriteOnly.can_modify_existing());
    assert!(matches!(
        client.list_calendars().await,
        Err(CalendarError::PermissionDenied(_))
    ));
    assert!(matches!(
        client.list_events(&EventQuery::new(0, 10_000)).await,
        Err(CalendarError::PermissionDenied(_))
    ));
    let created = client
        .create_event(&CreateEventRequest::new("Write Only Event", 1_000, 2_000))
        .await
        .unwrap();
    assert_eq!(created.title, "Write Only Event");
    assert_eq!(created.calendar_id, "primary");

    assert!(matches!(
        client
            .update_event(&created.id, &UpdateEventRequest::new().title("Edited"))
            .await,
        Err(CalendarError::PermissionDenied(_))
    ));
    assert!(matches!(
        client.delete_event(&created.id, None).await,
        Err(CalendarError::PermissionDenied(_))
    ));
}

#[tokio::test]
async fn full_crud_and_query_filtering() {
    let backend = Arc::new(FakeCalendarBackend::new());
    backend.add_calendar(work_calendar());
    backend.add_calendar(holidays_calendar());

    let client = CalendarClient::with_backend(backend.clone());

    let e1 = client
        .create_event(
            &CreateEventRequest::new("Morning Standup", 1_700_000_000_000, 1_700_001_800_000)
                .calendar_id("work")
                .description("Daily sync")
                .location("Zoom")
                .time_zone("America/Los_Angeles")
                .url("https://meet.example.com/standup"),
        )
        .await
        .unwrap();
    assert_eq!(e1.calendar_id, "work");
    assert!(!e1.recurring);
    assert_eq!(e1.description.as_deref(), Some("Daily sync"));
    assert_eq!(e1.location.as_deref(), Some("Zoom"));
    assert_eq!(e1.time_zone.as_deref(), Some("America/Los_Angeles"));
    assert_eq!(e1.url.as_deref(), Some("https://meet.example.com/standup"));

    let e2 = client
        .create_event(
            &CreateEventRequest::new("Dentist", 1_700_010_000_000, 1_700_013_600_000)
                .time_zone("UTC"),
        )
        .await
        .unwrap();
    assert_eq!(e2.calendar_id, "primary");

    // Query all calendars.
    let all = client
        .list_events(&EventQuery::new(1_699_999_000_000, 1_700_020_000_000))
        .await
        .unwrap();
    assert_eq!(all.len(), 2);
    assert_eq!(all[0].id, e1.id);
    assert_eq!(all[1].id, e2.id);

    // Filter to a single calendar.
    let work_only = client
        .list_events(
            &EventQuery::new(1_699_999_000_000, 1_700_020_000_000).with_calendar_id("work"),
        )
        .await
        .unwrap();
    assert_eq!(work_only.len(), 1);
    assert_eq!(work_only[0].id, e1.id);

    // Empty calendar filter returns empty slice.
    let none = client
        .list_events(
            &EventQuery::new(1_699_999_000_000, 1_700_020_000_000)
                .with_calendar_ids(Vec::<String>::new()),
        )
        .await
        .unwrap();
    assert!(none.is_empty());

    // Partial update: move e2 to work, change title/time, clear description.
    let updated = client
        .update_event(
            &e2.id,
            &UpdateEventRequest::new()
                .calendar_id("work")
                .title("Dentist Checkup")
                .start_ms(1_700_011_000_000)
                .end_ms(1_700_014_600_000)
                .description("")
                .url("https://clinic.example.com"),
        )
        .await
        .unwrap();
    assert_eq!(updated.calendar_id, "work");
    assert_eq!(updated.title, "Dentist Checkup");
    assert_eq!(updated.start_ms, 1_700_011_000_000);
    assert_eq!(updated.end_ms, 1_700_014_600_000);
    assert_eq!(updated.description, None);
    assert_eq!(updated.url.as_deref(), Some("https://clinic.example.com"));

    // Delete with mismatched calendar_id fails with NotFound.
    assert!(matches!(
        client.delete_event(&e2.id, Some("primary")).await,
        Err(CalendarError::NotFound(_))
    ));

    // Delete with matching calendar_id succeeds.
    client.delete_event(&e2.id, Some("work")).await.unwrap();
    assert_eq!(backend.events().len(), 1);

    // Deleting again returns NotFound.
    assert!(matches!(
        client.delete_event(&e2.id, None).await,
        Err(CalendarError::NotFound(_))
    ));
}

#[tokio::test]
async fn rejects_updating_or_deleting_recurring_events() {
    let backend = Arc::new(FakeCalendarBackend::new());
    backend.seed_event(CalendarEvent {
        id: "weekly-standup".into(),
        calendar_id: "primary".into(),
        title: "Weekly Standup".into(),
        description: None,
        location: None,
        start_ms: 1_700_000_000_000,
        end_ms: 1_700_001_800_000,
        all_day: false,
        recurring: true,
        time_zone: Some("UTC".into()),
        url: None,
        occurrence_start_ms: Some(1_700_000_000_000),
        status: EventStatus::Confirmed,
        organizer: None,
        attendees: Vec::new(),
    });

    let client = CalendarClient::with_backend(backend.clone());
    let listed = client
        .list_events(&EventQuery::new(1_699_999_000_000, 1_700_005_000_000))
        .await
        .unwrap();
    assert_eq!(listed.len(), 1);
    assert!(listed[0].recurring);

    assert!(matches!(
        client
            .update_event(
                "weekly-standup",
                &UpdateEventRequest::new().title("Changed")
            )
            .await,
        Err(CalendarError::Unsupported(_))
    ));
    assert!(matches!(
        client.delete_event("weekly-standup", Some("primary")).await,
        Err(CalendarError::Unsupported(_))
    ));
    // Recurring event remains untouched.
    assert_eq!(backend.events().len(), 1);
    assert_eq!(backend.events()[0].title, "Weekly Standup");
}

#[tokio::test]
async fn avoids_fake_event_id_collisions_with_seeded_events() {
    let backend = Arc::new(FakeCalendarBackend::new());
    backend.seed_event(CalendarEvent {
        id: "fake-event-1".into(),
        calendar_id: "primary".into(),
        title: "Seeded".into(),
        description: None,
        location: None,
        start_ms: 100,
        end_ms: 200,
        all_day: false,
        recurring: false,
        time_zone: None,
        url: None,
        occurrence_start_ms: Some(100),
        status: EventStatus::Confirmed,
        organizer: None,
        attendees: Vec::new(),
    });

    let client = CalendarClient::with_backend(backend.clone());
    let created = client
        .create_event(&CreateEventRequest::new("Created", 300, 400))
        .await
        .unwrap();
    assert_ne!(created.id, "fake-event-1");
    assert_eq!(created.id, "fake-event-2");
    assert_eq!(backend.events().len(), 2);
}

#[tokio::test]
async fn enforces_read_only_calendars_and_partial_time_validation() {
    let backend = Arc::new(FakeCalendarBackend::new());
    backend.add_calendar(holidays_calendar());
    backend.seed_event(CalendarEvent {
        id: "holiday-1".into(),
        calendar_id: "holidays".into(),
        title: "New Year".into(),
        description: None,
        location: None,
        start_ms: 1_704_067_200_000,
        end_ms: 1_704_153_600_000,
        all_day: true,
        recurring: false,
        time_zone: Some("UTC".into()),
        url: None,
        occurrence_start_ms: Some(1_704_067_200_000),
        status: EventStatus::Confirmed,
        organizer: Some("Calendar Provider".into()),
        attendees: vec![Attendee {
            name: Some("Alice".into()),
            email: Some("alice@example.com".into()),
            status: AttendeeStatus::Accepted,
        }],
    });

    let client = CalendarClient::with_backend(backend.clone());

    // Creating in read-only calendar fails with ReadOnlyCalendar.
    assert!(matches!(
        client
            .create_event(
                &CreateEventRequest::new("Attempt", 1_700_000_000_000, 1_700_003_600_000)
                    .calendar_id("holidays")
            )
            .await,
        Err(CalendarError::ReadOnlyCalendar(_))
    ));

    // Updating or deleting an event on a read-only calendar fails with ReadOnlyCalendar.
    assert!(matches!(
        client
            .update_event("holiday-1", &UpdateEventRequest::new().title("Edited"))
            .await,
        Err(CalendarError::ReadOnlyCalendar(_))
    ));
    assert!(matches!(
        client.delete_event("holiday-1", Some("holidays")).await,
        Err(CalendarError::ReadOnlyCalendar(_))
    ));

    // Updating only start_ms past existing end_ms fails with InvalidInput.
    let created = client
        .create_event(&CreateEventRequest::new("Short", 1_000, 2_000))
        .await
        .unwrap();
    assert!(matches!(
        client
            .update_event(&created.id, &UpdateEventRequest::new().start_ms(3_000))
            .await,
        Err(CalendarError::InvalidInput(_))
    ));

    // Moving a writable event into a read-only calendar fails with ReadOnlyCalendar.
    assert!(matches!(
        client
            .update_event(
                &created.id,
                &UpdateEventRequest::new().calendar_id("holidays")
            )
            .await,
        Err(CalendarError::ReadOnlyCalendar(_))
    ));
}

#[tokio::test]
async fn date_boundaries_point_queries_all_day_and_pre_epoch_timestamps() {
    let backend = Arc::new(FakeCalendarBackend::new());
    let client = CalendarClient::with_backend(backend);

    // Pre-1970 negative Unix timestamp event.
    let historic = client
        .create_event(
            &CreateEventRequest::new("Apollo 11", -14_182_980_000, -14_180_000_000)
                .time_zone("UTC"),
        )
        .await
        .unwrap();

    // Zero-duration reminder / point event.
    let point = client
        .create_event(&CreateEventRequest::new("Deadline", 5_000, 5_000).time_zone("Asia/Tokyo"))
        .await
        .unwrap();

    // Spanning interval event covering t = 5_000.
    let spanning = client
        .create_event(&CreateEventRequest::new("Focus Block", 4_000, 6_000).time_zone("UTC"))
        .await
        .unwrap();

    // Multi-day all-day event.
    let allday = client
        .create_event(
            &CreateEventRequest::new("Offsite", 1_700_000_000_000, 1_700_172_800_000)
                .all_day(true)
                .time_zone("Europe/London"),
        )
        .await
        .unwrap();
    assert!(allday.all_day);

    // Point query at exact timestamp finds both the spanning event and the point event.
    let at_point = client
        .list_events(&EventQuery::new(5_000, 5_000))
        .await
        .unwrap();
    assert_eq!(at_point.len(), 2);
    assert_eq!(at_point[0].id, spanning.id);
    assert_eq!(at_point[1].id, point.id);

    // Exclusive boundary: event ending at query.start_ms is not overlapping.
    let after_historic = client
        .list_events(&EventQuery::new(-14_180_000_000, 0))
        .await
        .unwrap();
    assert!(after_historic.is_empty());

    // Overlapping pre-epoch range finds Apollo 11.
    let during_historic = client
        .list_events(&EventQuery::new(-14_190_000_000, -14_181_000_000))
        .await
        .unwrap();
    assert_eq!(during_historic.len(), 1);
    assert_eq!(during_historic[0].id, historic.id);
}

#[tokio::test]
async fn error_injection_and_global_backend_override() {
    let backend = Arc::new(FakeCalendarBackend::new());
    backend.inject_next_error(
        FakeOperation::ListCalendars,
        CalendarError::Timeout("IPC timeout".into()),
    );
    backend.inject_next_error(
        FakeOperation::Any,
        CalendarError::Backend("transient store failure".into()),
    );

    let client = CalendarClient::with_backend(backend.clone());
    assert_eq!(
        client.list_calendars().await.unwrap_err(),
        CalendarError::Timeout("IPC timeout".into())
    );
    assert_eq!(
        client.list_calendars().await.unwrap_err(),
        CalendarError::Backend("transient store failure".into())
    );
    // Subsequent call succeeds once one-shot injected errors are drained.
    assert_eq!(client.list_calendars().await.unwrap().len(), 1);

    // Global override routes top-level functions to the fake backend.
    nsh_calendar::set_backend(backend.clone());
    assert_eq!(
        nsh_calendar::check_permission_sync().unwrap(),
        PermissionStatus::Granted
    );
    let cals = nsh_calendar::list_calendars().await.unwrap();
    assert_eq!(cals.len(), 1);
    assert_eq!(cals[0].id, "primary");
    nsh_calendar::clear_backend();
}

#[test]
fn synchronous_check_permission_reflects_state_and_injected_errors() {
    let backend = Arc::new(FakeCalendarBackend::empty());
    let client = CalendarClient::with_backend(backend.clone());

    assert_eq!(
        client.check_permission_sync().unwrap(),
        PermissionStatus::Undetermined
    );
    backend.set_permission(PermissionStatus::WriteOnly);
    assert_eq!(
        client.check_permission_sync().unwrap(),
        PermissionStatus::WriteOnly
    );
    backend.inject_next_error(
        FakeOperation::CheckPermission,
        CalendarError::Backend("transient status check error".into()),
    );
    assert_eq!(
        client.check_permission_sync().unwrap_err(),
        CalendarError::Backend("transient status check error".into())
    );
    assert_eq!(
        client.check_permission_sync().unwrap(),
        PermissionStatus::WriteOnly
    );
}

#[test]
fn serde_round_trips_camel_case_wire_format() {
    let event = CalendarEvent {
        id: "evt-42".into(),
        calendar_id: "cal-1".into(),
        title: "Launch Review".into(),
        description: Some("Checklist".into()),
        location: Some("HQ".into()),
        start_ms: 1_700_000_000_000,
        end_ms: 1_700_003_600_000,
        all_day: false,
        recurring: true,
        time_zone: Some("UTC".into()),
        url: Some("https://nsh.dev".into()),
        occurrence_start_ms: Some(1_700_000_000_000),
        status: EventStatus::Tentative,
        organizer: Some("Lead".into()),
        attendees: vec![Attendee {
            name: Some("Bob".into()),
            email: Some("bob@example.com".into()),
            status: AttendeeStatus::NeedsAction,
        }],
    };
    let json = serde_json::to_string(&event).unwrap();
    assert!(json.contains("\"calendarId\":\"cal-1\""));
    assert!(json.contains("\"startMs\":1700000000000"));
    assert!(json.contains("\"allDay\":false"));
    assert!(json.contains("\"recurring\":true"));
    assert!(json.contains("\"timeZone\":\"UTC\""));
    assert!(json.contains("\"needs_action\""));
    let decoded: CalendarEvent = serde_json::from_str(&json).unwrap();
    assert_eq!(decoded, event);
}
