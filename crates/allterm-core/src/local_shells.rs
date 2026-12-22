use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LocalShellSpec {
    pub id: String,
    pub name: String,
    pub executable: String,
    pub args: Vec<String>,
    pub os_icon: String,
}

impl LocalShellSpec {
    pub fn apply_profile_flag(&self, load_profile: bool) -> Vec<String> {
        let mut out = self.args.clone();
        if cfg!(windows)
            && (self.id == "pwsh" || self.id == "powershell")
            && !load_profile
            && !out.iter().any(|a| a.eq_ignore_ascii_case("-NoProfile"))
        {
            out.push("-NoProfile".into());
        }
        out
    }
}

fn find_in_path(exe_name: &str) -> Option<PathBuf> {
    let path_var = std::env::var_os("PATH")?;
    for dir in std::env::split_paths(&path_var) {
        let candidate = dir.join(exe_name);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

fn first_existing(candidates: Vec<PathBuf>) -> Option<PathBuf> {
    candidates.into_iter().find(|p| p.is_file())
}

#[cfg(windows)]
fn detect_wsl_icon(distro: &str) -> &'static str {
    let d = distro.to_ascii_lowercase();
    if d.contains("ubuntu") {
        "ubuntu"
    } else if d.contains("debian") {
        "debian"
    } else if d.contains("arch") {
        "arch"
    } else if d.contains("alpine") {
        "alpine"
    } else if d.contains("fedora") {
        "fedora"
    } else if d.contains("centos") || d.contains("rocky") || d.contains("alma") {
        "centos"
    } else {
        "linux"
    }
}

#[cfg(windows)]
fn decode_wsl_output(bytes: &[u8]) -> Vec<String> {
    // wsl.exe -l -q usually outputs UTF-16LE on Windows, occasionally UTF-8.
    let text = if bytes.len() >= 2 && bytes[1] == 0 {
        let u16s: Vec<u16> = bytes
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16_lossy(&u16s)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    };
    text.replace('\0', "")
        .replace('\u{feff}', "")
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

#[cfg(windows)]
fn detect_wsl_distros(wsl_exe: &Path) -> Vec<LocalShellSpec> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let Ok(output) = std::process::Command::new(wsl_exe)
        .args(["-l", "-q"])
        .creation_flags(CREATE_NO_WINDOW)
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let wsl_str = wsl_exe.to_string_lossy().into_owned();
    decode_wsl_output(&output.stdout)
        .into_iter()
        .map(|distro| LocalShellSpec {
            id: format!("wsl:{distro}"),
            name: format!("WSL · {distro}"),
            executable: wsl_str.clone(),
            args: vec!["-d".into(), distro.clone()],
            os_icon: detect_wsl_icon(&distro).into(),
        })
        .collect()
}

/// Dynamically detect all available local shells on the current machine.
pub fn detect_local_shells() -> Vec<LocalShellSpec> {
    let mut shells = Vec::new();

    #[cfg(windows)]
    {
        let sysroot = std::env::var_os("SystemRoot")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows"));
        let userprofile = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_default();

        // 1. PowerShell 7 (pwsh)
        let pwsh = find_in_path("pwsh.exe").or_else(|| {
            first_existing(vec![
                PathBuf::from(r"C:\Program Files\PowerShell\7\pwsh.exe"),
                userprofile.join(r"scoop\shims\pwsh.exe"),
                userprofile.join(r"scoop\apps\pwsh\current\pwsh.exe"),
            ])
        });
        if let Some(exe) = pwsh {
            shells.push(LocalShellSpec {
                id: "pwsh".into(),
                name: "PowerShell 7".into(),
                executable: exe.to_string_lossy().into_owned(),
                args: vec!["-NoLogo".into()],
                os_icon: "windows".into(),
            });
        }

        // 2. Windows PowerShell 5.1
        let winps = first_existing(vec![
            sysroot.join(r"System32\WindowsPowerShell\v1.0\powershell.exe"),
        ])
        .or_else(|| find_in_path("powershell.exe"));
        if let Some(exe) = winps {
            shells.push(LocalShellSpec {
                id: "powershell".into(),
                name: "Windows PowerShell".into(),
                executable: exe.to_string_lossy().into_owned(),
                args: vec!["-NoLogo".into()],
                os_icon: "windows".into(),
            });
        }

        // 3. Command Prompt (cmd.exe)
        let cmd = std::env::var_os("ComSpec")
            .map(PathBuf::from)
            .filter(|p| p.is_file())
            .or_else(|| first_existing(vec![sysroot.join(r"System32\cmd.exe")]))
            .or_else(|| find_in_path("cmd.exe"));
        if let Some(exe) = cmd {
            shells.push(LocalShellSpec {
                id: "cmd".into(),
                name: "Command Prompt".into(),
                executable: exe.to_string_lossy().into_owned(),
                args: Vec::new(),
                os_icon: "windows".into(),
            });
        }

        // 4. Git Bash
        let git_bash = first_existing(vec![
            PathBuf::from(r"C:\Program Files\Git\bin\bash.exe"),
            PathBuf::from(r"C:\Program Files\Git\usr\bin\bash.exe"),
            userprofile.join(r"scoop\apps\git\current\bin\bash.exe"),
        ]);
        if let Some(exe) = git_bash {
            shells.push(LocalShellSpec {
                id: "git-bash".into(),
                name: "Git Bash".into(),
                executable: exe.to_string_lossy().into_owned(),
                args: vec!["--login".into(), "-i".into()],
                os_icon: "linux".into(),
            });
        }

        // 5. Nushell
        if let Some(exe) = find_in_path("nu.exe") {
            shells.push(LocalShellSpec {
                id: "nu".into(),
                name: "Nushell".into(),
                executable: exe.to_string_lossy().into_owned(),
                args: Vec::new(),
                os_icon: "linux".into(),
            });
        }

        // 6. WSL distributions
        let wsl_exe = sysroot.join(r"System32\wsl.exe");
        if wsl_exe.is_file() {
            shells.extend(detect_wsl_distros(&wsl_exe));
        }
    }

    #[cfg(not(windows))]
    {
        let candidates = [
            ("zsh", "Zsh", "/bin/zsh"),
            ("bash", "Bash", "/bin/bash"),
            ("fish", "Fish", "/usr/bin/fish"),
            ("sh", "POSIX sh", "/bin/sh"),
        ];
        for (id, name, path) in candidates {
            if Path::new(path).is_file() {
                shells.push(LocalShellSpec {
                    id: id.into(),
                    name: name.into(),
                    executable: path.into(),
                    args: Vec::new(),
                    os_icon: if cfg!(target_os = "macos") {
                        "macos".into()
                    } else {
                        "linux".into()
                    },
                });
            }
        }
    }

    shells
}

/// Resolve a shell by its ID, falling back cleanly to the first detected available shell.
pub fn resolve_shell_by_id(id: &str) -> LocalShellSpec {
    let available = detect_local_shells();
    if let Some(found) = available.iter().find(|s| s.id == id) {
        return found.clone();
    }
    available.into_iter().next().unwrap_or_else(|| LocalShellSpec {
        id: if cfg!(windows) { "cmd".into() } else { "sh".into() },
        name: if cfg!(windows) {
            "Command Prompt".into()
        } else {
            "POSIX sh".into()
        },
        executable: if cfg!(windows) {
            "cmd.exe".into()
        } else {
            "/bin/sh".into()
        },
        args: Vec::new(),
        os_icon: if cfg!(windows) {
            "windows".into()
        } else {
            "linux".into()
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects_at_least_one_valid_local_shell() {
        let shells = detect_local_shells();
        assert!(!shells.is_empty(), "expected at least one local shell");
        for s in &shells {
            assert!(!s.id.is_empty());
            assert!(
                Path::new(&s.executable).is_file(),
                "detected shell executable should exist: {}",
                s.executable
            );
        }
    }

    #[test]
    fn resolve_shell_falls_back_gracefully() {
        let resolved = resolve_shell_by_id("definitely-missing-shell-id");
        assert!(!resolved.executable.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn decodes_utf16le_wsl_output() {
        let raw: Vec<u8> = "Ubuntu-22.04\r\nDebian\r\n"
            .encode_utf16()
            .flat_map(|u| u.to_le_bytes())
            .collect();
        assert_eq!(decode_wsl_output(&raw), vec!["Ubuntu-22.04", "Debian"]);
    }
}
