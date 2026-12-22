use crate::{
    remote::Item,
    sessions::{Entry, Input, Sessions, Sink},
    store::{Profile, Protocol, Result},
    transfers::Control,
};
use std::{
    future::Future,
    path::Path,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    time::Duration,
};
use suppaftp::{
    list::ListParser,
    tokio::{AsyncRustlsConnector, AsyncRustlsFtpStream as Ftp, AsyncRustlsStream, TransferStream},
    FtpError, Mode, Status,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    sync::{mpsc, watch, Mutex, MutexGuard},
};
type Data = TransferStream<AsyncRustlsStream>;
pub struct Client {
    stream: Mutex<Ftp>,
    socket: std::net::TcpStream,
    stop: watch::Sender<bool>,
    failed: AtomicBool,
    id: String,
    sink: Sink,
}
pub fn path(value: &str) -> Result<()> {
    if value.is_empty() || value.len() > 32768 || value.contains(['\r', '\n', '\0']) {
        Err("FTP 路径为空、过长或包含控制字符".into())
    } else {
        Ok(())
    }
}
fn machine_file(
    line: &str,
) -> std::result::Result<suppaftp::list::File, suppaftp::list::ParseError> {
    let raw = line.strip_prefix(' ').unwrap_or(line);
    if let Some(end) = raw.find("; ") {
        let facts = &raw[..=end];
        for fact in facts.split(';') {
            if let Some((key, value)) = fact.split_once('=') {
                let value = value.to_ascii_lowercase();
                if key.eq_ignore_ascii_case("type")
                    && (value == "os.unix=symlink"
                        || value == "os.unix=slink"
                        || value.starts_with("os.unix=slink:"))
                {
                    let normalized = format!(
                        "{} {}",
                        facts.replacen(fact, "type=link", 1),
                        &raw[end + 2..]
                    );
                    return ListParser::parse_mlsd(&normalized);
                }
            }
        }
    }
    ListParser::parse_mlst(raw)
}
fn unsupported(error: &FtpError) -> bool {
    matches!(error,FtpError::UnexpectedResponse(r)if [500,501,502,504,522].contains(&(r.status as u32)))
}
fn missing(error: &FtpError) -> bool {
    matches!(error,FtpError::UnexpectedResponse(r)if r.status as u32==550)
}
impl Client {
    pub fn stop(&self) {
        let _ = self.socket.shutdown(std::net::Shutdown::Both);
    }
    fn fail(&self, message: &str) {
        if !self.failed.swap(true, Ordering::SeqCst) {
            (self.sink)(serde_json::json!({"id":self.id,"type":"error","data":message}));
            let _ = self.stop.send(true);
            self.stop();
        }
    }
    fn error(&self, error: FtpError) -> String {
        let message = format!("FTP：{error}");
        if !matches!(
            error,
            FtpError::UnexpectedResponse(_) | FtpError::DataConnectionAlreadyOpen
        ) {
            self.fail(&message);
        }
        message
    }
    async fn lock(&self) -> Result<MutexGuard<'_, Ftp>> {
        if self.failed.load(Ordering::SeqCst) {
            return Err("FTP 连接已失效，请重新连接".into());
        }
        let mut stop = self.stop.subscribe();
        if *stop.borrow() {
            return Err("连接已关闭".into());
        }
        tokio::select! {_=stop.changed()=>Err("连接已关闭".into()),v=tokio::time::timeout(Duration::from_secs(30),self.stream.lock())=>v.map_err(|_|"FTP 正在传输，请稍后再试".into())}
    }
    async fn run<T>(&self, future: impl Future<Output = Result<T>>) -> Result<T> {
        let mut stop = self.stop.subscribe();
        if *stop.borrow() {
            return Err("连接已关闭".into());
        }
        tokio::select! {_=stop.changed()=>Err("FTP 会话已取消".into()),v=tokio::time::timeout(Duration::from_secs(30),future)=>match v{Ok(v)=>v,Err(_)=>{self.fail("FTP 操作超时，请重新连接");Err("FTP 操作超时".into())}}}
    }
    async fn listing(&self, ftp: &mut Ftp, path: &str) -> Result<Vec<Item>> {
        let mut machine = true;
        let command = format!("MLSD {path}");
        let first = ftp
            .custom_data_command(command.clone(), &[Status::AboutToSend, Status::AlreadyOpen])
            .await;
        let mut first = match first {
            Err(e) if unsupported(&e) => {
                ftp.set_mode(Mode::Passive);
                ftp.custom_data_command(command, &[Status::AboutToSend, Status::AlreadyOpen])
                    .await
            }
            v => v,
        };
        if first.as_ref().err().is_some_and(unsupported) {
            machine = false;
            first = ftp
                .custom_data_command(
                    format!("LIST {path}"),
                    &[Status::AboutToSend, Status::AlreadyOpen],
                )
                .await;
        }
        let (_, mut data) = first.map_err(|e| self.error(e))?;
        let mut bytes = Vec::new();
        (&mut data)
            .take(16 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|e| e.to_string())?;
        if bytes.len() > 16 * 1024 * 1024 {
            return Err("FTP 目录列表超过 16 MiB，请进入更小的子目录".into());
        }
        data.finish().await.map_err(|e| self.error(e))?;
        let text =
            std::str::from_utf8(&bytes).map_err(|_| "FTP 文件名不是 UTF-8，当前无法安全解析")?;
        let mut items = Vec::new();
        for line in text.lines().filter(|line| !line.is_empty()) {
            if machine
                && line.split_once(' ').is_some_and(|(facts, _)| {
                    facts.split(';').any(|f| {
                        f.eq_ignore_ascii_case("type=cdir") || f.eq_ignore_ascii_case("type=pdir")
                    })
                })
            {
                continue;
            }
            let file = if machine {
                machine_file(line)
            } else {
                ListParser::parse_posix(line).or_else(|_| ListParser::parse_dos(line))
            }
            .map_err(|_| "FTP 目录格式不受支持，未猜测文件类型")?;
            let item = Item::ftp(file);
            if [".", ".."].contains(&item.name.as_str()) {
                continue;
            }
            if item.name.contains(['/', '\\', '\r', '\n', '\0']) || item.name.is_empty() {
                return Err("FTP 服务返回无效文件名".into());
            }
            items.push(item);
        }
        Ok(items)
    }
    async fn metadata(&self, ftp: &mut Ftp, path: &str) -> Result<Option<Item>> {
        match ftp.mlst(Some(path)).await {
            Ok(line) => {
                return Ok(Some(Item::ftp(
                    machine_file(&line).map_err(|_| "FTP MLST 元数据无法解析")?,
                )))
            }
            Err(e) if missing(&e) => {}
            Err(e) if unsupported(&e) => {}
            Err(e) => return Err(self.error(e)),
        }
        if ["/", "."].contains(&path) {
            return Ok(Some(Item {
                name: path.into(),
                directory: true,
                link: false,
                size: 0,
                modified: 0,
                permissions: None,
                uid: None,
                gid: None,
            }));
        }
        let path = path.trim_end_matches('/');
        let (parent, name) = path.rsplit_once('/').unwrap_or((".", path));
        Ok(self
            .listing(ftp, if parent.is_empty() { "/" } else { parent })
            .await?
            .into_iter()
            .find(|item| item.name == name))
    }
    pub async fn list(&self, value: &str) -> Result<Vec<Item>> {
        path(value)?;
        let mut ftp = self.lock().await?;
        self.run(self.listing(&mut ftp, value)).await
    }
    pub async fn stat(&self, value: &str) -> Result<Option<Item>> {
        path(value)?;
        let mut ftp = self.lock().await?;
        self.run(self.metadata(&mut ftp, value)).await
    }
    pub async fn action(&self, kind: &str, from: &str, to: &str) -> Result<()> {
        path(from)?;
        if kind == "rename" {
            path(to)?;
        }
        let mut ftp = self.lock().await?;
        self.run(async {
            let result = match kind {
                "mkdir" => ftp.mkdir(from).await,
                "rename" => ftp.rename(from, to).await,
                "remove" => ftp.rm(from).await,
                "rmdir" => ftp.rmdir(from).await,
                _ => return Err("未知 FTP 文件操作".into()),
            };
            result.map_err(|e| self.error(e))
        })
        .await
    }
    async fn start(&self, ftp: &mut Ftp, value: &str, upload: bool) -> Result<Data> {
        let first = if upload {
            ftp.put_with_stream(value).await
        } else {
            ftp.retr_as_stream(value).await
        };
        match first {
            Err(e) if unsupported(&e) => {
                ftp.set_mode(Mode::Passive);
                if upload {
                    ftp.put_with_stream(value).await
                } else {
                    ftp.retr_as_stream(value).await
                }
                .map_err(|e| self.error(e))
            }
            v => v.map_err(|e| self.error(e)),
        }
    }
    async fn check_target(&self, ftp: &mut Ftp, value: &str) -> Result<bool> {
        match self.metadata(ftp, value).await? {
            Some(item) if item.directory || item.link => {
                Err("目标是目录或链接，未用文件覆盖".into())
            }
            Some(_) => Ok(true),
            None => Ok(false),
        }
    }
    async fn replace(&self, ftp: &mut Ftp, temp: &str, value: &str, control: Option<&Control>) -> Result<()> {
        let exists = self.check_target(ftp, value).await?;
        if let Some(control) = control { control.check()?; }
        // Finish ordered replies before checking cancellation; complete or restore once renaming starts.
        if !exists {
            return ftp.rename(temp, value).await.map_err(|e| self.error(e));
        }
        let backup = format!("{temp}.bak");
        ftp.rename(value, &backup)
            .await
            .map_err(|e| self.error(e))?;
        if let Err(error) = ftp.rename(temp, value).await {
            let restored = ftp.rename(backup.as_str(), value).await;
            return Err(format!(
                "FTP 替换失败：{error}；原文件恢复：{restored:?}；恢复备份：{backup}"
            ));
        }
        ftp.rm(&backup)
            .await
            .map_err(|e| format!("文件已保存，但恢复备份未清理：{backup}（{e}）"))
    }
    async fn read_locked(&self, ftp: &mut Ftp, value: &str) -> Result<Vec<u8>> {
        let meta = self.metadata(ftp, value).await?.ok_or("FTP 文件不存在")?;
        if meta.directory || meta.link {
            return Err("不能编辑目录或链接".into());
        }
        if meta.size > 2 * 1024 * 1024 {
            return Err("文本编辑只支持 2 MB 以内文件".into());
        }
        let mut data = self.start(ftp, value, false).await?;
        let mut bytes = Vec::new();
        (&mut data)
            .take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|e| e.to_string())?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err("文本文件超过 2 MB".into());
        }
        data.finish().await.map_err(|e| self.error(e))?;
        if meta.size > 0 && bytes.len() as u64 != meta.size {
            return Err("FTP 文本内容长度与元数据不一致".into());
        }
        Ok(bytes)
    }
    pub async fn read_text(&self, value: &str) -> Result<Vec<u8>> {
        path(value)?;
        let mut ftp = self.lock().await?;
        self.run(self.read_locked(&mut ftp, value)).await
    }
    pub async fn save_text(
        &self,
        value: &str,
        text: &str,
        expected: &str,
    ) -> Result<serde_json::Value> {
        path(value)?;
        let mut ftp = self.lock().await?;
        let temp = format!("{value}.allterm-{}.tmp", uuid::Uuid::new_v4());
        let outcome = self
            .run(async {
                if crate::files::hash(&self.read_locked(&mut ftp, value).await?) != expected {
                    return Err("远端文件已被其他程序修改，请重新打开后再编辑".into());
                }
                let mut data = self.start(&mut ftp, &temp, true).await?;
                data.write_all(text.as_bytes())
                    .await
                    .map_err(|e| e.to_string())?;
                data.finish().await.map_err(|e| self.error(e))?;
                if crate::files::hash(&self.read_locked(&mut ftp, value).await?) != expected {
                    return Err("保存期间远端文件发生变化，已阻止覆盖".into());
                }
                self.replace(&mut ftp, &temp, value, None).await?;
                Ok(serde_json::json!({"hash":crate::files::hash(text.as_bytes())}))
            })
            .await;
        if let Err(error) = outcome {
            let cleanup = self
                .run(async {
                    match ftp.rm(&temp).await {
                        Ok(()) => Ok(()),
                        Err(e) if missing(&e) => Ok(()),
                        Err(e) => Err(self.error(e)),
                    }
                })
                .await;
            return Err(format!("{error}；临时文件：{temp}；如替换中断，恢复备份：{temp}.bak；临时文件清理：{cleanup:?}"));
        }
        outcome
    }
    pub async fn copy(
        &self,
        local: &Path,
        remote: &str,
        upload: bool,
        control: &mut Control,
        mut progress: impl FnMut(u64, u64),
    ) -> Result<()> {
        path(remote)?;
        let mut ftp = self.lock().await?;
        control.check()?;
        let temp = format!("{remote}.allterm-{}.tmp", uuid::Uuid::new_v4());
        let local_temp = local.with_extension(format!("allterm-{}.tmp", uuid::Uuid::new_v4()));
        let outcome = async {
            if upload {
                self.run(self.check_target(&mut ftp, remote)).await?;
                control.check()?;
                let mut source = tokio::fs::File::open(local)
                    .await
                    .map_err(|e| e.to_string())?;
                let total = source.metadata().await.map_err(|e| e.to_string())?.len();
                let mut data = self.run(self.start(&mut ftp, &temp, true)).await?;
                if let Err(error) =
                    crate::files::copy_stream(&mut source, &mut data, total, control, &mut progress)
                        .await
                {
                    let cleanup = self
                        .run(async {
                            if control.check().is_err() {
                                ftp.abort(data).await
                            } else {
                                data.finish().await
                            }
                            .map_err(|e| self.error(e))
                        })
                        .await;
                    if let Err(cleanup) = cleanup {
                        self.fail(&format!("FTP 传输回复清理失败：{cleanup}"));
                    }
                    return Err(error);
                }
                self.run(async { data.finish().await.map_err(|e| self.error(e)) })
                    .await?;
                control.check()?;
                self.run(self.replace(&mut ftp, &temp, remote, Some(control))).await?;
            } else {
                let total = self
                    .run(self.metadata(&mut ftp, remote))
                    .await?
                    .ok_or("FTP 文件不存在")?
                    .size;
                let mut data = self.run(self.start(&mut ftp, remote, false)).await?;
                let mut target = tokio::fs::OpenOptions::new()
                    .create_new(true)
                    .write(true)
                    .open(&local_temp)
                    .await
                    .map_err(|e| e.to_string())?;
                if let Err(error) =
                    crate::files::copy_stream(&mut data, &mut target, total, control, &mut progress)
                        .await
                {
                    let cleanup = self
                        .run(async {
                            if control.check().is_err() {
                                ftp.abort(data).await
                            } else {
                                data.finish().await
                            }
                            .map_err(|e| self.error(e))
                        })
                        .await;
                    if let Err(cleanup) = cleanup {
                        self.fail(&format!("FTP 传输回复清理失败：{cleanup}"));
                    }
                    return Err(error);
                }
                target.shutdown().await.map_err(|e| e.to_string())?;
                drop(target);
                self.run(async { data.finish().await.map_err(|e| self.error(e)) })
                    .await?;
                control.check()?;
                tokio::fs::rename(&local_temp, local)
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Ok::<_, String>(())
        }
        .await;
        if let Err(error) = outcome {
            if upload {
                let cleanup = self
                    .run(async {
                        match ftp.rm(&temp).await {
                            Ok(()) => Ok(()),
                            Err(e) if missing(&e) => Ok(()),
                            Err(e) => Err(self.error(e)),
                        }
                    })
                    .await;
                if let Err(cleanup) = cleanup {
                    return Err(format!("{error}；临时文件 {temp} 清理失败：{cleanup}"));
                }
            } else {
                let _ = tokio::fs::remove_file(&local_temp).await;
            }
            return Err(error);
        }
        Ok(())
    }
}
async fn build_tls_connector(ca_path: &str) -> Result<suppaftp::tokio_rustls::TlsConnector> {
    use rustls::pki_types::{pem::PemObject, CertificateDer};
    let mut roots = rustls::RootCertStore::empty();
    roots.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    if !ca_path.is_empty() {
        let file = tokio::fs::File::open(ca_path)
            .await
            .map_err(|e| e.to_string())?;
        let mut bytes = Vec::new();
        file.take(2 * 1024 * 1024 + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|e| e.to_string())?;
        if bytes.len() > 2 * 1024 * 1024 {
            return Err("CA 文件超过 2 MiB".into());
        }
        let mut count = 0;
        for cert in CertificateDer::pem_slice_iter(&bytes) {
            roots
                .add(cert.map_err(|e| e.to_string())?)
                .map_err(|e| e.to_string())?;
            count += 1;
        }
        if count == 0 {
            return Err("CA 文件不包含 PEM 证书".into());
        }
    }
    #[allow(deprecated)]
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::ring::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .map_err(|e| e.to_string())?
    .with_root_certificates(roots)
    .with_no_client_auth();
    Ok(suppaftp::tokio_rustls::TlsConnector::from(Arc::new(config)))
}

