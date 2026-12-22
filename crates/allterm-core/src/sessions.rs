use crate::store::{Profile, Result, Store};
use portable_pty::{native_pty_system, ChildKiller, CommandBuilder, PtySize};
use russh::{
    client,
    keys::{load_secret_key, ssh_key::HashAlg, PrivateKeyWithHashAlg, PublicKeyOrCertificate},
    ChannelMsg,
};
use russh_sftp::client::SftpSession;
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, watch, OnceCell, Semaphore};

pub type Sink = Arc<dyn Fn(Value) -> bool + Send + Sync>;
#[derive(Clone, Default, serde::Deserialize)]
pub struct JumpAuth {
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub passphrase: String,
}
pub enum Input {
    Data(String),
    Resize(u16, u16),
    Close,
}
pub struct Entry {
    pub input: mpsc::Sender<Input>,
    pub cancel: watch::Sender<bool>,
    pub permits: Arc<Semaphore>,
    pub drained: watch::Sender<bool>,
    pub sink: Sink,
    pub ssh: OnceCell<Arc<client::Handle<Verifier>>>,
    pub tunnels: crate::tunnels::Registry,
    pub remote_targets: crate::tunnels::RemoteTargets,
    pub files: OnceCell<SftpSession>,
    pub ftp: OnceCell<Arc<crate::ftp::Client>>,
    pub auth: Mutex<Option<crate::authentication::Pending>>,
    // Weak link avoids a queue -> task -> session -> queue ownership cycle.
    pub queued_transfers: Mutex<std::sync::Weak<crate::transfers::Transfers>>,
    pub serial: Mutex<Option<Arc<serial2::SerialPort>>>,
    pub parents: Mutex<Vec<Arc<client::Handle<Verifier>>>>,
    pub killer: Mutex<Option<Box<dyn ChildKiller + Send + Sync>>>,
}
impl Entry {
    pub fn emit(&self, id: &str, kind: &str, data: &str) {
        (self.sink)(json!({"id":id,"type":kind,"data":data}));
    }
    pub fn close(&self) {
        self.auth.lock().unwrap().take();
        self.permits.close();
        if let Some(client) = self.ftp.get() {
            client.stop();
        }
        let _ = self.cancel.send(true);
        let transfers = self.queued_transfers.lock().unwrap().upgrade();
        if let Some(transfers) = transfers { transfers.close_entry(self); }
        let _ = self.input.try_send(Input::Close);
        if let Some(port) = self.serial.lock().unwrap().take() {
            crate::serial::interrupt(&port);
        }
        if let Some(killer) = self.killer.lock().unwrap().as_mut() {
            let _ = killer.kill();
        }
    }
    pub async fn exec_ssh(&self, command: &str, timeout: Duration) -> Result<String> {
        if *self.cancel.borrow() {
            return Err("SSH 会话已关闭".into());
        }
        let ssh = self.ssh.get().ok_or("当前不是已连接的 SSH 会话")?;
        let mut closed = self.cancel.subscribe();
        let cmd = command.to_string();
        let run = async {
            let mut channel = ssh.channel_open_session().await.map_err(|e| e.to_string())?;
            channel
                .exec(true, cmd.as_bytes())
                .await
                .map_err(|e| e.to_string())?;
            let mut out = Vec::with_capacity(4096);
            const MAX_BYTES: usize = 256 * 1024;
            while let Some(msg) = channel.wait().await {
                match msg {
                    ChannelMsg::Data { ref data } => {
                        let remain = MAX_BYTES.saturating_sub(out.len());
                        if remain == 0 {
                            break;
                        }
                        let take = data.len().min(remain);
                        out.extend_from_slice(&data[..take]);
                    }
                    ChannelMsg::Eof | ChannelMsg::Close => break,
                    _ => {}
                }
            }
            let _ = channel.close().await;
            Ok::<String, String>(String::from_utf8_lossy(&out).into_owned())
        };
        tokio::select! {
            biased;
            _ = closed.changed() => Err("SSH 会话已关闭".into()),
            res = tokio::time::timeout(timeout, run) => res.map_err(|_| "命令执行超时".to_string())?,
        }
    }
    pub async fn ping_ssh_ms(&self) -> Result<u64> {
        let started = std::time::Instant::now();
        let _ = self.exec_ssh(":", Duration::from_secs(4)).await?;
        Ok(started.elapsed().as_millis().max(1) as u64)
    }
    pub async fn sftp(&self) -> Result<&SftpSession> {
        if *self.cancel.borrow() { return Err("SSH 会话已关闭".into()); }
        if let Some(files) = self.files.get() { return Ok(files); }
        self.initialize_sftp(self.files.get_or_try_init(|| self.open_sftp())).await
    }
    pub async fn directory_sftp(&self) -> Result<SftpSession> {
        self.initialize_sftp(self.open_sftp()).await
    }
    async fn open_sftp(&self) -> Result<SftpSession> {
        if *self.cancel.borrow() { return Err("SSH 会话已关闭".into()); }
        let ssh = self.ssh.get().ok_or("请先连接 SSH 会话")?;
        let mut channel = ssh.channel_open_session().await.map_err(|e| e.to_string())?;
        channel.request_subsystem(true, "sftp").await.map_err(|e| e.to_string())?;
        loop {
            match channel.wait().await {
                Some(ChannelMsg::Success) => break,
                Some(ChannelMsg::Failure) | Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => {
                    let _ = channel.close().await;
                    return Err("服务器拒绝或关闭了 SFTP 子系统，请确认已启用文件服务".into());
                }
                _ => {}
            }
        }
        SftpSession::new(channel.into_stream()).await.map_err(|e| e.to_string())
    }
    async fn initialize_sftp<T>(&self, setup: impl std::future::Future<Output = Result<T>>) -> Result<T> {
        let mut closed = self.cancel.subscribe();
        if *closed.borrow() { return Err("SSH 会话已关闭".into()); }
        tokio::select! {
            biased;
            _ = closed.changed() => Err("SSH 会话已关闭，SFTP 初始化已取消".into()),
            result = tokio::time::timeout(Duration::from_secs(15), setup) => match result {
                Ok(result) => result,
                Err(_) => {
                    // Includes waiting for another initializer; an outstanding channel needs its connection closed.
                    self.close();
                    Err("SFTP 初始化超时，已关闭 SSH 会话，请重新连接".into())
                }
            }
        }
    }
}
#[derive(Default)]
pub struct Sessions(pub Mutex<HashMap<String, Arc<Entry>>>);
impl Sessions {
    pub fn get(&self, id: &str) -> Result<Arc<Entry>> {
        self.0
            .lock()
            .unwrap()
            .get(id)
            .cloned()
            .ok_or("会话已断开".into())
    }
    pub fn close(&self, id: &str) {
        let entry = self.0.lock().unwrap().remove(id);
        if let Some(entry) = entry { entry.close(); }
    }
    pub fn close_all(&self) {
        let entries = self.0.lock().unwrap().drain().map(|(_, entry)| entry).collect::<Vec<_>>();
        for entry in entries { entry.close(); }
    }
    #[cfg(test)]
    pub async fn open(
        self: &Arc<Self>,
        id: String,
        profile: Option<Profile>,
        password: String,
        passphrase: String,
        store: Arc<Store>,
        sink: Sink,
    ) -> Result<()> {
        self.open_with_auth(
            id,
            profile,
            password,
            passphrase,
            store,
            sink,
            HashMap::new(),
        )
        .await
    }
    pub async fn open_with_auth(
        self: &Arc<Self>,
        id: String,
        profile: Option<Profile>,
        password: String,
        passphrase: String,
        store: Arc<Store>,
        sink: Sink,
        jumps: HashMap<String, JumpAuth>,
    ) -> Result<()> {
        if profile.as_ref().is_some_and(|p|matches!(p.protocol,crate::store::Protocol::Rdp | crate::store::Protocol::Vnc)) {
            return Err("桌面连接使用外部客户端，不能打开终端会话".into());
        }
        if id.is_empty() || id.len() > 128 {
            return Err("会话 ID 无效".into());
        }
        let (tx, rx) = mpsc::channel(64);
        let (cancel, closed) = watch::channel(false);
        let (drained, _) = watch::channel(false);
        let entry = Arc::new(Entry {
            input: tx,
            cancel,
            permits: Arc::new(Semaphore::new(256 * 1024)),
            drained,
            sink,
            ssh: OnceCell::new(),
            tunnels: Arc::new(Mutex::new(HashMap::new())),
            remote_targets: Arc::new(Mutex::new(HashMap::new())),
            files: OnceCell::new(),
            ftp: OnceCell::new(),
            auth: Mutex::new(None),
            queued_transfers: Default::default(),
            serial: Mutex::new(None),
            parents: Mutex::new(Vec::new()),
            killer: Mutex::new(None),
        });
        {
            let mut items = self.0.lock().unwrap();
            if items.contains_key(&id) {
                return Err("重复的会话 ID".into());
            }
            items.insert(id.clone(), entry.clone());
        }
        let (output, out_rx) = mpsc::channel::<Vec<u8>>(8);
        let output_entry = entry.clone();
        let output_id = id.clone();
        tokio::spawn(async move {
            pump(output_id, output_entry, out_rx).await;
        });
        let ready_on_open = profile
            .as_ref()
            .is_some_and(|p| p.protocol != crate::store::Protocol::Ssh);
        let result = if let Some(p) = profile.as_ref().filter(|p| p.protocol.ftp()) {
            crate::ftp::open(
                self.clone(),
                id.clone(),
                entry.clone(),
                p.clone(),
                password,
                rx,
                closed,
                output,
            )
            .await
        } else if let Some(p) = profile
            .as_ref()
            .filter(|p| p.protocol == crate::store::Protocol::Serial)
        {
            crate::serial::open(
                self.clone(),
                id.clone(),
                entry.clone(),
                p.clone(),
                rx,
                closed,
                output,
            )
            .await
        } else if let Some(p) = profile
            .as_ref()
            .filter(|p| p.protocol == crate::store::Protocol::Telnet)
        {
            crate::telnet::open(
                self.clone(),
                id.clone(),
                entry.clone(),
                p.clone(),
                rx,
                closed,
                output,
            )
            .await
        } else if let Some(p) = profile {
            self.open_ssh(
                id.clone(),
                entry.clone(),
                p,
                password,
                passphrase,
                store,
                rx,
                closed,
                output,
                jumps,
            )
            .await
        } else {
            self.open_local(
                id.clone(),
                entry.clone(),
                rx,
                closed,
                output,
                store.inspect(|c| c.preferences.clone()),
            )
            .await
        };
        if let Err(error) = &result {
            let parents = entry.parents.lock().unwrap().clone();
            for parent in parents {
                let _ = parent
                    .disconnect(russh::Disconnect::ByApplication, "Connection failed", "en")
                    .await;
            }
            entry.emit(&id, "error", error);
            self.close(&id);
        } else if !ready_on_open {
            entry.emit(&id, "ready", "");
        }
        result
    }
    pub async fn open_local_shell(
        self: &Arc<Self>,
        id: String,
        spec: crate::local_shells::LocalShellSpec,
        store: Arc<Store>,
        sink: Sink,
    ) -> Result<()> {
        if id.is_empty() || id.len() > 128 {
            return Err("会话 ID 无效".into());
        }
        let (tx, rx) = mpsc::channel(64);
        let (cancel, closed) = watch::channel(false);
        let (drained, _) = watch::channel(false);
        let entry = Arc::new(Entry {
            input: tx,
            cancel,
            permits: Arc::new(Semaphore::new(256 * 1024)),
            drained,
            sink,
            ssh: OnceCell::new(),
            tunnels: Arc::new(Mutex::new(HashMap::new())),
            remote_targets: Arc::new(Mutex::new(HashMap::new())),
            files: OnceCell::new(),
            ftp: OnceCell::new(),
            auth: Mutex::new(None),
            queued_transfers: Default::default(),
            serial: Mutex::new(None),
            parents: Mutex::new(Vec::new()),
            killer: Mutex::new(None),
        });
        {
            let mut items = self.0.lock().unwrap();
            if items.contains_key(&id) {
                return Err("重复的会话 ID".into());
            }
            items.insert(id.clone(), entry.clone());
        }
        let (output, out_rx) = mpsc::channel::<Vec<u8>>(8);
        let output_entry = entry.clone();
        let output_id = id.clone();
        tokio::spawn(async move {
            pump(output_id, output_entry, out_rx).await;
        });
        let preferences = store.inspect(|c| c.preferences.clone());
        let result = self
            .open_local_with_spec(id.clone(), entry.clone(), rx, closed, output, preferences, Some(spec))
            .await;
        if let Err(error) = &result {
            entry.emit(&id, "error", error);
            self.close(&id);
        } else {
            entry.emit(&id, "ready", "");
        }
        result
    }
    async fn open_local(
        self: &Arc<Self>,
        id: String,
        entry: Arc<Entry>,
        rx: mpsc::Receiver<Input>,
        closed: watch::Receiver<bool>,
        output: mpsc::Sender<Vec<u8>>,
        preferences: crate::store::Preferences,
    ) -> Result<()> {
        self.open_local_with_spec(id, entry, rx, closed, output, preferences, None)
            .await
    }
    #[allow(clippy::too_many_arguments)]
    async fn open_local_with_spec(
        self: &Arc<Self>,
        id: String,
        entry: Arc<Entry>,
        mut rx: mpsc::Receiver<Input>,
        mut closed: watch::Receiver<bool>,
        output: mpsc::Sender<Vec<u8>>,
        preferences: crate::store::Preferences,
        explicit_spec: Option<crate::local_shells::LocalShellSpec>,
    ) -> Result<()> {
        let (master, mut writer, mut reader, mut child) = tokio::task::spawn_blocking(move || {
            let pair = native_pty_system()
                .openpty(PtySize {
                    rows: 30,
                    cols: 100,
                    pixel_width: 0,
                    pixel_height: 0,
                })
                .map_err(|e| format!("初始化终端 PTY 失败：{e}"))?;
            let spec = explicit_spec
                .unwrap_or_else(|| crate::local_shells::resolve_shell_by_id(&preferences.shell));
            let mut cmd = CommandBuilder::new(&spec.executable);
            cmd.env("TERM", "xterm-256color");
            cmd.env("COLORTERM", "truecolor");
            for arg in spec.apply_profile_flag(preferences.load_profile) {
                cmd.arg(arg);
            }
            if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            {
                if std::path::Path::new(&home).is_dir() {
                    cmd.cwd(home);
                }
            }
            let child = pair
                .slave
                .spawn_command(cmd)
                .map_err(|e| format!("启动本地终端 {} ({}) 失败：{e}", spec.name, spec.executable))?;
            let reader = pair.master.try_clone_reader().map_err(|e| e.to_string())?;
            let writer = pair.master.take_writer().map_err(|e| e.to_string())?;
            drop(pair.slave);
            Ok::<_, String>((pair.master, writer, reader, child))
        })
        .await
        .map_err(|e| e.to_string())??;
        *entry.killer.lock().unwrap() = Some(child.clone_killer());
        if *closed.borrow() {
            entry.close();
            return Err("会话已取消".into());
        }
        tokio::task::spawn_blocking(move || {
            use std::io::Read;
            let mut bytes = [0u8; 16384];
            loop {
                match reader.read(&mut bytes) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        if output.blocking_send(bytes[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                }
            }
        });
        let sessions = self.clone();
        let control = entry.clone();
        let end_id = id.clone();
        tokio::spawn(async move {
            use std::io::Write;
            loop {
                tokio::select! {_=closed.changed()=>break,input=rx.recv()=>match input{Some(Input::Data(data))=>{if writer.write_all(data.as_bytes()).and_then(|_| writer.flush()).is_err(){break;}},Some(Input::Resize(cols,rows))=>{let _=master.resize(PtySize{cols,rows,pixel_width:0,pixel_height:0});},None|Some(Input::Close)=>break},_=tokio::time::sleep(Duration::from_millis(250))=>{if child.try_wait().ok().flatten().is_some(){break;}}}
            }
            drop(writer);
            drop(master);
            drain_output(&control).await;
            control.close();
            sessions.0.lock().unwrap().remove(&end_id);
            control.emit(&end_id, "exit", "本地终端已退出");
        });
        Ok(())
    }
    async fn open_ssh(
        self: &Arc<Self>,
        id: String,
        entry: Arc<Entry>,
        p: Profile,
        password: String,
        passphrase: String,
        store: Arc<Store>,
        mut input: mpsc::Receiver<Input>,
        mut closed: watch::Receiver<bool>,
        output: mpsc::Sender<Vec<u8>>,
        jumps: HashMap<String, JumpAuth>,
    ) -> Result<()> {
        let chain = store.inspect(|c| crate::store::connection_chain(&p, &c.profiles))?;
        let mut previous: Option<Arc<client::Handle<Verifier>>> = None;
        for hop in chain {
            let config = Arc::new(client::Config {
                keepalive_interval: Some(Duration::from_secs(15)),
                keepalive_max: 3,
                ..Default::default()
            });
            let verifier = Verifier {
                store: store.clone(),
                p: hop.clone(),
                remote_targets: if hop.id == p.id {
                    entry.remote_targets.clone()
                } else {
                    Arc::new(Mutex::new(HashMap::new()))
                },
            };
            let connecting = async {
                if let Some(parent) = &previous {
                    let channel = parent
                        .channel_open_direct_tcpip(
                            hop.host.clone(),
                            hop.port as u32,
                            "127.0.0.1",
                            0,
                        )
                        .await
                        .map_err(|e| e.to_string())?;
                    client::connect_stream(config, channel.into_stream(), verifier)
                        .await
                        .map_err(|e| e.to_string())
                } else {
                    client::connect(config, (hop.host.as_str(), hop.port), verifier)
                        .await
                        .map_err(|e| e.to_string())
                }
            };
            let mut handle = tokio::select! {_=closed.changed()=>return Err("会话已取消".into()),result=tokio::time::timeout(Duration::from_secs(30),connecting)=>result.map_err(|_|"SSH 连接超时")??};
            let auth = jumps.get(&hop.id).cloned().unwrap_or_default();
            let mut hop_password = if hop.id == p.id {
                password.clone()
            } else {
                auth.password
            };
            let hop_passphrase = if hop.id == p.id {
                passphrase.clone()
            } else {
                auth.passphrase
            };
            if hop_password.is_empty() && !hop.keyboard_interactive && !hop.ssh_agent {
                if let Some(secret) = store.inspect(|c| c.secrets.get(&hop.id)
                    .filter(|s| crate::store::is_native_secret(s)).cloned())
                {
                    hop_password = crate::store::decrypt(&secret)?;
                }
            }
            if hop.keyboard_interactive {
                crate::authentication::interactive(&mut handle,&entry,&id,&hop,&mut closed).await?;
            } else {
            let authenticating = async {
                if hop.ssh_agent {
                    crate::agent::authenticate(&mut handle,&hop.username).await
                } else if !hop.key_path.is_empty() {
                    let key_path = hop.key_path.clone();
                    let key = tokio::task::spawn_blocking(move || load_secret_key(
                        &key_path,
                        if hop_passphrase.is_empty() { None } else { Some(&hop_passphrase) },
                    ))
                    .await
                    .map_err(|e| format!("私钥读取任务失败：{e}"))?
                    .map_err(|e| e.to_string())?;
                    let hash = handle
                        .best_supported_rsa_hash()
                        .await
                        .map_err(|e| e.to_string())?
                        .flatten();
                    handle
                        .authenticate_publickey(
                            &hop.username,
                            PrivateKeyWithHashAlg::new(Arc::new(key), hash),
                        )
                        .await
                        .map_err(|e| e.to_string())
                } else {
                    handle
                        .authenticate_password(&hop.username, hop_password)
                        .await
                        .map_err(|e| e.to_string())
                }
            };
            let auth = tokio::select! {_=closed.changed()=>return Err("会话已取消".into()),result=tokio::time::timeout(Duration::from_secs(if hop.ssh_agent {120} else {20}),authenticating)=>result.map_err(|_|"SSH 认证超时")??};
            if !auth.success() {
                if matches!(&auth,russh::client::AuthResult::Failure{partial_success:true,remaining_methods} if remaining_methods.contains(&russh::MethodKind::KeyboardInteractive)) {
                    crate::authentication::interactive(&mut handle,&entry,&id,&hop,&mut closed).await?;
                }else{return Err(if hop.ssh_agent {format!("SSH Agent 认证失败：{}，请确认主机信任已加载的身份；每次最多尝试 16 个身份",hop.name)}else{format!("SSH 认证失败：{}，请检查密码或密钥", hop.name)});}
            }
            }
            let handle = Arc::new(handle);
            if hop.id != p.id {
                entry.parents.lock().unwrap().push(handle.clone());
            }
            previous = Some(handle);
        }
        let handle = previous.ok_or("SSH 跳板链为空")?;
        let result = {
            let opening = async {
                let channel = handle.channel_open_session().await.map_err(|e| e.to_string())?;
                channel.request_pty(true, "xterm-256color", 100, 30, 0, 0, &[]).await.map_err(|e| e.to_string())?;
                channel.request_shell(true).await.map_err(|e| e.to_string())?;
                Ok::<_, String>(channel)
            };
            if *closed.borrow() {
                Err("会话已取消".into())
            } else {
                tokio::select! {
                    _ = closed.changed() => Err("会话已取消".into()),
                    result = tokio::time::timeout(Duration::from_secs(30), opening) => result.map_err(|_| "SSH 终端建立超时".to_string()).and_then(|r| r),
                }
            }
        };
        let channel = match result {
            Ok(channel) => channel,
            Err(error) => {
                let _ = handle.disconnect(russh::Disconnect::ByApplication, "Terminal setup failed", "en").await;
                return Err(error);
            }
        };
        entry
            .ssh
            .set(handle.clone())
            .map_err(|_| "SSH 初始化重复")?;
        let sessions = self.clone();
        let control = entry.clone();
        let end_id = id.clone();
        tokio::spawn(async move {
            let failure = {
                // Keep receiving while a paste waits for the peer's send window.
                let (mut reader, writer) = channel.split();
                let outgoing = async {
                    loop {
                        match input.recv().await {
                            Some(Input::Data(data)) => writer.data(data.as_bytes()).await.map_err(|e| e.to_string())?,
                            Some(Input::Resize(cols, rows)) => { let _ = writer.window_change(cols as u32, rows as u32, 0, 0).await; }
                            None | Some(Input::Close) => return Ok::<(), String>(()),
                        }
                    }
                };
                let incoming = async {
                    loop {
                        match reader.wait().await {
                            Some(ChannelMsg::Data { data }) | Some(ChannelMsg::ExtendedData { data, .. }) => {
                                if output.send(data.to_vec()).await.is_err() { break; }
                            }
                            Some(ChannelMsg::Eof) | Some(ChannelMsg::Close) | None => break,
                            _ => {}
                        }
                    }
                };
                tokio::select! {
                    _ = closed.changed() => None,
                    result = outgoing => result.err(),
                    _ = incoming => None,
                }
            };
            drop(output);
            drain_output(&control).await;
            let _ = handle
                .disconnect(
                    russh::Disconnect::ByApplication,
                    "AllTerm session closed",
                    "en",
                )
                .await;
            let parents = control.parents.lock().unwrap().clone();
            for parent in parents {
                let _ = parent
                    .disconnect(russh::Disconnect::ByApplication, "Session closed", "en")
                    .await;
            }
            control.close();
            sessions.0.lock().unwrap().remove(&end_id);
            if let Some(error) = failure {
                control.emit(&end_id, "error", &error);
            }
            control.emit(&end_id, "exit", "SSH 连接已关闭");
        });
        Ok(())
    }
}
pub struct Verifier {
    pub store: Arc<Store>,
    pub p: Profile,
    pub remote_targets: crate::tunnels::RemoteTargets,
}
impl client::Handler for Verifier {
    type Error = russh::Error;
    async fn server_channel_open_forwarded_tcpip(
        &mut self,
        channel: russh::Channel<russh::client::Msg>,
        _address: &str,
        port: u32,
        _origin: &str,
        _origin_port: u32,
        reply: russh::client::ChannelOpenHandle,
        _session: &mut client::Session,
    ) -> std::result::Result<(), Self::Error> {
        let target = self.remote_targets.lock().unwrap().get(&port).cloned();
        if let Some(target) = target {
            tokio::spawn(crate::tunnels::incoming(target, channel, reply));
        }
        Ok(())
    }
    async fn check_server_key(
        &mut self,
        key: &PublicKeyOrCertificate,
    ) -> std::result::Result<bool, Self::Error> {
        let fingerprint = key.public_key().fingerprint(HashAlg::Sha256).to_string();
        let target = self.p.host_key_name();
        let known = self.store.inspect(|c| c.hosts.get(&target).cloned());
        if let Some(known) = known {
            return Ok(known == fingerprint);
        }
        let accepted = crate::confirm(
            "确认 SSH 主机",
            &format!("首次连接 {target}\n请通过可信渠道核对指纹：\n{fingerprint}"),
        )
        .await;
        if !accepted {
            return Ok(false);
        }
        Ok(self
            .store
            .update(|c| {
                if let Some(current) = c.hosts.get(&target) {
                    if current != &fingerprint {
                        return Err("主机指纹已变化".into());
                    }
                }
                c.hosts.insert(target, fingerprint);
                Ok(())
            })
            .is_ok())
    }
}
#[derive(Default)]
pub struct Decoder(Vec<u8>);
impl Decoder {
    pub fn push(&mut self, bytes: &[u8]) -> String {
        self.0.extend_from_slice(bytes);
        let mut text = String::new();
        let mut consumed = 0;
        while consumed < self.0.len() {
            match std::str::from_utf8(&self.0[consumed..]) {
                Ok(valid) => {
                    text.push_str(valid);
                    consumed = self.0.len();
                }
                Err(error) => {
                    let valid_end = consumed + error.valid_up_to();
                    text.push_str(std::str::from_utf8(&self.0[consumed..valid_end]).unwrap());
                    consumed = valid_end;
                    if let Some(length) = error.error_len() {
                        consumed += length;
                        text.push('\u{fffd}');
                    } else {
                        break;
                    }
                }
            }
        }
        self.0.drain(..consumed);
        text
    }
}
pub(crate) async fn drain_output(entry: &Entry) {
    let mut drained = entry.drained.subscribe();
    if !*drained.borrow() {
        let _ = tokio::time::timeout(Duration::from_secs(5), drained.changed()).await;
    }
}
pub(crate) async fn pump(id: String, entry: Arc<Entry>, mut rx: mpsc::Receiver<Vec<u8>>) {
    let mut decoder = Decoder::default();
    let mut closed = entry.cancel.subscribe();
    'output: loop {
        if entry.permits.is_closed() { break; }
        let next = tokio::select! {
            _ = closed.changed() => {
                // Serial EOF also stops its writer; only Entry::close abandons output.
                if entry.permits.is_closed() { break; }
                continue;
            },
            bytes = rx.recv() => bytes,
        };
        let Some(mut bytes) = next else { break; };
        while bytes.len() < 65536 {
            match rx.try_recv() {
                Ok(chunk) => bytes.extend_from_slice(&chunk),
                Err(_) => break,
            }
        }
        let data = decoder.push(&bytes);
        let mut remaining = data.as_str();
        while !remaining.is_empty() {
            let mut end = remaining.len().min(65536);
            while !remaining.is_char_boundary(end) { end -= 1; }
            let (part, rest) = remaining.split_at(end);
            let count = part.len();
            let Ok(permit) = entry.permits.clone().acquire_many_owned(count as u32).await else {
                break 'output;
            };
            permit.forget();
            if !(entry.sink)(json!({"id":id,"type":"data","data":part,"bytes":count})) {
                entry.close();
                break 'output;
            }
            remaining = rest;
        }
    }
    entry.drained.send_replace(true);
}
#[cfg(test)]
mod tests {
    use super::*;
    fn output_entry() -> (Arc<Entry>, mpsc::UnboundedReceiver<Value>) {
        let (input, _) = mpsc::channel(1);
        let (cancel, _) = watch::channel(false);
        let (drained, _) = watch::channel(false);
        let (events, received) = mpsc::unbounded_channel();
        (Arc::new(Entry {
            input, cancel, drained,
            permits: Arc::new(Semaphore::new(256 * 1024)),
            sink: Arc::new(move |event| events.send(event).is_ok()),
            ssh: OnceCell::new(), files: OnceCell::new(), ftp: OnceCell::new(),
            auth: Mutex::new(None), serial: Mutex::new(None), parents: Mutex::new(Vec::new()),
            queued_transfers: Default::default(),
            tunnels: Arc::new(Mutex::new(HashMap::new())),
            remote_targets: Arc::new(Mutex::new(HashMap::new())), killer: Mutex::new(None),
        }), received)
    }
    #[tokio::test]
    async fn malformed_output_cannot_exceed_credit_and_stall() {
        let (entry, mut events) = output_entry();
        let (output, received) = mpsc::channel(8);
        for size in [32767, 32768, 32768] { output.send(vec![0xff; size]).await.unwrap(); }
        drop(output);
        let task = tokio::spawn(pump("invalid".into(), entry.clone(), received));
        let mut text = String::new();
        while text.len() < 98303 * 3 {
            let event = tokio::time::timeout(Duration::from_secs(2), events.recv()).await
                .expect("output must not wait for more credit than the entire window").unwrap();
            let bytes = event["bytes"].as_u64().unwrap() as usize;
            assert!(bytes <= 65536);
            assert_eq!(bytes, event["data"].as_str().unwrap().len());
            text.push_str(event["data"].as_str().unwrap());
            entry.permits.add_permits(bytes);
        }
        task.await.unwrap();
        assert_eq!(text, "\u{fffd}".repeat(98303));
        assert!(*entry.drained.borrow());
    }
    #[tokio::test]
    async fn idle_output_pump_stops_without_waiting_for_producer_drop() {
        let (entry, _) = output_entry();
        let (_output, received) = mpsc::channel(8);
        let task = tokio::spawn(pump("idle".into(), entry.clone(), received));
        tokio::task::yield_now().await;
        entry.close();
        tokio::time::timeout(Duration::from_millis(500), task).await
            .expect("cancellation must release the idle output pump").unwrap();
        assert!(*entry.drained.borrow());
    }
    #[tokio::test]
    async fn closing_credit_blocked_output_releases_queued_producer() {
        let (entry, mut events) = output_entry();
        let (output, received) = mpsc::channel(8);
        let task = tokio::spawn(pump("blocked".into(), entry.clone(), received));
        entry.permits.forget_permits(256 * 1024 - 1);
        output.send(vec![b'x']).await.unwrap();
        events.recv().await.unwrap();
        let producer = tokio::spawn(async move {
            let mut accepted = 0;
            for _ in 0..128 {
                if output.send(vec![b'x'; 32768]).await.is_err() { break; }
                accepted += 1;
            }
            accepted
        });
        tokio::task::yield_now().await;
        entry.close();
        tokio::time::timeout(Duration::from_millis(500), task).await.unwrap().unwrap();
        assert!(tokio::time::timeout(Duration::from_millis(500), producer).await.unwrap().unwrap() < 128);
        assert!(*entry.drained.borrow());
    }
    #[tokio::test]
    async fn producer_shutdown_signal_still_drains_output_before_close() {
        let (entry, mut events) = output_entry();
        let (output, received) = mpsc::channel(8);
        let task = tokio::spawn(pump("serial-eof".into(), entry.clone(), received));
        output.send(b"first".to_vec()).await.unwrap();
        events.recv().await.unwrap();
        entry.cancel.send(true).unwrap();
        output.send(b"last".to_vec()).await.unwrap();
        drop(output);
        let event = tokio::time::timeout(Duration::from_secs(1), events.recv()).await.unwrap().unwrap();
        assert_eq!(event["data"], "last");
        task.await.unwrap();
        assert!(*entry.drained.borrow());
    }
    #[test]
    fn malformed_utf8_is_independent_of_chunk_boundaries() {
        let bytes = b"valid \xe4\xb8\xad\xff\xc0\xaf \xed\xa0\x80 \xf4\x90\x80\x80 end";
        for size in 1..=bytes.len() {
            let mut decoder = Decoder::default();
            let text: String = bytes.chunks(size).map(|chunk| decoder.push(chunk)).collect();
            assert_eq!(text, String::from_utf8_lossy(bytes));
            assert!(decoder.0.is_empty());
        }
    }
    #[test]
    fn decoder_malformed_benchmark() {
        let input = vec![0xff; 65536];
        let started = std::time::Instant::now();
        for _ in 0..16 {
            let text = Decoder::default().push(std::hint::black_box(&input));
            assert_eq!(text.len(), 3 * input.len());
            std::hint::black_box(text);
        }
        println!("DECODER_METRICS {}", json!({"inputBytes":16 * input.len(),"chunkBytes":input.len(),"elapsedMs":started.elapsed().as_secs_f64()*1000.0,"profile":"cargo test debug; malformed UTF-8 microbenchmark"}));
    }
    #[test]
    fn utf8_split_survives() {
        let mut d = Decoder::default();
        let bytes = "终端✓".as_bytes();
        let mut text = String::new();
        for byte in bytes {
            text.push_str(&d.push(&[*byte]));
        }
        assert_eq!(text, "终端✓");
    }
    #[tokio::test]
    async fn local_shell_emits_output_with_dsr_reply() {
        let dir = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::load(dir.path().join("connections.json")).unwrap());
        let sessions = Arc::new(Sessions::default());
        let (tx, mut rx) = mpsc::unbounded_channel::<Value>();
        let sink: Sink = Arc::new(move |ev| tx.send(ev).is_ok());

