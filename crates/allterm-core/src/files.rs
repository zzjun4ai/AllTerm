use crate::{sessions::Sessions, store::Result};
use serde_json::{json, Value};
use std::{path::Path, sync::Arc};
use tokio::io::{AsyncReadExt, AsyncSeekExt, AsyncWriteExt};
pub async fn list(sessions: &Sessions, id: &str, path: &str) -> Result<Value> {
    let entry = sessions.get(id)?;
    let files = crate::remote::Remote(&entry);
    Ok(json!(files.read_dir(path).await?.collect::<Vec<_>>()))
}
#[cfg(test)]
pub async fn transfer_paths(
    sessions: Arc<Sessions>,
    id: &str,
    local: &Path,
    remote: &str,
    upload: bool,
) -> Result<()> {
    let entry = sessions.get(id)?;
    let (keep, cancel) = tokio::sync::watch::channel(false);
    let mut control = crate::transfers::Control {
        cancel,
        session: entry.cancel.subscribe(),
    };
    let result = copy_file(entry, local, remote, upload, &mut control, |_, _| {}).await;
    drop(keep);
    result
}
pub async fn copy_file(
    entry: Arc<crate::sessions::Entry>,
    local: &Path,
    remote: &str,
    upload: bool,
    control: &mut crate::transfers::Control,
    progress: impl FnMut(u64, u64),
) -> Result<()> {
    copy_file_resumable(entry, local, remote, upload, false, control, progress).await
}

