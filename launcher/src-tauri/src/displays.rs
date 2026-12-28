//! The displays the game can open on, with the ids the game knows them by (`crates/leonida-gpu/src/windowplace.rs`).
//!
//! Adapted from a GPL-3.0-or-later launcher (docs/credits.md).

use serde::Serialize;

#[path = "../../../crates/leonida-gpu/src/gamedisplay.rs"]
#[allow(dead_code)] // the file of the window's place is the game's own
mod gamedisplay;
use gamedisplay::Choice;

/// The stored value of the default choice.
pub const LAST: &str = "last";

/// A connected display.
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct Screen {
    /// The monitor's device path; the GDI name where Windows does not tell it.
    pub id: String,
    /// The monitor's own name, empty where it has none.
    pub name: String,
    /// In physical pixels.
    pub width: u32,
    pub height: u32,
    pub primary: bool,
    /// Of its GDI name: 2 for `\\.\DISPLAY2`.
    pub number: u32,
    /// A MacBook's own: sizes of its shape are offered for it alone (`macSizes.ts`).
    pub builtin: bool,
}

/// `LEONIDA_DISPLAY` for the game, unset for the last used display. An unknown value counts as last used, and never
/// stops a launch.
pub fn launch_value(value: &str) -> Option<String> {
    match Choice::parse(value).unwrap_or_default() {
        Choice::Last => None,
        Choice::Primary => Some("primary".into()),
        Choice::Display(id) => Some(id),
    }
}

#[cfg(target_os = "macos")]
pub use crate::mac::screens;

/// A monitor as the desktop knows it: its name, where it begins and its size, in physical pixels.
#[cfg(target_os = "linux")]
pub struct Monitor {
    pub name: String,
    pub at: (i32, i32),
    pub size: (u32, u32),
}

/// On Linux: the displays as Wine names them for the game, out of what leonida.exe says of them (`leonida displays`), by
/// number. Wine gives a monitor no name of its own, so each takes that of the desktop's monitor of the same place and size.
#[cfg(target_os = "linux")]
pub fn of_wine(said: &serde_json::Value, monitors: &[Monitor]) -> Vec<Screen> {
    struct Said {
        screen: Screen,
        at: (i32, i32),
    }
    let one = |of: &serde_json::Value| {
        let number = |key: &str| of.get(key)?.as_i64();
        let size = |key: &str| u32::try_from(number(key)?).ok().filter(|size| *size > 0);
        let id = of.get("id")?.as_str()?.to_owned();
        launch_value(&id)?;
        Some(Said {
            at: (number("x")? as i32, number("y")? as i32),
            screen: Screen {
                id,
                name: String::new(),
                width: size("width")?,
                height: size("height")?,
                primary: of.get("primary")?.as_bool()?,
                number: number("number")? as u32,
                builtin: false,
            },
        })
    };
    let mut all: Vec<Said> = said.as_array().into_iter().flatten().filter_map(one).collect();
    // (Wine counts from the primary display, the desktop from the left and upper edge of all.)
    let first = |places: &mut dyn Iterator<Item = (i32, i32)>| places.reduce(|a, b| (a.0.min(b.0), a.1.min(b.1))).unwrap_or_default();
    let (ours, theirs) = (first(&mut all.iter().map(|said| said.at)), first(&mut monitors.iter().map(|monitor| monitor.at)));
    for said in &mut all {
        let at = (said.at.0 - ours.0, said.at.1 - ours.1);
        let size = (said.screen.width, said.screen.height);
        let same = |monitor: &&Monitor| (monitor.at.0 - theirs.0, monitor.at.1 - theirs.1) == at && monitor.size == size;
        said.screen.name = monitors.iter().find(same).map(|monitor| monitor.name.trim().to_owned()).unwrap_or_default();
    }
    all.sort_by_key(|said| said.screen.number);
    all.into_iter().map(|said| said.screen).collect()
}

#[cfg(windows)]
pub use windows_displays::screens;

#[cfg(windows)]
mod windows_displays {
    use super::Screen;
    use windows::Win32::Devices::Display::{
        DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
        DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
        DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME, DisplayConfigGetDeviceInfo,
        GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
    };
    use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
    use windows::Win32::Graphics::Gdi::{
        DEVMODEW, DISPLAY_DEVICE_ATTACHED_TO_DESKTOP, DISPLAY_DEVICE_PRIMARY_DEVICE, DISPLAY_DEVICEW,
        ENUM_CURRENT_SETTINGS, EnumDisplayDevicesW, EnumDisplaySettingsW,
    };
    use windows::core::{HSTRING, PCWSTR};

    fn text(name: &[u16]) -> String {
        let end = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        String::from_utf16_lossy(&name[..end])
    }

    /// The current mode of a display (its GDI name).
    fn physical_size(device: &str) -> Option<(u32, u32)> {
        let name = HSTRING::from(device);
        let mut mode = DEVMODEW { dmSize: size_of::<DEVMODEW>() as u16, ..Default::default() };
        // SAFETY: the display writes its physical pixels to the sized structure.
        let ok = unsafe { EnumDisplaySettingsW(PCWSTR(name.as_ptr()), ENUM_CURRENT_SETTINGS, &mut mode) };
        (ok.as_bool() && mode.dmPelsWidth > 0 && mode.dmPelsHeight > 0).then_some((mode.dmPelsWidth, mode.dmPelsHeight))
    }

