use crate::store::{Profile, Protocol, Result};
use std::{
    net::IpAddr,
    path::PathBuf,
    process::{Command, Stdio},
};

pub fn target(profile: &Profile) -> Result<String> {
    if !matches!(profile.protocol, Protocol::Rdp | Protocol::Vnc) || profile.port == 0 {
        return Err("不是有效的桌面连接".into());
    }
    let separator = if profile.protocol == Protocol::Vnc {
        "::"
    } else {
        ":"
    };
    let host = profile.host.as_str();
    let bare = host
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(host);
    if let Ok(ip) = bare.parse::<IpAddr>() {
        return Ok(match ip {
            IpAddr::V4(ip) => format!("{ip}{separator}{}", profile.port),
            IpAddr::V6(ip) => format!("[{ip}]{separator}{}", profile.port),
        });
    }
    if host.is_empty()
        || host.len() > 253
        || !host.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
        })
    {
        return Err("桌面主机必须是主机名、IPv4 或 IPv6 地址；端口请单独填写".into());
    }
    Ok(format!("{host}{separator}{}", profile.port))
}

#[cfg(windows)]
fn client_path() -> Result<PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    let mut buffer = vec![0u16; 32768];
    let len = unsafe {
        windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW(
            buffer.as_mut_ptr(),
            buffer.len() as u32,
        )
    } as usize;
    if len == 0 || len >= buffer.len() {
        return Err("无法定位 Windows 系统目录".into());
    }
    let path = PathBuf::from(std::ffi::OsString::from_wide(&buffer[..len])).join("mstsc.exe");
    if !path.is_file() {
        return Err("未找到 Windows 远程桌面客户端 mstsc.exe".into());
    }
    Ok(path)
}
#[cfg(not(windows))]
fn client_path() -> Result<PathBuf> {
    Err("当前 RDP 集成需要 Windows 远程桌面客户端".into())
}

