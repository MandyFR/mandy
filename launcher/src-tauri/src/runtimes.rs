use std::{
    fs::{self, File},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail, ensure};
use reqwest::blocking::Client;
use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::{AppHandle, Emitter};
use tempfile::NamedTempFile;
use zip::ZipArchive;

use crate::partial::{Remote, Told};

const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const MAX_MEMBER: u64 = 192 * 1024 * 1024;

struct Member {
    name: &'static str,
    in_archive: &'static str,
    sha256: &'static str,
    /// Its exact size in bytes, when pinned: anything else is refused, and it may then pass the usual file size limit.
    size: Option<u64>,
    /// The most bytes it may have, when that is not the usual file size limit (a file whose exact size is not pinned).
    most: Option<u64>,
}

impl Member {
    const fn new(name: &'static str, in_archive: &'static str, sha256: &'static str) -> Self {
        Self {
            name,
            in_archive,
            sha256,
            size: None,
            most: None,
        }
    }

    const fn sized(self, size: u64) -> Self {
        Self {
            size: Some(size),
            ..self
        }
    }

    /// At most `most` bytes, above the usual file size limit (its SHA-256 is still pinned).
    const fn up_to(self, most: u64) -> Self {
        Self {
            most: Some(most),
            ..self
        }
    }

    /// The most bytes this file may have.
    fn limit(&self) -> u64 {
        self.size.or(self.most).unwrap_or(MAX_MEMBER)
    }
}

enum Source {
    Archive {
        url: &'static str,
        pin: Option<&'static str>,
        /// The archive's exact size in bytes, when pinned: checked before it is hashed or opened, and it may then pass
        /// the usual download limit.
        size: Option<u64>,
    },
    Files {
        base: &'static str,
    },
}

/// The NVIDIA RTX Remix 1.6.1 release, where NVIDIA publishes `nvngx_dlssnr.dll` (DLSS 5, Neural Rendering).
const RTX_REMIX_URL: &str =
    "https://github.com/NVIDIAGameWorks/rtx-remix/releases/download/remix-1.6.1/rtx-remix-for-x64-games-release-remix-1.6.1.zip";
const RTX_REMIX_SIZE: u64 = 557_087_446;
const RTX_REMIX_SHA256: &str = "7dd1d44492a609050e44b0e3581cec31135d1ed88b4a91123b4faae91955716a";
const DLSS_NR_SIZE: u64 = 266_424_944;
const DLSS_NR_SHA256: &str = "2bc19bc09a7b89dd44f73e2ac0108fcc586e2154bdd0830f242f4f040e28789f";

/// The standalone archive of a third-party release whose root carries the compatibility build 310.9.16 of
/// nvngx_dlssnr.dll, which NVIDIA did not sign, for GeForce RTX 20, 30 and 40 cards. Its URL, pin, size bound and the
/// DLL's SHA-256 are those skuza-oss/vodka pins (`launcher/src-tauri/src/runtimes.rs` @ 926b76cb0, GPL-3.0-or-later);
/// the archive's size is the release's own. Both pass the usual limits, for this package only. Who made what:
/// `docs/credits.md`.
const DLSS_NR_COMPAT_URL: &str =
    "https://github.com/ShyVortex/dlss-unlocked/releases/download/NR-v0.10.11/dlss-unlocked-standalone-NR-v0.10.11.zip";
const DLSS_NR_COMPAT_ARCHIVE_SIZE: u64 = 745_405_590;
const DLSS_NR_COMPAT_ARCHIVE_SHA256: &str = "ccdaeed76f8a1cf4247909b11635b79aa23a727012a7baf867c8b4796f7488e4";
const DLSS_NR_COMPAT_MOST: u64 = 276_162_560;
/// The game loads only a DLL of this SHA-256 (`crates/leonida-gpu/src/dlssnr/digest.rs`).
const DLSS_NR_COMPAT_SHA256: &str = "cdfa6c1ec784867182164c7836f324f087b5c9f374d0c9fe46f54999feabf3ed";

struct Package {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    folder: &'static str,
    source: Source,
    members: &'static [Member],
    /// Installed only when the player asks for this package (a setting that needs it, or its own Install button):
    /// "Install All Missing" and the automatic install leave it out.
    on_request: bool,
    /// The `open_link` name of the licence the files fall under, shown beside the package.
    license: Option<&'static str>,
    /// Who must have signed its DLLs (Authenticode, checked with `WinVerifyTrust` before anything is written), when
    /// the package says.
    signer: Option<&'static str>,
}

/// The package of Intel's `libxess.dll`, for the upscaler XeSS (`src/lib/settings/rules.ts` has the same name).
const XESS_UPSCALER: &str = "xess-sr";

/// NVIDIA's own repository, at the commit of DLSS 310.9.16.
const NVIDIA_DLSS: &str = "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel";

