# nsh-calendar

Cross-platform system calendar [`nshm`](https://nsh.dev) crate for **Native Shell (NSH 0.10.1+)** apps, providing strongly-typed Rust APIs and `#[native_module("nsh-calendar")]` TSX bindings over each platform's native calendar store.

- **iOS & macOS**: Shared Apple `EventKit` backend with iOS 17+ / macOS 14+ `requestFullAccessToEventsWithCompletion:` support and automatic fallback on earlier OS versions.
- **Android**: Generic `CalendarContract` Java bridge (`dev.nsh.calendar.CalendarBridge`) loaded through `ndk-context` and the `Application` `ClassLoader`, integrated with `nsh-platform-android`'s `nsh::permissions` runtime permission flow.
- **Testing & Headless**: Built-in scriptable `FakeCalendarBackend` (feature `fake`, enabled by default) with permission toggling, seeded calendars, full CRUD, call recording, and deterministic error injection.
- **Linux / Windows / Web**: Compiles cleanly and returns `CalendarError::Unsupported` (or uses `FakeCalendarBackend` in tests).

## Platform Matrix

| Platform | Native Store | Permissions & Packaging Metadata | Notes |
|---|---|---|---|
| **iOS** | Apple `EventKit` | `NSCalendarsUsageDescription`, `NSCalendarsFullAccessUsageDescription` (+ localized `infoPlistStrings`) | Supports `iOS 17+` full/write-only access and earlier `EKAuthorizationStatusAuthorized` |
| **macOS** | Apple `EventKit` | `NSCalendarsUsageDescription`, `NSCalendarsFullAccessUsageDescription`, `com.apple.security.personal-information.calendars` entitlement | Opens System Settings Privacy > Calendars via `open_settings()`; safely returns `Unavailable` in bare binaries without `Info.plist` |
| **Android** | `CalendarContract` | `READ_CALENDAR`, `WRITE_CALENDAR`, bundled `android/libs/nsh-calendar-android.jar` | Uses `nsh-platform-android` `nsh::permissions` for runtime prompts; handles all-day UTC/local midnight conversions |
| **Linux / Windows / Web** | Stub fallback | None | Returns `PermissionStatus::Unavailable` / `CalendarError::Unsupported` |
| **Tests / Headless** | `FakeCalendarBackend` | None | In-memory backend with error injection & call recording |

## Installation

### In an NSH app

```sh
nsh add nsh-calendar
# or from GitHub before crates.io publication:
nsh add github:GrinZero/nsh-calendar
```

### In a Rust crate

```toml
[dependencies]
nsh-calendar = "0.1"
```

Disable the default `fake` feature for minimal production builds if you do not need `FakeCalendarBackend`:

```toml
[dependencies]
nsh-calendar = { version = "0.1", default-features = false }
```

## `[package.metadata.nsh]` Setup

`nsh-calendar` declares its required iOS/macOS `Info.plist` usage descriptions (with English defaults plus `zh-Hans`, `zh-Hant`, and `ja` translations), macOS calendar sandbox entitlement, and Android manifest permissions + helper JAR directly in `Cargo.toml`:

- **iOS**: `NSCalendarsUsageDescription` and `NSCalendarsFullAccessUsageDescription`
- **macOS**: `NSCalendarsUsageDescription`, `NSCalendarsFullAccessUsageDescription`, and entitlement `com.apple.security.personal-information.calendars = true`
- **Android**: `android.permission.READ_CALENDAR`, `android.permission.WRITE_CALENDAR`, and `android/libs/nsh-calendar-android.jar`

NSH automatically merges these entries when building and packaging your app. To customize the permission prompt text for your app, override `NSCalendarsUsageDescription` and `NSCalendarsFullAccessUsageDescription` in your app's `nsh.json` under `ios.infoPlist` / `macos.infoPlist`.

## Usage in Rust

```rust
use nsh_calendar::{
    CalendarError, CreateEventRequest, EventQuery, PermissionStatus, UpdateEventRequest,
};

pub async fn sync_demo() -> Result<(), CalendarError> {
    let status = nsh_calendar::check_permission().await?;
    if status == PermissionStatus::Undetermined {
        let next = nsh_calendar::request_permission().await?;
        if !next.can_read() {
            return Ok(());
        }
    }

    let calendars = nsh_calendar::list_calendars().await?;
    println!("Found {} calendars", calendars.len());

    let start_ms = 1_700_000_000_000_i64;
    let end_ms = start_ms + 3_600_000;

    let created = nsh_calendar::create_event(
        &CreateEventRequest::new("Product Review", start_ms, end_ms)
            .description("Quarterly roadmap review")
            .location("Conference Room A")
            .time_zone("UTC"),
    )
    .await?;

    let updated = nsh_calendar::update_event(
        &created.id,
        &UpdateEventRequest::new().title("Product Review (Updated)"),
    )
    .await?;

    let events = nsh_calendar::list_events(&EventQuery::new(start_ms - 60_000, end_ms + 60_000))
        .await?;
    println!("Listed {} events", events.len());

    nsh_calendar::delete_event(&updated.id, Some(&updated.calendar_id)).await?;
    Ok(())
}
```

## Usage in TSX

`nsh-calendar` registers `#[native_module("nsh-calendar")]`, exporting the `Calendar` module directly to TSX:

```tsx
import { Calendar } from "nsh-calendar";

const status = await Calendar.checkPermission();
if (status === "undetermined") {
  await Calendar.requestPermission();
}

const calendars = await Calendar.listCalendars();
const events = await Calendar.listEvents({
  startMs: Date.now(),
  endMs: Date.now() + 7 * 86_400_000,
});
```

## Testing with `FakeCalendarBackend`

Use `CalendarClient::with_backend` for isolated parallel tests (no global state contention), or `nsh_calendar::set_backend` to route top-level and TSX calls through a fake store:

```rust
use std::sync::Arc;
use nsh_calendar::{
    CalendarClient, CalendarError, CreateEventRequest, FakeCalendarBackend, FakeOperation,
    PermissionStatus,
};

#[tokio::test]
async fn creates_and_injects_errors() {
    let fake = Arc::new(FakeCalendarBackend::new());
    fake.set_permission(PermissionStatus::Granted);
    let client = CalendarClient::with_backend(fake.clone());

    let event = client
        .create_event(&CreateEventRequest::new("Demo", 1_000, 2_000))
        .await
        .unwrap();
    assert_eq!(event.title, "Demo");

    fake.inject_next_error(
        FakeOperation::DeleteEvent,
        CalendarError::ReadOnlyCalendar("locked".into()),
    );
    assert!(matches!(
        client.delete_event(&event.id, None).await,
        Err(CalendarError::ReadOnlyCalendar(_))
    ));
}
```

## Rebuilding the Android Helper JAR

If you edit `native/android/dev/nsh/calendar/CalendarBridge.java`, rebuild the deterministic JAR with:

```sh
./native/android/build-jar.sh
```

Requires a JDK (`javac --release 11`) and an Android SDK (`ANDROID_HOME` or `ANDROID_SDK_ROOT`).

## License

Dual-licensed under either of:

- MIT License ([LICENSE-MIT](LICENSE-MIT))
- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))

at your option.
