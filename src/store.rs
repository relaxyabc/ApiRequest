use crate::model::Project;
use anyhow::{Context, Result};
use std::fs;
use std::path::{Path, PathBuf};

pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn open(path: PathBuf) -> Result<(Store, Project)> {
        if path.exists() {
            let text = fs::read_to_string(&path).with_context(|| format!("读取项目文件失败: {}", path.display()))?;
            let project: Project = serde_json::from_str(&text)
                .with_context(|| format!("项目文件格式错误: {}", path.display()))?;
            Ok((Store { path }, project))
        } else {
            Ok((Store { path }, Project::default()))
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn save(&self, project: &Project) -> Result<()> {
        if let Some(dir) = self.path.parent() {
            if !dir.as_os_str().is_empty() {
                fs::create_dir_all(dir)?;
            }
        }
        let text = serde_json::to_string_pretty(project)?;
        let tmp = self.path.with_extension("json.tmp");
        fs::write(&tmp, &text)?;
        fs::rename(&tmp, &self.path)?;
        Ok(())
    }
}
