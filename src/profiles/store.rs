use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
};

use log::warn;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::config::{app_config_dir, app_data_dir, atomic_write_file};

use super::{now_unix_secs, VpsProfile, WorkspaceMetadata};

pub const PROFILES_SCHEMA_VERSION: u32 = 1;
pub const WORKSPACES_SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum ProfileSort {
    #[default]
    LastConnectedDesc,
    NameAsc,
    HostAsc,
}

#[derive(Deserialize, Serialize, Clone, Debug)]
struct ProfilesFile {
    #[serde(default = "default_profiles_schema")]
    schema_version: u32,
    #[serde(default)]
    profiles: Vec<VpsProfile>,
}

impl Default for ProfilesFile {
    fn default() -> Self {
        Self {
            schema_version: PROFILES_SCHEMA_VERSION,
            profiles: Vec::new(),
        }
    }
}

#[derive(Deserialize, Serialize, Clone, Debug)]
struct WorkspacesFile {
    #[serde(default = "default_workspaces_schema")]
    schema_version: u32,
    #[serde(default)]
    workspaces: HashMap<Uuid, WorkspaceMetadata>,
}

impl Default for WorkspacesFile {
    fn default() -> Self {
        Self {
            schema_version: WORKSPACES_SCHEMA_VERSION,
            workspaces: HashMap::new(),
        }
    }
}

fn default_profiles_schema() -> u32 {
    PROFILES_SCHEMA_VERSION
}

fn default_workspaces_schema() -> u32 {
    WORKSPACES_SCHEMA_VERSION
}

#[derive(Clone, Debug)]
pub struct ProfileStore {
    profiles_path: Option<PathBuf>,
    workspaces_path: Option<PathBuf>,
    profiles: Vec<VpsProfile>,
    workspaces: HashMap<Uuid, WorkspaceMetadata>,
}

impl Default for ProfileStore {
    fn default() -> Self {
        Self::load_default()
    }
}

impl ProfileStore {
    pub fn load_default() -> Self {
        let profiles_path = app_config_dir().map(|d| d.join("profiles.toml"));
        let workspaces_path = app_data_dir().map(|d| d.join("workspaces.toml"));
        Self::load_from_paths(profiles_path, workspaces_path)
    }

    pub fn load_from_paths(
        profiles_path: Option<PathBuf>,
        workspaces_path: Option<PathBuf>,
    ) -> Self {
        let profiles_file = profiles_path
            .as_deref()
            .map(read_toml_or_default::<ProfilesFile>)
            .unwrap_or_default();

        let workspaces_file = workspaces_path
            .as_deref()
            .map(read_toml_or_default::<WorkspacesFile>)
            .unwrap_or_default();

        Self {
            profiles_path,
            workspaces_path,
            profiles: profiles_file.profiles,
            workspaces: workspaces_file.workspaces,
        }
    }

    pub fn list(&self, query: &str, sort: ProfileSort) -> Vec<VpsProfile> {
        let q = query.trim().to_lowercase();
        let mut results: Vec<VpsProfile> = self
            .profiles
            .iter()
            .filter(|p| {
                if q.is_empty() {
                    return true;
                }
                p.name.to_lowercase().contains(&q)
                    || p.host.to_lowercase().contains(&q)
                    || p.username.to_lowercase().contains(&q)
                    || p.ssh_config_alias
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&q)
            })
            .cloned()
            .collect();

