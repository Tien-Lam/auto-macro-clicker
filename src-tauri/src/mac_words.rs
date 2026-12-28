//! What a person reads when something goes wrong with the chosen window on a Mac.
//! The native code names the exact check that failed, which helps only a developer.

/// The first group with a matching text wins, so a closed window is told apart from
/// one that only lost the focus.
const REASONS: &[(&str, &[&str])] = &[
    (
        "Accessibility is turned off for this app in System Settings",
        &[
            "AX error -25211",
            "permission is not granted",
            "macOS Event Posting permission is unavailable",
            "macOS Accessibility target control is unavailable",
        ],
    ),
    (
        "The chosen window was closed or hidden, or it can’t be reached",
        &[
            "AX error -25202",
            "selected Core Graphics window is no longer available",
            "selected window is no longer visible",
            "retained Accessibility window is absent",
            "retained macOS target process identity changed",
            "macOS target process identity is incomplete",
            "current macOS target process identity does not match",
        ],
    ),
    // A closed app gives this error, and so does an open one that answers too late.
    (
        "The chosen window did not answer, because it was closed or your Mac is very busy",
        &["AX error -25204"],
    ),
    (
        "The chosen window could not be brought to the front",
        &[
            "macOS exact-window focus verification failed",
            "macOS exact-window focus operation exceeded",
            "macOS exact-window focus expired",
            "macOS did not make the exact selected window",
            "macOS refused the target application activation",
            "macOS refused target activation",
            "AXRaise was refused",
        ],
    ),
    (
        "The chosen window was no longer in front",
        &[
            "retained macOS target Accessibility correlation is no longer exact",
            "selected macOS target application is no longer active",
            "selected macOS target window is no longer exactly focused",
        ],
    ),
    (
        "Two windows of the chosen app are in exactly the same place",
        &[
            "retained macOS target Accessibility correlation became ambiguous",
            "Core Graphics window correlation is ambiguous",
        ],
    ),
    (
        "Something else was in front of that place in the chosen window",
        &[
            "covered by a different on-screen surface",
            "macOS pointer destination belongs to a different",
            "macOS pointer destination has no inspectable",
        ],
    ),
    (
        "That place is in a password field, a menu or a dialog",
        &["macOS pointer destination is protected"],
    ),
    (
        "An app is protecting what you type",
        &[
            "Secure Event Input is active",
            "Secure Input prevents macOS playback",
        ],
    ),
    (
        "Your screens are not arranged as they were when this was recorded",
        &[
            "macOS pointer topology changed",
            "macOS display topology changed",
            "macOS pointer action point is outside",
            "macOS pointer position is outside",
            "macOS pointer action point maps to more",
            "macOS pointer position maps to overlapping",
        ],
    ),
    (
        "The mouse was moved while a click was due",
        &[
            "macOS cursor was displaced",
            "macOS cursor readback did not match",
        ],
    ),
    (
        "Your Mac took too long to check the chosen window",
        &[
            "macOS pointer validation exceeded",
            "main-thread operation timed out",
        ],
    ),
    (
        "The window has to be chosen again, because your Mac slept, was locked or changed user",
        &[
            "saved macOS target is stale",
            "macOS target selection is stale",
            "macOS target selection changed during focus",
            "saved macOS target belongs to a different login session",
        ],
    ),
    (
        "Your screen was locked, or another user signed in",
        &["the active macOS GUI session is unavailable"],
    ),
    (
        "It could not be checked where the last key or click went",
        &["macOS post was issued but destination observation"],
    ),
    (
        STOPPED,
        &[
            "macOS playback was cancelled",
            "macOS pointer action was cancelled",
            "macOS target operation was cancelled",
            "main-thread operation was cancelled",
        ],
    ),
];

const STOPPED: &str = "The run was stopped or paused in the middle of a step";
const CLEANUP: &str = "macOS held-input cleanup is unverified";

