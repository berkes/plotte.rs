use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pen {
    pub name: String,
    pub color: String,
}

#[derive(Default, Serialize, Deserialize)]
struct PenFile {
    #[serde(default)]
    pens: Vec<Pen>,
}

pub fn default_path() -> Option<PathBuf> {
    config::default_config_dir().map(|directory| directory.join("pens.toml"))
}

pub fn load(path: &Path) -> Result<Vec<Pen>, String> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(format!("{}: {error}", path.display())),
    };
    toml::from_str::<PenFile>(&text)
        .map(|file| file.pens)
        .map_err(|error| format!("{}: {error}", path.display()))
}

pub fn save(path: &Path, pens: &[Pen]) -> Result<(), String> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)
            .map_err(|error| format!("{}: {error}", parent.display()))?;
    }
    let text = toml::to_string_pretty(&PenFile {
        pens: pens.to_vec(),
    })
    .map_err(|error| error.to_string())?;
    std::fs::write(path, text).map_err(|error| format!("{}: {error}", path.display()))
}
