import {
  createSchemaV2DisplayTopology,
  schemaV2FiniteNumber,
  schemaV2JsonSafeU64,
  schemaV2U16,
  schemaV2U32,
  type MacroPlatform,
  type SchemaV2ImportSummary,
} from "./types";
import { MIN_UNTIL_STOPPED_DELAY_MS } from "./run-settings";
import { parseShortcut } from "./shortcut";

const TOP_LEVEL_FIELDS = [
  "schemaVersion", "platform", "id", "name", "target", "trigger", "playback",
  "steps", "notes", "createdAt", "updatedAt",
] as const;
const GAMEPAD_BUTTONS = new Set([
  "South", "East", "North", "West", "C", "Z", "LeftTrigger", "LeftTrigger2",
  "RightTrigger", "RightTrigger2", "Select", "Start", "Mode", "LeftThumb",
  "RightThumb", "DPadUp", "DPadDown", "DPadLeft", "DPadRight", "Unknown",
]);
const MOUSE_BUTTONS = new Set(["left", "right", "middle", "x1", "x2"]);
const PHASES = new Set(["none", "began", "changed", "ended", "cancelled", "mayBegin"]);

export function parseJsonWithoutDuplicateFields(raw: string): unknown {
  return parseJsonWithMetadata(raw).value;
}

export interface ParsedJsonMetadata {
  value: unknown;
  numberLexemes: Array<{ path: Array<string | number>; raw: string }>;
}

export function parseJsonWithMetadata(raw: string): ParsedJsonMetadata {
  const value = JSON.parse(raw) as unknown;
  const numberLexemes = scanJson(raw);
  return { value, numberLexemes };
}

export async function validateSchemaV2ImportForMock(
  raw: string,
): Promise<SchemaV2ImportSummary> {
  return validateSchemaV2DraftCandidate(raw);
}

/** Renderer draft check only: this never activates or stores a profile. */
export async function validateSchemaV2DraftCandidate(
  raw: string,
): Promise<SchemaV2ImportSummary> {
  try {
    return await validateSchemaV2Import(raw);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    if (message.startsWith("schema v2 import is invalid:")) throw error;
    throw new Error(`schema v2 import is invalid: ${message}`);
  }
}

async function validateSchemaV2Import(raw: string): Promise<SchemaV2ImportSummary> {
  const parsed = parseJsonWithMetadata(raw);
  validateIntegerLexemes(parsed.numberLexemes);
  const profile = exactRecord(
    parsed.value,
    TOP_LEVEL_FIELDS,
    "schema v2 profile",
  );
  if (profile.schemaVersion !== 2) fail("expected macro schema version 2");
  const platform = macroPlatform(profile.platform, "profile platform");
  const id = nonemptyString(profile.id, "macro id");
  const name = nonemptyString(profile.name, "macro name");
  validateTarget(profile.target, platform);
  validateTrigger(profile.trigger, platform);
  validatePlayback(profile.playback);
  if (!Array.isArray(profile.steps)) fail("steps must be an array");
  const stepIds = new Set<string>();
  for (const [index, step] of profile.steps.entries()) {
    const id = await validateStep(step, platform, index);
    if (stepIds.has(id)) fail(`step ${index + 1} duplicates id '${id}'`);
    stepIds.add(id);
  }
  stringValue(profile.notes, "notes");
  const createdAt = timestamp(profile.createdAt, "createdAt");
  const updatedAt = timestamp(profile.updatedAt, "updatedAt");
  if (updatedAt < createdAt) fail("updatedAt must not be earlier than createdAt");
  return { platform, id, name, active: false };
}

