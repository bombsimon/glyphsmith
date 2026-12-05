//! Puts the `gsmith` command line tool that ships next to the app on the PATH.
//!
//! The tool is linked rather than copied where possible, so it stays the same version as the
//! app when the app is updated.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

const CLI_NAME: &str = if cfg!(windows) {
    "gsmith.exe"
} else {
    "gsmith"
};

/// What installing the command line tool did.
#[derive(Debug, PartialEq, Eq)]
pub enum Installed {
    /// The tool was already reachable from the PATH at this location.
    AlreadyOnPath(PathBuf),
    /// The tool was linked or copied here, and whether that folder is on the PATH.
    #[cfg(unix)]
    Placed { path: PathBuf, on_path: bool },
    /// The folder holding the tool was added to the user's PATH.
    #[cfg(windows)]
    AddedToPath(PathBuf),
    /// The person declined the administrator prompt.
    #[cfg(target_os = "macos")]
    Cancelled,
}

impl Installed {
    /// Whether the person still has something to do before they can use the tool.
    pub fn needs_attention(&self) -> bool {
        #[cfg(unix)]
        if let Self::Placed { on_path, .. } = self {
            return !on_path;
        }

        false
    }

    pub fn message(&self) -> String {
        match self {
            Self::AlreadyOnPath(path) => {
                format!("gsmith is already installed at {}", path.display())
            }
            #[cfg(unix)]
            Self::Placed {
                path,
                on_path: true,
            } => format!("Installed gsmith at {}", path.display()),
            #[cfg(unix)]
            Self::Placed {
                path,
                on_path: false,
            } => format!(
                "Installed gsmith at {}, add {} to your PATH to use it",
                path.display(),
                path.parent().unwrap_or(path).display()
            ),
            #[cfg(windows)]
            Self::AddedToPath(directory) => format!(
                "Added {} to your PATH, open a new terminal to use gsmith",
                directory.display()
            ),
            #[cfg(target_os = "macos")]
            Self::Cancelled => "The command line tool wasn't installed".to_owned(),
        }
    }
}

pub fn install() -> Result<Installed> {
    let cli = bundled_cli()?;
    let search_path = platform::search_path();

    if let Some(found) = find_on_path(&cli, &search_path) {
        return Ok(Installed::AlreadyOnPath(found));
    }

    platform::install(&cli, &search_path)
}

/// The `gsmith` next to the running app, which is where every package puts it.
fn bundled_cli() -> Result<PathBuf> {
    let app = std::env::current_exe().context("could not find the running app")?;
    let cli = app.with_file_name(CLI_NAME);

    if !cli.is_file() {
        bail!("{CLI_NAME} isn't next to the app in {}", cli.display());
    }

    Ok(cli.canonicalize().unwrap_or(cli))
}

/// Where a search path reaches the same file as `cli`, following links.
fn find_on_path(cli: &Path, search_path: &std::ffi::OsStr) -> Option<PathBuf> {
    let cli = cli.canonicalize().ok()?;

    std::env::split_paths(search_path)
        .map(|directory| directory.join(CLI_NAME))
        .find(|candidate| candidate.canonicalize().is_ok_and(|found| found == cli))
}

#[cfg(unix)]
fn is_on_path(directory: &Path, search_path: &std::ffi::OsStr) -> bool {
    std::env::split_paths(search_path).any(|entry| entry == directory)
}

/// Links `link` to `target`, replacing an older link but never a file someone put there.
#[cfg(unix)]
fn replace_link(target: &Path, link: &Path) -> std::io::Result<()> {
    if let Ok(existing) = link.symlink_metadata() {
        if !existing.file_type().is_symlink() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::AlreadyExists,
                format!(
                    "{} already exists and isn't a link, remove it first",
                    link.display()
                ),
            ));
        }

        std::fs::remove_file(link)?;
    }

    std::os::unix::fs::symlink(target, link)
}

#[cfg(target_os = "macos")]
mod platform {
    use std::io::ErrorKind;
    use std::path::Path;
    use std::process::Command;

    use anyhow::{Context, Result, bail};

    use super::{CLI_NAME, Installed, is_on_path, replace_link};

    /// Where Homebrew on Intel and most installers put command line tools.
    const LINK_DIRECTORY: &str = "/usr/local/bin";
    /// AppleScript's error number when the person cancels a prompt.
    const USER_CANCELED: &str = "(-128)";
    /// The folders every terminal adds to its PATH, through `path_helper`.
    const SYSTEM_PATHS: &str = "/etc/paths";

