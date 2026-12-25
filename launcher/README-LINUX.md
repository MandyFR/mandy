# Mandy Launcher — Linux Guide

This branch adds a native Linux build of the **Mandy Launcher** (Tauri 2 + Svelte) that runs `leonida.exe` and Grand Theft Auto VI via **`umu-run`**, **Proton**, or **Wine** with `vkd3d-proton`.

## How Windows settings were adapted for Linux

| Windows feature / check                         | Linux equivalent in Mandy                                                                                                                                                                                                                                                           |
| ----------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Windows pagefile** (`System Managed`)         | **Linux swap & virtual memory** (`/proc/meminfo` + `/proc/swaps`: zram + disk swap). One-click fix creates a persistent `/var/swap/mandy.swap` via `pkexec` using `btrfs filesystem mkswapfile` on Btrfs (Fedora default) or `fallocate`/`mkswap` on ext4/xfs, when 5 GB stay free. |
| **Virtual memory address space**                | **`vm.max_map_count`** (`/proc/sys/vm/max_map_count`, ≥ `1048576`). One-click fix writes `/etc/sysctl.d/99-mandy-max-map-count.conf` and applies `sysctl -w` via `pkexec`.                                                                                                          |
| **Direct3D 12 Agility SDK / native runtime**    | **Proton / Wine + `vkd3d-proton`** (`LEONIDA_AGILITY=0` automatically unless overridden). Microsoft's native `d3dcompiler_47.dll` is installed in the Wine prefix by itself.                                                                                                        |
| **Windows GPU preference** (`High performance`) | **Automatic PRIME offload** to the PC's own card, not the processor's graphics (`DRI_PRIME=<vendor>:<device>` for AMD/Intel, `__NV_PRIME_RENDER_OFFLOAD=1` for NVIDIA) on multi-GPU systems.                                                                                        |
| **NVIDIA shader heap / HAGS**                   | Managed natively by Mesa/RADV (`radv` shader cache) or NVIDIA Linux (`__GL_SHADER_DISK_CACHE=1`).                                                                                                                                                                                   |
| **Desktop & Start menu `.lnk` shortcuts**       | **FreeDesktop `.desktop` entries** (`~/.local/share/applications/Mandy.desktop` and `~/Desktop/Mandy.desktop`) with the launcher PNG icon in `~/.local/share/icons/hicolor/256x256/apps/`.                                                                                          |
| **Path & process handling**                     | Automatic Linux ↔ Wine `Z:\...` path conversion for CLI args, `LEONIDA_*` variables, and `zip-logs`; process-group (`setpgid`) cleanup on Stop.                                                                                                                                     |

## What the launcher sets up by itself

Before PLAY and Prepare Shaders (`src-tauri/src/proton_setup.rs`), each step only when it is needed:

1. **Proton**: the one chosen in Settings, else the newest version found in Steam's folders (GE-Proton before others of the same version). With none, GE-Proton is downloaded to `~/.local/share/mandy/compat` (about 600 MB, checked by SHA-256).
2. **umu-launcher**: the PC's own, else downloaded to the same folder. It needs Python 3; without it Proton is run directly.
3. **The Wine prefix**, in the launcher's own folder (`~/.config/app.mandy.launcher/prefix`), made again for another Proton build. Its log is `logs/proton-setup.log`.
4. **Microsoft's `d3dcompiler_47.dll`** in that prefix: with Wine's own, the world is black. It is downloaded from Mozilla's [fxc2](https://github.com/mozilla/fxc2) repository, as winetricks does, and checked by SHA-256.

On every start, folders outside the home folder (a game on another drive) are shared with the Steam runtime's container. On NVIDIA cards vkd3d-proton gets `VKD3D_CONFIG=single_queue` and `VKD3D_DISABLE_EXTENSIONS=VK_NV_raw_access_chains`, against GPU faults seen on an RTX 3060; set either variable in the advanced options to replace it.

Updates replace `leonida.exe` and its files. The launcher itself is built from source and is not updated.

## Building on Fedora

```sh
# Build dependencies (Tauri 2 + GTK3 + WebKitGTK 4.1)
sudo dnf install webkit2gtk4.1-devel gtk3-devel libsoup3-devel openssl-devel \
  clang gcc-c++ nodejs pnpm

# Optional: the launcher downloads umu-launcher itself when it is missing
sudo dnf install umu-launcher gamemode vulkan-tools
# (Optional: Wine if not using umu-run / Steam Proton)
sudo dnf install wine
```

## Build & Run

From the `launcher/` directory:

```sh
pnpm install --frozen-lockfile
pnpm i18n
pnpm check
pnpm test
pnpm tauri build
```

Run the native Linux binary:

```sh
./src-tauri/target/release/Mandy
```

Or run in development mode:

```sh
pnpm tauri dev
```

## Troubleshooting

- **Black world/models in game**: Run the **Native `d3dcompiler_47.dll`** fix in **PC Setup**.
- **Blank or slow launcher window**: the first start with a graphics driver checks that WebKitGTK can draw on the card. When it cannot, the launcher opens again by itself with a still page, and keeps that until the driver changes. `MANDY_RENDER=still ./Mandy` asks for the still page; deleting `~/.cache/mandy/window-drawing` checks again.
- **Advanced Linux environment variables**: Under **Settings → Advanced → Additional options**, you can pass `VKD3D_*`, `PROTON_*`, `WINE*`, `DXVK_*`, `RADV_*`, `MESA_*`, `AMD_*`, `DRI_PRIME`, `MANGOHUD*`, `__GL_*`, and `__NV_*` alongside `LEONIDA_*` variables.
