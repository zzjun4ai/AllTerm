use crate::{sessions::Verifier, store::Result};
use russh::{client::{AuthResult, Handle}, keys::agent::{client::AgentClient, AgentIdentity}};

pub async fn authenticate(handle: &mut Handle<Verifier>, username: &str) -> Result<AuthResult> {
    #[cfg(windows)]
    let mut agent = {
        let pipe=std::env::var_os("SSH_AUTH_SOCK").filter(|p|!p.is_empty()).unwrap_or_else(||r"\\.\pipe\openssh-ssh-agent".into());
        if !pipe.to_string_lossy().starts_with(r"\\.\pipe\") {
            return Err("Windows SSH Agent 的 SSH_AUTH_SOCK 必须是本机命名管道路径；留空使用系统 OpenSSH Agent".into());
        }
        AgentClient::connect_named_pipe(pipe).await.map_err(|e|format!("无法连接系统 SSH Agent：{e}"))?.dynamic()
    };
    #[cfg(unix)]
    let mut agent=AgentClient::connect_env().await.map_err(|e|format!("无法连接 SSH Agent：{e}"))?.dynamic();
    let identities=agent.request_identities().await.map_err(|e|format!("无法读取 SSH Agent 身份：{e}"))?;
    if identities.is_empty() { return Err("SSH Agent 中没有已加载的身份，请先使用 ssh-add 添加密钥".into()); }
    let hash=handle.best_supported_rsa_hash().await.map_err(|e|e.to_string())?.flatten();
    let mut last=None;
    for identity in identities.into_iter().take(16) {
        let result=match identity {
            AgentIdentity::PublicKey {key,..}=>handle.authenticate_publickey_with(username,key,hash,&mut agent).await,
            AgentIdentity::Certificate {certificate,..}=>handle.authenticate_certificate_with(username,certificate,hash,&mut agent).await,
        }.map_err(|e|format!("SSH Agent 签名认证失败：{e}"))?;
        if result.success() || matches!(&result,AuthResult::Failure{partial_success:true,..}) { return Ok(result); }
        if matches!(&result,AuthResult::Failure{remaining_methods,..} if !remaining_methods.contains(&russh::MethodKind::PublicKey)) { return Ok(result); }
        last=Some(result);
    }
    last.ok_or_else(||"SSH Agent 没有可用身份（每次最多尝试 16 个身份）".into())
}
