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

// EventKit caps predicateForEventsWithStartDate:endDate:calendars: at 4 years.
// Chunk queries into 3-year slices (safely below 4 years even across leap years).
static const double kNshCalendarMaxChunkSeconds = 3.0 * 365.0 * 86400.0;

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

// Always produce a CFBoolean-backed NSNumber so NSJSONSerialization emits JSON
// `true`/`false` instead of `1`/`0` (C logical expressions like `!x` or `a && b`
// have type `int` and would otherwise box via `numberWithInt:`).
static NSNumber *NshCalendarJsonBool(BOOL value) {
    return value ? @YES : @NO;
}

static BOOL NshCalendarInfoStringPresent(NSDictionary *info, NSString *key) {
    id val = info[key];
    return [val isKindOfClass:[NSString class]] && [(NSString *)val length] > 0;
}

static BOOL NshCalendarHasFullAccessUsageDescription(void) {
    NSDictionary *info = NSBundle.mainBundle.infoDictionary;
    if (!info) return NO;
    BOOL hasFull = NshCalendarInfoStringPresent(info, @"NSCalendarsFullAccessUsageDescription");
    BOOL hasLegacy = NshCalendarInfoStringPresent(info, @"NSCalendarsUsageDescription");
    if (@available(iOS 17.0, macOS 14.0, *)) {
        return hasFull;
    }
    return hasLegacy || hasFull;
}

static BOOL NshCalendarHasWriteUsageDescription(void) {
    NSDictionary *info = NSBundle.mainBundle.infoDictionary;
    if (!info) return NO;
    BOOL hasFull = NshCalendarInfoStringPresent(info, @"NSCalendarsFullAccessUsageDescription");
    BOOL hasWriteOnly = NshCalendarInfoStringPresent(info, @"NSCalendarsWriteOnlyAccessUsageDescription");
    BOOL hasLegacy = NshCalendarInfoStringPresent(info, @"NSCalendarsUsageDescription");
    if (@available(iOS 17.0, macOS 14.0, *)) {
        return hasFull || hasWriteOnly;
    }
    return hasLegacy || hasFull;
}

static BOOL NshCalendarHasBundleId(void) {
    return NSBundle.mainBundle.bundleIdentifier.length > 0;
}

static BOOL NshCalendarEnvironmentReadyForFullAccess(void) {
    return NshCalendarHasBundleId() && NshCalendarHasFullAccessUsageDescription();
}