fn reason(error: &str) -> Option<&'static str> {
    REASONS
        .iter()
        .find(|(_, texts)| texts.iter().any(|text| error.contains(text)))
        .map(|(words, _)| *words)
}

/// An error about the window while nothing runs. A text it does not know stays as it is.
pub(crate) fn window_error(error: String) -> String {
    reason(&error).map_or(error, |words| format!("{words}."))
}

/// Whether a step only ended because the run was stopped, with all input let go.
#[cfg_attr(not(feature = "macos-final-candidate"), allow(dead_code))]
pub(crate) fn is_plain_stop(error: &str) -> bool {
    !error.contains(CLEANUP) && reason(error) == Some(STOPPED)
}

/// Why a run ended. It says that input was let go only when that is certain.
#[cfg_attr(not(feature = "macos-final-candidate"), allow(dead_code))]
pub(crate) fn run_error(error: String) -> String {
    let (cause, held) = match error.find(CLEANUP) {
        Some(at) => (error[..at].trim_end_matches("; ").to_string(), true),
        None => (error, false),
    };
    if !held {
        return match reason(&cause) {
            Some(words) => {
                format!("{words}, so every key and button was let go and the run ended.")
            }
            None => cause,
        };
    }
    const HELD: &str = "A key or button may still be held down. Press the stop keys to let it go.";
    match reason(&cause) {
        Some(words) => format!("{words}, so the run ended. {HELD}"),
        // It may say that everything was let go, which is not so.
        None => HELD.into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_known_text_is_still_in_the_native_code() {
        // Rust can break a long text over two lines, but not inside its quotes.
        let native = [
            include_str!("macos_impl.rs"),
            include_str!("macos_playback.rs"),
            include_str!("visual_capture.rs"),
            include_str!("lifecycle.rs"),
        ]
        .concat();
        for text in REASONS.iter().flat_map(|(_, texts)| *texts) {
            // The number of an error is only known when it happens.
            if !text.starts_with("AX error") {
                assert!(native.contains(text), "{text}");
            }
        }
        assert!(native.contains("failed with AX error {}"));
        assert!(native.contains(CLEANUP));
    }

    #[test]
    fn a_closed_window_and_a_lost_focus_are_told_apart() {
        assert_eq!(
            run_error("macOS exact-window focus verification failed: AXFocusedWindow failed with AX error -25202".into()),
            "The chosen window was closed or hidden, or it can’t be reached, so every key and button was let go and the run ended."
        );
        assert_eq!(
            run_error(
                "retained macOS target Accessibility correlation is no longer exact".into()
            ),
            "The chosen window was no longer in front, so every key and button was let go and the run ended."
        );
        assert_eq!(
            window_error("AXWindows failed with AX error -25204".into()),
            "The chosen window did not answer, because it was closed or your Mac is very busy."
        );
    }

    #[test]
    fn input_that_may_still_be_held_is_never_called_let_go() {
        let cleanup = format!("{CLEANUP} and new playback is blocked: timed out");
        for error in [
            cleanup.clone(),
            format!("AXWindows failed with AX error -25204; {cleanup}"),
            format!("every key and button was let go and the run ended.; {cleanup}"),
        ] {
            let words = run_error(error);
            assert!(words.contains("may still be held down"), "{words}");
            assert!(!words.contains("was let go"), "{words}");
        }
    }

    #[test]
    fn only_a_stop_that_let_everything_go_needs_no_words() {
        let stop = "main-thread operation was cancelled before it started";
        assert!(is_plain_stop(stop));
        assert!(!is_plain_stop(&format!("{stop}; {CLEANUP}")));
        assert!(!is_plain_stop("AXWindows failed with AX error -25204"));
    }

    #[test]
    fn an_unknown_error_is_kept() {
        assert_eq!(window_error("disk is full".into()), "disk is full");
        assert_eq!(run_error("disk is full".into()), "disk is full");
    }
}