pub fn validate_viewer_path(value: &str) -> Result<()> {
    if !value.is_empty() {
        let path = std::path::Path::new(value);
        if !path.is_absolute()
            || !path
                .extension()
                .is_some_and(|v| v.eq_ignore_ascii_case("exe"))
            || value.contains(['\0', '\r', '\n'])
        {
            return Err("请选择 TigerVNC 客户端 exe 文件的完整路径".into());
        }
    }
    Ok(())
}
fn command(profile: &Profile, viewer: &str) -> Result<Command> {
    let target = target(profile)?;
    let mut command = if profile.protocol == Protocol::Rdp {
        let mut command = Command::new(client_path()?);
        command.arg(format!("/v:{target}")).arg("/prompt");
        command
    } else {
        validate_viewer_path(viewer)?;
        if viewer.is_empty() || !std::path::Path::new(viewer).is_file() {
            return Err("请先选择本机 TigerVNC 客户端 exe 文件".into());
        }
        let mut command = Command::new(viewer);
        command
            .arg(target)
            .env_remove("VNC_USERNAME")
            .env_remove("VNC_PASSWORD");
        command
    };
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    Ok(command)
}
pub fn open(profile: &Profile, viewer: &str) -> Result<u32> {
    let mut child = command(profile, viewer)?
        .spawn()
        .map_err(|e| format!("启动外部桌面客户端失败：{e}"))?;
    let pid = child.id();
    // The external desktop belongs to the user and outlives the AllTerm window.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(pid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::Snapshot;
    fn profile(host: &str) -> Profile {
        serde_json::from_value(serde_json::json!({"id":"desktop","name":"RDP desktop","protocol":"rdp","host":host,"port":3389})).unwrap()
    }
    #[test]
    fn targets_profiles_and_snapshot() {
        for (host, expected) in [
            ("desktop.example.com", "desktop.example.com:3389"),
            ("192.0.2.5", "192.0.2.5:3389"),
            ("2001:db8::1", "[2001:db8::1]:3389"),
            ("[::1]", "[::1]:3389"),
        ] {
            let p = profile(host).validate().unwrap();
            assert_eq!(target(&p).unwrap(), expected);
            assert!(!p.protocol.password());
            let snapshot = Snapshot::new(vec![p.clone()]);
            assert_eq!(snapshot.version, 2);
            assert_eq!(snapshot.validate().unwrap(), vec![p]);
        }
        for host in [
            "/admin",
            "server /admin",
            "server:1234",
            "rdp://server",
            "server\nusername:s:admin",
            "server\" /f",
            "[server]",
            "-server",
            "server..com",
            "",
        ] {
            assert!(profile(host).validate().is_err(), "{host}");
        }
        let mut p = profile("localhost");
        p.username = "admin".into();
        assert!(p.validate().is_err());
        let mut p = profile("localhost");
        p.jump_id = "jump".into();
        assert!(p.validate().is_err());
        let mut p = profile("localhost");
        p.key_path = "key".into();
        assert!(p.validate().is_err());
        let mut snapshot = Snapshot::new(vec![profile("localhost")]);
        snapshot.version = 1;
        assert!(snapshot.validate().is_err());
    }
    #[tokio::test]
    async fn desktop_cannot_fall_back_to_ssh_session() {
        let dir = tempfile::tempdir().unwrap();
        let store = std::sync::Arc::new(
            crate::store::Store::load(dir.path().join("connections.json")).unwrap(),
        );
        let sessions = std::sync::Arc::new(crate::sessions::Sessions::default());
        let sink: crate::sessions::Sink =
            std::sync::Arc::new(|_| panic!("RDP must not emit terminal events"));
        for protocol in [Protocol::Rdp, Protocol::Vnc] {
            let mut desktop = profile("localhost");
            desktop.protocol = protocol;
            let error = sessions
                .open(
                    "desktop".into(),
                    Some(desktop),
                    String::new(),
                    String::new(),
                    store.clone(),
                    sink.clone(),
                )
                .await
                .unwrap_err();
            assert!(error.contains("外部客户端"));
            assert!(sessions.0.lock().unwrap().is_empty());
        }
    }
    #[test]
    fn vnc_target_snapshot_and_local_viewer() {
        let mut p = profile("localhost");
        p.protocol = Protocol::Vnc;
        p.port = 5901;
        let p = p.validate().unwrap();
        assert_eq!(target(&p).unwrap(), "localhost::5901");
        assert_eq!(
            Snapshot::new(vec![p.clone()]).validate().unwrap(),
            vec![p.clone()]
        );
        assert!(!p.protocol.password());
        assert!(command(&p, "").is_err());
        let dir = tempfile::tempdir().unwrap();
        let viewer = dir.path().join("TigerVNC test.exe");
        std::fs::write(&viewer, b"test-only command inspection").unwrap();
        let command = command(&p, viewer.to_str().unwrap()).unwrap();
        assert_eq!(
            command.get_args().collect::<Vec<_>>(),
            vec!["localhost::5901"]
        );
        assert!(command
            .get_envs()
            .any(|(key, value)| key == "VNC_PASSWORD" && value.is_none()));
        let mut p = p;
        p.host = "::1".into();
        assert_eq!(target(&p).unwrap(), "[::1]::5901");
        for invalid in [
            "vncviewer.exe",
            "-PasswordFile=secret",
            "https://viewer.exe",
        ] {
            assert!(validate_viewer_path(invalid).is_err());
        }
        let prefs = crate::store::Preferences {
            vnc_viewer_path: viewer.to_string_lossy().into(),
            ..Default::default()
        };
        let store = crate::store::Store::load(dir.path().join("connections.json")).unwrap();
        store
            .update(|c| {
                c.preferences = prefs;
                Ok(())
            })
            .unwrap();
        store.restore(vec![p]).unwrap();
        assert_eq!(
            store.read().preferences.vnc_viewer_path,
            viewer.to_string_lossy()
        );
        assert!(
            !serde_json::to_string(&Snapshot::new(store.read().profiles))
                .unwrap()
                .contains("TigerVNC test.exe")
        );
    }
    #[cfg(windows)]
    #[test]
    fn command_uses_system_client_and_separate_arguments() {
        let mut p = profile("localhost");
        p.port = 3390;
        let cmd = command(&p, "").unwrap();
        assert!(std::path::Path::new(cmd.get_program()).is_absolute());
        assert_eq!(
            std::path::Path::new(cmd.get_program()).file_name().unwrap(),
            "mstsc.exe"
        );
        assert_eq!(
            cmd.get_args().collect::<Vec<_>>(),
            vec!["/v:localhost:3390", "/prompt"]
        );
    }
}
