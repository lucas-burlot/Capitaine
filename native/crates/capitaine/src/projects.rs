//! The project list, in the same `projects.json` the Electron app uses: both versions share it.

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::paths;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub id: String,
    pub name: String,
    pub path: String,
    pub created_at: u64,
}

#[derive(Serialize, Deserialize)]
struct StoreFile {
    version: u32,
    projects: Vec<Project>,
}

pub struct ProjectStore {
    file: PathBuf,
    projects: Vec<Project>,
}

impl ProjectStore {
    pub fn load() -> Self {
        Self::load_from(paths::data_dir().join("projects.json"))
    }

    pub fn load_from(file: PathBuf) -> Self {
        let projects = std::fs::read_to_string(&file)
            .ok()
            .and_then(|text| serde_json::from_str::<StoreFile>(&text).ok())
            .map(|data| data.projects)
            .unwrap_or_default();
        Self { file, projects }
    }

    pub fn list(&self) -> &[Project] {
        &self.projects
    }

    pub fn get(&self, id: &str) -> Option<&Project> {
        self.projects.iter().find(|p| p.id == id)
    }

    pub fn add(&mut self, path: &Path) -> Result<Project> {
        let path_str = path.to_string_lossy().into_owned();
        if let Some(existing) = self.projects.iter().find(|p| p.path == path_str) {
            return Ok(existing.clone());
        }
        let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| path_str.clone());
        let created_at = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0);
        let project = Project { id: uuid::Uuid::new_v4().to_string(), name, path: path_str, created_at };
        self.projects.push(project.clone());
        self.save()?;
        Ok(project)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<()> {
        let name = name.trim();
        if name.is_empty() {
            return Ok(());
        }
        if let Some(project) = self.projects.iter_mut().find(|p| p.id == id) {
            project.name = name.to_string();
        }
        self.save()
    }

    pub fn remove(&mut self, id: &str) -> Result<()> {
        self.projects.retain(|p| p.id != id);
        self.save()
    }

    /// Moves `id` to `index` in the list.
    pub fn move_to(&mut self, id: &str, index: usize) -> Result<()> {
        let Some(from) = self.projects.iter().position(|p| p.id == id) else { return Ok(()) };
        let project = self.projects.remove(from);
        self.projects.insert(index.min(self.projects.len()), project);
        self.save()
    }

    fn save(&self) -> Result<()> {
        let data = StoreFile { version: 1, projects: self.projects.clone() };
        paths::write_atomic(&self.file, serde_json::to_string_pretty(&data)?.as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_the_electron_file() {
        let dir = std::env::temp_dir().join(format!("capitaine-test-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("projects.json");
        std::fs::write(&file, r#"{"version":1,"projects":[{"id":"1","name":"a","path":"/tmp/a","createdAt":5}]}"#).unwrap();
        let mut store = ProjectStore::load_from(file.clone());
        assert_eq!(store.list()[0].created_at, 5);
        store.add(Path::new("/tmp/b")).unwrap();
        store.move_to(&store.list()[1].id.clone(), 0).unwrap();
        let reread = ProjectStore::load_from(file);
        assert_eq!(reread.list().iter().map(|p| p.name.as_str()).collect::<Vec<_>>(), ["b", "a"]);
        std::fs::remove_dir_all(dir).unwrap();
    }
}
