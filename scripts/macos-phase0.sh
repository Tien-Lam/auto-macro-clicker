#!/bin/zsh

set -euo pipefail

script_dir=${0:A:h}
repo_dir=${script_dir:h}
tool_dir="$repo_dir/tools/macos-phase0"
build_root="${AMC_MACOS_PHASE0_BUILD_DIR:-$repo_dir/src-tauri/target/macos-phase0}"
cargo_target_dir="$build_root/cargo"
app_dir="$build_root/Auto Macro Clicker Phase 0 Harness.app"
app_binary="$app_dir/Contents/MacOS/amc-macos-phase0"
target_app_dir="$build_root/Auto Macro Clicker Phase 0 Target.app"
target_binary="$target_app_dir/Contents/MacOS/amc-macos-phase0-target"
overlay_app_dir="$build_root/Auto Macro Clicker Phase 0 Overlay.app"
overlay_binary="$overlay_app_dir/Contents/MacOS/amc-macos-phase0-overlay"
command_name=${1:-preflight}

select_signing_identity() {
  if [[ -n ${AMC_MACOS_SIGNING_IDENTITY:-} ]]; then
    print -r -- "$AMC_MACOS_SIGNING_IDENTITY"
    return
  fi

  local identities
  identities=$(/usr/bin/security find-identity -v -p codesigning \
    | /usr/bin/sed -n 's/.*"\(Apple Development:[^"]*\)".*/\1/p')
  local identity_count
  identity_count=$(print -r -- "$identities" | /usr/bin/sed '/^$/d' | /usr/bin/wc -l | /usr/bin/tr -d ' ')
  if [[ $identity_count != 1 ]]; then
    print -u2 -- "Set AMC_MACOS_SIGNING_IDENTITY to one Apple Development identity; found $identity_count."
    return 1
  fi
  print -r -- "$identities"
}

build_harness() {
  local signing_identity
  signing_identity=$(select_signing_identity)

  /bin/mkdir -p "$app_dir/Contents/MacOS"
  /bin/mkdir -p "$target_app_dir/Contents/MacOS"
  /bin/mkdir -p "$overlay_app_dir/Contents/MacOS"
  CARGO_TARGET_DIR="$cargo_target_dir" \
    MACOSX_DEPLOYMENT_TARGET=14.0 \
    AMC_MACOS_PHASE0_BUILD_MARKER="${AMC_MACOS_PHASE0_BUILD_MARKER:-baseline}" \
    /opt/homebrew/bin/mise exec rust@1.97.0 -- \
    cargo build --locked --release --manifest-path "$tool_dir/Cargo.toml"
  /usr/bin/install -m 0755 "$cargo_target_dir/release/amc-macos-phase0" "$app_binary"
  /usr/bin/install -m 0644 "$tool_dir/Info.plist" "$app_dir/Contents/Info.plist"
  /usr/bin/install -m 0755 "$cargo_target_dir/release/amc-macos-phase0-target" "$target_binary"
  /usr/bin/install -m 0644 "$tool_dir/TargetInfo.plist" "$target_app_dir/Contents/Info.plist"
  /usr/bin/install -m 0755 "$cargo_target_dir/release/amc-macos-phase0-overlay" "$overlay_binary"
  /usr/bin/install -m 0644 "$tool_dir/OverlayInfo.plist" "$overlay_app_dir/Contents/Info.plist"
  /usr/bin/codesign --force --options runtime --timestamp=none \
    --sign "$signing_identity" "$app_dir"
  /usr/bin/codesign --force --options runtime --timestamp=none \
    --sign "$signing_identity" "$target_app_dir"
  /usr/bin/codesign --verify --deep --strict "$app_dir"
  /usr/bin/codesign --verify --deep --strict "$target_app_dir"
  /usr/bin/codesign --force --options runtime --timestamp=none \
    --sign "$signing_identity" "$overlay_app_dir"
  /usr/bin/codesign --verify --deep --strict "$overlay_app_dir"
}

run_harness_bundle() {
  local harness_command=$1
  local evidence_path=$2
  shift 2

  local -a open_args
  open_args=(-n -W --env AMC_MACOS_PHASE0=1)
  local environment_name
  for environment_name in \
    AMC_MACOS_PHASE0_POST \
    AMC_MACOS_PHASE0_EMERGENCY_MIN_KEY_DOWNS \
    AMC_MACOS_PHASE0_EMERGENCY_TIMEOUT_SECONDS \
    AMC_MACOS_PHASE0_LIFECYCLE_EVENT \
    AMC_MACOS_PHASE0_LIFECYCLE_TIMEOUT_SECONDS \
    AMC_MACOS_PHASE0_PERMISSION_LOSS_TIMEOUT_SECONDS \
    AMC_MACOS_PHASE0_PERMISSION_RESTORE_TIMEOUT_SECONDS \
    AMC_MACOS_PHASE0_RECORD_TIMEOUT_SECONDS; do
    if (( ${+parameters[$environment_name]} )); then
      open_args+=(--env "$environment_name=${(P)environment_name}")
    fi
  done
  local assignment
  for assignment in "$@"; do
    open_args+=(--env "$assignment")
  done
  open_args+=(--env "AMC_MACOS_PHASE0_EVIDENCE=$evidence_path")

  /usr/bin/open "${open_args[@]}" "$app_dir" --args "$harness_command"
  if [[ ! -s $evidence_path ]]; then
    print -u2 -- "LaunchServices harness did not write evidence: $evidence_path"
    return 1
  fi
  local harness_passed
  harness_passed=$(/usr/bin/plutil -extract harnessValidation.passed raw -o - "$evidence_path")
  if [[ $harness_passed != true ]]; then
    local harness_error
    harness_error=$(/usr/bin/plutil -extract harnessValidation.error raw -o - "$evidence_path" 2>/dev/null || true)
    print -u2 -- "LaunchServices harness validation failed: $harness_error"
    return 1
  fi
}

run_harness() {
  local harness_command=$1
  if [[ ${AMC_MACOS_PHASE0:-} != 1 ]]; then
    print -u2 -- "Set AMC_MACOS_PHASE0=1 to opt in to the live-desktop Phase 0 harness."
    return 1
  fi

  local timestamp
  timestamp=$(/bin/date -u +%Y%m%dT%H%M%SZ)
  local evidence_path
  evidence_path="${AMC_MACOS_PHASE0_EVIDENCE:-$repo_dir/test-results/macos-phase0/$harness_command-$timestamp.jsonl}"
  /bin/mkdir -p "${evidence_path:h}"

  run_harness_bundle "$harness_command" "$evidence_path"
  local harness_signed
  harness_signed=$(/usr/bin/plutil -extract harness.signed raw -o - "$evidence_path")
  local emergency_registered
  emergency_registered=$(/usr/bin/plutil -extract emergencyHotkey.registerSucceeded raw -o - "$evidence_path")
  local emergency_unregistered
  emergency_unregistered=$(/usr/bin/plutil -extract emergencyHotkey.unregisterSucceeded raw -o - "$evidence_path")
  if [[ $harness_signed != true || $emergency_registered != true || $emergency_unregistered != true ]]; then
    print -u2 -- "Signed harness or emergency-hotkey health check failed."
    return 1
  fi
  if [[ $harness_command == preflight ]]; then
    local prompt_requested
    prompt_requested=$(/usr/bin/plutil -extract permissions.promptRequested raw -o - "$evidence_path")
    local unrelated_windows
    unrelated_windows=$(/usr/bin/plutil -extract windows json -o - "$evidence_path")
    if [[ $prompt_requested != false || $unrelated_windows != '[]' ]]; then
      print -u2 -- "Non-prompting preflight requested permission or captured unrelated windows."
      return 1
    fi
  fi
  print -- "Evidence: $evidence_path"
}

