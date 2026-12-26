# Auto Macro Clicker

Auto Macro Clicker records what you do with the mouse and keyboard and plays it back.
It can also click one spot again and again, and look at the screen to decide what to do next.
It is a desktop app for Windows, built with Tauri 2, Rust and React.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/macro-dark.png">
  <img alt="A macro page: the steps from top to bottom, with a check that waits for a color, and its settings on the right" src="docs/images/macro-light.png">
</picture>

## What it can do

- **Click for you.** Any mouse button, single or double, where the pointer is or at a fixed spot, for a number of clicks or until you stop it. No recording needed.
- **Record and replay.** Do it once, then change, move, turn off or delete single steps, or record more in between.
- **Build step by step.** Add clicks, typed text, key presses, scrolling and waits.
- **Look at the screen.** Check for a picture, a color, how full a bar is, some words or a number. Wait until it appears or goes away, and click where it was found. Reading happens on your PC, in English.
- **Repeat and decide.** Repeat steps, remember values, jump ahead, skip or stop, also by chance.
- **Start it your way.** The Start button, a keyboard shortcut, a gamepad button, or the clock while the app is open.
- **Try it safely.** Walk through a macro and choose what each check finds, without a click being sent.
- **Take things back.** Changes save by themselves, with undo. Deleted macros and thrown-away recordings are kept for 30 days.

`Ctrl+Alt+Esc` stops everything, from any app.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/home-dark.png">
  <img alt="Home: the list of macros, each with a sentence that says what it does and what starts it" src="docs/images/home-light.png">
</picture>

The [user guide](docs/USER_GUIDE.md) explains each part, and [what the app can't do](docs/USER_GUIDE.md#limits).

## Where it runs

| System | State |
| --- | --- |
| Windows, 64-bit | Supported. |
| Mac with Apple silicon, macOS 14 or newer | Not supported or published yet. You can build it for your own Mac. It records, edits and plays macros in a window you choose, but has no "Click for me", shortcuts or schedules. [More about the Mac version](docs/USER_GUIDE.md#on-a-mac). |
| Intel Mac, Linux | Not supported. |

Published versions appear under [Releases](https://github.com/Tien-Lam/auto-macro-clicker/releases). If there is none for your system, build the app yourself.

## Build it

On Windows you need:

- [Bun](https://bun.sh) 1.3.14
- [Rust](https://rustup.rs). The repository chooses the version.
- Visual Studio 2022 C++ build tools
- [CMake](https://cmake.org/download/) 3.22 or newer on `PATH`

```powershell
bun install --frozen-lockfile
bun run dev      # start the app while you work on it
bun run build    # make the installer
```

The first build downloads and compiles the text reader, which takes several minutes longer.
The installer is written to `src-tauri/target/release/bundle/nsis/`. It is not code-signed, so Windows can warn about it.
If the build stops, see [Windows distribution](docs/WINDOWS_DISTRIBUTION.md#build-outputs).

On a Mac, use the [local native build](docs/MACOS_DISTRIBUTION.md#local-native-development-build). `bun run build` makes an app there that can't record or play.

## Work on it

```powershell
bun run lint
bun run test
```

[Testing](docs/TESTING.md) explains each kind of test and the checks that need a real desktop. [AGENTS.md](AGENTS.md) has the repository map, safety rules and conventions.

## Documentation

| Document | What it covers |
| --- | --- |
| [User guide](docs/USER_GUIDE.md) | Using the app, and its limits |
| [Macro schema](docs/macro-schema.md) | The JSON files, imports and compatibility |
| [Testing](docs/TESTING.md) and [native input acceptance](docs/native-input-acceptance.md) | Automated tests and live checks |
| [Accessibility](docs/ACCESSIBILITY.md) | The WCAG 2.2 AA baseline and manual review |
| [Windows distribution](docs/WINDOWS_DISTRIBUTION.md) and [installer acceptance](docs/windows-installer-acceptance.md) | Building, signing and releasing |
| [macOS distribution](docs/MACOS_DISTRIBUTION.md) and [compatibility plan](docs/MACOS_COMPATIBILITY_PLAN.md) | The Mac build and what is left before support |
| [Security](SECURITY.md) | Supported targets, dependency alerts and privacy |
| [GitHub workflow](docs/GITHUB_WORKFLOW.md) | Issues, pull requests and documentation rules |

Work is tracked in [GitHub Issues](https://github.com/Tien-Lam/auto-macro-clicker/issues) and on the [project board](https://github.com/users/Tien-Lam/projects/4). Older plans and history are in the [Linear migration index](docs/linear-migration/README.md).