const PACKAGES: &[Package] = &[
    Package {
        id: "agility",
        title: "Direct3D 12 Agility SDK 1.620.2",
        detail: "Microsoft’s Direct3D 12 runtime.",
        folder: "D3D12",
        source: Source::Archive {
            url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.620.2/microsoft.direct3d.d3d12.1.620.2.nupkg",
            pin: None,
            size: None,
        },
        members: &[
            Member::new(
                "D3D12Core.dll",
                "build/native/bin/x64/D3D12Core.dll",
                "70A6D47D335B4A15180544C01A35B84474522A369DC582D85FE057313A3AEAA0",
            ),
            Member::new(
                "LICENSE.txt",
                "LICENSE.txt",
                "c30b054818f141f016901bbb6260069bed3bdb0ee30bbad52f389258ec1a50af",
            ),
        ],
        on_request: false,
        license: None,
        signer: None,
    },
    Package {
        id: "sdl",
        title: "SDL3 3.4.20",
        detail: "Window and controller support.",
        folder: "",
        source: Source::Archive {
            url: "https://github.com/libsdl-org/SDL/releases/download/release-3.4.20/SDL3-3.4.20-win32-x64.zip",
            pin: None,
            size: None,
        },
        members: &[
            Member::new(
                "SDL3.dll",
                "SDL3.dll",
                "66844F10251CC1C10619ED5D8E4E3224F564900EE6D69BA87D63DE782ADDAE40",
            ),
            Member::new(
                "LICENSE.txt",
                "LICENSE.txt",
                "1c040b8271b37e5076359f8fd54240e371114112924d2df81ef87c7d6a1dfdfd",
            ),
        ],
        on_request: false,
        license: None,
        signer: None,
    },
    Package {
        id: "dlss",
        title: "NVIDIA DLSS 310.9.16",
        detail: "DLSS upscaling and frame generation for GeForce RTX.",
        folder: "dlss",
        source: Source::Files { base: NVIDIA_DLSS },
        members: &[
            Member::new(
                "nvngx_dlss.dll",
                "",
                "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
            ),
            // Frame generation must sit beside nvngx_dlss.dll: without it NGX falls back to the
            // driver's copy, whose 310.2.1 evaluation fails with InvalidParameter on every frame.
            // Same bytes (git blob 71b8070c) as the Streamline 2.14.16 copy below.
            Member::new(
                "nvngx_dlssg.dll",
                "",
                "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7",
            ),
        ],
        on_request: false,
        license: None,
        signer: None,
    },
    Package {
        id: "fsr",
        title: "AMD FidelityFX 2.4.0",
        detail: "FSR upscaling and universal 2× frame generation for any Direct3D 12 GPU.",
        folder: "fsr",
        source: Source::Files {
            base: "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin",
        },
        members: &[
            Member::new(
                "amd_fidelityfx_loader_dx12.dll",
                "",
                "e2191d3c0828be45eb8affd4e3ec0378f2293adc345b772a7170edcf3b021ecb",
            ),
            Member::new(
                "amd_fidelityfx_upscaler_dx12.dll",
                "",
                "aad4fccccb29084a655f9a4f9f613bd22c8c03fb4a0f8840148cc6543b4ccace",
            ),
            Member::new(
                "amd_fidelityfx_framegeneration_dx12.dll",
                "",
                "e6843252f58b0341a0d80f6a20bc0d840643ee95bc48c22cac08745344577bb6",
            ),
        ],
        on_request: false,
        license: None,
        signer: None,
    },
    // Apart from `fsr`, which stays ready without it: only a Radeon RX 9000 can use it, for one experimental option (F1,
    // `fsr_rr`). Its size is the one of AMD's own tree at this commit.
    Package {
        id: "fsr-rr",
        title: "AMD FSR Ray Regeneration 1.2.1",
        detail: "The file FSR Ray Regeneration needs on AMD Radeon RX 9000 cards (amd_fidelityfx_denoiser_dx12.dll, 9 MB download). Experimental; the option itself is in the game's F1 menu and off by default.",
        folder: "fsr",
        source: Source::Files {
            base: "https://github.com/GPUOpen-LibrariesAndSDKs/FidelityFX-SDK/raw/7539ae8b6568ad29ed78a753404351daf3b5cca7/Kits/FidelityFX/signedbin",
        },
        members: &[Member::new(
            "amd_fidelityfx_denoiser_dx12.dll",
            "",
            "4ca5182d5c8a855441e0c82673716e4776f9afcfadfdb4225d2fc6113b0f853c",
        )
        .sized(8_993_552)],
        on_request: true,
        license: None,
        signer: Some("Advanced Micro Devices"),
    },
    Package {
        id: "xess",
        title: "Intel XeSS Frame Generation 3.0.2",
        detail: "Intel XeSS frame generation with XeLL (libxess_fg.dll, libxell.dll), from Intel's release: 2× on NVIDIA and AMD, up to 4× on Intel Arc. Downloaded only when XeFG is the frame generator; under Intel's licence (LICENSE.txt).",
        folder: "xess",
        source: Source::Archive {
            url: "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip",
            pin: Some("88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990"),
            size: None,
        },
        // Member pins come from the archive verified against the release pin above. libxess.dll (XeSS upscaling,
        // 78 MB) is a package of its own, below: neither DLL here imports it.
        members: &[
            Member::new(
                "libxess_fg.dll",
                "bin/libxess_fg.dll",
                "ec5e0c65e075570c6ede72618bb666d0be0c2e10b2ea9762c0fe8cb8e375ab27",
            ),
            Member::new(
                "libxell.dll",
                "bin/libxell.dll",
                "d2030dcd694fda8f2ec7e044b13e6db8f0b56d4ba9113a5efad334e3f3ded8c7",
            ),
            Member::new(
                "LICENSE.txt",
                "LICENSE.txt",
                "784be42c39a4a4d03cf85d88e15e59d75828fca773ce45b8dbfffbd7eaf208df",
            ),
            Member::new(
                "third-party-programs.txt",
                "third-party-programs.txt",
                "e8d8899dbfc4de0e8ca25560be9358e03c1405d7c956d20a1838c3c709b9b51c",
            ),
        ],
        on_request: true,
        license: Some("xess-license"),
        signer: None,
    },
    // Of the same release and into the same folder as the package above, and apart from it: whoever has XeSS's frame
    // generation is not told that a file is missing. Its licence files have names of their own, so that neither package
    // is taken for installed, nor loses a file, with the other.
    Package {
        id: XESS_UPSCALER,
        title: "Intel XeSS Super Resolution 3.0.2",
        detail: "Intel XeSS upscaling (libxess.dll), from Intel's release: made for Intel Arc, runs on every card. Downloaded only when XeSS is the upscaler; under Intel's licence (XeSS-SR-LICENSE.txt).",
        folder: "xess",
        source: Source::Archive {
            url: "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip",
            pin: Some("88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990"),
            size: None,
        },
        members: &[
            Member::new(
                "libxess.dll",
                "bin/libxess.dll",
                "251659dd84a3e84de67c886a4186e01f3eca49b00641906fe38bb6b807e5d5b7",
            )
            .sized(77_795_704),
            Member::new(
                "XeSS-SR-LICENSE.txt",
                "LICENSE.txt",
                "784be42c39a4a4d03cf85d88e15e59d75828fca773ce45b8dbfffbd7eaf208df",
            ),
            Member::new(
                "XeSS-SR-third-party-programs.txt",
                "third-party-programs.txt",
                "e8d8899dbfc4de0e8ca25560be9358e03c1405d7c956d20a1838c3c709b9b51c",
            ),
        ],
        on_request: true,
        license: Some("xess-license"),
        signer: Some("Intel Corporation"),
    },
    Package {
        id: crate::card_textures::PACKAGE,
        title: "Microsoft DirectStorage 1.4.0",
        detail: "Microsoft's DirectStorage (dstorage.dll, dstoragecore.dll), from its NuGet package: the card then unpacks the textures the native engine kept. Downloaded only when those are turned on; under Microsoft's licence (LICENSE.txt).",
        folder: "dstorage",
        source: Source::Archive {
            url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.directstorage/1.4.0/microsoft.direct3d.directstorage.1.4.0.nupkg",
            pin: Some("0838e7f71b14acfbd1ac7ecc5e943f6c95e4f4e679e8a67f8ff6e7c102414321"),
            size: Some(4_521_454),
        },
        members: &[
            Member::new(
                "dstorage.dll",
                "native/bin/x64/dstorage.dll",
                "7f8d110fff4aaba15ba50135daf0584faa098942dc24f5853abfc66bd617e19d",
            )
            .sized(207_128),
            Member::new(
                "dstoragecore.dll",
                "native/bin/x64/dstoragecore.dll",
                "7a5d3c9b5dee9ac9ac10af6761f5bb46b498f57c45b87bfa50aaf95210490cd8",
            )
            .sized(2_842_952),
            Member::new("LICENSE.txt", "LICENSE.txt", "bb689acff3c600d66216dab91dfcec34016cb0b7dffd7a19bd8b761df7932803"),
        ],
        on_request: true,
        license: Some("dstorage-license"),
        signer: Some("Microsoft Corporation"),
    },
    Package {
        id: "dlss-nr",
        title: "NVIDIA DLSS 5 Neural Rendering",
        detail: "NVIDIA's nvngx_dlssnr.dll for DLSS 5 (Neural Rendering) on GeForce RTX 50, taken from NVIDIA's RTX Remix 1.6.1 release (188 MB download, 254 MB kept) and not redistributed by the launcher. Downloaded only on request.",
        folder: "dlssnr",
        source: Source::Archive {
            url: RTX_REMIX_URL,
            pin: Some(RTX_REMIX_SHA256),
            size: Some(RTX_REMIX_SIZE),
        },
        // Only the DLL is taken from the archive (at its root); the archive is deleted once it is out.
        members: &[Member::new("nvngx_dlssnr.dll", "nvngx_dlssnr.dll", DLSS_NR_SHA256).sized(DLSS_NR_SIZE)],
        on_request: true,
        license: None,
        signer: Some("NVIDIA Corporation"),
    },
    // The pins are those of skuza-oss/vodka's launcher (`launcher/src-tauri/src/runtimes.rs`, `926b76cb0`,
    // GPL-3.0-or-later); the file is NVIDIA's, checked to be signed by NVIDIA before it is kept.
    Package {
        id: "dlss-latewarp",
        title: "NVIDIA Reflex 2 Frame Warp 310.7",
        detail: "NVIDIA's nvngx_latewarp.dll, used only by Frame Warp (off by default, F1 > Advanced). Downloaded from a third-party repository, not from NVIDIA or Mandy; its SHA-256 and NVIDIA signature are checked. Downloaded only on request.",
        folder: "dlss",
        source: Source::Files {
            base: "https://github.com/skuza-oss/vodka-runtimes/releases/download/latewarp-310.7",
        },
        // Its size, as the release lists it.
        members: &[Member::new(
            "nvngx_latewarp.dll",
            "",
            "4cd075c1602458f731480db39c8c84965fb15c36e77c5ecc3304a6c199a893d2",
        )
        .sized(931_952)],
        on_request: true,
        license: None,
        signer: Some("NVIDIA Corporation"),
    },
    // Never on NGX's search path: the game loads it itself from its own folder (`dlss-nr-compat\`), after its SHA-256.
    Package {
        id: "dlss-nr-compat",
        title: "DLSS 5 Neural Rendering, compatibility build (unsigned, third-party, experimental, RTX 20/30/40)",
        detail: "A compatibility build (310.9.16) of nvngx_dlssnr.dll that NVIDIA did not sign, made by third parties, for DLSS 5 (Neural Rendering) on GeForce RTX 20, 30 and 40 cards. Experimental. The game loads it itself, from its own folder, only if its SHA-256 is the one pinned here. Taken from a third-party release (192 MB download) and not redistributed by the launcher. Downloaded only on request.",
        folder: "dlss-nr-compat",
        source: Source::Archive {
            url: DLSS_NR_COMPAT_URL,
            pin: Some(DLSS_NR_COMPAT_ARCHIVE_SHA256),
            size: Some(DLSS_NR_COMPAT_ARCHIVE_SIZE),
        },
        // Only the DLL is taken from the archive (at its root).
        members: &[Member::new("nvngx_dlssnr.dll", "nvngx_dlssnr.dll", DLSS_NR_COMPAT_SHA256).up_to(DLSS_NR_COMPAT_MOST)],
        on_request: true,
        license: None,
        signer: None,
    },
    Package {
        id: "streamline",
        title: "NVIDIA Streamline 2.14.16",
        detail: "NVIDIA Streamline: shows DLSS's generated frames evenly, with Reflex. What the game uses by itself for DLSS frame generation on RTX 40/50; RTX 20/30 need the MFG Unlocker too.",
        folder: "streamline",
        source: Source::Archive {
            url: "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip",
            pin: Some("32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b"),
            size: None,
        },
        // Member pins come from the archive verified against the release pin above.
        members: &[
            Member::new(
                "sl.interposer.dll",
                "bin/x64/sl.interposer.dll",
                "b1d7395aebd7b9722841d64dcf7433680020b6a8e421f851c16d5ba0c2182edf",
            ),
            Member::new(
                "sl.common.dll",
                "bin/x64/sl.common.dll",
                "38eea3b4209afc455636ea372b5933d65fcc13becec6c84d101dcfc4d8648f75",
            ),
            Member::new(
                "sl.dlss_g.dll",
                "bin/x64/sl.dlss_g.dll",
                "3ed9538df724993bea8a050195a6a78b9c8c8a566d5b05ade477aab3c390e90f",
            ),
            Member::new(
                "sl.reflex.dll",
                "bin/x64/sl.reflex.dll",
                "443577e869352436ff7ec8f4d9c90418d3e95368436ce219261e0f4f07a38122",
            ),
            Member::new(
                "sl.pcl.dll",
                "bin/x64/sl.pcl.dll",
                "5698c38e722318681f215c9fe68e45b9bedd51378acc699d8eee26e961e57770",
            ),
            Member::new(
                "nvngx_dlssg.dll",
                "bin/x64/nvngx_dlssg.dll",
                "8d59d49b36410dd6b62fef2503a5871d347415bd85d943fa0848563a95dd50c7",
            ),
        ],
        on_request: false,
        license: None,
        signer: None,
    },
    Package {
        id: "mfg",
        title: "Universal MFG-Unlocker 1.7.3",
        detail: "Unlocks native Streamline DLSS Frame Generation (2×–4×) on GeForce RTX 20/30 series (dashdogy/MFG-Unlocker).",
        folder: "mfg",
        source: Source::Archive {
            url: "https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip",
            pin: Some("004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222"),
            size: None,
        },
        members: &[Member::new(
            "MFGUnlocker.dll",
            "MFGUnlocker.dll",
            "ae31d1d40ad47c017e7a61c94b40ee828475ebc544bf4a84711c70b7fa46db7c",
        )],
        on_request: false,
        license: None,
        signer: None,
    },
    // Apart from `dlss`, which stays ready without it, and last: the packages install in this order and a failure stops
    // the rest. On an RTX card it installs by itself, as F1 can turn the option on where the launcher cannot help.
    // Without it NGX takes the driver's copy, whatever its version, or has none.
    Package {
        id: "dlss-rr",
        title: "NVIDIA DLSS Ray Reconstruction 310.9.16",
        detail: "The file DLSS Ray Reconstruction needs on NVIDIA RTX cards (nvngx_dlssd.dll, 48 MB download). The option itself is off by default.",
        folder: "dlss",
        source: Source::Files { base: NVIDIA_DLSS },
        members: &[Member::new(
            "nvngx_dlssd.dll",
            "",
            "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee",
        )
        .sized(48_343_664)],
        on_request: false,
        license: None,
        signer: Some("NVIDIA Corporation"),
    },
];

