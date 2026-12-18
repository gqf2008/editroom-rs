//! Where the settings file lives on each platform, and the one environment
//! variable that moves it (for tests and CI).

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// Environment variable that points the settings file elsewhere.
///
/// It moves the **file**, it is not a behaviour switch (those live in the
/// file, see the crate docs): it exists so a test or a CI run can use a
/// settings file of its own and never touch the user's. It is read when a
/// [`crate::Settings`] is created, so it has to be set before the process
/// starts. Empty means not set.
pub const PATH_OVERRIDE_ENV: &str = "EDITROOM_SETTINGS_PATH";

/// The application's folder inside the platform's settings folder.
pub const APP_DIR: &str = "editroom";

/// The file's name.
pub const FILE_NAME: &str = "settings.json";

/// The settings file of this user and environment: the
/// [`PATH_OVERRIDE_ENV`] override when set, else the platform's place.
pub(crate) fn default_path() -> PathBuf {
    match non_empty(std::env::var_os(PATH_OVERRIDE_ENV)) {
        Some(path) => PathBuf::from(path),
        None => platform_path(),
    }
}

fn platform_path() -> PathBuf {
    let home = non_empty(std::env::var_os("HOME"));
    if cfg!(target_os = "macos") {
        macos_path(home)
    } else if cfg!(windows) {
        windows_path(non_empty(std::env::var_os("APPDATA")), home)
    } else if cfg!(unix) {
        xdg_path(non_empty(std::env::var_os("XDG_CONFIG_HOME")), home)
    } else {
        fallback_path()
    }
}

fn non_empty(value: Option<OsString>) -> Option<OsString> {
    value.filter(|value| !value.is_empty())
}

/// macOS: `~/Library/Application Support/editroom/settings.json`.
fn macos_path(home: Option<OsString>) -> PathBuf {
    match home.filter(|value| !value.is_empty()) {
        Some(home) => PathBuf::from(home)
            .join("Library")
            .join("Application Support")
            .join(APP_DIR)
            .join(FILE_NAME),
        None => fallback_path(),
    }
}

/// Linux and the other Unixes: `$XDG_CONFIG_HOME/editroom/settings.json`,
/// else `~/.config/editroom/settings.json`. As the XDG Base Directory
/// specification says, an empty or relative `XDG_CONFIG_HOME` is ignored.
fn xdg_path(config_home: Option<OsString>, home: Option<OsString>) -> PathBuf {
    if let Some(config_home) = config_home.filter(|value| Path::new(value).is_absolute()) {
        return PathBuf::from(config_home).join(APP_DIR).join(FILE_NAME);
    }
    match home.filter(|value| !value.is_empty()) {
        Some(home) => PathBuf::from(home)
            .join(".config")
            .join(APP_DIR)
            .join(FILE_NAME),
        None => fallback_path(),
    }
}

/// Windows: `%APPDATA%\editroom\settings.json` (the roaming folder, which
/// follows the user), else `~/.config/editroom/settings.json`.
fn windows_path(appdata: Option<OsString>, home: Option<OsString>) -> PathBuf {
    if let Some(appdata) = appdata.filter(|value| !value.is_empty()) {
        return PathBuf::from(appdata).join(APP_DIR).join(FILE_NAME);
    }
    match home.filter(|value| !value.is_empty()) {
        Some(home) => PathBuf::from(home)
            .join(".config")
            .join(APP_DIR)
            .join(FILE_NAME),
        None => fallback_path(),
    }
}

/// No home directory is known: the working directory, as editroom-magic's
/// history file does.
fn fallback_path() -> PathBuf {
    PathBuf::from("editroom-settings.json")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(path: &Path) -> String {
        path.to_string_lossy().into_owned()
    }

    #[test]
    fn macos_uses_application_support() {
        assert_eq!(
            text(&macos_path(Some("HOME".into()))),
            "HOME/Library/Application Support/editroom/settings.json"
        );
        assert_eq!(text(&macos_path(None)), "editroom-settings.json");
        assert_eq!(
            text(&macos_path(Some(String::new().into()))),
            "editroom-settings.json"
        );
    }

    #[test]
    fn linux_uses_xdg_config_home_then_dot_config() {
        assert_eq!(
            text(&xdg_path(Some("/xdg".into()), Some("HOME".into()))),
            "/xdg/editroom/settings.json"
        );
        assert_eq!(
            text(&xdg_path(None, Some("HOME".into()))),
            "HOME/.config/editroom/settings.json"
        );
        // The specification ignores an empty or a relative XDG_CONFIG_HOME.
        assert_eq!(
            text(&xdg_path(Some(String::new().into()), Some("HOME".into()))),
            "HOME/.config/editroom/settings.json"
        );
        assert_eq!(
            text(&xdg_path(Some("relative/xdg".into()), Some("HOME".into()))),
            "HOME/.config/editroom/settings.json"
        );
        assert_eq!(text(&xdg_path(None, None)), "editroom-settings.json");
        assert_eq!(
            text(&xdg_path(Some(String::new().into()), None)),
            "editroom-settings.json"
        );
    }

    #[test]
    fn windows_uses_appdata_then_dot_config() {
        assert_eq!(
            text(&windows_path(Some("APPDATA".into()), Some("HOME".into()))),
            if cfg!(windows) {
                "APPDATA\\editroom\\settings.json"
            } else {
                "APPDATA/editroom/settings.json"
            }
        );
        assert_eq!(
            text(&windows_path(None, Some("HOME".into()))),
            "HOME/.config/editroom/settings.json"
        );
        assert_eq!(
            text(&windows_path(Some(String::new().into()), None)),
            "editroom-settings.json"
        );
    }

    #[test]
    fn an_empty_environment_variable_counts_as_unset() {
        assert_eq!(non_empty(Some("x".into())), Some("x".into()));
        assert_eq!(non_empty(Some(String::new().into())), None);
        assert_eq!(non_empty(None), None);
    }

    #[test]
    fn the_default_path_ends_with_the_documented_file_and_folder() {
        // Whichever machine runs this: the answer is absolute unless no
        // home is known, and always ends with editroom/settings.json.
        let path = default_path();
        if std::env::var_os(PATH_OVERRIDE_ENV).is_none() {
            assert_eq!(
                path.file_name().and_then(|name| name.to_str()),
                Some(FILE_NAME)
            );
            assert_eq!(
                path.parent()
                    .and_then(|dir| dir.file_name())
                    .and_then(|name| name.to_str()),
                Some(APP_DIR)
            );
            assert!(
                path.is_absolute() || std::env::var_os("HOME").is_none(),
                "{}",
                path.display()
            );
        }
    }
}
