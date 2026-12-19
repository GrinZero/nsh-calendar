package dev.nsh.calendar;

import android.Manifest;
import android.content.ContentResolver;
import android.content.ContentUris;
import android.content.ContentValues;
import android.content.Context;
import android.content.Intent;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.net.Uri;
import android.os.Build;
import android.provider.CalendarContract;
import android.provider.Settings;
import java.util.Calendar;
import java.util.HashSet;
import java.util.Set;
import java.util.TimeZone;
import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

/**
 * Generic Android CalendarContract bridge for the {@code nsh-calendar} crate.
 *
 * <p>Runtime permission prompts are coordinated by {@code nsh-platform-android}'s
 * {@code nsh::permissions} module; this bridge receives the application {@link Context}
 * directly from Rust via {@code ndk-context} and performs {@link CalendarContract} I/O.
 */
public final class CalendarBridge {
    private static final long MILLIS_PER_DAY = 86_400_000L;

    private CalendarBridge() {}

    private static Context requireAppContext(Context context) {
        if (context == null) {
            throw new IllegalStateException("ERR_CALENDAR_UNSUPPORTED: Android Context is unavailable");
        }
        Context app = context.getApplicationContext();
        return app != null ? app : context;
    }

    private static boolean hasRead(Context app) {
        return Build.VERSION.SDK_INT < 23
                || app.checkSelfPermission(Manifest.permission.READ_CALENDAR)
                        == PackageManager.PERMISSION_GRANTED;
    }

    private static boolean hasWrite(Context app) {
        return Build.VERSION.SDK_INT < 23
                || app.checkSelfPermission(Manifest.permission.WRITE_CALENDAR)
                        == PackageManager.PERMISSION_GRANTED;
    }

    private static ContentResolver requireReadResolver(Context context) {
        Context app = requireAppContext(context);
        if (!hasRead(app)) {
            throw new IllegalStateException(
                    "ERR_CALENDAR_PERMISSION_DENIED: READ_CALENDAR permission is not granted");
        }
        return app.getContentResolver();
    }

    private static ContentResolver requireWriteResolver(Context context) {
        Context app = requireAppContext(context);
        if (!hasWrite(app)) {
            throw new IllegalStateException(
                    "ERR_CALENDAR_PERMISSION_DENIED: WRITE_CALENDAR permission is not granted");
        }
        return app.getContentResolver();
    }