function validateTarget(value: unknown, platform: MacroPlatform): void {
  const target = record(value, "target");
  const kind = stringValue(target.kind, "target kind");
  if (target.platform !== platform) fail(`${platform} macro contains mismatched target identity`);
  if (kind === "global") {
    exactFields(target, ["kind", "platform"], "global target");
    return;
  }
  if (kind !== "window") fail(`unknown target kind '${kind}'`);
  if (platform === "windows") {
    exactFields(target, [
      "kind", "platform", "hwnd", "processId", "exeName", "exePath",
      "processStartedAt", "title",
    ], "windows window target");
    if (safeU64(target.hwnd, "target hwnd") === 0 || u32(target.processId, "target processId") === 0) {
      fail("Windows window target requires nonzero hwnd and processId");
    }
    nonemptyString(target.exeName, "Windows target exeName");
    nonemptyString(target.exePath, "Windows target exePath");
    nonemptyString(target.processStartedAt, "Windows target processStartedAt");
  } else {
    exactFields(target, [
      "kind", "platform", "windowId", "processId", "bundleId", "executablePath",
      "processStartedAt", "userSessionId", "title",
    ], "macos window target");
    if (u32(target.windowId, "target windowId") === 0 || u32(target.processId, "target processId") === 0) {
      fail("macOS window target requires nonzero windowId and processId");
    }
    nonemptyString(target.bundleId, "macOS target bundleId");
    nonemptyString(target.executablePath, "macOS target executablePath");
    nonemptyString(target.processStartedAt, "macOS target processStartedAt");
    nonemptyString(target.userSessionId, "macOS target userSessionId");
  }
  stringValue(target.title, "target title");
}

function validateTrigger(value: unknown, platform: MacroPlatform): void {
  const trigger = record(value, "trigger");
  const kind = stringValue(trigger.kind, "trigger kind");
  if (kind === "manual") {
    exactFields(trigger, ["kind"], "manual trigger");
  } else if (kind === "hotkey") {
    exactFields(trigger, ["kind", "combo"], "hotkey trigger");
    const combo = nonemptyString(trigger.combo, "hotkey combo");
    parseShortcut(combo, platform);
  } else if (kind === "gamepadButton") {
    exactFields(trigger, ["kind", "device", "button"], "gamepad trigger");
    if (trigger.device !== null) nonemptyString(trigger.device, "gamepad device");
    if (!GAMEPAD_BUTTONS.has(stringValue(trigger.button, "gamepad button"))) {
      fail("unsupported gamepad button");
    }
  } else {
    fail(`unknown trigger kind '${kind}'`);
  }
}

function validatePlayback(value: unknown): void {
  const { runUntilStopped = false, useCurrentPosition = false, ...required } = record(value, "playback");
  const playback = exactRecord(required, [
    "repeatCount", "durationMs", "initialDelayMs", "repeatDelayMs", "timingMode",
    "fixedStepDelayMs",
  ], "playback");
  booleanValue(useCurrentPosition, "playback useCurrentPosition");
  if (booleanValue(runUntilStopped, "playback runUntilStopped") && (playback.repeatDelayMs as number) < MIN_UNTIL_STOPPED_DELAY_MS) {
    fail(`a macro that runs until stopped needs at least ${MIN_UNTIL_STOPPED_DELAY_MS} ms between runs`);
  }
  if (u32(playback.repeatCount, "playback repeatCount") === 0) {
    fail("playback repeatCount must be at least 1");
  }
  if (playback.durationMs !== null && safeU64(playback.durationMs, "playback durationMs") === 0) {
    fail("playback durationMs must be positive when present");
  }
  safeU64(playback.initialDelayMs, "playback initialDelayMs");
  safeU64(playback.repeatDelayMs, "playback repeatDelayMs");
  safeU64(playback.fixedStepDelayMs, "playback fixedStepDelayMs");
  if (playback.timingMode !== "recorded" && playback.timingMode !== "fixed") {
    fail("unknown playback timingMode");
  }
}

