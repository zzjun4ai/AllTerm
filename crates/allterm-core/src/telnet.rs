use crate::{
    sessions::{drain_output, Entry, Input, Sessions},
    store::{Profile, Result},
};
use std::{sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{tcp::OwnedWriteHalf, TcpStream},
    sync::{mpsc, watch},
};
// RFC 854, RFC 1073 (NAWS) and RFC 1091 (terminal type).
const IAC: u8 = 255;
const WILL: u8 = 251;
const WONT: u8 = 252;
const DO: u8 = 253;
const DONT: u8 = 254;
const SB: u8 = 250;
const SE: u8 = 240;
const BINARY: u8 = 0;
const ECHO: u8 = 1;
const SGA: u8 = 3;
const TTYPE: u8 = 24;
const NAWS: u8 = 31;
#[derive(Default)]
enum State {
    #[default]
    Data,
    Command,
    Option(u8),
    Sub,
    SubCommand,
}
#[derive(Default)]
struct Codec {
    state: State,
    local: [bool; 32],
    remote: [bool; 32],
    sub: Vec<u8>,
    cols: u16,
    rows: u16,
    received_cr: bool,
    sent_cr: bool,
}
fn escaped(bytes: &[u8], out: &mut Vec<u8>) {
    for &b in bytes {
        out.push(b);
        if b == IAC {
            out.push(IAC);
        }
    }
}
impl Codec {
    fn size(&mut self, cols: u16, rows: u16) -> Vec<u8> {
        self.cols = cols;
        self.rows = rows;
        let mut out = Vec::new();
        if self.local[NAWS as usize] {
            out.extend_from_slice(&[IAC, SB, NAWS]);
            escaped(&[cols.to_be_bytes(), rows.to_be_bytes()].concat(), &mut out);
            out.extend_from_slice(&[IAC, SE]);
        }
        out
    }
    fn option(&mut self, command: u8, option: u8, out: &mut Vec<u8>) {
        let local = command == DO || command == DONT;
        let supported = if local {
            [BINARY, SGA, TTYPE, NAWS].contains(&option)
        } else {
            [BINARY, ECHO, SGA].contains(&option)
        };
        let enable = command == DO || command == WILL;
        if !supported {
            if enable {
                out.extend_from_slice(&[IAC, if local { WONT } else { DONT }, option]);
            }
            return;
        }
        let flags = if local {
            &mut self.local
        } else {
            &mut self.remote
        };
        if flags[option as usize] != (enable && supported) {
            flags[option as usize] = enable;
            out.extend_from_slice(&[
                IAC,
                if local {
                    if enable {
                        WILL
                    } else {
                        WONT
                    }
                } else if enable {
                    DO
                } else {
                    DONT
                },
                option,
            ]);
            if option == BINARY {
                if local {
                    self.sent_cr = false;
                } else {
                    self.received_cr = false;
                }
            }
            if local && option == NAWS && enable {
                out.extend(self.size(self.cols, self.rows));
            }
        }
    }
    fn data(&mut self, b: u8, out: &mut Vec<u8>) {
        if !self.remote[BINARY as usize] && self.received_cr && b == 0 {
            self.received_cr = false;
            return;
        }
        self.received_cr = b == b'\r';
        out.push(b);
    }
    fn receive(&mut self, bytes: &[u8]) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut text = Vec::with_capacity(bytes.len());
        let mut reply = Vec::new();
        for &b in bytes {
            let state = std::mem::take(&mut self.state);
            match state {
                State::Data => {
                    if b == IAC {
                        self.state = State::Command
                    } else {
                        self.data(b, &mut text)
                    }
                }
                State::Command => match b {
                    IAC => self.data(IAC, &mut text),
                    WILL | WONT | DO | DONT => self.state = State::Option(b),
                    SB => {
                        self.sub.clear();
                        self.state = State::Sub;
                    }
                    _ => {}
                },
                State::Option(command) => self.option(command, b, &mut reply),
                State::Sub => {
                    if b == IAC {
                        self.state = State::SubCommand
                    } else {
                        self.sub.push(b);
                        self.state = State::Sub;
                    }
                }
                State::SubCommand => {
                    if b == SE {
                        if self.local[TTYPE as usize] && self.sub == [TTYPE, 1] {
                            reply.extend_from_slice(&[IAC, SB, TTYPE, 0]);
                            reply.extend_from_slice(b"XTERM-256COLOR");
                            reply.extend_from_slice(&[IAC, SE]);
                        }
                        self.sub.clear();
                    } else if b == IAC {
                        self.sub.push(IAC);
                        self.state = State::Sub;
                    } else {
                        return Err("Telnet 子协商格式无效".into());
                    }
                }
            }
            if self.sub.len() > 4096 {
                return Err("Telnet 子协商超过 4 KiB 限制".into());
            }
        }
        Ok((text, reply))
    }
    fn input(&mut self, bytes: &[u8]) -> (Vec<u8>, Vec<u8>) {
        let mut wire = Vec::with_capacity(bytes.len() + 8);
        let mut echo = Vec::new();
        let mut data = Vec::new();
        for &b in bytes {
            if !self.local[BINARY as usize] {
                if b == b'\n' && self.sent_cr {
                    self.sent_cr = false;
                    continue;
                }
                self.sent_cr = b == b'\r';
                if b == b'\r' || b == b'\n' {
                    data.extend_from_slice(b"\r\n");
                    continue;
                }
            }
            data.push(b);
        }
        escaped(&data, &mut wire);
        if !self.remote[ECHO as usize] {
            for b in data {
                if b == 127 || b == 8 {
                    echo.extend_from_slice(b"\x08 \x08");
                } else {
                    echo.push(b);
                }
            }
        }
        (wire, echo)
    }
}
async fn send(
    writer: &mut OwnedWriteHalf,
    bytes: &[u8],
    closed: &mut watch::Receiver<bool>,
) -> Result<()> {
    if *closed.borrow() {
        return Err("会话已取消".into());
    }
    tokio::select! {_=closed.changed()=>Err("会话已取消".into()),result=tokio::time::timeout(Duration::from_secs(15),writer.write_all(bytes))=>result.map_err(|_|"Telnet 写入超时")?.map_err(|e|e.to_string())}
}
// shortcut: shared output decoding is UTF-8; add a profile decoder for legacy device encodings.
pub async fn open(
    sessions: Arc<Sessions>,
    id: String,
    entry: Arc<Entry>,
    profile: Profile,
    mut input: mpsc::Receiver<Input>,
    mut closed: watch::Receiver<bool>,
    output: mpsc::Sender<Vec<u8>>,
) -> Result<()> {
    let profile = profile.validate()?;
    if *closed.borrow() {
        return Err("会话已取消".into());
    }
    let stream = tokio::select! {_=closed.changed()=>return Err("会话已取消".into()),result=tokio::time::timeout(Duration::from_secs(30),TcpStream::connect((profile.host.as_str(),profile.port)))=>result.map_err(|_|"Telnet 连接超时")?.map_err(|e|e.to_string())?};
    stream.set_nodelay(true).map_err(|e| e.to_string())?;
    let (mut reader, mut writer) = stream.into_split();
    entry.emit(&id, "ready", "");
    tokio::spawn(async move {
        let mut codec = Codec {
            cols: 100,
            rows: 30,
            ..Default::default()
        };
        let mut buffer = [0u8; 16384];
        let outcome:Result<()>=async{loop{tokio::select!{
   _=closed.changed()=>break,
   request=input.recv()=>match request{
    Some(Input::Data(data))=>{let(wire,echo)=codec.input(data.as_bytes());send(&mut writer,&wire,&mut closed).await?;if !echo.is_empty(){output.send(echo).await.map_err(|_|"终端输出已关闭")?;}},
    Some(Input::Resize(cols,rows))=>{let wire=codec.size(cols,rows);if !wire.is_empty(){send(&mut writer,&wire,&mut closed).await?;}},None|Some(Input::Close)=>break,
   },
   chunk=reader.read(&mut buffer)=>{let n=chunk.map_err(|e|e.to_string())?;if n==0{break;}let(text,reply)=codec.receive(&buffer[..n])?;if !reply.is_empty(){send(&mut writer,&reply,&mut closed).await?;}if !text.is_empty(){output.send(text).await.map_err(|_|"终端输出已关闭")?;}}
  }}Ok(())}.await;
        drop(reader);
        drop(writer);
        drop(output);
        drain_output(&entry).await;
        let canceled = *closed.borrow();
        entry.close();
        sessions.0.lock().unwrap().remove(&id);
        if let Err(error) = outcome {
            if !canceled {
                entry.emit(&id, "error", &error);
                return;
            }
        }
        entry.emit(&id, "exit", "Telnet 连接已断开");
    });
    Ok(())
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fragmented_negotiation_nvt_and_duplicates() {
        let mut c = Codec {
            cols: 255,
            rows: 30,
            ..Default::default()
        };
        let mut replies = Vec::new();
        let mut text = Vec::new();
        for byte in [
            IAC, DO, NAWS, IAC, DO, TTYPE, IAC, SB, TTYPE, 1, IAC, SE, b'A', b'\r', 0, b'B', IAC,
            IAC,
        ] {
            let (t, r) = c.receive(&[byte]).unwrap();
            text.extend(t);
            replies.extend(r);
        }
        assert_eq!(text, b"A\rB\xff");
        assert!(replies
            .windows(10)
            .any(|w| w == [IAC, SB, NAWS, 0, IAC, IAC, 0, 30, IAC, SE]));
        assert!(replies
            .windows(b"XTERM-256COLOR".len())
            .any(|w| w == b"XTERM-256COLOR"));
        assert!(c.receive(&[IAC, DO, NAWS]).unwrap().1.is_empty());
        assert_eq!(c.receive(&[IAC, WILL, 99]).unwrap().1, [IAC, DONT, 99]);
        assert!(c.receive(&[IAC, WONT, 99]).unwrap().1.is_empty());
        let (wire, echo) = c.input(b"abc\r\n");
        assert_eq!(wire, b"abc\r\n");
        assert_eq!(echo, wire);
        assert_eq!(c.input(b"\n").0, b"\r\n");
        c.receive(&[IAC, WILL, ECHO, IAC, DO, BINARY]).unwrap();
        let (wire, echo) = c.input(b"\r\xff");
        assert_eq!(wire, b"\r\xff\xff");
        assert!(echo.is_empty());
        assert!(c.receive(&[IAC, DONT, NAWS]).unwrap().1 == [IAC, WONT, NAWS]);
        assert!(c.size(80, 24).is_empty());
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn real_tcp_telnet_negotiates_resizes_and_closes() {
        use serde_json::{json, Value};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            socket.set_nodelay(true).unwrap();
            for byte in [
                IAC, DO, NAWS, IAC, DO, TTYPE, IAC, WILL, ECHO, IAC, WILL, SGA, IAC, SB, TTYPE, 1,
                IAC, SE,
            ] {
                socket.write_all(&[byte]).await.unwrap();
                tokio::time::sleep(Duration::from_millis(1)).await;
            }
            socket.write_all(b"fixture ready\r\n").await.unwrap();
            let mut received = Vec::new();
            let mut buffer = [0u8; 1024];
            tokio::time::timeout(Duration::from_secs(5), async {
                loop {
                    let n = socket.read(&mut buffer).await.unwrap();
                    assert!(n > 0);
                    received.extend_from_slice(&buffer[..n]);
                    if received
                        .windows("你好\r\n".len())
                        .any(|w| w == "你好\r\n".as_bytes())
                    {
                        break;
                    }
                }
            })
            .await
            .unwrap();
            assert!(received.windows(3).any(|w| w == [IAC, WILL, TTYPE]));
            assert!(received
                .windows(b"XTERM-256COLOR".len())
                .any(|w| w == b"XTERM-256COLOR"));
            assert!(received
                .windows(10)
                .any(|w| w == [IAC, SB, NAWS, 0, IAC, IAC, 0, 43, IAC, SE]));
            socket
                .write_all("ROUNDTRIP_OK 中文\r\n".as_bytes())
                .await
                .unwrap();
        });
        let dir = tempfile::tempdir().unwrap();
        let store =
            Arc::new(crate::store::Store::load(dir.path().join("connections.json")).unwrap());
        let profile:Profile=serde_json::from_value(json!({"id":"telnet","name":"Telnet","protocol":"telnet","host":"127.0.0.1","port":port})).unwrap();
        let sessions = Arc::new(Sessions::default());
        let (tx, mut events) = mpsc::unbounded_channel::<Value>();
        sessions
            .open(
                "real-telnet".into(),
                Some(profile),
                String::new(),
                String::new(),
                store,
                Arc::new(move |e| tx.send(e).is_ok()),
            )
            .await
            .unwrap();
        let mut text = String::new();
        tokio::time::timeout(Duration::from_secs(5), async {
            while !text.contains("fixture ready") {
                let e = events.recv().await.unwrap();
                if e["type"] == "data" {
                    text.push_str(e["data"].as_str().unwrap());
                }
            }
        })
        .await
        .unwrap();
        let entry = sessions.get("real-telnet").unwrap();
        entry.input.send(Input::Resize(255, 43)).await.unwrap();
        entry
            .input
            .send(Input::Data("你好\r".into()))
            .await
            .unwrap();
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let e = events.recv().await.unwrap();
                if e["type"] == "data" {
                    text.push_str(e["data"].as_str().unwrap());
                }
                if e["type"] == "exit" {
                    break;
                }
            }
        })
        .await
        .unwrap();
        assert!(text.contains("ROUNDTRIP_OK 中文"));
        assert!(
            !text.contains("你好"),
            "remote ECHO must disable local echo"
        );
        assert!(sessions.get("real-telnet").is_err());
        server.await.unwrap();
    }
    #[test]
    fn binary_mode_changes_reset_nvt_cr_state() {
        let mut c = Codec::default();
        c.input(b"\r");
        c.receive(&[IAC, DO, BINARY, IAC, DONT, BINARY]).unwrap();
        assert_eq!(c.input(b"\n").0, b"\r\n");
        c.receive(b"\r").unwrap();
        c.receive(&[IAC, WILL, BINARY, IAC, WONT, BINARY]).unwrap();
        assert_eq!(c.receive(&[0]).unwrap().0, vec![0]);
    }
    #[test]
    fn subnegotiation_is_bounded() {
        let mut c = Codec::default();
        c.receive(&[IAC, SB, 99]).unwrap();
        assert!(c.receive(&vec![42; 4096]).is_err());
    }
}