    /// The PATH a terminal gets, since apps opened from the Dock only get a minimal one.
    pub fn search_path() -> std::ffi::OsString {
        let own = std::env::var_os("PATH").unwrap_or_default();
        let system = std::fs::read_to_string(SYSTEM_PATHS).unwrap_or_default();
        let directories =
            std::env::split_paths(&own).chain(system.lines().map(|line| line.trim().into()));

        std::env::join_paths(directories).unwrap_or(own)
    }

    pub fn install(cli: &Path, search_path: &std::ffi::OsStr) -> Result<Installed> {
        let directory = Path::new(LINK_DIRECTORY);
        let link = directory.join(CLI_NAME);
        let placed = Installed::Placed {
            on_path: is_on_path(directory, search_path),
            path: link.clone(),
        };

        match replace_link(cli, &link) {
            Ok(()) => return Ok(placed),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => bail!(error),
            // The folder is usually owned by root, and on new Macs it may not exist yet.
            Err(_) => {}
        }

        let output = Command::new("osascript")
            .args(["-e", ADMIN_LINK_SCRIPT, "--"])
            .arg(LINK_DIRECTORY)
            .arg(cli)
            .arg(&link)
            .output()
            .context("could not ask for administrator access")?;

        if output.status.success() {
            return Ok(placed);
        }

        let message = String::from_utf8_lossy(&output.stderr);

        if message.contains(USER_CANCELED) {
            return Ok(Installed::Cancelled);
        }

        bail!("could not link {}: {}", link.display(), message.trim())
    }

    /// Paths are passed as arguments and quoted by AppleScript, so no path is ever run as a
    /// command.
    const ADMIN_LINK_SCRIPT: &str = r#"on run argv
    set {directory, target, linkPath} to argv
    do shell script "mkdir -p " & quoted form of directory & " && ln -sfn " & quoted form of target & " " & quoted form of linkPath with prompt "Glyphsmith wants to install the gsmith command line tool." with administrator privileges
end run"#;
}

#[cfg(all(unix, not(target_os = "macos")))]
mod platform {
    use std::path::{Path, PathBuf};

    use anyhow::{Context, Result};

    use super::{CLI_NAME, Installed, is_on_path, replace_link};

    pub fn search_path() -> std::ffi::OsString {
        std::env::var_os("PATH").unwrap_or_default()
    }

    pub fn install(cli: &Path, search_path: &std::ffi::OsStr) -> Result<Installed> {
        let home = std::env::var_os("HOME").context("HOME isn't set")?;
        // The folder the XDG base directory spec sets aside for a user's executables.
        let directory = PathBuf::from(home).join(".local").join("bin");
        let path = directory.join(CLI_NAME);
        std::fs::create_dir_all(&directory)
            .with_context(|| format!("could not create {}", directory.display()))?;

        // An AppImage is mounted somewhere new on every launch, so a link would break.
        if std::env::var_os("APPIMAGE").is_some() {
            if path.symlink_metadata().is_ok() {
                std::fs::remove_file(&path)
                    .with_context(|| format!("could not replace {}", path.display()))?;
            }

            std::fs::copy(cli, &path)
                .with_context(|| format!("could not copy gsmith to {}", path.display()))?;
        } else {
            replace_link(cli, &path)
                .with_context(|| format!("could not link {}", path.display()))?;
        }

        Ok(Installed::Placed {
            on_path: is_on_path(&directory, search_path),
            path,
        })
    }
}

#[cfg(windows)]
mod platform {
    use std::path::Path;

