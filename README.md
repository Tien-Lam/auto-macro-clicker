# Auto Macro Clicker

Auto Macro Clicker records what you do with the mouse and keyboard and plays it back.
It can also click one spot again and again, and look at the screen to decide what to do next.
It is a desktop app for Windows, with a smaller [Mac version](#on-a-mac) that you build yourself. It is made with Tauri 2, Rust and React.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/macro-dark.png">
  <img alt="A macro page: the steps from top to bottom, with a check that waits for a color, and its settings on the right" src="docs/images/macro-light.png">
</picture>

## Download

**[Download the latest version for Windows](https://github.com/Tien-Lam/auto-macro-clicker/releases/latest)** (64-bit). Take the file that ends in `-setup.exe`. It installs for your user only and doesn't need administrator rights.

The installer is not code-signed, so Windows will probably warn you. The release notes explain how to check the file first.

## What it can do

This list describes the Windows app. The Mac version does [part of it](#on-a-mac).

- **Click for you.** Any mouse button, single or double, where the pointer is or at a fixed spot, for a number of clicks or until you stop it. No recording needed.
- **Record and replay.** Do it once, then change, move, turn off or delete single steps, or record more in between.
- **Build step by step.** Add clicks, typed text, key presses, scrolling and waits.
- **Look at the screen.** Check for a picture, a color, how full a bar is, some words or a number. Wait until it appears or goes away, and click where it was found. Reading happens on your PC, in English.
- **Repeat and decide.** Repeat steps, remember values, jump ahead, skip or stop, also by chance.
- **Start it your way.** The Start button, a keyboard shortcut, a gamepad button, or the clock while the app is open.
- **Try it safely.** Walk through a macro and choose what each check finds, without a click being sent.
- **Take things back.** Changes save by themselves, with undo. Deleted macros and thrown-away recordings are kept for 30 days.

`Ctrl+Alt+Esc` stops everything, from any app. On a Mac it is `Control+Option+Escape`.

<picture>
  <source media="(prefers-color-scheme: dark)" srcset="docs/images/home-dark.png">
  <img alt="Home: the list of macros, each with a sentence that says what it does and what starts it" src="docs/images/home-light.png">
</picture>

The [user guide](docs/USER_GUIDE.md) explains each part, and [what the app can't do](docs/USER_GUIDE.md#limits).

## On a Mac

The Mac version runs on Apple silicon with macOS 14 or newer. It is still being tested, and Apple has not signed or checked it, so there is no download. You can [build it on your own Mac](docs/MACOS_DISTRIBUTION.md#local-native-development-build).

- **It can** record and play a macro in one window you choose, edit the steps, repeat a macro, and check the screen for a picture, a color, how full a bar is, or chance.
- **It can't yet** click for you without a recording ([#315](https://github.com/Tien-Lam/auto-macro-clicker/issues/315)), start by shortcut, gamepad or clock, type text, repeat single steps, remember values, or read words and numbers.
- **It asks for** Input Monitoring to record, Accessibility to play, and Screen Recording to check the screen.

Macros made on Windows can be opened and exported on a Mac, but not run there. The user guide has [more about the Mac version](docs/USER_GUIDE.md#on-a-mac).

## Where it runs

| System | State |
| --- | --- |
| Windows, 64-bit | Supported. [Download it](#download). |
| Mac with Apple silicon, macOS 14 or newer | In testing. Works if you build it yourself, with [fewer features](#on-a-mac). |
| Intel Mac | Not tested or supported. |
| Linux | Not supported. |

## Build it

### On Windows

You need:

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

### On a Mac

You need [mise](https://mise.jdx.dev), which installs the right versions of Bun and Rust, and Apple's command line tools (`xcode-select --install`).

```sh
mise exec bun@1.3.14 -- bun scripts/macos-local-development.ts
```

The [local native build](docs/MACOS_DISTRIBUTION.md#local-native-development-build) explains what this makes and how to check it. Don't use `bun run build` on a Mac: it makes an app that can't record or play.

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
| [macOS distribution](docs/MACOS_DISTRIBUTION.md) | Building the Mac version, and what a release needs |
| [Security](SECURITY.md) | Reporting a problem, supported targets, dependency alerts and privacy |
| [GitHub workflow](docs/GITHUB_WORKFLOW.md) | Issues, pull requests and documentation rules |

Work is tracked in [GitHub Issues](https://github.com/Tien-Lam/auto-macro-clicker/issues).

## License

[MIT](LICENSE). The Windows app also includes [text recognition components](src-tauri/licenses/text-recognition.txt) under their own licenses.
