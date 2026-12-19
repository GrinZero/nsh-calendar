#import <TargetConditionals.h>
#import <CoreGraphics/CoreGraphics.h>
#import <EventKit/EventKit.h>
#import <Foundation/Foundation.h>
#if TARGET_OS_OSX
#import <AppKit/AppKit.h>
#else
#import <UIKit/UIKit.h>
#endif

#include <stdint.h>
#include <stdlib.h>
#include <string.h>

static int32_t NshCalendarMapAuthStatus(EKAuthorizationStatus status);

static NSRecursiveLock *NshCalendarLock(void) {
    static NSRecursiveLock *lock = nil;
    static dispatch_once_t onceToken;
    dispatch_once(&onceToken, ^{
        lock = [NSRecursiveLock new];
    });
    return lock;
}

static EKEventStore *gNshCalendarStore = nil;
static int32_t gNshCalendarLastResetStatus = -1;

static BOOL NshCalendarHasUsageDescription(void) {
    NSDictionary *info = NSBundle.mainBundle.infoDictionary;
    if (!info) return NO;
    id full = info[@"NSCalendarsFullAccessUsageDescription"];
    if ([full isKindOfClass:[NSString class]] && [(NSString *)full length] > 0) {
        return YES;
    }
    id legacy = info[@"NSCalendarsUsageDescription"];
    return [legacy isKindOfClass:[NSString class]] && [(NSString *)legacy length] > 0;
}

static BOOL NshCalendarEnvironmentReady(void) {
    return NSBundle.mainBundle.bundleIdentifier.length > 0 && NshCalendarHasUsageDescription();
}

static EKEventStore *NshCalendarStoreLocked(void) {
    if (!gNshCalendarStore) {
        gNshCalendarStore = [EKEventStore new];
        gNshCalendarLastResetStatus = NshCalendarMapAuthStatus(
            [EKEventStore authorizationStatusForEntityType:EKEntityTypeEvent]
        );
    }
    return gNshCalendarStore;
}

static void NshCalendarSyncStoreResetLocked(EKEventStore *store, int32_t status) {
    if (!store) return;
    if ((status == 1 || status == 2) && gNshCalendarLastResetStatus != status) {
        [store reset];
        gNshCalendarLastResetStatus = status;
    } else if (status != 1 && status != 2) {
        gNshCalendarLastResetStatus = status;
    }
}

static char *NshCalendarDupCString(NSString *text) {
    const char *utf8 = text ? text.UTF8String : "";
    if (!utf8) utf8 = "";
    size_t len = strlen(utf8);
    char *copy = (char *)malloc(len + 1);
    if (copy) memcpy(copy, utf8, len + 1);
    return copy;
}

static void NshCalendarSetError(char **errorOut, NSString *code, NSError *error, NSString *fallback) {
    if (!errorOut) return;
    NSString *msg = error
        ? [NSString stringWithFormat:@"%@: (code=%ld) %@", code, (long)error.code, error.localizedDescription ?: fallback]
        : [NSString stringWithFormat:@"%@: %@", code, fallback];
    *errorOut = NshCalendarDupCString(msg);
}

static char *NshCalendarSerializeJson(id obj, char **errorOut) {
    NSError *err = nil;
    NSData *data = [NSJSONSerialization dataWithJSONObject:obj options:0 error:&err];
    if (!data || err) {
        NshCalendarSetError(errorOut, @"ERR_CALENDAR_BACKEND", err, @"Failed to serialize calendar JSON");
        return NULL;
    }
    NSString *str = [[NSString alloc] initWithData:data encoding:NSUTF8StringEncoding];
    return NshCalendarDupCString(str ?: @"null");
}

static NSDictionary *NshCalendarParseJsonObject(const char *jsonStr, char **errorOut) {
    if (!jsonStr) {
        NshCalendarSetError(errorOut, @"ERR_CALENDAR_INVALID_INPUT", nil, @"Empty JSON payload");
        return nil;
    }
    NSString *raw = [NSString stringWithUTF8String:jsonStr];
    NSData *data = raw ? [raw dataUsingEncoding:NSUTF8StringEncoding] : nil;
    if (!data) {
        NshCalendarSetError(errorOut, @"ERR_CALENDAR_INVALID_INPUT", nil, @"Invalid UTF-8 JSON payload");
        return nil;
    }
    NSError *err = nil;
    id parsed = [NSJSONSerialization JSONObjectWithData:data options:0 error:&err];
    if (![parsed isKindOfClass:[NSDictionary class]] || err) {
        NshCalendarSetError(errorOut, @"ERR_CALENDAR_INVALID_INPUT", err, @"Expected JSON object payload");
        return nil;
    }
    return (NSDictionary *)parsed;
}

