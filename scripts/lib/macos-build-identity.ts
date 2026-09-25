export interface MacosBuildIdentity {
  kind: "autoMacroClickerBuildIdentity";
  sourceCommit: string;
  capabilityGate: {
    enabled: true;
    gate: string;
    nativeRecording: true;
    selectedWindowPlayback: true;
    globalPlayback: false;
    storageActivation: false;
  };
}

export function validateMacosBuildIdentity(
  output: string,
  expectedGate: string,
  expectedCommit: string,
): MacosBuildIdentity {
  let value: unknown;
  try {
    value = JSON.parse(output);
  } catch {
    throw new Error("executable returned malformed build identity");
  }
  if (typeof value !== "object" || value === null || Array.isArray(value)) {
    throw new Error("executable returned invalid build identity");
  }
  const identity = value as Record<string, unknown>;
  const gate = identity.capabilityGate;
  if (
    identity.kind !== "autoMacroClickerBuildIdentity" ||
    identity.sourceCommit !== expectedCommit ||
    typeof gate !== "object" || gate === null || Array.isArray(gate)
  ) throw new Error("executable build identity does not match the expected source");
  const capabilityGate = gate as Record<string, unknown>;
  if (
    capabilityGate.gate !== expectedGate ||
    capabilityGate.enabled !== true ||
    capabilityGate.nativeRecording !== true ||
    capabilityGate.selectedWindowPlayback !== true ||
    capabilityGate.globalPlayback !== false ||
    capabilityGate.storageActivation !== false
  ) throw new Error(`executable does not report the expected ${expectedGate} safety gate`);
  return value as MacosBuildIdentity;
}
