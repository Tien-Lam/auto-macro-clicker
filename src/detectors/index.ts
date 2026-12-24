import type { VisualRect } from "../visual-conditions";
import { parseBarDetector, type BarDetector } from "./bar";
import { parseChanceDetector, type ChanceDetector } from "./chance";
import { parseImageDetector, type ImageDetector } from "./image";
import { parseNumberDetector, type NumberDetector } from "./number";
import { parsePixelDetector, type PixelDetector } from "./pixel";
import { parseTextDetector, type TextDetector } from "./text";
import { parseVariableDetector, type VariableDetector } from "./variable";

/** What a condition checks. Each kind has its own parser and editor in this folder. */
export type Detector = ImageDetector | ChanceDetector | PixelDetector | BarDetector | TextDetector | NumberDetector | VariableDetector;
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
  /** Whether only Windows builds can run the check. */
  windowsOnly?: boolean;
  /** Whether every match has a place, so that a mouse action can use it. */
  reportsPlace: boolean;
  /** What a variable can keep from the check, if anything. */
  reads?: "number" | "text";
  /** The settings of a new condition, given the area entered in the panel. Null when it needs a captured picture first. */
  create: ((area: VisualRect) => Detector) | null;
  /** Shown after Test when the check matched or did not match. */
  matched: string;
  notMatched: string;
};
export const detectorKinds: Record<DetectorKind, KindInfo> = {
  image: { label: "Picture on screen", usesScreen: true, reportsPlace: true, create: null, matched: "Match found", notMatched: "No match at this threshold" },
  chance: { label: "Random chance", usesScreen: false, reportsPlace: false, create: () => ({ kind: "chance", percent: 50 }), matched: "This try matched", notMatched: "This try did not match" },
  pixel: { label: "Color on screen", usesScreen: true, reportsPlace: true, reads: "text", create: (area) => ({ kind: "pixel", scope: { kind: "location", rect: { ...area, width: 1, height: 1 } }, color: "#ff0000", tolerance: 10 }), matched: "Color found", notMatched: "Color not found" },
  bar: { label: "How full a bar is", usesScreen: true, reportsPlace: true, reads: "number", create: (area) => ({ kind: "bar", scope: { kind: "region", rect: area }, direction: "right", color: "#ff0000", tolerance: 30, comparison: "atLeast", percent: 50 }), matched: "The bar is at this level", notMatched: "The bar is not at this level" },
  text: { label: "Words on screen", usesScreen: true, reportsPlace: true, windowsOnly: true, reads: "text", create: (area) => ({ kind: "text", scope: { kind: "region", rect: area }, text: "Example", wholeWords: true }), matched: "Words found", notMatched: "Words not found" },
  number: { label: "Number on screen", usesScreen: true, reportsPlace: true, windowsOnly: true, reads: "number", create: (area) => ({ kind: "number", scope: { kind: "region", rect: area }, decimalMark: "point", comparison: "atLeast", value: 50 }), matched: "The number matches", notMatched: "The number does not match" },
  variable: { label: "Value of a variable", usesScreen: false, reportsPlace: false, create: () => ({ kind: "variable", name: "counter", comparison: "atLeast", value: 10 }), matched: "The variable matches", notMatched: "The variable does not match" },
};
export const detectorKindList = Object.keys(detectorKinds) as DetectorKind[];

export function parseDetector(value: unknown): Detector {
  const kind = value && typeof value === "object" ? (value as Record<string, unknown>).kind : undefined;
  if (kind === "image") return parseImageDetector(value);
  if (kind === "chance") return parseChanceDetector(value);
  if (kind === "pixel") return parsePixelDetector(value);
  if (kind === "bar") return parseBarDetector(value);
  if (kind === "text") return parseTextDetector(value);
  if (kind === "number") return parseNumberDetector(value);
  if (kind === "variable") return parseVariableDetector(value);
  throw new Error("Unsupported condition kind");
}

export function describeDetection(kind: DetectorKind, detection: Detection): string {
  if (detection.result === "unreadable") return `Could not tell: ${detection.reason}. A macro would stop here. No input sent.`;
  const info = detectorKinds[kind];
  const text = detection.result === "matched"
    ? `${info.matched}${detection.similarityPercent !== null ? ` (${detection.similarityPercent.toFixed(1)}%)` : ""}${kind === "pixel" && detection.place ? ` at ${detection.place.x}, ${detection.place.y}` : ""}`
    : info.notMatched;
  return `${text}.${detection.reading !== null ? ` Read: ${detection.reading}.` : ""} No input sent.`;
}
