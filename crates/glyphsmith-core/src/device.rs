//! Garmin device screens, read from the device folders of an installed Connect IQ SDK.
//!
//! Each device folder holds `compiler.json` (resolution, display type), `simulator.json` (screen
//! shape and where the screen sits in the device image) and the device image itself.

use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::sbf::ReferenceScreen;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ScreenShape {
    Round,
    SemiRound,
    SemiOctagon,
    Rectangle,
}

impl ScreenShape {
    /// Reads a shape as the Connect IQ SDK names it, treating unknown shapes as rectangles.
    pub fn from_sdk(name: &str) -> Self {
        match name {
            "round" => Self::Round,
            "semi-round" => Self::SemiRound,
            "semi-octagon" => Self::SemiOctagon,
            _ => Self::Rectangle,
        }
    }

    pub fn sdk_name(self) -> &'static str {
        match self {
            Self::Round => "round",
            Self::SemiRound => "semi-round",
            Self::SemiOctagon => "semi-octagon",
            Self::Rectangle => "rectangle",
        }
    }

    /// How resource folder names write the shape, which differs from the SDK's own name.
    /// See "Family Qualifiers" under Build Configuration in the Connect IQ docs.
    pub fn resource_qualifier(self) -> &'static str {
        match self {
            Self::Round => "round",
            Self::SemiRound => "semiround",
            Self::SemiOctagon => "semioctagon",
            Self::Rectangle => "rectangle",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    /// The SDK's device id, such as `fenix843mm`.
    pub id: String,
    pub display_name: String,
    pub width: u32,
    pub height: u32,
    pub shape: ScreenShape,
    /// `amoled`, `mip` or `lcd`.
    pub display_type: String,
    pub bits_per_pixel: u32,
    /// The device artwork and where the screen sits inside it, when the SDK has one.
    pub image: Option<DeviceImage>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeviceImage {
    pub path: PathBuf,
    pub screen_x: u32,
    pub screen_y: u32,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CompilerJson {
    display_name: String,
    display_type: String,
    bits_per_pixel: u32,
    resolution: Resolution,
}

#[derive(Deserialize)]
struct Resolution {
    width: u32,
    height: u32,
}

#[derive(Deserialize)]
struct SimulatorJson {
    display: SimulatorDisplay,
    image: Option<String>,
}

#[derive(Deserialize)]
struct SimulatorDisplay {
    shape: String,
    location: ScreenLocation,
}

#[derive(Deserialize)]
struct ScreenLocation {
    x: u32,
    y: u32,
}

impl Device {
    /// Reads a device folder, returning `None` when it lacks the files a preview needs.
    pub fn load(folder: &Path) -> Option<Self> {
        let compiler: CompilerJson =
            serde_json::from_str(&fs::read_to_string(folder.join("compiler.json")).ok()?).ok()?;
        let simulator: SimulatorJson =
            serde_json::from_str(&fs::read_to_string(folder.join("simulator.json")).ok()?).ok()?;
        let image = simulator
            .image
            .map(|file_name| folder.join(file_name))
            .filter(|path| path.is_file())
            .map(|path| DeviceImage {
                path,
                screen_x: simulator.display.location.x,
                screen_y: simulator.display.location.y,
            });

        Some(Self {
            id: folder.file_name()?.to_string_lossy().into_owned(),
            display_name: compiler.display_name,
            width: compiler.resolution.width,
            height: compiler.resolution.height,
            shape: ScreenShape::from_sdk(&simulator.display.shape),
            display_type: compiler.display_type,
            bits_per_pixel: compiler.bits_per_pixel,
            image,
        })
    }

    /// The id of the screen whose size the user picks freely.
    pub const CUSTOM_ID: &str = "custom";

    /// A plain screen of any size, with no device around it.
    pub fn generic(width: u32, height: u32, shape: ScreenShape) -> Self {
        let shape_name = match shape {
            ScreenShape::Round => "round",
            _ => "square",
        };

        Self {
            id: format!("{shape_name}-{width}x{height}"),
            display_name: if shape == ScreenShape::Round {
                "Round"
            } else {
                "Square"
            }
            .to_owned(),
            width,
            height,
            shape,
            // Unknown, as no particular device is meant.
            display_type: String::new(),
            bits_per_pixel: 16,
            image: None,
        }
    }

    /// The id of the Playdate's screen.
    pub const PLAYDATE_ID: &str = "playdate";

    /// The Playdate's 400×240 1-bit screen.
    /// See "Playdate specifications" in Inside Playdate.
    pub fn playdate() -> Self {
        Self {
            id: Self::PLAYDATE_ID.to_owned(),
            display_name: "Playdate".to_owned(),
            bits_per_pixel: 1,
            ..Self::generic(400, 240, ScreenShape::Rectangle)
        }
    }

    /// Describes this screen as the one a project is designed for.
    pub fn reference_screen(&self) -> ReferenceScreen {
        ReferenceScreen {
            device: self.id.clone(),
            width: self.width as i32,
            height: self.height as i32,
            shape: self.shape.sdk_name().to_owned(),
        }
    }

    /// A screen of any size, for fonts that aren't for a particular watch.
    pub fn custom(width: u32, height: u32, shape: ScreenShape) -> Self {
        Self {
            id: Self::CUSTOM_ID.to_owned(),
            display_name: "Custom size".to_owned(),
            ..Self::generic(width, height, shape)
        }
    }
}

/// Where device definitions come from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceSource {
    /// The SDK where the Connect IQ SDK Manager installs it.
    #[default]
    InstalledSdk,
    /// An SDK somewhere else, as its `ConnectIQ` folder or the `Devices` folder inside it.
    Folder(PathBuf),
    /// Generic screens only, even when an SDK is installed.
    GenericScreens,
}

impl DeviceSource {
    /// The folder holding one folder per device, if this source has one.
    pub fn devices_folder(&self) -> Option<PathBuf> {
        match self {
            Self::InstalledSdk => DeviceCatalog::default_folder(),
            Self::Folder(folder) => {
                let nested = folder.join("Devices");

                Some(if nested.is_dir() {
                    nested
                } else {
                    folder.clone()
                })
            }
            Self::GenericScreens => None,
        }
    }
}

/// Every device of an SDK install, sorted by name.
#[derive(Debug, Clone, Default)]
pub struct DeviceCatalog {
    pub devices: Vec<Device>,
}

/// A screen shape and size, and the devices from an SDK that have it.
#[derive(Debug, Clone, PartialEq)]
pub struct ScreenSize {
    /// The shape and size, without a device.
    pub screen: ReferenceScreen,
    pub devices: Vec<String>,
}

impl DeviceCatalog {
    /// Screen sizes of current round watches, offered round and square when there is no SDK.
    const GENERIC_SIZES: [u32; 6] = [218, 260, 280, 360, 416, 454];

    /// Where the Connect IQ SDK manager keeps device definitions on this system.
    pub fn default_folder() -> Option<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from);

        if cfg!(target_os = "macos") {
            home.map(|home| home.join("Library/Application Support/Garmin/ConnectIQ/Devices"))
        } else if cfg!(target_os = "windows") {
            std::env::var_os("APPDATA")
                .map(|app_data| PathBuf::from(app_data).join("Garmin/ConnectIQ/Devices"))
        } else {
            home.map(|home| home.join(".Garmin/ConnectIQ/Devices"))
        }
    }

    pub fn load(folder: &Path) -> Self {
        let mut devices: Vec<Device> = fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| Device::load(&entry.path()))
            .collect();
        devices.sort_by(|first, second| {
            first
                .display_name
                .to_lowercase()
                .cmp(&second.display_name.to_lowercase())
        });

        Self { devices }
    }

    /// The devices of a source, after the generic screens.
    ///
    /// Generic screens are always included first, so a project designed for one opens on it
    /// with or without an SDK.
    pub fn from_source(source: &DeviceSource) -> Self {
        let sdk_devices = source
            .devices_folder()
            .map(|folder| Self::load(&folder).devices)
            .unwrap_or_default();
        let mut catalog = Self::generic();
        catalog.devices.extend(sdk_devices);

        catalog
    }

    /// How many devices come from an SDK rather than being generic screens.
    pub fn sdk_device_count(&self) -> usize {
        self.devices
            .iter()
            .filter(|device| !device.display_type.is_empty())
            .count()
    }

    /// Whether these are generic screens rather than devices from an SDK.
    /// Every distinct screen shape and size, by shape and then size.
    pub fn screen_sizes(&self) -> Vec<ScreenSize> {
        let mut devices = self.devices.clone();
        devices.sort_by_key(|device| (device.shape, device.width, device.height));
        let mut sizes: Vec<ScreenSize> = Vec::new();

        for device in devices {
            let screen = ReferenceScreen {
                device: String::new(),
                ..device.reference_screen()
            };

            if sizes.last().is_none_or(|size| size.screen != screen) {
                sizes.push(ScreenSize {
                    screen,
                    devices: Vec::new(),
                });
            }

            // Generic screens stand for a size, not a device.
            if !device.display_type.is_empty() {
                let size = sizes.last_mut().expect("a size was just added");
                size.devices.push(device.display_name);
            }
        }

        sizes
    }

    pub fn is_generic(&self) -> bool {
        self.devices
            .iter()
            .all(|device| device.image.is_none() && device.display_type.is_empty())
    }

    pub fn generic() -> Self {
        Self {
            devices: [ScreenShape::Round, ScreenShape::Rectangle]
                .into_iter()
                .flat_map(|shape| {
                    Self::GENERIC_SIZES
                        .into_iter()
                        .map(move |size| Device::generic(size, size, shape))
                })
                .collect(),
        }
    }

    pub fn find(&self, id: &str) -> Option<&Device> {
        self.devices.iter().find(|device| device.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const COMPILER_JSON: &str = r#"{
        "displayName": "fēnix® 8 43mm",
        "displayType": "amoled",
        "bitsPerPixel": 16,
        "resolution": { "width": 416, "height": 416 },
        "partNumbers": []
    }"#;
    const SIMULATOR_JSON: &str = r#"{
        "display": { "shape": "round", "location": { "x": 96, "y": 196, "width": 416, "height": 416 } },
        "image": "fenix843mm.png",
        "ppi": 326
    }"#;

    fn device_folder(root: &Path, id: &str, with_image: bool) -> PathBuf {
        let folder = root.join(id);
        fs::create_dir(&folder).unwrap();
        fs::write(folder.join("compiler.json"), COMPILER_JSON).unwrap();
        fs::write(folder.join("simulator.json"), SIMULATOR_JSON).unwrap();

        if with_image {
            fs::write(folder.join("fenix843mm.png"), b"png").unwrap();
        }

        folder
    }

    #[test]
    fn reads_device_definition() {
        let root = tempfile::tempdir().unwrap();
        let folder = device_folder(root.path(), "fenix843mm", true);

        let device = Device::load(&folder).unwrap();

        assert_eq!(device.id, "fenix843mm");
        assert_eq!(device.display_name, "fēnix® 8 43mm");
        assert_eq!((device.width, device.height), (416, 416));
        assert_eq!(device.shape, ScreenShape::Round);
        assert_eq!(device.bits_per_pixel, 16);
        let image = device.image.unwrap();
        assert_eq!(image.path, folder.join("fenix843mm.png"));
        assert_eq!((image.screen_x, image.screen_y), (96, 196));
    }

    #[test]
    fn leaves_out_missing_device_image() {
        let root = tempfile::tempdir().unwrap();
        let folder = device_folder(root.path(), "fenix843mm", false);

        assert_eq!(Device::load(&folder).unwrap().image, None);
    }

    #[test]
    fn skips_folders_without_definitions() {
        let root = tempfile::tempdir().unwrap();
        device_folder(root.path(), "fenix843mm", true);
        fs::create_dir(root.path().join("not-a-device")).unwrap();

        let catalog = DeviceCatalog::load(root.path());

        assert_eq!(catalog.devices.len(), 1);
        assert!(catalog.find("fenix843mm").is_some());
    }

    #[test]
    fn finds_devices_in_a_chosen_sdk_folder() {
        let connect_iq = tempfile::tempdir().unwrap();
        fs::create_dir(connect_iq.path().join("Devices")).unwrap();
        device_folder(&connect_iq.path().join("Devices"), "fenix843mm", true);

        for chosen in [
            connect_iq.path().to_path_buf(),
            connect_iq.path().join("Devices"),
        ] {
            let catalog = DeviceCatalog::from_source(&DeviceSource::Folder(chosen));

            assert!(catalog.find("fenix843mm").is_some());
            assert!(!catalog.is_generic());
            assert_eq!(catalog.sdk_device_count(), 1);
        }
    }

    #[test]
    fn offers_generic_screens_alongside_sdk_devices() {
        let connect_iq = tempfile::tempdir().unwrap();
        device_folder(connect_iq.path(), "fenix843mm", true);

        let catalog =
            DeviceCatalog::from_source(&DeviceSource::Folder(connect_iq.path().to_path_buf()));

        assert!(catalog.find("round-454x454").is_some());
        assert!(catalog.find("square-260x260").is_some());
        assert_eq!(
            catalog.devices.len(),
            DeviceCatalog::generic().devices.len() + 1
        );
    }

    #[test]
    fn falls_back_to_generic_screens() {
        let empty = tempfile::tempdir().unwrap();

        for source in [
            DeviceSource::GenericScreens,
            DeviceSource::Folder(empty.path().to_path_buf()),
        ] {
            assert!(DeviceCatalog::from_source(&source).is_generic());
        }
    }

    #[test]
    fn describes_itself_as_a_reference_screen() {
        let reference = Device::playdate().reference_screen();

        assert_eq!(reference.device, Device::PLAYDATE_ID);
        assert_eq!((reference.width, reference.height), (400, 240));
        assert_eq!(
            ScreenShape::from_sdk(&reference.shape),
            ScreenShape::Rectangle
        );
    }

    #[test]
    fn names_custom_screens_by_their_own_id() {
        let custom = Device::custom(320, 240, ScreenShape::Rectangle);

        assert_eq!(custom.id, Device::CUSTOM_ID);
        assert_eq!((custom.width, custom.height), (320, 240));
    }

    #[test]
    fn offers_generic_screens_without_sdk() {
        let catalog = DeviceCatalog::generic();

        let round = catalog.find("round-454x454").unwrap();
        let square = catalog.find("square-454x454").unwrap();

        assert_eq!(round.shape, ScreenShape::Round);
        assert_eq!(square.shape, ScreenShape::Rectangle);
        assert_eq!(catalog.devices.len(), 12);
        assert!(catalog.devices.iter().all(|device| device.image.is_none()));
    }

    #[test]
    fn groups_devices_by_screen_shape_and_size() {
        let watch = |name: &str, size: u32| Device {
            display_name: name.to_owned(),
            display_type: "amoled".to_owned(),
            ..Device::generic(size, size, ScreenShape::Round)
        };
        let catalog = DeviceCatalog {
            devices: vec![
                Device::generic(454, 454, ScreenShape::Rectangle),
                watch("Forerunner 965", 454),
                watch("Forerunner 165", 390),
                Device::generic(454, 454, ScreenShape::Round),
                watch("fēnix 8 47mm", 454),
            ],
        };

        let sizes: Vec<(String, i32, Vec<String>)> = catalog
            .screen_sizes()
            .into_iter()
            .map(|size| (size.screen.shape, size.screen.width, size.devices))
            .collect();

        assert_eq!(
            sizes,
            vec![
                ("round".to_owned(), 390, vec!["Forerunner 165".to_owned()]),
                (
                    "round".to_owned(),
                    454,
                    vec!["Forerunner 965".to_owned(), "fēnix 8 47mm".to_owned()]
                ),
                ("rectangle".to_owned(), 454, vec![]),
            ]
        );
    }
}
