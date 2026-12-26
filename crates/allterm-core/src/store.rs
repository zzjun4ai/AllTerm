use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
};

pub type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
pub enum Protocol {
    #[default]
    Ssh,
    Telnet,
    Serial,
    Ftp,
    Ftps,
    #[serde(rename = "ftps_implicit")]
    FtpsImplicit,
    Rdp,
    Vnc,
}
impl Protocol {
    pub fn password(self) -> bool {
        matches!(self, Self::Ssh | Self::Ftp | Self::Ftps | Self::FtpsImplicit)
    }
    pub fn ftp(self) -> bool {
        matches!(self, Self::Ftp | Self::Ftps | Self::FtpsImplicit)
    }
    pub fn ftps_tls(self) -> bool {
        matches!(self, Self::Ftps | Self::FtpsImplicit)
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub port: u16,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub protocol: Protocol,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serial: Option<crate::serial::Settings>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub ca_path: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub keyboard_interactive: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub ssh_agent: bool,
    #[serde(default = "default_group")]
    pub group: String,
    #[serde(default)]
    pub key_path: String,
    #[serde(default)]
    pub jump_id: String,
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_connect: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub os_icon: String,
}
fn is_false(value: &bool) -> bool { !*value }
fn default_group() -> String {
    "默认分组".into()
}
impl Profile {
    pub fn validate(mut self) -> Result<Self> {
        self.name = self.name.trim().into();
        self.host = self.host.trim().into();
        self.username = self.username.trim().into();
        if self.id.is_empty()
            || self.id.len() > 128
            || ["__proto__", "constructor", "prototype"].contains(&self.id.as_str())
        {
            return Err("连接 ID 无效".into());
        }
        if self.name.is_empty() {
            return Err("连接名称不能为空".into());
        }
        if self.ssh_agent && (self.protocol != Protocol::Ssh || self.keyboard_interactive || !self.key_path.is_empty()) {
            return Err("系统 SSH Agent 仅用于 SSH，不能同时指定私钥或显式交互认证".into());
        }
        if self.keyboard_interactive && (self.protocol != Protocol::Ssh || !self.key_path.is_empty()) {
            return Err("交互认证仅用于 SSH，不能同时指定私钥；密钥后的第二因素会自动处理".into());
        }
        if self.protocol == Protocol::Serial {
            self.serial = Some(self.serial.take().ok_or("缺少串口配置")?.validate()?);
            if !self.host.is_empty()
                || self.port != 0
                || !self.username.is_empty()
                || !self.key_path.is_empty()
                || !self.jump_id.is_empty()
            {
                return Err("串口连接不能设置网络地址或 SSH 凭据".into());
            }
        } else {
            if (self.protocol.password() && self.username.is_empty())
                || self.host.is_empty()
                || self.host.chars().any(char::is_whitespace)
                || self.host.contains('\0')
                || self.port == 0
            {
                return Err("连接主机、用户名或端口无效".into());
            }
            if self.serial.is_some() {
                return Err("网络连接不能携带串口配置".into());
            }
            if self.protocol == Protocol::Telnet
                && (!self.key_path.is_empty()
                    || !self.jump_id.is_empty()
                    || !self.username.is_empty())
            {
                return Err("Telnet 登录在终端中完成，不能设置 SSH 用户名、私钥或跳板".into());
            }
        }
        if matches!(self.protocol,Protocol::Rdp | Protocol::Vnc) {
            if !self.username.is_empty() || !self.key_path.is_empty() || !self.jump_id.is_empty() {
                return Err("桌面凭据由外部客户端处理，不能设置 SSH 用户名、私钥或跳板".into());
            }
            crate::desktop::target(&self)?;
        }
        if self.protocol.ftp()
            && (!self.key_path.is_empty()
                || !self.jump_id.is_empty()
                || self.username.contains(['\r', '\n', '\0']))
        {
            return Err("FTP 连接不能设置 SSH 私钥或跳板，用户名不能含换行".into());
        }
        if !self.protocol.ftps_tls() && !self.ca_path.is_empty() {
            return Err("只有 FTPS 连接可以设置 CA 证书".into());
        }
        if self.jump_id == self.id {
            return Err("不能将连接自身设为跳板机".into());
        }
        if self.group.is_empty() {
            self.group = default_group()
        }
        Ok(self)
    }
    pub fn host_key_name(&self) -> String {
        if self.jump_id.is_empty() {
            format!("{}:{}", self.host, self.port)
        } else {
            format!("{}:{}@{}", self.host, self.port, self.jump_id)
        }
    }
    pub fn same_target(&self, other: &Self) -> bool {
        self.ssh_agent == other.ssh_agent
            && self.keyboard_interactive == other.keyboard_interactive
            && self.protocol == other.protocol
            && self.serial == other.serial
            && self.ca_path == other.ca_path
            && self.host == other.host
            && self.port == other.port
            && self.username == other.username
            && self.key_path == other.key_path
            && self.jump_id == other.jump_id
    }
}
pub fn connection_chain(profile: &Profile, profiles: &[Profile]) -> Result<Vec<Profile>> {
    let mut chain = vec![profile.clone()];
    let mut visited = std::collections::HashSet::from([profile.id.clone()]);
    while !chain.last().unwrap().jump_id.is_empty() {
        if chain.len() >= 8 {
            return Err("跳板链最多支持八层连接".into());
        }
        let id = &chain.last().unwrap().jump_id;
        if !visited.insert(id.clone()) {
            return Err("跳板机配置存在循环".into());
        }
        let p = profiles
            .iter()
            .find(|p| &p.id == id)
            .ok_or("跳板机连接配置不存在")?;
        if p.protocol != Protocol::Ssh {
            return Err("跳板机必须是 SSH 连接".into());
        }
        chain.push(p.clone());
    }
    chain.reverse();
    Ok(chain)
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncProvider {
    #[default]
    Webdav,
    S3,
    GithubGist,
    GithubRepo,
}
impl SyncProvider {
    pub fn short_label(self) -> &'static str {
        match self {
            Self::Webdav => "WebDAV",
            Self::S3 => "S3",
            Self::GithubGist => "Gist",
            Self::GithubRepo => "GitHub",
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct S3Settings {
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub object_key: String,
    pub access_key_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub secret_access_key: Option<String>,
    pub path_style: bool,
}
impl Default for S3Settings {
    fn default() -> Self {
        Self {
            endpoint: String::new(),
            region: "auto".into(),
            bucket: String::new(),
            object_key: "AllTerm/allterm-config.json".into(),
            access_key_id: String::new(),
            secret_access_key: None,
            path_style: true,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GithubSyncSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token: Option<String>,
    pub gist_id: String,
    pub repo: String,
    pub branch: String,
    pub file_path: String,
    pub api_base: String,
}
impl Default for GithubSyncSettings {
    fn default() -> Self {
        Self {
            token: None,
            gist_id: String::new(),
            repo: String::new(),
            branch: "main".into(),
            file_path: "allterm-config.json".into(),
            api_base: "https://api.github.com".into(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncSettings {
    pub provider: SyncProvider,
    pub auto_upload: bool,
    pub debounce_secs: u64,
    pub interval_mins: u64,
    pub conflict_policy: String,
    pub s3: S3Settings,
    pub github: GithubSyncSettings,
}
impl Default for SyncSettings {
    fn default() -> Self {
        Self {
            provider: SyncProvider::Webdav,
            auto_upload: false,
            debounce_secs: 3,
            interval_mins: 15,
            conflict_policy: "keep_both".into(),
            s3: S3Settings::default(),
            github: GithubSyncSettings::default(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DavSettings {
    pub url: String,
    pub username: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password: Option<String>,
    pub auto_upload: bool,
    pub debounce_secs: u64,
    pub interval_mins: u64,
    pub sync_on_startup: bool,
    pub sync_on_exit: bool,
    pub conflict_policy: String,
}
impl Default for DavSettings {
    fn default() -> Self {
        Self {
            url: String::new(),
            username: String::new(),
            password: None,
            auto_upload: false,
            debounce_secs: 3,
            interval_mins: 15,
            sync_on_startup: false,
            sync_on_exit: true,
            conflict_policy: "keep_both".into(),
        }
    }
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Preferences {
    pub shell: String,
    pub load_profile: bool,
    pub scrollback: u32,
    pub vnc_viewer_path: String,
    pub ui_theme: String,
    pub accent_color: String,
    pub ui_density: String,
    pub ui_language: String,
    pub ui_font_size: u8,
    pub file_font_size: u8,
    pub terminal_font_size: u8,
    pub terminal_font_family: String,
    pub terminal_cursor_style: String,
    pub copy_on_select: bool,
    pub right_click_paste: bool,
    pub notify_on_disconnect: bool,
    pub show_local_shells_group: bool,
    pub light_bg_image: String,
    pub light_bg_opacity: u8,
    pub dark_bg_image: String,
    pub dark_bg_opacity: u8,
    pub sidebar_width: u16,
    pub sidebar_collapsed: bool,
    pub single_click_connect: bool,
    pub show_rail_labels: bool,
    pub aux_panel_position: String,
    pub transfer_concurrency: u8,
    pub sftp_conflict_policy: String,
    pub sftp_default_local_dir: String,
    pub sftp_double_click_action: String,
    pub sftp_show_hidden: bool,
    pub sftp_show_queue: bool,
    pub sftp_bookmarks: Vec<String>,
    pub local_bookmarks: Vec<String>,
    pub remote_bookmarks: HashMap<String, Vec<String>>,
    pub keyword_highlight_enabled: bool,
    pub disabled_highlight_rules: Vec<String>,
    pub confirm_close_active: bool,
    pub app_lock_mins: u16,
    pub proxy_url: String,
    pub ssh_keepalive_secs: u16,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            shell: "powershell".into(),
            load_profile: false,
            scrollback: 3000,
            vnc_viewer_path: String::new(),
            ui_theme: "dark".into(),
            accent_color: "mint".into(),
            ui_density: "standard".into(),
            ui_language: "zh".into(),
            ui_font_size: 13,
            file_font_size: 13,
            terminal_font_size: 14,
            terminal_font_family: "Consolas".into(),
            terminal_cursor_style: "bar".into(),
            copy_on_select: false,
            right_click_paste: false,
            notify_on_disconnect: true,
            show_local_shells_group: true,
            light_bg_image: String::new(),
            light_bg_opacity: 15,
            dark_bg_image: String::new(),
            dark_bg_opacity: 15,
            sidebar_width: 260,
            sidebar_collapsed: false,
            single_click_connect: false,
            show_rail_labels: false,
            aux_panel_position: "right".into(),
            transfer_concurrency: 4,
            sftp_conflict_policy: "overwrite".into(),
            sftp_default_local_dir: String::new(),
            sftp_double_click_action: "transfer".into(),
            sftp_show_hidden: true,
            sftp_show_queue: true,
            sftp_bookmarks: vec!["/".into(), ".".into()],
            local_bookmarks: Vec::new(),
            remote_bookmarks: HashMap::new(),
            keyword_highlight_enabled: true,
            disabled_highlight_rules: Vec::new(),
            confirm_close_active: true,
            app_lock_mins: 0,
            proxy_url: String::new(),
            ssh_keepalive_secs: 30,
        }
    }
}
impl Preferences {
    pub fn validate(self) -> Result<Self> {
        crate::desktop::validate_viewer_path(&self.vnc_viewer_path)?;
        if self.shell.trim().is_empty() || self.scrollback < 100 || self.scrollback > 50000 {
            return Err("终端设置无效".into());
        }
        if !["bar", "block", "underline"].contains(&self.terminal_cursor_style.as_str()) {
            return Err("终端光标样式设置无效".into());
        }
        if !["overwrite", "skip", "ask"].contains(&self.sftp_conflict_policy.as_str()) {
            return Err("SFTP 冲突策略无效".into());
        }
        if !["transfer", "edit"].contains(&self.sftp_double_click_action.as_str()) {
            return Err("SFTP 双击行为无效".into());
        }
        if !["dark", "midnight", "slate", "flat-dark", "light"].contains(&self.ui_theme.as_str()) {
            return Err("界面主题设置无效".into());
        }
        if !["mint", "blue", "amber", "violet"].contains(&self.accent_color.as_str()) {
            return Err("强调色设置无效".into());
        }
        if !["standard", "compact"].contains(&self.ui_density.as_str()) {
            return Err("界面密度设置无效".into());
        }
        if !["zh", "en"].contains(&self.ui_language.as_str()) {
            return Err("界面语言设置无效".into());
        }
        if !(11..=18).contains(&self.ui_font_size) {
            return Err("界面字号需在 11-18 px 之间".into());
        }
        if !(11..=20).contains(&self.file_font_size) {
            return Err("文件目录字号需在 11-20 px 之间".into());
        }
        if !(11..=24).contains(&self.terminal_font_size) {
            return Err("终端字号需在 11-24 px 之间".into());
        }
        if !(180..=420).contains(&self.sidebar_width) {
            return Err("侧栏宽度需在 180-420 px 之间".into());
        }
        if !["right", "bottom"].contains(&self.aux_panel_position.as_str()) {
            return Err("辅助面板位置设置无效".into());
        }
        if !(1..=8).contains(&self.transfer_concurrency) {
            return Err("并行传输线程数需在 1-8 之间".into());
        }
        Ok(self)
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub schema_version: u32,
    #[serde(skip)]
    pub restore_epoch: u64,
    #[serde(default)]
    pub profiles: Vec<Profile>,
    #[serde(default)]
    pub groups: Vec<String>,
    #[serde(default)]
    pub hosts: HashMap<String, String>,
    #[serde(default)]
    pub secrets: HashMap<String, String>,
    #[serde(default)]
    pub webdav: Option<DavSettings>,
    #[serde(default)]
    pub sync: SyncSettings,
    #[serde(default)]
    pub preferences: Preferences,
}
pub struct Store {
    pub path: PathBuf,
    pub config: Mutex<Config>,
}
impl Store {
    pub fn load(path: PathBuf) -> Result<Self> {
        std::fs::create_dir_all(path.parent().ok_or("无效的数据目录")?)
            .map_err(|e| e.to_string())?;
        let config = match std::fs::read(&path) {
            Ok(bytes) => {
                serde_json::from_slice(&bytes).map_err(|e| format!("连接库无法读取：{e}"))?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Config::default(),
            Err(e) => return Err(e.to_string()),
        };
        let store = Self {
            path,
            config: Mutex::new(config),
        };
        if store.path.exists() && store.inspect(|c| c.schema_version) < 2 {
            let backup = store.path.with_file_name("connections.before-tauri.json");
            if !backup.exists() {
                std::fs::copy(&store.path, backup).map_err(|e| e.to_string())?;
            }
        }
        Ok(store)
    }
    pub fn read(&self) -> Config {
        self.config.lock().unwrap().clone()
    }
    pub fn inspect<T>(&self, f: impl FnOnce(&Config) -> T) -> T {
        f(&self.config.lock().unwrap())
    }
    pub fn login_snapshot(&self, id: Option<&str>) -> Result<(Option<Profile>, Option<String>, u64)> {
        self.inspect(|c| {
            let profile = id.map(|id| c.profiles.iter().find(|p| p.id == id).cloned().ok_or_else(|| "连接不存在".to_string())).transpose()?;
            let secret = profile.as_ref()
                .filter(|p| p.protocol.password() && !p.keyboard_interactive && !p.ssh_agent)
                .and_then(|p| c.secrets.get(&p.id))
                .filter(|s| is_native_secret(s)).cloned();
            Ok((profile, secret, c.restore_epoch))
        })
    }
    pub fn update<T>(&self, f: impl FnOnce(&mut Config) -> Result<T>) -> Result<T> {
        let mut guard = self.config.lock().unwrap();
        let mut next = guard.clone();
        let value = f(&mut next)?;
        next.schema_version = 2;
        write_atomic(
            &self.path,
            &serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?,
        )?;
        *guard = next;
        Ok(value)
    }
    pub fn remember_password(&self, profile: &Profile, restore_epoch: u64, secret: String) -> Result<()> {
        self.update(|c| {
            if c.restore_epoch == restore_epoch
                && c.profiles.iter().any(|current| current.id == profile.id && current.same_target(profile))
            {
                c.secrets.insert(profile.id.clone(), secret);
            }
            Ok(())
        })
    }
    pub fn forget_host_key(&self, target: &str, fingerprint: &str) -> Result<()> {
        self.update(|c| {
            if c.hosts.get(target).map(String::as_str) != Some(fingerprint) {
                return Err("主机指纹记录已变化或被移除，请刷新后重试".into());
            }
            c.hosts.remove(target);
            Ok(())
        })
    }
    pub fn add_group(&self, name: &str) -> Result<()> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Err("分组名称不能为空".into());
        }
        if trimmed.len() > 64 {
            return Err("分组名称不能超过 64 个字符".into());
        }
        self.update(|c| {
            if c.groups.iter().any(|g| g == trimmed) {
                return Err("分组已存在".into());
            }
            c.groups.push(trimmed.to_string());
            Ok(())
        })
    }
    pub fn delete_group(&self, name: &str) -> Result<()> {
        let trimmed = name.trim();
        self.update(|c| {
            c.groups.retain(|g| g != trimmed);
            for p in &mut c.profiles {
                if p.group == trimmed {
                    p.group = default_group();
                }
            }
            Ok(())
        })
    }
    /// Move `dragged_id` to `target_group` and reposition it directly before `target_id`
    /// (or at the end of `target_group` when `target_id` is `None`).
    pub fn reorder_profile(
        &self,
        dragged_id: &str,
        target_id: Option<&str>,
        target_group: &str,
    ) -> Result<()> {
        if target_id == Some(dragged_id) {
            return Ok(());
        }
        let next_group = if target_group.trim().is_empty() {
            default_group()
        } else {
            target_group.trim().to_string()
        };
        self.update(|c| {
            let Some(pos) = c.profiles.iter().position(|p| p.id == dragged_id) else {
                return Err("未找到要移动的连接".into());
            };
            let mut moved = c.profiles.remove(pos);
            moved.group = next_group.clone();
            if !c.groups.iter().any(|g| g == &next_group) && next_group != default_group() {
                c.groups.push(next_group);
            }
            if let Some(tid) = target_id {
                if let Some(tpos) = c.profiles.iter().position(|p| p.id == tid) {
                    c.profiles.insert(tpos, moved);
                } else {
                    c.profiles.push(moved);
                }
            } else {
                c.profiles.push(moved);
            }
            Ok(())
        })
    }
    pub fn restore(&self, profiles: Vec<Profile>) -> Result<()> {
        self.restore_with_secrets(profiles, HashMap::new())
    }
    pub fn restore_with_secrets(
        &self,
        profiles: Vec<Profile>,
        plaintext_secrets: HashMap<String, String>,
    ) -> Result<()> {
        let mut guard = self.config.lock().unwrap();
        write_atomic(
            &self.path.with_file_name("connections.before-webdav.json"),
            &serde_json::to_vec_pretty(&*guard).map_err(|e| e.to_string())?,
        )?;
        let mut next = guard.clone();
        next.schema_version = 2;
        next.profiles = profiles;
        next.secrets.clear();
        for (id, pw) in plaintext_secrets {
            if !pw.is_empty() && next.profiles.iter().any(|p| p.id == id) {
                if let Ok(enc) = encrypt(&pw) {
                    next.secrets.insert(id, enc);
                }
            }
        }
        // Pending logins must not undo an explicit restore, even when targets are identical.
        next.restore_epoch = next.restore_epoch.wrapping_add(1);
        write_atomic(
            &self.path,
            &serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?,
        )?;
        *guard = next;
        Ok(())
    }
}
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let temp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
    let result = (|| {
        use std::io::Write;
        let mut file = std::fs::File::create(&temp).map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
        file.sync_all().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&temp, path).map_err(|e| e.to_string())
    })();
    if result.is_err() {
        let _ = std::fs::remove_file(temp);
    }
    result
}
pub fn is_native_secret(value: &str) -> bool {
    value.starts_with("dpapi:")
}
#[cfg(windows)]
fn crypt(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
        },
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: std::ptr::null_mut(),
    };
    let ok = unsafe {
        if encrypt {
            CryptProtectData(
                &input,
                std::ptr::null(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                std::ptr::null_mut(),
                std::ptr::null(),
                std::ptr::null_mut(),
                std::ptr::null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 {
        return Err(format!(
            "Windows 凭据加解密失败：{}",
            std::io::Error::last_os_error()
        ));
    }
    let result =
        unsafe { std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec() };
    unsafe {
        LocalFree(output.pbData as *mut _);
    }
    Ok(result)
}
#[cfg(not(windows))]
fn crypt(_bytes: &[u8], _encrypt: bool) -> Result<Vec<u8>> {
    Err("当前系统尚未接入凭据存储".into())
}
pub fn encrypt(value: &str) -> Result<String> {
    Ok(format!(
        "dpapi:{}",
        STANDARD.encode(crypt(value.as_bytes(), true)?)
    ))
}
pub fn decrypt(value: &str) -> Result<String> {
    let encoded = value
        .strip_prefix("dpapi:")
        .ok_or("旧版 Electron 凭据不能直接解密，请重新输入；原配置已备份")?;
    String::from_utf8(crypt(
        &STANDARD.decode(encoded).map_err(|e| e.to_string())?,
        false,
    )?)
    .map_err(|e| e.to_string())
}
#[derive(Serialize, Deserialize)]
pub struct Snapshot {
    pub format: String,
    pub version: u32,
    pub profiles: Vec<Profile>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferences: Option<Preferences>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub secrets: HashMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sftp_bookmarks: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub local_bookmarks: Vec<String>,
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    pub remote_bookmarks: HashMap<String, Vec<String>>,
}
impl Snapshot {
    pub fn new(profiles: Vec<Profile>) -> Self {
        Self {
            format: "allterm-connections".into(),
            version: if profiles.iter().any(|p| p.ssh_agent) {
                4
            } else if profiles.iter().any(|p| p.keyboard_interactive) {
                3
            } else if profiles.iter().any(|p| p.protocol != Protocol::Ssh) {
                2
            } else {
                1
            },
            profiles,
            groups: Vec::new(),
            preferences: None,
            secrets: HashMap::new(),
            sftp_bookmarks: Vec::new(),
            local_bookmarks: Vec::new(),
            remote_bookmarks: HashMap::new(),
        }
    }
    pub fn validate(self) -> Result<Vec<Profile>> {
        if self.format != "allterm-connections" || ![1, 2, 3, 4].contains(&self.version) {
            return Err("不支持的 AllTerm 配置文件".into());
        }
        if self.version < 4 && self.profiles.iter().any(|p| p.ssh_agent) {
            return Err("SSH Agent 连接需要版本 4 配置文件".into());
        }
        if self.version < 3 && self.profiles.iter().any(|p| p.keyboard_interactive) {
            return Err("SSH 交互认证连接需要版本 3 配置文件".into());
        }
        if self.version == 1 && self.profiles.iter().any(|p| p.protocol != Protocol::Ssh) {
            return Err("多协议连接需要版本 2 配置文件".into());
        }
        let mut ids = std::collections::HashSet::new();
        let profiles = self
            .profiles
            .into_iter()
            .map(|p| {
                if !ids.insert(p.id.clone()) {
                    return Err("配置中有重复的连接 ID".into());
                }
                p.validate()
            })
            .collect::<Result<Vec<_>>>()?;
        for p in &profiles {
            connection_chain(p, &profiles)?;
        }
        Ok(profiles)
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn protocol_defaults_and_snapshot_compatibility() {
        let ssh:Profile=serde_json::from_value(serde_json::json!({"id":"ssh","name":"Old SSH","host":"localhost","port":22,"username":"user"})).unwrap();
        assert_eq!(ssh.protocol, Protocol::Ssh);
        assert_eq!(Snapshot::new(vec![ssh.clone()]).version, 1);
        let telnet:Profile=serde_json::from_value(serde_json::json!({"id":"telnet","name":"Telnet","protocol":"telnet","host":"localhost","port":23})).unwrap();
        assert!(telnet.clone().validate().is_ok());
        let mut snapshot = Snapshot::new(vec![ssh.clone(), telnet.clone()]);
        assert_eq!(snapshot.version, 2);
        snapshot.version = 1;
        assert!(snapshot.validate().is_err());
        let encoded = serde_json::to_vec(&Snapshot::new(vec![telnet.clone()])).unwrap();
        assert_eq!(
            serde_json::from_slice::<Snapshot>(&encoded)
                .unwrap()
                .validate()
                .unwrap()[0]
                .protocol,
            Protocol::Telnet
        );
        let mut invalid = telnet.clone();
        invalid.key_path = "key.pem".into();
        assert!(invalid.validate().is_err());
        let mut child = ssh;
        child.jump_id = telnet.id.clone();
        assert!(connection_chain(&child, &[telnet]).is_err());
    }
    #[test]
    fn serial_profile_and_snapshot_roundtrip() {
        let raw = serde_json::json!({"id":"serial","name":"Console","protocol":"serial","serial":{"device":"com03","baudRate":9600,"dataBits":7,"parity":"even","stopBits":2,"flowControl":"hardware"}});
        let profile = serde_json::from_value::<Profile>(raw)
            .unwrap()
            .validate()
            .unwrap();
        assert_eq!(profile.serial.as_ref().unwrap().device, "COM3");
        let snapshot = Snapshot::new(vec![profile.clone()]);
        assert_eq!(snapshot.version, 2);
        assert_eq!(
            serde_json::from_slice::<Snapshot>(&serde_json::to_vec(&snapshot).unwrap())
                .unwrap()
                .validate()
                .unwrap(),
            vec![profile.clone()]
        );
        let mut invalid = profile;
        invalid.host = "example.com".into();
        assert!(invalid.validate().is_err());
    }
    #[test]
    fn ftp_profiles_snapshot_and_protocol_fields_are_validated() {
        let profile:Profile=serde_json::from_value(serde_json::json!({"id":"secure-files","name":"FTPS","protocol":"ftps","host":"example.com","port":21,"username":"user","caPath":"test-ca.pem"})).unwrap();
        let profile = profile.validate().unwrap();
        assert!(profile.protocol.password());
        let snapshot = Snapshot::new(vec![profile.clone()]);
        assert_eq!(snapshot.version, 2);
        assert_eq!(
            serde_json::from_slice::<Snapshot>(&serde_json::to_vec(&snapshot).unwrap())
                .unwrap()
                .validate()
                .unwrap(),
            vec![profile.clone()]
        );
        let mut invalid = profile.clone();
        invalid.protocol = Protocol::Ftp;
        assert!(invalid.validate().is_err());
        let mut invalid = profile.clone();
        invalid.key_path = "private.key".into();
        assert!(invalid.validate().is_err());
        let mut invalid = profile;
        invalid.username = "user\r\nPASS injected".into();
        assert!(invalid.validate().is_err());
    }
    #[test]
    fn agent_profiles_require_snapshot_version_four() {
        let value=serde_json::json!({"id":"agent","name":"Agent","host":"localhost","port":22,"username":"tester","sshAgent":true});
        let profile:Profile=serde_json::from_value(value.clone()).unwrap();
        let profile=profile.validate().unwrap();
        let snapshot=Snapshot::new(vec![profile.clone()]);assert_eq!(snapshot.version,4);
        assert_eq!(snapshot.validate().unwrap(),vec![profile.clone()]);
        for version in [1,2,3] { let mut snapshot=Snapshot::new(vec![profile.clone()]);snapshot.version=version;assert!(snapshot.validate().is_err()); }
        for extra in [serde_json::json!({"keyboardInteractive":true}),serde_json::json!({"keyPath":"key.pem"}),serde_json::json!({"protocol":"ftp"})] {
            let mut invalid=value.clone();for (key,item) in extra.as_object().unwrap(){invalid[key]=item.clone();}
            assert!(serde_json::from_value::<Profile>(invalid).unwrap().validate().is_err());
        }
        let mut old=value;old["sshAgent"]=serde_json::json!(false);
        let old:Profile=serde_json::from_value(old).unwrap();assert!(!old.same_target(&profile));assert_eq!(Snapshot::new(vec![old]).version,1);
    }
    #[test]
    fn interactive_profiles_require_snapshot_version_three(){
        let profile:Profile=serde_json::from_value(serde_json::json!({"id":"mfa","name":"MFA","host":"localhost","port":22,"username":"tester","keyboardInteractive":true})).unwrap();
        let profile=profile.validate().unwrap();let snapshot=Snapshot::new(vec![profile.clone()]);assert_eq!(snapshot.version,3);assert_eq!(snapshot.validate().unwrap(),vec![profile.clone()]);
        for version in [1,2]{let mut snapshot=Snapshot::new(vec![profile.clone()]);snapshot.version=version;assert!(snapshot.validate().is_err());}
        let mut invalid=profile.clone();invalid.protocol=Protocol::Ftp;assert!(invalid.validate().is_err());let mut invalid=profile.clone();invalid.key_path="key".into();assert!(invalid.validate().is_err());
        let mut old=profile.clone();old.keyboard_interactive=false;assert!(!old.same_target(&profile));assert_eq!(Snapshot::new(vec![old]).version,1);
    }
    #[test]
    fn encrypted_secret_roundtrip() {
        let secret = encrypt("测试-password").unwrap();
        assert!(!secret.contains("password"));
        assert_eq!(decrypt(&secret).unwrap(), "测试-password");
        assert!(decrypt("electron-legacy").is_err());
    }
    #[test]
    fn forget_host_key_requires_current_pin_and_preserves_other_state() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("connections.json");
        let store = Store::load(file.clone()).unwrap();
        store.update(|c| {
            c.hosts.insert("host:22".into(), "current-pin".into());
            c.hosts.insert("host:22@jump".into(), "jump-pin".into());
            c.secrets.insert("profile".into(), "encrypted-secret".into());
            Ok(())
        }).unwrap();
        let before = std::fs::read(&file).unwrap();
        assert!(store.forget_host_key("host:22", "stale-pin").is_err());
        assert!(store.forget_host_key("missing:22", "current-pin").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), before);
        assert_eq!(store.read().hosts["host:22"], "current-pin");
        store.forget_host_key("host:22", "current-pin").unwrap();
        let saved = Store::load(file.clone()).unwrap().read();
        assert!(!saved.hosts.contains_key("host:22"));
        assert_eq!(saved.hosts["host:22@jump"], "jump-pin");
        assert_eq!(saved.secrets["profile"], "encrypted-secret");
        let removed = std::fs::read(&file).unwrap();
        assert!(store.forget_host_key("host:22", "current-pin").is_err());
        assert_eq!(std::fs::read(&file).unwrap(), removed);
    }
    #[test]
    fn login_snapshot_selects_only_the_requested_profile_and_eligible_secret() {
        let dir=tempfile::tempdir().unwrap();let store=Store::load(dir.path().join("connections.json")).unwrap();
        let native=encrypt("FIXTURE-PASSWORD").unwrap();
        store.update(|c|{
            for (id,extra) in [("password",serde_json::json!({})),("mfa",serde_json::json!({"keyboardInteractive":true})),("agent",serde_json::json!({"sshAgent":true})),("legacy",serde_json::json!({}))] {
                let mut value=serde_json::json!({"id":id,"name":id,"host":format!("{id}.example"),"port":22,"username":"user"});
                value.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
                c.profiles.push(serde_json::from_value(value).unwrap());c.secrets.insert(id.into(),if id=="legacy"{"legacy-format".into()}else{native.clone()});
            }
            Ok(())
        }).unwrap();
        let (profile,secret,epoch)=store.login_snapshot(Some("password")).unwrap();
        assert_eq!(profile.unwrap().host,"password.example");assert!(secret.as_deref()==Some(native.as_str()));
        for id in ["mfa","agent","legacy"] {let (p,s,e)=store.login_snapshot(Some(id)).unwrap();assert_eq!(p.unwrap().id,id);assert!(s.is_none());assert_eq!(e,epoch);}
        assert!(store.login_snapshot(Some("missing")).is_err());
        let (p,s,e)=store.login_snapshot(None).unwrap();assert!(p.is_none()&&s.is_none());assert_eq!(e,epoch);
        store.restore(store.read().profiles).unwrap();
        let (p,s,e)=store.login_snapshot(Some("password")).unwrap();assert_eq!(p.unwrap().id,"password");assert!(s.is_none());assert_ne!(e,epoch);
    }
    #[test]
    fn late_password_save_respects_current_profile_target() {
        for change in ["same", "rename", "host", "username", "key", "agent", "delete"] {
            let dir=tempfile::tempdir().unwrap();let store=Store::load(dir.path().join("connections.json")).unwrap();
            let profile:Profile=serde_json::from_value(serde_json::json!({"id":"login","name":"Old target","host":"old.example","port":22,"username":"user"})).unwrap();
            store.update(|c|{c.profiles.push(profile.clone());Ok(())}).unwrap();
            let epoch=store.read().restore_epoch;
            let old_login=encrypt("OLD-LOGIN-PASSWORD").unwrap();let current_secret=encrypt("NEW-TARGET-PASSWORD").unwrap();
            store.update(|c|{
                match change {
                    "rename"=>{c.profiles[0].name="Renamed".into();c.profiles[0].group="Other".into();},
                    "host"=>c.profiles[0].host="new.example".into(),
                    "username"=>c.profiles[0].username="other".into(),
                    "key"=>c.profiles[0].key_path="different-key".into(),
                    "agent"=>c.profiles[0].ssh_agent=true,
                    "delete"=>{c.profiles.clear();c.secrets.remove(&profile.id);},
                    _=>{},
                }
                if change!="delete"{c.secrets.insert(profile.id.clone(),current_secret.clone());}Ok(())
            }).unwrap();
            store.remember_password(&profile,epoch,old_login.clone()).unwrap();
            let loaded=Store::load(store.path.clone()).unwrap().read();
            if change=="delete"{assert!(!loaded.secrets.contains_key(&profile.id),"deleted profile received a late password");}
            else {assert!(loaded.secrets[&profile.id]==if ["same","rename"].contains(&change){old_login}else{current_secret},"{change}: stale password replaced current target's secret");}
            let disk=std::fs::read_to_string(&store.path).unwrap();assert!(!disk.contains("OLD-LOGIN-PASSWORD")&&!disk.contains("NEW-TARGET-PASSWORD"));
        }
    }
    #[test]
    fn webdav_restore_rejects_late_password_save_for_identical_profile() {
        let dir=tempfile::tempdir().unwrap();let store=Store::load(dir.path().join("connections.json")).unwrap();
        let profile:Profile=serde_json::from_value(serde_json::json!({"id":"login","name":"Target","host":"same.example","port":22,"username":"user"})).unwrap();
        store.update(|c|{c.profiles.push(profile.clone());c.secrets.insert(profile.id.clone(),encrypt("PREVIOUS-PASSWORD")?);Ok(())}).unwrap();
        let epoch=store.read().restore_epoch;
        store.restore(vec![profile.clone()]).unwrap();assert!(store.read().secrets.is_empty());
        store.remember_password(&profile,epoch,encrypt("LATE-LOGIN-PASSWORD").unwrap()).unwrap();
        assert!(store.read().secrets.is_empty(),"restore's password clearing was undone by late login");
        let fresh=encrypt("FRESH-LOGIN-PASSWORD").unwrap();
        store.remember_password(&profile,store.read().restore_epoch,fresh.clone()).unwrap();
        assert!(Store::load(store.path.clone()).unwrap().read().secrets[&profile.id]==fresh);
        assert!(!std::fs::read_to_string(&store.path).unwrap().contains("restoreEpoch"));
    }
    #[test]
    fn atomic_store_and_restore_backup() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::load(dir.path().join("connections.json")).unwrap();
        store
            .update(|c| {
                c.hosts.insert("host:22".into(), "pin".into());
                c.secrets.insert("old".into(), "secret".into());
                Ok(())
            })
            .unwrap();
        store.restore(vec![]).unwrap();
        assert!(store.read().secrets.is_empty());
        assert_eq!(store.read().hosts["host:22"], "pin");
        let backup: Config = serde_json::from_slice(
            &std::fs::read(dir.path().join("connections.before-webdav.json")).unwrap(),
        )
        .unwrap();
        assert_eq!(backup.secrets["old"], "secret");
    }
    #[test]
    fn ftps_implicit_protocol_roundtrip_and_validation() {
        let p = Profile {
            id: "imp-1".into(),
            name: "Implicit FTPS".into(),
            host: "ftp.example.com".into(),
            port: 990,
            username: "user".into(),
            protocol: Protocol::FtpsImplicit,
            serial: None,
            ca_path: "ca.pem".into(),
            keyboard_interactive: false,
            ssh_agent: false,
            group: "默认分组".into(),
            key_path: String::new(),
            jump_id: String::new(),
            auto_connect: false,
            os_icon: String::new(),
        };
        assert!(p.protocol.password());
        assert!(p.protocol.ftp());
        assert!(p.protocol.ftps_tls());
        let json = serde_json::to_string(&p).unwrap();
        assert!(json.contains("\"ftps_implicit\""));
        let decoded: Profile = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.validate().unwrap().protocol, Protocol::FtpsImplicit);
        let mut bad = p;
        bad.key_path = "id_rsa".into();
        assert!(bad.validate().is_err());
    }
    #[test]
    fn ui_preferences_defaults_roundtrip_and_validation() {
        let legacy: Preferences = serde_json::from_str(r#"{"shell":"pwsh"}"#).unwrap();
        assert_eq!(legacy.shell, "pwsh");
        assert_eq!(legacy.ui_theme, "dark");
        assert_eq!(legacy.accent_color, "mint");
        assert_eq!(legacy.ui_density, "standard");
        assert_eq!(legacy.ui_language, "zh");
        assert_eq!(legacy.ui_font_size, 13);
        assert_eq!(legacy.terminal_font_size, 14);
        assert_eq!(legacy.sidebar_width, 260);
        assert!(!legacy.sidebar_collapsed);
        assert!(!legacy.single_click_connect);
        assert!(!legacy.show_rail_labels);
        assert_eq!(legacy.aux_panel_position, "right");
        assert!(legacy.validate().is_ok());

        let mut custom = Preferences::default();
        custom.ui_theme = "midnight".into();
        custom.accent_color = "blue".into();
        custom.ui_density = "compact".into();
        custom.ui_language = "en".into();
        custom.ui_font_size = 14;
        custom.terminal_font_size = 16;
        custom.sidebar_width = 300;
        custom.single_click_connect = true;
        custom.show_rail_labels = true;
        custom.aux_panel_position = "bottom".into();
        let json = serde_json::to_string(&custom).unwrap();
        let decoded: Preferences = serde_json::from_str(&json).unwrap();
        assert_eq!(decoded.validate().unwrap(), custom);

        let mut bad_density = Preferences::default();
        bad_density.ui_density = "huge".into();
        assert!(bad_density.validate().is_err());

        let mut bad_font = Preferences::default();
        bad_font.terminal_font_size = 40;
        assert!(bad_font.validate().is_err());

        let mut bad_lang = Preferences::default();
        bad_lang.ui_language = "fr".into();
        assert!(bad_lang.validate().is_err());
    }

    #[test]
    fn groups_crud_and_profile_metadata_roundtrip() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::load(dir.path().join("connections.json")).unwrap();
        assert!(store.add_group("  ").is_err());
        store.add_group("生产环境").unwrap();
        assert!(store.add_group("生产环境").is_err());
        let p = Profile {
            id: "g1".into(),
            name: "Ubuntu Prod".into(),
            host: "10.0.0.1".into(),
            port: 22,
            username: "ubuntu".into(),
            protocol: Protocol::Ssh,
            serial: None,
            ca_path: String::new(),
            keyboard_interactive: false,
            ssh_agent: false,
            group: "生产环境".into(),
            key_path: String::new(),
            jump_id: String::new(),
            auto_connect: true,
            os_icon: "ubuntu".into(),
        };
        store
            .update(|c| {
                c.profiles.push(p.clone());
                Ok(())
            })
            .unwrap();
        let reloaded = Store::load(dir.path().join("connections.json")).unwrap();
        let cfg = reloaded.read();
        assert_eq!(cfg.groups, vec!["生产环境".to_string()]);
        assert!(cfg.profiles[0].auto_connect);
        assert_eq!(cfg.profiles[0].os_icon, "ubuntu");

        reloaded.delete_group("生产环境").unwrap();
        let after = reloaded.read();
        assert!(after.groups.is_empty());
        assert_eq!(after.profiles[0].group, "默认分组");
    }

    #[test]
    fn reorder_and_move_profile_across_groups() {
        let dir = tempfile::tempdir().unwrap();
        let store = Store::load(dir.path().join("connections.json")).unwrap();
        let make = |id: &str, name: &str, group: &str| Profile {
            id: id.into(),
            name: name.into(),
            host: "10.0.0.1".into(),
            port: 22,
            username: "root".into(),
            protocol: Protocol::Ssh,
            serial: None,
            ca_path: String::new(),
            keyboard_interactive: false,
            ssh_agent: false,
            group: group.into(),
            key_path: String::new(),
            jump_id: String::new(),
            auto_connect: false,
            os_icon: String::new(),
        };
        store
            .update(|c| {
                c.profiles = vec![
                    make("a", "Alpha", "G1"),
                    make("b", "Beta", "G1"),
                    make("c", "Gamma", "G2"),
                ];
                Ok(())
            })
            .unwrap();
        store.reorder_profile("c", Some("a"), "G1").unwrap();
        let ids: Vec<String> = store.read().profiles.into_iter().map(|p| p.id).collect();
        assert_eq!(ids, vec!["c", "a", "b"]);
        assert_eq!(store.read().profiles[0].group, "G1");
        store.reorder_profile("a", None, "G3").unwrap();
        let after = store.read();
        assert_eq!(after.profiles.last().unwrap().id, "a");
        assert_eq!(after.profiles.last().unwrap().group, "G3");
        assert!(after.groups.iter().any(|g| g == "G3"));
    }
}
