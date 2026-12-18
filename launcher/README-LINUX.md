# Mandy Launcher — Linux Guide (Fedora)

This branch adds a native Linux build of the **Mandy Launcher** (Tauri 2 + Svelte) that runs `leonida.exe` and Grand Theft Auto VI via **`umu-run`**, **Proton**, or **Wine** with `vkd3d-proton`.

## How Windows settings were adapted for Linux

| Windows feature / check                         | Linux equivalent in Mandy                                                                                                                                                                                                                                      |
| ----------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Windows pagefile** (`System Managed`)         | **Linux swap & virtual memory** (`/proc/meminfo` + `/proc/swaps`: zram + disk swap). One-click fix creates a persistent `/var/swap/mandy.swap` via `pkexec` using `btrfs filesystem mkswapfile` on Btrfs (Fedora default) or `fallocate`/`mkswap` on ext4/xfs. |
| **Virtual memory address space**                | **`vm.max_map_count`** (`/proc/sys/vm/max_map_count`, ≥ `1048576`). One-click fix writes `/etc/sysctl.d/99-mandy-max-map-count.conf` and applies `sysctl -w` via `pkexec`.                                                                                     |
| **Direct3D 12 Agility SDK / native runtime**    | **Proton / Wine + `vkd3d-proton`** (`LEONIDA_AGILITY=0` automatically unless overridden). Checks for Microsoft's native `d3dcompiler_47.dll` in the Wine prefix and installs it with one click (`winetricks -q d3dcompiler_47`).                               |
| **Windows GPU preference** (`High performance`) | **Automatic PRIME offload** (`DRI_PRIME=1` for AMD/Intel, `__NV_PRIME_RENDER_OFFLOAD=1` for NVIDIA) on multi-GPU systems.                                                                                                                                      |
| **NVIDIA shader heap / HAGS**                   | Managed natively by Mesa/RADV (`radv` shader cache) or NVIDIA Linux (`__GL_SHADER_DISK_CACHE=1`).                                                                                                                                                              |
| **Desktop & Start menu `.lnk` shortcuts**       | **FreeDesktop `.desktop` entries** (`~/.local/share/applications/Mandy.desktop` and `~/Desktop/Mandy.desktop`) with the launcher PNG icon in `~/.local/share/icons/hicolor/256x256/apps/`.                                                                     |
| **Path & process handling**                     | Automatic Linux ↔ Wine `Z:\...` path conversion for CLI args, `LEONIDA_*` variables, and `zip-logs`; process-group (`setpgid`) cleanup on Stop.                                                                                                                |

## Prerequisites on Fedora

```sh
# Build dependencies (Tauri 2 + GTK3 + WebKitGTK 4.1)
sudo dnf install webkit2gtk4.1-devel gtk3-devel libsoup3-devel openssl-devel \
  clang gcc-c++ nodejs pnpm

# Runtime tools for launching the game
sudo dnf install umu-launcher winetricks gamemode vulkan-tools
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

- **Black world/models in game**: Run the **Native `d3dcompiler_47.dll`** fix in **PC Setup** (runs `winetricks -q d3dcompiler_47` into your Wine prefix).
- **Blank or flickering launcher window on NVIDIA + Wayland**: Start the launcher with `WEBKIT_DISABLE_DMABUF_RENDERER=1 ./Mandy`.
- **Advanced Linux environment variables**: Under **Settings → Advanced → Additional options**, you can pass `VKD3D_*`, `PROTON_*`, `WINE*`, `DXVK_*`, `RADV_*`, `MESA_*`, `AMD_*`, `DRI_PRIME`, `MANGOHUD*`, `__GL_*`, and `__NV_*` alongside `LEONIDA_*` variables.
