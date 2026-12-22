use crate::{sessions::Entry, store::Result};
use serde::{Deserialize, Serialize};
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub name: String,
    pub directory: bool,
    pub link: bool,
    pub size: u64,
    pub modified: u64,
    #[serde(default)]
    pub permissions: Option<u32>,
    #[serde(default)]
    pub uid: Option<u32>,
    #[serde(default)]
    pub gid: Option<u32>,
}
impl Item {
    pub fn sftp(name: String, meta: russh_sftp::protocol::FileAttributes) -> Self {
        Self {
            name,
            directory: meta.is_dir(),
            link: meta.is_symlink() || (meta.permissions.is_some() && meta.file_type().is_other()),
            size: meta.size.unwrap_or(0),
            modified: meta.mtime.unwrap_or(0) as u64,
            permissions: meta.permissions,
            uid: meta.uid,
            gid: meta.gid,
        }
    }
    pub fn ftp(meta: suppaftp::list::File) -> Self {
        Self {
            name: meta.name().into(),
            directory: meta.is_directory(),
            link: meta.is_symlink(),
            size: meta.size() as u64,
            modified: meta
                .modified()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs(),
            permissions: None,
            uid: None,
            gid: None,
        }
    }
}
pub enum Directory {
    Sftp(russh_sftp::client::fs::ReadDir),
    Ftp(std::vec::IntoIter<Item>),
}
impl Iterator for Directory {
    type Item = Item;
    fn next(&mut self) -> Option<Item> {
        match self {
            Self::Sftp(rows) => rows
                .next()
                .map(|row| Item::sftp(row.file_name(), row.metadata())),
            Self::Ftp(rows) => rows.next(),
        }
    }
}
pub struct Remote<'a>(pub &'a Entry);
impl Remote<'_> {
    pub async fn read_dir(&self, path: impl AsRef<str>) -> Result<Directory> {
        let path = path.as_ref();
        if let Some(ftp) = self.0.ftp.get() {
            return Ok(Directory::Ftp(ftp.list(path).await?.into_iter()));
        }
        Ok(Directory::Sftp(
            self.0
                .sftp()
                .await?
                .read_dir(path)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }
    pub async fn symlink_metadata(&self, path: impl AsRef<str>) -> Result<Item> {
        let path = path.as_ref();
        if let Some(ftp) = self.0.ftp.get() {
            return ftp.stat(path).await?.ok_or("远端项目不存在".into());
        }
        Ok(Item::sftp(
            String::new(),
            self.0
                .sftp()
                .await?
                .symlink_metadata(path)
                .await
                .map_err(|e| e.to_string())?,
        ))
    }
    pub async fn metadata(&self, path: impl AsRef<str>) -> Result<Item> {
        self.symlink_metadata(path).await
    }
    pub async fn try_exists(&self, path: impl AsRef<str>) -> Result<bool> {
        let path = path.as_ref();
        if let Some(ftp) = self.0.ftp.get() {
            return Ok(ftp.stat(path).await?.is_some());
        }
        self.0
            .sftp()
            .await?
            .try_exists(path)
            .await
            .map_err(|e| e.to_string())
    }
    pub async fn create_dir(&self, path: impl AsRef<str>) -> Result<()> {
        let path = path.as_ref();
        if let Some(ftp) = self.0.ftp.get() {
            return ftp.action("mkdir", path, "").await;
        }
        self.0
            .sftp()
            .await?
            .create_dir(path)
            .await
            .map_err(|e| e.to_string())
    }
    pub async fn rename(&self, from: impl AsRef<str>, to: impl AsRef<str>) -> Result<()> {
        let from = from.as_ref();
        let to = to.as_ref();
        if let Some(ftp) = self.0.ftp.get() {
            return ftp.action("rename", from, to).await;
        }
        self.0
            .sftp()
            .await?
            .rename(from, to)
            .await
            .map_err(|e| e.to_string())
    }
    pub async fn remove_file(&self, path: impl AsRef<str>) -> Result<()> {
        let path = path.as_ref();
        if let Some(ftp) = self.0.ftp.get() {
            return ftp.action("remove", path, "").await;
        }
        self.0
            .sftp()
            .await?
            .remove_file(path)
            .await
            .map_err(|e| e.to_string())
    }
    pub async fn remove_dir(&self, path: impl AsRef<str>) -> Result<()> {
        let path = path.as_ref();
        if let Some(ftp) = self.0.ftp.get() {
            return ftp.action("rmdir", path, "").await;
        }
        self.0
            .sftp()
            .await?
            .remove_dir(path)
            .await
            .map_err(|e| e.to_string())
    }
}
