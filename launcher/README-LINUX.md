# Mandy Launcher — Linux Guide

The native Linux build of the **Mandy Launcher** (Tauri 2 + Svelte) runs `leonida.exe` and Grand Theft Auto VI via **`umu-run`**, **Proton**, or **Wine** with `vkd3d-proton`.

## How Windows settings were adapted for Linux

| Windows feature / check                         | Linux equivalent in Mandy                                                                                                                                                                                                                                                                                                                                                                                                                                                                                        |
| ----------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| **Windows pagefile** (`System Managed`)         | **Linux swap & virtual memory** (`/proc/meminfo` + `/proc/swaps`: zram + disk swap). One-click fix creates a persistent `/var/swap/mandy.swap` via `pkexec` using `btrfs filesystem mkswapfile` on Btrfs (Fedora default; `/var/swap` is made a subvolume, so that snapshots of the system still work) or `fallocate`/`mkswap` on ext4/xfs, when 5 GB stay free. With SELinux the file is labelled `swapfile_t`, by a rule that lasts where `semanage` is installed; without it, until the system is relabelled. |
| **Virtual memory address space**                | **`vm.max_map_count`** (`/proc/sys/vm/max_map_count`, ≥ `1048576`). One-click fix writes `/etc/sysctl.d/99-mandy-max-map-count.conf` and applies `sysctl -w` via `pkexec`.                                                                                                                                                                                                                                                                                                                                       |
| **Direct3D 12 Agility SDK / native runtime**    | **Proton / Wine + `vkd3d-proton`** (`LEONIDA_AGILITY=0` automatically unless overridden). Microsoft's native `d3dcompiler_47.dll` is installed in the Wine prefix by itself.                                                                                                                                                                                                                                                                                                                                     |
| **Windows GPU preference** (`High performance`) | **Automatic PRIME offload** to the PC's own card, not the processor's graphics (`DRI_PRIME=<vendor>:<device>` for AMD/Intel, `__NV_PRIME_RENDER_OFFLOAD=1` for NVIDIA) on multi-GPU systems.                                                                                                                                                                                                                                                                                                                     |
| **NVIDIA shader heap / HAGS**                   | Managed natively by Mesa/RADV (`radv` shader cache) or NVIDIA Linux (`__GL_SHADER_DISK_CACHE=1`).                                                                                                                                                                                                                                                                                                                                                                                                                |
| **Desktop & Start menu `.lnk` shortcuts**       | **FreeDesktop `.desktop` entries** (`~/.local/share/applications/Mandy.desktop` and `~/Desktop/Mandy.desktop`) with the launcher PNG icon in `~/.local/share/icons/hicolor/256x256/apps/`.                                                                                                                                                                                                                                                                                                                       |
| **Path & process handling**                     | Automatic Linux ↔ Wine `Z:\...` path conversion for CLI args, `LEONIDA_*` variables, and `zip-logs`; process-group (`setpgid`) cleanup on Stop.                                                                                                                                                                                                                                                                                                                                                                  |

## What the launcher sets up by itself

Before PLAY and Prepare Shaders (`src-tauri/src/proton_setup.rs`), each step only when it is needed:

1. **Proton**: the one chosen in Settings, else the newest one of **version 11 or later** found in Steam's folders (GE-Proton before others of the same version). An older one is not taken by itself: the vkd3d-proton of Proton 10 has no descriptor heap (`VK_EXT_descriptor_heap`), which the game runs with on NVIDIA. With none, GE-Proton is downloaded to `~/.local/share/mandy/compat` (about 600 MB, checked by SHA-256).
2. **umu-launcher**: the PC's own, else downloaded to the same folder. It needs Python 3; without it Proton is run directly.
3. **The Wine prefix**, in the launcher's own folder (`~/.config/app.mandy.launcher/prefix`), made again for another Proton build. Its log is `logs/proton-setup.log`.
4. **Microsoft's `d3dcompiler_47.dll`** in that prefix: with Wine's own, the world is black. It is downloaded from Mozilla's [fxc2](https://github.com/mozilla/fxc2) repository and checked by SHA-256 (Microsoft offers it only inside its SDK's installer).