#[derive(Clone, Copy, PartialEq, Serialize)]
enum State {
    Verified,
    Installed,
    Missing,
}

#[derive(Serialize)]
pub struct Status {
    id: &'static str,
    title: &'static str,
    detail: &'static str,
    folder: &'static str,
    status: State,
    missing: Vec<&'static str>,
    mismatched: Vec<&'static str>,
    #[serde(rename = "onRequest")]
    on_request: bool,
    license: Option<&'static str>,
    /// The folder `folder` lies in, where that is not leonida.exe's.
    #[serde(skip_serializing_if = "Option::is_none")]
    root: Option<String>,
}

#[derive(Clone, Serialize)]
struct Progress<'a> {
    id: &'static str,
    message: &'a str,
    bytes: u64,
    total: Option<u64>,
}

fn progress(app: &AppHandle, package: &Package, message: &str, bytes: u64, total: Option<u64>) {
    let _ = app.emit(
        "runtime-progress",
        Progress {
            id: package.id,
            message,
            bytes,
            total,
        },
    );
}

/// The SHA-256 of what `source` gives, in lowercase hex; more than the download limit is an error.
pub(crate) fn hash(source: impl Read) -> Result<String> {
    hash_up_to(source, MAX_DOWNLOAD)
}

/// The SHA-256 of what `source` gives, in lowercase hex; more than `limit` bytes is an error.
pub(crate) fn hash_up_to(source: impl Read, limit: u64) -> Result<String> {
    let mut hash = Sha256::new();
    std::io::copy(&mut source.take(limit + 1), &mut hash).and_then(|bytes| {
        if bytes > limit {
            Err(std::io::Error::other("File exceeds the download limit"))
        } else {
            Ok(bytes)
        }
    })?;
    Ok(format!("{:x}", hash.finalize()))
}

pub(crate) fn verify(actual: &str, expected: &str, file: &str) -> Result<()> {
    ensure!(
        actual.eq_ignore_ascii_case(expected),
        "SHA-256 mismatch for {file}. Expected {expected}, received {actual}"
    );
    Ok(())
}

fn status(root: &Path, package: &Package) -> Status {
    let dir = root.join(package.folder);
    let mut missing = Vec::new();
    let mut mismatched = Vec::new();
    for member in package.members {
        let file = dir.join(member.name);
        if !file.is_file() {
            missing.push(member.name);
        } else if member
            .size
            .is_some_and(|size| fs::metadata(&file).map_or(true, |meta| meta.len() != size))
            || !File::open(file)
                .ok()
                .and_then(|file| hash_up_to(file, member.limit()).ok())
            .is_some_and(|actual| actual.eq_ignore_ascii_case(member.sha256))
        {
            mismatched.push(member.name);
        }
    }
    let status = if !missing.is_empty() {
        State::Missing
    } else if !mismatched.is_empty() {
        State::Installed
    } else {
        State::Verified
    };
    Status {
        id: package.id,
        title: package.title,
        detail: package.detail,
        folder: package.folder,
        status,
        missing,
        mismatched,
        on_request: package.on_request,
        license: package.license,
        root: None,
    }
}

/// A package's file that the game will not find.
#[derive(Debug, PartialEq, Serialize)]
pub struct Gone {
    package: &'static str,
    /// Under leonida.exe's folder: `dlss\nvngx_dlss.dll`.
    file: String,
}

/// The first DLL of each package that is in neither place the game takes it from. A package installed only on request
/// counts while something of it is there: it was installed.
pub fn gone(root: &Path, game_dir: &Path) -> Vec<Gone> {
    let found = |package: &Package, name: &str| {
        crate::process::resolve_runtime_dir(root, game_dir, package.folder, name).is_some()
    };
    let installed = |package: &Package| !package.on_request || package.members.iter().any(|m| found(package, m.name));
    PACKAGES
        .iter()
        .filter(|package| installed(package))
        .filter_map(|package| {
            let member = package.members.iter().find(|m| m.name.ends_with(".dll") && !found(package, m.name))?;
            let file = Path::new(package.folder).join(member.name).display().to_string();
            Some(Gone { package: package.id, file })
        })
        .collect()
}

pub fn list(root: Option<&Path>) -> Vec<Status> {
    PACKAGES
        .iter()
        .map(|package| {
            if let Some(root) = root {
                status(root, package)
            } else {
                Status {
                    id: package.id,
                    title: package.title,
                    detail: package.detail,
                    folder: package.folder,
                    status: State::Missing,
                    missing: package.members.iter().map(|file| file.name).collect(),
                    mismatched: Vec::new(),
                    on_request: package.on_request,
                    license: package.license,
                    root: None,
                }
            }
        })
        .collect()
}

fn download(
    app: &AppHandle,
    client: &Client,
    package: &Package,
    dir: &Path,
    url: &str,
    name: &str,
    limit: u64,
) -> Result<NamedTempFile> {
    fetch_up_to(client, url, name, NamedTempFile::new_in(dir)?, limit, &mut |bytes, total| {
        progress(app, package, name, bytes, total)
    })
}

/// The HTTPS client of the launcher's downloads (runtimes, mods).
pub(crate) fn client() -> Result<Client> {
    Ok(Client::builder()
        .https_only(true)
        .connect_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(900))
        .user_agent("LEONIDA Launcher/0.1")
        .build()?)
}

/// Downloads `url` into `file` (at most the download limit), telling `on_progress` the bytes received and the total
/// the server announced, at most every 100 ms and once at the end; the file is rewound for reading.
pub(crate) fn fetch<F: Write + Seek>(
    client: &Client,
    url: &str,
    name: &str,
    file: F,
    on_progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<F> {
    fetch_up_to(client, url, name, file, MAX_DOWNLOAD, on_progress)
}

/// `error` of a download, with the code the window has a sentence for when nobody answered, or no longer: this PC has no
/// internet, or the site is out. A site that answered that it has no such file keeps its own words.
pub fn told_offline(error: anyhow::Error) -> anyhow::Error {
    let unanswered = error.chain().any(|cause| {
        // What stops in the middle comes as an I/O error that holds the other.
        let inside = cause.downcast_ref::<std::io::Error>().and_then(|io| io.get_ref()?.downcast_ref::<reqwest::Error>());
        cause.downcast_ref::<reqwest::Error>().or(inside).is_some_and(|error| !error.is_status())
    });
    if unanswered { error.context("[offline] Nobody answers") } else { error }
}

/// `fetch` with at most `limit` bytes.
pub(crate) fn fetch_up_to<F: Write + Seek>(
    client: &Client,
    url: &str,
    name: &str,
    mut file: F,
    limit: u64,
    on_progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<F> {
    let mut response = client
        .get(url)
        .send()
        .with_context(|| format!("Downloading {name}"))?
        .error_for_status()
        .with_context(|| format!("Downloading {name}"))?;
    let total = response.content_length();
    ensure!(
        total.is_none_or(|bytes| bytes <= limit),
        "{name} exceeds the download size limit"
    );
    let mut buffer = vec![0u8; 128 * 1024];
    let mut bytes = 0;
    let mut last = Instant::now();
    on_progress(0, total);
    loop {
        let read = response.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        bytes += read as u64;
        ensure!(
            bytes <= limit,
            "{name} exceeds the download size limit"
        );
        file.write_all(&buffer[..read])?;
        if last.elapsed() >= Duration::from_millis(100) {
            on_progress(bytes, total);
            last = Instant::now();
        }
    }
    on_progress(bytes, total);
    file.seek(SeekFrom::Start(0))?;
    Ok(file)
}

fn stage(mut source: impl Read, parent: &Path, member: &Member) -> Result<NamedTempFile> {
    // Stage on the runtime filesystem so persisting into a subdirectory is atomic.
    let mut output = NamedTempFile::new_in(parent)?;
    let limit = member.limit();
    let bytes = std::io::copy(&mut source.by_ref().take(limit + 1), &mut output)?;
    ensure!(
        bytes <= limit,
        "{} exceeds the file size limit",
        member.name
    );
    if let Some(size) = member.size {
        ensure!(
            bytes == size,
            "Size mismatch for {}. Expected {size} bytes, received {bytes}",
            member.name
        );
    }
    output.seek(SeekFrom::Start(0))?;
    verify(&hash_up_to(&mut output, limit)?, member.sha256, member.name)?;
    output.as_file().sync_all()?;
    Ok(output)
}

type Staged<'a> = Vec<(&'a Member, NamedTempFile)>;

/// The files of `archive` named by `members`, each checked against its pins, staged in `parent`; nothing else of the
/// archive is read out. A pinned archive size and SHA-256 are checked before the archive is opened.
fn extract<'a>(
    mut archive: impl Read + Seek,
    parent: &Path,
    members: &'a [Member],
    pin: Option<&str>,
    size: Option<u64>,
) -> Result<Staged<'a>> {
    if let Some(size) = size {
        let actual = archive.seek(SeekFrom::End(0))?;
        archive.seek(SeekFrom::Start(0))?;
        ensure!(
            actual == size,
            "Size mismatch for the runtime archive. Expected {size} bytes, received {actual}"
        );
    }
    if let Some(pin) = pin {
        verify(&hash_up_to(&mut archive, size.unwrap_or(MAX_DOWNLOAD))?, pin, "the runtime archive")?;
        archive.seek(SeekFrom::Start(0))?;
    }
    let mut archive = ZipArchive::new(archive).context("Opening the runtime archive")?;
    members
        .iter()
        .map(|member| {
            let entry = archive
                .by_name(member.in_archive)
                .with_context(|| format!("Finding {} in the runtime archive", member.in_archive))?;
            Ok((member, stage(entry, parent, member)?))
        })
        .collect()
}

