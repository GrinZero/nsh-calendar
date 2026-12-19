#!/usr/bin/env bash
set -euo pipefail

here=$(cd "$(dirname "$0")" && pwd)
repo_root=$(cd "$here/../.." && pwd)
out_jar="${1:-$repo_root/android/libs/nsh-calendar-android.jar}"

sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-$HOME/Library/Android/sdk}}"
if [ ! -d "$sdk/platforms" ]; then
  echo "error: Android SDK platforms directory not found under '$sdk' (set ANDROID_HOME or ANDROID_SDK_ROOT)" >&2
  exit 1
fi

android_jar=$(ls -d "$sdk"/platforms/android-*/android.jar 2>/dev/null | sort -V | tail -n 1 || true)
if [ -z "$android_jar" ] || [ ! -f "$android_jar" ]; then
  echo "error: no android.jar found under '$sdk/platforms'" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

mkdir -p "$work/classes" "$(dirname "$out_jar")"

javac --release 11 -Xlint:all -Xlint:-options -Werror \
  -cp "$android_jar" \
  -d "$work/classes" \
  "$here/dev/nsh/calendar/CalendarBridge.java"

python3 - "$work/classes" "$out_jar" <<'PY'
import os
import sys
import zipfile
from pathlib import Path

classes_dir = Path(sys.argv[1])
out_path = Path(sys.argv[2])
fixed_time = (2020, 1, 1, 0, 0, 0)

files = sorted(p for p in classes_dir.rglob("*.class") if p.is_file())
if not files:
    raise SystemExit("no compiled .class files produced")

tmp_path = out_path.with_name(f"{out_path.name}.{os.getpid()}.tmp")
try:
    with zipfile.ZipFile(tmp_path, "w", compression=zipfile.ZIP_DEFLATED) as jar:
        manifest_info = zipfile.ZipInfo("META-INF/MANIFEST.MF", date_time=fixed_time)
        manifest_info.compress_type = zipfile.ZIP_DEFLATED
        manifest_info.external_attr = 0o644 << 16
        jar.writestr(manifest_info, b"Manifest-Version: 1.0\nCreated-By: nsh-calendar\n")
        for path in files:
            rel = path.relative_to(classes_dir).as_posix()
            info = zipfile.ZipInfo(rel, date_time=fixed_time)
            info.compress_type = zipfile.ZIP_DEFLATED
            info.external_attr = 0o644 << 16
            jar.writestr(info, path.read_bytes())
    os.replace(tmp_path, out_path)
finally:
    if tmp_path.exists():
        tmp_path.unlink()
PY

echo "Built $out_jar (compiled against $android_jar)"
