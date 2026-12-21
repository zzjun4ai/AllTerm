use crate::{sessions::Sessions, store::Result};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::watch,
};
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    pub id: String,
    pub kind: String,
    pub listen_port: u16,
    pub target_host: String,
    pub target_port: u16,
}
pub struct Tunnel {
    pub rule: Rule,
    pub stop: watch::Sender<bool>,
    pub task: Option<tokio::task::JoinHandle<()>>,
}
#[derive(Clone)]
pub struct RemoteTarget {
    pub host: String,
    pub port: u16,
    pub stop: watch::Receiver<bool>,
    pub session_stop: watch::Receiver<bool>,
}
pub type Registry = Arc<Mutex<HashMap<String, Tunnel>>>;
pub type RemoteTargets = Arc<Mutex<HashMap<u32, RemoteTarget>>>;
pub fn list(sessions: &Sessions, id: &str) -> Result<Value> {
    let entry = sessions.get(id)?;
    let registry = entry.tunnels.lock().unwrap();
    Ok(json!(registry
        .values()
        .map(|t| t.rule.clone())
        .collect::<Vec<_>>()))
}
async fn remote_request<T>(
    entry: &crate::sessions::Entry,
    request: impl std::future::Future<Output = std::result::Result<T, russh::Error>>,
) -> Result<T> {
    let mut closed = entry.cancel.subscribe();
    if *closed.borrow() { return Err("SSH 会话已关闭".into()); }
    let reply = tokio::select! {
        _ = closed.changed() => return Err("SSH 会话已关闭".into()),
        reply = tokio::time::timeout(Duration::from_secs(15), request) => reply,
    };
    match reply {
        Ok(result) => result.map_err(|e| e.to_string()),
        Err(_) => {
            // A timed-out global request can leave an unknown listener and ordered reply outstanding.
            entry.close();
            Err("远程转发请求超时，已关闭 SSH 会话以清理远端监听，请重新连接".into())
        }
    }
}
pub async fn create(sessions: &Sessions, id: &str, mut rule: Rule) -> Result<Value> {
    if !["local", "remote"].contains(&rule.kind.as_str())
        || rule.target_port == 0
        || rule.target_host.is_empty()
        || rule.target_host.chars().any(char::is_whitespace)
    {
        return Err("隧道类型、目标主机或端口无效".into());
    }
    let entry = sessions.get(id)?;
    let ssh = entry.ssh.get().cloned().ok_or("请选择已连接的 SSH 会话")?;
    let mut session_stop = entry.cancel.subscribe();
    if *session_stop.borrow() {
        return Err("SSH 会话已关闭".into());
    }
    rule.id = uuid::Uuid::new_v4().to_string();
    let (stop, mut stopped) = watch::channel(false);
    if rule.kind == "local" {
        let listener = TcpListener::bind(("127.0.0.1", rule.listen_port))
            .await
            .map_err(|e| format!("本地端口监听失败：{e}"))?;
        rule.listen_port = listener.local_addr().map_err(|e| e.to_string())?.port();
        let target_host = rule.target_host.clone();
        let target_port = rule.target_port;
        let registry = entry.tunnels.clone();
        let tunnel_id = rule.id.clone();
        let sink = entry.sink.clone();
        let session_id = id.to_string();
        let task = tokio::spawn(async move {
            loop {
                let accepted = tokio::select! {_=stopped.changed()=>break,_=session_stop.changed()=>break,result=listener.accept()=>result};
                let Ok((mut socket, origin)) = accepted else {
                    break;
                };
                let ssh = ssh.clone();
                let host = target_host.clone();
                let mut closed = stopped.clone();
                let mut session_closed = session_stop.clone();
                let sink = sink.clone();
                let id = session_id.clone();
                tokio::spawn(async move {
                    let result = async {
                        let channel = tokio::time::timeout(
                            Duration::from_secs(15),
                            ssh.channel_open_direct_tcpip(
                                host,
                                target_port as u32,
                                origin.ip().to_string(),
                                origin.port() as u32,
                            ),
                        )
                        .await
                        .map_err(|_| "隧道目标连接超时".to_string())?
                        .map_err(|e| e.to_string())?;
                        let mut stream = channel.into_stream();
                        tokio::io::copy_bidirectional(&mut socket, &mut stream)
                            .await
                            .map_err(|e| e.to_string())?;
                        Ok::<_, String>(())
                    };
                    tokio::select! {_=closed.changed()=>{},_=session_closed.changed()=>{},result=result=>{if let Err(error)=result{sink(json!({"id":id,"type":"tunnel-error","data":error}));}}}
                });
            }
            registry.lock().unwrap().remove(&tunnel_id);
        });
        entry.tunnels.lock().unwrap().insert(
            rule.id.clone(),
            Tunnel {
                rule: rule.clone(),
                stop,
                task: Some(task),
            },
        );
    } else {
        let allocated = remote_request(&entry, ssh.tcpip_forward("127.0.0.1", rule.listen_port as u32)).await?;
        if rule.listen_port == 0 {
            rule.listen_port = u16::try_from(allocated).map_err(|_| "服务端返回的端口无效")?;
        }
        entry.remote_targets.lock().unwrap().insert(
            rule.listen_port as u32,
            RemoteTarget {
                host: rule.target_host.clone(),
                port: rule.target_port,
                stop: stopped.clone(),
                session_stop: session_stop.clone(),
            },
        );
        entry.tunnels.lock().unwrap().insert(
            rule.id.clone(),
            Tunnel {
                rule: rule.clone(),
                stop,
                task: None,
            },
        );
    }
    Ok(json!(rule))
}
pub async fn remove(sessions: &Sessions, id: &str, tunnel_id: &str) -> Result<Value> {
    let entry = sessions.get(id)?;
    let (rule, stop) = {
        let registry = entry.tunnels.lock().unwrap();
        let tunnel = registry.get(tunnel_id).ok_or("隧道不存在")?;
        (tunnel.rule.clone(), tunnel.stop.clone())
    };
    if rule.kind == "remote" {
        // Some servers acknowledge cancellation only after active sockets close.
        let _ = stop.send(true);
        remote_request(&entry, entry.ssh.get().ok_or("SSH 会话已关闭")?
            .cancel_tcpip_forward("127.0.0.1", rule.listen_port as u32)).await?;
        entry
            .remote_targets
            .lock()
            .unwrap()
            .remove(&(rule.listen_port as u32));
    }
    let tunnel = entry.tunnels.lock().unwrap().remove(tunnel_id);
    if let Some(tunnel) = tunnel {
        let _ = tunnel.stop.send(true);
        if let Some(task) = tunnel.task {
            let _ = task.await;
        }
    }
    Ok(json!({"ok":true}))
}
pub async fn incoming(
    target: RemoteTarget,
    channel: russh::Channel<russh::client::Msg>,
    reply: russh::client::ChannelOpenHandle,
) {
    let mut stop = target.stop;
    let mut session_stop = target.session_stop;
    let work = async {
        let Ok(Ok(mut socket)) = tokio::time::timeout(
            Duration::from_secs(10),
            TcpStream::connect((target.host.as_str(), target.port)),
        )
        .await
        else {
            return;
        };
        reply.accept().await;
        let mut stream = channel.into_stream();
        let _ = tokio::io::copy_bidirectional(&mut socket, &mut stream).await;
    };
    tokio::select! {_=stop.changed()=>{},_=session_stop.changed()=>{},_=work=>{}}
}