static int32_t NshCalendarMapAuthStatus(EKAuthorizationStatus status) {
    if (@available(iOS 17.0, macOS 14.0, *)) {
        switch (status) {
            case EKAuthorizationStatusFullAccess: return 1;
            case EKAuthorizationStatusWriteOnly: return 2;
            case EKAuthorizationStatusDenied:
            case EKAuthorizationStatusRestricted: return 3;
            case EKAuthorizationStatusNotDetermined: return 0;
        }
    }
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    switch (status) {
        case EKAuthorizationStatusAuthorized: return 1;
        case EKAuthorizationStatusDenied:
        case EKAuthorizationStatusRestricted: return 3;
        case EKAuthorizationStatusNotDetermined:
        default: return 0;
    }
#pragma clang diagnostic pop
}

static NSString *NshCalendarHexFromCGColor(CGColorRef cgColor) {
    if (!cgColor) return nil;
    CGFloat r = 0, g = 0, b = 0, a = 0;
#if TARGET_OS_OSX
    NSColor *color = [[NSColor colorWithCGColor:cgColor] colorUsingColorSpace:[NSColorSpace sRGBColorSpace]];
    if (!color) return nil;
    [color getRed:&r green:&g blue:&b alpha:&a];
#else
    UIColor *color = [UIColor colorWithCGColor:cgColor];
    if (![color getRed:&r green:&g blue:&b alpha:&a]) return nil;
#endif
    return [NSString stringWithFormat:@"#%02X%02X%02X",
        (int)llround(r * 255.0), (int)llround(g * 255.0), (int)llround(b * 255.0)];
}

static NSString *NshCalendarMapSourceType(EKSourceType sourceType) {
    switch (sourceType) {
        case EKSourceTypeLocal: return @"local";
        case EKSourceTypeExchange: return @"exchange";
        case EKSourceTypeCalDAV: return @"caldav";
        case EKSourceTypeMobileMe: return @"mobileme";
        case EKSourceTypeSubscribed: return @"subscribed";
        case EKSourceTypeBirthdays: return @"birthdays";
        default: return @"other";
    }
}

static NSString *NshCalendarMapAttendeeStatus(EKParticipantStatus status) {
    switch (status) {
        case EKParticipantStatusAccepted: return @"accepted";
        case EKParticipantStatusDeclined: return @"declined";
        case EKParticipantStatusTentative: return @"tentative";
        default: return @"needs_action";
    }
}

static NSDictionary *NshCalendarEventDict(EKEvent *ev) {
    NSMutableDictionary *dict = [NSMutableDictionary new];
    dict[@"id"] = ev.eventIdentifier ?: @"";
    dict[@"calendarId"] = ev.calendar.calendarIdentifier ?: @"";
    dict[@"title"] = ev.title ?: @"";
    if (ev.notes.length > 0) dict[@"description"] = ev.notes;
    if (ev.location.length > 0) dict[@"location"] = ev.location;
    dict[@"startMs"] = @((int64_t)llround(ev.startDate.timeIntervalSince1970 * 1000.0));
    dict[@"endMs"] = @((int64_t)llround(ev.endDate.timeIntervalSince1970 * 1000.0));
    dict[@"allDay"] = @(ev.allDay);
    if (ev.timeZone.name.length > 0) dict[@"timeZone"] = ev.timeZone.name;
    if (ev.URL.absoluteString.length > 0) dict[@"url"] = ev.URL.absoluteString;
    if (ev.occurrenceDate) {
        dict[@"occurrenceStartMs"] = @((int64_t)llround(ev.occurrenceDate.timeIntervalSince1970 * 1000.0));
    }
    if (ev.status == EKEventStatusTentative) dict[@"status"] = @"tentative";
    else if (ev.status == EKEventStatusCanceled) dict[@"status"] = @"cancelled";
    else dict[@"status"] = @"confirmed";
    if (ev.organizer.name.length > 0) dict[@"organizer"] = ev.organizer.name;
    if (ev.attendees.count > 0) {
        NSMutableArray *list = [NSMutableArray arrayWithCapacity:ev.attendees.count];
        for (EKParticipant *p in ev.attendees) {
            NSMutableDictionary *item = [NSMutableDictionary new];
            if (p.name.length > 0) item[@"name"] = p.name;
            NSString *rawUrl = p.URL.absoluteString ?: @"";
            if ([rawUrl.lowercaseString hasPrefix:@"mailto:"]) {
                item[@"email"] = [rawUrl substringFromIndex:7];
            }
            item[@"status"] = NshCalendarMapAttendeeStatus(p.participantStatus);
            [list addObject:item];
        }
        dict[@"attendees"] = list;
    }
    return dict;
}

