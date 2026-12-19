# nsh-calendar

Cross-platform system calendar [`nshm`](https://nsh.dev) crate for **Native Shell (NSH 0.9.0–0.10.x)** apps, providing strongly-typed Rust APIs and `#[native_module("nsh-calendar")]` TSX bindings over each platform's native calendar store.

- **iOS & macOS**: Shared Apple `EventKit` backend with iOS 17+ / macOS 14+ `requestFullAccessToEventsWithCompletion:` support, automatic fallback on earlier OS versions, and chunked queries for ranges beyond EventKit's 4-year predicate limit.
- **Android**: Generic `CalendarContract` Java bridge (`dev.nsh.calendar.CalendarBridge`) loaded through `ndk-context` and the `Application` `ClassLoader`, integrated with `nsh-platform-android`'s `nsh::permissions` runtime permission flow.
- **Testing & Headless**: Built-in scriptable `FakeCalendarBackend` (feature `fake`, enabled by default) with permission toggling, seeded calendars, full CRUD, call recording, and deterministic error injection.
- **Linux / Windows / Web**: Compiles cleanly and returns `CalendarError::Unsupported` (or uses `FakeCalendarBackend` in tests).

## Platform Matrix & Verification Status

| Platform | Native Store | Packaging Metadata | Verification Status |
|---|---|---|---|
| **iOS** | Apple `EventKit` | `NSCalendarsUsageDescription`, `NSCalendarsFullAccessUsageDescription` (+ localized `infoPlistStrings`) | Objective-C + Rust cross-checked in CI (`aarch64-apple-ios`, `aarch64-apple-ios-sim`); full live EventKit CRUD (`check_permission`, `list_calendars`, `create_event`, `list_events`, `update_event`, `delete_event`) verified end-to-end on iPhone 16e Simulator (iOS 26.3). Physical device runtime not yet tested in CI. |
| **macOS** | Apple `EventKit` | `NSCalendarsUsageDescription`, `NSCalendarsFullAccessUsageDescription`, `com.apple.security.personal-information.calendars` entitlement | Compiled and linked against `EventKit`/`AppKit` on macOS; Foundation JSON serialization and bare-binary safety tested in CI. Interactive TCC prompt in a signed `.app` bundle not yet run in CI. |
| **Android** | `CalendarContract` | `READ_CALENDAR`, `WRITE_CALENDAR`, bundled `android/libs/nsh-calendar-android.jar` | Java compiled with `javac --release 11 -Xlint:all -Werror` with reproducible JAR verification; Rust JNI cross-checked for `aarch64-linux-android` and `armv7-linux-androideabi`. Not yet executed on an Android device/emulator in CI. |
| **Linux / Windows / Web** | Stub fallback | None | Compiles cleanly; returns `PermissionStatus::Unavailable` / `CalendarError::Unsupported`. |
| **Tests / Headless** | `FakeCalendarBackend` | None | Covered by unit and integration test suites on Linux, macOS, and Windows. |

### Platform Notes & Current Limitations

- **Event `url` field on Android**: `CalendarContract.Events` has no standard event URL column; `url` is stored and returned on Apple platforms (iOS/macOS EventKit) and omitted/ignored on Android.
- **Recurring events**: Listed recurring occurrences set `CalendarEvent.recurring = true`. Updating or deleting recurring events currently returns `CalendarError::Unsupported` across Apple, Android, and `FakeCalendarBackend` to prevent accidentally mutating the wrong occurrence or deleting an entire series; explicit occurrence-scope selection (`this` / `future` / `all`) is planned for a future release.
- **Write-only permission**: `PermissionStatus::WriteOnly` permits creating new events (on Android, an explicit `calendar_id` is required when `READ_CALENDAR` is not granted). Listing calendars/events and updating or deleting existing events require full access (`PermissionStatus::Granted`).

## Installation

### In an NSH app

```sh
nsh add github:GrinZero/nsh-calendar
# or once published on crates.io:
nsh add nsh-calendar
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
    // Use `check_permission_sync()` for synchronous callers or `check_permission().await` in async flows.
    let status = nsh_calendar::check_permission_sync()?;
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
