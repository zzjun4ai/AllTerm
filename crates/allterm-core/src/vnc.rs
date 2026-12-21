use crate::store::{Profile, Protocol, Result};
use futures_util::{SinkExt, StreamExt};
use std::{collections::HashMap, sync::{Arc, Mutex}, time::Duration};
use tokio::{io::{AsyncReadExt, AsyncWriteExt}, net::{TcpListener, TcpStream}, sync::oneshot};
use tokio_tungstenite::{tungstenite::{handshake::server::{Request, Response, ErrorResponse}, Message}};

struct Link { token: String, cancel: oneshot::Sender<()> }
#[derive(Default)]
pub struct Relays { links: Arc<Mutex<HashMap<String, Link>>> }
fn authorize(request: &Request, token: &str) -> bool {
    request.uri().path() == format!("/{token}")
        && request.uri().query().is_none()
        && matches!(request.headers().get("origin").and_then(|h|h.to_str().ok()),
            Some("http://tauri.localhost" | "https://tauri.localhost" | "tauri://localhost" | "http://127.0.0.1:5173"))
}
impl Relays {
    pub async fn open(&self, id: String, profile: Profile) -> Result<String> {
        if profile.protocol != Protocol::Vnc { return Err("不是 VNC 连接".into()); }
        if uuid::Uuid::parse_str(&id).is_err() { return Err("VNC 会话 ID 无效".into()); }
        let listener=TcpListener::bind((std::net::Ipv4Addr::LOCALHOST,0)).await.map_err(|e|e.to_string())?;
        let port=listener.local_addr().map_err(|e|e.to_string())?.port();
        let token=uuid::Uuid::new_v4().to_string();
        let (cancel, canceled)=oneshot::channel();
        {
            let mut links=self.links.lock().unwrap();
            if links.len()>=64 || links.contains_key(&id) { return Err("VNC 会话已存在或数量过多".into()); }
            links.insert(id.clone(), Link { token:token.clone(), cancel });
        }
        let links=self.links.clone(); let access=token.clone();
        tokio::spawn(async move {
            tokio::select! { _=canceled=>{}, _=serve(listener,profile,&access)=>{} }
            let mut links=links.lock().unwrap();
            if links.get(&id).is_some_and(|l|l.token==access) { links.remove(&id); }
        });
        Ok(format!("ws://127.0.0.1:{port}/{token}"))
    }
    pub fn close(&self, id: &str) { if let Some(link)=self.links.lock().unwrap().remove(id) { let _=link.cancel.send(()); } }
    pub fn close_all(&self) { for (_,link) in self.links.lock().unwrap().drain() { let _=link.cancel.send(()); } }
}
async fn serve(listener: TcpListener, profile: Profile, token: &str) -> Result<()> {
    // One authenticated renderer per relay; reject unrelated local browser origins before opening TCP.
    let socket=tokio::time::timeout(Duration::from_secs(30),async {
        loop {
            let (stream,_)=listener.accept().await.map_err(|e|e.to_string())?;
            let callback=|request: &Request,response: Response| -> std::result::Result<Response,ErrorResponse> {
                if authorize(request,token) { Ok(response) } else { Err(tokio_tungstenite::tungstenite::http::Response::builder().status(403).body(None).unwrap()) }
            };
            let config=tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default().max_message_size(Some(1024*1024)).max_frame_size(Some(1024*1024));
            if let Ok(Ok(socket))=tokio::time::timeout(Duration::from_secs(5),tokio_tungstenite::accept_hdr_async_with_config(stream,callback,Some(config))).await { break Ok::<_,String>(socket); }
        }
    }).await.map_err(|_|"VNC 窗口连接超时")??;
    drop(listener);
    let host=profile.host.trim_start_matches('[').trim_end_matches(']');
    let tcp=tokio::time::timeout(Duration::from_secs(15),TcpStream::connect((host,profile.port))).await.map_err(|_|"VNC 服务器连接超时")?.map_err(|e|e.to_string())?;
    tcp.set_nodelay(true).map_err(|e|e.to_string())?;
    let (mut reader,mut writer)=tcp.into_split();
    let (mut output,mut input)=socket.split();
    let to_server=async { while let Some(message)=input.next().await { match message.map_err(|e|e.to_string())? {
        Message::Binary(bytes)=>writer.write_all(&bytes).await.map_err(|e|e.to_string())?,
        Message::Close(_)=>break,
        Message::Ping(_) | Message::Pong(_)=>{},
        _=>return Err("VNC 仅接受二进制数据".to_string()),
    }} Ok::<_,String>(()) };
    let to_view=async { let mut bytes=vec![0;65536];loop { let n=reader.read(&mut bytes).await.map_err(|e|e.to_string())?; if n==0 { let _=output.close().await;break; } output.send(Message::Binary(bytes[..n].to_vec().into())).await.map_err(|e|e.to_string())?; } Ok::<_,String>(()) };
    tokio::select! { result=to_server=>result, result=to_view=>result }
}
#[cfg(test)]
mod tests {
    use super::*;
    use tokio_tungstenite::tungstenite::client::IntoClientRequest;
    #[test]
    fn relay_requires_exact_origin_and_token() {
        let token="test-token";
        for (origin,path,ok) in [("http://tauri.localhost","/test-token",true),("http://evil.example","/test-token",false),("http://tauri.localhost.evil","/test-token",false),("http://tauri.localhost","/wrong",false),("http://tauri.localhost","/test-token?x",false)] {
            let request=Request::builder().uri(path).header("origin",origin).body(()).unwrap();assert_eq!(authorize(&request,token),ok);
        }
        assert!(!authorize(&Request::builder().uri("/test-token").body(()).unwrap(),token));
    }
    #[tokio::test]
    async fn relay_binary_roundtrip_close_and_reject_before_tcp() {
        let server=TcpListener::bind("127.0.0.1:0").await.unwrap();
        let p:Profile=serde_json::from_value(serde_json::json!({"id":"vnc","name":"test","protocol":"vnc","host":"127.0.0.1","port":server.local_addr().unwrap().port()})).unwrap();
        let relays=Relays::default(); let id=uuid::Uuid::new_v4().to_string();let url=relays.open(id.clone(),p).await.unwrap();
        let port=url.split(':').nth(2).unwrap().split('/').next().unwrap().to_string();
        let mut bad=url.clone().into_client_request().unwrap();bad.headers_mut().insert("origin","https://evil.example".parse().unwrap());
        assert!(tokio_tungstenite::client_async(bad,TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap()).await.is_err());
        assert!(tokio::time::timeout(Duration::from_millis(50),server.accept()).await.is_err());
        let mut request=url.into_client_request().unwrap();request.headers_mut().insert("origin","http://tauri.localhost".parse().unwrap());
        let (mut ws,_)=tokio_tungstenite::client_async(request,TcpStream::connect(format!("127.0.0.1:{port}")).await.unwrap()).await.unwrap();
        let (mut tcp,_)=server.accept().await.unwrap();
        ws.send(Message::Binary(vec![0,1,255].into())).await.unwrap(); let mut data=[0;3];tcp.read_exact(&mut data).await.unwrap();assert_eq!(data,[0,1,255]);
        tcp.write_all(&[3,0,254]).await.unwrap();assert_eq!(ws.next().await.unwrap().unwrap().into_data().as_ref(),[3,0,254]);
        relays.close(&id);assert_eq!(tokio::time::timeout(Duration::from_secs(1),tcp.read(&mut data)).await.unwrap().unwrap(),0);
        assert!(relays.links.lock().unwrap().is_empty());
    }
}