void nsh_calendar_free_string(char *ptr) {
    if (ptr) free(ptr);
}

int32_t nsh_calendar_permission_status(void) {
    if (!NshCalendarEnvironmentReady()) return 4;
    int32_t status = NshCalendarMapAuthStatus(
        [EKEventStore authorizationStatusForEntityType:EKEntityTypeEvent]
    );
    NSRecursiveLock *lock = NshCalendarLock();
    [lock lock];
    @try {
        if (gNshCalendarStore) {
            NshCalendarSyncStoreResetLocked(gNshCalendarStore, status);
        }
    } @finally {
        [lock unlock];
    }
    return status;
}

int32_t nsh_calendar_request_permission(char **error_out) {
    if (!NshCalendarEnvironmentReady()) return 4;
    int32_t current = nsh_calendar_permission_status();
    if (current == 1 || current == 3) return current;

    dispatch_semaphore_t sem = dispatch_semaphore_create(0);
    __block NSError *authError = nil;
    EKEventStore *store = nil;
    NSRecursiveLock *lock = NshCalendarLock();
    [lock lock];
    @try {
        store = NshCalendarStoreLocked();
    } @finally {
        [lock unlock];
    }

    if (@available(iOS 17.0, macOS 14.0, *)) {
        [store requestFullAccessToEventsWithCompletion:^(BOOL granted, NSError * _Nullable error) {
            (void)granted;
            authError = error;
            dispatch_semaphore_signal(sem);
        }];
    } else {
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
        [store requestAccessToEntityType:EKEntityTypeEvent completion:^(BOOL granted, NSError * _Nullable error) {
            (void)granted;
            authError = error;
            dispatch_semaphore_signal(sem);
        }];
#pragma clang diagnostic pop
    }

    if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 60 * NSEC_PER_SEC)) != 0) {
        NshCalendarSetError(error_out, @"ERR_CALENDAR_TIMEOUT", nil, @"Calendar authorization timed out");
        return -1;
    }
    if (authError) {
        NshCalendarSetError(error_out, @"ERR_CALENDAR_BACKEND", authError, @"Calendar authorization failed");
        return -1;
    }
    int32_t nextStatus = nsh_calendar_permission_status();
    [lock lock];
    @try {
        NshCalendarSyncStoreResetLocked(store, nextStatus);
    } @finally {
        [lock unlock];
    }
    return nextStatus;
}

