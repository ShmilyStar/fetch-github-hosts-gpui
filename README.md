# Fetch Github Hosts (Rust + GPUI)

A desktop rewrite of [Licoy/fetch-github-hosts](https://github.com/Licoy/fetch-github-hosts) using **Rust + GPUI** instead of Tauri + Nuxt.

It keeps the original feature set while replacing the whole frontend/backend split with a single native Rust binary.

## Features

- **Client mode**: fetch a hosts file from a remote source and merge it into the system `hosts` file, periodically (interval in minutes, manual start/stop, clear hosts, open hosts, flush DNS).
  - Official sources: `FetchGithubHosts` (`https://hosts.gitcdn.top/hosts.txt`) and `Github520` (`https://raw.hellogithub.com/hosts`)
  - Custom remote URL
  - Auto-fetch on startup
- **Server mode**: resolve embedded GitHub domains via DNS, write `hosts.txt` / `hosts.json` next to the executable, and serve them over HTTP (default port `9898`) with a bundled landing page template (`{{FGH_VERSION}}`, `{{FGH_UPDATE_TIME}}`).
  - Periodic refresh, custom HTML template, export default template
- **Logs**: per-mode logs shown in-app and persisted to `~/.fetch-github-hosts/logs/{client,server}.log`
- **i18n**: 简体中文 / English / 日本語
- **System tray (Windows)**: closing the window hides it to the tray when "Close to tray" is on (same option as the original About panel, stored as `close_to_tray`); the tray icon offers Show Window, Start/Stop Client, Start/Stop Server, Flush DNS, Clean Hosts and Quit. On Linux/macOS "close to tray" falls back to minimizing the window since GPUI has no tray API there.
- **Open hosts**: the Client panel has an "Open hosts" button that opens the system hosts file with the default editor.
- **UI parity with the original repo**: same logo and app icons (`icon.ico` embedded in the Windows exe, `icon.icns` in the macOS `.app` bundle, X11 window icon on Linux), bundled 仓耳渔阳体 font, original palette (`#009966` primary, `#191b2c/#1f2437/#34364a` dark, `#f5f7fa/#ffffff/#e2e8f0` light), 36px custom title bar (logo, app title + version, language switch, system/light/dark switch, GitHub Star badge, caption buttons), segmented tabs, card form, soft/danger buttons and monospace log viewer.
- **CLI mode**: `--mode client|server --interval --port --url --template --lang` (omit `--mode` to launch the GUI)
- **Config**: `~/.fetch-github-hosts/config.yml`

### Platform notes

- Writing the system `hosts` file needs elevation. On Windows the app asks for elevation through a hidden `cmd.exe` (`ShellExecuteExW` + `SW_HIDE`); no PowerShell or console window is shown — only the UAC prompt itself, which Windows never lets an app suppress. When the app already runs as administrator, elevation is skipped entirely and nothing is shown. On Linux it uses `pkexec`; on macOS it uses `osascript` + a temporary sudoers entry (graphical auth dialogs only).
- Release builds use the Windows GUI subsystem, so the GUI has no console window; CLI mode attaches to the parent console when launched from a terminal.
- All helper child processes (`ipconfig /flushdns`, the elevated copy) are created with hidden windows.
- Hosts file decoding handles UTF-8, UTF-8 BOM and GB18030 (common on Chinese Windows).

## Build

Requires a recent stable Rust toolchain (edition 2024).

```bash
cargo build --release
```

Linux build dependencies (Ubuntu/Debian):

```bash
sudo apt-get install -y build-essential pkg-config \
  libxkbcommon-dev libxkbcommon-x11-dev libwayland-dev \
  libx11-dev libx11-xcb-dev libxcb1-dev libxcb-render0-dev \
  libxcb-shape0-dev libxcb-xfixes0-dev libxcb-xkb-dev libxcb-randr0-dev \
  libfontconfig1-dev libfreetype6-dev libasound2-dev \
  libvulkan-dev libegl1-mesa-dev libgl1-mesa-dev
```

## Cloud builds

Every push triggers `.github/workflows/build.yml`, which builds release binaries on GitHub Actions for:

- `windows-x64` (`x86_64-pc-windows-msvc`)
- `macos-arm64` (`aarch64-apple-darwin`)
- `linux-x64` (`x86_64-unknown-linux-gnu`)

Artifacts are attached to the workflow run. Pushing a `v*` tag also publishes a GitHub Release with all three archives.

## Usage

```bash
# Desktop GUI
fetch-github-hosts-gpui

# CLI client
fetch-github-hosts-gpui --mode client --interval 60 --url https://hosts.gitcdn.top/hosts.txt

# CLI server
fetch-github-hosts-gpui --mode server --interval 60 --port 9898
```

## License

GPL-3.0. Based on [Licoy/fetch-github-hosts](https://github.com/Licoy/fetch-github-hosts).