    public static boolean openSettings(Context context) {
        if (context == null) return false;
        Context app = context.getApplicationContext();
        if (app == null) app = context;
        Intent intent = new Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS);
        intent.setData(Uri.fromParts("package", app.getPackageName(), null));
        intent.addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        try {
            app.startActivity(intent);
            return true;
        } catch (RuntimeException error) {
            return false;
        }
    }

    private static String colorHex(int color) {
        return String.format("#%06X", (0xFFFFFF & color));
    }

    public static String listCalendarsJson(Context context) {
        Context app = requireAppContext(context);
        ContentResolver resolver = requireReadResolver(app);
        String[] projection = new String[] {
            CalendarContract.Calendars._ID,
            CalendarContract.Calendars.CALENDAR_DISPLAY_NAME,
            CalendarContract.Calendars.ACCOUNT_NAME,
            CalendarContract.Calendars.ACCOUNT_TYPE,
            CalendarContract.Calendars.CALENDAR_COLOR,
            CalendarContract.Calendars.CALENDAR_ACCESS_LEVEL,
            CalendarContract.Calendars.IS_PRIMARY
        };
        JSONArray out = new JSONArray();
        try (Cursor cursor = resolver.query(
                CalendarContract.Calendars.CONTENT_URI,
                projection,
                CalendarContract.Calendars.VISIBLE + " = 1",
                null,
                CalendarContract.Calendars.IS_PRIMARY + " DESC")) {
            if (cursor == null) return "[]";
            boolean canWriteHost = hasWrite(app);
            while (cursor.moveToNext()) {
                JSONObject item = new JSONObject();
                item.put("id", String.valueOf(cursor.getLong(0)));
                String title = cursor.getString(1);
                item.put("title", title != null && !title.isEmpty() ? title : "Calendar");
                if (!cursor.isNull(2)) item.put("accountName", cursor.getString(2));
                if (!cursor.isNull(3)) item.put("accountType", cursor.getString(3));
                if (!cursor.isNull(4)) item.put("color", colorHex(cursor.getInt(4)));
                int access = cursor.getInt(5);
                item.put("readOnly", !canWriteHost || access < CalendarContract.Calendars.CAL_ACCESS_CONTRIBUTOR);
                item.put("isPrimary", !cursor.isNull(6) && cursor.getInt(6) != 0);
                out.put(item);
            }
        } catch (JSONException err) {
            throw new IllegalStateException("ERR_CALENDAR_BACKEND: " + err.getMessage(), err);
        }
        return out.toString();
    }

    private static long allDayLocalToUtcMidnight(long localMs, boolean isExclusiveEnd, long floorUtcMs) {
        Calendar local = Calendar.getInstance(TimeZone.getDefault());
        local.setTimeInMillis(localMs);
        int year = local.get(Calendar.YEAR);
        int month = local.get(Calendar.MONTH);
        int day = local.get(Calendar.DAY_OF_MONTH);
        int extraDay = (isExclusiveEnd
                        && (local.get(Calendar.HOUR_OF_DAY) > 0
                                || local.get(Calendar.MINUTE) > 0
                                || local.get(Calendar.SECOND) > 0
                                || local.get(Calendar.MILLISECOND) > 0))
                ? 1
                : 0;
        Calendar utc = Calendar.getInstance(TimeZone.getTimeZone("UTC"));
        utc.clear();
        utc.set(year, month, day + extraDay, 0, 0, 0);
        return Math.max(floorUtcMs, utc.getTimeInMillis());
    }

    private static long allDayUtcToLocalMidnight(long utcMs) {
        Calendar utc = Calendar.getInstance(TimeZone.getTimeZone("UTC"));
        utc.setTimeInMillis(utcMs);
        Calendar local = Calendar.getInstance(TimeZone.getDefault());
        local.clear();
        local.set(
                utc.get(Calendar.YEAR),
                utc.get(Calendar.MONTH),
                utc.get(Calendar.DAY_OF_MONTH),
                0,
                0,
                0);
        return local.getTimeInMillis();
    }

    public static String listEventsJson(Context context, String queryJson) {
        ContentResolver resolver = requireReadResolver(context);
        try {
            JSONObject query = new JSONObject(queryJson);
            long startMs = query.getLong("startMs");
            long endMs = query.getLong("endMs");
            Set<String> filterIds = new HashSet<>();
            boolean hasFilter = query.has("calendarIds") && !query.isNull("calendarIds");
            if (hasFilter) {
                JSONArray rawIds = query.getJSONArray("calendarIds");
                for (int i = 0; i < rawIds.length(); i++) {
                    String id = rawIds.optString(i, "");
                    if (!id.isEmpty()) filterIds.add(id);
                }
                if (filterIds.isEmpty()) return "[]";
            }
            Uri.Builder builder = CalendarContract.Instances.CONTENT_URI.buildUpon();
            long queryStart = startMs > Long.MIN_VALUE + MILLIS_PER_DAY ? startMs - MILLIS_PER_DAY : startMs;
            long queryEnd = endMs < Long.MAX_VALUE - MILLIS_PER_DAY ? endMs + MILLIS_PER_DAY : endMs;
            ContentUris.appendId(builder, queryStart);
            ContentUris.appendId(builder, queryEnd);
            String[] projection = new String[] {
                CalendarContract.Instances.EVENT_ID,
                CalendarContract.Instances.CALENDAR_ID,
                CalendarContract.Instances.TITLE,
                CalendarContract.Instances.DESCRIPTION,
                CalendarContract.Instances.EVENT_LOCATION,
                CalendarContract.Instances.BEGIN,
                CalendarContract.Instances.END,
                CalendarContract.Instances.ALL_DAY,
                CalendarContract.Instances.EVENT_TIMEZONE,
                CalendarContract.Instances.STATUS,
                CalendarContract.Instances.ORGANIZER
            };
            JSONArray out = new JSONArray();
            try (Cursor cursor = resolver.query(
                    builder.build(),
                    projection,
                    CalendarContract.Instances.VISIBLE + " = 1",
                    null,
                    CalendarContract.Instances.BEGIN + " ASC")) {
                if (cursor == null) return "[]";
                while (cursor.moveToNext()) {
                    String calId = String.valueOf(cursor.getLong(1));
                    if (hasFilter && !filterIds.contains(calId)) continue;
                    boolean allDay = cursor.getInt(7) != 0;
                    long rawBegin = cursor.getLong(5);
                    long rawEnd = cursor.getLong(6);
                    long begin = allDay ? allDayUtcToLocalMidnight(rawBegin) : rawBegin;
                    long end = allDay
                            ? allDayUtcToLocalMidnight(Math.max(rawEnd, rawBegin + MILLIS_PER_DAY))
                            : rawEnd;
                    if (end <= startMs || begin >= endMs) continue;
                    JSONObject item = new JSONObject();
                    item.put("id", String.valueOf(cursor.getLong(0)));
                    item.put("calendarId", calId);
                    String title = cursor.getString(2);
                    item.put("title", title != null ? title : "");
                    if (!cursor.isNull(3) && !cursor.getString(3).isEmpty()) {
                        item.put("description", cursor.getString(3));
                    }
                    if (!cursor.isNull(4) && !cursor.getString(4).isEmpty()) {
                        item.put("location", cursor.getString(4));
                    }
                    item.put("startMs", begin);
                    item.put("endMs", end);
                    item.put("occurrenceStartMs", begin);
                    item.put("allDay", allDay);
                    if (!cursor.isNull(8) && !cursor.getString(8).isEmpty()) {
                        item.put("timeZone", cursor.getString(8));
                    }
                    int status = cursor.isNull(9) ? CalendarContract.Events.STATUS_CONFIRMED : cursor.getInt(9);
                    item.put(
                            "status",
                            status == CalendarContract.Events.STATUS_TENTATIVE
                                    ? "tentative"
                                    : status == CalendarContract.Events.STATUS_CANCELED ? "cancelled" : "confirmed");
                    if (!cursor.isNull(10) && !cursor.getString(10).isEmpty()) {
                        item.put("organizer", cursor.getString(10));
                    }
                    out.put(item);
                }
            }
            return out.toString();
        } catch (JSONException err) {
            throw new IllegalStateException("ERR_CALENDAR_INVALID_INPUT: " + err.getMessage(), err);
        }
    }

    private static void verifyCalendarWritable(ContentResolver resolver, long calId) {
        Uri uri = ContentUris.withAppendedId(CalendarContract.Calendars.CONTENT_URI, calId);
        try (Cursor cursor = resolver.query(
                uri,
                new String[] {CalendarContract.Calendars.CALENDAR_ACCESS_LEVEL},
                null,
                null,
                null)) {
            if (cursor == null || !cursor.moveToFirst()) {
                throw new IllegalStateException("ERR_CALENDAR_NOT_FOUND: Target system calendar not found");
            }
            int access = cursor.getInt(0);
            if (access < CalendarContract.Calendars.CAL_ACCESS_CONTRIBUTOR) {
                throw new IllegalStateException("ERR_CALENDAR_READ_ONLY: Target system calendar is read-only");
            }
        }
    }

    private static long resolveTargetCalendarId(ContentResolver resolver, String requested) {
        if (requested != null && !requested.trim().isEmpty()) {
            long id;
            try {
                id = Long.parseLong(requested.trim());
            } catch (NumberFormatException err) {
                throw new IllegalStateException("ERR_CALENDAR_INVALID_INPUT: Invalid calendarId", err);
            }
            verifyCalendarWritable(resolver, id);
            return id;
        }
        try (Cursor cursor = resolver.query(
                CalendarContract.Calendars.CONTENT_URI,
                new String[] {
                    CalendarContract.Calendars._ID,
                    CalendarContract.Calendars.CALENDAR_ACCESS_LEVEL,
                    CalendarContract.Calendars.IS_PRIMARY
                },
                CalendarContract.Calendars.CALENDAR_ACCESS_LEVEL + " >= ?",
                new String[] {String.valueOf(CalendarContract.Calendars.CAL_ACCESS_CONTRIBUTOR)},
                CalendarContract.Calendars.IS_PRIMARY + " DESC")) {
            if (cursor != null && cursor.moveToFirst()) {
                return cursor.getLong(0);
            }
        }
        throw new IllegalStateException("ERR_CALENDAR_NOT_FOUND: No writable system calendar available");
    }

    private static String readSingleEventJson(ContentResolver resolver, long eventId) throws JSONException {
        Uri uri = ContentUris.withAppendedId(CalendarContract.Events.CONTENT_URI, eventId);
        String[] projection = new String[] {
            CalendarContract.Events._ID,
            CalendarContract.Events.CALENDAR_ID,
            CalendarContract.Events.TITLE,
            CalendarContract.Events.DESCRIPTION,
            CalendarContract.Events.EVENT_LOCATION,
            CalendarContract.Events.DTSTART,
            CalendarContract.Events.DTEND,
            CalendarContract.Events.ALL_DAY,
            CalendarContract.Events.EVENT_TIMEZONE,
            CalendarContract.Events.STATUS
        };
        try (Cursor cursor = resolver.query(uri, projection, null, null, null)) {
            if (cursor == null || !cursor.moveToFirst()) {
                throw new IllegalStateException("ERR_CALENDAR_NOT_FOUND: System calendar event not found");
            }
            JSONObject item = new JSONObject();
            item.put("id", String.valueOf(cursor.getLong(0)));
            item.put("calendarId", String.valueOf(cursor.getLong(1)));
            item.put("title", cursor.isNull(2) ? "" : cursor.getString(2));
            if (!cursor.isNull(3) && !cursor.getString(3).isEmpty()) {
                item.put("description", cursor.getString(3));
            }
            if (!cursor.isNull(4) && !cursor.getString(4).isEmpty()) {
                item.put("location", cursor.getString(4));
            }
            boolean allDay = cursor.getInt(7) != 0;
            long rawStart = cursor.getLong(5);
            long rawEnd = cursor.getLong(6);
            item.put("startMs", allDay ? allDayUtcToLocalMidnight(rawStart) : rawStart);
            item.put(
                    "endMs",
                    allDay ? allDayUtcToLocalMidnight(Math.max(rawEnd, rawStart + MILLIS_PER_DAY)) : rawEnd);
            item.put("allDay", allDay);
            if (!cursor.isNull(8) && !cursor.getString(8).isEmpty()) {
                item.put("timeZone", cursor.getString(8));
            }
            int status = cursor.isNull(9) ? CalendarContract.Events.STATUS_CONFIRMED : cursor.getInt(9);
            item.put(
                    "status",
                    status == CalendarContract.Events.STATUS_TENTATIVE
                            ? "tentative"
                            : status == CalendarContract.Events.STATUS_CANCELED ? "cancelled" : "confirmed");
            return item.toString();
        }
    }

    public static String createEventJson(Context context, String inputJson) {
        ContentResolver resolver = requireWriteResolver(context);
        try {
            JSONObject input = new JSONObject(inputJson);
            String requestedCal = input.isNull("calendarId") ? "" : input.optString("calendarId", "");
            long calId = resolveTargetCalendarId(resolver, requestedCal);
            ContentValues values = new ContentValues();
            values.put(CalendarContract.Events.CALENDAR_ID, calId);
            values.put(CalendarContract.Events.TITLE, input.getString("title"));
            if (input.has("description") && !input.isNull("description")) {
                values.put(CalendarContract.Events.DESCRIPTION, input.optString("description", ""));
            }
            if (input.has("location") && !input.isNull("location")) {
                values.put(CalendarContract.Events.EVENT_LOCATION, input.optString("location", ""));
            }
            boolean allDay = input.optBoolean("allDay", false);
            long rawStart = input.getLong("startMs");
            long rawEnd = input.getLong("endMs");
            if (allDay) {
                long utcStart = allDayLocalToUtcMidnight(rawStart, false, Long.MIN_VALUE);
                long utcEnd = allDayLocalToUtcMidnight(rawEnd, true, utcStart + MILLIS_PER_DAY);
                values.put(CalendarContract.Events.DTSTART, utcStart);
                values.put(CalendarContract.Events.DTEND, utcEnd);
                values.put(CalendarContract.Events.ALL_DAY, 1);
                values.put(CalendarContract.Events.EVENT_TIMEZONE, "UTC");
            } else {
                values.put(CalendarContract.Events.DTSTART, rawStart);
                values.put(CalendarContract.Events.DTEND, rawEnd);
                values.put(CalendarContract.Events.ALL_DAY, 0);
                String tz = input.isNull("timeZone")
                        ? TimeZone.getDefault().getID()
                        : input.optString("timeZone", TimeZone.getDefault().getID());
                values.put(CalendarContract.Events.EVENT_TIMEZONE, tz.isEmpty() ? TimeZone.getDefault().getID() : tz);
            }
            Uri inserted = resolver.insert(CalendarContract.Events.CONTENT_URI, values);
            if (inserted == null) {
                throw new IllegalStateException("ERR_CALENDAR_BACKEND: Insert returned null URI");
            }
            return readSingleEventJson(resolver, ContentUris.parseId(inserted));
        } catch (JSONException err) {
            throw new IllegalStateException("ERR_CALENDAR_INVALID_INPUT: " + err.getMessage(), err);
        }
    }

    public static String updateEventJson(Context context, String eventId, String patchJson) {
        ContentResolver resolver = requireWriteResolver(context);
        try {
            long id;
            try {
                id = Long.parseLong(eventId.trim());
            } catch (NumberFormatException err) {
                throw new IllegalStateException("ERR_CALENDAR_INVALID_INPUT: Invalid eventId", err);
            }
            Uri uri = ContentUris.withAppendedId(CalendarContract.Events.CONTENT_URI, id);

            long existingCalId;
            boolean existingAllDay;
            long existingStart;
            long existingEnd;
            try (Cursor existing = resolver.query(
                    uri,
                    new String[] {
                        CalendarContract.Events.CALENDAR_ID,
                        CalendarContract.Events.ALL_DAY,
                        CalendarContract.Events.DTSTART,
                        CalendarContract.Events.DTEND
                    },
                    null,
                    null,
                    null)) {
                if (existing == null || !existing.moveToFirst()) {
                    throw new IllegalStateException("ERR_CALENDAR_NOT_FOUND: System calendar event not found");
                }
                existingCalId = existing.getLong(0);
                existingAllDay = existing.getInt(1) != 0;
                existingStart = existing.getLong(2);
                existingEnd = existing.getLong(3);
            }
            verifyCalendarWritable(resolver, existingCalId);

            JSONObject patch = new JSONObject(patchJson);
            ContentValues values = new ContentValues();
            if (patch.has("calendarId") && !patch.isNull("calendarId") && !patch.optString("calendarId", "").trim().isEmpty()) {
                long newCalId;
                try {
                    newCalId = Long.parseLong(patch.getString("calendarId").trim());
                } catch (NumberFormatException err) {
                    throw new IllegalStateException("ERR_CALENDAR_INVALID_INPUT: Invalid calendarId", err);
                }
                verifyCalendarWritable(resolver, newCalId);
                values.put(CalendarContract.Events.CALENDAR_ID, newCalId);
            }
            if (patch.has("title") && !patch.isNull("title")) {
                values.put(CalendarContract.Events.TITLE, patch.getString("title"));
            }
            if (patch.has("description") && !patch.isNull("description")) {
                values.put(CalendarContract.Events.DESCRIPTION, patch.getString("description"));
            }
            if (patch.has("location") && !patch.isNull("location")) {
                values.put(CalendarContract.Events.EVENT_LOCATION, patch.getString("location"));
            }
            boolean hasAllDay = patch.has("allDay") && !patch.isNull("allDay");
            boolean allDay = hasAllDay ? patch.getBoolean("allDay") : existingAllDay;
            if (hasAllDay) values.put(CalendarContract.Events.ALL_DAY, allDay ? 1 : 0);

            long nextStart = existingAllDay ? allDayUtcToLocalMidnight(existingStart) : existingStart;
            long nextEnd = existingAllDay
                    ? allDayUtcToLocalMidnight(Math.max(existingEnd, existingStart + MILLIS_PER_DAY))
                    : existingEnd;
            boolean hasStart = patch.has("startMs") && !patch.isNull("startMs");
            boolean hasEnd = patch.has("endMs") && !patch.isNull("endMs");
            if (hasStart) nextStart = patch.getLong("startMs");
            if (hasEnd) nextEnd = patch.getLong("endMs");
            if (nextEnd < nextStart) {
                throw new IllegalStateException("ERR_CALENDAR_INVALID_INPUT: endMs must be >= startMs");
            }
            if (hasStart || hasAllDay) {
                values.put(
                        CalendarContract.Events.DTSTART,
                        allDay ? allDayLocalToUtcMidnight(nextStart, false, Long.MIN_VALUE) : nextStart);
            }
            if (hasEnd || hasAllDay) {
                long floorUtc = values.containsKey(CalendarContract.Events.DTSTART)
                        ? values.getAsLong(CalendarContract.Events.DTSTART) + MILLIS_PER_DAY
                        : existingStart + MILLIS_PER_DAY;
                values.put(
                        CalendarContract.Events.DTEND,
                        allDay ? allDayLocalToUtcMidnight(nextEnd, true, floorUtc) : nextEnd);
            }
            if (allDay) {
                values.put(CalendarContract.Events.EVENT_TIMEZONE, "UTC");
            } else if (patch.has("timeZone") && !patch.isNull("timeZone")) {
                values.put(CalendarContract.Events.EVENT_TIMEZONE, patch.getString("timeZone"));
            }
            if (values.size() > 0) {
                int updated = resolver.update(uri, values, null, null);
                if (updated <= 0) {
                    throw new IllegalStateException("ERR_CALENDAR_NOT_FOUND: System calendar event not found");
                }
            }
            return readSingleEventJson(resolver, id);
        } catch (JSONException err) {
            throw new IllegalStateException("ERR_CALENDAR_INVALID_INPUT: " + err.getMessage(), err);
        }
    }

    public static void deleteEvent(Context context, String eventId, String calendarId) {
        ContentResolver resolver = requireWriteResolver(context);
        long id;
        try {
            id = Long.parseLong(eventId.trim());
        } catch (NumberFormatException err) {
            throw new IllegalStateException("ERR_CALENDAR_INVALID_INPUT: Invalid eventId", err);
        }
        Uri uri = ContentUris.withAppendedId(CalendarContract.Events.CONTENT_URI, id);
        String expectedCal = calendarId != null ? calendarId.trim() : "";
        long existingCalId;
        try (Cursor existing = resolver.query(
                uri,
                new String[] {CalendarContract.Events.CALENDAR_ID},
                null,
                null,
                null)) {
            if (existing == null || !existing.moveToFirst()) {
                throw new IllegalStateException("ERR_CALENDAR_NOT_FOUND: System calendar event not found");
            }
            existingCalId = existing.getLong(0);
        }
        if (!expectedCal.isEmpty() && !expectedCal.equals(String.valueOf(existingCalId))) {
            throw new IllegalStateException("ERR_CALENDAR_NOT_FOUND: System calendar event not found");
        }
        verifyCalendarWritable(resolver, existingCalId);

        int deleted = expectedCal.isEmpty()
                ? resolver.delete(uri, null, null)
                : resolver.delete(
                        uri,
                        CalendarContract.Events.CALENDAR_ID + " = ?",
                        new String[] {expectedCal});
        if (deleted <= 0) {
            throw new IllegalStateException("ERR_CALENDAR_NOT_FOUND: System calendar event not found");
        }
    }
}
