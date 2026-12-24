use std::path::PathBuf;

const DIR_ENV_VAR: &str = "GAMEPALATE_DATA_DIR";

#[cfg_attr(feature = "studio", allow(unreachable_code))]
pub fn resolve() -> Option<PathBuf> {
    #[cfg(feature = "studio")]
    return Some(studio::data_dir());

    std::env::var_os(DIR_ENV_VAR)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .or_else(|| dirs::data_dir().map(|dir| dir.join("gamepalate")))
}

/// The folders of the design tools, always inside the temporary folder of the system.
#[cfg(feature = "studio")]
pub mod studio {
    use std::{
        path::{Component, Path, PathBuf},
        sync::{Mutex, MutexGuard, PoisonError},
    };

    pub const PREFIX: &str = "gamepalate-strumenti-";

    #[derive(Default)]
    struct Chosen {
        root: Option<PathBuf>,
        data_dir: Option<PathBuf>,
    }

    static CHOSEN: Mutex<Chosen> = Mutex::new(Chosen {
        root: None,
        data_dir: None,
    });

    /// The folder of this run, which is the data folder too until `use_data_dir`.
    pub fn use_root(dir: &Path) {
        *chosen() = Chosen {
            root: temporary(dir),
            data_dir: None,
        };
    }

    pub fn use_data_dir(dir: &Path) {
        chosen().data_dir = temporary(dir);
    }

    pub fn root() -> PathBuf {
        chosen().root.clone().unwrap_or_else(no_choice)
    }

    pub(crate) fn data_dir() -> PathBuf {
        let chosen = chosen();
        chosen
            .data_dir
            .clone()
            .or_else(|| chosen.root.clone())
            .unwrap_or_else(no_choice)
    }

    fn chosen() -> MutexGuard<'static, Chosen> {
        CHOSEN.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn no_choice() -> PathBuf {
        std::env::temp_dir().join(format!("{PREFIX}senza-scelta"))
    }

    fn temporary(dir: &Path) -> Option<PathBuf> {
        let inside = dir.strip_prefix(std::env::temp_dir()).ok()?;
        let plain = inside
            .components()
            .all(|part| matches!(part, Component::Normal(_)));
        (plain && inside.components().next().is_some()).then(|| dir.to_path_buf())
    }
}

#[cfg(all(test, feature = "studio"))]
mod studio_tests {
    use std::process::Command;

    use super::*;
    use crate::{images::cache_dir, setup::FirstRun};

    /// The only test that changes the folders, which are one for the whole process.
    #[test]
    fn the_folder_is_always_a_temporary_one() {
        let temp = std::env::temp_dir();
        let real = dirs::data_dir().unwrap().join("gamepalate");
        let no_choice = temp.join("gamepalate-strumenti-senza-scelta");
        assert_eq!(resolve(), Some(no_choice.clone()));

        for refused in [
            real.clone(),
            temp.clone(),
            temp.join("..").join("gamepalate"),
        ] {
            studio::use_root(&refused);
            studio::use_data_dir(&refused);
            assert_eq!(resolve(), Some(no_choice.clone()));
        }

        let run = tempfile::tempdir().unwrap();
        studio::use_root(run.path());
        assert_eq!(resolve().as_deref(), Some(run.path()));
        let data = run.path().join("dati");
        studio::use_data_dir(&data);
        assert_eq!(resolve(), Some(data.clone()));
        assert_eq!(FirstRun::check(None).data_dir, Some(data));
        assert!(cache_dir().unwrap().starts_with(run.path()));

        studio::use_data_dir(&real);
        assert_eq!(resolve().as_deref(), Some(run.path()));
    }

    #[test]
    fn the_variable_of_the_data_folder_is_ignored() {
        let output = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "data_dir::studio_tests::the_folder_is_always_a_temporary_one",
            ])
            .env(DIR_ENV_VAR, "D:/not/temporary")
            .output()
            .unwrap();

        assert!(output.status.success());
        assert!(String::from_utf8_lossy(&output.stdout).contains("1 passed"));
    }
}
