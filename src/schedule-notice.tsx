import { useEffect, useRef, useState } from "react";
import { invoke, listen } from "./ipc";
import type { MacroProfile, ScheduleStatus } from "./types";

/** Shows why a scheduled macro did not run, and lets the user allow schedules
 *  again after a safety stop. */
export function ScheduleNotice({
  macros,
  emergencyGeneration,
  onError,
}: {
  macros: MacroProfile[];
  emergencyGeneration: number;
  onError: (error: unknown) => void;
}) {
  const [status, setStatus] = useState<ScheduleStatus | null>(null);
  const [dismissedRevision, setDismissedRevision] = useState(-1);
  const [pending, setPending] = useState(false);
  const revision = useRef(-1);

  useEffect(() => {
    let disposed = false;
    let unlisten: (() => void) | undefined;
    const apply = (next: ScheduleStatus) => {
      if (disposed || next.revision < revision.current) return;
      revision.current = next.revision;
      setStatus(next);
    };
    listen<ScheduleStatus>("schedule:status", (event) => apply(event.payload))
      .then((stop) => {
        if (disposed) {
          stop();
          return;
        }
        unlisten = stop;
        return invoke<ScheduleStatus>("schedule_status").then(apply);
      })
      .catch(onError);
    return () => {
      disposed = true;
      unlisten?.();
    };
  }, [onError]);

  if (!status) return null;

  if (status.paused && macros.some((macro) => macro.trigger.kind === "schedule")) {
    const allow = async () => {
      setPending(true);
      try {
        await invoke<ScheduleStatus>("allow_schedules", {
          expectedEmergencyGeneration: emergencyGeneration,
        });
      } catch (error) {
        onError(error);
      } finally {
        setPending(false);
      }
    };
    return (
      <div className="capability-alert schedule-notice" role="status">
        <span>Scheduled macros are paused because of an emergency stop.</span>
        <button className="secondary-button" disabled={pending} onClick={() => void allow()}>
          Allow scheduled macros
        </button>
      </div>
    );
  }

  const skip = status.lastSkip;
  const skipped = skip && macros.find((macro) => macro.id === skip.macroId);
  if (!skip || !skipped || dismissedRevision === status.revision) return null;
  return (
    <div className="capability-alert schedule-notice" role="status">
      <span>
        Skipped the {new Date(skip.skippedAt).toLocaleTimeString([], { timeStyle: "short" })} start
        of {skipped.name}: {skip.reason}.
      </span>
      <button className="secondary-button" onClick={() => setDismissedRevision(status.revision)}>
        Dismiss
      </button>
    </div>
  );
}
