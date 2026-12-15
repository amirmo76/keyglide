# Keyglide

Launch **Keyglide.exe** on 64-bit Windows. It runs in the notification area.
If the wing icon is hidden, open the taskbar's overflow menu.

- Tap Caps Lock alone for Escape. It fires on release before 180 ms.
- Hold Caps Lock for Ctrl. Windows timer scheduling can add a few milliseconds.
- Press a key, click, or scroll during the wait and Ctrl takes effect immediately.
  For example, Caps+C copies even if you press C after only 5 ms.
- Press Escape to toggle Caps Lock. Holding it toggles only once. Escape with
  Shift, Ctrl, Alt, or Win held stays Escape, so Ctrl+Shift+Esc still opens
  Task Manager. Caps+Esc is Ctrl+Esc.
- Click the wing for **Pause**, **Resume**, or **Exit**. Pause restores normal
  Caps Lock and Escape behavior for new presses. Exit releases Ctrl if Keyglide
  owns it.

Keyglide leaves the initial Caps Lock setting alone. If it was already on,
press Escape to turn it off. A tap with a modifier held won't send
Escape. While active, pressing another key before releasing Caps counts as a
shortcut, even if you meant to type after Escape.

Windows can block simulated input to elevated apps. Some games and other
remappers handle input differently. Keyglide ignores injected input, including
its own output. It doesn't save keystrokes, install a service, or set up startup.

## Rust project

- [remap.rs](src/remap.rs) decides whether a press means Escape or Ctrl.
- [hooks.rs](src/hooks.rs) listens for input and runs the hold timer.
- [input.rs](src/input.rs) sends Ctrl and a quick shortcut in one Windows call.
- [tray.rs](src/tray.rs) manages the menu and stops the worker on exit.
- [Icon](assets/Keyglide.png) and [Imagegen prompt](assets/prompt.txt).

Build with stable Rust for x64 MSVC, Visual Studio C++ build tools, and
the Windows SDK. Run these commands from the project folder.

```powershell
cargo test --locked
cargo build --release --locked
Copy-Item target/release/Keyglide.exe ./Keyglide.exe
```

The separate Windows smoke test briefly adds a paused tray icon and installs
pass-through hooks. Run it on an interactive Windows desktop.

```powershell
cargo test --release --locked -- --ignored --exact tray::windows_smoke
```