static BOOL NshCalendarEnvironmentReadyForWrite(void) {
    return NshCalendarHasBundleId() && NshCalendarHasWriteUsageDescription();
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

static BOOL NshCalendarOverlapsQuery(int64_t evStart, int64_t evEnd, int64_t queryStart, int64_t queryEnd) {
    if (evStart == evEnd) {
        return evStart >= queryStart && evStart <= queryEnd;
    }
    if (queryStart == queryEnd) {
        return evStart <= queryStart && evEnd >= queryStart;
    }
    return evEnd > queryStart && evStart < queryEnd;
}

static NSDictionary *NshCalendarCalendarDict(
    NSString *ident,
    NSString *title,
    NSString *accountName,
    NSString *accountType,
    NSString *colorHex,
    BOOL readOnly,
    BOOL isPrimary
) {
    NSMutableDictionary *item = [NSMutableDictionary new];
    item[@"id"] = ident ?: @"";
    item[@"title"] = title ?: @"Calendar";
    if (accountName.length > 0) item[@"accountName"] = accountName;
    if (accountType.length > 0) item[@"accountType"] = accountType;
    if (colorHex.length > 0) item[@"color"] = colorHex;
    item[@"readOnly"] = NshCalendarJsonBool(readOnly);
    item[@"isPrimary"] = NshCalendarJsonBool(isPrimary);
    return item;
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
    dict[@"allDay"] = NshCalendarJsonBool(ev.allDay);
    dict[@"recurring"] = NshCalendarJsonBool(ev.hasRecurrenceRules || ev.isDetached);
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

// Exposes real Foundation NSJSONSerialization output for Rust unit tests so JSON
// boolean encoding (`true`/`false` vs `1`/`0`) is verified directly against Clang+Foundation.
char *nsh_calendar_serialize_sample_calendars_json(char **error_out) {
    NSArray *sample = @[
        NshCalendarCalendarDict(@"cal-1", @"Personal", @"iCloud", @"caldav", @"#2563EB", NO, YES),
        NshCalendarCalendarDict(@"cal-2", @"Holidays", @"Subscribed", @"subscribed", @"#DC2626", YES, NO),
    ];
    return NshCalendarSerializeJson(sample, error_out);
}

int32_t nsh_calendar_permission_status(void) {
    if (!NshCalendarEnvironmentReadyForWrite()) return 4;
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
    if (!NshCalendarEnvironmentReadyForFullAccess()) return 4;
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
    if (!NshCalendarHasBundleId()) return 0;
#if TARGET_OS_OSX
    NSURL *url = [NSURL URLWithString:@"x-apple.systempreferences:com.apple.preference.security?Privacy_Calendars"];
    if (!url) return 0;
    if (NSThread.isMainThread) {
        return [[NSWorkspace sharedWorkspace] openURL:url] ? 1 : 0;
    }
    if (@available(macOS 10.15, *)) {
        dispatch_semaphore_t sem = dispatch_semaphore_create(0);
        __block BOOL opened = NO;
        NSWorkspaceOpenConfiguration *config = [NSWorkspaceOpenConfiguration configuration];
        [[NSWorkspace sharedWorkspace] openURL:url configuration:config completionHandler:^(NSRunningApplication * _Nullable app, NSError * _Nullable error) {
            opened = (app != nil && error == nil);
            dispatch_semaphore_signal(sem);
        }];
        if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) != 0) {
            return 0;
        }
        return opened ? 1 : 0;
    }
    return [[NSWorkspace sharedWorkspace] openURL:url] ? 1 : 0;
#else
    NSURL *url = [NSURL URLWithString:UIApplicationOpenSettingsURLString];
    if (!url) return 0;
    if (NSThread.isMainThread) {
        [UIApplication.sharedApplication openURL:url options:@{} completionHandler:nil];
        return 1;
    }
    dispatch_semaphore_t sem = dispatch_semaphore_create(0);
    __block BOOL opened = NO;
    dispatch_async(dispatch_get_main_queue(), ^{
        [UIApplication.sharedApplication openURL:url options:@{} completionHandler:^(BOOL success) {
            opened = success;
            dispatch_semaphore_signal(sem);
        }];
    });
    if (dispatch_semaphore_wait(sem, dispatch_time(DISPATCH_TIME_NOW, 5 * NSEC_PER_SEC)) != 0) {
        return 0;
    }
    return opened ? 1 : 0;
#endif
}

