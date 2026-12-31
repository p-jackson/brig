use std::env;
use std::ffi::OsString;
use std::io;
use std::path::{self, Path, PathBuf};

/// Why Brig's directories could not be worked out.
#[derive(Debug, thiserror::Error)]
pub enum PathsError {
    /// Neither `BRIG_HOME` nor a home directory is there to start from.
    #[error("there is no home directory: set HOME or BRIG_HOME")]
    NoHome,
    /// `BRIG_HOME` could not be made an absolute path.
    #[error("BRIG_HOME is not a usable path")]
    BrigHome(#[source] io::Error),
}

/// Where Brig keeps its configuration and its data.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paths {
    config_file: PathBuf,
    data_directory: PathBuf,
}

impl Paths {
    /// Finds the paths from `BRIG_HOME`, or else from `XDG_CONFIG_HOME` and the home directory.
    pub fn from_environment() -> Result<Self, PathsError> {
        Self::find(|name| env::var_os(name), env::home_dir())
    }

    /// The paths when everything is kept under one directory, as `BRIG_HOME` asks for.
    #[must_use]
    pub fn under(brig_home: &Path) -> Self {
        Self {
            config_file: brig_home.join("config.toml"),
            data_directory: brig_home.join("data"),
        }
    }

    /// The configuration file. It may be absent.
    #[must_use]
    pub fn config_file(&self) -> &Path {
        &self.config_file
    }

    /// The directory that holds everything the Coordinator keeps.
    #[must_use]
    pub fn data_directory(&self) -> &Path {
        &self.data_directory
    }

    /// The unix socket of the host service.
    #[must_use]
    pub fn socket(&self) -> PathBuf {
        self.data_directory.join("coordinator.sock")
    }

    pub(crate) fn database(&self) -> PathBuf {
        self.data_directory.join("brig.db")
    }

    pub(crate) fn database_before(&self, migration: i64) -> PathBuf {
        self.data_directory
            .join(format!("brig-before-{migration:04}.db"))
    }

    pub(crate) fn review_worktrees(&self) -> PathBuf {
        self.data_directory.join("review")
    }

    pub(crate) fn lock_file(&self) -> PathBuf {
        self.data_directory.join("coordinator.lock")
    }

    fn find(
        variable: impl Fn(&str) -> Option<OsString>,
        home: Option<PathBuf>,
    ) -> Result<Self, PathsError> {
        if let Some(brig_home) = variable("BRIG_HOME").filter(|value| !value.is_empty()) {
            let brig_home = path::absolute(brig_home).map_err(PathsError::BrigHome)?;
            return Ok(Self::under(&brig_home));
        }
        let home = home
            .filter(|home| home.is_absolute())
            .ok_or(PathsError::NoHome)?;
        let config_home = variable("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|directory| directory.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        Ok(Self {
            config_file: config_home.join("brig/config.toml"),
            data_directory: home.join(".local/share/brig"),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find(variables: &[(&str, &str)], home: Option<&str>) -> Result<Paths, PathsError> {
        Paths::find(
            |name| {
                let (_, value) = variables.iter().find(|(known, _)| *known == name)?;
                Some(value.into())
            },
            home.map(PathBuf::from),
        )
    }

    fn assert_paths(paths: &Paths, config_file: &str, data_directory: &str) {
        assert_eq!(paths.config_file(), Path::new(config_file));
        assert_eq!(paths.data_directory(), Path::new(data_directory));
    }

    #[test]
    fn the_home_directory_holds_both_by_default() {
        let paths = find(&[], Some("/home/ada")).unwrap();
        assert_paths(
            &paths,
            "/home/ada/.config/brig/config.toml",
            "/home/ada/.local/share/brig",
        );
    }

    #[test]
    fn xdg_config_home_moves_the_configuration_only() {
        let paths = find(&[("XDG_CONFIG_HOME", "/etc/ada")], Some("/home/ada")).unwrap();
        assert_paths(
            &paths,
            "/etc/ada/brig/config.toml",
            "/home/ada/.local/share/brig",
        );
    }

    #[test]
    fn an_empty_or_relative_xdg_config_home_is_ignored() {
        for value in ["", "etc"] {
            let paths = find(&[("XDG_CONFIG_HOME", value)], Some("/home/ada")).unwrap();
            assert_eq!(paths, find(&[], Some("/home/ada")).unwrap());
        }
    }

    #[test]
    fn brig_home_moves_both_and_needs_no_home_directory() {
        let variables = [("BRIG_HOME", "/tmp/b"), ("XDG_CONFIG_HOME", "/etc/ada")];
        let paths = find(&variables, None).unwrap();
        assert_paths(&paths, "/tmp/b/config.toml", "/tmp/b/data");
    }

    #[test]
    fn a_relative_brig_home_starts_from_the_working_directory() {
        let paths = find(&[("BRIG_HOME", "b")], None).unwrap();
        let expected = env::current_dir().unwrap().join("b/data");
        assert_eq!(paths.data_directory(), expected);
    }

    #[test]
    fn nothing_to_start_from_is_an_error() {
        for variables in [&[][..], &[("BRIG_HOME", "")]] {
            assert!(matches!(find(variables, None), Err(PathsError::NoHome)));
        }
    }
}