int32_t nsh_calendar_open_settings(void) {
    if (!NSBundle.mainBundle.bundleIdentifier.length) return 0;
#if TARGET_OS_OSX
    NSURL *url = [NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars"];
    if (!url) return 0;
    __block BOOL opened = NO;
    dispatch_block_t openBlock = ^{
        opened = [[NSWorkspace sharedWorkspace] openURL:url];
    };
    if (NSThread.isMainThread) {
        openBlock();
    } else {
        dispatch_sync(dispatch_get_main_queue(), openBlock);
    }
    return opened ? 1 : 0;
#else
    NSURL *url = [NSURL URLWithString:UIApplicationOpenSettingsURLString];
    if (!url) return 0;
    dispatch_block_t openBlock = ^{
        [UIApplication.sharedApplication openURL:url options:@{} completionHandler:nil];
    };
    if (NSThread.isMainThread) {
        openBlock();
    } else {
        dispatch_async(dispatch_get_main_queue(), openBlock);
    }
    return 1;
#endif
}

static BOOL NshCalendarEnsureReadPermissionLocked(EKEventStore *store, char **errorOut) {
    if (!NshCalendarEnvironmentReady()) {
        NshCalendarSetError(
            errorOut,
            @"ERR_CALENDAR_UNSUPPORTED",
            nil,
            @"Calendar access requires an app bundle with NSCalendarsUsageDescription or NSCalendarsFullAccessUsageDescription"
        );
        return NO;
    }
    int32_t status = NshCalendarMapAuthStatus(
        [EKEventStore authorizationStatusForEntityType:EKEntityTypeEvent]
    );
    NshCalendarSyncStoreResetLocked(store, status);
    if (status == 1) return YES;
    NshCalendarSetError(
        errorOut,
        @"ERR_CALENDAR_PERMISSION_DENIED",
        nil,
        @"Full system calendar access is not granted"
    );
    return NO;
}

static BOOL NshCalendarEnsureWritePermissionLocked(EKEventStore *store, char **errorOut) {
    if (!NshCalendarEnvironmentReady()) {
        NshCalendarSetError(
            errorOut,
            @"ERR_CALENDAR_UNSUPPORTED",
            nil,
            @"Calendar access requires an app bundle with NSCalendarsUsageDescription or NSCalendarsFullAccessUsageDescription"
        );
        return NO;
    }
    int32_t status = NshCalendarMapAuthStatus(
        [EKEventStore authorizationStatusForEntityType:EKEntityTypeEvent]
    );
    NshCalendarSyncStoreResetLocked(store, status);
    if (status == 1 || status == 2) return YES;
    NshCalendarSetError(
        errorOut,
        @"ERR_CALENDAR_PERMISSION_DENIED",
        nil,
        @"System calendar write permission is not granted"
    );
    return NO;
}

char *nsh_calendar_list_calendars(char **error_out) {
    NSRecursiveLock *lock = NshCalendarLock();
    [lock lock];
    @try {
        EKEventStore *store = NshCalendarStoreLocked();
        if (!NshCalendarEnsureReadPermissionLocked(store, error_out)) return NULL;
        EKCalendar *defaultCal = store.defaultCalendarForNewEvents;
        NSArray<EKCalendar *> *cals = [store calendarsForEntityType:EKEntityTypeEvent];
        NSMutableArray *result = [NSMutableArray arrayWithCapacity:cals.count];
        for (EKCalendar *cal in cals) {
            NSMutableDictionary *item = [NSMutableDictionary new];
            item[@"id"] = cal.calendarIdentifier ?: @"";
            item[@"title"] = cal.title ?: @"Calendar";
            if (cal.source.title.length > 0) item[@"accountName"] = cal.source.title;
            item[@"accountType"] = NshCalendarMapSourceType(cal.source.sourceType);
            NSString *hex = NshCalendarHexFromCGColor(cal.CGColor);
            if (hex) item[@"color"] = hex;
            item[@"readOnly"] = @(!cal.allowsContentModifications);
            item[@"isPrimary"] = @(defaultCal != nil && [cal.calendarIdentifier isEqualToString:defaultCal.calendarIdentifier]);
            [result addObject:item];
        }
        return NshCalendarSerializeJson(result, error_out);
    } @finally {
        [lock unlock];
    }
}

char *nsh_calendar_list_events(const char *query_json, char **error_out) {
    NSDictionary *query = NshCalendarParseJsonObject(query_json, error_out);
    if (!query) return NULL;
    double startMs = [query[@"startMs"] doubleValue];
    double endMs = [query[@"endMs"] doubleValue];
    NSDate *startDate = [NSDate dateWithTimeIntervalSince1970:startMs / 1000.0];
    NSDate *endDate = [NSDate dateWithTimeIntervalSince1970:endMs / 1000.0];

    NSRecursiveLock *lock = NshCalendarLock();
    [lock lock];
    @try {
        EKEventStore *store = NshCalendarStoreLocked();
        if (!NshCalendarEnsureReadPermissionLocked(store, error_out)) return NULL;
        id rawCalIds = query[@"calendarIds"];
        NSArray<EKCalendar *> *calendars = nil;
        if ([rawCalIds isKindOfClass:[NSArray class]]) {
            NSArray *calIds = (NSArray *)rawCalIds;
            if (calIds.count == 0) return NshCalendarDupCString(@"[]");
            NSSet *wanted = [NSSet setWithArray:calIds];
            NSMutableArray *filtered = [NSMutableArray new];
            for (EKCalendar *cal in [store calendarsForEntityType:EKEntityTypeEvent]) {
                if ([wanted containsObject:cal.calendarIdentifier]) {
                    [filtered addObject:cal];
                }
            }
            if (filtered.count == 0) return NshCalendarDupCString(@"[]");
            calendars = filtered;
        }

        NSPredicate *predicate = [store predicateForEventsWithStartDate:startDate endDate:endDate calendars:calendars];
        NSArray<EKEvent *> *events = [store eventsMatchingPredicate:predicate];
        NSMutableArray *result = [NSMutableArray arrayWithCapacity:events.count];
        for (EKEvent *ev in events) {
            [result addObject:NshCalendarEventDict(ev)];
        }
        return NshCalendarSerializeJson(result, error_out);
    } @finally {
        [lock unlock];
    }
}

static BOOL NshCalendarApplyFields(EKEvent *ev, NSDictionary *input, EKEventStore *store, char **errorOut) {
    if ([input[@"calendarId"] isKindOfClass:[NSString class]]) {
        NSString *calId = input[@"calendarId"];
        if (calId.length > 0) {
            EKCalendar *target = [store calendarWithIdentifier:calId];
            if (!target) {
                NshCalendarSetError(errorOut, @"ERR_CALENDAR_NOT_FOUND", nil, @"Target system calendar not found");
                return NO;
            }
            if (!target.allowsContentModifications) {
                NshCalendarSetError(errorOut, @"ERR_CALENDAR_READ_ONLY", nil, @"Target system calendar is read-only");
                return NO;
            }
            ev.calendar = target;
        }
    }
    if (!ev.calendar) ev.calendar = store.defaultCalendarForNewEvents;
    if (!ev.calendar) {
        NshCalendarSetError(errorOut, @"ERR_CALENDAR_NOT_FOUND", nil, @"No default system calendar available");
        return NO;
    }
    if (!ev.calendar.allowsContentModifications) {
        NshCalendarSetError(errorOut, @"ERR_CALENDAR_READ_ONLY", nil, @"Calendar is read-only");
        return NO;
    }
    if ([input[@"title"] isKindOfClass:[NSString class]]) ev.title = input[@"title"];
    if ([input[@"description"] isKindOfClass:[NSString class]]) ev.notes = input[@"description"];
    if ([input[@"location"] isKindOfClass:[NSString class]]) ev.location = input[@"location"];
    if ([input[@"allDay"] isKindOfClass:[NSNumber class]]) ev.allDay = [input[@"allDay"] boolValue];
    if ([input[@"startMs"] isKindOfClass:[NSNumber class]]) {
        ev.startDate = [NSDate dateWithTimeIntervalSince1970:[input[@"startMs"] doubleValue] / 1000.0];
    }
    if ([input[@"endMs"] isKindOfClass:[NSNumber class]]) {
        ev.endDate = [NSDate dateWithTimeIntervalSince1970:[input[@"endMs"] doubleValue] / 1000.0];
    }
    if (ev.startDate && ev.endDate && [ev.endDate compare:ev.startDate] == NSOrderedAscending) {
        NshCalendarSetError(errorOut, @"ERR_CALENDAR_INVALID_INPUT", nil, @"Event endMs must be >= startMs");
        return NO;
    }
    if ([input[@"timeZone"] isKindOfClass:[NSString class]]) {
        NSString *tzName = input[@"timeZone"];
        if (tzName.length > 0) {
            NSTimeZone *tz = [NSTimeZone timeZoneWithName:tzName];
            if (!tz) {
                NshCalendarSetError(errorOut, @"ERR_CALENDAR_INVALID_INPUT", nil, @"Unknown IANA time zone identifier");
                return NO;
            }
            ev.timeZone = tz;
        }
    }
    if ([input[@"url"] isKindOfClass:[NSString class]]) {
        NSString *rawUrl = input[@"url"];
        if (rawUrl.length > 0) {
            NSURL *u = [NSURL URLWithString:rawUrl];
            if (!u) {
                NshCalendarSetError(errorOut, @"ERR_CALENDAR_INVALID_INPUT", nil, @"Invalid event URL");
                return NO;
            }
            ev.URL = u;
        } else {
            ev.URL = nil;
        }
    }
    return YES;
}

char *nsh_calendar_create_event(const char *input_json, char **error_out) {
    NSDictionary *input = NshCalendarParseJsonObject(input_json, error_out);
    if (!input) return NULL;
    NSRecursiveLock *lock = NshCalendarLock();
    [lock lock];
    @try {
        EKEventStore *store = NshCalendarStoreLocked();
        if (!NshCalendarEnsureWritePermissionLocked(store, error_out)) return NULL;
        EKEvent *ev = [EKEvent eventWithEventStore:store];
        if (!NshCalendarApplyFields(ev, input, store, error_out)) return NULL;
        NSError *err = nil;
        if (![store saveEvent:ev span:EKSpanThisEvent commit:YES error:&err]) {
            NshCalendarSetError(error_out, @"ERR_CALENDAR_BACKEND", err, @"Failed to save calendar event");
            return NULL;
        }
        return NshCalendarSerializeJson(NshCalendarEventDict(ev), error_out);
    } @finally {
        [lock unlock];
    }
}

char *nsh_calendar_update_event(const char *event_id, const char *patch_json, char **error_out) {
    NSDictionary *patch = NshCalendarParseJsonObject(patch_json, error_out);
    if (!patch) return NULL;
    NSRecursiveLock *lock = NshCalendarLock();
    [lock lock];
    @try {
        EKEventStore *store = NshCalendarStoreLocked();
        if (!NshCalendarEnsureWritePermissionLocked(store, error_out)) return NULL;
        NSString *ident = event_id ? [NSString stringWithUTF8String:event_id] : @"";
        EKEvent *ev = [store eventWithIdentifier:ident];
        if (!ev) {
            NshCalendarSetError(error_out, @"ERR_CALENDAR_NOT_FOUND", nil, @"System calendar event not found");
            return NULL;
        }
        if (ev.calendar && !ev.calendar.allowsContentModifications) {
            NshCalendarSetError(error_out, @"ERR_CALENDAR_READ_ONLY", nil, @"Source calendar is read-only");
            return NULL;
        }
        if (!NshCalendarApplyFields(ev, patch, store, error_out)) return NULL;
        NSError *err = nil;
        if (![store saveEvent:ev span:EKSpanThisEvent commit:YES error:&err]) {
            NshCalendarSetError(error_out, @"ERR_CALENDAR_BACKEND", err, @"Failed to update calendar event");
            return NULL;
        }
        return NshCalendarSerializeJson(NshCalendarEventDict(ev), error_out);
    } @finally {
        [lock unlock];
    }
}

int32_t nsh_calendar_delete_event(const char *event_id, const char *calendar_id, char **error_out) {
    NSRecursiveLock *lock = NshCalendarLock();
    [lock lock];
    @try {
        EKEventStore *store = NshCalendarStoreLocked();
        if (!NshCalendarEnsureWritePermissionLocked(store, error_out)) return 0;
        NSString *ident = event_id ? [NSString stringWithUTF8String:event_id] : @"";
        EKEvent *ev = [store eventWithIdentifier:ident];
        NSString *expectedCal = calendar_id ? [NSString stringWithUTF8String:calendar_id] : @"";
        if (!ev || (expectedCal.length > 0 && ![ev.calendar.calendarIdentifier isEqualToString:expectedCal])) {
            NshCalendarSetError(error_out, @"ERR_CALENDAR_NOT_FOUND", nil, @"System calendar event not found");
            return 0;
        }
        if (ev.calendar && !ev.calendar.allowsContentModifications) {
            NshCalendarSetError(error_out, @"ERR_CALENDAR_READ_ONLY", nil, @"Calendar is read-only");
            return 0;
        }
        NSError *err = nil;
        if (![store removeEvent:ev span:EKSpanThisEvent commit:YES error:&err]) {
            NshCalendarSetError(error_out, @"ERR_CALENDAR_BACKEND", err, @"Failed to delete calendar event");
            return 0;
        }
        return 1;
    } @finally {
        [lock unlock];
    }
}
