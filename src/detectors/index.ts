import type { VisualRect } from "../visual-conditions";
import { parseChanceDetector, type ChanceDetector } from "./chance";
import { parseImageDetector, type ImageDetector } from "./image";

/** What a condition checks. Each kind has its own parser and editor in this folder. */
export type Detector = ImageDetector | ChanceDetector;
export type DetectorKind = Detector["kind"];
/** The answer from a check. Unreadable stops the macro and is never a mismatch. */
export type Detection =
  | { result: "matched"; place: VisualRect | null; similarityPercent: number | null; reading: string | null }
  | { result: "notMatched"; reading: string | null }
  | { result: "unreadable"; reason: string };

type KindInfo = {
  label: string;
  /** Whether the check looks at the screen, so a capture can fail. */
  usesScreen: boolean;
  /** Whether every match has a place, so that a mouse action can use it. */
  reportsPlace: boolean;
  /** The settings of a new condition. Null when it needs a captured picture first. */
  create: (() => Detector) | null;
  /** Shown after Test when the check matched or did not match. */
  matched: string;
  notMatched: string;
};
export const detectorKinds: Record<DetectorKind, KindInfo> = {
  image: { label: "Picture on screen", usesScreen: true, reportsPlace: true, create: null, matched: "Match found", notMatched: "No match at this threshold" },
  chance: { label: "Random chance", usesScreen: false, reportsPlace: false, create: () => ({ kind: "chance", percent: 50 }), matched: "This try matched", notMatched: "This try did not match" },
};
export const detectorKindList = Object.keys(detectorKinds) as DetectorKind[];

export function parseDetector(value: unknown): Detector {
  const kind = value && typeof value === "object" ? (value as Record<string, unknown>).kind : undefined;
  if (kind === "image") return parseImageDetector(value);
  if (kind === "chance") return parseChanceDetector(value);
  throw new Error("Unsupported condition kind");
}

export function describeDetection(kind: DetectorKind, detection: Detection): string {
  if (detection.result === "unreadable") return `Could not tell: ${detection.reason}. A macro would stop here. No input sent.`;
  const info = detectorKinds[kind];
  const text = detection.result === "matched"
    ? `${info.matched}${detection.similarityPercent !== null ? ` (${detection.similarityPercent.toFixed(1)}%)` : ""}`
    : info.notMatched;
  return `${text}.${detection.reading !== null ? ` Read: ${detection.reading}.` : ""} No input sent.`;
}
