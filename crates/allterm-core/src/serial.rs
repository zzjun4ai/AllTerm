use crate::{
    sessions::{drain_output, Entry, Input, Sessions},
    store::{Profile, Result},
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::{mpsc, watch};
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub device: String,
    pub baud_rate: u32,
    pub data_bits: u8,
    pub parity: String,
    pub stop_bits: u8,
    pub flow_control: String,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            device: String::new(),
            baud_rate: 115200,
            data_bits: 8,
            parity: "none".into(),
            stop_bits: 1,
            flow_control: "none".into(),
        }
    }
}
impl Settings {
    pub fn validate(mut self) -> Result<Self> {
        self.device = self.device.trim().to_uppercase();
        let number = self
            .device
            .strip_prefix("COM")
            .filter(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|s| s.parse::<u16>().ok())
            .filter(|n| *n > 0)
            .ok_or("串口名称必须为 COM1、COM2 等 Windows COM 端口")?;
        self.device = format!("COM{number}");
        if self.baud_rate == 0
            || self.baud_rate > 4_000_000
            || !(5..=8).contains(&self.data_bits)
            || ![1, 2].contains(&self.stop_bits)
            || !["none", "odd", "even"].contains(&self.parity.as_str())
            || !["none", "software", "hardware"].contains(&self.flow_control.as_str())
        {
            return Err("串口波特率、数据位、校验、停止位或流控无效".into());
        }
        Ok(self)
    }
    fn configure(&self, mut value: serial2::Settings) -> std::io::Result<serial2::Settings> {
        value.set_raw();
        value.set_baud_rate(self.baud_rate)?;
        value.set_char_size(match self.data_bits {
            5 => serial2::CharSize::Bits5,
            6 => serial2::CharSize::Bits6,
            7 => serial2::CharSize::Bits7,
            _ => serial2::CharSize::Bits8,
        });
        value.set_parity(match self.parity.as_str() {
            "odd" => serial2::Parity::Odd,
            "even" => serial2::Parity::Even,
            _ => serial2::Parity::None,
        });
        value.set_stop_bits(if self.stop_bits == 2 {
            serial2::StopBits::Two
        } else {
            serial2::StopBits::One
        });
        value.set_flow_control(match self.flow_control.as_str() {
            "software" => serial2::FlowControl::XonXoff,
            "hardware" => serial2::FlowControl::RtsCts,
            _ => serial2::FlowControl::None,
        });
        Ok(value)
    }
}
pub fn ports() -> Result<Value> {
    let mut ports = serial2::SerialPort::available_ports()
        .map_err(|e| format!("无法枚举串口：{e}"))?
        .into_iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect::<Vec<_>>();
    ports.sort();
    ports.dedup();
    Ok(json!(ports))
}
#[cfg(windows)]
pub fn interrupt(port: &serial2::SerialPort) {
    use std::os::windows::io::AsRawHandle;
    unsafe {
        windows_sys::Win32::System::IO::CancelIoEx(port.as_raw_handle(), std::ptr::null());
    }
}
#[cfg(not(windows))]
pub fn interrupt(_port: &serial2::SerialPort) {}
fn write(port: &serial2::SerialPort, bytes: &[u8], closed: &watch::Receiver<bool>) -> Result<()> {
    let mut offset = 0;
    let mut progress = Instant::now();
    while offset < bytes.len() {
        if *closed.borrow() {
            return Ok(());
        }
        match port.write(&bytes[offset..bytes.len().min(offset + 8192)]) {
            Ok(0) => return Err("串口写入未取得进展".into()),
            Ok(n) => {
                offset += n;
                progress = Instant::now();
            }
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {
                if progress.elapsed() > Duration::from_secs(15) {
                    return Err("串口写入停滞超过 15 秒，请检查流控与设备".into());
                }
            }
            Err(e) => return Err(format!("串口写入失败：{e}")),
        }
    }
    Ok(())
}
pub async fn open(
    sessions: Arc<Sessions>,
    id: String,
    entry: Arc<Entry>,
    profile: Profile,
    input: mpsc::Receiver<Input>,
    closed: watch::Receiver<bool>,
    output: mpsc::Sender<Vec<u8>>,
) -> Result<()> {
    let settings = profile.validate()?.serial.ok_or("缺少串口配置")?;
    let device = settings.device.clone();
    let setup = tokio::task::spawn_blocking(move || {
        let mut port =
            serial2::SerialPort::open(&settings.device, |value| settings.configure(value))
                .map_err(|e| format!("无法打开串口 {}：{e}", settings.device))?;
        port.set_read_timeout(Duration::from_millis(200))
            .map_err(|e| e.to_string())?;
        port.set_write_timeout(Duration::from_millis(100))
            .map_err(|e| e.to_string())?;
        Ok::<_, String>(Arc::new(port))
    });
    let port = tokio::time::timeout(Duration::from_secs(10), setup)
        .await
        .map_err(|_| "串口打开超时")?
        .map_err(|e| e.to_string())??;
    if *closed.borrow() {
        return Err("会话已取消".into());
    }
    bridge(sessions, id, entry, device, port, input, closed, output);
    Ok(())
}
fn bridge(
    sessions: Arc<Sessions>,
    id: String,
    entry: Arc<Entry>,
    device: String,
    port: Arc<serial2::SerialPort>,
    mut input: mpsc::Receiver<Input>,
    closed: watch::Receiver<bool>,
    output: mpsc::Sender<Vec<u8>>,
) {
    *entry.serial.lock().unwrap() = Some(port.clone());
    entry.emit(&id, "ready", "");
    let reader = port.clone();
    let read_closed = closed.clone();
    let mut read_task = tokio::task::spawn_blocking(move || {
        let mut buffer = [0u8; 16384];
        while !*read_closed.borrow() {
            match reader.read(&mut buffer) {
                Ok(0) => return Err("串口设备已断开".into()),
                Ok(n) => {
                    if output.blocking_send(buffer[..n].to_vec()).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                Err(e) => return Err(format!("串口读取失败：{e}")),
            }
        }
        Ok::<_, String>(())
    });
    let writer = port.clone();
    let write_closed = closed.clone();
    let mut write_task = tokio::task::spawn_blocking(move || {
        while !*write_closed.borrow() {
            match input.blocking_recv() {
                Some(Input::Data(data)) => write(&writer, data.as_bytes(), &write_closed)?,
                Some(Input::Resize(..)) => {}
                Some(Input::Close) | None => break,
            }
        }
        Ok::<_, String>(())
    });
    tokio::spawn(async move {
        let (read_ended, result) =
            tokio::select! {r=&mut read_task=>(true,r),r=&mut write_task=>(false,r)};
        let canceled = *closed.borrow();
        let _ = entry.cancel.send(true);
        let _ = entry.input.try_send(Input::Close);
        interrupt(&port);
        if read_ended {
            let _ = write_task.await;
        } else {
            let _ = read_task.await;
        }
        entry.serial.lock().unwrap().take();
        drop(port);
        drain_output(&entry).await;
        entry.close();
        sessions.0.lock().unwrap().remove(&id);
        match result {
            Ok(Err(error)) if !canceled => entry.emit(&id, "error", &error),
            Err(error) if !canceled => entry.emit(&id, "error", &format!("串口任务失败：{error}")),
            _ => entry.emit(&id, "exit", &format!("串口 {device} 已关闭")),
        }
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    fn fixture_entry(
        sessions: &Arc<Sessions>,
        id: &str,
    ) -> (
        Arc<Entry>,
        mpsc::Receiver<Input>,
        watch::Receiver<bool>,
        mpsc::UnboundedReceiver<Value>,
    ) {
        let (tx, rx) = mpsc::channel(64);
        let (cancel, closed) = watch::channel(false);
        let (drained, _) = watch::channel(false);
        let (events, received) = mpsc::unbounded_channel::<Value>();
        let entry = Arc::new(Entry {
            input: tx,
            cancel,
            permits: Arc::new(tokio::sync::Semaphore::new(256 * 1024)),
            drained,
            sink: Arc::new(move |e| events.send(e).is_ok()),
            ssh: tokio::sync::OnceCell::new(),
            files: tokio::sync::OnceCell::new(),
            ftp: tokio::sync::OnceCell::new(),
            auth: std::sync::Mutex::new(None),
            queued_transfers: Default::default(),
            serial: std::sync::Mutex::new(None),
            tunnels: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            remote_targets: Arc::new(std::sync::Mutex::new(std::collections::HashMap::new())),
            parents: std::sync::Mutex::new(Vec::new()),
            killer: std::sync::Mutex::new(None),
        });
        sessions.0.lock().unwrap().insert(id.into(), entry.clone());
        (entry, rx, closed, received)
    }
    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn windows_serial_io_bridge_duplex_backpressure_and_cancel() {
        use std::os::windows::{
            fs::OpenOptionsExt,
            io::{FromRawHandle, IntoRawHandle},
        };
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let name = format!("\\\\.\\pipe\\allterm-serial-{}", uuid::Uuid::new_v4());
        let mut peer = tokio::net::windows::named_pipe::ServerOptions::new()
            .out_buffer_size(65536)
            .create(&name)
            .unwrap();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(0x40000000)
            .open(&name)
            .unwrap();
        peer.connect().await.unwrap();
        // A real overlapped Windows handle exercises the bridge without posing as a COM device.
        let port =
            Arc::new(unsafe { serial2::SerialPort::from_raw_handle(file.into_raw_handle()) });
        let sessions = Arc::new(Sessions::default());
        let (entry, rx, closed, mut received) = fixture_entry(&sessions, "bridge");
        let (out, out_rx) = mpsc::channel(8);
        tokio::spawn(crate::sessions::pump(
            "bridge".into(),
            entry.clone(),
            out_rx,
        ));
        bridge(
            sessions.clone(),
            "bridge".into(),
            entry.clone(),
            "test-pipe".into(),
            port,
            rx,
            closed,
            out,
        );
        peer.write_all("串口双向\r\n".as_bytes()).await.unwrap();
        let mut text = String::new();
        tokio::time::timeout(Duration::from_secs(3), async {
            while !text.contains("串口双向") {
                let e = received.recv().await.unwrap();
                if e["type"] == "data" {
                    text.push_str(e["data"].as_str().unwrap());
                    entry
                        .permits
                        .add_permits(e["bytes"].as_u64().unwrap() as usize);
                }
            }
        })
        .await
        .unwrap();
        entry
            .input
            .send(Input::Data("RAW_WRITE\r".into()))
            .await
            .unwrap();
        let mut echoed = [0u8; 10];
        peer.read_exact(&mut echoed).await.unwrap();
        assert_eq!(&echoed, b"RAW_WRITE\r");
        peer.write_all(&vec![b'x'; 2 * 1024 * 1024]).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
        let mut delivered = 0;
        while let Ok(event) = received.try_recv() {
            if event["type"] == "data" {
                delivered += event["bytes"].as_u64().unwrap() as usize;
            }
        }
        assert!(
            delivered > 0 && delivered <= 256 * 1024,
            "without ACK, application output must remain within the credit budget: {delivered}"
        );
        entry.permits.add_permits(delivered);
        tokio::time::timeout(Duration::from_secs(3), async {
            while delivered < 2 * 1024 * 1024 {
                let event = received.recv().await.unwrap();
                if event["type"] == "data" {
                    let n = event["bytes"].as_u64().unwrap() as usize;
                    delivered += n;
                    entry.permits.add_permits(n);
                }
            }
        })
        .await
        .unwrap();
        assert_eq!(delivered, 2 * 1024 * 1024);
        tokio::time::sleep(Duration::from_millis(20)).await;
        sessions.close("bridge");
        tokio::time::timeout(Duration::from_secs(3), async {
            while received.recv().await.unwrap()["type"] != "exit" {}
        })
        .await
        .unwrap();
        assert!(entry.serial.lock().unwrap().is_none());
        assert!(sessions.get("bridge").is_err());
        let closed = tokio::time::timeout(Duration::from_secs(3), peer.read(&mut [0u8; 1]))
            .await
            .unwrap();
        assert!(
            matches!(closed, Ok(0)) || closed.is_err(),
            "all OS handles must close even while Entry is retained"
        );
    }
    #[cfg(windows)]
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn windows_serial_peer_disconnect_stops_read_loop() {
        use std::os::windows::{
            fs::OpenOptionsExt,
            io::{FromRawHandle, IntoRawHandle},
        };
        let name = format!("\\\\.\\pipe\\allterm-serial-eof-{}", uuid::Uuid::new_v4());
        let peer = tokio::net::windows::named_pipe::ServerOptions::new()
            .create(&name)
            .unwrap();
        let file = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .custom_flags(0x40000000)
            .open(&name)
            .unwrap();
        peer.connect().await.unwrap();
        let port =
            Arc::new(unsafe { serial2::SerialPort::from_raw_handle(file.into_raw_handle()) });
        let sessions = Arc::new(Sessions::default());
        let (entry, rx, closed, mut events) = fixture_entry(&sessions, "eof");
        let (out, out_rx) = mpsc::channel(8);
        tokio::spawn(crate::sessions::pump("eof".into(), entry.clone(), out_rx));
        bridge(
            sessions.clone(),
            "eof".into(),
            entry.clone(),
            "test-pipe".into(),
            port,
            rx,
            closed,
            out,
        );
        drop(peer);
        let error = tokio::time::timeout(Duration::from_secs(2), async {
            loop {
                let e = events.recv().await.unwrap();
                if e["type"] == "error" {
                    break e;
                }
            }
        })
        .await;
        sessions.close("eof");
        assert!(
            error.is_ok(),
            "EOF must stop the read task rather than spin"
        );
        assert!(entry.serial.lock().unwrap().is_none());
    }
    #[test]
    fn serial_settings_reject_paths_and_invalid_line_parameters() {
        let mut s = Settings {
            device: " com012 ".into(),
            ..Default::default()
        };
        assert_eq!(s.clone().validate().unwrap().device, "COM12");
        for device in [
            "C:\\private.txt",
            "\\\\.\\C:",
            "COM0",
            "COM+1",
            "COM65536",
            "COM1/../x",
            "/dev/ttyS0",
        ] {
            s.device = device.into();
            assert!(s.clone().validate().is_err());
        }
        s.device = "COM1".into();
        s.baud_rate = 0;
        assert!(s.clone().validate().is_err());
        s.baud_rate = 9600;
        s.data_bits = 9;
        assert!(s.clone().validate().is_err());
        s.data_bits = 7;
        s.parity = "even".into();
        s.stop_bits = 2;
        s.flow_control = "hardware".into();
        assert!(s.validate().is_ok());
    }
    #[test]
    fn enumerate_real_windows_ports_without_opening_devices() {
        let value = ports().unwrap();
        assert!(value.is_array());
        println!("System serial ports (not opened): {value}");
    }
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn missing_serial_device_reports_error_and_releases_session() {
        let available = ports().unwrap();
        let device = (60000..65535)
            .rev()
            .map(|n| format!("COM{n}"))
            .find(|name| !available.as_array().unwrap().iter().any(|v| v == name))
            .unwrap();
        let dir = tempfile::tempdir().unwrap();
        let store =
            Arc::new(crate::store::Store::load(dir.path().join("connections.json")).unwrap());
        let sessions = Arc::new(Sessions::default());
        let profile:Profile=serde_json::from_value(json!({"id":"serial","name":"No device","protocol":"serial","serial":{"device":device}})).unwrap();
        let err = sessions
            .open(
                "serial-missing".into(),
                Some(profile),
                String::new(),
                String::new(),
                store,
                Arc::new(|_| true),
            )
            .await
            .unwrap_err();
        assert!(err.contains("无法打开串口"), "{err}");
        assert!(sessions.get("serial-missing").is_err());
    }
}