**Only when you say yes, and on an ASRock BC-250 alone** (`src-tauri/src/bc250.rs`): a Vulkan driver with the mesh shaders the game needs, which Mesa's own has not for that board. The launcher asks once; **PC Setup** installs it later, and removes it. It goes to `~/.local/share/mandy/compat` and is named to the game alone (`VK_DRIVER_FILES`), so the system keeps its driver. It is taken from this launcher's own release and checked by SHA-256; a `bc250-directmesh-1.4.tar.gz` beside `leonida.exe` goes before the download. Nobody of the project has the board: [what it needs and what it risks](../docs/troubleshooting-and-crashes.md).

On every start, folders outside the home folder (a game on another drive) are shared with the Steam runtime's container. On NVIDIA cards vkd3d-proton gets `VKD3D_CONFIG=single_queue` and `VKD3D_DISABLE_EXTENSIONS=VK_NV_raw_access_chains`, against GPU faults seen on an RTX 3060; set either variable in the advanced options to replace it. An ASRock BC-250 gets `VKD3D_CONFIG=single_queue` too, for its compute queue ([what that board needs](../docs/troubleshooting-and-crashes.md), under Linux / Proton: not tried on one).

NVIDIA's driver should be **595.45 or later**, the first with that descriptor heap on Linux; PC Setup says when it is older.

One launcher runs at a time: a second one brings the first to the front. Mods, imports of saves and Clear shader cache wait for a `leonida.exe` that runs, whoever started it (it is looked for in `/proc`); an update waits for the one it replaces.

**Stop**, and closing the launcher, ask the game to close as the cross of its window does (Wine's `taskkill`, in the game's prefix): it finishes the save being written and keeps the pipelines made since its start. One that has no window yet is ended at once, and one that does not close within 16 seconds (20 with the native engine) is ended then.

## The native engine (experimental)

The choice over PLAY is there as on Windows, wherever `native/leonida-native.exe` lies beside `leonida.exe` ([docs](../docs/native-engine.md)). It runs under the same Proton. Its first preparation is long, and is done once for a card and driver. vkd3d-proton gets `VKD3D_CONFIG=pipeline_library_app_cache` for it, beside what else is set there, so that the game has what the preparation compiled.

On an AMD card it also gets `radv_wait_for_vm_map_updates=true`, which has Mesa wait until memory is mapped before the card reads it. Where the engine finds that, it opens only those parts of the game's memory to the card that are in use, because Linux's driver looks through all that is open each time work goes to the card. Set the variable to another value, in the environment or in the advanced options, and yours stays; `LEONIDA_NATIVE_PIECES_LATER=0` leaves the engine's part out. Both come from a port that measured them on an RX 9070; **nobody of this project has tried them on a Radeon under Linux yet**.

## Getting the game's runtime, and its updates

A launcher built from this source **knows none of Mandy's addresses** (`MANDY_BOOK_PLACES` in [README.md](README.md#releases)): it cannot download `leonida.exe` by itself, and it does not look for updates. Everything else it sets up (above) works.

1. Get `mandy-win64.zip` from where Mandy is released.
2. Give it to the launcher: drop it on its window, or **SETTINGS › Launcher › Install from a file**. It says that it could not check where the file comes from, which is right for such a build: compare the file's SHA-256 with the release's (`sha256sum mandy-win64.zip`), then **Install anyway**.
3. It goes beside the `leonida.exe` chosen in Settings, else beside the launcher, which goes on with it: no restart.

The same again for each new version. It replaces `leonida.exe` and its files; the launcher itself stays the one you built: pull and build again for a newer one.

## Installing from a package

A release for Linux has what `mandy-win64.zip` has, with the Linux launcher in it, in four forms:

| File                                   | For                    | Install                                                                   |
| -------------------------------------- | ---------------------- | ------------------------------------------------------------------------- |
| `mandy_<version>_amd64.deb`            | Debian, Ubuntu, Mint   | `sudo apt install ./mandy_<version>_amd64.deb`                            |
| `mandy-<version>-1.x86_64.rpm`         | Fedora                 | `sudo dnf install ./mandy-<version>-1.x86_64.rpm`                         |
| the same                               | openSUSE               | `sudo zypper install --allow-unsigned-rpm ./mandy-<version>-1.x86_64.rpm` |
| `mandy-<version>-1-x86_64.pkg.tar.zst` | Arch, CachyOS, Manjaro | `sudo pacman -U mandy-<version>-1-x86_64.pkg.tar.zst`                     |
| `mandy-linux64.tar.gz`                 | any other              | unpack it in a folder of its own and run `Mandy`                          |