async function validateStep(
  value: unknown,
  platform: MacroPlatform,
  index: number,
): Promise<string> {
  const step = record(value, `step ${index + 1}`);
  const type = stringValue(step.type, `step ${index + 1} type`);
  const base = ["type", "id", "enabled", "delayMs"];
  const id = nonemptyString(step.id, `step ${index + 1} id`);
  booleanValue(step.enabled, `step ${index + 1} enabled`);
  safeU64(step.delayMs, `step ${index + 1} delayMs`);
  if (type === "keyDown" || type === "keyUp") {
    exactFields(step, [...base, "key"], `${type} step`);
    validateKey(step.key, platform);
  } else if (type === "pointerMove") {
    exactFields(step, [...base, "position"], "pointerMove step");
    requireMacos(platform, type);
    await validatePointer(step.position);
  } else if (type === "buttonDown" || type === "buttonUp") {
    exactFields(step, [...base, "button", "position"], `${type} step`);
    requireMacos(platform, type);
    if (!MOUSE_BUTTONS.has(stringValue(step.button, "mouse button"))) fail("unknown mouse button");
    await validatePointer(step.position);
  } else if (type === "scroll") {
    exactFields(step, [...base, "position", "scroll"], "scroll step");
    requireMacos(platform, type);
    await validatePointer(step.position);
    validateScroll(step.scroll);
  } else if (type === "wait") {
    exactFields(step, [...base, "durationMs"], "wait step");
    safeU64(step.durationMs, "wait durationMs");
  } else {
    fail(`unknown step type '${type}'`);
  }
  return id;
}

function validateKey(value: unknown, platform: MacroPlatform): void {
  const key = record(value, "native key");
  if (key.platform !== platform) fail(`${platform} macro contains mismatched native key identity`);
  if (platform === "windows") {
    exactFields(key, ["platform", "vk", "scanCode", "extended", "label"], "windows key");
    u16(key.vk, "key vk");
    u16(key.scanCode, "key scanCode");
    booleanValue(key.extended, "key extended");
  } else {
    exactFields(key, ["platform", "keyCode", "label"], "macos key");
    u16(key.keyCode, "key keyCode");
  }
  nonemptyString(key.label, "key label");
}

async function validatePointer(value: unknown): Promise<void> {
  const pointer = exactRecord(value, ["space", "x", "y", "topology"], "pointer position");
  if (pointer.space !== "macosQuartzGlobalPoints") fail("unknown pointer space");
  schemaV2FiniteNumber(numberValue(pointer.x, "pointer x"), "pointer x");
  schemaV2FiniteNumber(numberValue(pointer.y, "pointer y"), "pointer y");
  const topology = exactRecord(pointer.topology, ["fingerprint", "displays"], "display topology");
  const fingerprint = stringValue(topology.fingerprint, "topology fingerprint");
  if (!Array.isArray(topology.displays)) fail("topology displays must be an array");
  const displays = topology.displays.map((value, index) => {
    const display = exactRecord(value, [
      "displayId", "main", "bounds", "pixelsWide", "pixelsHigh",
      "pointsToPixelsX", "pointsToPixelsY",
    ], `display ${index + 1}`);
    const bounds = exactRecord(display.bounds, ["x", "y", "width", "height"], "display bounds");
    return {
      displayId: schemaV2U32(numberValue(display.displayId, "displayId"), "displayId"),
      main: booleanValue(display.main, "display main"),
      bounds: {
        x: schemaV2FiniteNumber(numberValue(bounds.x, "bounds.x"), "bounds.x"),
        y: schemaV2FiniteNumber(numberValue(bounds.y, "bounds.y"), "bounds.y"),
        width: schemaV2FiniteNumber(numberValue(bounds.width, "bounds.width"), "bounds.width"),
        height: schemaV2FiniteNumber(numberValue(bounds.height, "bounds.height"), "bounds.height"),
      },
      pixelsWide: schemaV2U32(numberValue(display.pixelsWide, "pixelsWide"), "pixelsWide"),
      pixelsHigh: schemaV2U32(numberValue(display.pixelsHigh, "pixelsHigh"), "pixelsHigh"),
      pointsToPixelsX: schemaV2FiniteNumber(numberValue(display.pointsToPixelsX, "pointsToPixelsX"), "pointsToPixelsX"),
      pointsToPixelsY: schemaV2FiniteNumber(numberValue(display.pointsToPixelsY, "pointsToPixelsY"), "pointsToPixelsY"),
    };
  });
  await createSchemaV2DisplayTopology(displays, fingerprint);
}

