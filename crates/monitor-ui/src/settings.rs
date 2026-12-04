use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub cpu: bool,
    pub memory: bool,
    pub disk: bool,
    pub network: bool,
    pub gpu: bool,
    pub per_core: bool,
    pub cpu_frequency: bool,
    pub cpu_temperature: bool,
    pub disk_busy: bool,
    pub disk_read: bool,
    pub disk_write: bool,
    pub volume_usage: bool,
    pub hidden_disks: BTreeSet<String>,
    pub hidden_volumes: BTreeSet<String>,
    pub hidden_networks: BTreeSet<String>,
    pub hidden_gpus: BTreeSet<String>,
    pub background_opacity: u8,
    pub content_opacity: u8,
    pub click_through: bool,
    pub position: Option<(i32, i32)>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            cpu: true,
            memory: true,
            disk: true,
            network: true,
            gpu: false,
            per_core: false,
            cpu_frequency: false,
            cpu_temperature: false,
            disk_busy: true,
            disk_read: false,
            disk_write: false,
            volume_usage: false,
            hidden_disks: BTreeSet::new(),
            hidden_volumes: BTreeSet::new(),
            hidden_networks: BTreeSet::new(),
            hidden_gpus: BTreeSet::new(),
            background_opacity: 75,
            content_opacity: 100,
            click_through: false,
            position: None,
        }
    }
}

impl Settings {
    pub fn path() -> io::Result<PathBuf> {
        #[cfg(target_os = "windows")]
        let root = env::var_os("APPDATA").map(PathBuf::from);
        #[cfg(target_os = "linux")]
        let root = env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
            .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")));
        root.map(|path| path.join("monitor-rs").join("settings.json"))
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "无法确定用户配置目录"))
    }

    pub fn load(path: &Path) -> io::Result<Self> {
        let file = match fs::File::open(path) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error),
        };
        let mut settings: Self = serde_json::from_reader(BufReader::new(file))?;
        settings.background_opacity = settings.background_opacity.min(100);
        settings.content_opacity = settings.content_opacity.min(100);
        Ok(settings)
    }

    pub fn save(&self, path: &Path) -> io::Result<()> {
        save_json(path, self)
    }

    #[cfg(target_os = "windows")]
    pub fn resolved_hidden_networks(
        &self,
        snapshot: &monitor_collect::Snapshot,
    ) -> BTreeSet<String> {
        self.hidden_networks
            .iter()
            .map(|id| snapshot.legacy_network_ids.get(id).unwrap_or(id).clone())
            .collect()
    }
}

pub fn load_position(path: &Path) -> io::Result<Option<(i32, i32)>> {
    match fs::File::open(path) {
        Ok(file) => Ok(Some(serde_json::from_reader(BufReader::new(file))?)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn save_position(path: &Path, position: (i32, i32)) -> io::Result<()> {
    save_json(path, &position)
}

fn save_json(path: &Path, value: &impl Serialize) -> io::Result<()> {
    let directory = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(directory)?;
    let mut file = tempfile::NamedTempFile::new_in(directory)?;
    serde_json::to_writer_pretty(file.as_file_mut(), value)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|error| error.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(target_os = "windows")]
    #[test]
    fn resolves_legacy_network_ids_and_preserves_unmatched_settings() {
        let settings = Settings {
            hidden_networks: [
                "Adapter#1".into(),
                "Unplugged".into(),
                "windows-if:abc".into(),
            ]
            .into(),
            ..Settings::default()
        };
        let snapshot = monitor_collect::Snapshot {
            legacy_network_ids: [("Adapter#1".into(), "windows-if:def".into())].into(),
            ..Default::default()
        };
        assert_eq!(
            settings.resolved_hidden_networks(&snapshot),
            [
                "windows-if:def".into(),
                "Unplugged".into(),
                "windows-if:abc".into()
            ]
            .into(),
        );
    }

    #[test]
    fn persists_window_and_device_settings_over_existing_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let position_path = dir.path().join("position.json");
        let mut settings = Settings::load(&path).unwrap();
        settings.save(&path).unwrap();
        assert_eq!(load_position(&position_path).unwrap(), None);
        save_position(&position_path, (-320, 24)).unwrap();
        settings.click_through = true;
        settings.content_opacity = 68;
        settings.hidden_networks.insert("enp3s0".into());
        settings.save(&path).unwrap();
        assert_eq!(load_position(&position_path).unwrap(), Some((-320, 24)));
        assert_eq!(Settings::load(&path).unwrap(), settings);
    }

    #[test]
    fn missing_fields_use_first_run_defaults() {
        let settings: Settings = serde_json::from_str(r#"{"cpu":false}"#).unwrap();
        assert!(!settings.cpu);
        assert!(settings.memory && settings.disk && settings.disk_busy && settings.network);
        assert!(!settings.gpu);
    }
}
