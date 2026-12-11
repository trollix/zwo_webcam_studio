//! Versioned, camera-model-specific settings saved explicitly by the operator.
use serde::{Deserialize, Serialize};
use std::{collections::HashSet, error::Error, fs, io::Write, path::Path};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Setting {
    pub name: String,
    pub value: i64,
    pub auto: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(super) struct Profile {
    pub schema_version: u32,
    pub camera_model: String,
    pub controls: Vec<Setting>,
}

impl Profile {
    fn validate(&self) -> Result<(), Box<dyn Error>> {
        if self.schema_version != 1 || self.camera_model.trim().is_empty() {
            return Err("Unsupported or invalid camera profile".into());
        }
        let mut names = HashSet::new();
        if self.controls.len() > 1024
            || self
                .controls
                .iter()
                .any(|c| c.name.is_empty() || !names.insert(&c.name))
        {
            return Err("Invalid or duplicate profile controls".into());
        }
        Ok(())
    }

    pub(super) fn load(path: &Path) -> Result<Option<Self>, Box<dyn Error>> {
        let data = match fs::read_to_string(path) {
            Ok(data) => data,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.into()),
        };
        let profile: Self = toml::from_str(&data)?;
        profile.validate()?;
        Ok(Some(profile))
    }

    pub(super) fn save(&self, path: &Path) -> Result<(), Box<dyn Error>> {
        self.validate()?;
        // Never silently overwrite a different model's settings or an invalid file.
        if let Some(old) = Self::load(path)?
            && old.camera_model != self.camera_model
        {
            return Err(
                "Existing profile belongs to another camera model; choose another ZWO_CONFIG path"
                    .into(),
            );
        }
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut temp = tempfile::NamedTempFile::new_in(dir)?;
        temp.write_all(toml::to_string_pretty(self)?.as_bytes())?;
        temp.as_file().sync_all()?;
        temp.persist(path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(model: &str) -> Profile {
        Profile {
            schema_version: 1,
            camera_model: model.into(),
            controls: vec![
                Setting {
                    name: "Gain".into(),
                    value: 100,
                    auto: false,
                },
                Setting {
                    name: "Exposure".into(),
                    value: 20_000,
                    auto: true,
                },
            ],
        }
    }

    #[test]
    fn round_trip_and_replace() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        assert!(Profile::load(&path).unwrap().is_none());
        let mut profile = sample("Test camera");
        profile.save(&path).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), Some(sample("Test camera")));
        profile.controls[0].value = 120;
        profile.save(&path).unwrap();
        assert_eq!(Profile::load(&path).unwrap(), Some(profile));
    }

    #[test]
    fn protects_other_models_and_invalid_profiles() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        sample("Camera A").save(&path).unwrap();
        assert!(sample("Camera B").save(&path).is_err());
        assert_eq!(Profile::load(&path).unwrap(), Some(sample("Camera A")));
        fs::write(&path, "invalid TOML !").unwrap();
        assert!(sample("Camera A").save(&path).is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), "invalid TOML !");
    }
}
