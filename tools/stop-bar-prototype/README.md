# Floating Stop bar prototype

Throwaway. It answers one question: can a small bar with a Stop button be clicked
while the window that a macro plays into keeps focus? It is not part of the app
and must not be merged.

It opens its own stand-in target window, plays the letter A into it, and clicks,
drags and taps the bar. It sends input only to its own two windows. Keep your
hands off the mouse while it runs, about a minute for each kind of bar. The
target closes itself after 60 seconds at the latest.

    cargo run --release -- auto native results
    cargo run --release -- auto webview results
    cargo run --release -- interactive native

`native` is a bar drawn with the system's own window functions. `webview` is a
Tauri window like the rest of the app. `interactive` leaves the bar on screen so
that it can be tried over any program.

Modes can be named after the folder: `normal`, `fullscreen`, and on Windows
`topmost`, `exclusive` and `exclusive-legacy`, on a Mac `captured`.

On a Mac, `sh bundle-mac.sh` makes `Stop Bar Prototype.app`, so that Accessibility
and Input Monitoring can be allowed for the prototype alone. Start it through
`open`, or macOS checks the permissions of the terminal instead:

    open -n -W --stdout ask.txt "target/Stop Bar Prototype.app" --args ask
    open -n -W --stdout native.txt "target/Stop Bar Prototype.app" --args auto native "$PWD/results"

Building the app again makes macOS forget the permissions. Opening it without
arguments leaves the bar on screen and needs none.
