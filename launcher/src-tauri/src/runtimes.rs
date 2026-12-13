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

const MAX_DOWNLOAD: u64 = 512 * 1024 * 1024;
const MAX_MEMBER: u64 = 192 * 1024 * 1024;

struct Member {
    name: &'static str,
    in_archive: &'static str,
    sha256: &'static str,
}

impl Member {
    const fn new(name: &'static str, in_archive: &'static str, sha256: &'static str) -> Self {
        Self {
            name,
            in_archive,
            sha256,
        }
    }
}

enum Source {
    Archive {
        url: &'static str,
        pin: Option<&'static str>,
    },
    Files {
        base: &'static str,
    },
}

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
}

const PACKAGES: &[Package] = &[
    Package {
        id: "agility",
        title: "Direct3D 12 Agility SDK 1.620.2",
        detail: "Microsoft’s Direct3D 12 runtime.",
        folder: "D3D12",
        source: Source::Archive {
            url: "https://api.nuget.org/v3-flatcontainer/microsoft.direct3d.d3d12/1.620.2/microsoft.direct3d.d3d12.1.620.2.nupkg",
            pin: None,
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
    },
    Package {
        id: "sdl",
        title: "SDL3 3.4.20",
        detail: "Window and controller support.",
        folder: "",
        source: Source::Archive {
            url: "https://github.com/libsdl-org/SDL/releases/download/release-3.4.20/SDL3-3.4.20-win32-x64.zip",
            pin: None,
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
    },
    Package {
        id: "dlss",
        title: "NVIDIA DLSS 310.9.16",
        detail: "DLSS upscaling and frame generation for GeForce RTX.",
        folder: "dlss",
        source: Source::Files {
            base: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel",
        },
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
    },
    Package {
        id: "dlss-rr",
        title: "NVIDIA DLSS Ray Reconstruction 310.9.16",
        detail: "DLSS Ray Reconstruction denoiser (nvngx_dlssd.dll) for GeForce RTX.",
        folder: "dlss",
        source: Source::Files {
            base: "https://github.com/NVIDIA/DLSS/raw/9981c6350dc58c0ce21f024fd65e31e851c31689/lib/Windows_x86_64/rel",
        },
        members: &[Member::new(
            "nvngx_dlssd.dll",
            "",
            "b49435ae346f227feafe7bbe937d88277ea0ee7323975ec06488f377fdb46cee",
        )],
        on_request: false,
        license: None,
    },
    Package {
        id: "dlss-int8",
        title: "DLSS INT8 Accelerator 0.4.3-bugfix2",
        detail: "Hardware INT8 Tensor Core acceleration for DLSS SR & Ray Reconstruction on GeForce RTX 20/30 (sdli1995/dlssg_for_sm86).",
        folder: "dlss-int8",
        source: Source::Archive {
            url: "https://github.com/sdli1995/dlssg_for_sm86/releases/download/0.4.3-bugfix2/dlssg-release-0.4.3-bugfix2-x64.zip",
            pin: Some("032735c063d372d52961ca4583d449fa2f800be74d5d6373da3ee9b574bc0860"),
        },
        members: &[
            // Use a private name so Windows only loads the DLL when Mandy requests it.
            Member::new(
                "dlssg_sm86.dll",
                "version.dll",
                "898190fe1521027cd6b3a2a881a2558a993be7dbf9c94ec90c6128e36f634a56",
            ),
            Member::new(
                "dlssg_sm86/backend/sm86_backend.dll",
                "dlssg_sm86/backend/sm86_backend.dll",
                "2e73ff16db16cf75bd9aecfdbe918520c112db4595572602bab0be311e472fdb",
            ),
            Member::new(
                "dlssg_sm86/kernels/fg_kernels.dll",
                "dlssg_sm86/kernels/fg_kernels.dll",
                "1b98a185873edefbfac0fbc2874b1da85289b84c963d340f87c7cc5e7eaff7b3",
            ),
            Member::new(
                "dlssg_sm86/runtime/nvngx_dlssg.dll",
                "dlssg_sm86/runtime/nvngx_dlssg.dll",
                "cadee1aa6db3907babdc3285da2aebc4553d92b89c38ba3eae8abd8bba1bea72",
            ),
            Member::new(
                "dlssg_sm86/sr/nvngx_dlss.dll",
                "dlssg_sm86/sr/nvngx_dlss.dll",
                "858ccff96360c3098db9264cd6f13d04a027e09b6ce7ad5bbc297570e824b4f2",
            ),
            Member::new(
                "dlssg_sm86/sr/sr_kernels.dll",
                "dlssg_sm86/sr/sr_kernels.dll",
                "da77fb2ee39137145545511b68a179c85942b32615ddc615dcc4807a9c48801c",
            ),
            Member::new(
                "dlssg_sm86/rr/nvngx_dlssd.dll",
                "dlssg_sm86/rr/nvngx_dlssd.dll",
                "8be37e0da7a04852a84e45315f7d231ca59a3c3c71f6b4ea9680e883966b3cbf",
            ),
            Member::new(
                "dlssg_sm86/rr/rr_kernels.dll",
                "dlssg_sm86/rr/rr_kernels.dll",
                "66450c1e516c8341323adb95eb4b872b8165ee6bec0edc0c7919368c94d4cc7a",
            ),
            Member::new(
                "THIRD_PARTY_NOTICES.txt",
                "THIRD_PARTY_NOTICES.txt",
                "4963071aad4988b4b2323a35eb36ae0fbb23faba3d50be03cf0d85313f5206b9",
            ),
        ],
        on_request: false,
        license: None,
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
    },
    Package {
        id: "xess",
        title: "Intel XeSS Frame Generation 3.0.2",
        detail: "Intel XeSS frame generation with XeLL (libxess_fg.dll, libxell.dll), from Intel's release: 2× on NVIDIA and AMD, up to 4× on Intel Arc. Downloaded only when XeFG is the frame generator; under Intel's licence (LICENSE.txt).",
        folder: "xess",
        source: Source::Archive {
            url: "https://github.com/intel/xess/releases/download/v3.0.2/XeSS_SDK_3.0.2.zip",
            pin: Some("88b8a373f30e33f3558a77a93e634f11b8132fc3047ea1a8edeead32b8471990"),
        },
        // Member pins come from the archive verified against the release pin above. libxess.dll (XeSS upscaling,
        // 78 MB) is not taken: neither DLL below imports it.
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
    },
    Package {
        id: "streamline",
        title: "NVIDIA Streamline 2.14.16",
        detail: "Native DLSS frame generation and Reflex (RTX 40/50 native; RTX 20/30 with MFG-Unlocker).",
        folder: "streamline",
        source: Source::Archive {
            url: "https://github.com/NVIDIA-RTX/Streamline/releases/download/v2.14.16/streamline-sdk-v2.14.16.zip",
            pin: Some("32041e51db0cab709a271b72a352281b690c2abbd669a827809401a5dd23956b"),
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
    },
    Package {
        id: "mfg",
        title: "Universal MFG-Unlocker 1.7.3",
        detail: "Unlocks native Streamline DLSS Frame Generation (2×–4×) on GeForce RTX 20/30 series (dashdogy/MFG-Unlocker).",
        folder: "mfg",
        source: Source::Archive {
            url: "https://github.com/dashdogy/MFG-Unlocker/releases/download/v1.7.3/MFGUnlocker-v1.7.3.zip",
            pin: Some("004a22747fd00aa0ea906b5d9a6f2f7ef35578631b7f3849da73cba811cd1222"),
        },
        members: &[Member::new(
            "MFGUnlocker.dll",
            "MFGUnlocker.dll",
            "ae31d1d40ad47c017e7a61c94b40ee828475ebc544bf4a84711c70b7fa46db7c",
        )],
        on_request: false,
        license: None,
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
    let mut hash = Sha256::new();
    std::io::copy(&mut source.take(MAX_DOWNLOAD + 1), &mut hash).and_then(|bytes| {
        if bytes > MAX_DOWNLOAD {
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
        } else if !File::open(file)
            .ok()
            .and_then(|file| hash(file).ok())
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
    }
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
) -> Result<NamedTempFile> {
    fetch(client, url, name, NamedTempFile::new_in(dir)?, &mut |bytes, total| {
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
    mut file: F,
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
        total.is_none_or(|bytes| bytes <= MAX_DOWNLOAD),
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
            bytes <= MAX_DOWNLOAD,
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
    let bytes = std::io::copy(&mut source.by_ref().take(MAX_MEMBER + 1), &mut output)?;
    ensure!(
        bytes <= MAX_MEMBER,
        "{} exceeds the file size limit",
        member.name
    );
    output.seek(SeekFrom::Start(0))?;
    verify(&hash(&mut output)?, member.sha256, member.name)?;
    output.as_file().sync_all()?;
    Ok(output)
}

type Staged<'a> = Vec<(&'a Member, NamedTempFile)>;

fn extract<'a>(
    mut archive: impl Read + Seek,
    parent: &Path,
    members: &'a [Member],
    pin: Option<&str>,
) -> Result<Staged<'a>> {
    if let Some(pin) = pin {
        verify(&hash(&mut archive)?, pin, "the runtime archive")?;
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

/// "Install All Missing" installs `package`: missing, and not one installed only on request (Intel's XeSS, only
/// when XeFG is picked).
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
    fs::create_dir_all(&dir)?;
    let staged = match package.source {
        Source::Archive { url, pin } => {
            let file = download(
                app,
                client,
                package,
                &dir,
                url,
                "Downloading official archive",
            )?;
            progress(app, package, "Verifying archive files", 0, None);
            extract(file, &dir, package.members, pin)?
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
                )?;
                staged.push((member, stage(file, &dir, member)?));
            }
            staged
        }
    };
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
    for package in PACKAGES {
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
        let actual = hash(&mut source)?;
        source.seek(SeekFrom::Start(0))?;
        if let Some(member) = package
            .members
            .iter()
            .find(|member| actual.eq_ignore_ascii_case(member.sha256))
        {
            staged.push((member, stage(source, &dir, member)?));
        } else if let Source::Archive { pin, .. } = package.source {
            staged.extend(
                extract(source, &dir, package.members, pin).with_context(|| {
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
    commit(&dir, staged)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_member(dir: &Path, name: &str, body: &[u8]) {
        fs::create_dir_all(dir).unwrap();
        fs::write(dir.join(name), body).unwrap();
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
            Source::Archive { url, pin } => {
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
        // Every other package keeps its place in "Install All Missing".
        for package in PACKAGES.iter().filter(|p| p.id != "xess") {
            assert!(!package.on_request, "{}", package.id);
        }
    }

    #[test]
    fn install_all_leaves_out_packages_installed_on_request() {
        let empty = tempfile::tempdir().unwrap();
        for package in PACKAGES {
            let current = status(empty.path(), package);
            assert!(current.status == State::Missing);
            assert_eq!(in_install_all(package, &current), package.id != "xess", "{}", package.id);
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

    /// The download is checked: the archive against its pin, then each file taken from it against its own.
    #[test]
    fn an_archive_or_member_that_differs_from_its_pin_is_refused() {
        // SHA-256 of "abc".
        const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let members = [Member::new("libxell.dll", "bin/libxell.dll", ABC)];
        let temp = tempfile::tempdir().unwrap();

        let good = zip_of(&[("bin/libxell.dll", b"abc")]);
        let pin = hash(good.clone()).unwrap();
        let staged = extract(good.clone(), temp.path(), &members, Some(&pin)).unwrap();
        commit(temp.path(), staged).unwrap();
        assert_eq!(fs::read(temp.path().join("libxell.dll")).unwrap(), b"abc");

        // Another archive than the pinned one.
        let other = zip_of(&[("bin/libxell.dll", b"abc"), ("extra.txt", b"x")]);
        let err = extract(other, temp.path(), &members, Some(&pin)).err().expect("refused");
        assert!(format!("{err:#}").contains("SHA-256 mismatch"), "{err:#}");

        // The archive as pinned, but a file in it that is not.
        let altered = zip_of(&[("bin/libxell.dll", b"abd")]);
        let altered_pin = hash(altered.clone()).unwrap();
        let err = extract(altered, temp.path(), &members, Some(&altered_pin)).err().expect("refused");
        assert!(format!("{err:#}").contains("SHA-256 mismatch for libxell.dll"), "{err:#}");

        // A file missing from the archive.
        let without = zip_of(&[("bin/other.dll", b"abc")]);
        assert!(extract(without, temp.path(), &members, None).is_err());
        // The installed file is the verified one still.
        assert_eq!(fs::read(temp.path().join("libxell.dll")).unwrap(), b"abc");
    }

    #[test]
    fn commit_creates_nested_runtime_directories() {
        let temp = tempfile::tempdir().unwrap();
        let member = Member::new(
            "dlssg_sm86/backend/sample.dll",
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
}
