#!/bin/zsh

set -euo pipefail

if [[ "$(uname -s)" != "Darwin" ]]; then
  print -u2 "macOS app-bundle smoke requires Darwin."
  exit 1
fi

readonly app_bundle="${1:-src-tauri/target/release/bundle/macos/Auto Macro Clicker.app}"
readonly info_plist="${app_bundle}/Contents/Info.plist"

if [[ ! -d "${app_bundle}" || ! -f "${info_plist}" ]]; then
  print -u2 "Expected app bundle was not created: ${app_bundle}"
  exit 1
fi

readonly bundle_identifier="$(plutil -extract CFBundleIdentifier raw -o - "${info_plist}")"
readonly bundle_executable="$(plutil -extract CFBundleExecutable raw -o - "${info_plist}")"
readonly bundle_version="$(plutil -extract CFBundleShortVersionString raw -o - "${info_plist}")"

if [[ "${bundle_identifier}" != "com.automacroclicker.desktop" ]]; then
  print -u2 "Unexpected bundle identifier: ${bundle_identifier}"
  exit 1
fi
if [[ -z "${bundle_executable}" || "${bundle_executable}" == */* ]]; then
  print -u2 "Unsafe or missing bundle executable: ${bundle_executable}"
  exit 1
fi
if [[ -z "${bundle_version}" ]]; then
  print -u2 "The app bundle has no short version."
  exit 1
fi

readonly executable_path="${app_bundle}/Contents/MacOS/${bundle_executable}"
if [[ ! -x "${executable_path}" ]]; then
  print -u2 "The declared bundle executable is missing or not executable: ${executable_path}"
  exit 1
fi

if [[ -e "${app_bundle}/Contents/embedded.provisionprofile" ]]; then
  print -u2 "Unsigned CI bundle unexpectedly contains a provisioning profile."
  exit 1
fi

signature_output=""
if signature_output="$(codesign --display --verbose=4 "${app_bundle}" 2>&1)"; then
  if [[ "${signature_output}" == *$'\nAuthority='* || "${signature_output}" == Authority=* ]]; then
    print -u2 "Unsigned CI bundle unexpectedly has a certificate authority."
    print -u2 "${signature_output}"
    exit 1
  fi
  if [[ "${signature_output}" == *$'\nTeamIdentifier='* && "${signature_output}" != *$'\nTeamIdentifier=not set'* ]]; then
    print -u2 "Unsigned CI bundle unexpectedly has a signing team."
    print -u2 "${signature_output}"
    exit 1
  fi
elif [[ "${signature_output}" != *"code object is not signed at all"* ]]; then
  print -u2 "Unable to establish the unsigned/ad-hoc bundle state."
  print -u2 "${signature_output}"
  exit 1
fi

smoke_log="$(mktemp -t auto-macro-clicker-app-smoke)"
app_pid=""

cleanup() {
  if [[ -n "${app_pid}" ]] && kill -0 "${app_pid}" 2>/dev/null; then
    kill -TERM "${app_pid}" 2>/dev/null || true
    for _ in {1..20}; do
      kill -0 "${app_pid}" 2>/dev/null || break
      sleep 0.25
    done
    if kill -0 "${app_pid}" 2>/dev/null; then
      kill -KILL "${app_pid}" 2>/dev/null || true
    fi
    wait "${app_pid}" 2>/dev/null || true
  fi
  rm -f "${smoke_log}"
}
trap cleanup EXIT INT TERM

"${executable_path}" >"${smoke_log}" 2>&1 &
app_pid=$!

for _ in {1..12}; do
  if ! kill -0 "${app_pid}" 2>/dev/null; then
    print -u2 "Unsigned app exited during launch smoke."
    sed -n '1,160p' "${smoke_log}" >&2
    exit 1
  fi
  sleep 0.25
done

if ! kill -TERM "${app_pid}" 2>/dev/null; then
  print -u2 "Unsigned app exited before the shutdown smoke began."
  sed -n '1,160p' "${smoke_log}" >&2
  exit 1
fi
for _ in {1..40}; do
  kill -0 "${app_pid}" 2>/dev/null || break
  sleep 0.25
done
if kill -0 "${app_pid}" 2>/dev/null; then
  print -u2 "Unsigned app did not terminate within the bounded smoke interval."
  sed -n '1,160p' "${smoke_log}" >&2
  exit 1
fi
wait "${app_pid}" 2>/dev/null || true
app_pid=""

print "macOS unsigned app-bundle smoke passed (${bundle_identifier} ${bundle_version})."