/// As [`extract`], from an archive still on its server: only what holds `members` is downloaded, and `on_progress` is told
/// how much of it. Each file is checked against its own pins.
fn extract_parts<'a>(
    remote: Remote<'_>,
    parent: &Path,
    members: &'a [Member],
    on_progress: &mut dyn FnMut(u64, Option<u64>),
) -> Result<Staged<'a>> {
    let received = remote.received();
    let mut archive = ZipArchive::new(remote).context("Opening the runtime archive")?;
    let mut total = received.get();
    for member in members {
        let entry = archive
            .by_name(member.in_archive)
            .with_context(|| format!("Finding {} in the runtime archive", member.in_archive))?;
        total += entry.compressed_size();
    }
    let mut last = Instant::now();
    members
        .iter()
        .map(|member| {
            let inner = archive.by_name(member.in_archive)?;
            let told = Told { inner, received: received.clone(), total, last: &mut last, on_progress: &mut *on_progress };
            Ok((member, stage(told, parent, member)?))
        })
        .collect()
}

/// Reads the signer of a file's Authenticode signature: `path` names the file, `file` is it open for reading.
type SignerOf = fn(&Path, &File) -> Result<String>;

/// Who must have signed `package`'s DLLs, where that can be checked: only Windows reads an Authenticode signature
/// ([`authenticode_signer`]). Elsewhere each file's pinned SHA-256 alone says that it is the right one.
fn signer_to_check(package: &Package) -> Option<&'static str> {
    if cfg!(windows) { package.signer } else { None }
}

/// Each staged DLL carries a valid Authenticode signature by `signer` (`signer_of` reads it), when one is required.
fn check_signers(staged: &Staged<'_>, signer: Option<&str>, signer_of: SignerOf) -> Result<()> {
    let Some(expected) = signer else {
        return Ok(());
    };
    for (member, file) in staged.iter().filter(|(member, _)| member.name.to_ascii_lowercase().ends_with(".dll")) {
        let actual = signer_of(file.path(), file.as_file())
            .with_context(|| format!("Checking the signature of {}", member.name))?;
        ensure!(
            actual == expected,
            "Signature check failed for {}: signed by {actual}, not {expected}",
            member.name
        );
    }
    Ok(())
}

/// The signer of `path`'s Authenticode signature, once Windows found the signature valid (`WinVerifyTrust`, the
/// generic verify action, no UI); an unsigned file or a signature that does not hold is an error. Revocation is not
/// looked up online: the files are pinned by their SHA-256 already.
#[cfg(windows)]
pub(crate) fn authenticode_signer(path: &Path, file: &File) -> Result<String> {
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};
    use windows::{
        Win32::{
            Foundation::{HANDLE, HWND, INVALID_HANDLE_VALUE},
            Security::{
                Cryptography::{CERT_NAME_SIMPLE_DISPLAY_TYPE, CertGetNameStringW},
                WinTrust::{
                    WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
                    WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_NONE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
                    WTD_STATEACTION_VERIFY, WTD_UI_NONE, WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain,
                    WTHelperProvDataFromStateData, WinVerifyTrust,
                },
            },
        },
        core::PCWSTR,
    };

    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(wide.as_ptr()),
        hFile: HANDLE(file.as_raw_handle()),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    let no_ui = HWND(INVALID_HANDLE_VALUE.0);
    // SAFETY: `data` points at `info`, which points at `wide` and the open file; all outlive both calls, and the
    // state WinVerifyTrust keeps is released by the closing call below whatever the outcome.
    let status = unsafe { WinVerifyTrust(no_ui, &mut action, (&raw mut data).cast()) };
    let signer = (|| -> Result<String> {
        ensure!(
            status == 0,
            "the file has no valid Authenticode signature (WinVerifyTrust 0x{:08X})",
            status as u32
        );
        // SAFETY: the provider data, signer and certificate belong to the verify state, alive until the close below;
        // each pointer is checked before it is read.
        unsafe {
            let provider = WTHelperProvDataFromStateData(data.hWVTStateData);
            ensure!(!provider.is_null(), "the signature's provider data could not be read");
            let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
            ensure!(!signer.is_null(), "the signature has no signer");
            let cert = WTHelperGetProvCertFromChain(signer, 0);
            ensure!(!cert.is_null() && !(*cert).pCert.is_null(), "the signer has no certificate");
            let needed = CertGetNameStringW((*cert).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, None);
            ensure!(needed > 1, "the signer's certificate has no name");
            let mut name = vec![0u16; needed as usize];
            let written = CertGetNameStringW((*cert).pCert, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut name));
            Ok(String::from_utf16_lossy(&name[..(written as usize).saturating_sub(1)]))
        }
    })();
    data.dwStateAction = WTD_STATEACTION_CLOSE;
    // SAFETY: as above; this releases the verify state.
    unsafe { WinVerifyTrust(no_ui, &mut action, (&raw mut data).cast()) };
    signer
}

#[cfg(not(windows))]
pub(crate) fn authenticode_signer(_path: &Path, _file: &File) -> Result<String> {
    bail!("Authenticode signatures can only be checked on Windows")
}

/// Takes `members` out of a downloaded (or chosen) archive, checks them (archive size and SHA-256, each file's size
/// and SHA-256, the DLLs' signer) and only then writes them into `dir`. The archive is closed (a downloaded one,
/// deleted) as soon as the files are out of it; a failed check writes nothing.
fn install_archive(
    archive: impl Read + Seek,
    dir: &Path,
    members: &[Member],
    pin: Option<&str>,
    size: Option<u64>,
    signer: Option<&str>,
    signer_of: SignerOf,
) -> Result<()> {
    let staged = extract(archive, dir, members, pin, size)?;
    check_signers(&staged, signer, signer_of)?;
    commit(dir, staged)
}

fn commit(dir: &Path, staged: Staged<'_>) -> Result<()> {
    for (member, file) in staged {
        let destination = dir.join(member.name);
        if let Some(parent) = destination.parent() {
            fs::create_dir_all(parent)?;
        }
        file.persist(&destination)
            .with_context(|| format!("Installing {}", destination.display()))?;
    }
    Ok(())
}

/// Whether the package of that id is any use there: on a Mac (`mac`) AMD's frame generation alone, which runs on Apple's Direct3D too.
fn is_for(id: &str, mac: bool) -> bool {
    !mac || id == "fsr"
}

/// Those of use on this system, which lie in `root`: said on a Mac, where that is not leonida.exe's folder.
pub fn here(all: Vec<Status>, root: &Path) -> Vec<Status> {
    let mac = cfg!(target_os = "macos");
    let said = mac.then(|| root.display().to_string());
    all.into_iter().filter(|status| is_for(status.id, mac)).map(|status| Status { root: said.clone(), ..status }).collect()
}

/// "Install All Missing" installs `package`: missing, and not one installed only on request (Intel's XeSS, only
/// when XeFG or XeSS is picked).
fn in_install_all(package: &Package, current: &Status) -> bool {
    current.status == State::Missing && !package.on_request
}

fn lookup(id: &str) -> Result<&'static Package> {
    PACKAGES
        .iter()
        .find(|package| package.id == id)
        .context("Unknown runtime package")
}

fn install_one(
    app: &AppHandle,
    client: &Client,
    root: &Path,
    package: &Package,
    current: &Status,
) -> Result<()> {
    let dir = root.join(package.folder);
    let made = !dir.exists();
    fs::create_dir_all(&dir)?;
    let result = install_into(app, client, package, current, &dir);
    if result.is_err() && made {
        // Nothing is kept of a failed install: the folder made for it goes too (only when empty).
        let _ = fs::remove_dir(&dir);
    }
    result
}

fn install_into(app: &AppHandle, client: &Client, package: &Package, current: &Status, dir: &Path) -> Result<()> {
    let signer = signer_to_check(package);
    let dir = dir.to_owned();
    let staged = match package.source {
        Source::Archive { url, pin, size } => {
            let mut told = |bytes, total| progress(app, package, "Downloading the files needed", bytes, total);
            let parts = Remote::at(client, url).and_then(|remote| extract_parts(remote, &dir, package.members, &mut told));
            // A server without parts, or a connection that failed in one: the whole archive, as ever.
            if let Ok(staged) = parts {
                check_signers(&staged, signer, authenticode_signer)?;
                progress(app, package, "Installing verified files", 0, None);
                return commit(&dir, staged);
            }
            let file = download(
                app,
                client,
                package,
                &dir,
                url,
                "Downloading official archive",
                size.unwrap_or(MAX_DOWNLOAD),
            )?;
            progress(app, package, "Verifying archive files", 0, None);
            // The archive (a temporary file) is deleted once the files are out of it, whatever the checks say.
            return install_archive(file, &dir, package.members, pin, size, signer, authenticode_signer);
        }
        Source::Files { base } => {
            let mut staged = Vec::new();
            for member in package.members.iter().filter(|member| {
                current.missing.contains(&member.name) || current.mismatched.contains(&member.name)
            }) {
                let file = download(
                    app,
                    client,
                    package,
                    &dir,
                    &format!("{base}/{}", member.name),
                    member.name,
                    member.limit(),
                )?;
                staged.push((member, stage(file, &dir, member)?));
            }
            staged
        }
    };
    check_signers(&staged, signer, authenticode_signer)?;
    progress(app, package, "Installing verified files", 0, None);
    commit(&dir, staged)
}