function validateScroll(value: unknown): void {
  const scroll = exactRecord(value, [
    "axis", "unit", "delta", "precise", "directionInvertedFromDevice", "phase",
    "momentumPhase", "support",
  ], "scroll");
  if (scroll.axis !== "vertical" && scroll.axis !== "horizontal") fail("unknown scroll axis");
  if (scroll.unit !== "line" && scroll.unit !== "pixel") fail("unknown scroll unit");
  schemaV2FiniteNumber(numberValue(scroll.delta, "scroll delta"), "scroll delta");
  booleanValue(scroll.precise, "scroll precise");
  booleanValue(scroll.directionInvertedFromDevice, "scroll directionInvertedFromDevice");
  if (!PHASES.has(stringValue(scroll.phase, "scroll phase"))) fail("unknown scroll phase");
  if (!PHASES.has(stringValue(scroll.momentumPhase, "scroll momentumPhase"))) {
    fail("unknown scroll momentumPhase");
  }
  const support = record(scroll.support, "scroll support");
  const status = stringValue(support.status, "scroll support status");
  if (status === "supported") exactFields(support, ["status"], "scroll support");
  else if (status === "unverified" || status === "unsupported") {
    exactFields(support, ["status", "reason"], "scroll support");
    stringValue(support.reason, "scroll support reason");
  } else fail("unknown scroll support status");
}

function scanJson(raw: string): ParsedJsonMetadata["numberLexemes"] {
  let index = 0;
  const numberLexemes: ParsedJsonMetadata["numberLexemes"] = [];
  const whitespace = () => { while (/\s/.test(raw[index] ?? "")) index += 1; };
  const jsonString = (): string => {
    const start = index++;
    let escaped = false;
    while (index < raw.length) {
      const character = raw[index++];
      if (!escaped && character === '"') return JSON.parse(raw.slice(start, index)) as string;
      if (!escaped && character === "\\") escaped = true;
      else escaped = false;
    }
    fail("unterminated JSON string");
  };
  const value = (path: Array<string | number>): void => {
    whitespace();
    if (raw[index] === "{") {
      index += 1;
      const fields = new Set<string>();
      whitespace();
      while (raw[index] !== "}") {
        const field = jsonString();
        if (fields.has(field)) fail(`duplicate object field '${field}'`);
        fields.add(field);
        whitespace();
        index += 1;
        value([...path, field]);
        whitespace();
        if (raw[index] === ",") { index += 1; whitespace(); }
        else break;
      }
      index += 1;
    } else if (raw[index] === "[") {
      index += 1;
      whitespace();
      let itemIndex = 0;
      while (raw[index] !== "]") {
        value([...path, itemIndex]);
        itemIndex += 1;
        whitespace();
        if (raw[index] === ",") { index += 1; whitespace(); }
        else break;
      }
      index += 1;
    } else if (raw[index] === '"') {
      jsonString();
    } else {
      const start = index;
      while (index < raw.length && !/[\s,}\]]/.test(raw[index])) index += 1;
      const token = raw.slice(start, index);
      if (/^-?\d/.test(token)) numberLexemes.push({ path, raw: token });
    }
  };
  value([]);
  return numberLexemes;
}

export function validateIntegerLexemes(
  numberLexemes: ParsedJsonMetadata["numberLexemes"],
): void {
  for (const number of numberLexemes) {
    if (isUnsignedIntegerPath(number.path) && !/^(?:0|[1-9]\d*)$/.test(number.raw)) {
      fail(`${number.path.join(".")} must use an unsigned integer JSON token`);
    }
  }
}

function isUnsignedIntegerPath(path: Array<string | number>): boolean {
  const key = path.join("/");
  if (key === "schemaVersion") return true;
  if (/^target\/(?:hwnd|windowId|processId)$/.test(key)) return true;
  if (/^playback\/(?:repeatCount|durationMs|initialDelayMs|repeatDelayMs|fixedStepDelayMs)$/.test(key)) {
    return true;
  }
  if (/^steps\/\d+\/(?:delayMs|durationMs)$/.test(key)) return true;
  if (/^steps\/\d+\/key\/(?:vk|scanCode|keyCode)$/.test(key)) return true;
  return /^steps\/\d+\/position\/topology\/displays\/\d+\/(?:displayId|pixelsWide|pixelsHigh)$/.test(key);
}