    use anyhow::{Context, Result};
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, RegType};

    use super::{Installed, path_with_directory};

    pub fn search_path() -> std::ffi::OsString {
        std::env::var_os("PATH").unwrap_or_default()
    }

    pub fn install(cli: &Path, _search_path: &std::ffi::OsStr) -> Result<Installed> {
        let directory = cli.parent().context("gsmith has no folder")?;
        let environment = RegKey::predef(HKEY_CURRENT_USER)
            .open_subkey_with_flags("Environment", KEY_READ | KEY_WRITE)
            .context("could not open your environment settings")?;
        // The raw value keeps entries like %USERPROFILE% unexpanded, and its type says so.
        let existing = environment.get_raw_value("Path").ok();
        let (current, value_type) = match &existing {
            Some(value) => (
                String::from_utf16_lossy(&wide(&value.bytes)),
                value.vtype.clone(),
            ),
            None => (String::new(), RegType::REG_EXPAND_SZ),
        };
        let directory_text = directory.to_string_lossy();

        if let Some(updated) = path_with_directory(current.trim_end_matches('\0'), &directory_text)
        {
            let bytes: Vec<u8> = updated
                .encode_utf16()
                .chain([0])
                .flat_map(u16::to_le_bytes)
                .collect();
            environment
                .set_raw_value(
                    "Path",
                    &winreg::RegValue {
                        bytes: bytes.into(),
                        vtype: value_type,
                    },
                )
                .context("could not update your PATH")?;
            announce_environment_change();
        }

        Ok(Installed::AddedToPath(directory.to_path_buf()))
    }

    fn wide(bytes: &[u8]) -> Vec<u16> {
        bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect()
    }

    /// Lets Explorer pick up the new PATH, so terminals opened from it see the tool.
    fn announce_environment_change() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            HWND_BROADCAST, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_SETTINGCHANGE,
        };

        let area: Vec<u16> = "Environment".encode_utf16().chain([0]).collect();

        // SAFETY: the message only reads the null-terminated string, which outlives the call.
        unsafe {
            SendMessageTimeoutW(
                HWND_BROADCAST,
                WM_SETTINGCHANGE,
                0,
                area.as_ptr() as isize,
                SMTO_ABORTIFHUNG,
                5000,
                std::ptr::null_mut(),
            );
        }
    }
}

/// A Windows PATH value with `directory` appended, or `None` if it's already there.
#[cfg(any(windows, test))]
fn path_with_directory(current: &str, directory: &str) -> Option<String> {
    let normalize = |entry: &str| entry.trim().trim_end_matches('\\').to_lowercase();
    let wanted = normalize(directory);

    if current.split(';').any(|entry| normalize(entry) == wanted) {
        return None;
    }

    let current = current.trim_end_matches(';');

    Some(if current.is_empty() {
        directory.to_owned()
    } else {
        format!("{current};{directory}")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appends_a_folder_to_a_windows_path() {
        assert_eq!(
            path_with_directory(r"C:\Windows;%USERPROFILE%\bin;", r"C:\Apps\Glyphsmith"),
            Some(r"C:\Windows;%USERPROFILE%\bin;C:\Apps\Glyphsmith".to_owned())
        );
        assert_eq!(
            path_with_directory("", r"C:\Apps\Glyphsmith"),
            Some(r"C:\Apps\Glyphsmith".to_owned())
        );
    }

    #[test]
    fn a_folder_already_on_a_windows_path_is_not_added_again() {
        assert_eq!(
            path_with_directory(r"C:\Windows;c:\apps\glyphsmith\", r"C:\Apps\Glyphsmith"),
            None
        );
    }

    #[cfg(unix)]
    #[test]
    fn finds_the_tool_through_a_link_on_the_path() {
        let folder = tempfile::tempdir().unwrap();
        let app_folder = folder.path().join("app");
        let bin_folder = folder.path().join("bin");
        std::fs::create_dir_all(&app_folder).unwrap();
        std::fs::create_dir_all(&bin_folder).unwrap();
        let cli = app_folder.join(CLI_NAME);
        std::fs::write(&cli, "").unwrap();
        let search_path = std::env::join_paths([&app_folder.join("missing"), &bin_folder]).unwrap();

        assert_eq!(find_on_path(&cli, &search_path), None);

        replace_link(&cli, &bin_folder.join(CLI_NAME)).unwrap();

        assert_eq!(
            find_on_path(&cli, &search_path),
            Some(bin_folder.join(CLI_NAME))
        );
    }

    #[cfg(unix)]
    #[test]
    fn replaces_an_old_link_but_not_a_file() {
        let folder = tempfile::tempdir().unwrap();
        let old = folder.path().join("old");
        let new = folder.path().join("new");
        let link = folder.path().join("link");
        std::fs::write(&old, "").unwrap();
        std::fs::write(&new, "").unwrap();
        std::os::unix::fs::symlink(&old, &link).unwrap();

        replace_link(&new, &link).unwrap();

        assert_eq!(std::fs::read_link(&link).unwrap(), new);

        let file = folder.path().join("file");
        std::fs::write(&file, "someone else's").unwrap();

        assert!(replace_link(&new, &file).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "someone else's");
    }
}