        match sort {
            ProfileSort::LastConnectedDesc => {
                results.sort_by(|a, b| {
                    b.last_connected
                        .unwrap_or(0)
                        .cmp(&a.last_connected.unwrap_or(0))
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
            }
            ProfileSort::NameAsc => {
                results.sort_by_key(|a| a.name.to_lowercase());
            }
            ProfileSort::HostAsc => {
                results.sort_by(|a, b| {
                    a.host
                        .to_lowercase()
                        .cmp(&b.host.to_lowercase())
                        .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
                });
            }
        }

        results
    }

    pub fn all(&self) -> &[VpsProfile] {
        &self.profiles
    }

    pub fn get(&self, id: Uuid) -> Option<VpsProfile> {
        self.profiles.iter().find(|p| p.id == id).cloned()
    }

    pub fn add(&mut self, profile: VpsProfile) -> Result<(), String> {
        profile.validate()?;
        self.profiles.push(profile);
        self.save_profiles()
            .map_err(|e| format!("Failed to save profiles: {}", e))
    }

    pub fn update(&mut self, profile: VpsProfile) -> Result<(), String> {
        profile.validate()?;
        if let Some(existing) = self.profiles.iter_mut().find(|p| p.id == profile.id) {
            *existing = profile;
        } else {
            self.profiles.push(profile);
        }
        self.save_profiles()
            .map_err(|e| format!("Failed to save profiles: {}", e))
    }

    pub fn duplicate(&mut self, id: Uuid) -> Result<VpsProfile, String> {
        let original = self
            .get(id)
            .ok_or_else(|| "Profile not found.".to_string())?;
        let copy = original.duplicate();
        self.profiles.push(copy.clone());
        self.save_profiles()
            .map_err(|e| format!("Failed to save profiles: {}", e))?;
        Ok(copy)
    }

    /// Removes only the local profile and local metadata; never touches remote tmux sessions.
    pub fn remove(&mut self, id: Uuid) -> Result<bool, String> {
        let before = self.profiles.len();
        self.profiles.retain(|p| p.id != id);
        let removed = self.profiles.len() != before;
        if removed {
            self.workspaces.remove(&id);
            self.save_profiles()
                .map_err(|e| format!("Failed to save profiles: {}", e))?;
            let _ = self.save_workspaces();
        }
        Ok(removed)
    }

    pub fn touch_last_connected(&mut self, id: Uuid) {
        if let Some(profile) = self.profiles.iter_mut().find(|p| p.id == id) {
            profile.last_connected = Some(now_unix_secs());
            if let Err(err) = self.save_profiles() {
                warn!("Failed to update last_connected timestamp: {}", err);
            }
        }
    }

    pub fn workspace_metadata(&self, id: Uuid) -> WorkspaceMetadata {
        self.workspaces.get(&id).cloned().unwrap_or_default()
    }

    pub fn update_workspace_metadata(&mut self, id: Uuid, metadata: WorkspaceMetadata) {
        self.workspaces.insert(id, metadata);
        if let Err(err) = self.save_workspaces() {
            warn!("Failed to save workspace metadata: {}", err);
        }
    }

    fn save_profiles(&self) -> std::io::Result<()> {
        let Some(path) = &self.profiles_path else {
            return Ok(());
        };
        let payload = ProfilesFile {
            schema_version: PROFILES_SCHEMA_VERSION,
            profiles: self.profiles.clone(),
        };
        let serialized = toml::to_string_pretty(&payload)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        atomic_write_file(path, serialized.as_bytes())
    }

    fn save_workspaces(&self) -> std::io::Result<()> {
        let Some(path) = &self.workspaces_path else {
            return Ok(());
        };
        let payload = WorkspacesFile {
            schema_version: WORKSPACES_SCHEMA_VERSION,
            workspaces: self.workspaces.clone(),
        };
        let serialized = toml::to_string_pretty(&payload)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
        atomic_write_file(path, serialized.as_bytes())
    }
}

fn read_toml_or_default<T>(path: &Path) -> T
where
    T: for<'de> Deserialize<'de> + Default,
{
    if !path.exists() {
        return T::default();
    }
    match fs::read_to_string(path) {
        Ok(raw) => match toml::from_str::<T>(&raw) {
            Ok(parsed) => parsed,
            Err(err) => {
                warn!(
                    "Failed to parse {}: {}; using defaults",
                    path.display(),
                    err
                );
                T::default()
            }
        },
        Err(err) => {
            warn!("Failed to read {}: {}; using defaults", path.display(), err);
            T::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profiles::SavedTabMetadata;

    #[test]
    fn atomic_profile_and_workspace_persistence_roundtrip() {
        let dir = std::env::temp_dir().join(format!("keepsh_test_{}", Uuid::new_v4().simple()));
        let profiles_path = dir.join("profiles.toml");
        let workspaces_path = dir.join("workspaces.toml");

        let mut store = ProfileStore::load_from_paths(
            Some(profiles_path.clone()),
            Some(workspaces_path.clone()),
        );
        let p1 = VpsProfile::new("Beta VPS", "192.0.2.20", "debian");
        let mut p2 = VpsProfile::new("Alpha VPS", "192.0.2.10", "ubuntu");
        p2.last_connected = Some(2000);

        store.add(p1.clone()).unwrap();
        store.add(p2.clone()).unwrap();
        store.update_workspace_metadata(
            p2.id,
            WorkspaceMetadata {
                last_window_width: Some(1200),
                last_window_height: Some(800),
                last_selected_tab_id: Some(2),
                last_known_tab_count: Some(3),
                last_known_tabs: vec![SavedTabMetadata {
                    window_id: 2,
                    name: "Docker".to_string(),
                    pane_count: 2,
                }],
                last_known_os: Some("Ubuntu 24.04".to_string()),
                session_was_active: true,
            },
        );

        let reloaded = ProfileStore::load_from_paths(Some(profiles_path), Some(workspaces_path));
        assert_eq!(reloaded.all().len(), 2);

        let by_name = reloaded.list("", ProfileSort::NameAsc);
        assert_eq!(by_name[0].name, "Alpha VPS");
        assert_eq!(by_name[1].name, "Beta VPS");

        let filtered = reloaded.list("192.0.2.20", ProfileSort::NameAsc);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].id, p1.id);

        let meta = reloaded.workspace_metadata(p2.id);
        assert_eq!(meta.last_known_tab_count, Some(3));
        assert!(meta.session_was_active);

        let _ = fs::remove_dir_all(&dir);
    }
}
