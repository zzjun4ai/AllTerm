use crate::sessions::{Entry, Verifier};
use crate::store::Result;
use russh::{client, ChannelMsg};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, VecDeque};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const SCRIPT: &str = include_str!("linux_sample.sh");
const MAX_OUTPUT: usize = 4 * 1024 * 1024;
const HISTORY_LIMIT: usize = 120;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StatusLevel {
    Normal,
    Warning,
    Critical,
    Offline,
}

impl StatusLevel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Normal => "正常",
            Self::Warning => "警告",
            Self::Critical => "严重",
            Self::Offline => "离线",
        }
    }

    pub fn from_percent(value: f64, warn: f64, crit: f64, online: bool) -> Self {
        if !online {
            Self::Offline
        } else if value >= crit {
            Self::Critical
        } else if value >= warn {
            Self::Warning
        } else {
            Self::Normal
        }
    }

    pub fn combine(levels: impl IntoIterator<Item = Self>) -> Self {
        let mut worst = Self::Normal;
        for l in levels {
            worst = match (worst, l) {
                (Self::Offline, _) | (_, Self::Offline) => Self::Offline,
                (Self::Critical, _) | (_, Self::Critical) => Self::Critical,
                (Self::Warning, _) | (_, Self::Warning) => Self::Warning,
                _ => Self::Normal,
            };
        }
        worst
    }
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct HostSnapshot {
    pub server_id: String,
    pub ts: i64,
    pub online: bool,
    pub cpu_percent: f64,
    pub mem_used: u64,
    pub mem_total: u64,
    pub mem_percent: f64,
    pub swap_used: u64,
    pub swap_total: u64,
    pub load1: f64,
    pub load5: f64,
    pub load15: f64,
    pub net_rx: f64,
    pub net_tx: f64,
    pub uptime: f64,
    pub process_count: u64,
    pub container_count: usize,
    pub error: Option<String>,
    pub arch: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct DiskInfo {
    pub fs: String,
    pub total: u64,
    pub used: u64,
    pub mount: String,
}

impl DiskInfo {
    pub fn percent(&self) -> f64 {
        percent(self.used, self.total)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub ppid: u32,
    pub user: String,
    pub cpu_percent: f64,
    pub cpu_measured: bool,
    pub mem_percent: f64,
    pub rss: u64,
    pub etimes: u64,
    pub command: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ServiceUnit {
    pub unit: String,
    pub active: String,
    pub sub: String,
    pub description: String,
    pub cpu_percent: Option<f64>,
    pub memory_bytes: Option<u64>,
    pub tasks: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ContainerInfo {
    pub cid: String,
    pub name: String,
    pub image: String,
    pub state: String,
    pub status_text: String,
    pub cpu_percent: f64,
    pub mem_used: f64,
    pub mem_percent: f64,
    pub net_io: String,
    pub block_io: String,
    pub pids: u64,
    pub compose_project: Option<String>,
    pub compose_service: Option<String>,
    pub stats_available: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GpuDevice {
    pub index: u32,
    pub uuid: String,
    pub name: String,
    pub utilization: Option<f64>,
    pub memory_used_mib: Option<f64>,
    pub memory_total_mib: Option<f64>,
    pub memory_free_mib: Option<f64>,
    pub temperature_c: Option<f64>,
    pub power_w: Option<f64>,
}

impl GpuDevice {
    pub fn vram_percent(&self) -> Option<f64> {
        let total = self.memory_total_mib.filter(|t| *t > 0.0)?;
        Some((100.0 * self.memory_used_mib? / total).min(100.0))
    }

    pub fn free_mib(&self) -> Option<f64> {
        if let Some(free) = self.memory_free_mib {
            return Some(free.max(0.0));
        }
        let total = self.memory_total_mib?;
        let used = self.memory_used_mib?;
        Some((total - used).max(0.0))
    }

    pub fn is_idle(&self) -> bool {
        let util_low = self.utilization.unwrap_or(0.0) < 10.0;
        let vram_low = self.vram_percent().unwrap_or(0.0) < 10.0
            || self.memory_used_mib.unwrap_or(0.0) < 512.0;
        util_low && vram_low
    }

    pub fn status_label(&self) -> &'static str {
        if self.is_idle() {
            "空闲"
        } else if self.vram_percent().unwrap_or(0.0) >= 85.0
            || self.utilization.unwrap_or(0.0) >= 85.0
        {
            "高负载"
        } else {
            "使用中"
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct GpuProcess {
    pub gpu_uuid: String,
    pub pid: u32,
    pub name: String,
    pub user: Option<String>,
    pub memory_mib: Option<f64>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct GpuSample {
    pub status: String,
    pub processes_available: bool,
    pub devices: Vec<GpuDevice>,
    pub processes: Vec<GpuProcess>,
    #[serde(default)]
    pub error: Option<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct ServerSample {
    pub host: HostSnapshot,
    pub disks: Vec<DiskInfo>,
    pub processes: Vec<ProcessInfo>,
    pub services: Vec<ServiceUnit>,
    #[serde(skip)]
    pub service_counters: HashMap<String, (String, u64)>,
    pub containers: Vec<ContainerInfo>,
    pub docker_available: bool,
    pub gpu: GpuSample,
    #[serde(skip)]
    pub counters: HashMap<String, (u64, u64)>,
}

impl ServerSample {
    pub fn max_disk_percent(&self) -> f64 {
        self.disks.iter().map(DiskInfo::percent).fold(0.0, f64::max)
    }

    /// Returns (total_gpus, idle_gpus, avg_util_pct, used_mib, free_mib, total_mib).
    pub fn gpu_summary(&self) -> (usize, usize, f64, f64, f64, f64) {
        let total = self.gpu.devices.len();
        if total == 0 {
            return (0, 0, 0.0, 0.0, 0.0, 0.0);
        }
        let mut idle = 0_usize;
        let mut util_sum = 0.0_f64;
        let mut util_cnt = 0_usize;
        let mut used_mib = 0.0_f64;
        let mut free_mib = 0.0_f64;
        let mut total_mib = 0.0_f64;
        for g in &self.gpu.devices {
            if g.is_idle() {
                idle += 1;
            }
            if let Some(u) = g.utilization {
                util_sum += u;
                util_cnt += 1;
            }
            used_mib += g.memory_used_mib.unwrap_or(0.0);
            free_mib += g.free_mib().unwrap_or(0.0);
            total_mib += g.memory_total_mib.unwrap_or(0.0);
        }
        let avg_util = if util_cnt > 0 {
            util_sum / util_cnt as f64
        } else {
            0.0
        };
        (total, idle, avg_util, used_mib, free_mib, total_mib)
    }

    pub fn overall_level(&self) -> StatusLevel {
        let online = self.host.online;
        StatusLevel::combine([
            StatusLevel::from_percent(self.host.cpu_percent, 85.0, 95.0, online),
            StatusLevel::from_percent(self.host.mem_percent, 85.0, 95.0, online),
            StatusLevel::from_percent(self.max_disk_percent(), 80.0, 90.0, online),
        ])
    }
}

#[derive(Default)]
pub struct MonitorService {
    latest: Mutex<HashMap<String, ServerSample>>,
    history: Mutex<HashMap<String, VecDeque<ServerSample>>>,
}

impl MonitorService {
    pub fn latest(&self, server_id: &str) -> Option<ServerSample> {
        self.latest.lock().unwrap().get(server_id).cloned()
    }

    pub fn all_latest(&self) -> HashMap<String, ServerSample> {
        self.latest.lock().unwrap().clone()
    }

    pub fn history(&self, server_id: &str) -> Vec<ServerSample> {
        self.history
            .lock()
            .unwrap()
            .get(server_id)
            .map(|q| q.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn record_error(&self, server_id: &str, err: String) -> ServerSample {
        let sample = ServerSample {
            host: HostSnapshot {
                server_id: server_id.to_string(),
                ts: now_ms(),
                online: false,
                error: Some(err),
                ..Default::default()
            },
            ..Default::default()
        };
        self.latest
            .lock()
            .unwrap()
            .insert(server_id.to_string(), sample.clone());
        sample
    }

    pub async fn collect_from_entry(&self, server_id: &str, entry: &Entry) -> Result<ServerSample> {
        if *entry.cancel.borrow() {
            return Err("SSH 会话已关闭".into());
        }
        let ssh = entry.ssh.get().ok_or("SSH 会话尚未连接")?;
        self.collect_from_ssh(server_id, ssh).await
    }

    pub async fn run_workload_on_entry(&self, entry: &Entry, kind: &WorkloadKind) -> Result<String> {
        if *entry.cancel.borrow() {
            return Err("SSH 会话已关闭".into());
        }
        let ssh = entry.ssh.get().ok_or("SSH 会话尚未连接")?;
        let script = kind.build_script();
        exec_script(ssh, &script).await
    }

    pub async fn collect_from_ssh(
        &self,
        server_id: &str,
        ssh: &client::Handle<Verifier>,
    ) -> Result<ServerSample> {
        let raw = exec_script(ssh, SCRIPT).await?;
        let ts = now_ms();
        let prev = self.latest.lock().unwrap().get(server_id).cloned();
        let sample = parse_sample(&raw, server_id, ts, prev.as_ref())?;
        {
            self.latest
                .lock()
                .unwrap()
                .insert(server_id.to_string(), sample.clone());
        }
        {
            let mut history = self.history.lock().unwrap();
            let ring = history.entry(server_id.to_string()).or_default();
            ring.push_back(sample.clone());
            while ring.len() > HISTORY_LIMIT {
                ring.pop_front();
            }
        }
        Ok(sample)
    }
}

async fn exec_script(ssh: &client::Handle<Verifier>, script: &str) -> Result<String> {
    let mut channel = ssh
        .channel_open_session()
        .await
        .map_err(|e| format!("打开监控采集通道失败：{e}"))?;
    let cmd = format!("sh -c {}", shell_quote(script));
    channel
        .exec(true, cmd)
        .await
        .map_err(|e| format!("执行监控采集脚本失败：{e}"))?;

    let mut out = Vec::with_capacity(16 * 1024);
    let read_fut = async {
        while let Some(msg) = channel.wait().await {
            match msg {
                ChannelMsg::Data { data } => {
                    if out.len() + data.len() > MAX_OUTPUT {
                        return Err("监控输出超过 4 MiB 上限".to_string());
                    }
                    out.extend_from_slice(&data);
                }
                ChannelMsg::Eof | ChannelMsg::Close => break,
                _ => {}
            }
        }
        Ok(())
    };

    let res = tokio::time::timeout(Duration::from_secs(18), read_fut)
        .await
        .map_err(|_| "监控采集超时（18 秒）".to_string())?;
    let _ = channel.close().await;
    res?;
    Ok(String::from_utf8_lossy(&out).into_owned())
}

fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

pub fn percent(used: u64, total: u64) -> f64 {
    if total > 0 {
        (100.0 * used as f64 / total as f64).min(100.0)
    } else {
        0.0
    }
}

fn finite(s: &str) -> Option<f64> {
    s.trim()
        .parse::<f64>()
        .ok()
        .filter(|n| n.is_finite() && *n >= 0.0)
}

fn cpu_times(line: &str) -> Option<(u64, u64)> {
    let mut fields = line.split_whitespace();
    if fields.next()? != "cpu" {
        return None;
    }
    let v: Vec<u64> = fields
        .take(8)
        .map(str::parse)
        .collect::<std::result::Result<_, _>>()
        .ok()?;
    let idle = v.get(3)?.checked_add(*v.get(4).unwrap_or(&0))?;
    let total = v.into_iter().try_fold(0_u64, u64::checked_add)?;
    Some((total, idle))
}

fn docker_bytes(s: &str) -> Option<f64> {
    let s = s.trim();
    let index = s.find(|c: char| c.is_ascii_alphabetic())?;
    let (number, suffix) = s.split_at(index);
    let value = finite(number)?;
    let unit = match suffix {
        "B" => 1.0,
        "kB" | "KB" => 1_000.0,
        "MB" => 1_000_000.0,
        "GB" => 1_000_000_000.0,
        "KiB" => 1024.0,
        "MiB" => 1_048_576.0,
        "GiB" => 1_073_741_824.0,
        "TB" => 1_000_000_000_000.0,
        "TiB" => 1_099_511_627_776.0,
        _ => return None,
    };
    Some(value * unit)
}

fn parse_gpu(sections: &HashMap<&str, Vec<&str>>) -> GpuSample {
    let rows = |key| sections.get(key).into_iter().flatten().copied();
    let mut devices: Vec<_> = rows("GPU")
        .filter_map(|line| {
            let (index, row) = line.split_once(',')?;
            let (uuid, row) = row.split_once(',')?;
            let (name, util, used, total, temp, power, free) = if let Some(fields) = row
                .rsplitn(7, ',')
                .map(str::trim)
                .collect::<Vec<_>>()
                .try_into()
                .ok()
            {
                let [free, power, temp, total, used, util, name] = fields;
                (name, util, used, total, temp, power, finite(free))
            } else {
                let [power, temp, total, used, util, name]: [&str; 6] = row
                    .rsplitn(6, ',')
                    .map(str::trim)
                    .collect::<Vec<_>>()
                    .try_into()
                    .ok()?;
                (name, util, used, total, temp, power, None)
            };
            let uuid = uuid.trim();
            if !uuid.starts_with("GPU-") {
                return None;
            }
            Some(GpuDevice {
                index: index.trim().parse().ok()?,
                uuid: uuid.into(),
                name: name.into(),
                utilization: finite(util).filter(|n| *n <= 100.0),
                memory_used_mib: finite(used),
                memory_total_mib: finite(total),
                memory_free_mib: free,
                temperature_c: finite(temp),
                power_w: finite(power),
            })
        })
        .collect();
    devices.sort_by_key(|g| g.index);

    let users: HashMap<u32, &str> = rows("GPU_USERS")
        .filter_map(|line| {
            let mut fields = line.trim().split_whitespace();
            Some((fields.next()?.parse::<u32>().ok()?, fields.next()?))
        })
        .collect();

    let mut processes: Vec<_> = rows("GPU_APPS")
        .filter_map(|line| {
            let (uuid, rest) = line.split_once(',')?;
            let (pid, rest) = rest.split_once(',')?;
            let (name, memory) = rest.rsplit_once(',')?;
            let pid = pid.trim().parse().ok()?;
            let uuid = uuid.trim();
            if !devices.iter().any(|gpu| gpu.uuid == uuid) {
                return None;
            }
            Some(GpuProcess {
                gpu_uuid: uuid.into(),
                pid,
                name: name.trim().into(),
                user: users.get(&pid).map(|s| (*s).into()),
                memory_mib: finite(memory),
            })
        })
        .collect();
    processes.sort_by(|a, b| {
        b.memory_mib
            .unwrap_or(-1.0)
            .total_cmp(&a.memory_mib.unwrap_or(-1.0))
    });

    let error = sections.get("GPU_ERROR").and_then(|lines| {
        let joined = lines
            .iter()
            .map(|l| l.trim())
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        (!joined.is_empty()).then_some(joined)
    });

    GpuSample {
        status: if sections.contains_key("GPU_ERROR") {
            "error"
        } else if sections.contains_key("GPU_UNAVAILABLE") {
            "unavailable"
        } else if devices.is_empty() {
            "unknown"
        } else {
            "ok"
        }
        .into(),
        processes_available: sections.contains_key("GPU_APPS")
            && !sections.contains_key("GPU_APPS_ERROR"),
        devices,
        processes,
        error,
    }
}

fn process_stats<'a>(rows: impl Iterator<Item = &'a str>) -> HashMap<u32, (u64, u64)> {
    rows.filter_map(|row| {
        let mut fields = row.split_whitespace();
        Some((
            fields.next()?.parse().ok()?,
            (fields.next()?.parse().ok()?, fields.next()?.parse().ok()?),
        ))
    })
    .collect()
}

fn parse_processes(sections: &HashMap<&str, Vec<&str>>) -> Vec<ProcessInfo> {
    let rows = |key| sections.get(key).into_iter().flatten().copied();
    let timestamp = |key| {
        rows(key)
            .next()?
            .split_ascii_whitespace()
            .next()
            .and_then(finite)
    };
    let window = (|| {
        let hz = rows("PROC_HZ").next().and_then(finite)?;
        let elapsed = timestamp("PROC_TIME2")? - timestamp("PROC_TIME1")?;
        (hz > 0.0 && elapsed > 0.0).then_some(hz * elapsed)
    })();
    let first = process_stats(rows("PROC_TICKS1"));
    let second = process_stats(rows("PROC_TICKS2"));
    let window = window.filter(|_| !first.is_empty() && !second.is_empty());

    let mut processes: Vec<ProcessInfo> = rows("PROC")
        .filter_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() < 8 {
                return None;
            }
            let pid = fields[0].parse::<u32>().ok()?;
            let (cpu, measured) = if let Some(ticks_per_core) = window {
                let (start, earlier) = first.get(&pid)?;
                let (current_start, later) = second.get(&pid)?;
                if start != current_start {
                    return None;
                }
                (100.0 * later.checked_sub(*earlier)? as f64 / ticks_per_core, true)
            } else {
                (finite(fields[3])?, false)
            };
            Some(ProcessInfo {
                pid,
                ppid: fields[1].parse::<u32>().ok()?,
                user: fields[2].into(),
                cpu_percent: cpu,
                cpu_measured: measured,
                mem_percent: finite(fields[4])?,
                rss: fields[5].parse::<u64>().ok()?.checked_mul(1024)?,
                etimes: fields[6].parse::<u64>().ok()?,
                command: fields[7..].join(" "),
            })
        })
        .collect();
    processes.sort_by(|a, b| b.cpu_percent.total_cmp(&a.cpu_percent));
    processes.truncate(30);
    processes
}

fn systemd_counter(value: Option<&&str>) -> Option<u64> {
    let value = value?.parse::<u64>().ok()?;
    (value != u64::MAX).then_some(value)
}

fn parse_services(
    sections: &HashMap<&str, Vec<&str>>,
    previous: Option<&ServerSample>,
    ts: i64,
    uptime: f64,
) -> (Vec<ServiceUnit>, HashMap<String, (String, u64)>) {
    let rows = |key| sections.get(key).into_iter().flatten().copied();
    let lines = rows("SYSTEMD_RESOURCES").collect::<Vec<_>>();
    let resources: HashMap<_, _> = lines
        .split(|line| line.is_empty())
        .filter_map(|block| {
            let fields: HashMap<_, _> = block
                .iter()
                .filter_map(|line| line.split_once('='))
                .collect();
            Some((*fields.get("Id")?, fields))
        })
        .collect();
    let previous = previous.filter(|p| p.host.online && p.host.ts < ts && p.host.uptime <= uptime);
    let mut counters = HashMap::new();
    let services = rows("SYSTEMD")
        .filter_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() < 4 {
                return None;
            }
            let unit = fields[0];
            let active = match fields[2] {
                "active" | "inactive" | "failed" => fields[2],
                _ => "other",
            };
            let mut cpu_percent = None;
            if let Some(record) = resources.get(unit) {
                if let (Some(invocation), Some(cpu)) = (
                    record.get("InvocationID").filter(|s| !s.is_empty()),
                    systemd_counter(record.get("CPUUsageNSec")),
                ) {
                    if let Some(previous) = previous {
                        if let Some((_, old_cpu)) = previous
                            .service_counters
                            .get(unit)
                            .filter(|(id, _)| id == invocation)
                        {
                            cpu_percent = cpu.checked_sub(*old_cpu).map(|delta| {
                                100.0 * delta as f64 / ((ts - previous.host.ts) as f64 * 1_000_000.0)
                            });
                        }
                    }
                    counters.insert(unit.into(), (invocation.to_string(), cpu));
                }
            }
            let memory_bytes = resources
                .get(unit)
                .and_then(|r| systemd_counter(r.get("MemoryCurrent")));
            let tasks = resources
                .get(unit)
                .and_then(|r| systemd_counter(r.get("TasksCurrent")));
            Some(ServiceUnit {
                unit: unit.into(),
                active: active.into(),
                sub: fields[3].into(),
                description: fields[4..].join(" "),
                cpu_percent,
                memory_bytes,
                tasks,
            })
        })
        .collect();
    (services, counters)
}

fn parse_docker<'a>(
    rows: impl Iterator<Item = &'a str>,
    stats: impl Iterator<Item = &'a str>,
) -> Vec<ContainerInfo> {
    let stats_map: HashMap<&str, (Option<f64>, Option<f64>, Option<f64>, &str, &str, u64)> = stats
        .filter_map(|row| {
            let [id, cpu, memory, memory_pct, net, block, pids]: [&str; 7] = row
                .split('\t')
                .collect::<Vec<_>>()
                .try_into()
                .ok()?;
            let used = memory.split('/').next().and_then(docker_bytes);
            Some((
                id,
                (
                    finite(cpu.trim_end_matches('%')),
                    used,
                    finite(memory_pct.trim_end_matches('%')),
                    net,
                    block,
                    pids.parse::<u64>().unwrap_or(0),
                ),
            ))
        })
        .collect();

    rows.filter_map(|row| {
        let mut fields = row.split('\t');
        let (cid, name, image, state, status_text) = (
            fields.next()?,
            fields.next()?,
            fields.next()?,
            fields.next()?,
            fields.next()?,
        );
        let label = |field: Option<&str>| {
            field
                .and_then(|s| serde_json::from_str::<String>(s).ok())
                .filter(|s| !s.is_empty())
        };
        let (compose_project, compose_service) = (label(fields.next()), label(fields.next()));
        let state = match state {
            "running" | "exited" | "paused" => state,
            _ => "other",
        };
        let stat = stats_map.get(cid);
        Some(ContainerInfo {
            cid: cid.into(),
            name: name.into(),
            image: image.into(),
            state: state.into(),
            status_text: status_text.into(),
            cpu_percent: stat.and_then(|s| s.0).unwrap_or(0.0),
            mem_used: stat.and_then(|s| s.1).unwrap_or(0.0),
            mem_percent: stat.and_then(|s| s.2).unwrap_or(0.0),
            net_io: stat.map(|s| s.3).unwrap_or("—").into(),
            block_io: stat.map(|s| s.4).unwrap_or("—").into(),
            pids: stat.map(|s| s.5).unwrap_or(0),
            compose_project,
            compose_service,
            stats_available: stat.is_some_and(|s| s.0.is_some() && s.1.is_some()),
        })
    })
    .collect()
}

pub fn parse_sample(
    data: &str,
    id: &str,
    ts: i64,
    previous: Option<&ServerSample>,
) -> Result<ServerSample> {
    let mut sections: HashMap<&str, Vec<&str>> = HashMap::new();
    let mut section = "";
    for line in data.lines() {
        if let Some(key) = line
            .strip_prefix("==")
            .and_then(|s| s.strip_suffix("=="))
            .filter(|s| {
                s.bytes()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == b'_')
            })
        {
            section = key;
            sections.entry(key).or_default();
        } else {
            sections.entry(section).or_default().push(line);
        }
    }
    let rows = |key| sections.get(key).into_iter().flatten().copied();
    let (total1, idle1) = rows("CPU1")
        .next()
        .and_then(cpu_times)
        .ok_or("无法读取 Linux CPU 计数")?;
    let (total2, idle2) = rows("CPU2")
        .next()
        .and_then(cpu_times)
        .ok_or("无法读取 Linux CPU 计数")?;
    let total_delta = total2.saturating_sub(total1);
    if total_delta == 0 || !sections.contains_key("END") {
        return Err("Linux 采集结果不完整".into());
    }
    let cpu_percent = percent(
        total_delta.saturating_sub(idle2.saturating_sub(idle1)),
        total_delta,
    );

    let mem: HashMap<_, _> = rows("MEM")
        .filter_map(|line| {
            let (key, value) = line.split_once(':')?;
            Some((
                key,
                value
                    .split_whitespace()
                    .next()?
                    .parse::<u64>()
                    .ok()?
                    .checked_mul(1024)?,
            ))
        })
        .collect();
    let mem_total = *mem
        .get("MemTotal")
        .filter(|v| **v > 0)
        .ok_or("无法读取总内存")?;
    let mem_used = mem_total.saturating_sub(
        *mem.get("MemAvailable")
            .or_else(|| mem.get("MemFree"))
            .ok_or("无法读取可用内存")?,
    );
    let swap_total = *mem.get("SwapTotal").unwrap_or(&0);
    let mut load = rows("LOAD")
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .map(|s| finite(s).unwrap_or(0.0));
    let uptime = rows("UPTIME")
        .next()
        .and_then(|line| line.split_whitespace().next())
        .and_then(finite)
        .unwrap_or_default();

    let counters: HashMap<String, (u64, u64)> = rows("NET")
        .filter_map(|l| {
            let (name, counters) = l.split_once(':')?;
            let name = name.trim();
            if name == "lo" {
                return None;
            }
            let mut fields = counters.split_whitespace();
            Some((
                name.into(),
                (fields.next()?.parse().ok()?, fields.nth(7)?.parse().ok()?),
            ))
        })
        .collect();

    let disks: Vec<DiskInfo> = rows("DISK")
        .skip(1)
        .filter_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.len() < 6 {
                return None;
            }
            Some(DiskInfo {
                fs: fields[0].into(),
                total: fields[1].parse::<u64>().ok()?,
                used: fields[2].parse::<u64>().ok()?,
                mount: fields[5..].join(" "),
            })
        })
        .collect();

    let processes = parse_processes(&sections);
    let (services, service_counters) = parse_services(&sections, previous, ts, uptime);
    let containers = parse_docker(rows("DOCKER"), rows("DOCKER_STATS"));

    let mut sample = ServerSample {
        host: HostSnapshot {
            server_id: id.into(),
            ts,
            online: true,
            cpu_percent,
            mem_used,
            mem_total,
            mem_percent: percent(mem_used, mem_total),
            swap_total,
            swap_used: swap_total.saturating_sub(*mem.get("SwapFree").unwrap_or(&0)),
            load1: load.next().unwrap_or_default(),
            load5: load.next().unwrap_or_default(),
            load15: load.next().unwrap_or_default(),
            net_rx: 0.0,
            net_tx: 0.0,
            uptime,
            process_count: rows("PROC").filter(|line| !line.is_empty()).count() as u64,
            container_count: containers.iter().filter(|c| c.state == "running").count(),
            error: None,
            arch: rows("ARCH").next().map(str::to_owned),
        },
        disks,
        processes,
        services,
        service_counters,
        containers,
        docker_available: sections.contains_key("DOCKER_OK"),
        gpu: parse_gpu(&sections),
        counters,
    };

    if let Some(prev) =
        previous.filter(|p| p.host.online && p.host.uptime <= sample.host.uptime && p.host.ts < ts)
    {
        let seconds = (ts - prev.host.ts) as f64 / 1000.0;
        if seconds > 0.0 {
            for (name, (rx, tx)) in &sample.counters {
                if let Some((prev_rx, prev_tx)) = prev.counters.get(name) {
                    sample.host.net_rx += rx.saturating_sub(*prev_rx) as f64 / seconds;
                    sample.host.net_tx += tx.saturating_sub(*prev_tx) as f64 / seconds;
                }
            }
        }
    }

    Ok(sample)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkloadKind {
    GpuMemoryHold {
        gpu_index: u32,
        memory_mib: u32,
        duration_secs: u32,
    },
    GpuComputeBurn {
        gpu_index: u32,
        duration_secs: u32,
    },
    CpuBurn {
        workers: u32,
        duration_secs: u32,
    },
    MemoryHold {
        memory_mib: u32,
        duration_secs: u32,
    },
    CheckStatus,
    SuspendAll,
    ResumeAll,
    StopAll,
}

fn gpu_script(gpu_index: u32, memory_mib: u32, duration_secs: u32, compute: bool) -> String {
    let idx = gpu_index.min(31);
    let mib = memory_mib.clamp(64, 163_840);
    let dur = if duration_secs == 0 { 0 } else { duration_secs.clamp(10, 86_400) };
    let mode = if compute { "compute" } else { "memory" };
    let name = if compute { "burn" } else { "mem" };
    let source = include_str!("gpu_workload.py");
    format!(r#"set -e
PY=$(command -v python3 || command -v python || true)
if [ -z "$PY" ]; then echo "错误：未找到 Python"; exit 1; fi
PIDFILE="/tmp/allterm_gpu_{name}_{idx}.pid"
LOGFILE="/tmp/allterm_gpu_{name}_{idx}.log"
if [ -f "$PIDFILE" ] && kill -0 "$(cat "$PIDFILE")" 2>/dev/null; then
  echo "GPU#{idx} 同类脚本已运行，请先停止"; exit 1
fi
CUDA_DEVICE_ORDER=PCI_BUS_ID CUDA_VISIBLE_DEVICES={idx} nohup "$PY" -u -c {source} {mode} {mib} {dur} {idx} >"$LOGFILE" 2>&1 </dev/null &
echo $! > "$PIDFILE"
sleep 0.6
if kill -0 "$(cat "$PIDFILE")" 2>/dev/null; then
  if grep -q '^READY:' "$LOGFILE"; then
    echo "GPU#{idx} 已就绪（PID=$(cat "$PIDFILE")）"
  else
    echo "GPU#{idx} 初始化中，请通过状态检查结果（PID=$(cat "$PIDFILE")）"
  fi
else
  echo "GPU#{idx} 启动失败："
  rm -f "$PIDFILE"
fi
cat "$LOGFILE" 2>/dev/null || true
"#, source = shell_quote(source))
}

impl WorkloadKind {
    pub fn for_gpu_indices(&self, indices: &[u32]) -> Vec<Self> {
        let indices: std::collections::BTreeSet<u32> = indices.iter().copied().filter(|i| *i < 32).collect();
        match *self {
            Self::GpuMemoryHold { memory_mib, duration_secs, .. } => indices.into_iter().map(|gpu_index| Self::GpuMemoryHold { gpu_index, memory_mib, duration_secs }).collect(),
            Self::GpuComputeBurn { duration_secs, .. } => indices.into_iter().map(|gpu_index| Self::GpuComputeBurn { gpu_index, duration_secs }).collect(),
            _ => vec![self.clone()],
        }
    }

    pub fn build_script(&self) -> String {
        match *self {
            Self::GpuMemoryHold {
                gpu_index,
                memory_mib,
                duration_secs,
            } => {
                gpu_script(gpu_index, memory_mib, duration_secs, false)
            }
            Self::GpuComputeBurn { gpu_index, duration_secs } => {
                gpu_script(gpu_index, 4, duration_secs, true)
            }
            Self::CpuBurn {
                workers,
                duration_secs,
            } => {
                let w = workers.clamp(1, 128);
                let dur = if duration_secs == 0 {
                    0
                } else {
                    duration_secs.clamp(5, 86_400)
                };
                let dur_label = if dur == 0 {
                    "无截止（手动停止）".to_string()
                } else {
                    format!("限时 {dur}s")
                };
                format!(
                    r#"set -e
PY=$(command -v python3 || command -v python || true)
if [ -z "$PY" ]; then echo "错误：未找到 python3"; exit 1; fi
PIDFILE="/tmp/allterm_cpu_burn.pid"
LOGFILE="/tmp/allterm_cpu_burn.log"
if [ -f "$PIDFILE" ] && kill -0 "$(cat "$PIDFILE")" 2>/dev/null; then
  kill -TERM -"$(cat "$PIDFILE")" 2>/dev/null || kill "$(cat "$PIDFILE")" 2>/dev/null || true
  sleep 0.3
fi
nohup "$PY" -u -c "
import multiprocessing as mp, time, math
def worker(end_t):
    x = 1.0001
    while end_t is None or time.time() < end_t:
        x = math.sqrt(x * x + 1.0)
if __name__ == '__main__':
    dur = {dur}
    end_t = None if dur <= 0 else time.time() + dur
    ps = [mp.Process(target=worker, args=(end_t,)) for _ in range({w})]
    for p in ps: p.start()
    for p in ps: p.join()
" >"$LOGFILE" 2>&1 </dev/null &
echo $! > "$PIDFILE"
sleep 0.4
echo "已启动 CPU {w} 核压测（{dur_label}，PID=$(cat "$PIDFILE")）""#
                )
            }
            Self::MemoryHold {
                memory_mib,
                duration_secs,
            } => {
                let mib = memory_mib.clamp(64, 131_072);
                let dur = if duration_secs == 0 {
                    0
                } else {
                    duration_secs.clamp(10, 86_400)
                };
                let dur_label = if dur == 0 {
                    "无截止（手动停止）".to_string()
                } else {
                    format!("限时 {dur}s")
                };
                format!(
                    r#"set -e
PY=$(command -v python3 || command -v python || true)
if [ -z "$PY" ]; then echo "错误：未找到 python3"; exit 1; fi
PIDFILE="/tmp/allterm_mem_hold.pid"
LOGFILE="/tmp/allterm_mem_hold.log"
if [ -f "$PIDFILE" ] && kill -0 "$(cat "$PIDFILE")" 2>/dev/null; then
  kill "$(cat "$PIDFILE")" 2>/dev/null || true
  sleep 0.3
fi
nohup "$PY" -u -c "
import time
buf = bytearray({mib} * 1024 * 1024)
for i in range(0, len(buf), 4096):
    buf[i] = 1
dur = {dur}
if dur <= 0:
    while True:
        time.sleep(3600)
else:
    time.sleep(dur)
" >"$LOGFILE" 2>&1 </dev/null &
echo $! > "$PIDFILE"
sleep 0.4
echo "已启动内存占用（{mib} MiB，{dur_label}，PID=$(cat "$PIDFILE")）""#
                )
            }
            Self::CheckStatus => r#"found=0
for f in /tmp/allterm_*.pid; do
  [ -f "$f" ] || continue
  pid=$(cat "$f" 2>/dev/null || true)
  name=$(basename "$f" .pid)
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    stat=$(ps -o stat= -p "$pid" 2>/dev/null | tr -d ' ' || true)
    if [ -f "/tmp/${name}.paused" ] || printf '%s' "$stat" | grep -q 'T'; then
      echo "已挂起: $name (PID=$pid)"
    else
      echo "运行中: $name (PID=$pid)"
    fi
    found=1
  else
    rm -f "$f" "/tmp/${name}.paused"
  fi
done
if [ "$found" -eq 0 ]; then
  echo "当前无运行中的 AllTerm 资源占用脚本"
fi"#
            .into(),
            Self::SuspendAll => r#"suspended=0
for f in /tmp/allterm_*.pid; do
  [ -f "$f" ] || continue
  pid=$(cat "$f" 2>/dev/null || true)
  name=$(basename "$f" .pid)
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    pkill -STOP -P "$pid" 2>/dev/null || true
    kill -STOP "$pid" 2>/dev/null || true
    touch "/tmp/${name}.paused"
    suspended=$((suspended + 1))
  else
    rm -f "$f" "/tmp/${name}.paused"
  fi
done
echo "已挂起 $suspended 个 AllTerm 占用脚本（进程与显存/内存保留，CPU 算力暂停）""#
            .into(),
            Self::ResumeAll => r#"resumed=0
for f in /tmp/allterm_*.pid; do
  [ -f "$f" ] || continue
  pid=$(cat "$f" 2>/dev/null || true)
  name=$(basename "$f" .pid)
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    kill -CONT "$pid" 2>/dev/null || true
    pkill -CONT -P "$pid" 2>/dev/null || true
    rm -f "/tmp/${name}.paused"
    resumed=$((resumed + 1))
  else
    rm -f "$f" "/tmp/${name}.paused"
  fi
done
echo "已恢复 $resumed 个 AllTerm 占用脚本""#
            .into(),
            Self::StopAll => r#"stopped=0
for f in /tmp/allterm_*.pid; do
  [ -f "$f" ] || continue
  pid=$(cat "$f" 2>/dev/null || true)
  name=$(basename "$f" .pid)
  if [ -n "$pid" ] && kill -0 "$pid" 2>/dev/null; then
    kill -CONT "$pid" 2>/dev/null || true
    pkill -CONT -P "$pid" 2>/dev/null || true
    pkill -P "$pid" 2>/dev/null || true
    kill "$pid" 2>/dev/null || true
    stopped=$((stopped + 1))
  fi
  rm -f "$f" "/tmp/${name}.paused"
done
echo "已停止并清理 $stopped 个 AllTerm 占用脚本""#
            .into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_core_host_and_gpu() {
        let raw = "==CPU1==\ncpu 100 0 0 100 0 0 0 0 80\n==CPU2==\ncpu 120 0 0 180 0 0 0 0 100\n==MEM==\nMemTotal: 1000 kB\nMemAvailable: 250 kB\n==UPTIME==\n100 1\n==GPU==\n5, GPU-aa, NVIDIA A100, [N/A], 32000, 40960, 63, 121.3\n0, GPU-bb, NVIDIA RTX, 42, 100, 24000, 49, 50\n==GPU_APPS==\nGPU-aa, 42, /work/a,b/python, 31000\n==GPU_USERS==\n42 alice\n==END==";
        let s = parse_sample(raw, "test", 1000, None).unwrap();
        assert_eq!(s.host.cpu_percent, 20.0);
        assert_eq!(s.host.mem_percent, 75.0);
        assert_eq!(s.gpu.devices.len(), 2);
        assert_eq!(s.gpu.devices[1].utilization, None);
        assert_eq!(s.gpu.processes[0].gpu_uuid, "GPU-aa");
        assert_eq!(s.gpu.processes[0].user.as_deref(), Some("alice"));
    }

    #[test]
    fn process_cpu_window_and_systemd_delta() {
        let sample = |invocation: &str, cpu: u64, ts: i64, previous: Option<&ServerSample>| {
            let text = format!(
                "==CPU1==\ncpu 100 0 0 100 0 0 0 0\n==CPU2==\ncpu 120 0 0 180 0 0 0 0\n==MEM==\nMemTotal: 1000 kB\nMemAvailable: 250 kB\n==UPTIME==\n100 1\n==SYSTEMD==\ntrain.service loaded active running Worker\n==SYSTEMD_RESOURCES==\nId=train.service\nInvocationID={invocation}\nCPUUsageNSec={cpu}\nMemoryCurrent=18446744073709551615\nTasksCurrent=3\n==END=="
            );
            parse_sample(&text, "s", ts, previous).unwrap()
        };
        let first = sample("abc", 1_000_000_000, 1000, None);
        assert!(first.services[0].cpu_percent.is_none());
        let second = sample("abc", 4_000_000_000, 3000, Some(&first));
        assert_eq!(second.services[0].cpu_percent, Some(150.0));
        assert_eq!(second.services[0].tasks, Some(3));
    }

    #[test]
    fn status_thresholds_and_incomplete_sample_rejected() {
        assert_eq!(StatusLevel::from_percent(50.0, 85.0, 95.0, true), StatusLevel::Normal);
        assert_eq!(StatusLevel::from_percent(85.0, 85.0, 95.0, true), StatusLevel::Warning);
        assert_eq!(StatusLevel::from_percent(95.0, 85.0, 95.0, true), StatusLevel::Critical);
        assert_eq!(StatusLevel::from_percent(10.0, 85.0, 95.0, false), StatusLevel::Offline);
        assert_eq!(
            StatusLevel::combine([StatusLevel::Normal, StatusLevel::Warning, StatusLevel::Critical]),
            StatusLevel::Critical
        );
        let incomplete = "==CPU1==\ncpu 100 0 0 100 0 0 0 0\n==CPU2==\ncpu 120 0 0 180 0 0 0 0\n==MEM==\nMemTotal: 1000 kB\nMemAvailable: 250 kB\n";
        assert!(parse_sample(incomplete, "x", 1000, None).is_err());
    }

    #[test]
    fn gpu_multi_selection_targets_each_card_once_and_preserves_non_gpu_jobs() {
        let kind = WorkloadKind::GpuMemoryHold { gpu_index: 0, memory_mib: 1024, duration_secs: 30 };
        let jobs = kind.for_gpu_indices(&[3, 0, 3, 99]);
        assert_eq!(jobs.len(), 2);
        assert!(jobs[0].build_script().contains("/tmp/allterm_gpu_mem_0.pid"));
        assert!(jobs[1].build_script().contains("/tmp/allterm_gpu_mem_3.pid"));
        assert!(kind.for_gpu_indices(&[]).is_empty());
        let cpu = WorkloadKind::CpuBurn { workers: 2, duration_secs: 30 };
        assert_eq!(cpu.for_gpu_indices(&[0, 3]), vec![cpu]);
    }

    #[test]
    fn workload_scripts_enforce_bounds_and_pid_tracking() {
        let gpu_mem = WorkloadKind::GpuMemoryHold {
            gpu_index: 99,
            memory_mib: 10,
            duration_secs: 1,
        }
        .build_script();
        assert!(gpu_mem.contains("CUDA_VISIBLE_DEVICES=31"));
        assert!(gpu_mem.contains(" memory 64 10"));
        assert!(gpu_mem.contains("libcuda.so.1"));
        assert!(gpu_mem.contains("/tmp/allterm_gpu_mem_31.pid"));

        let cpu = WorkloadKind::CpuBurn {
            workers: 0,
            duration_secs: 99999,
        }
        .build_script();
        assert!(cpu.contains("range(1)"));
        assert!(cpu.contains("dur = 86400"));
        assert!(cpu.contains("/tmp/allterm_cpu_burn.pid"));

        // duration_secs == 0 means no deadline (runs until manually stopped)
        let infinite_gpu = WorkloadKind::GpuMemoryHold {
            gpu_index: 0,
            memory_mib: 4096,
            duration_secs: 0,
        }
        .build_script();
        assert!(infinite_gpu.contains(" memory 4096 0"));
        assert!(!infinite_gpu.contains("import torch"));

        let stop = WorkloadKind::StopAll.build_script();
        assert!(stop.contains("/tmp/allterm_*.pid"));
        assert!(stop.contains("pkill -P"));
        assert!(stop.contains("kill -CONT"));

        let suspend = WorkloadKind::SuspendAll.build_script();
        assert!(suspend.contains("kill -STOP"));
        assert!(suspend.contains(".paused"));

        let resume = WorkloadKind::ResumeAll.build_script();
        assert!(resume.contains("kill -CONT"));
        assert!(resume.contains("rm -f"));

        // Verify GPU idle & summary helpers
        let idle_gpu = GpuDevice {
            index: 0,
            uuid: "u0".into(),
            name: "RTX 4090".into(),
            utilization: Some(2.0),
            memory_used_mib: Some(120.0),
            memory_total_mib: Some(24576.0),
            memory_free_mib: None,
            temperature_c: Some(36.0),
            power_w: Some(25.0),
        };
        assert!(idle_gpu.is_idle());
        assert_eq!(idle_gpu.status_label(), "空闲");
        assert_eq!(idle_gpu.free_mib(), Some(24456.0));
    }
}