pub async fn open(
    sessions: Arc<Sessions>,
    id: String,
    entry: Arc<Entry>,
    profile: Profile,
    password: String,
    mut input: mpsc::Receiver<Input>,
    mut closed: watch::Receiver<bool>,
    _output: mpsc::Sender<Vec<u8>>,
) -> Result<()> {
    let profile = profile.validate()?;
    if password.contains(['\r', '\n', '\0']) {
        return Err("FTP 密码不能包含换行或 NUL".into());
    }
    let setup = async {
        let tls_connector = if profile.protocol.ftps_tls() {
            Some(build_tls_connector(&profile.ca_path).await?)
        } else {
            None
        };

        let (mut ftp, closer, peer) = if profile.protocol == Protocol::FtpsImplicit {
            let tls = tls_connector.unwrap();
            let ftp = Ftp::connect_secure_implicit(
                (profile.host.as_str(), profile.port),
                AsyncRustlsConnector::from(tls),
                &profile.host,
            )
            .await
            .map_err(|e| format!("隐式 FTPS（990）连接或 TLS 验证失败：{e}"))?;
            let addrs = tokio::net::lookup_host((profile.host.as_str(), profile.port))
                .await
                .map_err(|e| e.to_string())?
                .next()
                .ok_or("无法解析 FTPS 主机地址")?;
            let dummy = tokio::net::TcpStream::connect((profile.host.as_str(), profile.port))
                .await
                .map_err(|e| e.to_string())?
                .into_std()
                .map_err(|e| e.to_string())?;
            (ftp, dummy, addrs.ip())
        } else {
            let socket = tokio::net::TcpStream::connect((profile.host.as_str(), profile.port))
                .await
                .map_err(|e| e.to_string())?;
            socket.set_nodelay(true).map_err(|e| e.to_string())?;
            let peer = socket.peer_addr().map_err(|e| e.to_string())?.ip();
            let socket = socket.into_std().map_err(|e| e.to_string())?;
            let closer = socket.try_clone().map_err(|e| e.to_string())?;
            let socket = tokio::net::TcpStream::from_std(socket).map_err(|e| e.to_string())?;
            let mut ftp = Ftp::connect_with_stream(socket)
                .await
                .map_err(|e| e.to_string())?;
            if let Some(tls) = tls_connector {
                ftp = ftp
                    .into_secure(AsyncRustlsConnector::from(tls), &profile.host)
                    .await
                    .map_err(|e| format!("FTPS 证书或 TLS 验证失败：{e}"))?;
            }
            (ftp, closer, peer)
        };
        ftp.login(&profile.username, &password)
            .await
            .map_err(|e| format!("FTP 登录失败：{e}"))?;
        ftp.transfer_type(suppaftp::types::FileType::Binary)
            .await
            .map_err(|e| e.to_string())?;
        ftp.set_mode(Mode::ExtendedPassive);
        ftp.set_passive_nat_workaround(true);
        ftp = ftp.passive_stream_builder(move |addr| {
            Box::pin(async move {
                if addr.ip() != peer {
                    return Err(FtpError::ConnectionError(std::io::Error::other(
                        "FTP 数据连接地址与控制连接不一致",
                    )));
                }
                tokio::time::timeout(
                    Duration::from_secs(15),
                    tokio::net::TcpStream::connect(addr),
                )
                .await
                .map_err(|_| FtpError::ConnectionError(std::io::ErrorKind::TimedOut.into()))?
                .map_err(FtpError::ConnectionError)
            })
        });
        Ok::<_, String>(Arc::new(Client {
            stream: Mutex::new(ftp),
            socket: closer,
            stop: entry.cancel.clone(),
            failed: AtomicBool::new(false),
            id: id.clone(),
            sink: entry.sink.clone(),
        }))
    };
    let client = tokio::select! {_=closed.changed()=>return Err("FTP 连接已取消".into()),v=tokio::time::timeout(Duration::from_secs(30),setup)=>v.map_err(|_|"FTP 连接或认证超时")??};
    entry
        .ftp
        .set(client.clone())
        .map_err(|_| "FTP 初始化重复")?;
    entry.emit(&id, "ready", "");
    tokio::spawn(async move {
        loop {
            tokio::select! {_=closed.changed()=>break,v=input.recv()=>match v{Some(Input::Close)|None=>break,_=>{}},_=tokio::time::sleep(Duration::from_secs(30))=>{if let Ok(mut ftp)=client.stream.try_lock(){let _=client.run(async{ftp.noop().await.map_err(|e|client.error(e))}).await;}}}
        }
        client.stop();
        entry.close();
        sessions.0.lock().unwrap().remove(&id);
        if !client.failed.load(Ordering::SeqCst) {
            entry.emit(&id, "exit", "FTP 文件连接已关闭");
        }
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use std::io::{BufRead, Write};
    struct Fixture {
        child: std::process::Child,
        data: Value,
    }
    impl Fixture {
        fn new(options: Value) -> Self {
            let mut child = std::process::Command::new("node")
                .arg(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/ftp-fixture-server.cjs"))
                .arg(options.to_string())
                .stdin(std::process::Stdio::piped())
                .stdout(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            let mut line = String::new();
            std::io::BufReader::new(child.stdout.take().unwrap())
                .read_line(&mut line)
                .unwrap();
            Self {
                child,
                data: serde_json::from_str(&line).unwrap(),
            }
        }
        fn profile(&self, secure: bool) -> Profile {
            serde_json::from_value(json!({"id":"ftp","name":"FTP fixture","protocol":if secure{"ftps"}else{"ftp"},"host":"localhost","port":self.data["port"],"username":"tester","caPath":if secure{self.data["caPath"].as_str().unwrap()}else{""}})).unwrap()
        }
    }
    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = self.child.stdin.as_mut().unwrap().write_all(b"exit\n");
            for _ in 0..30 {
                if self.child.try_wait().unwrap().is_some() {
                    return;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            let _ = self.child.kill();
        }
    }
    async fn session(
        f: &Fixture,
        secure: bool,
    ) -> (Arc<Sessions>, Arc<crate::store::Store>, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let store =
            Arc::new(crate::store::Store::load(dir.path().join("connections.json")).unwrap());
        let sessions = Arc::new(Sessions::default());
        sessions
            .open(
                "ftp".into(),
                Some(f.profile(secure)),
                "test-password".into(),
                String::new(),
                store.clone(),
                Arc::new(|_| true),
            )
            .await
            .unwrap();
        (sessions, store, dir)
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ftp_and_ftps_real_listing_transfer_actions_and_certificate_validation() {
        for secure in [false, true] {
            let f = Fixture::new(json!({"requireTls":secure}));
            let (sessions, store, dir) = session(&f, secure).await;
            let rows = crate::files::list(&sessions, "ftp", ".").await.unwrap();
            assert!(rows
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["name"] == "hello.txt"));
            let source = dir.path().join("upload.bin");
            std::fs::write(&source, vec![42u8; 256 * 1024]).unwrap();
            crate::files::transfer_paths(sessions.clone(), "ftp", &source, "/uploaded.bin", true)
                .await
                .unwrap();
            let error =
                crate::files::transfer_paths(sessions.clone(), "ftp", &source, "/folder", true)
                    .await
                    .unwrap_err();
            assert!(
                error.contains("目录"),
                "a file must not replace a directory: {error}"
            );
            assert!(Path::new(f.data["root"].as_str().unwrap())
                .join("folder/nested.txt")
                .is_file());
            let destination = dir.path().join("download.bin");
            crate::files::transfer_paths(
                sessions.clone(),
                "ftp",
                &destination,
                "/uploaded.bin",
                false,
            )
            .await
            .unwrap();
            assert_eq!(
                std::fs::read(&source).unwrap(),
                std::fs::read(&destination).unwrap()
            );
            crate::files::action(&sessions, "ftp", "/", "mkdir", "created", false)
                .await
                .unwrap();
            crate::files::action(&sessions, "ftp", "/created", "rename", "renamed", true)
                .await
                .unwrap();
            crate::files::action(&sessions, "ftp", "/renamed", "remove", "", true)
                .await
                .unwrap();
            assert!(!Path::new(f.data["root"].as_str().unwrap())
                .join("renamed")
                .exists());
            if secure {
                let mut p = f.profile(true);
                p.ca_path.clear();
                assert!(sessions
                    .open(
                        "untrusted".into(),
                        Some(p),
                        "test-password".into(),
                        String::new(),
                        store.clone(),
                        Arc::new(|_| true)
                    )
                    .await
                    .unwrap_err()
                    .contains("证书"));
                let mut p = f.profile(true);
                p.host = "127.0.0.1".into();
                assert!(sessions
                    .open(
                        "wrong-host".into(),
                        Some(p),
                        "test-password".into(),
                        String::new(),
                        store.clone(),
                        Arc::new(|_| true)
                    )
                    .await
                    .unwrap_err()
                    .contains("证书"));
            }
            let mut p = f.profile(secure);
            p.username = "wrong".into();
            assert!(sessions
                .open(
                    "wrong-password".into(),
                    Some(p),
                    "wrong".into(),
                    String::new(),
                    store,
                    Arc::new(|_| true)
                )
                .await
                .is_err());
            sessions.close_all();
        }
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ftp_legacy_list_and_pasv_fallback() {
        let f = Fixture::new(json!({"noEpsv":true,"noMlsd":true,"noMlst":true}));
        let (sessions, _, _dir) = session(&f, false).await;
        let rows = crate::files::list(&sessions, "ftp", "/").await.unwrap();
        assert!(rows
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["name"] == "hello.txt"));
        let remote = crate::remote::Remote(&sessions.get("ftp").unwrap());
        assert!(remote.try_exists("/hello.txt").await.unwrap());
        assert!(!remote.try_exists("/missing.txt").await.unwrap());
        sessions.close_all();
    }
    async fn wait_job(service: &crate::transfers::Transfers, id: &str) -> Value {
        tokio::time::timeout(Duration::from_secs(20), async {
            loop {
                let row = service
                    .list()
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|r| r["id"] == id)
                    .unwrap()
                    .clone();
                if !["queued", "running", "canceling"].contains(&row["status"].as_str().unwrap()) {
                    break row;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .unwrap()
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn cancel_ftp_commit_metadata_preserves_target_and_control_reply_order() {
        for secure in [false, true] {
            for mode in ["existing", "missing", "normal"] {
                let cancel=mode!="normal";
                let f=Fixture::new(json!({"requireTls":secure,"delayCommitMetadata":cancel}));
                let (sessions,_,dir)=session(&f,secure).await;
                let root=Path::new(f.data["root"].as_str().unwrap());let remote=root.join("protected.bin");
                if mode!="missing" {std::fs::write(&remote,b"REMOTE-ORIGINAL").unwrap();}
                let source=dir.path().join("payload.bin");std::fs::write(&source,b"NEW-PAYLOAD").unwrap();
                let service=Arc::new(crate::transfers::Transfers::default());
                let job=service.enqueue(sessions.clone(),"ftp",true,vec![(source,"/protected.bin".into())],None).unwrap();
                if cancel {
                    tokio::time::timeout(Duration::from_secs(5),async{while !root.join("commit-pending").exists(){tokio::time::sleep(Duration::from_millis(10)).await;}}).await.unwrap();
                    if mode=="missing" {assert!(!remote.exists());}else{assert_eq!(std::fs::read(&remote).unwrap(),b"REMOTE-ORIGINAL");}
                    service.cancel(job["id"].as_str().unwrap()).unwrap();
                }
                let destination=dir.path().join("next.txt");let next=service.enqueue(sessions.clone(),"ftp",false,vec![(destination.clone(),"/hello.txt".into())],Some(std::fs::canonicalize(dir.path()).unwrap())).unwrap();
                let finished=tokio::time::timeout(Duration::from_secs(5),wait_job(&service,job["id"].as_str().unwrap())).await.unwrap();
                if mode=="missing" {assert!(!remote.exists(),"FTPS={secure}: canceled commit created target");}
                else {assert_eq!(std::fs::read(&remote).unwrap(),if cancel{b"REMOTE-ORIGINAL".as_slice()}else{b"NEW-PAYLOAD".as_slice()},"FTPS={secure}/{mode}: canceled commit replaced target");}
                assert_eq!(finished["status"],if cancel{"canceled"}else{"completed"},"FTPS={secure}/{mode}: {finished}");
                assert!(!std::fs::read_dir(root).unwrap().any(|e|e.unwrap().file_name().to_string_lossy().contains(".allterm-")),"FTPS={secure}/{mode}: temporary or backup remains");
                if cancel {assert!(root.join("commit-replied").exists(),"ordered metadata reply was abandoned");}
                assert_eq!(tokio::time::timeout(Duration::from_secs(2),wait_job(&service,next["id"].as_str().unwrap())).await.unwrap()["status"],"completed");
                assert_eq!(std::fs::read(destination).unwrap(),std::fs::read(root.join("hello.txt")).unwrap());
                assert!(crate::files::list(&sessions,"ftp","/").await.unwrap().as_array().unwrap().iter().any(|item|item["name"]=="hello.txt"));
                sessions.close_all();
            }
        }
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ftp_recursive_queue_edit_conflict_and_cancel_preserve_originals() {
        for secure in [false, true] {
            let f = Fixture::new(json!({"requireTls":secure,"writeDelayMs":5,"readDelayMs":5}));
            let (sessions, _, dir) = session(&f, secure).await;
            let root = Path::new(f.data["root"].as_str().unwrap());
            let source = dir.path().join("tree");
            std::fs::create_dir_all(source.join("empty")).unwrap();
            std::fs::create_dir(source.join("nested")).unwrap();
            std::fs::write(source.join("nested/中文 file.txt"), "中文往返").unwrap();
            let out = dir.path().join("output");
            std::fs::create_dir(&out).unwrap();
            let service = Arc::new(crate::transfers::Transfers::default());
            let upload = service
                .enqueue(
                    sessions.clone(),
                    "ftp",
                    true,
                    vec![(source, "/tree".into())],
                    None,
                )
                .unwrap();
            let download = service
                .enqueue(
                    sessions.clone(),
                    "ftp",
                    false,
                    vec![(out.join("tree"), "/tree".into())],
                    Some(std::fs::canonicalize(&out).unwrap()),
                )
                .unwrap();
            let uploaded = wait_job(&service, upload["id"].as_str().unwrap()).await;
            assert_eq!(uploaded["status"], "completed", "{uploaded}");
            let downloaded = wait_job(&service, download["id"].as_str().unwrap()).await;
            assert_eq!(downloaded["status"], "completed", "{downloaded}");
            assert!(out.join("tree/empty").is_dir());
            assert_eq!(
                std::fs::read_to_string(out.join("tree/nested/中文 file.txt")).unwrap(),
                "中文往返"
            );
            let text = crate::files::read_text(&sessions, "ftp", "/hello.txt")
                .await
                .unwrap();
            crate::files::save_text(
                &sessions,
                "ftp",
                "/hello.txt",
                "edited 中文\n",
                text["hash"].as_str().unwrap(),
            )
            .await
            .unwrap();
            assert_eq!(
                std::fs::read_to_string(root.join("hello.txt")).unwrap(),
                "edited 中文\n"
            );
            assert!(crate::files::save_text(
                &sessions,
                "ftp",
                "/hello.txt",
                "stale",
                text["hash"].as_str().unwrap()
            )
            .await
            .unwrap_err()
            .contains("修改"));
            let large = dir.path().join("large.bin");
            std::fs::write(&large, vec![17u8; 4 * 1024 * 1024]).unwrap();
            std::fs::write(root.join("protected.bin"), b"ORIGINAL").unwrap();
            for upload in [true, false] {
                let local = if upload {
                    large.clone()
                } else {
                    std::fs::write(root.join("download.bin"), vec![42u8; 4 * 1024 * 1024]).unwrap();
                    let p = dir.path().join("protected-local.bin");
                    std::fs::write(&p, b"LOCAL-ORIGINAL").unwrap();
                    p
                };
                let entry = sessions.get("ftp").unwrap();
                let (stop, rx) = watch::channel(false);
                let mut control = Control {
                    cancel: rx,
                    session: entry.cancel.subscribe(),
                };
                let error = crate::files::copy_file(
                    entry,
                    &local,
                    if upload {
                        "/protected.bin"
                    } else {
                        "/download.bin"
                    },
                    upload,
                    &mut control,
                    |done, total| {
                        if done > 0 && done < total {
                            let _ = stop.send(true);
                        }
                    },
                )
                .await
                .unwrap_err();
                assert!(error.contains("取消"), "{error}");
                if upload {
                    assert_eq!(
                        std::fs::read(root.join("protected.bin")).unwrap(),
                        b"ORIGINAL"
                    );
                } else {
                    assert_eq!(std::fs::read(local).unwrap(), b"LOCAL-ORIGINAL");
                }
                crate::files::list(&sessions, "ftp", "/").await.unwrap();
            }
            assert!(!std::fs::read_dir(root).unwrap().any(|e| e
                .unwrap()
                .file_name()
                .to_string_lossy()
                .contains(".allterm-")));
            sessions.close_all();
        }
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn ftp_replacement_failure_and_truncated_download_keep_originals() {
        let f = Fixture::new(json!({"failCommitRename":true,"truncateDownloadBytes":256}));
        let (sessions, _, dir) = session(&f, false).await;
        let root = Path::new(f.data["root"].as_str().unwrap());
        std::fs::write(root.join("protected.bin"), b"ORIGINAL").unwrap();
        let source = dir.path().join("source");
        std::fs::write(&source, b"replacement").unwrap();
        let error =
            crate::files::transfer_paths(sessions.clone(), "ftp", &source, "/protected.bin", true)
                .await
                .unwrap_err();
        assert!(error.contains("替换失败"), "{error}");
        assert_eq!(
            std::fs::read(root.join("protected.bin")).unwrap(),
            b"ORIGINAL"
        );
        std::fs::write(root.join("large.bin"), vec![7u8; 1024 * 1024]).unwrap();
        let local = dir.path().join("protected");
        std::fs::write(&local, b"LOCAL").unwrap();
        let error =
            crate::files::transfer_paths(sessions.clone(), "ftp", &local, "/large.bin", false)
                .await
                .unwrap_err();
        assert!(error.contains("字节数不一致"), "{error}");
        assert_eq!(std::fs::read(&local).unwrap(), b"LOCAL");
        crate::files::list(&sessions, "ftp", "/").await.unwrap();
        sessions.close_all();
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn oversized_ftp_and_ftps_downloads_keep_originals() {
        for secure in [false,true] {
            let f = Fixture::new(json!({"reportedFileSize":3}));
            let (sessions, _, dir) = session(&f,secure).await;
            let root = Path::new(f.data["root"].as_str().unwrap());
            std::fs::write(root.join("oversized.bin"),vec![7u8;128*1024]).unwrap();
            let destination = dir.path().join("protected.bin");
            std::fs::write(&destination,b"original contents").unwrap();
            let error = tokio::time::timeout(std::time::Duration::from_secs(10),crate::files::transfer_paths(sessions.clone(),"ftp",&destination,"/oversized.bin",false)).await.unwrap().unwrap_err();
            assert!(error.contains("字节数不一致"),"{error}");
            assert_eq!(std::fs::read(&destination).unwrap(),b"original contents");
            assert!(std::fs::read_dir(dir.path()).unwrap().all(|entry|entry.unwrap().path().extension().is_none_or(|ext|ext!="tmp")));
            sessions.close_all();
        }
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn closed_ftp_and_ftps_sessions_release_only_their_queued_jobs() {
        for secure in [false,true] {
            let f = Fixture::new(json!({"writeDelayMs":200}));
            let (sessions,store,dir) = session(&f,secure).await;
            sessions.open("closing".into(),Some(f.profile(secure)),"test-password".into(),String::new(),store,Arc::new(|_|true)).await.unwrap();
            let service = Arc::new(crate::transfers::Transfers::default());
            let busy = dir.path().join("busy.bin");std::fs::write(&busy,vec![7u8;8*1024*1024]).unwrap();
            let closed = dir.path().join("closed.bin");std::fs::write(&closed,b"closed").unwrap();
            let survivor = dir.path().join("survivor.bin");std::fs::write(&survivor,b"survivor").unwrap();
            let first = service.enqueue(sessions.clone(),"ftp",true,vec![(busy,"/busy.bin".into())],None).unwrap();
            tokio::time::timeout(std::time::Duration::from_secs(5),async{loop{if service.list().as_array().unwrap().iter().any(|j|j["id"]==first["id"]&&j["status"]=="running"){break;}tokio::time::sleep(std::time::Duration::from_millis(10)).await;}}).await.unwrap();
            let entry = sessions.get("closing").unwrap();let weak = Arc::downgrade(&entry);drop(entry);
            let second = service.enqueue(sessions.clone(),"closing",true,vec![(closed,"/closed.bin".into())],None).unwrap();
            let keep = service.enqueue(sessions.clone(),"ftp",true,vec![(survivor,"/survivor.bin".into())],None).unwrap();
            sessions.close("closing");
            let released = tokio::time::timeout(std::time::Duration::from_secs(2),async{loop{if weak.upgrade().is_none(){break;}tokio::time::sleep(std::time::Duration::from_millis(10)).await;}}).await.is_ok();
            let status = service.list().as_array().unwrap().iter().find(|j|j["id"]==second["id"]).unwrap()["status"].clone();
            assert!(service.list().as_array().unwrap().iter().any(|j|j["id"]==first["id"]&&j["status"]=="running"));
            assert!(service.list().as_array().unwrap().iter().any(|j|j["id"]==keep["id"]&&j["status"]=="queued"));
            service.cancel(first["id"].as_str().unwrap()).unwrap();wait_job(&service,first["id"].as_str().unwrap()).await;
            let kept = wait_job(&service,keep["id"].as_str().unwrap()).await;sessions.close_all();
            assert_eq!(status,"canceled");assert!(released);assert_eq!(kept["status"],"completed");
            let root=Path::new(f.data["root"].as_str().unwrap());assert!(!root.join("closed.bin").exists());assert_eq!(std::fs::read(root.join("survivor.bin")).unwrap(),b"survivor");
        }
    }
    #[test]
    fn unix_link_machine_metadata_is_skipped_without_losing_name() {
        for kind in ["OS.unix=slink:/target", "OS.unix=symlink", "link"] {
            let line = format!(" type={kind};size=0;modify=20260101000000; linked name; x");
            let file = machine_file(&line).unwrap();
            assert!(file.is_symlink());
            assert_eq!(file.name(), "linked name; x");
        }
        let file = machine_file("type=file;size=4;modify=20260101000000; 普通 file.txt").unwrap();
        assert!(file.is_file());
        assert_eq!(file.size(), 4);
        assert_eq!(file.name(), "普通 file.txt");
    }
    #[test]
    fn ftp_paths_reject_command_injection() {
        for value in ["", "/file\r\nDELE other", "a\0b"] {
            assert!(path(value).is_err());
        }
        assert!(path("/中文 file.txt").is_ok());
    }
}