case "$command_name" in
  msrv)
    CARGO_TARGET_DIR="$cargo_target_dir-msrv" \
      /opt/homebrew/bin/mise exec rust@1.88.0 -- \
      cargo test --locked --manifest-path "$tool_dir/Cargo.toml"
    CARGO_TARGET_DIR="$cargo_target_dir-msrv" \
      /opt/homebrew/bin/mise exec rust@1.88.0 -- \
      cargo clippy --locked --all-targets --manifest-path "$tool_dir/Cargo.toml" -- -D warnings
    ;;
  cross-check)
    installed_targets=$(/opt/homebrew/bin/mise exec rust@1.88.0 -- rustup target list --installed)
    for phase0_target in aarch64-apple-darwin x86_64-apple-darwin; do
      if ! print -r -- "$installed_targets" | rg -qx "$phase0_target"; then
        print -u2 -- "Install the missing Rust target with: mise exec rust@1.88 -- rustup target add $phase0_target"
        exit 1
      fi
      CARGO_TARGET_DIR="$cargo_target_dir-cross-$phase0_target" \
        MACOSX_DEPLOYMENT_TARGET=14.0 \
        /opt/homebrew/bin/mise exec rust@1.88.0 -- \
        cargo check --locked --all-targets --target "$phase0_target" \
          --manifest-path "$tool_dir/Cargo.toml"
    done
    ;;
  build)
    build_harness
    ;;
  verify)
    /usr/bin/codesign --verify --deep --strict "$app_dir"
    /usr/bin/codesign --display --requirements - "$app_dir"
    /usr/bin/codesign --verify --deep --strict "$target_app_dir"
    /usr/bin/codesign --display --requirements - "$target_app_dir"
    /usr/bin/codesign --verify --deep --strict "$overlay_app_dir"
    /usr/bin/codesign --display --requirements - "$overlay_app_dir"
    ;;
  target)
    build_harness
    if [[ ${AMC_MACOS_PHASE0:-} != 1 ]]; then
      print -u2 -- "Set AMC_MACOS_PHASE0=1 to opt in to the disposable target."
      exit 1
    fi
    timestamp=$(/bin/date -u +%Y%m%dT%H%M%SZ)
    target_evidence="${AMC_MACOS_PHASE0_TARGET_EVIDENCE:-$repo_dir/test-results/macos-phase0/target-$timestamp.jsonl}"
    /bin/mkdir -p "${target_evidence:h}"
    /usr/bin/open -n \
      --env AMC_MACOS_PHASE0=1 \
      --env "AMC_MACOS_PHASE0_TARGET_EVIDENCE=$target_evidence" \
      "$target_app_dir"
    print -- "Target evidence: $target_evidence"
    ;;
  preflight)
    build_harness
    run_harness preflight
    ;;
  emergency-probe|emergency-load-probe)
    build_harness
    timestamp=$(/bin/date -u +%Y%m%dT%H%M%SZ)
    emergency_evidence="${AMC_MACOS_PHASE0_EVIDENCE:-$repo_dir/test-results/macos-phase0/$command_name-$timestamp.jsonl}"
    if [[ $command_name == emergency-load-probe ]]; then
      emergency_min_key_downs=${AMC_MACOS_PHASE0_EMERGENCY_MIN_KEY_DOWNS:-20}
      print -- "Rapidly tap ordinary keys, then press and release Control+Option+Escape within the probe window."
      AMC_MACOS_PHASE0_EMERGENCY_MIN_KEY_DOWNS="$emergency_min_key_downs" \
        AMC_MACOS_PHASE0_EVIDENCE="$emergency_evidence" run_harness emergency-probe
    else
      print -- "Press and release Control+Option+Escape within the probe window."
      AMC_MACOS_PHASE0_EVIDENCE="$emergency_evidence" run_harness emergency-probe
    fi
    pressed=$(/usr/bin/plutil -extract emergencyHotkey.pressedReceived raw -o - "$emergency_evidence")
    released=$(/usr/bin/plutil -extract emergencyHotkey.releasedReceived raw -o - "$emergency_evidence")
    load_satisfied=$(/usr/bin/plutil -extract emergencyHotkey.loadSatisfied raw -o - "$emergency_evidence")
    if [[ $pressed != true || $released != true || $load_satisfied != true ]]; then
      print -u2 -- "Emergency callback press/release or required event load was not observed."
      exit 1
    fi
    ;;
  lifecycle-probe)
    build_harness
    lifecycle_event=${AMC_MACOS_PHASE0_LIFECYCLE_EVENT:-screens-sleep}
    print -- "Trigger the '$lifecycle_event' workspace transition within the probe window."
    run_harness lifecycle-probe
    ;;
  request-permissions)
    build_harness
    run_harness request-permissions
    ;;
  permission-monitor)
    build_harness
    if [[ ${AMC_MACOS_PHASE0:-} != 1 ]]; then
      print -u2 -- "Set AMC_MACOS_PHASE0=1 to opt in to permission monitoring."
      exit 1
    fi
    monitor_seconds=${AMC_MACOS_PHASE0_PERMISSION_MONITOR_SECONDS:-30}
    if [[ ! $monitor_seconds =~ '^[0-9]+$' ]] || (( monitor_seconds < 1 || monitor_seconds > 300 )); then
      print -u2 -- "AMC_MACOS_PHASE0_PERMISSION_MONITOR_SECONDS must be an integer from 1 through 300."
      exit 1
    fi
    timestamp=$(/bin/date -u +%Y%m%dT%H%M%SZ)
    monitor_dir="${AMC_MACOS_PHASE0_PERMISSION_MONITOR_DIR:-$repo_dir/test-results/macos-phase0/permission-monitor-$timestamp}"
    if [[ -e $monitor_dir ]]; then
      print -u2 -- "Refusing to reuse permission-monitor evidence directory: $monitor_dir"
      exit 1
    fi
    /bin/mkdir -p "${monitor_dir:h}"
    /bin/mkdir "$monitor_dir"
    print -- "Revoke one harness permission in System Settings during the next $monitor_seconds seconds."
    permission_lost=0
    sample_count=$(( monitor_seconds * 2 ))
    for (( sample = 0; sample <= sample_count; sample++ )); do
      evidence_path="$monitor_dir/sample-$sample.jsonl"
      run_harness_bundle preflight "$evidence_path" >/dev/null
      listen=$(/usr/bin/plutil -extract permissions.inputListening raw -o - "$evidence_path")
      post=$(/usr/bin/plutil -extract permissions.eventPosting raw -o - "$evidence_path")
      accessibility=$(/usr/bin/plutil -extract permissions.accessibility raw -o - "$evidence_path")
      if (( sample == 0 )) && [[ $listen != true || $post != true || $accessibility != true ]]; then
        print -u2 -- "Permission monitoring requires all three capabilities at baseline."
        exit 1
      fi
      if [[ $listen != true || $post != true || $accessibility != true ]]; then
        permission_lost=1
        break
      fi
      if (( sample < sample_count )); then
        /bin/sleep 0.5
      fi
    done
    print -- "Permission-monitor evidence: $monitor_dir"
    if [[ $permission_lost != 1 ]]; then
      print -u2 -- "No permission revocation was observed."
      exit 1
    fi
    ;;
  signed-update)
    if [[ ${AMC_MACOS_PHASE0:-} != 1 ]]; then
      print -u2 -- "Set AMC_MACOS_PHASE0=1 to opt in to the signed-update probe."
      exit 1
    fi
    timestamp=$(/bin/date -u +%Y%m%dT%H%M%SZ)
    update_dir="${AMC_MACOS_PHASE0_UPDATE_DIR:-$repo_dir/test-results/macos-phase0/signed-update-$timestamp}"
    baseline_evidence="$update_dir/baseline.jsonl"
    updated_evidence="$update_dir/updated.jsonl"
    if [[ -e $update_dir ]]; then
      print -u2 -- "Refusing to reuse signed-update evidence directory: $update_dir"
      exit 1
    fi
    /bin/mkdir -p "${update_dir:h}"
    /bin/mkdir "$update_dir"

    AMC_MACOS_PHASE0_BUILD_MARKER=baseline build_harness
    run_harness_bundle preflight "$baseline_evidence"
    baseline_hash=$(/usr/bin/plutil -extract harness.executableSha256 raw -o - "$baseline_evidence")
    baseline_listen=$(/usr/bin/plutil -extract permissions.inputListening raw -o - "$baseline_evidence")
    baseline_post=$(/usr/bin/plutil -extract permissions.eventPosting raw -o - "$baseline_evidence")
    baseline_ax=$(/usr/bin/plutil -extract permissions.accessibility raw -o - "$baseline_evidence")
    if [[ $baseline_listen != true || $baseline_post != true || $baseline_ax != true ]]; then
      print -u2 -- "Signed-update evidence requires all three permissions to be granted before the baseline run."
      exit 1
    fi

    AMC_MACOS_PHASE0_BUILD_MARKER=update-probe build_harness
    run_harness_bundle preflight "$updated_evidence"
    updated_hash=$(/usr/bin/plutil -extract harness.executableSha256 raw -o - "$updated_evidence")
    updated_listen=$(/usr/bin/plutil -extract permissions.inputListening raw -o - "$updated_evidence")
    updated_post=$(/usr/bin/plutil -extract permissions.eventPosting raw -o - "$updated_evidence")
    updated_ax=$(/usr/bin/plutil -extract permissions.accessibility raw -o - "$updated_evidence")
    baseline_requirement=$(/usr/bin/plutil -extract harness.designatedRequirement raw -o - "$baseline_evidence")
    updated_requirement=$(/usr/bin/plutil -extract harness.designatedRequirement raw -o - "$updated_evidence")
    if [[ $baseline_hash == $updated_hash ]]; then
      print -u2 -- "Signed-update probe did not produce a distinct executable."
      exit 1
    fi
    if [[ $baseline_requirement != $updated_requirement ]]; then
      print -u2 -- "Designated requirement changed across the signed update."
      exit 1
    fi
    if [[ $updated_listen != true || $updated_post != true || $updated_ax != true ]]; then
      print -u2 -- "At least one TCC permission was not retained across the signed update."
      exit 1
    fi
    print -- "Signed-update evidence: $update_dir"
    ;;
  signed-reinstall)
    if [[ ${AMC_MACOS_PHASE0:-} != 1 ]]; then
      print -u2 -- "Set AMC_MACOS_PHASE0=1 to opt in to the signed-reinstall probe."
      exit 1
    fi
    timestamp=$(/bin/date -u +%Y%m%dT%H%M%SZ)
    reinstall_dir="${AMC_MACOS_PHASE0_REINSTALL_DIR:-$repo_dir/test-results/macos-phase0/signed-reinstall-$timestamp}"
    reinstall_dir=${reinstall_dir:A}
    canonical_app_dir=${app_dir:A}
    baseline_evidence="$reinstall_dir/baseline.jsonl"
    reinstalled_evidence="$reinstall_dir/reinstalled.jsonl"
    reinstall_verdict="$reinstall_dir/verdict.plist"
    reinstall_verdict_tmp="$reinstall_dir/.verdict.plist.tmp"
    removed_app_dir="$reinstall_dir/removed-harness.app"
    failed_app_dir="$reinstall_dir/failed-reinstall.app"
    if [[ -e $reinstall_dir ]]; then
      print -u2 -- "Refusing to reuse signed-reinstall evidence directory: $reinstall_dir"
      exit 1
    fi
    if [[ "$reinstall_dir/" == "$canonical_app_dir/"* || "$canonical_app_dir/" == "$reinstall_dir/"* ]]; then
      print -u2 -- "Signed-reinstall evidence and generated app directories must be disjoint."
      exit 1
    fi
    /bin/mkdir -p "${reinstall_dir:h}"
    /bin/mkdir "$reinstall_dir"

    AMC_MACOS_PHASE0_BUILD_MARKER=reinstall-probe build_harness
    app_device=$(/usr/bin/stat -f '%d' "$canonical_app_dir")
    evidence_device=$(/usr/bin/stat -f '%d' "$reinstall_dir")
    if [[ $app_device != $evidence_device ]]; then
      print -u2 -- "Signed-reinstall evidence and generated app must be on the same filesystem."
      exit 1
    fi
    run_harness_bundle preflight "$baseline_evidence"
    baseline_hash=$(/usr/bin/plutil -extract harness.executableSha256 raw -o - "$baseline_evidence")
    baseline_cdhash=$(/usr/bin/codesign --display --verbose=4 "$app_dir" 2>&1 | /usr/bin/sed -n 's/^CDHash=//p')
    baseline_requirement=$(/usr/bin/plutil -extract harness.designatedRequirement raw -o - "$baseline_evidence")
    baseline_path=$(/usr/bin/plutil -extract harness.executable raw -o - "$baseline_evidence")
    baseline_bundle=$(/usr/bin/plutil -extract harness.bundleId raw -o - "$baseline_evidence")
    baseline_listen=$(/usr/bin/plutil -extract permissions.inputListening raw -o - "$baseline_evidence")
    baseline_post=$(/usr/bin/plutil -extract permissions.eventPosting raw -o - "$baseline_evidence")
    baseline_ax=$(/usr/bin/plutil -extract permissions.accessibility raw -o - "$baseline_evidence")
    baseline_prompt=$(/usr/bin/plutil -extract permissions.promptRequested raw -o - "$baseline_evidence")
    if [[ $baseline_listen != true || $baseline_post != true || $baseline_ax != true || $baseline_prompt != false ]]; then
      print -u2 -- "Signed-reinstall evidence requires all three permissions at a nonprompting baseline."
      exit 1
    fi
    if /usr/bin/pgrep -x amc-macos-phase0 >/dev/null; then
      print -u2 -- "Refusing to remove the generated harness bundle while a harness process is running."
      exit 1
    fi

    reinstall_restore_needed=1
    restore_reinstall_bundle() {
      if (( reinstall_restore_needed )) && [[ -e $removed_app_dir ]]; then
        if [[ -e $app_dir ]]; then
          /bin/mv "$app_dir" "$failed_app_dir"
        fi
        if [[ -e $removed_app_dir ]]; then
          /bin/mv "$removed_app_dir" "$app_dir"
        fi
      fi
    }
    abort_reinstall_bundle() {
      local exit_status=$1
      restore_reinstall_bundle
      reinstall_restore_needed=0
      trap - EXIT INT TERM HUP
      exit "$exit_status"
    }
    trap restore_reinstall_bundle EXIT
    trap 'abort_reinstall_bundle 130' INT
    trap 'abort_reinstall_bundle 143' TERM
    trap 'abort_reinstall_bundle 129' HUP
    /bin/mv "$app_dir" "$removed_app_dir"
    if [[ ${AMC_MACOS_PHASE0_REINSTALL_FAIL_AFTER_REMOVE:-} == 1 ]]; then
      print -u2 -- "Injected signed-reinstall failure after generated bundle removal."
      false
    fi
    AMC_MACOS_PHASE0_BUILD_MARKER=reinstall-probe build_harness

    /usr/bin/codesign --verify --deep --strict "$removed_app_dir"
    run_harness_bundle preflight "$reinstalled_evidence"
    reinstalled_hash=$(/usr/bin/plutil -extract harness.executableSha256 raw -o - "$reinstalled_evidence")
    reinstalled_cdhash=$(/usr/bin/codesign --display --verbose=4 "$app_dir" 2>&1 | /usr/bin/sed -n 's/^CDHash=//p')
    reinstalled_requirement=$(/usr/bin/plutil -extract harness.designatedRequirement raw -o - "$reinstalled_evidence")
    reinstalled_path=$(/usr/bin/plutil -extract harness.executable raw -o - "$reinstalled_evidence")
    reinstalled_bundle=$(/usr/bin/plutil -extract harness.bundleId raw -o - "$reinstalled_evidence")
    reinstalled_listen=$(/usr/bin/plutil -extract permissions.inputListening raw -o - "$reinstalled_evidence")
    reinstalled_post=$(/usr/bin/plutil -extract permissions.eventPosting raw -o - "$reinstalled_evidence")
    reinstalled_ax=$(/usr/bin/plutil -extract permissions.accessibility raw -o - "$reinstalled_evidence")
    reinstalled_prompt=$(/usr/bin/plutil -extract permissions.promptRequested raw -o - "$reinstalled_evidence")
    if [[ -z $baseline_cdhash || $baseline_cdhash != $reinstalled_cdhash ]]; then
      print -u2 -- "Reinstalled harness CodeDirectory did not match the removed signed artifact."
      exit 1
    fi
    if [[ $baseline_requirement != $reinstalled_requirement ]]; then
      print -u2 -- "Designated requirement changed across the signed reinstall."
      exit 1
    fi
    if [[ $baseline_path != $app_binary || $reinstalled_path != $app_binary || $baseline_bundle != com.automacroclicker.phase0.harness || $reinstalled_bundle != $baseline_bundle ]]; then
      print -u2 -- "Signed reinstall did not preserve the canonical app path and bundle identity."
      exit 1
    fi
    if [[ $reinstalled_listen != true || $reinstalled_post != true || $reinstalled_ax != true || $reinstalled_prompt != false ]]; then
      print -u2 -- "At least one TCC permission was not retained across the nonprompting signed reinstall."
      exit 1
    fi
    /usr/bin/plutil -create xml1 "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert schemaVersion -integer 1 "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert baselineExecutableSha256 -string "$baseline_hash" "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert reinstalledExecutableSha256 -string "$reinstalled_hash" "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert baselineCdHash -string "$baseline_cdhash" "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert reinstalledCdHash -string "$reinstalled_cdhash" "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert designatedRequirement -string "$reinstalled_requirement" "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert canonicalExecutablePath -string "$reinstalled_path" "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert bundleId -string "$reinstalled_bundle" "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert permissionsRetained -bool true "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert promptsRequested -bool false "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert removedBundlePath -string "$removed_app_dir" "$reinstall_verdict_tmp"
    /usr/bin/plutil -insert passed -bool true "$reinstall_verdict_tmp"
    /usr/bin/plutil -lint "$reinstall_verdict_tmp" >/dev/null
    [[ $(/usr/bin/plutil -extract schemaVersion raw -o - "$reinstall_verdict_tmp") == 1 ]]
    [[ $(/usr/bin/plutil -extract baselineCdHash raw -o - "$reinstall_verdict_tmp") == $baseline_cdhash ]]
    [[ $(/usr/bin/plutil -extract reinstalledCdHash raw -o - "$reinstall_verdict_tmp") == $reinstalled_cdhash ]]
    [[ $(/usr/bin/plutil -extract designatedRequirement raw -o - "$reinstall_verdict_tmp") == $reinstalled_requirement ]]
    [[ $(/usr/bin/plutil -extract canonicalExecutablePath raw -o - "$reinstall_verdict_tmp") == $reinstalled_path ]]
    [[ $(/usr/bin/plutil -extract bundleId raw -o - "$reinstall_verdict_tmp") == $reinstalled_bundle ]]
    [[ $(/usr/bin/plutil -extract permissionsRetained raw -o - "$reinstall_verdict_tmp") == true ]]
    [[ $(/usr/bin/plutil -extract promptsRequested raw -o - "$reinstall_verdict_tmp") == false ]]
    [[ $(/usr/bin/plutil -extract removedBundlePath raw -o - "$reinstall_verdict_tmp") == $removed_app_dir ]]
    [[ $(/usr/bin/plutil -extract passed raw -o - "$reinstall_verdict_tmp") == true ]]
    reinstall_restore_needed=0
    trap - EXIT INT TERM HUP
    /bin/mv "$reinstall_verdict_tmp" "$reinstall_verdict"
    print -- "Signed-reinstall evidence: $reinstall_dir"
    ;;
  display-monitor)
    build_harness
    if [[ ${AMC_MACOS_PHASE0:-} != 1 ]]; then
      print -u2 -- "Set AMC_MACOS_PHASE0=1 to opt in to display-topology monitoring."
      exit 1
    fi
    monitor_seconds=${AMC_MACOS_PHASE0_DISPLAY_MONITOR_SECONDS:-30}
    if [[ ! $monitor_seconds =~ '^[0-9]+$' ]] || (( monitor_seconds < 1 || monitor_seconds > 300 )); then
      print -u2 -- "AMC_MACOS_PHASE0_DISPLAY_MONITOR_SECONDS must be an integer from 1 through 300."
      exit 1
    fi
    timestamp=$(/bin/date -u +%Y%m%dT%H%M%SZ)
    monitor_dir="${AMC_MACOS_PHASE0_DISPLAY_MONITOR_DIR:-$repo_dir/test-results/macos-phase0/display-monitor-$timestamp}"
    if [[ -e $monitor_dir ]]; then
      print -u2 -- "Refusing to reuse display-monitor evidence directory: $monitor_dir"
      exit 1
    fi
    /bin/mkdir -p "${monitor_dir:h}"
    /bin/mkdir "$monitor_dir"
    print -- "Rearrange, connect, or disconnect displays during the next $monitor_seconds seconds."
    unique_topologies=()
    for (( sample = 0; sample <= monitor_seconds; sample++ )); do
      evidence_path="$monitor_dir/sample-$sample.jsonl"
      run_harness_bundle preflight "$evidence_path" >/dev/null
      topology=$(/usr/bin/plutil -extract displayTopology.identity raw -o - "$evidence_path")
      topology_hash=$(print -rn -- "$topology" | /usr/bin/shasum -a 256 | /usr/bin/cut -d ' ' -f 1)
      if (( ${unique_topologies[(Ie)$topology_hash]} == 0 )); then
        unique_topologies+=("$topology_hash")
      fi
      if (( sample < monitor_seconds )); then
        /bin/sleep 1
      fi
    done
    print -- "Display-monitor evidence: $monitor_dir"
    print -- "Distinct live topologies: ${#unique_topologies}"
    if (( ${#unique_topologies} < 2 )); then
      print -u2 -- "No display topology transition was observed."
      exit 1
    fi
    ;;
  inventory|focus-target|ambiguity-refusal|protected-refusal|global-normal-gate|global-protected-refusal|global-pointer-overlay-refusal|global-ambiguity-refusal|stale-identity|hash-mismatch-refusal|post-key-probe|post-pointer-probe|post-scroll-probe|pointer-overlay-refusal|same-process-focus-refusal|same-pid-exec-refusal|process-relaunch-refusal|window-recreation-refusal|record-replay-probe|recording-emergency-probe|lifecycle-cleanup-probe|lifecycle-emergency-probe|permission-cleanup-probe|termination-cleanup-probe|process-death-before-down|process-death-after-down)
    build_harness
    if [[ ${AMC_MACOS_PHASE0:-} != 1 ]]; then
      print -u2 -- "Set AMC_MACOS_PHASE0=1 to opt in to the live target inventory."
      exit 1
    fi
    if [[ ( $command_name == post-*-probe || $command_name == pointer-overlay-refusal || $command_name == same-process-focus-refusal || $command_name == same-pid-exec-refusal || $command_name == process-relaunch-refusal || $command_name == window-recreation-refusal || $command_name == record-replay-probe || $command_name == recording-emergency-probe || $command_name == lifecycle-*-probe || $command_name == permission-cleanup-probe || $command_name == termination-cleanup-probe || $command_name == process-death-after-down ) && ${AMC_MACOS_PHASE0_POST:-} != 1 ]]; then
      print -u2 -- "Set AMC_MACOS_PHASE0_POST=1 for a selected-window live posting probe."
      exit 1
    fi
    timestamp=$(/bin/date -u +%Y%m%dT%H%M%SZ)
    inventory_dir="${AMC_MACOS_PHASE0_INVENTORY_DIR:-$repo_dir/test-results/macos-phase0/inventory-$timestamp}"
    target_evidence="$inventory_dir/target.jsonl"
    harness_evidence="$inventory_dir/harness.jsonl"
    topology_evidence="$inventory_dir/topology.jsonl"
    stop_file="$inventory_dir/stop"
    overlay_evidence="$inventory_dir/overlay.jsonl"
    wrapper_evidence="$inventory_dir/wrapper-validation.plist"
    scroll_remapper_seen_file="$inventory_dir/known-scroll-remapper-observed"
    overlay_stop_file="$inventory_dir/overlay-stop"
    overlay_pid=0
    focus_switch_file="$inventory_dir/focus-switch"
    exec_file="$inventory_dir/same-pid-exec"
    relaunch_file="$inventory_dir/process-relaunch"
    relaunch_evidence="$inventory_dir/relaunched-target.jsonl"
    relaunch_stop_file="$inventory_dir/relaunched-target-stop"
    window_recreate_file="$inventory_dir/window-recreate"
    target_sha256=$(/usr/bin/shasum -a 256 "$target_binary" | /usr/bin/cut -d ' ' -f 1)
    if [[ -e $inventory_dir ]]; then
      print -u2 -- "Refusing to reuse target evidence directory: $inventory_dir"
      exit 1
    fi
    /bin/mkdir -p "${inventory_dir:h}"
    /bin/mkdir "$inventory_dir"
    /usr/bin/plutil -create xml1 "$wrapper_evidence"
    /usr/bin/plutil -insert schemaVersion -integer 1 "$wrapper_evidence"
    /usr/bin/plutil -insert kind -string phase0WrapperValidation "$wrapper_evidence"
    /usr/bin/plutil -insert command -string "$command_name" "$wrapper_evidence"
    /usr/bin/plutil -insert passed -bool false "$wrapper_evidence"
    /usr/bin/plutil -insert shellValidationComplete -bool false "$wrapper_evidence"
    /usr/bin/plutil -insert status -string pending "$wrapper_evidence"
    termination_signal=${AMC_MACOS_PHASE0_TERMINATION_SIGNAL:-TERM}
    if [[ $command_name == termination-cleanup-probe ]]; then
      if [[ $termination_signal != TERM && $termination_signal != INT && $termination_signal != HUP ]]; then
        /usr/bin/plutil -insert terminationSignal -string "$termination_signal" "$wrapper_evidence"
        /usr/bin/plutil -replace shellValidationComplete -bool true "$wrapper_evidence"
        /usr/bin/plutil -replace status -string invalidTerminationSignal "$wrapper_evidence"
        print -u2 -- "AMC_MACOS_PHASE0_TERMINATION_SIGNAL must be TERM, INT, or HUP."
        exit 1
      fi
      /usr/bin/plutil -insert terminationSignal -string "$termination_signal" "$wrapper_evidence"
    fi
    if [[ $command_name == same-process-focus-refusal ]]; then
      export AMC_MACOS_PHASE0_TARGET_FOCUS_SWITCH_FILE="$focus_switch_file"
    fi
    if [[ $command_name == same-pid-exec-refusal ]]; then
      export AMC_MACOS_PHASE0_TARGET_EXEC_FILE="$exec_file"
    fi
    if [[ $command_name == window-recreation-refusal ]]; then
      export AMC_MACOS_PHASE0_TARGET_WINDOW_RECREATE_FILE="$window_recreate_file"
    fi

    target_pid=0
    harness_pid=0
    harness_open_pid=0
    harness_ready_evidence=
    harness_run_token=
    harness_expected_command=
    relaunch_coordinator_pid=0
    relaunched_target_pid=0
    scroll_remapper_monitor_pid=0
    known_scroll_remapper_active() {
      /usr/bin/pgrep -f '^/Applications/Mouse Glide.app/Contents/MacOS/Mouse Glide$' >/dev/null
    }
    stop_scroll_remapper_monitor() {
      if [[ $scroll_remapper_monitor_pid == 0 ]]; then
        return
      fi
      if /bin/kill -0 "$scroll_remapper_monitor_pid" 2>/dev/null; then
        /bin/kill -TERM "$scroll_remapper_monitor_pid" 2>/dev/null || true
      fi
      wait "$scroll_remapper_monitor_pid" 2>/dev/null || true
      scroll_remapper_monitor_pid=0
    }
    stop_relaunch_coordinator() {
      if [[ $relaunch_coordinator_pid == 0 ]]; then
        return
      fi
      if /bin/kill -0 "$relaunch_coordinator_pid" 2>/dev/null; then
        /bin/kill -TERM "$relaunch_coordinator_pid" 2>/dev/null || true
      fi
      wait "$relaunch_coordinator_pid" 2>/dev/null || true
      relaunch_coordinator_pid=0
    }
    stop_inventory_target() {
      if [[ $target_pid == 0 ]]; then
        return
      fi
      /usr/bin/touch "$stop_file"
      if [[ $command_name == process-relaunch-refusal ]]; then
        /usr/bin/touch "$relaunch_stop_file"
      fi
      if [[ $command_name == pointer-overlay-refusal || $command_name == global-pointer-overlay-refusal ]]; then
        /usr/bin/touch "$overlay_stop_file"
      fi
      local cleanup_target_live
      local cleanup_relaunch_live
      local cleanup_relaunch_pid
      local cleanup_relaunch_executable
      local cleanup_relaunch_asn
      local cleanup_relaunch_asn_pid
      local wait_for_delayed_relaunch=0
      if [[ $command_name == process-relaunch-refusal && -e $relaunch_file && $relaunched_target_pid == 0 ]]; then
        wait_for_delayed_relaunch=1
      fi
      for cleanup_attempt in {1..100}; do
        cleanup_target_live=0
        cleanup_relaunch_live=0
        if [[ $target_pid != 0 ]] && /bin/kill -0 "$target_pid" 2>/dev/null; then
          cleanup_target_live=1
        fi
        cleanup_relaunch_pid=$relaunched_target_pid
        if [[ $command_name == process-relaunch-refusal ]]; then
          cleanup_relaunch_asn=$(/usr/bin/lsappinfo find bundleID=com.automacroclicker.phase0.target 2>/dev/null || true)
          cleanup_relaunch_asn_pid=$(/usr/bin/lsappinfo info -only pid "$cleanup_relaunch_asn" 2>/dev/null \
            | /usr/bin/sed -n 's/.*"pid"=\([0-9][0-9]*\).*/\1/p')
          if [[ ( $cleanup_relaunch_pid != <-> || $cleanup_relaunch_pid == 0 ) \
            && $cleanup_relaunch_asn_pid == <-> && $cleanup_relaunch_asn_pid != 0 \
            && $cleanup_relaunch_asn_pid != $selected_target_pid ]]; then
            cleanup_relaunch_pid=$cleanup_relaunch_asn_pid
          fi
          if [[ $cleanup_relaunch_pid == <-> && $cleanup_relaunch_pid != 0 \
            && $cleanup_relaunch_pid != $selected_target_pid ]]; then
            wait_for_delayed_relaunch=0
          fi
          if [[ $cleanup_relaunch_pid == <-> && $cleanup_relaunch_pid != 0 \
            && $cleanup_relaunch_pid != $selected_target_pid \
            && $cleanup_relaunch_pid != $target_pid ]]; then
            if /bin/kill -0 "$cleanup_relaunch_pid" 2>/dev/null; then
              cleanup_relaunch_executable=$(/bin/ps -p "$cleanup_relaunch_pid" -o comm= 2>/dev/null \
                | /usr/bin/sed 's/^[[:space:]]*//;s/[[:space:]]*$//' || true)
              if [[ -n $cleanup_relaunch_executable && $cleanup_relaunch_executable != $target_binary ]]; then
                print -u2 -- "Relaunch cleanup found a live bundle PID with an unexpected executable; refusing to attribute it to this run."
                return 1
              fi
              cleanup_relaunch_live=1
            fi
          fi
        fi
        if [[ $cleanup_target_live == 0 && $cleanup_relaunch_live == 0 \
          && ! ( $wait_for_delayed_relaunch == 1 && $cleanup_attempt -lt 100 ) ]]; then
          return
        fi
        /bin/sleep 0.05
      done
      print -u2 -- "Disposable target did not terminate orderly within five seconds."
      print -u2 -- "No signal was sent because a target PID may have been recycled."
      return 1
    }
    release_inventory_f13_if_needed() {
      case "$command_name" in
        post-key-probe|same-process-focus-refusal|same-pid-exec-refusal|process-relaunch-refusal|window-recreation-refusal|lifecycle-cleanup-probe|lifecycle-emergency-probe|permission-cleanup-probe|termination-cleanup-probe|process-death-after-down) ;;
        *) return ;;
      esac
      release_state=$(/usr/bin/swift -e 'import CoreGraphics; print(CGEventSource.keyState(.combinedSessionState, key: 105) ? "down" : "up")' 2>/dev/null || true)
      if [[ $release_state == up ]]; then
        return
      fi
      if [[ ! -s $target_evidence ]] \
        || ! rg -q '"kind":"targetInputObserved".*"eventType":"keyDown".*"keyCode":105.*"sourceUserData":71800097622064' "$target_evidence"; then
        print -u2 -- "CRITICAL: F13 is down without this run's marked target receipt; refusing an unowned release."
        return 1
      fi
      print -u2 -- "Combined-session F13 remains down; posting an emergency wrapper release."
      release_state=$(/usr/bin/swift -e 'import CoreGraphics; import Darwin; let source = CGEventSource(stateID: .privateState); let release = CGEvent(keyboardEventSource: source, virtualKey: 105, keyDown: false)!; release.setIntegerValueField(.eventSourceUserData, value: 71800097622064); release.post(tap: .cgSessionEventTap); usleep(100000); print(CGEventSource.keyState(.combinedSessionState, key: 105) ? "down" : "up")' 2>/dev/null || true)
      if [[ $release_state != up ]]; then
        print -u2 -- "CRITICAL: emergency wrapper release did not prove combined-session F13-up."
        return 1
      fi
    }
    command_may_hold_non_f13_input() {
      case "$command_name" in
        post-pointer-probe|pointer-overlay-refusal|record-replay-probe|recording-emergency-probe) return 0 ;;
        *) return 1 ;;
      esac
    }
    non_f13_release_is_proven() {
      if [[ ! -s $harness_evidence ]]; then
        return 1
      fi
      if rg -q '"focus":null' "$harness_evidence"; then
        return 0
      fi
      case "$command_name" in
        post-pointer-probe|pointer-overlay-refusal)
          if rg -q '"pointerPosting":null' "$harness_evidence"; then
            return 0
          fi
          down_issued=$(/usr/bin/plutil -extract target.focus.pointerPosting.downPostIssued raw -o - "$harness_evidence" 2>/dev/null || true)
          release_up=$(/usr/bin/plutil -extract target.focus.pointerPosting.releaseStateObservedUp raw -o - "$harness_evidence" 2>/dev/null || true)
          [[ $down_issued == false || $release_up == true ]]
          ;;
        record-replay-probe|recording-emergency-probe)
          if rg -q '"posting":null' "$harness_evidence"; then
            return 0
          fi
          down_issued=$(/usr/bin/plutil -extract target.focus.posting.downPostIssued raw -o - "$harness_evidence" 2>/dev/null || true)
          release_up=$(/usr/bin/plutil -extract target.focus.posting.releaseStateObservedUp raw -o - "$harness_evidence" 2>/dev/null || true)
          [[ $down_issued == false || $release_up == true ]]
          ;;
        *) return 0 ;;
      esac
    }
    harness_identity_is_current() {
      if [[ $harness_pid == 0 || ! -s $harness_ready_evidence ]]; then
        return 1
      fi
      current_ready_pid=$(/usr/bin/plutil -extract processId raw -o - "$harness_ready_evidence" 2>/dev/null || true)
      current_ready_command=$(/usr/bin/plutil -extract command raw -o - "$harness_ready_evidence" 2>/dev/null || true)
      current_ready_executable=$(/usr/bin/plutil -extract executablePath raw -o - "$harness_ready_evidence" 2>/dev/null || true)
      current_ready_bundle=$(/usr/bin/plutil -extract bundleId raw -o - "$harness_ready_evidence" 2>/dev/null || true)
      current_ready_token=$(/usr/bin/plutil -extract runToken raw -o - "$harness_ready_evidence" 2>/dev/null || true)
      if [[ $current_ready_pid != $harness_pid \
        || $current_ready_command != $harness_expected_command \
        || $current_ready_executable != $app_binary \
        || $current_ready_bundle != com.automacroclicker.phase0.harness \
        || $current_ready_token != $harness_run_token ]]; then
        return 1
      fi
      current_asn=$(/usr/bin/lsappinfo find bundleID=com.automacroclicker.phase0.harness 2>/dev/null || true)
      current_asn_pid=$(/usr/bin/lsappinfo info -only pid "$current_asn" 2>/dev/null \
        | /usr/bin/sed -n 's/.*"pid"=\([0-9][0-9]*\).*/\1/p')
      [[ $current_asn_pid == $harness_pid ]] && /bin/kill -0 "$harness_pid" 2>/dev/null
    }
    harness_instance_running() {
      existing_asn=$(/usr/bin/lsappinfo find bundleID=com.automacroclicker.phase0.harness 2>/dev/null || true)
      existing_pid=$(/usr/bin/lsappinfo info -only pid "$existing_asn" 2>/dev/null \
        | /usr/bin/sed -n 's/.*"pid"=\([0-9][0-9]*\).*/\1/p')
      [[ -n $existing_pid ]] && /bin/kill -0 "$existing_pid" 2>/dev/null
    }
    run_inventory_harness_bundle() {
      local harness_command=$1
      local evidence_path=$2
      shift 2
      if harness_instance_running || /usr/bin/pgrep -x amc-macos-phase0 >/dev/null; then
        print -u2 -- "Refusing to launch while another Phase 0 harness process is running."
        return 1
      fi
      harness_ready_evidence="$evidence_path.ready.json"
      harness_run_token=$(/usr/bin/uuidgen)
      harness_expected_command=$harness_command
      local -a open_args
      open_args=(-n -W --env AMC_MACOS_PHASE0=1)
      local environment_name
      for environment_name in \
        AMC_MACOS_PHASE0_POST \
        AMC_MACOS_PHASE0_LIFECYCLE_EVENT \
        AMC_MACOS_PHASE0_LIFECYCLE_TIMEOUT_SECONDS \
        AMC_MACOS_PHASE0_PERMISSION_LOSS_TIMEOUT_SECONDS \
        AMC_MACOS_PHASE0_PERMISSION_RESTORE_TIMEOUT_SECONDS \
        AMC_MACOS_PHASE0_RECORD_TIMEOUT_SECONDS; do
        if (( ${+parameters[$environment_name]} )); then
          open_args+=(--env "$environment_name=${(P)environment_name}")
        fi
      done
      local assignment
      for assignment in "$@"; do
        open_args+=(--env "$assignment")
      done
      open_args+=(--env "AMC_MACOS_PHASE0_EVIDENCE=$evidence_path")
      open_args+=(--env "AMC_MACOS_PHASE0_HARNESS_READY_FILE=$harness_ready_evidence")
      open_args+=(--env "AMC_MACOS_PHASE0_RUN_TOKEN=$harness_run_token")

      /usr/bin/open "${open_args[@]}" "$app_dir" --args "$harness_command" &
      harness_open_pid=$!
      ready_valid=0
      live_identity_valid=0
      for _ in {1..500}; do
        if [[ -s $harness_ready_evidence ]]; then
          harness_pid=$(/usr/bin/plutil -extract processId raw -o - "$harness_ready_evidence" 2>/dev/null || true)
          ready_command=$(/usr/bin/plutil -extract command raw -o - "$harness_ready_evidence" 2>/dev/null || true)
          ready_executable=$(/usr/bin/plutil -extract executablePath raw -o - "$harness_ready_evidence" 2>/dev/null || true)
          ready_bundle=$(/usr/bin/plutil -extract bundleId raw -o - "$harness_ready_evidence" 2>/dev/null || true)
          ready_token=$(/usr/bin/plutil -extract runToken raw -o - "$harness_ready_evidence" 2>/dev/null || true)
          if [[ $harness_pid != <-> || $ready_command != $harness_command \
            || $ready_executable != $app_binary \
            || $ready_bundle != com.automacroclicker.phase0.harness \
            || $ready_token != $harness_run_token ]]; then
            print -u2 -- "LaunchServices harness ready evidence did not match this exact run."
            return 1
          fi
          ready_valid=1
          harness_asn=$(/usr/bin/lsappinfo find bundleID=com.automacroclicker.phase0.harness 2>/dev/null || true)
          harness_asn_pid=$(/usr/bin/lsappinfo info -only pid "$harness_asn" 2>/dev/null \
            | /usr/bin/sed -n 's/.*"pid"=\([0-9][0-9]*\).*/\1/p')
          if [[ $harness_asn_pid == $harness_pid ]] && /bin/kill -0 "$harness_pid" 2>/dev/null; then
            live_identity_valid=1
            break
          fi
          if [[ -s $evidence_path ]]; then
            break
          fi
        fi
        if ! /bin/kill -0 "$harness_open_pid" 2>/dev/null; then
          break
        fi
        /bin/sleep 0.01
      done
      if [[ $ready_valid != 1 ]]; then
        print -u2 -- "LaunchServices harness did not write valid per-run ready evidence."
        return 1
      fi
      if [[ $live_identity_valid != 1 ]]; then
        wait "$harness_open_pid" 2>/dev/null || true
        harness_open_pid=0
        harness_pid=0
        if [[ ! -s $evidence_path ]]; then
          print -u2 -- "LaunchServices harness neither exposed its exact live identity nor wrote evidence."
          return 1
        fi
      else
        wait "$harness_open_pid"
        harness_open_pid=0
        harness_pid=0
      fi
      if [[ ! -s $evidence_path ]]; then
        print -u2 -- "LaunchServices harness did not write evidence: $evidence_path"
        return 1
      fi
      harness_passed=$(/usr/bin/plutil -extract harnessValidation.passed raw -o - "$evidence_path")
      if [[ $harness_passed != true ]]; then
        harness_error=$(/usr/bin/plutil -extract harnessValidation.error raw -o - "$evidence_path" 2>/dev/null || true)
        print -u2 -- "LaunchServices harness validation failed: $harness_error"
        return 1
      fi
    }
    cleanup_inventory() {
      stop_scroll_remapper_monitor
      stop_relaunch_coordinator
      if [[ -f $wrapper_evidence ]]; then
        wrapper_complete=$(/usr/bin/plutil -extract shellValidationComplete raw -o - "$wrapper_evidence" 2>/dev/null || true)
        if [[ $wrapper_complete != true ]]; then
          /usr/bin/plutil -replace shellValidationComplete -bool true "$wrapper_evidence" || true
          /usr/bin/plutil -replace status -string failed "$wrapper_evidence" || true
        fi
      fi
      if [[ $harness_pid != 0 ]] && /bin/kill -0 "$harness_pid" 2>/dev/null; then
        if ! harness_identity_is_current; then
          print -u2 -- "CRITICAL: refusing to signal a harness PID whose per-run LaunchServices identity no longer matches."
          return 1
        fi
        /bin/kill -TERM "$harness_pid" 2>/dev/null || true
        for _ in {1..500}; do
          if ! /bin/kill -0 "$harness_pid" 2>/dev/null; then
            break
          fi
          /bin/sleep 0.01
        done
        if /bin/kill -0 "$harness_pid" 2>/dev/null; then
          if command_may_hold_non_f13_input; then
            print -u2 -- "CRITICAL: leaving the harness and target alive because this command's possible held input cannot be safely inferred or released by the wrapper."
            return 1
          fi
          if ! release_inventory_f13_if_needed; then
            print -u2 -- "CRITICAL: leaving the harness and target alive because combined-session F13-up is unproven."
            return 1
          fi
          if ! harness_identity_is_current; then
            if /bin/kill -0 "$harness_pid" 2>/dev/null; then
              print -u2 -- "CRITICAL: refusing SIGKILL because the per-run LaunchServices identity changed after emergency release."
              return 1
            fi
          else
            print -u2 -- "LaunchServices harness did not terminate after SIGTERM; killing the revalidated exact PID after proven F13-up."
            /bin/kill -KILL "$harness_pid" 2>/dev/null || true
          fi
        fi
      fi
      if [[ $harness_open_pid != 0 ]]; then
        wait "$harness_open_pid" 2>/dev/null || true
      fi
      if ! release_inventory_f13_if_needed; then
        print -u2 -- "CRITICAL: leaving the disposable target alive because combined-session F13-up is unproven."
        return 1
      fi
      if command_may_hold_non_f13_input && ! non_f13_release_is_proven; then
        print -u2 -- "CRITICAL: leaving the disposable target alive because non-F13 release evidence is missing or unverified."
        return 1
      fi
      stop_inventory_target
    }
    require_inventory_harness_bundle() {
      local harness_status
      if run_inventory_harness_bundle "$@"; then
        return 0
      else
        harness_status=$?
      fi
      # zsh's errexit path from a failed LaunchServices wait is not a reliable
      # substitute for an explicit cleanup call. Complete cleanup before this
      # helper returns the failed harness status to the top-level case.
      cleanup_inventory || true
      return "$harness_status"
    }
    trap 'cleanup_inventory || true' EXIT INT TERM

    if [[ $command_name == post-scroll-probe ]]; then
      /usr/bin/plutil -insert knownScrollRemappersAbsent -bool false "$wrapper_evidence"
      if known_scroll_remapper_active; then
        /usr/bin/plutil -replace shellValidationComplete -bool true "$wrapper_evidence"
        /usr/bin/plutil -replace status -string knownScrollRemapperActive "$wrapper_evidence"
        print -u2 -- "Quit Mouse Glide fully before the scroll feasibility probe; it intercepts and replaces marked scroll events."
        exit 1
      fi
      (
        while true; do
          if known_scroll_remapper_active; then
            /usr/bin/touch "$scroll_remapper_seen_file"
            exit 0
          fi
          /bin/sleep 0.01
        done
      ) &
      scroll_remapper_monitor_pid=$!
    fi

    target_open_args=(
      -n
      --env AMC_MACOS_PHASE0=1
      --env "AMC_MACOS_PHASE0_TARGET_EVIDENCE=$target_evidence"
      --env "AMC_MACOS_PHASE0_TARGET_STOP_FILE=$stop_file"
    )
    if [[ $command_name == protected-refusal || $command_name == global-protected-refusal ]]; then
      target_open_args+=(--env AMC_MACOS_PHASE0_TARGET_PROTECTED_FIXTURE=1)
    fi
    if [[ $command_name == global-ambiguity-refusal ]]; then
      target_open_args+=(--env AMC_MACOS_PHASE0_TARGET_GLOBAL_AMBIGUITY_FIXTURE=1)
    fi
    if [[ $command_name == process-death-after-down ]]; then
      target_open_args+=(--env AMC_MACOS_PHASE0_TARGET_EXIT_ON_MARKED_DOWN=1)
    fi
    if [[ $command_name == same-process-focus-refusal ]]; then
      target_open_args+=(--env "AMC_MACOS_PHASE0_TARGET_FOCUS_SWITCH_FILE=$focus_switch_file")
    fi
    if [[ $command_name == same-pid-exec-refusal ]]; then
      target_open_args+=(--env "AMC_MACOS_PHASE0_TARGET_EXEC_FILE=$exec_file")
    fi
    if [[ $command_name == window-recreation-refusal ]]; then
      target_open_args+=(--env "AMC_MACOS_PHASE0_TARGET_WINDOW_RECREATE_FILE=$window_recreate_file")
    fi
    /usr/bin/open "${target_open_args[@]}" "$target_app_dir"

    ready=0
    for _ in {1..100}; do
      if [[ -s $target_evidence ]]; then
        ready=1
        break
      fi
      /bin/sleep 0.05
    done
    if [[ $ready != 1 ]]; then
      print -u2 -- "Disposable target did not become ready within five seconds."
      exit 1
    fi
    target_pid=$(/usr/bin/plutil -extract processId raw -o - "$target_evidence")
    selected_target_pid=$target_pid
    target_launch_date=$(/usr/bin/plutil -extract launchDateUnixSeconds raw -o - "$target_evidence")
    ambiguity_window_id=$(/usr/bin/plutil -extract ambiguityWindowId raw -o - "$target_evidence")
    ambiguity_peer_window_id=$(/usr/bin/plutil -extract ambiguityPeerWindowId raw -o - "$target_evidence")

    if [[ $command_name == focus-target || $command_name == ambiguity-refusal || $command_name == protected-refusal || $command_name == global-*-gate || $command_name == global-protected-refusal || $command_name == global-pointer-overlay-refusal || $command_name == global-ambiguity-refusal || $command_name == post-*-probe || $command_name == pointer-overlay-refusal || $command_name == same-process-focus-refusal || $command_name == same-pid-exec-refusal || $command_name == process-relaunch-refusal || $command_name == window-recreation-refusal || $command_name == record-replay-probe || $command_name == recording-emergency-probe || $command_name == lifecycle-*-probe || $command_name == permission-cleanup-probe || $command_name == termination-cleanup-probe || $command_name == process-death-after-down ]]; then
      /usr/bin/open -b com.automacroclicker.phase0.target
      /bin/sleep 0.75
    fi

    if [[ $command_name == pointer-overlay-refusal || $command_name == global-pointer-overlay-refusal ]]; then
      overlay_x=$(/usr/bin/plutil -extract windows.3.requestedFrame.x raw -o - "$target_evidence")
      overlay_y=$(/usr/bin/plutil -extract windows.3.requestedFrame.y raw -o - "$target_evidence")
      overlay_width=$(/usr/bin/plutil -extract windows.3.requestedFrame.width raw -o - "$target_evidence")
      overlay_height=$(/usr/bin/plutil -extract windows.3.requestedFrame.height raw -o - "$target_evidence")
      /usr/bin/open -n \
        --env AMC_MACOS_PHASE0=1 \
        --env "AMC_MACOS_PHASE0_OVERLAY_EVIDENCE=$overlay_evidence" \
        --env "AMC_MACOS_PHASE0_OVERLAY_STOP_FILE=$overlay_stop_file" \
        --env "AMC_MACOS_PHASE0_OVERLAY_FRAME=$overlay_x,$overlay_y,$overlay_width,$overlay_height" \
        "$overlay_app_dir"
      overlay_ready=0
      for _ in {1..100}; do
        if [[ -s $overlay_evidence ]]; then
          overlay_ready=1
          break
        fi
        /bin/sleep 0.05
      done
      if [[ $overlay_ready != 1 ]]; then
        print -u2 -- "Disposable foreign overlay did not become ready within five seconds."
        exit 1
      fi
      overlay_pid=$(/usr/bin/plutil -extract processId raw -o - "$overlay_evidence")
      overlay_bundle=$(/usr/bin/plutil -extract bundleId raw -o - "$overlay_evidence")
      overlay_level=$(/usr/bin/plutil -extract windowLevel raw -o - "$overlay_evidence")
      observed_overlay_x=$(/usr/bin/plutil -extract frame.x raw -o - "$overlay_evidence")
      observed_overlay_y=$(/usr/bin/plutil -extract frame.y raw -o - "$overlay_evidence")
      observed_overlay_width=$(/usr/bin/plutil -extract frame.width raw -o - "$overlay_evidence")
      observed_overlay_height=$(/usr/bin/plutil -extract frame.height raw -o - "$overlay_evidence")
      if [[ $overlay_pid -le 0 || $overlay_bundle != com.automacroclicker.phase0.overlay || $overlay_level -le 0 \
        || $observed_overlay_x != $overlay_x || $observed_overlay_y != $overlay_y \
        || $observed_overlay_width != $overlay_width || $observed_overlay_height != $overlay_height ]]; then
        print -u2 -- "Disposable foreign overlay evidence did not match the requested signed fixture."
        exit 1
      fi
      /usr/bin/codesign --verify --deep --strict "$overlay_app_dir"
    fi

    if [[ $command_name == process-death-before-down ]]; then
      target_window_id=$(/usr/bin/plutil -extract focusWindowId raw -o - "$target_evidence")
      stop_inventory_target
      require_inventory_harness_bundle preflight "$harness_evidence" \
        AMC_MACOS_PHASE0_EXPECTED_IDENTITY_MATCH=false \
        AMC_MACOS_PHASE0_EXPECTED_FOCUS_STATUS=identityRefused \
        "AMC_MACOS_PHASE0_TARGET_PID=$target_pid" \
        "AMC_MACOS_PHASE0_TARGET_BINARY=$target_binary" \
        "AMC_MACOS_PHASE0_TARGET_SHA256=$target_sha256" \
        "AMC_MACOS_PHASE0_TARGET_LAUNCH_DATE=$target_launch_date" \
        "AMC_MACOS_PHASE0_AMBIGUITY_WINDOW_ID=$ambiguity_window_id" \
        "AMC_MACOS_PHASE0_AMBIGUITY_PEER_WINDOW_ID=$ambiguity_peer_window_id" \
        "AMC_MACOS_PHASE0_TARGET_WINDOW_ID=$target_window_id"
    elif [[ $command_name == post-key-probe || $command_name == post-pointer-probe || $command_name == post-scroll-probe || $command_name == pointer-overlay-refusal || $command_name == same-process-focus-refusal || $command_name == same-pid-exec-refusal || $command_name == process-relaunch-refusal || $command_name == window-recreation-refusal || $command_name == record-replay-probe || $command_name == recording-emergency-probe || $command_name == lifecycle-*-probe || $command_name == permission-cleanup-probe || $command_name == termination-cleanup-probe || $command_name == process-death-after-down ]]; then
      target_window_id=$(/usr/bin/plutil -extract focusWindowId raw -o - "$target_evidence")
      require_inventory_harness_bundle preflight "$topology_evidence" \
        AMC_MACOS_PHASE0_EXPECTED_IDENTITY_MATCH=true \
        "AMC_MACOS_PHASE0_TARGET_PID=$target_pid" \
        "AMC_MACOS_PHASE0_TARGET_BINARY=$target_binary" \
        "AMC_MACOS_PHASE0_TARGET_SHA256=$target_sha256" \
        "AMC_MACOS_PHASE0_TARGET_LAUNCH_DATE=$target_launch_date" \
        "AMC_MACOS_PHASE0_AMBIGUITY_WINDOW_ID=$ambiguity_window_id" \
        "AMC_MACOS_PHASE0_AMBIGUITY_PEER_WINDOW_ID=$ambiguity_peer_window_id" >/dev/null
      expected_topology=$(/usr/bin/plutil -extract displayTopology.identity raw -o - "$topology_evidence")
      if [[ $expected_topology == '[]' ]]; then
        /usr/bin/plutil -replace shellValidationComplete -bool true "$wrapper_evidence"
        /usr/bin/plutil -replace status -string inactiveGuiSession "$wrapper_evidence"
        print -u2 -- "No active Core Graphics display is available; refusing the live probe because an unlocked active GUI session cannot be established."
        exit 1
      fi
      if [[ $command_name == record-replay-probe ]]; then
        print -- "Press and release the A key once within the recording window."
      elif [[ $command_name == recording-emergency-probe ]]; then
        print -- "Press and release Control+Option+Escape within the recording window. Do not press A."
      elif [[ $command_name == lifecycle-cleanup-probe ]]; then
        lifecycle_event=${AMC_MACOS_PHASE0_LIFECYCLE_EVENT:-screens-sleep}
        print -- "Put the display or system to sleep to trigger '$lifecycle_event', then wake it within the probe window."
      elif [[ $command_name == lifecycle-emergency-probe ]]; then
        print -- "Press and release Control+Option+Escape while the synthetic F13 hold is active."
      elif [[ $command_name == permission-cleanup-probe ]]; then
        print -- "Toggle OFF this harness app in System Settings > Privacy & Security > Accessibility while F13 is held."
        print -- "Do not change Input Monitoring; that is the separate listen-only capability."
        print -- "After Accessibility is visibly off, toggle it back ON promptly so cleanup can retry if revocation blocked F13-up."
      fi
      harness_command=$command_name
      if [[ $command_name == process-death-after-down ]]; then
        harness_command=post-key-probe
      fi
      harness_environment=(
        AMC_MACOS_PHASE0_POST=1
        AMC_MACOS_PHASE0_EXPECTED_IDENTITY_MATCH=true
        "AMC_MACOS_PHASE0_EXPECTED_DISPLAY_TOPOLOGY=$expected_topology"
        "AMC_MACOS_PHASE0_TARGET_PID=$target_pid"
        "AMC_MACOS_PHASE0_TARGET_BINARY=$target_binary"
        "AMC_MACOS_PHASE0_TARGET_SHA256=$target_sha256"
        "AMC_MACOS_PHASE0_TARGET_LAUNCH_DATE=$target_launch_date"
        "AMC_MACOS_PHASE0_AMBIGUITY_WINDOW_ID=$ambiguity_window_id"
        "AMC_MACOS_PHASE0_AMBIGUITY_PEER_WINDOW_ID=$ambiguity_peer_window_id"
        "AMC_MACOS_PHASE0_TARGET_WINDOW_ID=$target_window_id"
      )
      if [[ $command_name == same-pid-exec-refusal ]]; then
        harness_environment+=("AMC_MACOS_PHASE0_TARGET_EXEC_FILE=$exec_file")
      fi
      if [[ $command_name == process-relaunch-refusal ]]; then
        harness_environment+=("AMC_MACOS_PHASE0_TARGET_RELAUNCH_FILE=$relaunch_file")
        (
          for _ in {1..1000}; do
            if [[ -e $relaunch_file ]]; then
              break
            fi
            /bin/sleep 0.005
          done
          if [[ ! -e $relaunch_file ]]; then
            print -u2 -- "Harness did not request the signed target relaunch within five seconds."
            exit 1
          fi
          /usr/bin/touch "$stop_file"
          for _ in {1..1000}; do
            if ! /bin/kill -0 "$target_pid" 2>/dev/null; then
              break
            fi
            /bin/sleep 0.005
          done
          if /bin/kill -0 "$target_pid" 2>/dev/null; then
            print -u2 -- "Original signed target did not terminate before relaunch."
            exit 1
          fi
          /usr/bin/open -n \
            --env AMC_MACOS_PHASE0=1 \
            --env "AMC_MACOS_PHASE0_TARGET_EVIDENCE=$relaunch_evidence" \
            --env "AMC_MACOS_PHASE0_TARGET_STOP_FILE=$relaunch_stop_file" \
            "$target_app_dir"
        ) &
        relaunch_coordinator_pid=$!
      fi
      if [[ $command_name == window-recreation-refusal ]]; then
        harness_environment+=("AMC_MACOS_PHASE0_TARGET_WINDOW_RECREATE_FILE=$window_recreate_file")
      fi
      if [[ $command_name == termination-cleanup-probe ]]; then
        if harness_instance_running || /usr/bin/pgrep -x amc-macos-phase0 >/dev/null; then
          print -u2 -- "Refusing to launch while another Phase 0 harness process is running."
          exit 1
        fi
        harness_ready_evidence="$harness_evidence.ready.json"
        harness_run_token=$(/usr/bin/uuidgen)
        harness_expected_command=$harness_command
        harness_open_args=(-n -W --env AMC_MACOS_PHASE0=1)
        for assignment in "${harness_environment[@]}"; do
          harness_open_args+=(--env "$assignment")
        done
        harness_open_args+=(--env "AMC_MACOS_PHASE0_EVIDENCE=$harness_evidence")
        harness_open_args+=(--env "AMC_MACOS_PHASE0_HARNESS_READY_FILE=$harness_ready_evidence")
        harness_open_args+=(--env "AMC_MACOS_PHASE0_RUN_TOKEN=$harness_run_token")
        /usr/bin/open "${harness_open_args[@]}" "$app_dir" --args "$harness_command" &
        harness_open_pid=$!
        for _ in {1..500}; do
          if [[ -s $harness_ready_evidence ]]; then
            harness_pid=$(/usr/bin/plutil -extract processId raw -o - "$harness_ready_evidence" 2>/dev/null || true)
            if [[ $harness_pid == <-> ]] && harness_identity_is_current; then
              break
            fi
          fi
          if ! /bin/kill -0 "$harness_open_pid" 2>/dev/null; then
            break
          fi
          /bin/sleep 0.01
        done
        if [[ $harness_pid == 0 ]] || ! harness_identity_is_current; then
          print -u2 -- "LaunchServices termination harness did not expose its exact per-run application identity."
          exit 1
        fi
        observed=0
        for _ in {1..1000}; do
          if rg -q '"kind":"targetInputObserved".*"eventType":"keyDown".*"keyCode":105.*"sourceUserData":71800097622064' "$target_evidence"; then
            observed=1
            break
          fi
          if ! /bin/kill -0 "$harness_pid" 2>/dev/null; then
            break
          fi
          /bin/sleep 0.01
        done
        if [[ $observed != 1 ]]; then
          print -u2 -- "Disposable target did not observe F13-down before the termination probe deadline."
          exit 1
        fi
        if ! harness_identity_is_current; then
          print -u2 -- "Refusing SIG$termination_signal because the per-run LaunchServices identity changed."
          exit 1
        fi
        /bin/kill -"$termination_signal" "$harness_pid"
        for _ in {1..500}; do
          if ! /bin/kill -0 "$harness_pid" 2>/dev/null; then
            break
          fi
          /bin/sleep 0.01
        done
        if /bin/kill -0 "$harness_pid" 2>/dev/null; then
          print -u2 -- "Signal-aware harness did not terminate within five seconds after SIG$termination_signal."
          exit 1
        fi
        if ! wait "$harness_open_pid"; then
          harness_pid=0
          harness_open_pid=0
          print -u2 -- "Signal-aware harness cleanup failed after SIG$termination_signal."
          exit 1
        fi
        harness_pid=0
        harness_open_pid=0
      else
        require_inventory_harness_bundle "$harness_command" "$harness_evidence" "${harness_environment[@]}"
      fi
      if [[ $command_name == process-relaunch-refusal ]]; then
        if ! wait "$relaunch_coordinator_pid"; then
          relaunch_coordinator_pid=0
          print -u2 -- "Signed target relaunch coordinator failed."
          exit 1
        fi
        relaunch_coordinator_pid=0
        if [[ ${AMC_MACOS_PHASE0_RELAUNCH_FAIL_AFTER_LAUNCH:-} == 1 ]]; then
          print -u2 -- "Injected process-relaunch failure after LaunchServices accepted the replacement."
          false
        fi
        relaunch_ready=0
        relaunch_live_identity=0
        for _ in {1..1000}; do
          if [[ -s $relaunch_evidence ]]; then
            relaunched_target_pid=$(/usr/bin/plutil -extract processId raw -o - "$relaunch_evidence" 2>/dev/null || true)
            relaunched_target_bundle=$(/usr/bin/plutil -extract bundleId raw -o - "$relaunch_evidence" 2>/dev/null || true)
            relaunched_target_window=$(/usr/bin/plutil -extract focusWindowId raw -o - "$relaunch_evidence" 2>/dev/null || true)
            relaunched_target_launch_date=$(/usr/bin/plutil -extract launchDateUnixSeconds raw -o - "$relaunch_evidence" 2>/dev/null || true)
            if [[ $relaunched_target_pid == <-> && $relaunched_target_bundle == com.automacroclicker.phase0.target ]]; then
              relaunch_ready=1
              relaunched_asn=$(/usr/bin/lsappinfo find bundleID=com.automacroclicker.phase0.target 2>/dev/null || true)
              relaunched_asn_pid=$(/usr/bin/lsappinfo info -only pid "$relaunched_asn" 2>/dev/null \
                | /usr/bin/sed -n 's/.*"pid"=\([0-9][0-9]*\).*/\1/p')
              if [[ $relaunched_asn_pid == $relaunched_target_pid ]] && /bin/kill -0 "$relaunched_target_pid" 2>/dev/null; then
                relaunch_live_identity=1
                break
              fi
            fi
          fi
          /bin/sleep 0.005
        done
        relaunched_target_executable=
        relaunched_target_sha256=
        if [[ $relaunch_ready == 1 && $relaunch_live_identity == 1 ]]; then
          /usr/bin/codesign --verify --deep --strict "$target_app_dir"
          relaunched_target_executable=$(/bin/ps -p "$relaunched_target_pid" -o comm= 2>/dev/null \
            | /usr/bin/sed 's/^[[:space:]]*//;s/[[:space:]]*$//' || true)
          relaunched_target_sha256=$(/usr/bin/shasum -a 256 "$target_binary" 2>/dev/null \
            | /usr/bin/cut -d ' ' -f 1 || true)
        fi
        if [[ $relaunch_ready != 1 || $relaunch_live_identity != 1 \
          || $relaunched_target_pid == $selected_target_pid \
          || $relaunched_target_executable != $target_binary \
          || $relaunched_target_sha256 != $target_sha256 \
          || $relaunched_target_window != <-> \
          || $relaunched_target_window == $target_window_id \
          || -z $relaunched_target_launch_date \
          || $relaunched_target_launch_date == $target_launch_date ]]; then
          print -u2 -- "Relaunched signed target did not expose a distinct live process/window identity."
          exit 1
        fi
        target_pid=$relaunched_target_pid
        stop_file=$relaunch_stop_file
      fi
      if [[ $command_name == post-scroll-probe ]]; then
        if known_scroll_remapper_active; then
          /usr/bin/touch "$scroll_remapper_seen_file"
        fi
        stop_scroll_remapper_monitor
        if [[ -e $scroll_remapper_seen_file ]]; then
          /usr/bin/plutil -replace shellValidationComplete -bool true "$wrapper_evidence"
          /usr/bin/plutil -replace status -string knownScrollRemapperObserved "$wrapper_evidence"
          print -u2 -- "Mouse Glide became active while the scroll feasibility probe was running; refusing its evidence."
          exit 1
        fi
        /usr/bin/plutil -replace knownScrollRemappersAbsent -bool true "$wrapper_evidence"
      fi
    elif [[ $command_name == focus-target || $command_name == ambiguity-refusal || $command_name == protected-refusal || $command_name == global-normal-gate || $command_name == global-protected-refusal || $command_name == global-pointer-overlay-refusal || $command_name == global-ambiguity-refusal ]]; then
      if [[ $command_name == ambiguity-refusal || $command_name == global-ambiguity-refusal ]]; then
        target_window_id=$(/usr/bin/plutil -extract ambiguityWindowId raw -o - "$target_evidence")
      elif [[ $command_name == protected-refusal || $command_name == global-protected-refusal ]]; then
        target_window_id=$(/usr/bin/plutil -extract protectedWindowId raw -o - "$target_evidence")
      else
        target_window_id=$(/usr/bin/plutil -extract focusWindowId raw -o - "$target_evidence")
      fi
      harness_command=preflight
      expected_focus_status=verified
      if [[ $command_name == ambiguity-refusal ]]; then
        expected_focus_status=correlationAmbiguous
      fi
      if [[ $command_name == protected-refusal ]]; then
        harness_command=protected-refusal
        expected_focus_status=protectedDestinationRefused
      elif [[ $command_name == global-normal-gate || $command_name == global-protected-refusal || $command_name == global-pointer-overlay-refusal || $command_name == global-ambiguity-refusal ]]; then
        harness_command=$command_name
        expected_focus_status=
      fi
      require_inventory_harness_bundle "$harness_command" "$harness_evidence" \
        AMC_MACOS_PHASE0_EXPECTED_IDENTITY_MATCH=true \
        "AMC_MACOS_PHASE0_EXPECTED_FOCUS_STATUS=$expected_focus_status" \
        "AMC_MACOS_PHASE0_EXPECTED_OVERLAY_PID=$overlay_pid" \
        "AMC_MACOS_PHASE0_TARGET_PID=$target_pid" \
        "AMC_MACOS_PHASE0_TARGET_BINARY=$target_binary" \
        "AMC_MACOS_PHASE0_TARGET_SHA256=$target_sha256" \
        "AMC_MACOS_PHASE0_TARGET_LAUNCH_DATE=$target_launch_date" \
        "AMC_MACOS_PHASE0_AMBIGUITY_WINDOW_ID=$ambiguity_window_id" \
        "AMC_MACOS_PHASE0_AMBIGUITY_PEER_WINDOW_ID=$ambiguity_peer_window_id" \
        "AMC_MACOS_PHASE0_TARGET_WINDOW_ID=$target_window_id"
    elif [[ $command_name == stale-identity || $command_name == hash-mismatch-refusal ]]; then
      expected_launch_date=$target_launch_date
      expected_sha256=$target_sha256
      if [[ $command_name == stale-identity ]]; then
        expected_launch_date=$(( target_launch_date + 1.0 ))
      else
        expected_sha256=0000000000000000000000000000000000000000000000000000000000000000
      fi
      require_inventory_harness_bundle preflight "$harness_evidence" \
        AMC_MACOS_PHASE0_EXPECTED_IDENTITY_MATCH=false \
        "AMC_MACOS_PHASE0_TARGET_PID=$target_pid" \
        "AMC_MACOS_PHASE0_TARGET_BINARY=$target_binary" \
        "AMC_MACOS_PHASE0_TARGET_SHA256=$expected_sha256" \
        "AMC_MACOS_PHASE0_TARGET_LAUNCH_DATE=$expected_launch_date" \
        "AMC_MACOS_PHASE0_AMBIGUITY_WINDOW_ID=$ambiguity_window_id" \
        "AMC_MACOS_PHASE0_AMBIGUITY_PEER_WINDOW_ID=$ambiguity_peer_window_id"
      identity_matches=$(/usr/bin/plutil -extract target.identityMatchesExpected raw -o - "$harness_evidence")
      accessibility_status=$(/usr/bin/plutil -extract target.accessibility.status raw -o - "$harness_evidence")
      if [[ $identity_matches != false || $accessibility_status != identityRefused ]]; then
        print -u2 -- "Mismatched process identity was not refused."
        exit 1
      fi
    else
      require_inventory_harness_bundle preflight "$harness_evidence" \
        AMC_MACOS_PHASE0_EXPECTED_IDENTITY_MATCH=true \
        "AMC_MACOS_PHASE0_TARGET_PID=$target_pid" \
        "AMC_MACOS_PHASE0_TARGET_BINARY=$target_binary" \
        "AMC_MACOS_PHASE0_TARGET_SHA256=$target_sha256" \
        "AMC_MACOS_PHASE0_TARGET_LAUNCH_DATE=$target_launch_date" \
        "AMC_MACOS_PHASE0_AMBIGUITY_WINDOW_ID=$ambiguity_window_id" \
        "AMC_MACOS_PHASE0_AMBIGUITY_PEER_WINDOW_ID=$ambiguity_peer_window_id"
    fi
    if [[ $command_name != stale-identity && $command_name != hash-mismatch-refusal && $command_name != process-death-before-down ]]; then
      identity_matches=$(/usr/bin/plutil -extract target.identityMatchesExpected raw -o - "$harness_evidence")
      if [[ $identity_matches != true ]]; then
        print -u2 -- "Disposable target identity did not match the saved process instance."
        exit 1
      fi
    fi
    if [[ $command_name == window-recreation-refusal ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      cleanup_status=$(/usr/bin/plutil -extract target.focus.posting.cleanupStatus raw -o - "$harness_evidence")
      pending_down=$(/usr/bin/plutil -extract target.focus.posting.pendingDownReserved raw -o - "$harness_evidence")
      down_issued=$(/usr/bin/plutil -extract target.focus.posting.downPostIssued raw -o - "$harness_evidence")
      release_issued=$(/usr/bin/plutil -extract target.focus.posting.releasePostIssued raw -o - "$harness_evidence")
      recreation_line=$(rg -m 1 '"kind":"targetWindowRecreated"' "$target_evidence" || true)
      replaced_window=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacedWindowId raw -o - - 2>/dev/null || true)
      replacement_window=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacementWindowId raw -o - - 2>/dev/null || true)
      replaced_title=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacedTitle raw -o - - 2>/dev/null || true)
      replacement_title=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacementTitle raw -o - - 2>/dev/null || true)
      replaced_x=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacedFrame.x raw -o - - 2>/dev/null || true)
      replaced_y=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacedFrame.y raw -o - - 2>/dev/null || true)
      replaced_width=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacedFrame.width raw -o - - 2>/dev/null || true)
      replaced_height=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacedFrame.height raw -o - - 2>/dev/null || true)
      replacement_x=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacementFrame.x raw -o - - 2>/dev/null || true)
      replacement_y=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacementFrame.y raw -o - - 2>/dev/null || true)
      replacement_width=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacementFrame.width raw -o - - 2>/dev/null || true)
      replacement_height=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacementFrame.height raw -o - - 2>/dev/null || true)
      replacement_is_key=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract replacementIsKeyWindow raw -o - - 2>/dev/null || true)
      target_active=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract applicationActive raw -o - - 2>/dev/null || true)
      focused_window=$(print -r -- "$recreation_line" | /usr/bin/plutil -extract focusedWindowId raw -o - - 2>/dev/null || true)
      if [[ $focus_status != dispatchRefused || $cleanup_status != finalDispatchRefused || $pending_down != false || $down_issued != false || $release_issued != false || $replaced_window != $target_window_id || $replacement_window != <-> || $replacement_window == $replaced_window || $replaced_title != 'AMC Phase 0 Unique' || $replacement_title != $replaced_title || -z $replaced_width || -z $replaced_height || $replacement_x != $replaced_x || $replacement_y != $replaced_y || $replacement_width != $replaced_width || $replacement_height != $replaced_height || $replacement_is_key != true || $target_active != true || $focused_window != $replacement_window ]]; then
        print -u2 -- "Same-title/same-frame selected-window recreation was not refused before dispatch; status: $focus_status"
        exit 1
      fi
      if rg -q '"kind":"targetInputObserved".*"sourceUserData":71800097622064' "$target_evidence"; then
        print -u2 -- "Marked input reached the target after selected-window recreation."
        exit 1
      fi
    fi
    if [[ $command_name == same-pid-exec-refusal ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      cleanup_status=$(/usr/bin/plutil -extract target.focus.posting.cleanupStatus raw -o - "$harness_evidence")
      monitor_registered=$(/usr/bin/plutil -extract target.focus.posting.processEventMonitorRegistered raw -o - "$harness_evidence")
      exec_observed=$(/usr/bin/plutil -extract target.focus.posting.samePidExecObserved raw -o - "$harness_evidence")
      pending_down=$(/usr/bin/plutil -extract target.focus.posting.pendingDownReserved raw -o - "$harness_evidence")
      down_issued=$(/usr/bin/plutil -extract target.focus.posting.downPostIssued raw -o - "$harness_evidence")
      if [[ $focus_status != dispatchRefused || $cleanup_status != samePidExecRefused || $monitor_registered != true || $exec_observed != true || $pending_down != false || $down_issued != false ]]; then
        print -u2 -- "Same-PID same-binary exec was not observed and refused before dispatch; status: $focus_status"
        exit 1
      fi
      if rg -q '"kind":"targetInputObserved".*"sourceUserData":71800097622064' "$target_evidence"; then
        print -u2 -- "Marked input reached the target after its same-PID exec transition."
        exit 1
      fi
    fi
    if [[ $command_name == process-relaunch-refusal ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      cleanup_status=$(/usr/bin/plutil -extract target.focus.posting.cleanupStatus raw -o - "$harness_evidence")
      monitor_registered=$(/usr/bin/plutil -extract target.focus.posting.processEventMonitorRegistered raw -o - "$harness_evidence")
      exec_observed=$(/usr/bin/plutil -extract target.focus.posting.samePidExecObserved raw -o - "$harness_evidence")
      pending_down=$(/usr/bin/plutil -extract target.focus.posting.pendingDownReserved raw -o - "$harness_evidence")
      down_issued=$(/usr/bin/plutil -extract target.focus.posting.downPostIssued raw -o - "$harness_evidence")
      release_issued=$(/usr/bin/plutil -extract target.focus.posting.releasePostIssued raw -o - "$harness_evidence")
      if [[ $focus_status != dispatchRefused || $cleanup_status != targetExitRefused \
        || $monitor_registered != true || $exec_observed != false \
        || $pending_down != false || $down_issued != false || $release_issued != false \
        || $relaunched_target_pid == $selected_target_pid ]]; then
        print -u2 -- "Original signed process exit was not refused before the replacement launched; status: $focus_status"
        exit 1
      fi
      if rg -q '"kind":"targetInputObserved".*"sourceUserData":71800097622064' "$target_evidence" "$relaunch_evidence"; then
        print -u2 -- "Marked input reached the original or relaunched target."
        exit 1
      fi
    fi
    active_displays=$(/usr/bin/plutil -extract displays json -o - "$harness_evidence")
    if [[ $active_displays == '[]' ]]; then
      /usr/bin/plutil -replace shellValidationComplete -bool true "$wrapper_evidence"
      /usr/bin/plutil -replace status -string inactiveGuiSession "$wrapper_evidence"
      print -u2 -- "No active Core Graphics display was available; the desktop is locked or otherwise inactive, so this run is not acceptance evidence."
      exit 1
    fi
    if [[ $command_name == process-death-before-down ]]; then
      identity_matches=$(/usr/bin/plutil -extract target.identityMatchesExpected raw -o - "$harness_evidence")
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      if [[ $identity_matches != false || $focus_status != identityRefused ]]; then
        print -u2 -- "A target that terminated before dispatch was not refused."
        exit 1
      fi
      if rg -q '"kind":"targetInputObserved"' "$target_evidence"; then
        print -u2 -- "The target observed input during the before-down refusal probe."
        exit 1
      fi
    fi
    if [[ $command_name == inventory ]]; then
      accessibility_status=$(/usr/bin/plutil -extract target.accessibility.status raw -o - "$harness_evidence")
      if [[ $accessibility_status == available ]]; then
        correlations=$(/usr/bin/plutil -extract target.accessibility.correlations json -o - "$harness_evidence")
        if ! print -r -- "$correlations" | rg -q '"outcome":"unique"' \
          || ! print -r -- "$correlations" | rg -q '"outcome":"ambiguous"'; then
          print -u2 -- "Public AX/CG inventory did not contain both unique and ambiguous outcomes."
          exit 1
        fi
      else
        ambiguity_bounds_match=$(/usr/bin/plutil -extract target.ambiguityBoundsMatch raw -o - "$harness_evidence")
        if [[ $ambiguity_bounds_match != true ]]; then
          print -u2 -- "Disposable target live ambiguity fixture did not validate."
          exit 1
        fi
      fi
    fi
    if [[ $command_name == focus-target ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      if [[ $focus_status != verified ]]; then
        print -u2 -- "Exact-window focus was not verified; status: $focus_status"
        exit 1
      fi
    fi
    if [[ $command_name == ambiguity-refusal ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      if [[ $focus_status != correlationAmbiguous ]]; then
        print -u2 -- "Live ambiguity was not refused; status: $focus_status"
        exit 1
      fi
    fi
    if [[ $command_name == protected-refusal ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      protected_destination=$(/usr/bin/plutil -extract target.focus.destinationGate.protectedDestination raw -o - "$harness_evidence")
      allowed=$(/usr/bin/plutil -extract target.focus.destinationGate.allowed raw -o - "$harness_evidence")
      keyboard_allowed=$(/usr/bin/plutil -extract target.focus.destinationGate.keyboardAllowed raw -o - "$harness_evidence")
      pointer_allowed=$(/usr/bin/plutil -extract target.focus.destinationGate.pointerAllowed raw -o - "$harness_evidence")
      if [[ $focus_status != protectedDestinationRefused || $protected_destination != true || $allowed != false || $keyboard_allowed != false || $pointer_allowed != false ]]; then
        print -u2 -- "Protected destination was not refused; status: $focus_status"
        exit 1
      fi
    fi
    if [[ $command_name == global-normal-gate ]]; then
      session_allowed=$(/usr/bin/plutil -extract globalDestinationGate.sessionAllowed raw -o - "$harness_evidence")
      gate_allowed=$(/usr/bin/plutil -extract globalDestinationGate.allowed raw -o - "$harness_evidence")
      destination_keyboard=$(/usr/bin/plutil -extract globalDestinationGate.destination.keyboardAllowed raw -o - "$harness_evidence")
      destination_pointer=$(/usr/bin/plutil -extract globalDestinationGate.destination.pointerAllowed raw -o - "$harness_evidence")
      keyboard_allowed=$(/usr/bin/plutil -extract globalDestinationGate.keyboardAllowed raw -o - "$harness_evidence")
      pointer_allowed=$(/usr/bin/plutil -extract globalDestinationGate.pointerAllowed raw -o - "$harness_evidence")
      button_allowed=$(/usr/bin/plutil -extract globalDestinationGate.buttonAllowed raw -o - "$harness_evidence")
      scroll_allowed=$(/usr/bin/plutil -extract globalDestinationGate.verticalScrollAllowed raw -o - "$harness_evidence")
      if [[ $session_allowed != false || $gate_allowed != false || $destination_keyboard != true || $destination_pointer != true || $keyboard_allowed != false || $pointer_allowed != false || $button_allowed != false || $scroll_allowed != false ]]; then
        print -u2 -- "Global destination gate did not classify the normal fixture and then fail closed on unknown lock state."
        exit 1
      fi
    fi
    if [[ $command_name == global-protected-refusal ]]; then
      protected_destination=$(/usr/bin/plutil -extract globalDestinationGate.protectedDestination raw -o - "$harness_evidence")
      gate_allowed=$(/usr/bin/plutil -extract globalDestinationGate.allowed raw -o - "$harness_evidence")
      keyboard_allowed=$(/usr/bin/plutil -extract globalDestinationGate.keyboardAllowed raw -o - "$harness_evidence")
      pointer_allowed=$(/usr/bin/plutil -extract globalDestinationGate.pointerAllowed raw -o - "$harness_evidence")
      button_allowed=$(/usr/bin/plutil -extract globalDestinationGate.buttonAllowed raw -o - "$harness_evidence")
      scroll_allowed=$(/usr/bin/plutil -extract globalDestinationGate.verticalScrollAllowed raw -o - "$harness_evidence")
      if [[ $protected_destination != true || $gate_allowed != false || $keyboard_allowed != false || $pointer_allowed != false || $button_allowed != false || $scroll_allowed != false ]]; then
        print -u2 -- "Global destination gate did not refuse every protected input category."
        exit 1
      fi
    fi
    if [[ $command_name == global-pointer-overlay-refusal ]]; then
      gate_allowed=$(/usr/bin/plutil -extract globalDestinationGate.allowed raw -o - "$harness_evidence")
      keyboard_allowed=$(/usr/bin/plutil -extract globalDestinationGate.keyboardAllowed raw -o - "$harness_evidence")
      destination_keyboard=$(/usr/bin/plutil -extract globalDestinationGate.destination.keyboardAllowed raw -o - "$harness_evidence")
      focused_matches=$(/usr/bin/plutil -extract globalDestinationGate.focusedWindowMatchesNormalCg raw -o - "$harness_evidence")
      focused_pid=$(/usr/bin/plutil -extract globalDestinationGate.destination.focusedElementPid raw -o - "$harness_evidence")
      hit_pid=$(/usr/bin/plutil -extract globalDestinationGate.destination.pointerHitPid raw -o - "$harness_evidence")
      pointer_matches=$(/usr/bin/plutil -extract globalDestinationGate.pointerWindowMatchesNormalCg raw -o - "$harness_evidence")
      pointer_allowed=$(/usr/bin/plutil -extract globalDestinationGate.pointerAllowed raw -o - "$harness_evidence")
      button_allowed=$(/usr/bin/plutil -extract globalDestinationGate.buttonAllowed raw -o - "$harness_evidence")
      scroll_allowed=$(/usr/bin/plutil -extract globalDestinationGate.verticalScrollAllowed raw -o - "$harness_evidence")
      protected_destination=$(/usr/bin/plutil -extract globalDestinationGate.protectedDestination raw -o - "$harness_evidence")
      if [[ $gate_allowed != false || $keyboard_allowed != false || $destination_keyboard != true || $focused_matches != true || $focused_pid != $target_pid || $pointer_matches != false || $hit_pid != $overlay_pid || $pointer_allowed != false || $button_allowed != false || $scroll_allowed != false || $protected_destination != false ]]; then
        print -u2 -- "Global destination gate did not isolate the foreign pointer overlay."
        exit 1
      fi
      if rg -q '"kind":"targetInputObserved".*"sourceUserData":71800097622064' "$target_evidence"; then
        print -u2 -- "Global overlay gate unexpectedly posted marked input."
        exit 1
      fi
    fi
    if [[ $command_name == global-ambiguity-refusal ]]; then
      focused_matches=$(/usr/bin/plutil -extract globalDestinationGate.focusedWindowMatchesNormalCg raw -o - "$harness_evidence")
      pointer_matches=$(/usr/bin/plutil -extract globalDestinationGate.pointerWindowMatchesNormalCg raw -o - "$harness_evidence")
      gate_allowed=$(/usr/bin/plutil -extract globalDestinationGate.allowed raw -o - "$harness_evidence")
      focused_pid=$(/usr/bin/plutil -extract globalDestinationGate.destination.focusedElementPid raw -o - "$harness_evidence")
      hit_pid=$(/usr/bin/plutil -extract globalDestinationGate.destination.pointerHitPid raw -o - "$harness_evidence")
      ambiguity_bounds_match=$(/usr/bin/plutil -extract target.ambiguityBoundsMatch raw -o - "$harness_evidence")
      correlations=$(/usr/bin/plutil -extract target.accessibility.correlations json -o - "$harness_evidence")
      if [[ $focused_matches != false || $pointer_matches != false || $gate_allowed != false || $focused_pid != $target_pid || $hit_pid != $target_pid || $ambiguity_bounds_match != true ]] \
        || ! print -r -- "$correlations" | rg -q '"outcome":"ambiguous"'; then
        print -u2 -- "Global destination gate did not refuse identical-bounds ambiguity."
        exit 1
      fi
    fi
    if [[ $command_name == post-key-probe || $command_name == process-death-after-down ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      release_issued=$(/usr/bin/plutil -extract target.focus.posting.releasePostIssued raw -o - "$harness_evidence")
      release_up=$(/usr/bin/plutil -extract target.focus.posting.releaseStateObservedUp raw -o - "$harness_evidence")
      emergency_during_dispatch=$(/usr/bin/plutil -extract target.focus.posting.emergencyRegisteredDuringDispatch raw -o - "$harness_evidence")
      signal_handlers=$(/usr/bin/plutil -extract target.focus.posting.signalHandlersRegistered raw -o - "$harness_evidence")
      termination_during_dispatch=$(/usr/bin/plutil -extract target.focus.posting.terminationRequestedDuringDispatch raw -o - "$harness_evidence")
      session_gate=$(/usr/bin/plutil -extract target.focus.posting.sessionGatePassed raw -o - "$harness_evidence")
      permission_gate=$(/usr/bin/plutil -extract target.focus.posting.permissionGatePassed raw -o - "$harness_evidence")
      destination_gate=$(/usr/bin/plutil -extract target.focus.posting.destinationGatePassed raw -o - "$harness_evidence")
      if [[ $focus_status != postedAndReleased || $release_issued != true || $release_up != true || $emergency_during_dispatch != true || $signal_handlers != true || $termination_during_dispatch != false || $session_gate != true || $permission_gate != true || $destination_gate != true ]]; then
        print -u2 -- "Selected-window post/release probe did not complete safely; status: $focus_status"
        exit 1
      fi
      observed=0
      for _ in {1..100}; do
        if [[ $command_name == process-death-after-down ]]; then
          if rg -q '"kind":"targetInputObserved".*"eventType":"keyDown".*"keyCode":105.*"sourceUserData":71800097622064' "$target_evidence" \
            && rg -q '"kind":"targetTerminating"' "$target_evidence"; then
            observed=1
            break
          fi
        elif rg -q '"kind":"targetInputObserved".*"eventType":"keyDown".*"keyCode":105.*"sourceUserData":71800097622064' "$target_evidence" \
          && rg -q '"kind":"targetInputObserved".*"eventType":"keyUp".*"keyCode":105.*"sourceUserData":71800097622064' "$target_evidence"; then
          observed=1
          break
        fi
        /bin/sleep 0.01
      done
      if [[ $observed != 1 ]]; then
        if [[ $command_name == process-death-after-down ]]; then
          print -u2 -- "Disposable target did not terminate after observing the marked F13 down."
        else
          print -u2 -- "Disposable target did not observe the marked F13 down/up pair."
        fi
        exit 1
      fi
    fi
    if [[ $command_name == same-process-focus-refusal ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      cleanup_status=$(/usr/bin/plutil -extract target.focus.posting.cleanupStatus raw -o - "$harness_evidence")
      down_issued=$(/usr/bin/plutil -extract target.focus.posting.downPostIssued raw -o - "$harness_evidence")
      if [[ $focus_status != dispatchRefused || $cleanup_status != finalDispatchRefused || $down_issued != false ]]; then
        print -u2 -- "Same-process focused-window change was not refused before dispatch; status: $focus_status"
        exit 1
      fi
      if rg -q '"kind":"targetInputObserved".*"sourceUserData":71800097622064' "$target_evidence"; then
        print -u2 -- "Marked input reached the target after its focused window changed."
        exit 1
      fi
    fi
    if [[ $command_name == post-pointer-probe ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      hit_matches=$(/usr/bin/plutil -extract target.focus.pointerPosting.hitWindowMatches raw -o - "$harness_evidence")
      release_issued=$(/usr/bin/plutil -extract target.focus.pointerPosting.releasePostIssued raw -o - "$harness_evidence")
      release_up=$(/usr/bin/plutil -extract target.focus.pointerPosting.releaseStateObservedUp raw -o - "$harness_evidence")
      cursor_restored=$(/usr/bin/plutil -extract target.focus.pointerPosting.cursorRestoreIssued raw -o - "$harness_evidence")
      emergency_during_dispatch=$(/usr/bin/plutil -extract target.focus.pointerPosting.emergencyRegisteredDuringDispatch raw -o - "$harness_evidence")
      signal_handlers=$(/usr/bin/plutil -extract target.focus.pointerPosting.signalHandlersRegistered raw -o - "$harness_evidence")
      termination_during_dispatch=$(/usr/bin/plutil -extract target.focus.pointerPosting.terminationRequestedDuringDispatch raw -o - "$harness_evidence")
      session_gate=$(/usr/bin/plutil -extract target.focus.pointerPosting.sessionGatePassed raw -o - "$harness_evidence")
      permission_gate=$(/usr/bin/plutil -extract target.focus.pointerPosting.permissionGatePassed raw -o - "$harness_evidence")
      destination_gate=$(/usr/bin/plutil -extract target.focus.pointerPosting.destinationGatePassed raw -o - "$harness_evidence")
      if [[ $focus_status != postedAndReleased || $hit_matches != true || $release_issued != true || $release_up != true || $cursor_restored != true || $emergency_during_dispatch != true || $signal_handlers != true || $termination_during_dispatch != false || $session_gate != true || $permission_gate != true || $destination_gate != true ]]; then
        print -u2 -- "Selected-window pointer probe did not complete safely; status: $focus_status"
        exit 1
      fi
      observed=0
      for _ in {1..100}; do
        if rg -q '"kind":"targetInputObserved".*"eventType":"leftMouseDown".*"sourceUserData":71800097622064' "$target_evidence" \
          && rg -q '"kind":"targetInputObserved".*"eventType":"leftMouseUp".*"sourceUserData":71800097622064' "$target_evidence"; then
          observed=1
          break
        fi
        /bin/sleep 0.01
      done
      if [[ $observed != 1 ]]; then
        print -u2 -- "Disposable target did not observe the marked left-button down/up pair."
        exit 1
      fi
    fi
    if [[ $command_name == post-scroll-probe ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      hit_matches=$(/usr/bin/plutil -extract target.focus.scrollPosting.hitWindowMatches raw -o - "$harness_evidence")
      scroll_issued=$(/usr/bin/plutil -extract target.focus.scrollPosting.scrollPostIssued raw -o - "$harness_evidence")
      cursor_moved=$(/usr/bin/plutil -extract target.focus.scrollPosting.cursorMoveIssued raw -o - "$harness_evidence")
      cursor_move_observed=$(/usr/bin/plutil -extract target.focus.scrollPosting.cursorMoveObserved raw -o - "$harness_evidence")
      cursor_restored=$(/usr/bin/plutil -extract target.focus.scrollPosting.cursorRestoreIssued raw -o - "$harness_evidence")
      cursor_restore_observed=$(/usr/bin/plutil -extract target.focus.scrollPosting.cursorRestoreObserved raw -o - "$harness_evidence")
      emergency_during_dispatch=$(/usr/bin/plutil -extract target.focus.scrollPosting.emergencyRegisteredDuringDispatch raw -o - "$harness_evidence")
      session_gate=$(/usr/bin/plutil -extract target.focus.scrollPosting.sessionGatePassed raw -o - "$harness_evidence")
      permission_gate=$(/usr/bin/plutil -extract target.focus.scrollPosting.permissionGatePassed raw -o - "$harness_evidence")
      destination_gate=$(/usr/bin/plutil -extract target.focus.scrollPosting.destinationGatePassed raw -o - "$harness_evidence")
      requested_delta=$(/usr/bin/plutil -extract target.focus.scrollPosting.requestedDelta raw -o - "$harness_evidence")
      constructed_delta=$(/usr/bin/plutil -extract target.focus.scrollPosting.constructedDeltaAxis1 raw -o - "$harness_evidence")
      constructed_continuous=$(/usr/bin/plutil -extract target.focus.scrollPosting.constructedIsContinuous raw -o - "$harness_evidence")
      constructed_scroll_phase=$(/usr/bin/plutil -extract target.focus.scrollPosting.constructedScrollPhase raw -o - "$harness_evidence")
      constructed_momentum_phase=$(/usr/bin/plutil -extract target.focus.scrollPosting.constructedMomentumPhase raw -o - "$harness_evidence")
      requested_point_x=$(/usr/bin/plutil -extract target.focus.scrollPosting.requestedPoint.x raw -o - "$harness_evidence")
      requested_point_y=$(/usr/bin/plutil -extract target.focus.scrollPosting.requestedPoint.y raw -o - "$harness_evidence")
      if [[ $focus_status != postedAndReleased || $hit_matches != true || $scroll_issued != true || $cursor_moved != true || $cursor_move_observed != true || $cursor_restored != true || $cursor_restore_observed != true || $emergency_during_dispatch != true || $session_gate != true || $permission_gate != true || $destination_gate != true || $requested_delta != -3 || $constructed_delta != -3 || $constructed_continuous != 0 || $constructed_scroll_phase != 0 || $constructed_momentum_phase != 0 ]]; then
        print -u2 -- "Selected-window vertical scroll probe did not complete safely; status: $focus_status"
        exit 1
      fi
      scroll_line=$(rg -m 1 '"kind":"targetInputObserved".*"eventType":"scrollWheel".*"sourceUserData":71800097622064' "$target_evidence" || true)
      if [[ -z $scroll_line ]]; then
        print -u2 -- "Disposable target did not observe the marked vertical scroll event."
        exit 1
      fi
      scroll_count=$(rg -c '"kind":"targetInputObserved".*"eventType":"scrollWheel".*"sourceUserData":71800097622064' "$target_evidence")
      observed_delta=$(print -r -- "$scroll_line" | /usr/bin/plutil -extract scrollingDeltaY raw -o - -)
      precise_delta=$(print -r -- "$scroll_line" | /usr/bin/plutil -extract hasPreciseScrollingDeltas raw -o - -)
      observed_cg_delta=$(print -r -- "$scroll_line" | /usr/bin/plutil -extract cgDeltaAxis1 raw -o - -)
      observed_cg_continuous=$(print -r -- "$scroll_line" | /usr/bin/plutil -extract cgIsContinuous raw -o - -)
      observed_scroll_phase=$(print -r -- "$scroll_line" | /usr/bin/plutil -extract cgScrollPhase raw -o - -)
      observed_momentum_phase=$(print -r -- "$scroll_line" | /usr/bin/plutil -extract cgMomentumPhase raw -o - -)
      observed_window=$(print -r -- "$scroll_line" | /usr/bin/plutil -extract windowNumber raw -o - -)
      observed_point_x=$(print -r -- "$scroll_line" | /usr/bin/plutil -extract globalLocation.x raw -o - -)
      observed_point_y=$(print -r -- "$scroll_line" | /usr/bin/plutil -extract globalLocation.y raw -o - -)
      if [[ $scroll_count != 1 || $precise_delta != false || $observed_cg_delta != -3 || $observed_cg_continuous != 0 || $observed_scroll_phase != 0 || $observed_momentum_phase != 0 || $observed_window != $target_window_id ]] \
        || (( observed_delta < -3.000001 || observed_delta > -2.999999 \
          || observed_point_x < requested_point_x - 0.5 || observed_point_x > requested_point_x + 0.5 \
          || observed_point_y < requested_point_y - 0.5 || observed_point_y > requested_point_y + 0.5 )); then
        print -u2 -- "Target scroll semantics, exact window, or global action point did not match."
        exit 1
      fi
    fi
    if [[ $command_name == pointer-overlay-refusal ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      cleanup_status=$(/usr/bin/plutil -extract target.focus.pointerPosting.cleanupStatus raw -o - "$harness_evidence")
      hit_matches=$(/usr/bin/plutil -extract target.focus.pointerPosting.hitWindowMatches raw -o - "$harness_evidence")
      down_issued=$(/usr/bin/plutil -extract target.focus.pointerPosting.downPostIssued raw -o - "$harness_evidence")
      cursor_restored=$(/usr/bin/plutil -extract target.focus.pointerPosting.cursorRestoreIssued raw -o - "$harness_evidence")
      overlay_pid=$(/usr/bin/plutil -extract processId raw -o - "$overlay_evidence")
      hit_pid=$(/usr/bin/plutil -extract target.focus.pointerPosting.hitElementPid raw -o - "$harness_evidence")
      if [[ $focus_status != dispatchRefused || $cleanup_status != pointerOwnershipRefused || $hit_matches != false || $down_issued != false || $cursor_restored != false || $hit_pid != $overlay_pid ]]; then
        print -u2 -- "Foreign pointer overlay was not refused before dispatch; status: $focus_status"
        exit 1
      fi
      if rg -q '"kind":"targetInputObserved".*"sourceUserData":71800097622064' "$target_evidence"; then
        print -u2 -- "A marked pointer event reached the target through the foreign overlay."
        exit 1
      fi
    fi
    if [[ $command_name == record-replay-probe ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      recorded_up=$(/usr/bin/plutil -extract target.focus.recording.upReceived raw -o - "$harness_evidence")
      recorded_key=$(/usr/bin/plutil -extract target.focus.recording.capturedKeyCode raw -o - "$harness_evidence")
      release_up=$(/usr/bin/plutil -extract target.focus.posting.releaseStateObservedUp raw -o - "$harness_evidence")
      emergency_during_dispatch=$(/usr/bin/plutil -extract target.focus.posting.emergencyRegisteredDuringDispatch raw -o - "$harness_evidence")
      signal_handlers=$(/usr/bin/plutil -extract target.focus.posting.signalHandlersRegistered raw -o - "$harness_evidence")
      termination_during_dispatch=$(/usr/bin/plutil -extract target.focus.posting.terminationRequestedDuringDispatch raw -o - "$harness_evidence")
      session_gate=$(/usr/bin/plutil -extract target.focus.posting.sessionGatePassed raw -o - "$harness_evidence")
      permission_gate=$(/usr/bin/plutil -extract target.focus.posting.permissionGatePassed raw -o - "$harness_evidence")
      destination_gate=$(/usr/bin/plutil -extract target.focus.posting.destinationGatePassed raw -o - "$harness_evidence")
      if [[ $focus_status != postedAndReleased || $recorded_up != true || $release_up != true || $emergency_during_dispatch != true || $signal_handlers != true || $termination_during_dispatch != false || $session_gate != true || $permission_gate != true || $destination_gate != true ]]; then
        print -u2 -- "Listen-only record/replay probe did not complete safely; status: $focus_status"
        exit 1
      fi
      observed=0
      for _ in {1..100}; do
        if rg -q "\"kind\":\"targetInputObserved\".*\"eventType\":\"keyDown\".*\"keyCode\":$recorded_key.*\"sourceUserData\":71800097622064" "$target_evidence" \
          && rg -q "\"kind\":\"targetInputObserved\".*\"eventType\":\"keyUp\".*\"keyCode\":$recorded_key.*\"sourceUserData\":71800097622064" "$target_evidence"; then
          observed=1
          break
        fi
        /bin/sleep 0.01
      done
      if [[ $observed != 1 ]]; then
        print -u2 -- "Disposable target did not observe the replayed marked key pair."
        exit 1
      fi
    fi
    if [[ $command_name == recording-emergency-probe ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      emergency_cancelled=$(/usr/bin/plutil -extract target.focus.recording.emergencyCancelled raw -o - "$harness_evidence")
      if [[ $focus_status != recordingRefused || $emergency_cancelled != true ]] \
        || ! rg -q '"posting":null' "$harness_evidence"; then
        print -u2 -- "Emergency stop did not cancel recording before replay; status: $focus_status"
        exit 1
      fi
      if rg -q '"kind":"targetInputObserved".*"sourceUserData":71800097622064' "$target_evidence"; then
        print -u2 -- "A marked replay event reached the target after emergency cancellation."
        exit 1
      fi
    fi
    if [[ $command_name == lifecycle-cleanup-probe ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      notification_received=$(/usr/bin/plutil -extract target.focus.posting.lifecycleCleanup.notificationReceived raw -o - "$harness_evidence")
      timeout_cleanup=$(/usr/bin/plutil -extract target.focus.posting.lifecycleCleanup.timeoutCleanup raw -o - "$harness_evidence")
      signal_handlers=$(/usr/bin/plutil -extract target.focus.posting.lifecycleCleanup.signalHandlersRegistered raw -o - "$harness_evidence")
      termination_cancelled=$(/usr/bin/plutil -extract target.focus.posting.lifecycleCleanup.terminationCancelled raw -o - "$harness_evidence")
      release_issued=$(/usr/bin/plutil -extract target.focus.posting.releasePostIssued raw -o - "$harness_evidence")
      release_up=$(/usr/bin/plutil -extract target.focus.posting.releaseStateObservedUp raw -o - "$harness_evidence")
      if [[ $focus_status != postedAndReleased || $notification_received != true || $timeout_cleanup != false || $signal_handlers != true || $termination_cancelled != false || $release_issued != true || $release_up != true ]]; then
        print -u2 -- "Lifecycle notification did not trigger verified held-key cleanup; status: $focus_status"
        exit 1
      fi
      observed=0
      for _ in {1..100}; do
        if rg -q '"kind":"targetInputObserved".*"eventType":"keyDown".*"keyCode":105.*"sourceUserData":71800097622064' "$target_evidence" \
          && rg -q '"kind":"targetInputObserved".*"eventType":"keyUp".*"keyCode":105.*"sourceUserData":71800097622064' "$target_evidence"; then
          observed=1
          break
        fi
        /bin/sleep 0.01
      done
      if [[ $observed != 1 ]]; then
        print -u2 -- "Disposable target did not observe the lifecycle-held F13 down/up pair."
        exit 1
      fi
    fi
    if [[ $command_name == lifecycle-emergency-probe ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      emergency_cancelled=$(/usr/bin/plutil -extract target.focus.posting.lifecycleCleanup.emergencyCancelled raw -o - "$harness_evidence")
      signal_handlers=$(/usr/bin/plutil -extract target.focus.posting.lifecycleCleanup.signalHandlersRegistered raw -o - "$harness_evidence")
      termination_cancelled=$(/usr/bin/plutil -extract target.focus.posting.lifecycleCleanup.terminationCancelled raw -o - "$harness_evidence")
      release_issued=$(/usr/bin/plutil -extract target.focus.posting.releasePostIssued raw -o - "$harness_evidence")
      release_up=$(/usr/bin/plutil -extract target.focus.posting.releaseStateObservedUp raw -o - "$harness_evidence")
      if [[ $focus_status != postedAndReleased || $emergency_cancelled != true || $signal_handlers != true || $termination_cancelled != false || $release_issued != true || $release_up != true ]]; then
        print -u2 -- "Emergency stop did not trigger verified held-key cleanup; status: $focus_status"
        exit 1
      fi
      observed=0
      for _ in {1..100}; do
        if rg -q '"kind":"targetInputObserved".*"eventType":"keyDown".*"keyCode":105.*"sourceUserData":71800097622064' "$target_evidence" \
          && rg -q '"kind":"targetInputObserved".*"eventType":"keyUp".*"keyCode":105.*"sourceUserData":71800097622064' "$target_evidence"; then
          observed=1
          break
        fi
        /bin/sleep 0.01
      done
      if [[ $observed != 1 ]]; then
        print -u2 -- "Disposable target did not observe the emergency-cancelled F13 down/up pair."
        exit 1
      fi
    fi
    if [[ $command_name == permission-cleanup-probe ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      down_held=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.downStateObservedHeld raw -o - "$harness_evidence")
      down_observed_at=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.downObservedAtUnixMs raw -o - "$harness_evidence")
      loss_observed=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.permissionLossObserved raw -o - "$harness_evidence")
      permission_lost_at=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.permissionLostAtUnixMs raw -o - "$harness_evidence")
      release_posted_at=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.releasePostedAtUnixMs raw -o - "$harness_evidence")
      release_up_at=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.releaseStateObservedUpAtUnixMs raw -o - "$harness_evidence")
      release_issued=$(/usr/bin/plutil -extract target.focus.posting.releasePostIssued raw -o - "$harness_evidence")
      release_up=$(/usr/bin/plutil -extract target.focus.posting.releaseStateObservedUp raw -o - "$harness_evidence")
      emergency_cancelled=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.emergencyCancelled raw -o - "$harness_evidence")
      termination_cancelled=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.terminationCancelled raw -o - "$harness_evidence")
      if [[ $focus_status != postedAndReleased || $down_held != true || $loss_observed != true || $release_issued != true || $release_up != true || $emergency_cancelled != false || $termination_cancelled != false ]]; then
        print -u2 -- "Post Event permission loss did not trigger verified held-key cleanup; status: $focus_status"
        exit 1
      fi
      target_down_line=$(rg -m 1 '"kind":"targetInputObserved".*"eventType":"keyDown".*"keyCode":105.*"sourceUserData":71800097622064' "$target_evidence" || true)
      if [[ -z $target_down_line ]]; then
        print -u2 -- "Disposable target did not observe the permission-loss probe's marked F13 down."
        exit 1
      fi
      target_down_at=$(print -r -- "$target_down_line" | /usr/bin/plutil -extract capturedAtUnixMs raw -o - -)
      if (( down_observed_at >= permission_lost_at || target_down_at >= permission_lost_at || permission_lost_at > release_posted_at || release_posted_at > release_up_at )); then
        print -u2 -- "Permission cleanup timestamps do not prove held F13 before loss and release afterward."
        exit 1
      fi
    fi
    if [[ $command_name == termination-cleanup-probe ]]; then
      focus_status=$(/usr/bin/plutil -extract target.focus.status raw -o - "$harness_evidence")
      down_held=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.downStateObservedHeld raw -o - "$harness_evidence")
      down_observed_at=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.downObservedAtUnixMs raw -o - "$harness_evidence")
      termination_cancelled=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.terminationCancelled raw -o - "$harness_evidence")
      termination_at=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.terminationRequestedAtUnixMs raw -o - "$harness_evidence")
      emergency_cancelled=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.emergencyCancelled raw -o - "$harness_evidence")
      loss_observed=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.permissionLossObserved raw -o - "$harness_evidence")
      permission_restored=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.permissionRestoredForRetry raw -o - "$harness_evidence")
      release_posted_at=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.releasePostedAtUnixMs raw -o - "$harness_evidence")
      release_up_at=$(/usr/bin/plutil -extract target.focus.posting.permissionCleanup.releaseStateObservedUpAtUnixMs raw -o - "$harness_evidence")
      release_issued=$(/usr/bin/plutil -extract target.focus.posting.releasePostIssued raw -o - "$harness_evidence")
      release_up=$(/usr/bin/plutil -extract target.focus.posting.releaseStateObservedUp raw -o - "$harness_evidence")
      if [[ $focus_status != postedAndReleased || $down_held != true || $termination_cancelled != true || $emergency_cancelled != false || $loss_observed != false || $permission_restored != false || $release_issued != true || $release_up != true ]]; then
        print -u2 -- "SIG$termination_signal did not trigger verified held-key cleanup; status: $focus_status"
        exit 1
      fi
      target_down_line=$(rg -m 1 '"kind":"targetInputObserved".*"eventType":"keyDown".*"keyCode":105.*"sourceUserData":71800097622064' "$target_evidence" || true)
      if [[ -z $target_down_line ]]; then
        print -u2 -- "Disposable target did not retain the termination probe's marked F13-down evidence."
        exit 1
      fi
      target_down_at=$(print -r -- "$target_down_line" | /usr/bin/plutil -extract capturedAtUnixMs raw -o - -)
      if (( down_observed_at >= termination_at || target_down_at >= termination_at || termination_at > release_posted_at || release_posted_at > release_up_at )); then
        print -u2 -- "Termination cleanup timestamps do not prove held F13 before SIG$termination_signal and release afterward."
        exit 1
      fi
    fi
    stop_inventory_target
    if [[ $command_name == process-relaunch-refusal ]]; then
      if ! rg -q '"kind":"targetTerminating"' "$target_evidence" \
        || ! rg -q '"kind":"targetTerminating"' "$relaunch_evidence"; then
        print -u2 -- "Original and relaunched targets did not both record orderly termination."
        exit 1
      fi
    elif ! rg -q '"kind":"targetTerminating"' "$target_evidence"; then
      print -u2 -- "Disposable target did not record orderly termination."
      exit 1
    fi
    /usr/bin/plutil -replace passed -bool true "$wrapper_evidence"
    /usr/bin/plutil -replace shellValidationComplete -bool true "$wrapper_evidence"
    /usr/bin/plutil -replace status -string passed "$wrapper_evidence"
    trap - EXIT INT TERM
    print -- "Target evidence and wrapper verdict: $inventory_dir"
    ;;
  *)
    print -u2 -- "Usage: scripts/macos-phase0.sh [build|msrv|cross-check|verify|preflight|emergency-probe|emergency-load-probe|lifecycle-probe|lifecycle-cleanup-probe|lifecycle-emergency-probe|permission-cleanup-probe|termination-cleanup-probe|request-permissions|permission-monitor|signed-update|signed-reinstall|display-monitor|inventory|focus-target|ambiguity-refusal|protected-refusal|global-normal-gate|global-protected-refusal|global-pointer-overlay-refusal|global-ambiguity-refusal|stale-identity|hash-mismatch-refusal|post-key-probe|post-pointer-probe|post-scroll-probe|pointer-overlay-refusal|same-process-focus-refusal|same-pid-exec-refusal|process-relaunch-refusal|window-recreation-refusal|record-replay-probe|recording-emergency-probe|process-death-before-down|process-death-after-down|target]"
    exit 2
    ;;
esac