pub async fn copy_file_resumable(
    entry: Arc<crate::sessions::Entry>,
    local: &Path,
    remote: &str,
    upload: bool,
    resume: bool,
    control: &mut crate::transfers::Control,
    mut progress: impl FnMut(u64, u64),
) -> Result<()> {
    control.check()?;
    if let Some(ftp) = entry.ftp.get() {
        return ftp.copy(local, remote, upload, control, progress).await;
    }
    let sftp = entry.sftp().await?;
    let local_temp = if resume {
        local.with_extension("allterm-part.tmp")
    } else {
        local.with_extension(format!("allterm-{}.tmp", uuid::Uuid::new_v4()))
    };
    let remote_temp = if resume {
        format!("{remote}.allterm-part.tmp")
    } else {
        format!("{remote}.allterm-{}.tmp", uuid::Uuid::new_v4())
    };
    let mut remote_temp_attempted = false;
    let result = async {
        let (mut source, mut target): (
            Box<dyn tokio::io::AsyncRead + Unpin + Send>,
            Box<dyn tokio::io::AsyncWrite + Unpin + Send>,
        );
        let total;
        let mut initial_done = 0_u64;
        let mut permissions = None;
        if upload {
            let mut f = tokio::fs::File::open(local)
                .await
                .map_err(|e| e.to_string())?;
            total = f.metadata().await.map_err(|e| e.to_string())?.len();
            if control
                .metadata(&entry, async {
                    sftp.try_exists(remote).await.map_err(|e| e.to_string())
                })
                .await?
            {
                permissions = control
                    .metadata(&entry, async {
                        sftp.metadata(remote).await.map_err(|e| e.to_string())
                    })
                    .await?
                    .permissions;
            }
            if resume
                && control
                    .metadata(&entry, async {
                        sftp.try_exists(remote_temp.clone())
                            .await
                            .map_err(|e| e.to_string())
                    })
                    .await?
            {
                let part_size = control
                    .metadata(&entry, async {
                        sftp.metadata(remote_temp.clone())
                            .await
                            .map_err(|e| e.to_string())
                    })
                    .await?
                    .size
                    .unwrap_or(0);
                if part_size > 0 && part_size <= total {
                    initial_done = part_size;
                    f.seek(std::io::SeekFrom::Start(initial_done))
                        .await
                        .map_err(|e| e.to_string())?;
                }
            }
            source = Box::new(f);
            remote_temp_attempted = true;
            if initial_done > 0 {
                use russh_sftp::protocol::OpenFlags;
                let rf = sftp
                    .open_with_flags(
                        remote_temp.clone(),
                        OpenFlags::WRITE | OpenFlags::APPEND | OpenFlags::CREATE,
                    )
                    .await
                    .map_err(|e| e.to_string())?;
                target = Box::new(rf);
            } else {
                target = Box::new(
                    sftp.create(remote_temp.clone())
                        .await
                        .map_err(|e| e.to_string())?,
                );
            }
        } else {
            use russh_sftp::protocol::OpenFlags;
            let mut f = sftp
                .open_with_flags(remote, OpenFlags::READ)
                .await
                .map_err(|e| e.to_string())?;
            total = control
                .metadata(&entry, async {
                    f.metadata().await.map_err(|e| e.to_string())
                })
                .await?
                .size
                .unwrap_or(0);
            if resume && tokio::fs::try_exists(&local_temp).await.unwrap_or(false) {
                let meta = tokio::fs::metadata(&local_temp)
                    .await
                    .map_err(|e| e.to_string())?;
                if meta.len() > 0 && (total == 0 || meta.len() <= total) {
                    initial_done = meta.len();
                    f.seek(std::io::SeekFrom::Start(initial_done))
                        .await
                        .map_err(|e| e.to_string())?;
                }
            }
            source = Box::new(f);
            target = Box::new(if initial_done > 0 {
                tokio::fs::OpenOptions::new()
                    .write(true)
                    .append(true)
                    .open(&local_temp)
                    .await
                    .map_err(|e| e.to_string())?
            } else {
                tokio::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&local_temp)
                    .await
                    .map_err(|e| e.to_string())?
            });
        }
        copy_stream_from(
            &mut source,
            &mut target,
            initial_done,
            total,
            control,
            &mut progress,
        )
        .await?;
        target.shutdown().await.map_err(|e| e.to_string())?;
        drop(target);
        control.check()?;
        if upload {
            if permissions.is_some() {
                sftp.set_metadata(
                    remote_temp.clone(),
                    russh_sftp::protocol::FileAttributes {
                        permissions,
                        ..Default::default()
                    },
                )
                .await
                .map_err(|e| e.to_string())?;
            }
            replace_remote(sftp, &remote_temp, remote, control).await?;
        } else {
            tokio::fs::rename(&local_temp, local)
                .await
                .map_err(|e| e.to_string())?;
        }
        progress(total, total);
        Ok::<_, String>(())
    }
    .await;
    if let Err(error) = result {
        if !resume {
            if upload
                && remote_temp_attempted
                && sftp.try_exists(remote_temp.clone()).await.unwrap_or(true)
            {
                if let Err(cleanup) = sftp.remove_file(remote_temp.clone()).await {
                    return Err(format!(
                        "{error}；请检查远端临时文件 {remote_temp}（清理失败：{cleanup}）"
                    ));
                }
            } else if !upload {
                if let Err(cleanup) = tokio::fs::remove_file(&local_temp).await {
                    if cleanup.kind() != std::io::ErrorKind::NotFound {
                        return Err(format!(
                            "{error}；临时文件 {} 未清理：{cleanup}",
                            local_temp.display()
                        ));
                    }
                }
            }
        }
        return Err(error);
    }
    Ok(())
}
pub async fn copy_stream(
    source: &mut (impl tokio::io::AsyncRead + Unpin + ?Sized),
    target: &mut (impl tokio::io::AsyncWrite + Unpin + ?Sized),
    total: u64,
    control: &mut crate::transfers::Control,
    progress: &mut impl FnMut(u64, u64),
) -> Result<()> {
    copy_stream_from(source, target, 0, total, control, progress).await
}

