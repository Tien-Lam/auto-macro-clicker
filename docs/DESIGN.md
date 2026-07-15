# Interface Design

Auto Macro Clicker uses a compact desktop-workbench direction: the macro library stays on the left, the active timeline owns the center, and playback/trigger configuration stays in a persistent inspector on the right. The interface should feel precise and calm rather than decorative, with native-input safety controls always visible.

## Visual system

- Spacing follows a compact 4/8/12/16/24 px rhythm. Dense step rows use the smaller intervals; panel separation uses the larger intervals.
- System UI fonts keep the Windows bundle lightweight. Tight heading letter spacing and stronger weights establish hierarchy without oversized type.
- A violet accent identifies selection and primary execution actions. Teal identifies recording and input-step imagery. Rose is reserved for destructive actions and failures.
- Panels use subtle tonal separation, compact 6–8 px radii, and one-pixel borders. Elevation is reserved for overlays; selected timeline rows use both border and surface changes so state is not communicated by color alone.
- Shared buttons, fields, segmented controls, cards, empty states, and focus rings use the same tokens from `src/styles.css`.

## Themes and interaction

Light, dark, and OLED themes share the same semantic variables and interaction hierarchy. The user's choice is stored locally and restored before normal editing begins. All interactive controls expose visible keyboard focus, disabled state, and hover/active feedback.

At the minimum 1040×680 window size, tool groups wrap rather than overflow, timeline rows keep their actions inside the panel, and the timeline remains scrollable. Primary Record and Run controls stay in the top transport; step refinement actions stay adjacent to the timeline.
