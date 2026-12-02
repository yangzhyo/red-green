//! Mosaico 交互模块灯语偏好持久化；缺失或损坏时安全回退为默认开启。
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
};

#[cfg(unix)]
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};

fn default_led_enabled() -> bool {
    true
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct MosaicoSettings {
    #[serde(default = "default_led_enabled")]
    pub led_enabled: bool,
}

impl Default for MosaicoSettings {
    fn default() -> Self {
        Self { led_enabled: true }
    }
}

pub fn default_path() -> Option<PathBuf> {
    std::env::var_os("RED_GREEN_MOSAICO_SETTINGS")
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|home| {
                PathBuf::from(home)
                    .join("Library/Application Support/red-green/mosaico-settings.json")
            })
        })
}

pub fn load_from(path: &Path) -> MosaicoSettings {
    let Ok(text) = fs::read_to_string(path) else {
        return MosaicoSettings::default();
    };
    serde_json::from_str(&text).unwrap_or_default()
}

pub fn save_to(path: &Path, settings: &MosaicoSettings) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let bytes = serde_json::to_vec_pretty(settings)?;
    let tmp = path.with_extension("json.tmp");
    let mut opts = OpenOptions::new();
    opts.create(true).write(true).truncate(true);
    #[cfg(unix)]
    opts.mode(0o600);
    let mut file = opts.open(&tmp)?;
    file.write_all(&bytes)?;
    file.write_all(b"\n")?;
    file.sync_all()?;
    drop(file);
    #[cfg(unix)]
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o600))?;
    fs::rename(&tmp, path)?;
    Ok(())
}

pub fn load() -> MosaicoSettings {
    default_path()
        .map(|p| load_from(&p))
        .unwrap_or_default()
}

pub fn save(settings: &MosaicoSettings) -> io::Result<()> {
    let path = default_path()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "未找到配置目录"))?;
    save_to(&path, settings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn temp_path(name: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "rg-mosaico-settings-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        dir.join(name)
    }

    #[test]
    fn missing_or_corrupt_file_defaults_to_led_enabled() {
        let missing = temp_path("missing.json");
        assert!(load_from(&missing).led_enabled);

        let corrupt = temp_path("corrupt.json");
        fs::create_dir_all(corrupt.parent().unwrap()).unwrap();
        fs::write(&corrupt, "{not valid json").unwrap();
        assert!(load_from(&corrupt).led_enabled);

        let empty_obj = temp_path("empty.json");
        fs::create_dir_all(empty_obj.parent().unwrap()).unwrap();
        fs::write(&empty_obj, "{}").unwrap();
        assert!(load_from(&empty_obj).led_enabled);

        let _ = fs::remove_dir_all(corrupt.parent().unwrap());
        let _ = fs::remove_dir_all(empty_obj.parent().unwrap());
    }

    #[test]
    fn save_and_reload_persists_choice_with_private_permissions() {
        let path = temp_path("mosaico-settings.json");
        save_to(&path, &MosaicoSettings { led_enabled: false }).unwrap();
        assert!(!load_from(&path).led_enabled);

        #[cfg(unix)]
        {
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }

        save_to(&path, &MosaicoSettings { led_enabled: true }).unwrap();
        assert!(load_from(&path).led_enabled);
        let _ = fs::remove_dir_all(path.parent().unwrap());
    }
}