    /// The connected displays by number.
    pub fn screens() -> Vec<Screen> {
        let monitors = monitors();
        let mut all: Vec<Screen> = (0..)
            .map_while(|index| {
                let mut found = DISPLAY_DEVICEW { cb: size_of::<DISPLAY_DEVICEW>() as u32, ..Default::default() };
                // SAFETY: Windows fills the sized structure.
                unsafe { EnumDisplayDevicesW(PCWSTR::null(), index, &mut found, 0) }.as_bool().then_some(found)
            })
            .filter(|found| found.StateFlags.0 & DISPLAY_DEVICE_ATTACHED_TO_DESKTOP.0 != 0)
            .filter_map(|found| {
                let device = text(&found.DeviceName);
                let (width, height) = physical_size(&device)?;
                let monitor = monitors.iter().find(|m| m.device.eq_ignore_ascii_case(&device));
                let id = monitor.map(|m| m.path.clone()).filter(|path| !path.is_empty());
                let digits = device.trim_start_matches(|c: char| !c.is_ascii_digit());
                Some(Screen {
                    name: monitor.map(|m| m.name.clone()).unwrap_or_default(),
                    width,
                    height,
                    primary: found.StateFlags.0 & DISPLAY_DEVICE_PRIMARY_DEVICE.0 != 0,
                    number: digits.parse().unwrap_or_default(),
                    builtin: false,
                    id: id.unwrap_or(device),
                })
            })
            .collect();
        all.sort_by_key(|screen| screen.number);
        all
    }

    struct Monitor {
        device: String,
        path: String,
        name: String,
    }

    /// The monitor each GDI display name shows on.
    fn monitors() -> Vec<Monitor> {
        active_paths()
            .iter()
            .filter_map(|path| {
                let mut source = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                        size: size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                        adapterId: path.sourceInfo.adapterId,
                        id: path.sourceInfo.id,
                    },
                    ..Default::default()
                };
                let mut target = DISPLAYCONFIG_TARGET_DEVICE_NAME {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
                        size: size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
                        adapterId: path.targetInfo.adapterId,
                        id: path.targetInfo.id,
                    },
                    ..Default::default()
                };
                // SAFETY: each header holds the size of its whole request.
                let known = unsafe {
                    DisplayConfigGetDeviceInfo((&raw mut source).cast()) == 0
                        && DisplayConfigGetDeviceInfo((&raw mut target).cast()) == 0
                };
                known.then(|| Monitor {
                    device: text(&source.viewGdiDeviceName),
                    path: text(&target.monitorDevicePath),
                    name: text(&target.monitorFriendlyDeviceName).trim().to_owned(),
                })
            })
            .collect()
    }

    fn active_paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
        // The displays can change between asking for the sizes and the list.
        for _ in 0..3 {
            let (mut paths_len, mut modes_len) = (0, 0);
            // SAFETY: both arrays have the lengths Windows gave for the same flags.
            let status = unsafe {
                if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut paths_len, &mut modes_len).is_err() {
                    break;
                }
                let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); paths_len as usize];
                let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); modes_len as usize];
                let status = QueryDisplayConfig(
                    QDC_ONLY_ACTIVE_PATHS,
                    &mut paths_len,
                    paths.as_mut_ptr(),
                    &mut modes_len,
                    modes.as_mut_ptr(),
                    None,
                );
                if status.is_ok() {
                    paths.truncate(paths_len as usize);
                    return paths;
                }
                status
            };
            if status != ERROR_INSUFFICIENT_BUFFER {
                break;
            }
        }
        Vec::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_choice_the_game_knows_is_passed() {
        for value in ["", LAST, "2", "DISPLAY2", "\\\\?\\a\nb"] {
            assert_eq!(launch_value(value), None, "{value:?}");
        }
        assert_eq!(launch_value("Primary").as_deref(), Some("primary"));
        let id = r"\\?\DISPLAY#LEFT#uid1";
        assert_eq!(launch_value(id).as_deref(), Some(id));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wines_displays_get_the_desktops_names() {
        // Three monitors side by side, the one in the middle the primary one, as Wine and the desktop place them.
        let said = serde_json::json!([
            {"id": r"\\.\DISPLAY2", "number": 2, "primary": false, "x": -1920, "y": 0, "width": 1920, "height": 1080},
            {"id": r"\\.\DISPLAY1", "number": 1, "primary": true, "x": 0, "y": 0, "width": 1920, "height": 1080},
            {"id": r"\\.\DISPLAY3", "number": 3, "primary": false, "x": 1920, "y": 0, "width": 2560, "height": 1440},
            {"id": "nothing the game knows", "number": 4, "primary": false, "x": 0, "y": 0, "width": 1, "height": 1},
            {"id": r"\\.\DISPLAY5"},
        ]);
        let monitor = |name: &str, x, size| Monitor { name: name.into(), at: (x, 0), size };
        let monitors =
            [monitor("Left", 0, (1920, 1080)), monitor("Middle ", 1920, (1920, 1080)), monitor("Right", 3840, (1920, 1080))];
        let all = of_wine(&said, &monitors);
        let names: Vec<_> = all.iter().map(|screen| (screen.number, screen.name.as_str(), screen.primary)).collect();
        // (Of another size than the desktop says: not named, rather than named wrongly.)
        assert_eq!(names, [(1, "Middle", true), (2, "Left", false), (3, "", false)]);
        assert_eq!(launch_value(&all[1].id).as_deref(), Some(r"\\.\DISPLAY2"));
        assert!(of_wine(&serde_json::Value::Null, &monitors).is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn this_machines_displays_can_be_chosen() {
        let all = screens();
        for screen in &all {
            assert_eq!(launch_value(&screen.id).as_ref(), Some(&screen.id));
            assert!(screen.width > 0 && screen.height > 0);
        }
        assert!(all.iter().filter(|screen| screen.primary).count() <= 1);
    }
}