function exactRecord(value: unknown, fields: readonly string[], context: string): Record<string, unknown> {
  const object = record(value, context);
  exactFields(object, fields, context);
  return object;
}

function exactFields(object: Record<string, unknown>, fields: readonly string[], context: string): void {
  for (const field of fields) if (!(field in object)) fail(`${context} is missing '${field}'`);
  const allowed = new Set(fields);
  const unknown = Object.keys(object).find((field) => !allowed.has(field));
  if (unknown) fail(`unknown field '${unknown}' in ${context}`);
}

function record(value: unknown, context: string): Record<string, unknown> {
  if (typeof value !== "object" || value === null || Array.isArray(value)) fail(`${context} must be an object`);
  return value as Record<string, unknown>;
}
function stringValue(value: unknown, field: string): string {
  if (typeof value !== "string") fail(`${field} must be a string`);
  return value;
}
function nonemptyString(value: unknown, field: string): string {
  const result = stringValue(value, field);
  if (!result.trim()) fail(`${field} must be nonempty`);
  return result;
}
function booleanValue(value: unknown, field: string): boolean {
  if (typeof value !== "boolean") fail(`${field} must be a boolean`);
  return value;
}
function numberValue(value: unknown, field: string): number {
  if (typeof value !== "number") fail(`${field} must be a number`);
  return value;
}
function u16(value: unknown, field: string): number {
  return schemaV2U16(numberValue(value, field), field);
}
function u32(value: unknown, field: string): number {
  return schemaV2U32(numberValue(value, field), field);
}
function safeU64(value: unknown, field: string): number {
  return schemaV2JsonSafeU64(numberValue(value, field), field);
}
function macroPlatform(value: unknown, field: string): MacroPlatform {
  if (value !== "windows" && value !== "macos") fail(`${field} is unknown`);
  return value;
}
function timestamp(value: unknown, field: string): bigint {
  const text = stringValue(value, field);
  const match = /^(\d{4})-(\d{2})-(\d{2})T(\d{2}):(\d{2}):(\d{2})(?:\.(\d{1,9}))?(?:Z|([+-])(\d{2}):(\d{2}))$/.exec(text);
  if (!match) {
    fail(`${field} must be an RFC 3339 timestamp`);
  }
  const [
    , yearText, monthText, dayText, hourText, minuteText, secondText, fractionText,
    offsetSign, offsetHourText, offsetMinuteText,
  ] = match;
  const year = Number(yearText);
  const month = Number(monthText);
  const day = Number(dayText);
  const leapYear = year % 4 === 0 && (year % 100 !== 0 || year % 400 === 0);
  const daysInMonth = month === 2
    ? (leapYear ? 29 : 28)
    : [4, 6, 9, 11].includes(month)
      ? 30
      : month >= 1 && month <= 12
        ? 31
        : 0;
  if (
    day < 1 || day > daysInMonth || Number(hourText) > 23 ||
    Number(minuteText) > 59 || Number(secondText) > 59 ||
    (offsetHourText !== undefined && Number(offsetHourText) > 23) ||
    (offsetMinuteText !== undefined && Number(offsetMinuteText) > 59)
  ) {
    fail(`${field} must be an RFC 3339 timestamp`);
  }
  const parsed = Date.parse(text);
  if (!Number.isFinite(parsed)) fail(`${field} must be an RFC 3339 timestamp`);
  const baseMilliseconds = Date.parse(
    `${yearText}-${monthText}-${dayText}T${hourText}:${minuteText}:${secondText}Z`,
  );
  const fractionNanoseconds = BigInt((fractionText ?? "").padEnd(9, "0"));
  const offsetMinutes = offsetSign === undefined
    ? 0
    : (Number(offsetHourText) * 60 + Number(offsetMinuteText)) * (offsetSign === "+" ? 1 : -1);
  return BigInt(baseMilliseconds) * 1_000_000n + fractionNanoseconds -
    BigInt(offsetMinutes) * 60_000_000_000n;
}
function requireMacos(platform: MacroPlatform, type: string): void {
  if (platform !== "macos") fail(`${platform} macro contains macos ${type} step`);
}
function fail(message: string): never {
  throw new Error(`schema v2 import is invalid: ${message}`);
}