static BOOL NshCalendarEnsureFullAccessLocked(EKEventStore *store, char **errorOut) {
    if (!NshCalendarEnvironmentReadyForFullAccess()) {
        NshCalendarSetError(
            errorOut,
            @"ERR_CALENDAR_UNSUPPORTED",
            nil,
            @"Full calendar access requires an app bundle with NSCalendarsFullAccessUsageDescription (or NSCalendarsUsageDescription prior to iOS 17 / macOS 14)"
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

static int32_t NshCalendarEnsureCreatePermissionLocked(EKEventStore *store, char **errorOut) {
    if (!NshCalendarEnvironmentReadyForWrite()) {
        NshCalendarSetError(
            errorOut,
            @"ERR_CALENDAR_UNSUPPORTED",
            nil,
            @"Calendar access requires an app bundle with calendar usage descriptions in Info.plist"
        );
        return -1;
    }
    int32_t status = NshCalendarMapAuthStatus(
        [EKEventStore authorizationStatusForEntityType:EKEntityTypeEvent]
    );
    NshCalendarSyncStoreResetLocked(store, status);
    if (status == 1 || status == 2) return status;
    NshCalendarSetError(
        errorOut,
        @"ERR_CALENDAR_PERMISSION_DENIED",
        nil,
        @"System calendar write permission is not granted"
    );
    return -1;
}

char *nsh_calendar_list_calendars(char **error_out) {
    NSRecursiveLock *lock = NshCalendarLock();
    [lock lock];
    @try {
        EKEventStore *store = NshCalendarStoreLocked();
        if (!NshCalendarEnsureFullAccessLocked(store, error_out)) return NULL;
        EKCalendar *defaultCal = store.defaultCalendarForNewEvents;
        NSArray<EKCalendar *> *cals = [store calendarsForEntityType:EKEntityTypeEvent];
        NSMutableArray *result = [NSMutableArray arrayWithCapacity:cals.count];
        for (EKCalendar *cal in cals) {
            BOOL readOnly = !cal.allowsContentModifications;
            BOOL isPrimary = defaultCal != nil
                && [cal.calendarIdentifier isEqualToString:defaultCal.calendarIdentifier];
            [result addObject:NshCalendarCalendarDict(
                cal.calendarIdentifier,
                cal.title,
                cal.source.title,
                NshCalendarMapSourceType(cal.source.sourceType),
                NshCalendarHexFromCGColor(cal.CGColor),
                readOnly,
                isPrimary
            )];
        }
        return NshCalendarSerializeJson(result, error_out);
    } @finally {
        [lock unlock];
    }
}

char *nsh_calendar_list_events(const char *query_json, char **error_out) {
    NSDictionary *query = NshCalendarParseJsonObject(query_json, error_out);
    if (!query) return NULL;
    int64_t startMs = [query[@"startMs"] longLongValue];
    int64_t endMs = [query[@"endMs"] longLongValue];
    double startSec = (double)startMs / 1000.0;
    double endSec = (double)endMs / 1000.0;
    // Pad point-in-time predicates slightly so EventKit includes boundary & zero-duration events;
    // exact overlap filtering runs below.
    double predicateEndSec = (endMs == startMs) ? (endSec + 1.0) : endSec;

    NSRecursiveLock *lock = NshCalendarLock();
    [lock lock];
    @try {
        EKEventStore *store = NshCalendarStoreLocked();
        if (!NshCalendarEnsureFullAccessLocked(store, error_out)) return NULL;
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

        NSMutableArray<NSDictionary *> *result = [NSMutableArray new];
        NSMutableSet<NSString *> *seen = [NSMutableSet new];
        double cursor = startSec;
        while (cursor < predicateEndSec) {
            double chunkEnd = cursor + kNshCalendarMaxChunkSeconds;
            if (chunkEnd > predicateEndSec) chunkEnd = predicateEndSec;
            NSDate *chunkStartDate = [NSDate dateWithTimeIntervalSince1970:cursor];
            NSDate *chunkEndDate = [NSDate dateWithTimeIntervalSince1970:chunkEnd];
            NSPredicate *predicate = [store predicateForEventsWithStartDate:chunkStartDate
                                                                    endDate:chunkEndDate
                                                                  calendars:calendars];
            NSArray<EKEvent *> *events = [store eventsMatchingPredicate:predicate];
            for (EKEvent *ev in events) {
                int64_t evStart = (int64_t)llround(ev.startDate.timeIntervalSince1970 * 1000.0);
                int64_t evEnd = (int64_t)llround(ev.endDate.timeIntervalSince1970 * 1000.0);
                if (!NshCalendarOverlapsQuery(evStart, evEnd, startMs, endMs)) {
                    continue;
                }
                int64_t occMs = ev.occurrenceDate
                    ? (int64_t)llround(ev.occurrenceDate.timeIntervalSince1970 * 1000.0)
                    : evStart;
                NSString *dedupKey = [NSString stringWithFormat:@"%@|%lld|%lld",
                    ev.eventIdentifier ?: @"", occMs, evStart];
                if ([seen containsObject:dedupKey]) continue;
                [seen addObject:dedupKey];
                [result addObject:NshCalendarEventDict(ev)];
            }
            if (chunkEnd <= cursor) break;
            cursor = chunkEnd;
        }

        [result sortUsingComparator:^NSComparisonResult(NSDictionary *a, NSDictionary *b) {
            int64_t sa = [a[@"startMs"] longLongValue];
            int64_t sb = [b[@"startMs"] longLongValue];
            if (sa < sb) return NSOrderedAscending;
            if (sa > sb) return NSOrderedDescending;
            NSString *ia = a[@"id"] ?: @"";
            NSString *ib = b[@"id"] ?: @"";
            return [ia compare:ib];
        }];
        return NshCalendarSerializeJson(result, error_out);
    } @finally {
        [lock unlock];
    }
}

static BOOL NshCalendarApplyFields(
    EKEvent *ev,
    NSDictionary *input,
    EKEventStore *store,
    int32_t permStatus,
    char **errorOut
) {
    if ([input[@"calendarId"] isKindOfClass:[NSString class]]) {
        NSString *calId = input[@"calendarId"];
        if (calId.length > 0) {
            EKCalendar *target = [store calendarWithIdentifier:calId];
            if (!target) {
                if (permStatus == 2) {
                    NshCalendarSetError(
                        errorOut,
                        @"ERR_CALENDAR_PERMISSION_DENIED",
                        nil,
                        @"Selecting a specific calendar requires full calendar access"
                    );
                } else {
                    NshCalendarSetError(
                        errorOut,
                        @"ERR_CALENDAR_NOT_FOUND",
                        nil,
                        @"Target system calendar not found"
                    );
                }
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
        int32_t permStatus = NshCalendarEnsureCreatePermissionLocked(store, error_out);
        if (permStatus < 0) return NULL;
        EKEvent *ev = [EKEvent eventWithEventStore:store];
        if (!NshCalendarApplyFields(ev, input, store, permStatus, error_out)) return NULL;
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
        if (!NshCalendarEnsureFullAccessLocked(store, error_out)) return NULL;
        NSString *ident = event_id ? [NSString stringWithUTF8String:event_id] : @"";
        EKEvent *ev = [store eventWithIdentifier:ident];
        if (!ev) {
            NshCalendarSetError(error_out, @"ERR_CALENDAR_NOT_FOUND", nil, @"System calendar event not found");
            return NULL;
        }
        if (ev.hasRecurrenceRules || ev.isDetached) {
            NshCalendarSetError(
                error_out,
                @"ERR_CALENDAR_UNSUPPORTED",
                nil,
                @"Updating recurring events is not supported yet (occurrence scope selection is required)"
            );
            return NULL;
        }
        if (ev.calendar && !ev.calendar.allowsContentModifications) {
            NshCalendarSetError(error_out, @"ERR_CALENDAR_READ_ONLY", nil, @"Source calendar is read-only");
            return NULL;
        }
        if (!NshCalendarApplyFields(ev, patch, store, 1, error_out)) return NULL;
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
        if (!NshCalendarEnsureFullAccessLocked(store, error_out)) return 0;
        NSString *ident = event_id ? [NSString stringWithUTF8String:event_id] : @"";
        EKEvent *ev = [store eventWithIdentifier:ident];
        NSString *expectedCal = calendar_id ? [NSString stringWithUTF8String:calendar_id] : @"";
        if (!ev || (expectedCal.length > 0 && ![ev.calendar.calendarIdentifier isEqualToString:expectedCal])) {
            NshCalendarSetError(error_out, @"ERR_CALENDAR_NOT_FOUND", nil, @"System calendar event not found");
            return 0;
        }
        if (ev.hasRecurrenceRules || ev.isDetached) {
            NshCalendarSetError(
                error_out,
                @"ERR_CALENDAR_UNSUPPORTED",
                nil,
                @"Deleting recurring events is not supported yet (occurrence scope selection is required)"
            );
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
