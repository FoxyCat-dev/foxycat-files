//! `files.toml` configuration (`SPEC-FILES-001` FR-FILES-014, `SPEC-CFG-001`).

use foxycat_config::{
    Component, ConfigSchema, Constraint, LoadOptions, Loaded, load, load_and_log,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct FilesConfig {
    pub view: String,
    pub show_hidden: bool,
    pub sort_by: String,
    pub sort_order: String,
    pub folders_first: bool,
}

impl Default for FilesConfig {
    fn default() -> Self {
        Self {
            view: "grid".to_owned(),
            show_hidden: false,
            sort_by: "name".to_owned(),
            sort_order: "ascending".to_owned(),
            folders_first: true,
        }
    }
}

impl ConfigSchema for FilesConfig {
    const COMPONENT: Component = Component::Files;

    fn validate(&self) -> Vec<Constraint> {
        let mut issues = Vec::new();
        if !matches!(self.view.as_str(), "grid" | "list") {
            issues.push(Constraint::error("view", "must be \"grid\" or \"list\""));
        }
        if !matches!(self.sort_by.as_str(), "name" | "size" | "modified" | "type") {
            issues.push(Constraint::error(
                "sort_by",
                "must be \"name\", \"size\", \"modified\", or \"type\"",
            ));
        }
        if !matches!(self.sort_order.as_str(), "ascending" | "descending") {
            issues.push(Constraint::error(
                "sort_order",
                "must be \"ascending\" or \"descending\"",
            ));
        }
        issues
    }
}

pub fn load_files_config() -> FilesConfig {
    load_and_log(&LoadOptions::for_schema::<FilesConfig>()).config
}

pub fn load_files_config_from(options: &LoadOptions) -> Loaded<FilesConfig> {
    load::<FilesConfig>(options)
}

#[cfg(test)]
mod tests {
    use super::*;
    use foxycat_config::Severity;
    use std::fs;

    fn options(root: &std::path::Path) -> LoadOptions {
        LoadOptions::new(Component::Files)
            .with_system_dir(root.join("etc"))
            .with_xdg_config_home(root.join("config"))
    }
    fn write(path: &std::path::Path, text: &str) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// REQ: FR-FILES-014 — defaults and valid layered overrides.
    #[test]
    fn defaults_and_overrides() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let loaded = load_files_config_from(&options(root));
        assert_eq!(loaded.config, FilesConfig::default());
        assert!(!loaded.has_errors() && loaded.diagnostics.is_empty());
        write(
            &root.join("etc/files.toml"),
            "view = \"list\"\nshow_hidden = true\nsort_by = \"size\"\n",
        );
        write(
            &root.join("config/foxycat/files.toml"),
            "sort_order = \"descending\"\nfolders_first = false\n",
        );
        let loaded = load_files_config_from(&options(root));
        assert_eq!(
            loaded.config,
            FilesConfig {
                view: "list".to_owned(),
                show_hidden: true,
                sort_by: "size".to_owned(),
                sort_order: "descending".to_owned(),
                folders_first: false,
            }
        );
    }

    /// REQ: FR-FILES-014 — invalid values fall back with diagnostics and
    /// unknown keys warn.
    #[test]
    fn invalid_values_and_unknown_keys() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        write(
            &root.join("etc/files.toml"),
            "view = \"icons\"\nsort_by = \"owner\"\nsort_order = \"up\"\nmystery = 1\n",
        );
        let loaded = load_files_config_from(&options(root));
        assert!(loaded.used_defaults);
        assert_eq!(loaded.config, FilesConfig::default());
        assert!(
            loaded
                .errors()
                .any(|d| d.key_path.as_deref() == Some("view"))
        );
        assert!(
            loaded
                .errors()
                .any(|d| d.key_path.as_deref() == Some("sort_by"))
        );
        assert!(
            loaded
                .errors()
                .any(|d| d.key_path.as_deref() == Some("sort_order"))
        );
        assert!(loaded.warnings().any(|d| {
            d.severity == Severity::Warning && d.key_path.as_deref() == Some("mystery")
        }));
    }
}
