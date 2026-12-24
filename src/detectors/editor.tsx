import type { ScreenPickerAccess } from "../screen-picker";
import type { VisualRect } from "../visual-conditions";
import type { Detector } from ".";
import { BarDetectorEditor } from "./bar-editor";
import { ChanceDetectorEditor } from "./chance-editor";
import { ImageDetectorEditor } from "./image-editor";
import { PixelDetectorEditor } from "./pixel-editor";
import { NumberDetectorEditor } from "./number-editor";
import { TextDetectorEditor } from "./text-editor";
import { VariableDetectorEditor } from "./variable-editor";

/** `area` is the screen area currently entered in the conditions panel. */
export function DetectorEditor({ detector, area, picker, onChange }: { detector: Detector; area: VisualRect; picker: ScreenPickerAccess; onChange: (detector: Detector) => void }) {
  switch (detector.kind) {
    case "image": return <ImageDetectorEditor detector={detector} area={area} onChange={onChange} />;
    case "chance": return <ChanceDetectorEditor detector={detector} onChange={onChange} />;
    case "pixel": return <PixelDetectorEditor detector={detector} area={area} picker={picker} onChange={onChange} />;
    case "bar": return <BarDetectorEditor detector={detector} area={area} picker={picker} onChange={onChange} />;
    case "text": return <TextDetectorEditor detector={detector} area={area} picker={picker} onChange={onChange} />;
    case "number": return <NumberDetectorEditor detector={detector} area={area} picker={picker} onChange={onChange} />;
    case "variable": return <VariableDetectorEditor detector={detector} onChange={onChange} />;
  }
}