**Updates.** The launcher of `mandy-linux64.tar.gz` updates itself with the game, as on Windows: `mandy-win64.zip`, whose SHA-256 the address book and the places of releases agree on, says what `mandy-linux64.tar.gz` must be. The new launcher is started once before it takes the place of the old one; if it cannot run on this system, or cannot be downloaded, the game is updated all the same and `launcher.log` says why. The one of a package in `/usr` is left to the package manager, and a zip given by hand holds no launcher for Linux.

`SHA256SUMS.txt` lists their SHA-256: `sha256sum -c --ignore-missing SHA256SUMS.txt`.

Then start **Mandy** from the menu. As with the zip on Windows, the first start offers to install Mandy in a folder of yours (`~/Mandy`, or another): the game's program needs one it can write in. A package keeps its own copy in `/usr/share/mandy`, and once the package manager brought a newer one, the next start offers to replace yours. PLAY then starts that one, also when you used a `leonida.exe` of another folder before. A package older than the version you have never replaces it. The menu entry an unpacked Mandy made for itself goes then, as the package has its own, and its icon on the desktop opens the package's. Removing the package leaves that folder, your saves and settings.

## Making the packages

```sh
node launcher/scripts/pack.mjs folder <repo>/target/shader-replace <all.bin>
launcher/scripts/make-release-linux.sh --launcher <Mandy> --leonida <leonida.exe> --recipes <pipeline-recipes.bin> \
  --shader-replace <repo>/target/shader-replace --shader-pack <all.bin> --runtime <folder with the three DLLs> --out <folder> \
  [--native <folder with the native engine's programs>] \
  [--bc250-driver <bc250-directmesh-1.4.tar.gz>]
```

`tools/bc250-driver/build.sh <folder>` builds that last file in a container (Docker or Podman, x86-64). The launcher takes only the one whose SHA-256 is in `src-tauri/src/bc250.rs`, and so does this script: attach it to **every** release, for a launcher looks for it in the release of its own version.

It makes the pacman package where `makepkg` is, the rpm where `rpmbuild` is, and the others anywhere. **Build the launcher on the oldest system it is for**: it does not start on one with an older glibc than the PC it was built on.

## Building on Fedora

```sh
# Build dependencies (Tauri 2 + GTK3 + WebKitGTK 4.1)
sudo dnf install webkit2gtk4.1-devel gtk3-devel libsoup3-devel openssl-devel \
  clang gcc-c++ nodejs pnpm

# Optional: the launcher downloads umu-launcher itself when it is missing. vulkan-tools (vulkaninfo) tells it the
# card's driver, ray tracing and, on Intel, memory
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

- **No Benchmark page**: its runner (VIrage) needs Windows.
- **Taking the swapfile away again** (it stays when Mandy is removed): `sudo swapoff /var/swap/mandy.swap && sudo rm /var/swap/mandy.swap`, then delete its line in `/etc/fstab`.
- **Black world/models in game**: Run the **Native `d3dcompiler_47.dll`** fix in **PC Setup**.
- **Blank or slow launcher window**: the first start with a graphics driver checks that WebKitGTK can draw on the card. When it cannot, the launcher opens again by itself with a still page, and keeps that until the driver changes. `MANDY_RENDER=still ./Mandy` asks for the still page; deleting `~/.cache/mandy/window-drawing` checks again.
- **Advanced Linux environment variables**: Under **Settings → Advanced → Additional options**, you can pass `VKD3D_*`, `PROTON_*`, `WINE*`, `DXVK_*`, `RADV_*`, `MESA_*`, `AMD_*`, `DRI_PRIME`, `MANGOHUD*`, `__GL_*`, and `__NV_*` alongside `LEONIDA_*` variables.
