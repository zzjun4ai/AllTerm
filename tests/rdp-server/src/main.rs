use ironrdp_server::{BitmapUpdate,ConnectionHandler,Credentials,DesktopSize,DisplayUpdate,KeyboardEvent,MouseEvent,PixelFormat,PostConnectionAction,RdpServer,RdpServerDisplay,RdpServerDisplayUpdates,RdpServerInputHandler,TlsIdentityCtx};
use std::{num::{NonZeroU16,NonZeroUsize},net::SocketAddr,path::PathBuf,time::Duration};

use ironrdp_cliprdr::{backend::{CliprdrBackend,CliprdrBackendFactory,ClipboardMessage},pdu::*};
use ironrdp_server::{CliprdrServerFactory,ServerEvent,ServerEventSender};
#[derive(Debug,Clone,Default)]struct ClipboardFixture{sender:Option<tokio::sync::mpsc::UnboundedSender<ServerEvent>>}
impl ClipboardFixture{fn send(&self,m:ClipboardMessage){let _=self.sender.as_ref().unwrap().send(ServerEvent::Clipboard(m));}}
impl ironrdp_core::AsAny for ClipboardFixture{fn as_any(&self)->&dyn std::any::Any{self}fn as_any_mut(&mut self)->&mut dyn std::any::Any{self}}
impl ServerEventSender for ClipboardFixture{fn set_sender(&mut self,s:tokio::sync::mpsc::UnboundedSender<ServerEvent>){self.sender=Some(s);}}
impl CliprdrBackendFactory for ClipboardFixture{fn build_cliprdr_backend(&self)->Box<dyn CliprdrBackend>{Box::new(self.clone())}}
impl CliprdrServerFactory for ClipboardFixture{}
impl CliprdrBackend for ClipboardFixture{
 fn temporary_directory(&self)->&str{""}
 fn client_capabilities(&self)->ClipboardGeneralCapabilityFlags{ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES}
 fn on_ready(&mut self){println!("CLIPBOARD_READY");}
 fn on_request_format_list(&mut self){}
 fn on_process_negotiated_capabilities(&mut self,_:ClipboardGeneralCapabilityFlags){}
 fn on_remote_copy(&mut self,formats:&[ClipboardFormat]){if formats.iter().any(|f|f.id==ClipboardFormatId::CF_UNICODETEXT){self.send(ClipboardMessage::SendInitiatePaste(ClipboardFormatId::CF_UNICODETEXT));}}
 fn on_format_data_request(&mut self,request:FormatDataRequest){if request.format==ClipboardFormatId::CF_UNICODETEXT{println!("CLIPBOARD_SERVER_REQUEST");self.send(ClipboardMessage::SendFormatData(FormatDataResponse::new_unicode_string("AllTerm-clipboard-from-server")));}}
 fn on_format_data_response(&mut self,response:FormatDataResponse<'_>){if let Ok(text)=response.to_unicode_string(){if text.starts_with("AllTerm-clipboard-client-"){println!("CLIPBOARD_CLIENT_MARKER");self.send(ClipboardMessage::SendInitiateCopy(vec![ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]));}}}
 fn on_file_contents_request(&mut self,_:FileContentsRequest){}
 fn on_file_contents_response(&mut self,_:FileContentsResponse<'_>){}
 fn on_lock(&mut self,_:LockDataId){}
 fn on_unlock(&mut self,_:LockDataId){}
}

#[derive(Clone)]struct Fixture;
impl RdpServerInputHandler for Fixture {
 fn keyboard(&mut self,event:KeyboardEvent){println!("KEY {event:?}");}
 fn mouse(&mut self,event:MouseEvent){println!("MOUSE {event:?}");}
}
impl ConnectionHandler for Fixture {
 fn on_accept(&mut self,peer:SocketAddr)->bool{println!("ACCEPT {peer}");peer.ip().is_loopback()}
 fn on_disconnected(&mut self,peer:SocketAddr,_:Duration,error:Option<&anyhow::Error>)->PostConnectionAction{println!("DISCONNECT {peer} error={error:?}");PostConnectionAction::Continue}
}
struct Frames{sent:bool}
#[async_trait::async_trait]
impl RdpServerDisplayUpdates for Frames {
 async fn next_update(&mut self)->anyhow::Result<Option<DisplayUpdate>>{
  if self.sent {std::future::pending::<()>().await;}
  self.sent=true;
  let mut pixels=vec![0u8;1280*800*4];
  for y in 0..800{for x in 0..1280{let rgb=match(x<640,y<400){(true,true)=>[0,0,255,255],(false,true)=>[0,255,0,255],(true,false)=>[255,0,0,255],_=>[255,255,255,255]};let offset=(y*1280+x)*4;pixels[offset..offset+4].copy_from_slice(&rgb);}}
  println!("FRAME 1280 800");
  Ok(Some(DisplayUpdate::Bitmap(BitmapUpdate{x:0,y:0,width:NonZeroU16::new(1280).unwrap(),height:NonZeroU16::new(800).unwrap(),format:PixelFormat::BgrA32,data:pixels.into(),stride:NonZeroUsize::new(5120).unwrap()})))
 }
}
#[async_trait::async_trait]
impl RdpServerDisplay for Fixture {
 async fn size(&mut self)->DesktopSize{DesktopSize{width:1280,height:800}}
 async fn updates(&mut self)->anyhow::Result<Box<dyn RdpServerDisplayUpdates>>{println!("AUTHENTICATED");Ok(Box::new(Frames{sent:false}))}
}
#[tokio::main(flavor="current_thread")]
async fn main()->anyhow::Result<()>{
 tracing_subscriber::fmt().with_env_filter("ironrdp_server=info,ironrdp_acceptor=info").with_writer(std::io::stderr).init();
 let dir=PathBuf::from(std::env::args().nth(1).ok_or_else(||anyhow::anyhow!("missing owned directory"))?).canonicalize()?;
 anyhow::ensure!(dir.parent()==Some(std::env::temp_dir().canonicalize()?.as_path())&&dir.file_name().unwrap().to_string_lossy().starts_with("allterm-rdp-server-"),"not owned temp dir");
 let port:u16=std::env::args().nth(2).ok_or_else(||anyhow::anyhow!("missing port"))?.parse()?;
 let key=rcgen::KeyPair::generate()?;let mut params=rcgen::CertificateParams::new(vec!["127.0.0.1".into()])?;params.distinguished_name.push(rcgen::DnType::CommonName,format!("AllTermFixture-{}",std::process::id()));let cert=params.self_signed(&key)?;
 std::fs::write(dir.join("server-cert.pem"),cert.pem())?;std::fs::write(dir.join("server-key.pem"),key.serialize_pem())?;
 let identity=TlsIdentityCtx::init_from_paths(&dir.join("server-cert.pem"),&dir.join("server-key.pem"))?;
 let mut server=RdpServer::builder().with_addr(SocketAddr::from(([127,0,0,1],port))).with_hybrid(identity.make_acceptor()?,identity.pub_key).with_input_handler(Fixture).with_display_handler(Fixture).with_connection_handler(Some(Box::new(Fixture))).with_cliprdr_factory(Some(Box::new(ClipboardFixture::default()))).build();
 let events=server.event_sender().clone();let commands=dir.clone();tokio::spawn(async move{loop{tokio::time::sleep(Duration::from_millis(50)).await;if commands.join("disconnect").exists(){let _=std::fs::remove_file(commands.join("disconnect"));let _=events.send(ServerEvent::Quit("AllTerm fixture disconnect".into()));}}});
 server.set_credentials(Some(Credentials{username:"test-user".into(),password:"test-only".into(),domain:None}));println!("READY {port}");Box::pin(server.run()).await
}
