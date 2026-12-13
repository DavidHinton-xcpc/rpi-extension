use std::future::Future;

use rpi_extcore::registry::RegistryOwner;

use crate::{app, runtime, Options};

pub(crate) struct Reservation {
    owner: RegistryOwner,
    _private: Option<tempfile::TempDir>,
}

impl Reservation {
    fn private() -> Result<Self, String> {
        let directory = tempfile::Builder::new()
            .prefix("rpi-tui-index-")
            .tempdir()
            .map_err(|e| e.to_string())?;
        let owner = RegistryOwner::acquire(&directory.path().join("sessions.json"))?;
        Ok(Self {
            owner,
            _private: Some(directory),
        })
    }

    fn acquire(options: &Options) -> Result<Self, String> {
        if options.launch.native.no_session || options.launch.native.mini {
            if !matches!(options.open, crate::Open::New)
                || options.host_socket.is_some()
                || options.launch.native.required_resources.is_some()
                || (options.launch.native.mini && options.launch.session_dir.is_some())
            {
                return Err("an ephemeral launch cannot attach to a host, restore a session or bind exact resources".into());
            }
            return Self::private();
        }
        match RegistryOwner::acquire(&options.registry) {
            Ok(owner) => Ok(Self {
                owner,
                _private: None,
            }),
            Err(error) if !options.custom_registry && error.contains(" is already in use.") => {
                Self::private()
            }
            Err(error) => Err(error),
        }
    }

    /// Hold the same writer guard from validation through runtime shutdown.
    pub(crate) fn preflight(options: &Options) -> Result<Self, String> {
        let reservation = Self::acquire(options)?;
        rpi_extcore::registry::Registry::load(reservation.owner.path().to_owned())?;
        Ok(reservation)
    }
}

pub(crate) fn run(mut options: Options, stop: impl Future<Output = ()>) -> Result<(), String> {
    let reservation = match options.reservation.take() {
        Some(reservation) => reservation,
        None => Reservation::acquire(&options)?,
    };
    options.registry = reservation.owner.path().to_owned();
    let runtime = runtime()?;
    let result = runtime.block_on(app::run(options, stop));
    drop(runtime);
    drop(reservation);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::path::PathBuf;
    use std::process::Command;
    #[test]
    fn rejects_another_process_and_releases_when_a_process_exits() {
        const CHILD_REGISTRY: &str = "RPI_TUI_REGISTRY_OWNER_TEST_CHILD_PATH";
        if let Some(path) = std::env::var_os(CHILD_REGISTRY) {
            match RegistryOwner::acquire(PathBuf::from(path).as_path()) {
                Ok(owner) => std::mem::forget(owner),
                Err(error) if error.contains("already in use") => std::process::exit(42),
                Err(error) => panic!("{error}"),
            }
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("sessions.json");
        let spawn_contender = || {
            Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "registry_owner::tests::rejects_another_process_and_releases_when_a_process_exits",
                ])
                .env(CHILD_REGISTRY, &path)
                .output()
                .unwrap()
        };
        let original = b"{\"sessions\":[]}";
        fs::write(&path, original).unwrap();
        let owner = RegistryOwner::acquire(&path).unwrap();
        assert_eq!(spawn_contender().status.code(), Some(42));
        let other = RegistryOwner::acquire(&root.path().join("other.json")).unwrap();
        assert_ne!(owner.path(), other.path());
        drop(owner);
        let child = spawn_contender();
        assert!(child.status.success(), "{child:?}");
        let _reopened = RegistryOwner::acquire(&path).unwrap();
        assert_eq!(fs::read(&path).unwrap(), original);
    }

    #[cfg(unix)]
    #[test]
    fn aliases_share_ownership_before_and_after_the_index_exists() {
        use std::os::unix::fs::symlink;

        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("actual");
        fs::create_dir(&directory).unwrap();
        let alias = root.path().join("alias");
        symlink(&directory, &alias).unwrap();
        let path = directory.join("sessions.json");
        let owner = RegistryOwner::acquire(&alias.join("sessions.json")).unwrap();
        assert_eq!(
            owner.path(),
            directory.canonicalize().unwrap().join("sessions.json")
        );
        assert!(RegistryOwner::acquire(&path)
            .unwrap_err()
            .contains("already in use"));
        fs::write(&path, b"{\"sessions\":[]}").unwrap();
        let index_alias = root.path().join("index.json");
        symlink(&path, &index_alias).unwrap();
        assert!(RegistryOwner::acquire(&index_alias)
            .unwrap_err()
            .contains("already in use"));
        drop(owner);
        assert_eq!(
            RegistryOwner::acquire(&index_alias).unwrap().path(),
            path.canonicalize().unwrap()
        );
    }
}
