import type { VisualReference, VisualScope } from "../visual-conditions";
import { exact, integer, scope } from "./checks";

export type ImageDetector = { kind: "image"; scope: VisualScope; reference: VisualReference; thresholdPercent: number };

export function parseImageDetector(value: unknown): ImageDetector {
  exact(value, ["kind", "scope", "reference", "thresholdPercent"]);
  integer(value.thresholdPercent, 1, 100);
  const reference = value.reference;
  exact(reference, ["width", "height", "rgbaBase64"]); integer(reference.width, 1, 262144); integer(reference.height, 1, 262144);
  if (reference.width * reference.height > 262144 || typeof reference.rgbaBase64 !== "string" || reference.rgbaBase64.length > 1572864) throw new Error("Reference exceeds limits");
  const bytes = atob(reference.rgbaBase64);
  if (bytes.length !== reference.width * reference.height * 4) throw new Error("Invalid reference pixel length");
  for (let offset = 3; offset < bytes.length; offset += 4) if (bytes.charCodeAt(offset) !== 255) throw new Error("Reference pixels must be opaque");
  scope(value.scope);
  const detector = value as unknown as ImageDetector;
  if (detector.scope.kind === "location" && (detector.scope.rect.width !== reference.width || detector.scope.rect.height !== reference.height)) throw new Error("Location size must equal reference size");
  return detector;
}