        #[cfg(windows)]
        let spec = crate::local_shells::LocalShellSpec {
            id: "cmd-test".into(),
            name: "CMD Test".into(),
            executable: "cmd.exe".into(),
            args: vec!["/c".into(), "echo ALLTERM_PTY_OK".into()],
            os_icon: "windows".into(),
        };
        #[cfg(not(windows))]
        let spec = crate::local_shells::LocalShellSpec {
            id: "sh-test".into(),
            name: "SH Test".into(),
            executable: "/bin/sh".into(),
            args: vec!["-c".into(), "echo ALLTERM_PTY_OK".into()],
            os_icon: "linux".into(),
        };

        sessions
            .open_local_shell("test-local-pty".into(), spec, store, sink)
            .await
            .unwrap();

        let mut collected = String::new();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        while tokio::time::Instant::now() < deadline {
            let Ok(Some(ev)) =
                tokio::time::timeout(Duration::from_millis(300), rx.recv()).await
            else {
                break;
            };
            let kind = ev["type"].as_str().unwrap_or("");
            if kind == "data" {
                if let Some(chunk) = ev["data"].as_str() {
                    collected.push_str(chunk);
                    if chunk.contains("\x1b[6n") {
                        if let Ok(entry) = sessions.get("test-local-pty") {
                            let _ = entry.input.try_send(Input::Data("\x1b[1;1R".into()));
                        }
                    }
                }
                if let Some(bytes) = ev["bytes"].as_u64() {
                    if let Ok(entry) = sessions.get("test-local-pty") {
                        entry.permits.add_permits(bytes as usize);
                    }
                }
                if collected.contains("ALLTERM_PTY_OK") {
                    break;
                }
            } else if matches!(kind, "exit" | "error") {
                break;
            }
        }
        sessions.close("test-local-pty");
        assert!(
            collected.contains("ALLTERM_PTY_OK"),
            "expected local PTY output to contain ALLTERM_PTY_OK, got: {collected:?}"
        );
    }
}