pub fn install(app: &AppHandle, root: &Path, id: Option<&str>) -> Result<()> {
    let client = client()?;
    if let Some(id) = id {
        let package = lookup(id)?;
        let current = status(root, package);
        if current.status != State::Verified {
            install_one(app, &client, root, package, &current)?;
        }
        return Ok(());
    }
    let mut errors = Vec::new();
    for package in PACKAGES.iter().filter(|package| is_for(package.id, cfg!(target_os = "macos"))) {
        let current = status(root, package);
        if in_install_all(package, &current)
            && let Err(error) = install_one(app, &client, root, package, &current)
        {
            errors.push(format!("{}: {error:#}", package.title));
        }
    }
    ensure!(errors.is_empty(), "{}", errors.join("\n"));
    Ok(())
}

pub fn import(app: &AppHandle, root: &Path, id: &str, files: &[PathBuf]) -> Result<()> {
    let package = lookup(id)?;
    let dir = root.join(package.folder);
    ensure!(!files.is_empty(), "Choose at least one runtime file");
    fs::create_dir_all(&dir)?;
    let mut staged = Vec::new();
    for file in files {
        let display = file
            .file_name()
            .context("Missing file name")?
            .to_string_lossy();
        progress(app, package, &format!("Verifying {display}"), 0, None);
        let mut source = File::open(file).with_context(|| format!("Opening {}", file.display()))?;
        let limit = match package.source {
            Source::Archive { size: Some(size), .. } => size,
            _ => MAX_DOWNLOAD,
        };
        let actual = hash_up_to(&mut source, limit)?;
        source.seek(SeekFrom::Start(0))?;
        if let Some(member) = package
            .members
            .iter()
            .find(|member| actual.eq_ignore_ascii_case(member.sha256))
        {
            staged.push((member, stage(source, &dir, member)?));
        } else if let Source::Archive { pin, size, .. } = package.source {
            staged.extend(
                extract(source, &dir, package.members, pin, size).with_context(|| {
                    format!(
                        "{} is not a verified file or archive for {}",
                        display, package.title
                    )
                })?,
            );
        } else {
            bail!(
                "SHA-256 mismatch: {display} does not match a file for {}",
                package.title
            );
        }
    }
    let signer = signer_to_check(package);
    check_signers(&staged, signer, authenticode_signer)?;
    commit(&dir, staged)
}

