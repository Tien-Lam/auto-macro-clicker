import type { TriggerMode, TriggerSchedule } from "./types";

/** The same limits as `schedules.rs`. */
export const MIN_SCHEDULE_INTERVAL_MS = 1_000;
export const MAX_SCHEDULE_INTERVAL_MS = 24 * 60 * 60 * 1_000;

/** Returns no `mode` field when the trigger has none. Anything unknown is an error. */
export function parseTriggerMode(trigger: Record<string, unknown>): { mode?: TriggerMode } {
  if (!("mode" in trigger)) return {};
  if (trigger.mode !== "toggle" && trigger.mode !== "hold") {
    throw new Error(`trigger mode '${String(trigger.mode)}' is not supported`);
  }
  return { mode: trigger.mode };
}

export function parseTriggerSchedule(value: unknown): TriggerSchedule {
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new Error("schedule trigger must include a schedule");
  }
  const schedule = value as Record<string, unknown>;
  const hasOnly = (field: string) =>
    Object.keys(schedule).every((key) => key === "kind" || key === field);
  if (schedule.kind === "every" && hasOnly("intervalMs")) {
    const { intervalMs } = schedule;
    if (
      typeof intervalMs !== "number" || !Number.isInteger(intervalMs) ||
      intervalMs < MIN_SCHEDULE_INTERVAL_MS || intervalMs > MAX_SCHEDULE_INTERVAL_MS
    ) {
      throw new Error("schedule interval must be from 1 second to 24 hours");
    }
    return { kind: "every", intervalMs };
  }
  if (schedule.kind === "daily" && hasOnly("time")) {
    const { time } = schedule;
    if (typeof time !== "string" || !/^(?:[01]\d|2[0-3]):[0-5]\d$/.test(time)) {
      throw new Error(`schedule time '${String(time)}' must be a 24-hour time such as 09:30`);
    }
    return { kind: "daily", time };
  }
  throw new Error("schedule is not supported");
}

export function triggerModeLabel(mode: TriggerMode | undefined): string {
  if (mode === "toggle") return " (start and stop)";
  if (mode === "hold") return " (hold)";
  return "";
}

export function scheduleLabel(schedule: TriggerSchedule): string {
  if (schedule.kind === "daily") return `Daily at ${schedule.time}`;
  for (const [unit, name] of [[3_600_000, "h"], [60_000, "min"]] as const) {
    if (schedule.intervalMs > 0 && schedule.intervalMs % unit === 0) {
      return `Every ${schedule.intervalMs / unit} ${name}`;
    }
  }
  return `Every ${schedule.intervalMs / 1_000} s`;
}
