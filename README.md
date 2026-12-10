# Unofficial MoonClip Deadlock Recording for Linux

A community-maintained source package that adds automatic Deadlock event recording to MoonClip on Linux.

The integration uses a small companion process built from `deadlock-rs`. It monitors Deadlock gameplay events and sends them to MoonClip, which uses its existing recording engine to save clips automatically.

THIS IS NOT AN INSTALLER OR AN APPLICATION. There are some modifications for both MoonClip and deadlock_reader and I don't want to deal with making or maintaining something of that scope.
Tested only on my Cachy-OS machine.

## Features

- Automatic clip recording for supported Deadlock events.
- Event grouping to combine nearby events into a single clip.
- Descriptive clip filenames.
- Game detection through MoonClip's registered-game system.
- Reader process management handled by MoonClip.
- No separate addon manager or installer.

## Requirements

- Linux.
- A working MoonClip source checkout.
- A working deadlock-rs source checkout.
- Rust and Cargo.
- MoonClip's normal Linux build dependencies.
- Deadlock supported by the installed version of deadlock-rs.

## Tested upstream versions

This package was developed and tested against these upstream commits:

| Project | Repository | Tested commit |
|---|---|---|
| MoonClip | https://github.com/SourisCG/MoonClip | `00d00edc99e42e877b6637315f3a6fb320288344` |
| deadlock-rs | https://github.com/deadlock-plus/deadlock-rs | `8b408b9103a022e7bac620bfa4916778b8fdfaa1` |

Other revisions may require modifications.

## Installation

This is a source package, not a standalone application or installer. You must manually copy the included files into the corresponding upstream repositories.

### 1. Clone the upstream repositories

```bash
git clone https://github.com/SourisCG/MoonClip.git
git clone https://github.com/deadlock-plus/deadlock-rs.git
```

For the versions tested by this package, check out the corresponding commits:

```bash
cd MoonClip
git checkout 00d00edc99e42e877b6637315f3a6fb320288344
cd ..

cd deadlock-rs
git checkout 8b408b9103a022e7bac620bfa4916778b8fdfaa1
cd ..
```

### 2. Copy the MoonClip integration files

From the directory containing the cloned repositories and this package, run:

```bash
PACKAGE="$PWD/MoonClip-Deadlock-Linux"

cp "$PACKAGE/moonclip/src-tauri/src/commands.rs" \
   MoonClip/src-tauri/src/

cp "$PACKAGE/moonclip/src-tauri/src/lib.rs" \
   MoonClip/src-tauri/src/

cp "$PACKAGE/moonclip/src-tauri/src/state.rs" \
   MoonClip/src-tauri/src/

cp "$PACKAGE/moonclip/src-tauri/src/storage/db.rs" \
   MoonClip/src-tauri/src/storage/

cp "$PACKAGE/moonclip/src-tauri/src/deadlock_reader.rs" \
   MoonClip/src-tauri/src/

cp "$PACKAGE/moonclip/src/components/settings/AppManager.tsx" \
   MoonClip/src/components/settings/
```

### 3. Copy the deadlock-rs integration files

```bash
cp "$PACKAGE/deadlock-rs/Cargo.lock" \
   deadlock-rs/

cp "$PACKAGE/deadlock-rs/apps/dlrs/Cargo.toml" \
   deadlock-rs/apps/dlrs/

cp "$PACKAGE/deadlock-rs/apps/dlrs/src/clip_protocol.rs" \
   deadlock-rs/apps/dlrs/src/

mkdir -p deadlock-rs/apps/dlrs/src/bin

cp "$PACKAGE/deadlock-rs/apps/dlrs/src/bin/clip-events.rs" \
   deadlock-rs/apps/dlrs/src/bin/

cp "$PACKAGE/deadlock-rs/crates/deadlock-reader/src/events.rs" \
   deadlock-rs/crates/deadlock-reader/src/
```

## Building

### 1. Build the Deadlock event reader

```bash
cd deadlock-rs

cargo build --release -p dlrs --bin clip-events
```

The executable will be located at:

```text
target/release/clip-events
```

### 2. Build MoonClip

Follow the normal Linux build instructions from the MoonClip repository:

https://github.com/SourisCG/MoonClip

The Deadlock integration is part of the MoonClip source code after the files have been copied. Build MoonClip using its normal Linux build process.

## Configuration

MoonClip manages the Deadlock event reader automatically.

1. Launch MoonClip.
2. Open Settings and navigate to the application manager section.
3. Register Deadlock as a game if it is not already registered.
4. Find the **Deadlock event clipping** section.
5. Select your registered Deadlock game from the dropdown.
6. To disable the integration, select **Disabled**.

The reader runs only while the selected game is detected. MoonClip automatically starts and stops the reader as the game's detection state changes.

### Reader executable

By default, MoonClip attempts to launch:

```text
clip-events
```

Make sure the executable is accessible through the `PATH` available to MoonClip.

You can override the executable using the `MOONCLIP_DEADLOCK_READER` environment variable:

```bash
MOONCLIP_DEADLOCK_READER=/absolute/path/to/clip-events
```

This is useful if you want to keep the reader executable outside your system-wide PATH.

If the reader exits unexpectedly, MoonClip automatically attempts to restart it after 15 seconds.

## Troubleshooting

**The reader does not start**

- Verify that `clip-events` was built successfully.
- Check that the executable is accessible.
- Check the `MOONCLIP_DEADLOCK_READER` environment variable.
- Check MoonClip's application logs for reader startup errors.

**No clips are saved**

- Verify that Deadlock is registered and selected in MoonClip.
- Verify that the reader is enabled.
- Check the reader's diagnostic output.
- Confirm that Deadlock events are being detected.

**Build errors**

Make sure you are using the tested upstream commits and have installed the dependencies required by both projects.

## Project structure

```text
MoonClip-Deadlock-Linux/
├── LICENSE
├── README.md
├── moonclip/
│   └── ... modified and added MoonClip source files
└── deadlock-rs/
    └── ... modified and added deadlock-rs source files
```

## Shameless self-promo

Look into making your recordings even better with my mod:

[![](https://gamebanana.com/mods/embeddables/744179?type=large)](https://gamebanana.com/mods/744179)

https://gamebanana.com/mods/744179

## License

This project is distributed under the GNU General Public License v3.0.

MoonClip and deadlock-rs are separate upstream projects. Their original licenses and copyright notices remain applicable. See their respective repositories for complete licensing information.

## Disclaimer

This is an unofficial community integration. It is not affiliated with or endorsed by the MoonClip or Deadlock developers. I am also really slow and lazy, so will only update it if I need it, or if you beg me hard enough.

Upstream changes may break compatibility. Always check the tested commits before reporting an issue.
