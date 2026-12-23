import type { VisualRect } from "../visual-conditions";
import type { Detector } from ".";
import { ChanceDetectorEditor } from "./chance-editor";
import { ImageDetectorEditor } from "./image-editor";

/** `area` is the screen area currently entered in the conditions panel. */
export function DetectorEditor({ detector, area, onChange }: { detector: Detector; area: VisualRect; onChange: (detector: Detector) => void }) {
  switch (detector.kind) {
    case "image": return <ImageDetectorEditor detector={detector} area={area} onChange={onChange} />;
    case "chance": return <ChanceDetectorEditor detector={detector} onChange={onChange} />;
  }
}
