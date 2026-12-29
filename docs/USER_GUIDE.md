# User guide

This guide describes the Windows app. The [Mac version](#on-a-mac) does less.

- [Make a macro](#make-a-macro)
- [Choose where it plays](#choose-where-it-plays)
- [Choose what starts it](#choose-what-starts-it)
- [Change the steps](#change-the-steps)
- [Look at the screen](#look-at-the-screen)
- [Run and stop](#run-and-stop)
- [Get something back](#get-something-back)
- [Files](#files)
- [Limits](#limits)
- [On a Mac](#on-a-mac)

## Make a macro

Home lists your macros. Each has a sentence that says what it does and what starts it. You can search the list, sort it, and filter it by favorites and tags. There are three ways to make a macro:

- **Click for me** clicks one spot again and again. Choose the button, single or double click, how often, where, and when it ends. At first it clicks wherever your pointer is, 10 times a second, until you stop it.
- **Record what I do** records your mouse and keyboard. Do the task once, come back to the app and press **Finish**. Clicks in this app and the switch back to it are left out. `Ctrl+Alt+Esc` also ends a recording and keeps it.
- **Build one step by step** starts with an empty macro.

A macro page starts with the macro as a sentence. Choose a marked word to change it. More settings are under **About this macro**: a countdown, uneven timing or position, a time limit, a pause between repeats, the same wait before every step, and clicking where your pointer is.

## Choose where it plays

- **A chosen window.** The app brings that window to the front before it sends anything, and stops if you switch to another app. A minimized window is restored first.
- **Whichever window is in front.** Keys go to the front window and clicks go to the recorded places on the screen. Nothing checks where they land. The app never switches to this by itself.

A chosen window belongs to the program that was open at the time. After you close and reopen the program, choose the window again.

## Choose what starts it

| Start | How it works |
| --- | --- |
| The Start button | Only you start it, from the app. |
| A keyboard shortcut | Press to start and again to stop, press to start only, or run only while held. |
| A gamepad button | The same three choices, on any connected gamepad. |
| The clock | Every day at a set time, or again and again at an interval. It needs a chosen window. |

- A new choice counts only after you turn it on. Until then the old one stays.
- A shortcut counts once per press. Release its key before you use it again. While a plain key is a shortcut, it no longer types anything.
- If another app already uses a shortcut, only that shortcut stays off, and the app says so. Choose another one.
- Keys that a macro sends never work as a "start and stop" or "while held" shortcut, and a macro can't start itself again. A macro can start another one by pressing that macro's plain start shortcut as its last input. The other macro starts once the first has finished, unless the first was stopped or failed.
- If you press a shortcut within half a second of a macro sending the same key, the press can be ignored. A run that lasts while you hold a key ends early if the macro sends that key.
- If you stop a macro with its own shortcut while it holds Ctrl, Alt, Shift or Win, and you keep the shortcut's key down, wait about a second before you use it again.
- The clock works only while the app is open. A start is skipped, not made up later, if the app is busy or the computer was asleep. Home shows the skipped starts.

## Change the steps

Steps run from top to bottom. Choose one to change it in the side panel. You can drag steps, turn them off, add one anywhere, or record more at the end, after a step, or in place of others. **Select** lets you change several at once: repeat, duplicate, copy, record over, change waits, turn off or delete. **Find a step** appears once a macro has 10 steps.

Changes save a moment after you make them, and the top of the page says **Saving…** until then. Closing the app saves them first. A change that can't be saved, such as a repeat without an end, stays on the screen with the reason, and the last good version is kept. Copied steps can be pasted into another macro and don't take their checks along. **Make a copy** of a whole macro keeps the checks and starts only with the Start button.

- **Type text** types its characters whatever the keyboard layout is. It waits 50 ms after each one unless you change that. With shorter waits, some apps, such as Notepad, lose or repeat characters. A new line presses Enter and a tab presses Tab. Some games and remote desktops ignore typed characters. Use key steps there.
- **Press a key** can hold Ctrl, Shift, Alt or Win with it. `Ctrl+Alt+Esc` is not allowed.
- **Repeat some steps** repeats up to a number of times. Repeats can be inside each other, and a check can leave one early.
- **Remember a value** sets a number or text, or adds to a number. Values start empty each time the macro starts.

> [!WARNING]
> Text in a macro is stored and exported as readable text. Don't use it for passwords.

**Walk through** shows what a macro would do, step by step. You choose what each check finds. Nothing is clicked, typed, saved or read from the screen. It can't tell whether a place is right or whether the window accepts input. A very long walk is cut off and says so.

## Look at the screen

A check happens before a step and decides whether to do it, skip it, jump ahead, leave a repeat or stop the macro.

| Check | What to know |
| --- | --- |
| A picture | You mark it on the screen. It is found only at the same size and rotation. |
| A color | At one spot, or anywhere in an area. |
| How full a bar is | For health and progress bars. |
| Some words, or a number | Read on your PC, in English. Small text beside much larger text can be missed, and a zero with a slash or dot is now and then misread. |
| A remembered value | Compares what a step or another check remembered. |
| Chance | Decides at random, with the percentage you set. |

- A check can look once, or wait until something is there or gone. You set how long it waits and what happens after that.
- Every check that reads the screen can also give the place to click, with a shift across and down.
- Areas, points and colors can be picked from the screen with a magnifier, by mouse or keyboard.
- **Check the screen now** tries a check without clicking.
- Checks see only what is visible, including windows that cover others. If the screen can't be read, the macro stops.
- Before the press of a recorded click, a check can skip the whole click: the press, its release, and the second press of a double-click. Checks from before version 1.3.1 may skip only the press, and the button is then still let go later. Such a check says **Skip only the press**. Choose **Skip the whole click** to change it.

## Run and stop

While a macro runs, a strip on every screen shows its name, its step, **Pause** and **Stop**.

- `Ctrl+Alt+Esc` stops everything, from any app, and lets go of all keys and buttons. After that, nothing starts by the clock until you allow it again, even after a restart.
- If another app uses `Ctrl+Alt+Esc`, Start and Record stay off until it works.
- While a run plays in a chosen window, you can look at this app. The run waits and goes on when you return to that window. If the macro is holding a key or button at that moment, it lets go and ends instead.
- Only one macro runs at a time, and never during a recording.

If Start is off, the page says why. **Is everything ready?** lists all that needs your attention.

## Get something back

- **Undo** goes back up to 100 changes per macro, until the app closes. It restores the name, window, start, settings, steps and checks, but not notes, tags or favorites. The start is left off if another macro uses it by then.
- **Recently removed**, under **Files and settings**, keeps deleted macros and thrown-away recordings for 30 days.
- **Earlier versions**, on the macro page, keeps the last 20 sets of steps that a recording replaced.
- If the app closed before a change was saved, Home offers to bring it back or throw it away. **Undo** offers a change again that you just threw away. If the macro has changed or is gone by then, you can only save the change to a file.

## Files

Macros stay on your computer. Uninstalling the app keeps them, unless you tick **Delete the application data**.

- **Export** on a macro page saves one macro. Choose **Complete file** to keep its checks and pictures.
- **Export all**, under **Files and settings**, saves every macro with its checks and pictures. **Export with tags** adds tags and favorites. **Export raw data** saves everything exactly as stored, also what this version can't read, but without checks.
- **Import a file** shows what is in the file first. Imported macros are always new copies and start only with the Start button. Choose their windows again.
- Macros made with a newer version or on another system are kept unchanged, and can be exported but not run.

> [!WARNING]
> An exported file can show what you typed and parts of your screen. Share it only with people you trust.

The [macro schema](macro-schema.md) describes the file formats.

## Limits

- **No input in the background.** The window has to be in front. If Windows refuses to bring it there, nothing is sent.
- **Apps that run as administrator.** Windows blocks input to them unless Auto Macro Clicker runs as administrator too. That is not guaranteed to work. Secure screens, such as sign-in, are always blocked.
- **Covered or moved places.** With a chosen window, a click stops the run if something else covers its place. Uncover it, check the place and start again.
- **Fast clickers.** Each click takes time to check, so very short intervals run slower than the number says. If the pointer jumps to another window at the same instant, one click can land there.
- At most 256 macros can have a shortcut, and a macro can have at most 32 checks.
- There is no scripting, cloud sync or simulated gamepad.

## On a Mac

The Mac version is still being tested. It is not signed or published, so you have to [build it yourself](MACOS_DISTRIBUTION.md#local-native-development-build) on a Mac with Apple silicon and macOS 14 or newer.

What works:

- **Click for me** clicks or double-clicks in one chosen window: at one spot or where your pointer is, until you stop it, for a number of clicks or for some time. To choose a spot, point at it for five seconds.
- Record and play in one chosen window. macOS asks for Input Monitoring to record and for Accessibility to play.
- Copy, paste, duplicate, undo and change waits. Set the number of runs, a start delay and a pause between runs.
- **Things to look at** lists steps that look wrong, and **Walk through** shows what one run would do, without clicking or typing.
- Check for a picture, a color, how full a bar is, or chance. This needs Screen Recording. Areas are typed as numbers.
- `Control+Option+Escape` stops everything. With Stage Manager on, a run moves this app aside, so these keys are the quickest way to stop.

What is different:

- Press **Save** to keep changes, and **Save checks** to keep checks. They don't save by themselves.
- Choose the window again each time you open a macro. The list shows the titles of the windows. If Stage Manager has set several windows of one app aside, their titles can be missing: Shift-click one to show it, then refresh the list.
- When it clicks where your pointer is, the clicks start once the pointer is over the chosen window. They go where the pointer goes and can skip a moment while the mouse moves quickly. The run ends when the pointer leaves the window.
- While this app is in front, a run waits, and it goes on when you return to the chosen window. **Carry on** after **Pause** brings that window back for you. It can't wait in the middle of a drag, while it holds a key and does something else, or during a check: then it lets go and ends.
- There are no shortcuts, gamepad buttons, clock, typed text, repeats or remembered values. Checks can't read words or numbers, or give the place to click.
- Clicks at a fixed place work only while your screens are arranged as they were when you recorded or chose the spot. Moving the mouse ends such a run. If it clicks too often to reach **Pause**, press `Control+Option+Escape`.
- Macros made on Windows can be viewed and exported, but not run.

Intel Macs and several displays are untested.