/// Removes the files of a package installed only on request (`on_request`), and its folder when nothing else is left
/// in it. A file already gone is not an error.
pub fn remove(root: &Path, id: &str) -> Result<()> {
    let package = lookup(id)?;
    ensure!(package.on_request, "{} is not removed from the launcher", package.title);
    let dir = root.join(package.folder);
    for member in package.members {
        let file = dir.join(member.name);
        match fs::remove_file(&file) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error).with_context(|| format!("Removing {}", file.display())),
        }
    }
    if !package.folder.is_empty() {
        let _ = fs::remove_dir(&dir);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The packages installed only on request: Intel's XeSS (XeFG, and its upscaler), NVIDIA's DLSS 5 (Neural
    /// Rendering), its compatibility build and Reflex 2 Frame Warp.
    const ON_REQUEST: [&str; 7] = ["fsr-rr", "xess", XESS_UPSCALER, crate::card_textures::PACKAGE, "dlss-nr", "dlss-nr-compat", "dlss-latewarp"];

    fn write_member(dir: &Path, name: &str, body: &[u8]) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(name), body).unwrap();
    }

    /// A DLL is gone when it is in neither folder the game looks in; a package on request only once installed.
    #[test]
    fn a_dll_that_went_is_told_by_package() {
        let (root, game) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for package in PACKAGES.iter().filter(|package| !package.on_request) {
            for member in package.members {
                write_member(&root.path().join(package.folder), member.name, b"x");
            }
        }
        let gone = || gone(root.path(), game.path()).into_iter().map(|g| (g.package, g.file)).collect::<Vec<_>>();
        assert_eq!(gone(), [], "XeSS, DLSS 5 and Frame Warp were never asked for");
        fs::remove_file(root.path().join("dlss/nvngx_dlss.dll")).unwrap();
        fs::remove_file(root.path().join("streamline/sl.common.dll")).unwrap();
        let file = |folder: &str, name: &str| Path::new(folder).join(name).display().to_string();
        assert_eq!(gone(), [("dlss", file("dlss", "nvngx_dlss.dll")), ("streamline", file("streamline", "sl.common.dll"))]);
        // The game takes it from its own folder too.
        write_member(&game.path().join("bin").join("dlss"), "nvngx_dlss.dll", b"x");
        write_member(&root.path().join("xess"), "LICENSE.txt", b"x");
        assert_eq!(gone(), [("xess", file("xess", "libxess_fg.dll")), ("streamline", file("streamline", "sl.common.dll"))]);
        // Files other than DLLs are not what the game misses.
        fs::remove_file(root.path().join("LICENSE.txt")).unwrap();
        assert_eq!(gone().len(), 2);
    }

    #[test]
    fn dlss_package_carries_frame_generation_beside_upscaling() {
        let dlss = lookup("dlss").unwrap();
        assert_eq!(dlss.folder, "dlss");
        let dlssg = dlss
            .members
            .iter()
            .find(|member| member.name == "nvngx_dlssg.dll")
            .expect("nvngx_dlssg.dll belongs to the DLSS runtime");
        assert!(matches!(dlss.source, Source::Files { .. }));
        // The same 310.9.16 build the Streamline package installs.
        let streamline = lookup("streamline").unwrap();
        let sl_dlssg = streamline
            .members
            .iter()
            .find(|member| member.name == "nvngx_dlssg.dll")
            .unwrap();
        assert!(dlssg.sha256.eq_ignore_ascii_case(sl_dlssg.sha256));
    }

    #[test]
    fn dlss_install_without_frame_generation_needs_repair() {
        let temp = tempfile::tempdir().unwrap();
        let dlss = lookup("dlss").unwrap();
        // Only the upscaler present (contents are not the real DLL, so it is mismatched too).
        write_member(&temp.path().join("dlss"), "nvngx_dlss.dll", b"x");
        let current = status(temp.path(), dlss);
        assert!(current.status == State::Missing);
        assert_eq!(current.missing, vec!["nvngx_dlssg.dll"]);
        assert_eq!(current.mismatched, vec!["nvngx_dlss.dll"]);
        // Nothing installed: both files are reported missing.
        let empty = tempfile::tempdir().unwrap();
        let current = status(empty.path(), dlss);
        assert!(current.status == State::Missing);
        assert_eq!(current.missing, vec!["nvngx_dlss.dll", "nvngx_dlssg.dll"]);
    }

    /// Intel's XeSS frame generation: from Intel's own release, archive and files pinned, the two DLLs XeFG loads
    /// (not the 78 MB upscaler) and Intel's licence, into `xess\` beside leonida.exe; installed only on request.
    #[test]
    fn xess_package_is_intels_pinned_release_installed_on_request() {
        let xess = lookup("xess").unwrap();
        assert_eq!(xess.folder, "xess");
        assert!(xess.on_request);
        assert_eq!(xess.license, Some("xess-license"));
        match xess.source {
            Source::Archive { url, pin, .. } => {
                assert!(url.starts_with("https://github.com/intel/xess/releases/download/v3.0.2/"), "{url}");
                assert_eq!(pin, Some("88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990"));
            }
            Source::Files { .. } => panic!("the XeSS SDK comes as Intel's release archive"),
        }
        let names: Vec<_> = xess.members.iter().map(|m| m.name).collect();
        assert_eq!(names, ["libxess_fg.dll", "libxell.dll", "LICENSE.txt", "third-party-programs.txt"]);
        for member in xess.members {
            assert_eq!(member.sha256.len(), 64, "{}", member.name);
            assert!(member.sha256.bytes().all(|b| b.is_ascii_hexdigit()), "{}", member.name);
        }
        // Every other package but DLSS 5 keeps its place in "Install All Missing".
        for package in PACKAGES.iter().filter(|p| !ON_REQUEST.contains(&p.id)) {
            assert!(!package.on_request, "{}", package.id);
        }
    }

    /// XeSS's upscaler: `libxess.dll` out of the very release XeFG's files come from, signed by Intel, beside them; the two
    /// packages come and go apart.
    #[test]
    fn xess_upscaler_is_intels_dll_of_the_same_release_beside_xefg_and_apart_from_it() {
        let (fg, sr) = (lookup("xess").unwrap(), lookup(XESS_UPSCALER).unwrap());
        assert_eq!((sr.folder, sr.on_request, sr.license), (fg.folder, true, fg.license));
        assert_eq!(sr.signer, Some("Intel Corporation"));
        let (Source::Archive { url: a, pin: b, .. }, Source::Archive { url: c, pin: d, .. }) = (&fg.source, &sr.source) else {
            panic!("both come as Intel's release archive")
        };
        assert_eq!((a, b), (c, d));
        let dll = &sr.members[0];
        assert_eq!((dll.name, dll.in_archive, dll.size), ("libxess.dll", "bin/libxess.dll", Some(77_795_704)));
        // The same licence, under a name of its own.
        for member in &sr.members[1..] {
            let theirs = fg.members.iter().find(|m| m.in_archive == member.in_archive).unwrap();
            assert_eq!(theirs.sha256, member.sha256);
        }
        assert!(sr.members.iter().all(|m| fg.members.iter().all(|other| other.name != m.name)));
        // One installed is not the other: none is told gone, and the one taken away leaves the other whole.
        let (root, game) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
        for (one, other) in [(fg, sr), (sr, fg)] {
            let dir = root.path().join("xess");
            for member in one.members {
                write_member(&dir, member.name, b"x");
            }
            let told = gone(root.path(), game.path());
            assert!(told.iter().all(|g| g.package != fg.id && g.package != sr.id), "{told:?}");
            assert!(status(root.path(), other).status == State::Missing);
            remove(root.path(), other.id).unwrap();
            assert!(one.members.iter().all(|m| dir.join(m.name).is_file()));
            remove(root.path(), one.id).unwrap();
            assert!(!dir.exists());
        }
    }

    /// Intel's own files, out of its release archive on this PC (`LEONIDA_TEST_XESS_ARCHIVE`): each is the pinned one, and
    /// the upscaler's DLL is signed by Intel. `cargo test -- --ignored intels_archive_gives`.
    #[test]
    #[cfg(windows)]
    #[ignore = "needs LEONIDA_TEST_XESS_ARCHIVE, a path to Intel's XeSS_SDK_3.0.2.zip"]
    fn intels_archive_gives_the_pinned_upscaler_signed_by_intel() {
        let archive = PathBuf::from(std::env::var_os("LEONIDA_TEST_XESS_ARCHIVE").expect("LEONIDA_TEST_XESS_ARCHIVE"));
        let root = tempfile::tempdir().unwrap();
        for id in ["xess", XESS_UPSCALER] {
            let package = lookup(id).unwrap();
            let Source::Archive { pin, size, .. } = package.source else { panic!("an archive") };
            let (dir, file) = (root.path().join(package.folder), File::open(&archive).unwrap());
            fs::create_dir_all(&dir).unwrap();
            install_archive(file, &dir, package.members, pin, size, signer_to_check(package), authenticode_signer).unwrap();
            assert!(status(root.path(), package).status == State::Verified, "{id}");
        }
    }

    /// The other packages are for Windows, or for cards no Mac has.
    #[test]
    fn a_mac_has_amds_frame_generation_alone() {
        let of = |mac: bool| PACKAGES.iter().filter(|package| is_for(package.id, mac)).map(|package| package.id).collect::<Vec<_>>();
        assert_eq!((of(true), of(false).len()), (vec!["fsr"], PACKAGES.len()));
        let here: Vec<_> = here(list(None), Path::new("/a folder")).iter().map(|status| status.id).collect();
        assert_eq!(here, of(cfg!(target_os = "macos")));
        // (The window goes by leonida.exe's folder unless it is told of another.)
        let told = super::here(list(None), Path::new("/a folder")).into_iter().all(|status| status.root.is_some());
        assert_eq!(told, cfg!(target_os = "macos"));
    }

    #[test]
    fn install_all_leaves_out_packages_installed_on_request() {
        let empty = tempfile::tempdir().unwrap();
        for package in PACKAGES {
            let current = status(empty.path(), package);
            assert!(current.status == State::Missing);
            assert_eq!(in_install_all(package, &current), !ON_REQUEST.contains(&package.id), "{}", package.id);
        }
    }

    fn zip_of(files: &[(&str, &[u8])]) -> std::io::Cursor<Vec<u8>> {
        let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        for (name, body) in files {
            writer.start_file(*name, options).unwrap();
            writer.write_all(body).unwrap();
        }
        let mut cursor = writer.finish().unwrap();
        cursor.set_position(0);
        cursor
    }

    /// Only the parts that hold the files asked for are downloaded, and each file is still checked against its pin.
    #[test]
    fn files_come_out_of_an_archive_on_a_server_without_the_rest() {
        const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let noise: Vec<u8> = (0..3_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
        let archive = zip_of(&[("big/first.bin", &noise), ("bin/libxell.dll", b"abc"), ("big/last.bin", &noise)]).into_inner();
        let (members, wrong) =
            ([Member::new("libxell.dll", "bin/libxell.dll", ABC)], [Member::new("libxell.dll", "big/last.bin", ABC)]);
        let temp = tempfile::tempdir().unwrap();
        let take = |members: &'static [Member], cut| {
            let (remote, asked) = crate::partial::tests::served(archive.clone(), 4096, cut);
            let (received, mut told) = (remote.received(), Vec::new());
            let staged = extract_parts(remote, temp.path(), members, &mut |bytes, total| told.push((bytes, total)));
            (staged, received.get(), asked.borrow().len(), told)
        };
        let members: &'static [Member] = Box::leak(Box::new(members));
        let (staged, received, asked, told) = take(members, None);
        commit(temp.path(), staged.unwrap()).unwrap();
        assert_eq!(fs::read(temp.path().join("libxell.dll")).unwrap(), b"abc");
        assert!(received < 10_000 && asked == 1, "{received} bytes in {asked} requests");
        assert!(told.iter().all(|&(bytes, total)| Some(bytes) <= total));

        let wrong: &'static [Member] = Box::leak(Box::new(wrong));
        assert!(format!("{:#}", take(wrong, None).0.err().expect("refused")).contains("mismatch"));
        assert!(take(members, Some(0)).0.is_err(), "a cut answer gives no file");
        let absent: &'static [Member] = Box::leak(Box::new([Member::new("x.dll", "bin/x.dll", ABC)]));
        assert!(take(absent, None).0.is_err());
    }

    /// A signature that this system cannot read must not stop a package whose files are the pinned ones.
    #[test]
    fn a_signed_package_asks_for_its_signature_only_where_it_can_be_read() {
        let signed: Vec<_> = PACKAGES.iter().filter(|package| package.signer.is_some()).collect();
        assert!(!signed.is_empty());
        for package in signed {
            assert_eq!(signer_to_check(package).is_some(), cfg!(windows), "{}", package.id);
            assert!(package.members.iter().all(|member| member.sha256.len() == 64), "{}", package.id);
        }
    }

    /// Goes to the network: `cargo test parts_of_the_real_archives -- --ignored --nocapture`.
    #[test]
    #[ignore = "downloads about 500 MB"]
    fn parts_of_the_real_archives_give_the_pinned_files() {
        let client = client().unwrap();
        for package in PACKAGES {
            let Source::Archive { url, .. } = package.source else { continue };
            let (temp, start) = (tempfile::tempdir().unwrap(), Instant::now());
            let remote = Remote::at(&client, url).unwrap_or_else(|error| panic!("{}: {error:#}", package.id));
            let (received, whole) = (remote.received(), remote.length());
            let staged = extract_parts(remote, temp.path(), package.members, &mut |_, _| {})
                .unwrap_or_else(|error| panic!("{}: {error:#}", package.id));
            let mb = |bytes: u64| bytes as f64 / 1e6;
            println!("{}: {} files, {:.1} of {:.1} MB in {:.1?}", package.id, staged.len(), mb(received.get()), mb(whole), start.elapsed());
            assert_eq!(staged.len(), package.members.len());
        }
    }

    /// Goes to the network: `cargo test real_lone_files -- --ignored --nocapture`.
    #[test]
    #[ignore = "downloads about 200 MB"]
    fn the_real_lone_files_are_the_pinned_ones() {
        let client = client().unwrap();
        for package in PACKAGES {
            let Source::Files { base } = package.source else { continue };
            let temp = tempfile::tempdir().unwrap();
            let staged: Staged<'_> = package
                .members
                .iter()
                .map(|member| {
                    let url = format!("{base}/{}", member.name);
                    let file = tempfile::tempfile().unwrap();
                    let file = fetch_up_to(&client, &url, member.name, file, member.limit(), &mut |_, _| {}).unwrap();
                    (member, stage(file, temp.path(), member).unwrap_or_else(|error| panic!("{}: {error:#}", package.id)))
                })
                .collect();
            check_signers(&staged, signer_to_check(package), authenticode_signer).unwrap();
            println!("{}: {} files, signer {:?}", package.id, staged.len(), package.signer);
        }
    }

    /// No internet, a site that is out, a download cut in the middle: the window has one sentence for them. An answer, or a
    /// file that is not the right one, is another matter.
    #[test]
    fn a_download_nobody_answers_is_told_from_the_others() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/a.dll", server.local_addr().unwrap());
        let answers = std::thread::spawn(move || {
            for answer in ["HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n", "HTTP/1.1 200 OK\r\nContent-Length: 9\r\n\r\nabc"] {
                let (mut asked, _) = server.accept().unwrap();
                let _ = asked.read(&mut [0; 1024]).unwrap();
                asked.write_all(answer.as_bytes()).unwrap();
            }
        });
        let download = || {
            let client = reqwest::blocking::Client::builder().no_proxy().pool_max_idle_per_host(0).build().unwrap();
            let failed = fetch(&client, &url, "a.dll", std::io::Cursor::new(Vec::new()), &mut |_, _| {}).unwrap_err();
            format!("{:#}", told_offline(failed))
        };
        let missing = download();
        assert!(missing.starts_with("Downloading a.dll") && missing.contains("404"), "{missing}");
        let cut = download();
        assert!(cut.starts_with("[offline] "), "{cut}");
        answers.join().unwrap();
        // Nobody listens there any more.
        let silent = download();
        assert!(silent.starts_with("[offline] ") && silent.contains("a.dll"), "{silent}");
        assert_eq!(told_offline(anyhow::anyhow!("a.dll: SHA-256 mismatch")).to_string(), "a.dll: SHA-256 mismatch");
    }

    /// The download is checked: the archive against its pin, then each file taken from it against its own.
    #[test]
    fn an_archive_or_member_that_differs_from_its_pin_is_refused() {
        // SHA-256 of "abc".
        const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let members = [Member::new("libxell.dll", "bin/libxell.dll", ABC)];
        let temp = tempfile::tempdir().unwrap();

        let good = zip_of(&[("bin/libxell.dll", b"abc")]);
        let pin = hash(good.clone()).unwrap();
        let staged = extract(good.clone(), temp.path(), &members, Some(&pin), None).unwrap();
        commit(temp.path(), staged).unwrap();
        assert_eq!(fs::read(temp.path().join("libxell.dll")).unwrap(), b"abc");

        // Another archive than the pinned one.
        let other = zip_of(&[("bin/libxell.dll", b"abc"), ("extra.txt", b"x")]);
        let err = extract(other, temp.path(), &members, Some(&pin), None).err().expect("refused");
        assert!(format!("{err:#}").contains("SHA-256 mismatch"), "{err:#}");

        // The archive as pinned, but a file in it that is not.
        let altered = zip_of(&[("bin/libxell.dll", b"abd")]);
        let altered_pin = hash(altered.clone()).unwrap();
        let err = extract(altered, temp.path(), &members, Some(&altered_pin), None).err().expect("refused");
        assert!(format!("{err:#}").contains("SHA-256 mismatch for libxell.dll"), "{err:#}");

        // A file missing from the archive.
        let without = zip_of(&[("bin/other.dll", b"abc")]);
        assert!(extract(without, temp.path(), &members, None, None).is_err());
        // The installed file is the verified one still.
        assert_eq!(fs::read(temp.path().join("libxell.dll")).unwrap(), b"abc");
    }

    #[test]
    fn commit_creates_nested_runtime_directories() {
        let temp = tempfile::tempdir().unwrap();
        let member = Member::new(
            "nested/backend/sample.dll",
            "",
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad",
        );
        let staged = stage(&b"abc"[..], temp.path(), &member).unwrap();
        commit(temp.path(), vec![(&member, staged)]).unwrap();
        assert_eq!(
            fs::read(temp.path().join(member.name)).unwrap().as_slice(),
            b"abc"
        );
    }

    #[test]
    fn invalid_runtime_file_never_replaces_an_installed_file() {
        let temp = tempfile::tempdir().unwrap();
        let old = temp.path().join("sample.dll");
        fs::write(&old, "original").unwrap();
        let member = Member::new(
            "sample.dll",
            "",
            "d00b5b0ab29c3ca101b70c3a5ecb3a01b7ef33766a3383a28a18623083e6123e",
        );
        assert!(stage("modified".as_bytes(), temp.path(), &member).is_err());
        assert_eq!(fs::read_to_string(old).unwrap(), "original");
        assert_eq!(fs::read_dir(temp.path()).unwrap().count(), 1);
    }

    /// NVIDIA's DLSS 5 (Neural Rendering): only nvngx_dlssnr.dll, out of NVIDIA's RTX Remix 1.6.1 release, archive and
    /// DLL pinned by size and SHA-256, signed by NVIDIA, into `dlssnr\`; installed only on request.
    #[test]
    fn dlss_nr_package_is_nvidias_pinned_remix_release_installed_on_request() {
        let nr = lookup("dlss-nr").unwrap();
        assert_eq!(nr.folder, "dlssnr");
        assert!(nr.on_request);
        assert_eq!(nr.signer, Some("NVIDIA Corporation"));
        match nr.source {
            Source::Archive { url, pin, size } => {
                assert_eq!(
                    url,
                    "https://github.com/NVIDIAGameWorks/rtx-remix/releases/download/remix-1.6.1/rtx-remix-for-x64-games-release-remix-1.6.1.zip"
                );
                assert_eq!(pin, Some("7dd1d44492a609050e44b0e3581cec31135d1ed88b4a91123b4faae91955716a"));
                assert_eq!(size, Some(557_087_446));
            }
            Source::Files { .. } => panic!("the DLL comes out of NVIDIA's release archive"),
        }
        let [member] = nr.members else { panic!("only the DLL is taken") };
        assert_eq!((member.name, member.in_archive), ("nvngx_dlssnr.dll", "nvngx_dlssnr.dll"));
        assert_eq!(member.sha256, "2bc19bc09a7b89dd44f73e2ac0108fcc586e2154bdd0830f242f4f040e28789f");
        assert_eq!(member.size, Some(266_424_944));
        // The pinned archive and DLL pass the usual limits.
        assert!(RTX_REMIX_SIZE > MAX_DOWNLOAD && DLSS_NR_SIZE > MAX_MEMBER);
        // Only the packages that are libraries alone (NVIDIA's DLSS 5, Frame Warp and Ray Reconstruction, Intel's upscaler,
        // AMD's denoiser, Microsoft's DirectStorage) need a signer.
        for package in PACKAGES.iter().filter(|p| !matches!(p.id, "dlss-nr" | "dlss-latewarp" | "dlss-rr" | "fsr-rr" | "dstorage" | XESS_UPSCALER)) {
            assert_eq!(package.signer, None, "{}", package.id);
        }
    }

    /// Frame Warp's DLL: optional, never in "Install All Missing", pinned, signed by NVIDIA, into `dlss\` (which PLAY
    /// gives the game as LEONIDA_DLSS_PATH), and said to come from a third-party repository.
    #[test]
    fn latewarp_package_is_optional_pinned_and_signed_by_nvidia() {
        let warp = lookup("dlss-latewarp").unwrap();
        assert_eq!(warp.folder, "dlss");
        assert!(warp.on_request);
        assert_eq!(warp.signer, Some("NVIDIA Corporation"));
        match warp.source {
            Source::Files { base } => {
                assert_eq!(base, "https://github.com/skuza-oss/vodka-runtimes/releases/download/latewarp-310.7")
            }
            Source::Archive { .. } => panic!("a lone file"),
        }
        let [member] = warp.members else { panic!("one DLL") };
        assert_eq!(member.name, "nvngx_latewarp.dll");
        assert_eq!(member.sha256, "4cd075c1602458f731480db39c8c84965fb15c36e77c5ecc3304a6c199a893d2");
        assert_eq!(member.size, Some(931_952));
        assert!(warp.detail.contains("third-party") && warp.detail.contains("off by default"));
    }

    /// AMD's denoiser: out of the very commit FSR's files come from and beside them, one file, only when asked for; FSR
    /// is whole without it.
    #[test]
    fn ray_regeneration_is_amds_pinned_dll_beside_fsr_which_does_not_need_it() {
        let (rr, fsr) = (lookup("fsr-rr").unwrap(), lookup("fsr").unwrap());
        assert_eq!((rr.folder, rr.on_request, fsr.on_request), (fsr.folder, true, false));
        assert_eq!(rr.signer, Some("Advanced Micro Devices"));
        let (Source::Files { base: a }, Source::Files { base: b }) = (&rr.source, &fsr.source) else { panic!("lone files") };
        assert_eq!(a, b);
        let [member] = rr.members else { panic!("one DLL") };
        assert_eq!((member.name, member.size), ("amd_fidelityfx_denoiser_dx12.dll", Some(8_993_552)));
        assert!(!fsr.members.iter().any(|other| other.name == member.name));
        let temp = tempfile::tempdir().unwrap();
        for member in fsr.members {
            write_member(&temp.path().join("fsr"), member.name, b"x");
        }
        assert!(status(temp.path(), fsr).missing.is_empty());
        let current = status(temp.path(), rr);
        assert_eq!(current.missing, [member.name]);
        assert!(!in_install_all(rr, &current));
    }

    /// Ray Reconstruction's DLL: NVIDIA's own, of the same build as `dlss` and beside its files (PLAY gives that folder
    /// to the game), pinned and signed, installed by itself, and not one DLSS waits for.
    #[test]
    fn ray_reconstruction_is_nvidias_pinned_dll_beside_dlss_which_does_not_need_it() {
        let (rr, dlss) = (lookup("dlss-rr").unwrap(), lookup("dlss").unwrap());
        assert_eq!((rr.folder, rr.on_request, rr.signer), ("dlss", false, Some("NVIDIA Corporation")));
        for package in [rr, dlss] {
            match package.source {
                Source::Files { base } => assert_eq!(
                    base,
                    "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel"
                ),
                Source::Archive { .. } => panic!("lone files"),
            }
        }
        let [member] = rr.members else { panic!("one DLL") };
        assert_eq!(member.name, "nvngx_dlssd.dll");
        assert_eq!(member.sha256, "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee");
        assert_eq!(member.size, Some(48_343_664));
        assert!(!dlss.members.iter().any(|member| member.name == "nvngx_dlssd.dll"));
        assert_eq!(PACKAGES.last().unwrap().id, "dlss-rr", "its failure stops no other package");
        // An install of before: only Ray Reconstruction is missing, and "Install All Missing" brings it.
        let temp = tempfile::tempdir().unwrap();
        for member in dlss.members {
            write_member(&temp.path().join("dlss"), member.name, b"x");
        }
        assert!(status(temp.path(), dlss).missing.is_empty());
        let current = status(temp.path(), rr);
        assert_eq!(current.missing, ["nvngx_dlssd.dll"]);
        assert!(in_install_all(rr, &current));
    }

    #[test]
    fn dlss_nr_compat_is_the_pinned_third_party_build_in_a_folder_of_its_own_installed_on_request() {
        let compat = lookup("dlss-nr-compat").unwrap();
        assert!(compat.on_request);
        assert_eq!(compat.signer, None);
        for word in ["unsigned", "third-party", "experimental", "RTX 20/30/40"] {
            assert!(compat.title.contains(word), "{word}");
        }
        // Its own folder: never NGX's (`dlss`, `dlssnr`) nor the program's.
        assert_eq!(compat.folder, "dlss-nr-compat");
        for other in PACKAGES.iter().filter(|p| p.id != "dlss-nr-compat") {
            assert_ne!(other.folder, compat.folder, "{}", other.id);
        }
        match compat.source {
            Source::Archive { url, pin, size } => {
                assert_eq!(
                    url,
                    "https://github.com/ShyVortex/dlss-unlocked/releases/download/NR-v0.10.11/dlss-unlocked-standalone-NR-v0.10.11.zip"
                );
                assert_eq!(pin, Some("ccdaeed76f8a1cf4247909b11635b79aa23a727012a7baf867c8b4796f7488e4"));
                assert_eq!(size, Some(745_405_590));
            }
            Source::Files { .. } => panic!("the DLL comes out of the pinned archive"),
        }
        let [member] = compat.members else { panic!("only the DLL is taken") };
        assert_eq!((member.name, member.in_archive), ("nvngx_dlssnr.dll", "nvngx_dlssnr.dll"));
        assert_eq!(member.sha256, "cdfa6c1ec784867182164c7836f324f087b5c9f374d0c9fe46f54999feabf3ed");
        // Above the usual limits, for this package only; the DLL's exact size is not pinned, its SHA-256 is.
        assert!(DLSS_NR_COMPAT_ARCHIVE_SIZE > MAX_DOWNLOAD && member.limit() > MAX_MEMBER);
        assert_eq!((member.size, member.limit()), (None, 276_162_560));
        for other in PACKAGES.iter().filter(|p| !p.id.starts_with("dlss-nr")) {
            assert!(other.members.iter().all(|m| m.limit() <= MAX_MEMBER), "{}", other.id);
        }
    }

    #[test]
    fn a_member_up_to_a_bound_takes_up_to_it_and_no_more() {
        let dir = tempfile::tempdir().unwrap();
        let body = vec![7u8; 300];
        let member = Member::new("big.dll", "big.dll", "").up_to(300);
        let member = Member { sha256: Box::leak(sha(&body).into_boxed_str()), ..member };
        assert!(stage(&body[..], dir.path(), &member).is_ok());
        let tight = Member { most: Some(299), ..Member::new("big.dll", "big.dll", member.sha256) };
        let refused = stage(&body[..], dir.path(), &tight).unwrap_err().to_string();
        assert!(refused.contains("exceeds the file size limit"), "{refused}");
    }

    fn sha(body: &[u8]) -> String {
        format!("{:x}", Sha256::digest(body))
    }

    fn signed_by_nvidia(_: &Path, _: &File) -> Result<String> {
        Ok("NVIDIA Corporation".to_owned())
    }

    fn signed_by_someone_else(_: &Path, _: &File) -> Result<String> {
        Ok("Someone Else".to_owned())
    }

    fn unsigned(_: &Path, _: &File) -> Result<String> {
        bail!("the file has no valid Authenticode signature")
    }

    /// A stand-in for NVIDIA's release, built here (no download): the DLL at the root among other files.
    fn fake_remix(dll: &[u8]) -> std::io::Cursor<Vec<u8>> {
        zip_of(&[
            ("nvngx_dlssnr.dll", dll),
            ("d3d9.dll", b"remix bridge"),
            ("readme.txt", b"other files of the release"),
            (".trex/NvRemixBridge.exe", b"x"),
        ])
    }

    fn files_in(dir: &Path) -> Vec<String> {
        let mut names: Vec<_> = fs::read_dir(dir)
            .map(|entries| entries.map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default();
        names.sort();
        names
    }

    /// The fake release as the DLSS 5 package pins it, with its pins computed here.
    fn pinned(dll: &[u8]) -> (std::io::Cursor<Vec<u8>>, String, u64, [Member; 1]) {
        let archive = fake_remix(dll);
        let pin = hash(archive.clone()).unwrap();
        let size = archive.get_ref().len() as u64;
        let leaked: &'static str = Box::leak(sha(b"neural").into_boxed_str());
        (archive, pin, size, [Member::new("nvngx_dlssnr.dll", "nvngx_dlssnr.dll", leaked).sized(6)])
    }

    /// Only the expected DLL comes out of the archive; nothing else of it is written.
    #[test]
    fn dlss_nr_takes_only_the_dll_out_of_the_archive() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("dlssnr");
        fs::create_dir_all(&dir).unwrap();
        let (archive, pin, size, members) = pinned(b"neural");
        install_archive(archive, &dir, &members, Some(&pin), Some(size), Some("NVIDIA Corporation"), signed_by_nvidia)
            .unwrap();
        assert_eq!(files_in(&dir), ["nvngx_dlssnr.dll"]);
        assert_eq!(fs::read(dir.join("nvngx_dlssnr.dll")).unwrap(), b"neural");
    }

    /// A wrong archive (size or SHA-256), a wrong DLL (size or SHA-256), or a DLL not signed by NVIDIA: refused with a
    /// clear message, and nothing is kept.
    #[test]
    fn dlss_nr_refuses_what_differs_from_its_pins_and_keeps_nothing() {
        let check = |archive: std::io::Cursor<Vec<u8>>,
                     pin: &str,
                     size: u64,
                     members: &[Member],
                     signer_of: SignerOf,
                     said: &str| {
            let temp = tempfile::tempdir().unwrap();
            let err = install_archive(archive, temp.path(), members, Some(pin), Some(size), Some("NVIDIA Corporation"), signer_of)
                .err()
                .expect("refused");
            assert!(format!("{err:#}").contains(said), "{err:#}");
            assert!(files_in(temp.path()).is_empty(), "{:?}", files_in(temp.path()));
        };
        let (archive, pin, size, members) = pinned(b"neural");

        // The archive one byte longer or shorter than pinned: refused before it is hashed or opened.
        check(archive.clone(), &pin, size + 1, &members, signed_by_nvidia, "Size mismatch for the runtime archive");
        check(archive.clone(), &pin, size - 1, &members, signed_by_nvidia, "Size mismatch for the runtime archive");
        // Another archive of the same size.
        let other = sha(b"another archive");
        check(archive.clone(), &other, size, &members, signed_by_nvidia, "SHA-256 mismatch for the runtime archive");

        // The archive as pinned, but its DLL is not the one pinned (another SHA-256, then another size).
        let (changed, changed_pin, changed_size, _) = pinned(b"neurak");
        check(changed, &changed_pin, changed_size, &members, signed_by_nvidia, "SHA-256 mismatch for nvngx_dlssnr.dll");
        let (longer, longer_pin, longer_size, _) = pinned(b"neural!");
        check(longer, &longer_pin, longer_size, &members, signed_by_nvidia, "nvngx_dlssnr.dll exceeds the file size limit");
        let (shorter, shorter_pin, shorter_size, _) = pinned(b"neura");
        check(shorter, &shorter_pin, shorter_size, &members, signed_by_nvidia, "Size mismatch for nvngx_dlssnr.dll");

        // The DLL missing from the archive.
        let without = zip_of(&[("bin/nvngx_dlssnr.dll", b"neural")]);
        let without_pin = hash(without.clone()).unwrap();
        let without_size = without.get_ref().len() as u64;
        check(without, &without_pin, without_size, &members, signed_by_nvidia, "Finding nvngx_dlssnr.dll");

        // The right bytes, but no valid signature, or another signer.
        check(archive.clone(), &pin, size, &members, unsigned, "no valid Authenticode signature");
        check(archive, &pin, size, &members, signed_by_someone_else, "signed by Someone Else, not NVIDIA Corporation");
    }

    /// A DLL already installed stays as it was when a new download fails its checks.
    #[test]
    fn a_failed_dlss_nr_download_leaves_the_installed_dll_alone() {
        let temp = tempfile::tempdir().unwrap();
        let (archive, pin, size, members) = pinned(b"neural");
        install_archive(archive, temp.path(), &members, Some(&pin), Some(size), Some("NVIDIA Corporation"), signed_by_nvidia)
            .unwrap();
        let (archive, pin, size, _) = pinned(b"neurak");
        assert!(
            install_archive(archive, temp.path(), &members, Some(&pin), Some(size), Some("NVIDIA Corporation"), signed_by_nvidia)
                .is_err()
        );
        assert_eq!(files_in(temp.path()), ["nvngx_dlssnr.dll"]);
        assert_eq!(fs::read(temp.path().join("nvngx_dlssnr.dll")).unwrap(), b"neural");
    }

    /// A file of the size pinned is hashed; one of another size is not even read.
    #[test]
    fn a_sized_member_of_another_size_is_mismatched() {
        let temp = tempfile::tempdir().unwrap();
        write_member(&temp.path().join("dlssnr"), "nvngx_dlssnr.dll", b"short");
        let current = status(temp.path(), lookup("dlss-nr").unwrap());
        assert!(current.status == State::Installed);
        assert_eq!(current.mismatched, ["nvngx_dlssnr.dll"]);
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(status(empty.path(), lookup("dlss-nr").unwrap()).missing, ["nvngx_dlssnr.dll"]);
    }

    /// Remove takes the DLL and its folder away; a package installed by itself is not removed.
    #[test]
    fn remove_takes_away_a_package_installed_on_request() {
        let temp = tempfile::tempdir().unwrap();
        write_member(&temp.path().join("dlssnr"), "nvngx_dlssnr.dll", b"neural");
        remove(temp.path(), "dlss-nr").unwrap();
        assert!(!temp.path().join("dlssnr").exists());
        // Already gone: nothing to do.
        remove(temp.path(), "dlss-nr").unwrap();
        // A file of the player's own beside it keeps the folder.
        write_member(&temp.path().join("dlssnr"), "nvngx_dlssnr.dll", b"neural");
        write_member(&temp.path().join("dlssnr"), "notes.txt", b"mine");
        remove(temp.path(), "dlss-nr").unwrap();
        assert_eq!(files_in(&temp.path().join("dlssnr")), ["notes.txt"]);
        write_member(&temp.path().join("dlss"), "nvngx_dlss.dll", b"x");
        assert!(remove(temp.path(), "dlss").is_err());
        assert!(temp.path().join("dlss").join("nvngx_dlss.dll").is_file());
    }

    /// Windows refuses an unsigned file: no signer is read from it.
    #[cfg(windows)]
    #[test]
    fn an_unsigned_file_has_no_authenticode_signer() {
        let mut file = NamedTempFile::new().unwrap();
        file.write_all(b"MZ not a signed file").unwrap();
        let err = authenticode_signer(file.path(), file.as_file()).err().expect("refused");
        assert!(format!("{err:#}").contains("no valid Authenticode signature"), "{err:#}");
    }

    /// A DLL signed by NVIDIA, named by LEONIDA_TEST_SIGNED_DLL (not run otherwise): its signer reads NVIDIA
    /// Corporation. `cargo test -- --ignored authenticode_signer_of_an_nvidia_dll`.
    #[cfg(windows)]
    #[test]
    #[ignore = "needs an NVIDIA-signed DLL named by LEONIDA_TEST_SIGNED_DLL"]
    fn authenticode_signer_of_an_nvidia_dll() {
        let path = PathBuf::from(std::env::var_os("LEONIDA_TEST_SIGNED_DLL").expect("LEONIDA_TEST_SIGNED_DLL"));
        let file = File::open(&path).unwrap();
        assert_eq!(authenticode_signer(&path, &file).unwrap(), "NVIDIA Corporation");
    }
}