pub async fn copy_stream_from(
    source: &mut (impl tokio::io::AsyncRead + Unpin + ?Sized),
    target: &mut (impl tokio::io::AsyncWrite + Unpin + ?Sized),
    initial_done: u64,
    total: u64,
    control: &mut crate::transfers::Control,
    progress: &mut impl FnMut(u64, u64),
) -> Result<()> {
    let mut buffer = vec![0u8; 256 * 1024];
    let mut done = initial_done;
    let mut last = std::time::Instant::now();
    progress(done, total);
    loop {
        control.check()?;
        let n = tokio::select! {_=control.cancelled()=>return Err("传输已取消".into()),v=tokio::time::timeout(std::time::Duration::from_secs(30),source.read(&mut buffer))=>v.map_err(|_|"读取停滞超过 30 秒")?.map_err(|e|e.to_string())?};
        if n == 0 {
            break;
        }
        if total > 0 && done + n as u64 > total {
            return Err(format!("传输字节数不一致：预期 {total}，已收到至少 {}，未替换目标", done + n as u64));
        }
        tokio::select! {_=control.cancelled()=>return Err("传输已取消".into()),v=tokio::time::timeout(std::time::Duration::from_secs(30),target.write_all(&buffer[..n]))=>v.map_err(|_|"写入停滞超过 30 秒")?.map_err(|e|e.to_string())?};
        done += n as u64;
        if done == n as u64
            || done == total
            || last.elapsed() >= std::time::Duration::from_millis(100)
        {
            progress(done, total);
            last = std::time::Instant::now();
        }
    }
    if total > 0 && done != total {
        return Err(format!(
            "传输字节数不一致：预期 {total}，收到 {done}，未替换目标"
        ));
    }
    Ok(())
}
pub async fn replace_remote(
    files: &russh_sftp::client::SftpSession,
    temp: &str,
    path: &str,
    control: &crate::transfers::Control,
) -> Result<()> {
    control.check()?;
    let exists = files.try_exists(path).await.map_err(|e| e.to_string())?;
    control.check()?;
    // Once replacement starts, finish it or restore the backup before returning.
    if !exists {
        return files.rename(temp, path).await.map_err(|e| e.to_string());
    }
    if files
        .posix_rename(temp, path)
        .await
        .map_err(|e| e.to_string())?
    {
        return Ok(());
    }
    let backup = format!("{path}.allterm-{}.bak", uuid::Uuid::new_v4());
    files
        .rename(path, backup.clone())
        .await
        .map_err(|e| e.to_string())?;
    if let Err(error) = files.rename(temp, path).await {
        let restored = files.rename(backup.clone(), path).await;
        return Err(format!(
            "替换失败：{error}；原文件恢复：{restored:?}；恢复用备份：{backup}"
        ));
    }
    files
        .remove_file(backup.clone())
        .await
        .map_err(|e| format!("文件已保存，但备份未清理：{backup}（{e}）"))?;
    Ok(())
}
const TEXT_LIMIT: usize = 2 * 1024 * 1024;
pub(crate) fn hash(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(Sha256::digest(bytes))
    }
}
async fn read_limited(files: &russh_sftp::client::SftpSession, path: &str) -> Result<Vec<u8>> {
    let mut file = files.open(path).await.map_err(|e| e.to_string())?;
    if file
        .metadata()
        .await
        .map_err(|e| e.to_string())?
        .size
        .unwrap_or(0)
        > TEXT_LIMIT as u64
    {
        return Err("文本编辑只支持 2 MB 以内文件".into());
    }
    let mut bytes = Vec::new();
    (&mut file)
        .take(TEXT_LIMIT as u64 + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|e| e.to_string())?;
    if bytes.len() > TEXT_LIMIT {
        return Err("文件超过 2 MB 编辑限制".into());
    }
    Ok(bytes)
}
pub async fn read_text(sessions: &Sessions, id: &str, path: &str) -> Result<Value> {
    let entry = sessions.get(id)?;
    let bytes = if let Some(ftp) = entry.ftp.get() {
        ftp.read_text(path).await?
    } else {
        read_limited(entry.sftp().await?, path).await?
    };
    let digest = hash(&bytes);
    let text =
        String::from_utf8(bytes).map_err(|_| "仅支持 UTF-8 文本，文件可能为二进制或其他编码")?;
    if text.contains('\0') {
        return Err("不支持编辑二进制文件".into());
    }
    Ok(json!({"text":text,"hash":digest}))
}
pub async fn save_text(
    sessions: &Sessions,
    id: &str,
    path: &str,
    text: &str,
    expected: &str,
) -> Result<Value> {
    if text.len() > TEXT_LIMIT || text.contains('\0') {
        return Err("文本内容无效或超过 2 MB".into());
    }
    let entry = sessions.get(id)?;
    if let Some(ftp) = entry.ftp.get() {
        return ftp.save_text(path, text, expected).await;
    }
    let files = entry.sftp().await?;
    if hash(&read_limited(files, path).await?) != expected {
        return Err("远端文件已被其他程序修改，请重新打开后再编辑".into());
    }
    let original = files.metadata(path).await.map_err(|e| e.to_string())?;
    let token = uuid::Uuid::new_v4();
    let temp = format!("{path}.allterm-{token}.tmp");
    let backup = format!("{path}.allterm-{token}.bak");
    let result = async {
        let mut file = files
            .create(temp.clone())
            .await
            .map_err(|e| e.to_string())?;
        file.write_all(text.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
        file.shutdown().await.map_err(|e| e.to_string())?;
        drop(file);
        if original.permissions.is_some() {
            files
                .set_metadata(
                    temp.clone(),
                    russh_sftp::protocol::FileAttributes {
                        permissions: original.permissions,
                        ..Default::default()
                    },
                )
                .await
                .map_err(|e| e.to_string())?;
        }
        if hash(&read_limited(files, path).await?) != expected {
            return Err("保存期间远端文件发生变化，已阻止覆盖".into());
        }
        if !files
            .posix_rename(temp.clone(), path)
            .await
            .map_err(|e| e.to_string())?
        {
            files
                .rename(path, backup.clone())
                .await
                .map_err(|e| e.to_string())?;
            if let Err(e) = files.rename(temp.clone(), path).await {
                let restored = files.rename(backup.clone(), path).await;
                return Err(format!(
                    "保存失败：{e}；原文件恢复：{restored:?}；备份路径：{backup}"
                ));
            }
            if let Err(e) = files.remove_file(backup.clone()).await {
                return Err(format!("内容已保存，但原文件备份未清除：{backup}（{e}）"));
            }
        }
        Ok::<_, String>(json!({"hash":hash(text.as_bytes())}))
    }
    .await;
    if result.is_err() {
        let _ = files.remove_file(temp).await;
    }
    result
}
fn valid_name(name: &str) -> Result<()> {
    if name.is_empty() || [".", ".."].contains(&name) || name.contains(['/', '\\', '\0']) {
        return Err("名称不能为空，也不能包含路径分隔符".into());
    }
    Ok(())
}
pub async fn action(
    sessions: &Sessions,
    id: &str,
    path: &str,
    kind: &str,
    name: &str,
    directory: bool,
) -> Result<Value> {
    let entry = sessions.get(id)?;
    let files = crate::remote::Remote(&entry);
    match kind {
        "mkdir" => {
            valid_name(name)?;
            files
                .create_dir(format!("{}/{name}", path.trim_end_matches('/')))
                .await
                .map_err(|e| e.to_string())?;
        }
        "rename" => {
            valid_name(name)?;
            let parent = path.rsplit_once('/').map(|v| v.0).unwrap_or(".");
            let target = format!("{parent}/{name}");
            if files
                .try_exists(target.clone())
                .await
                .map_err(|e| e.to_string())?
            {
                return Err("目标名称已存在，未覆盖".into());
            }
            files
                .rename(path, target)
                .await
                .map_err(|e| e.to_string())?;
        }
        "remove" => {
            if ["/", ".", "..", ""].contains(&path) {
                return Err("不能删除根目录或上级目录".into());
            }
            if directory {
                files.remove_dir(path).await.map_err(|e| e.to_string())?;
            } else {
                files.remove_file(path).await.map_err(|e| e.to_string())?;
            }
        }
        _ => return Err("未知的文件操作".into()),
    }
    Ok(json!({"ok":true}))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn oversized_stream_is_rejected_before_writing_or_waiting_for_eof() {
        let (cancel, cancel_rx) = tokio::sync::watch::channel(false);
        let (session, session_rx) = tokio::sync::watch::channel(false);
        let mut control = crate::transfers::Control { cancel: cancel_rx, session: session_rx };
        let (mut sender, mut source) = tokio::io::duplex(64);
        sender.write_all(b"oversize").await.unwrap();
        let mut target = Vec::new();
        let result = tokio::time::timeout(std::time::Duration::from_millis(250),
            copy_stream(&mut source, &mut target, 3, &mut control, &mut |_, _| {}))
            .await.expect("must reject excess data before the source closes");
        assert!(result.is_err());
        assert!(target.is_empty(), "the offending block must not be written");
        drop((sender, cancel, session));
    }
    #[tokio::test]
    async fn exact_and_unknown_size_streams_still_copy_all_data() {
        for total in [0, 8] {
            let (cancel, cancel_rx) = tokio::sync::watch::channel(false);
            let (session, session_rx) = tokio::sync::watch::channel(false);
            let mut control = crate::transfers::Control { cancel: cancel_rx, session: session_rx };
            let mut source = &b"contents"[..];
            let mut target = Vec::new();
            copy_stream(&mut source, &mut target, total, &mut control, &mut |_, _| {}).await.unwrap();
            assert_eq!(target, b"contents");
            drop((cancel, session));
        }
    }
    #[tokio::test]
    async fn copy_stream_from_resumes_from_initial_offset() {
        let (cancel, cancel_rx) = tokio::sync::watch::channel(false);
        let (session, session_rx) = tokio::sync::watch::channel(false);
        let mut control = crate::transfers::Control { cancel: cancel_rx, session: session_rx };
        let mut source = &b"world!"[..];
        let mut target = b"hello ".to_vec();
        copy_stream_from(&mut source, &mut target, 6, 12, &mut control, &mut |_, _| {}).await.unwrap();
        assert_eq!(target, b"hello world!");
        drop((cancel, session));
    }
}
