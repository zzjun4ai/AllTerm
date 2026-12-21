use crate::{
    sessions::{Entry, Verifier},
    store::{Profile, Result},
};
use russh::client::{Handle, KeyboardInteractiveAuthResponse as Response, Prompt};
use std::{sync::Arc, time::Duration};
use tokio::sync::{oneshot, watch};
pub struct Pending {
    id: String,
    count: usize,
    sender: oneshot::Sender<Vec<String>>,
}

pub fn reply(entry: &Entry, id: &str, values: Vec<String>) -> Result<()> {
    if values.len() > 32
        || values.iter().any(|s| s.len() > 16384)
        || values.iter().map(String::len).sum::<usize>() > 65536
    {
        return Err("认证响应过长".into());
    }
    let mut pending = entry.auth.lock().unwrap();
    let request = pending.as_ref().ok_or("认证请求已结束或取消")?;
    if request.id != id {
        return Err("认证请求已过期".into());
    }
    if request.count != values.len() {
        return Err("认证响应数量与提示不符".into());
    }
    pending
        .take()
        .unwrap()
        .sender
        .send(values)
        .map_err(|_| "认证请求已结束或取消".into())
}
async fn request(
    entry: &Arc<Entry>,
    session: &str,
    profile: &Profile,
    name: &str,
    instructions: &str,
    prompts: &[Prompt],
    closed: &mut watch::Receiver<bool>,
    wait: Duration,
) -> Result<Vec<String>> {
    if prompts.len() > 32
        || name.len() > 4096
        || instructions.len() > 16384
        || prompts.iter().any(|p| p.prompt.len() > 4096)
        || prompts.iter().map(|p| p.prompt.len()).sum::<usize>() > 65536
    {
        return Err("SSH 认证提示过多或过长".into());
    }
    if *closed.borrow() {
        return Err("SSH 交互认证已取消".into());
    }
    let id = uuid::Uuid::new_v4().to_string();
    let mut event = serde_json::json!({"id":session,"type":"auth-challenge","requestId":id,"profileName":profile.name,"host":profile.host,"port":profile.port,"username":profile.username,"name":name,"instructions":instructions,"prompts":prompts.iter().map(|p|serde_json::json!({"prompt":p.prompt,"echo":p.echo})).collect::<Vec<_>>()});
    if prompts.iter().all(|p| p.prompt.is_empty()) {
        if !name.is_empty() || !instructions.is_empty() {
            event["type"] = serde_json::json!("auth-notice");
            if !(entry.sink)(event) {
                return Err("认证窗口已关闭".into());
            }
        }
        return Ok(vec![String::new(); prompts.len()]);
    }
    let (sender, receiver) = oneshot::channel();
    {
        let mut pending = entry.auth.lock().unwrap();
        if pending.is_some() {
            return Err("该会话正在等待其他认证响应".into());
        }
        *pending = Some(Pending {
            id,
            count: prompts.len(),
            sender,
        });
    }
    let sent = (entry.sink)(event);
    let outcome = if !sent {
        Err("认证窗口已关闭".into())
    } else {
        tokio::time::timeout(wait,async{tokio::select!{_=closed.changed()=>Err("SSH 交互认证已取消".into()),v=receiver=>v.map_err(|_|"SSH 交互认证已取消".into())}}).await.unwrap_or_else(|_|Err("SSH 交互认证等待超时".into()))
    };
    entry.auth.lock().unwrap().take();
    outcome
}
pub async fn interactive(
    handle: &mut Handle<Verifier>,
    entry: &Arc<Entry>,
    session: &str,
    profile: &Profile,
    closed: &mut watch::Receiver<bool>,
) -> Result<()> {
    let mut response = tokio::select! {_=closed.changed()=>return Err("SSH 交互认证已取消".into()),v=tokio::time::timeout(Duration::from_secs(120),handle.authenticate_keyboard_interactive_start(&profile.username,None))=>v.map_err(|_|"SSH 认证服务响应超时")?.map_err(|e|e.to_string())?};
    let mut rounds = 0;
    loop {
        match response {
            Response::Success => return Ok(()),
            Response::Failure { .. } => return Err(format!("SSH 交互认证失败：{}", profile.name)),
            Response::InfoRequest {
                name,
                instructions,
                prompts,
            } => {
                rounds += 1;
                if rounds > 16 {
                    return Err("SSH 交互认证轮次超过 16".into());
                }
                let values = request(
                    entry,
                    session,
                    profile,
                    &name,
                    &instructions,
                    &prompts,
                    closed,
                    Duration::from_secs(120),
                )
                .await?;
                response = tokio::select! {_=closed.changed()=>return Err("SSH 交互认证已取消".into()),v=tokio::time::timeout(Duration::from_secs(120),handle.authenticate_keyboard_interactive_respond(values))=>v.map_err(|_|"SSH 认证服务响应超时")?.map_err(|e|e.to_string())?};
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;
    fn fixture() -> (
        Arc<Entry>,
        tokio::sync::mpsc::UnboundedReceiver<serde_json::Value>,
        Profile,
    ) {
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        let (input, _) = tokio::sync::mpsc::channel(1);
        let entry = Arc::new(Entry {
            input,
            cancel: watch::channel(false).0,
            drained: watch::channel(false).0,
            permits: Arc::new(tokio::sync::Semaphore::new(1)),
            sink: Arc::new(move |v| tx.send(v).is_ok()),
            ssh: tokio::sync::OnceCell::new(),
            files: tokio::sync::OnceCell::new(),
            ftp: tokio::sync::OnceCell::new(),
            auth: Mutex::new(None),
            queued_transfers: Default::default(),
            tunnels: Default::default(),
            remote_targets: Default::default(),
            serial: Mutex::new(None),
            parents: Mutex::new(vec![]),
            killer: Mutex::new(None),
        });
        let profile=serde_json::from_value(serde_json::json!({"id":"mfa","name":"MFA host","host":"localhost","port":22,"username":"tester","keyboardInteractive":true})).unwrap();
        (entry, rx, profile)
    }
    #[tokio::test]
    async fn responses_are_bound_to_request_and_released_on_reply_cancel_or_timeout() {
        for mode in ["reply", "cancel", "timeout"] {
            let (entry, mut events, profile) = fixture();
            let request_entry = entry.clone();
            let mut closed = entry.cancel.subscribe();
            let wait = if mode == "timeout" {
                Duration::from_millis(20)
            } else {
                Duration::from_secs(1)
            };
            let task = tokio::spawn(async move {
                request(
                    &request_entry,
                    "session",
                    &profile,
                    "MFA",
                    "instructions",
                    &[Prompt {
                        prompt: "Password".into(),
                        echo: false,
                    }],
                    &mut closed,
                    wait,
                )
                .await
            });
            let event = tokio::time::timeout(Duration::from_secs(1), events.recv())
                .await
                .unwrap()
                .unwrap();
            let id = event["requestId"].as_str().unwrap();
            match mode {
                "reply" => {
                    assert!(reply(&entry, "stale", vec!["secret".into()]).is_err());
                    assert!(reply(&entry, id, vec![]).is_err());
                    assert!(reply(&entry, id, vec!["x".repeat(16385)]).is_err());
                    assert!(entry.auth.lock().unwrap().is_some());
                    reply(&entry, id, vec!["secret".into()]).unwrap();
                    assert_eq!(task.await.unwrap().unwrap(), vec!["secret"]);
                }
                "cancel" => {
                    entry.close();
                    assert!(task.await.unwrap().unwrap_err().contains("取消"));
                }
                _ => assert!(task.await.unwrap().unwrap_err().contains("超时")),
            }
            assert!(entry.auth.lock().unwrap().is_none());
            assert!(reply(&entry, id, vec!["late".into()]).is_err());
        }
    }
    #[tokio::test]
    async fn server_prompt_limits_and_empty_rounds() {
        let (entry, _events, profile) = fixture();
        let mut closed = entry.cancel.subscribe();
        let empty = request(
            &entry,
            "session",
            &profile,
            "notice",
            "",
            &[],
            &mut closed,
            Duration::from_secs(1),
        )
        .await
        .unwrap();
        assert!(empty.is_empty());
        let many = (0..33)
            .map(|_| Prompt {
                prompt: "p".into(),
                echo: false,
            })
            .collect::<Vec<_>>();
        assert!(request(
            &entry,
            "s",
            &profile,
            "",
            "",
            &many,
            &mut closed,
            Duration::from_secs(1)
        )
        .await
        .is_err());
        assert!(entry.auth.lock().unwrap().is_none());
    }
}
