// Real readings of this computer, for system widgets. Linux reads /proc and
// /sys directly (no extra programs, except `df`, `systemctl` and, when there
// is one, `nvidia-smi`, each given a few seconds). Elsewhere a reading is
// "unavailable" and says so; nothing is ever estimated or invented.
// Known limits: clock ticks per second and the page size are assumed to be the
// common 100 and 4096.
use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

/// A reading asked for again within this long is the one already taken.
const FRESH: Duration = Duration::from_millis(800);

static CACHE: LazyLock<Mutex<HashMap<String, (Instant, Value)>>> = LazyLock::new(Default::default);

fn unavailable(reason: &str) -> Value {
    json!({ "status": "unavailable", "reason": reason })
}

/// Each requested reading, by name.
pub(super) fn read(kinds: &[String]) -> Value {
    let mut out = Map::new();
    for kind in kinds.iter().take(14) {
        if out.contains_key(kind) {
            continue;
        }
        let cached = CACHE.lock().ok().and_then(|c| c.get(kind).filter(|(at, _)| at.elapsed() < FRESH).map(|(_, v)| v.clone()));
        let value = match cached {
            Some(v) => v,
            None => {
                let v = one(kind);
                if let Ok(mut c) = CACHE.lock() {
                    c.insert(kind.clone(), (Instant::now(), v.clone()));
                }
                v
            }
        };
        out.insert(kind.clone(), value);
    }
    Value::Object(out)
}

fn one(kind: &str) -> Value {
    match kind {
        "cpu" => os::cpu(),
        "memory" => os::memory(),
        "gpu" => os::gpu(),
        "disk" => os::disk(),
        "battery" => os::battery(),
        "network" => os::network(),
        "processes" => os::processes(false),
        "apps" => os::processes(true),
        "temps" => os::temps(),
        "services" => os::services(),
        "info" => os::info(),
        _ => unavailable("this reading is not known"),
    }
}

#[cfg(target_os = "linux")]
mod os {
    use super::*;
    use std::fs;
    use std::io::Read;
    use std::process::{Command, Stdio};

    const TICKS: f64 = 100.0;
    const PAGE: f64 = 4096.0;

    /// Run a program for at most `secs`, returning what it printed.
    fn run(program: &str, args: &[&str], secs: u64) -> Option<String> {
        let mut child = Command::new(program).args(args).stdin(Stdio::null()).stderr(Stdio::null()).stdout(Stdio::piped()).spawn().ok()?;
        let mut pipe = child.stdout.take()?;
        let reader = std::thread::spawn(move || {
            let mut text = String::new();
            let _ = pipe.by_ref().take(1 << 20).read_to_string(&mut text);
            text
        });
        let deadline = Instant::now() + Duration::from_secs(secs);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(15)),
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }
        reader.join().ok()
    }

    fn text(path: &str) -> Option<String> {
        fs::read_to_string(path).ok()
    }

    fn number(path: &str) -> Option<f64> {
        text(path)?.trim().parse().ok()
    }

    /// (busy, total) jiffies per line of /proc/stat: the total, then each core.
    fn stat() -> Vec<(f64, f64)> {
        let Some(raw) = text("/proc/stat") else { return vec![] };
        raw.lines()
            .filter(|l| l.starts_with("cpu"))
            .map(|l| {
                let f: Vec<f64> = l.split_whitespace().skip(1).filter_map(|x| x.parse().ok()).collect();
                let total: f64 = f.iter().take(8).sum();
                let idle = f.get(3).copied().unwrap_or(0.0) + f.get(4).copied().unwrap_or(0.0);
                (total - idle, total)
            })
            .collect()
    }

    static CPU_BEFORE: LazyLock<Mutex<Option<(Instant, Vec<(f64, f64)>)>>> = LazyLock::new(Default::default);

    pub fn cpu() -> Value {
        let now = stat();
        if now.is_empty() {
            return unavailable("/proc/stat could not be read");
        }
        let before = CPU_BEFORE.lock().ok().and_then(|mut b| b.replace((Instant::now(), now.clone())));
        // The first reading has nothing to compare with: take a short second one.
        let (then, now) = match before {
            Some((at, v)) if at.elapsed() < Duration::from_secs(30) && v.len() == now.len() => (v, now),
            _ => {
                std::thread::sleep(Duration::from_millis(200));
                let again = stat();
                if let Ok(mut b) = CPU_BEFORE.lock() {
                    *b = Some((Instant::now(), again.clone()));
                }
                (now, again)
            }
        };
        if then.is_empty() || then.len() != now.len() {
            return unavailable("/proc/stat changed while it was read");
        }
        let pct = |a: (f64, f64), b: (f64, f64)| if b.1 > a.1 { ((b.0 - a.0) / (b.1 - a.1) * 100.0).clamp(0.0, 100.0) } else { 0.0 };
        let total = pct(then[0], now[0]);
        let cores: Vec<f64> = then.iter().zip(&now).skip(1).map(|(a, b)| pct(*a, *b)).collect();
        let model = text("/proc/cpuinfo").and_then(|c| c.lines().find(|l| l.starts_with("model name")).and_then(|l| l.split(':').nth(1)).map(|s| s.trim().to_string()));
        let load: Vec<f64> = text("/proc/loadavg").map(|l| l.split_whitespace().take(3).filter_map(|x| x.parse().ok()).collect()).unwrap_or_default();
        json!({ "status": "ok", "percent": total, "cores": cores, "threads": cores.len(), "model": model, "load": load })
    }

    fn meminfo() -> HashMap<String, f64> {
        text("/proc/meminfo")
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let (k, v) = l.split_once(':')?;
                Some((k.to_string(), v.split_whitespace().next()?.parse::<f64>().ok()? * 1024.0))
            })
            .collect()
    }

    pub fn memory() -> Value {
        let m = meminfo();
        let (Some(total), Some(avail)) = (m.get("MemTotal"), m.get("MemAvailable")) else {
            return unavailable("/proc/meminfo could not be read");
        };
        let swap_total = m.get("SwapTotal").copied().unwrap_or(0.0);
        let swap_free = m.get("SwapFree").copied().unwrap_or(0.0);
        json!({ "status": "ok", "total": total, "available": avail, "used": total - avail, "swap_total": swap_total, "swap_used": swap_total - swap_free })
    }

    pub fn gpu() -> Value {
        if let Ok(cards) = fs::read_dir("/sys/class/drm") {
            let mut names: Vec<_> = cards.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("card") && !n.contains('-')).collect();
            names.sort();
            for card in names {
                let dev = format!("/sys/class/drm/{card}/device");
                let vendor = text(&format!("{dev}/vendor")).unwrap_or_default();
                let busy = number(&format!("{dev}/gpu_busy_percent"));
                let vram_total = number(&format!("{dev}/mem_info_vram_total"));
                if busy.is_none() && vram_total.is_none() {
                    continue;
                }
                let celsius = fs::read_dir(format!("{dev}/hwmon")).ok().and_then(|d| d.flatten().find_map(|h| number(&h.path().join("temp1_input").to_string_lossy())).map(|t| t / 1000.0));
                let name = match vendor.trim() {
                    "0x1002" => "AMD graphics",
                    "0x8086" => "Intel graphics",
                    "0x10de" => "NVIDIA graphics",
                    _ => "Graphics",
                };
                return json!({ "status": "ok", "name": name, "percent": busy, "vram_total": vram_total, "vram_used": number(&format!("{dev}/mem_info_vram_used")), "celsius": celsius });
            }
        }
        if let Some(out) = run("nvidia-smi", &["--query-gpu=name,utilization.gpu,memory.used,memory.total,temperature.gpu", "--format=csv,noheader,nounits"], 3) {
            if let Some(line) = out.lines().next() {
                let f: Vec<&str> = line.split(',').map(str::trim).collect();
                if f.len() == 5 {
                    let mib = |s: &str| s.parse::<f64>().ok().map(|v| v * 1048576.0);
                    return json!({ "status": "ok", "name": f[0], "percent": f[1].parse::<f64>().ok(), "vram_used": mib(f[2]), "vram_total": mib(f[3]), "celsius": f[4].parse::<f64>().ok() });
                }
            }
        }
        unavailable("no graphics card reports its use on this system")
    }

    pub fn disk() -> Value {
        let Some(out) = run("df", &["-PkT", "-x", "tmpfs", "-x", "devtmpfs", "-x", "squashfs", "-x", "overlay", "-x", "efivarfs"], 4) else {
            return unavailable("df could not be run");
        };
        let mounts: Vec<Value> = out
            .lines()
            .skip(1)
            .filter_map(|l| {
                let f: Vec<&str> = l.split_whitespace().collect();
                if f.len() < 7 {
                    return None;
                }
                let (total, used) = (f[2].parse::<f64>().ok()? * 1024.0, f[3].parse::<f64>().ok()? * 1024.0);
                Some(json!({ "mount": f[6..].join(" "), "fs": f[1], "total": total, "used": used }))
            })
            .collect();
        json!({ "status": "ok", "mounts": mounts })
    }

    pub fn battery() -> Value {
        let Some(dir) = fs::read_dir("/sys/class/power_supply").ok().and_then(|d| d.flatten().map(|e| e.path()).find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().starts_with("BAT")))) else {
            return unavailable("this computer has no battery");
        };
        let at = |n: &str| number(&dir.join(n).to_string_lossy());
        let state = text(&dir.join("status").to_string_lossy()).map(|s| s.trim().to_string()).unwrap_or_default();
        // Power in µW (or current × voltage), energy in µWh (or charge × voltage).
        let power = at("power_now").or_else(|| Some(at("current_now")? * at("voltage_now")? / 1e6));
        let (now, full) = match (at("energy_now"), at("energy_full")) {
            (Some(a), Some(b)) => (Some(a), Some(b)),
            _ => (at("charge_now").zip(at("voltage_now")).map(|(c, v)| c * v / 1e6), at("charge_full").zip(at("voltage_now")).map(|(c, v)| c * v / 1e6)),
        };
        let minutes = power.filter(|p| *p > 0.0).zip(now.zip(full)).map(|(p, (n, f))| if state.starts_with("Disch") { n / p * 60.0 } else { (f - n).max(0.0) / p * 60.0 });
        json!({ "status": "ok", "percent": at("capacity"), "state": state, "watts": power.map(|p| p / 1e6), "minutes": minutes.map(f64::round) })
    }

    fn netdev() -> HashMap<String, (f64, f64)> {
        text("/proc/net/dev")
            .unwrap_or_default()
            .lines()
            .skip(2)
            .filter_map(|l| {
                let (name, rest) = l.split_once(':')?;
                let f: Vec<f64> = rest.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                Some((name.trim().to_string(), (*f.first()?, *f.get(8)?)))
            })
            .collect()
    }

    static NET_BEFORE: LazyLock<Mutex<Option<(Instant, HashMap<String, (f64, f64)>)>>> = LazyLock::new(Default::default);

    pub fn network() -> Value {
        let now = netdev();
        if now.is_empty() {
            return unavailable("/proc/net/dev could not be read");
        }
        let at = Instant::now();
        let before = NET_BEFORE.lock().ok().and_then(|mut b| b.replace((at, now.clone())));
        let (then, span, now) = match before {
            Some((t, v)) if t.elapsed() < Duration::from_secs(30) && at.duration_since(t) > Duration::from_millis(300) => (v, at.duration_since(t).as_secs_f64(), now),
            _ => {
                std::thread::sleep(Duration::from_millis(300));
                let again = netdev();
                if let Ok(mut b) = NET_BEFORE.lock() {
                    *b = Some((Instant::now(), again.clone()));
                }
                (now, 0.3, again)
            }
        };
        let mut list: Vec<Value> = now
            .iter()
            .filter(|(n, _)| n.as_str() != "lo")
            .map(|(n, (rx, tx))| {
                let (r0, t0) = then.get(n).copied().unwrap_or((*rx, *tx));
                json!({ "name": n, "rx_per_s": ((rx - r0) / span).max(0.0).round(), "tx_per_s": ((tx - t0) / span).max(0.0).round(), "rx_total": rx, "tx_total": tx })
            })
            .collect();
        list.sort_by(|a, b| a["name"].as_str().cmp(&b["name"].as_str()));
        json!({ "status": "ok", "interfaces": list })
    }

    struct Proc {
        pid: u64,
        name: String,
        ticks: f64,
        rss: f64,
    }

    fn scan() -> Vec<Proc> {
        let Ok(dir) = fs::read_dir("/proc") else { return vec![] };
        dir.flatten()
            .filter_map(|e| {
                let pid: u64 = e.file_name().to_str()?.parse().ok()?;
                let stat = text(&format!("/proc/{pid}/stat"))?;
                // The name sits in parentheses and may itself contain spaces and parentheses.
                let after = stat.get(stat.rfind(')')? + 2..)?;
                let f: Vec<&str> = after.split_whitespace().collect();
                let ticks = f.get(11)?.parse::<f64>().ok()? + f.get(12)?.parse::<f64>().ok()?;
                let rss = text(&format!("/proc/{pid}/statm")).and_then(|s| s.split_whitespace().nth(1)?.parse::<f64>().ok()).unwrap_or(0.0) * PAGE;
                let name = text(&format!("/proc/{pid}/comm")).map(|s| s.trim().to_string()).unwrap_or_default();
                Some(Proc { pid, name, ticks, rss })
            })
            .collect()
    }

    static PROC_BEFORE: LazyLock<Mutex<Option<(Instant, HashMap<u64, f64>)>>> = LazyLock::new(Default::default);

    pub fn processes(grouped: bool) -> Value {
        let now = scan();
        if now.is_empty() {
            return unavailable("/proc could not be read");
        }
        let at = Instant::now();
        let mine: HashMap<u64, f64> = now.iter().map(|p| (p.pid, p.ticks)).collect();
        let before = PROC_BEFORE.lock().ok().and_then(|mut b| b.replace((at, mine)));
        let (then, span, now) = match before {
            Some((t, v)) if t.elapsed() < Duration::from_secs(30) && at.duration_since(t) > Duration::from_millis(400) => (v, at.duration_since(t).as_secs_f64(), now),
            _ => {
                std::thread::sleep(Duration::from_millis(400));
                let again = scan();
                let first: HashMap<u64, f64> = now.iter().map(|p| (p.pid, p.ticks)).collect();
                if let Ok(mut b) = PROC_BEFORE.lock() {
                    *b = Some((Instant::now(), again.iter().map(|p| (p.pid, p.ticks)).collect()));
                }
                (first, 0.4, again)
            }
        };
        let cores = std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64);
        // Percent of one core, as `top` shows it.
        let rows: Vec<(u64, String, f64, f64)> = now
            .iter()
            .map(|p| {
                let cpu = then.get(&p.pid).map_or(0.0, |t| ((p.ticks - t) / TICKS / span * 100.0).max(0.0));
                (p.pid, p.name.clone(), cpu.min(100.0 * cores), p.rss)
            })
            .collect();
        if !grouped {
            let mut rows = rows;
            rows.sort_by(|a, b| b.2.total_cmp(&a.2).then(b.3.total_cmp(&a.3)));
            let list: Vec<Value> = rows.iter().take(60).map(|(pid, name, cpu, rss)| json!({ "pid": pid, "name": name, "cpu": cpu, "rss": rss })).collect();
            return json!({ "status": "ok", "list": list });
        }
        let mut groups: HashMap<&str, (u64, f64, f64)> = HashMap::new();
        for (_, name, cpu, rss) in &rows {
            let g = groups.entry(name.as_str()).or_default();
            g.0 += 1;
            g.1 += cpu;
            g.2 += rss;
        }
        let mut list: Vec<(&str, (u64, f64, f64))> = groups.into_iter().collect();
        list.sort_by(|a, b| b.1.1.total_cmp(&a.1.1).then(b.1.2.total_cmp(&a.1.2)));
        let list: Vec<Value> = list.iter().take(40).map(|(n, (c, cpu, rss))| json!({ "name": n, "count": c, "cpu": cpu, "rss": rss })).collect();
        json!({ "status": "ok", "list": list })
    }

    pub fn temps() -> Value {
        let mut sensors: Vec<Value> = vec![];
        if let Ok(dirs) = fs::read_dir("/sys/class/hwmon") {
            for hw in dirs.flatten() {
                let base = hw.path();
                let chip = text(&base.join("name").to_string_lossy()).map(|s| s.trim().to_string()).unwrap_or_default();
                for n in 1..=12 {
                    let Some(t) = number(&base.join(format!("temp{n}_input")).to_string_lossy()) else { continue };
                    let label = text(&base.join(format!("temp{n}_label")).to_string_lossy()).map(|s| s.trim().to_string()).unwrap_or_else(|| format!("sensor {n}"));
                    // Zero and absurd values are sensors with nothing attached.
                    if t > 1000.0 && t < 150_000.0 {
                        sensors.push(json!({ "name": format!("{chip} {label}").trim(), "celsius": t / 1000.0 }));
                    }
                }
            }
        }
        if sensors.is_empty() {
            if let Ok(zones) = fs::read_dir("/sys/class/thermal") {
                for z in zones.flatten().filter(|z| z.file_name().to_string_lossy().starts_with("thermal_zone")) {
                    if let Some(t) = number(&z.path().join("temp").to_string_lossy()) {
                        let kind = text(&z.path().join("type").to_string_lossy()).map(|s| s.trim().to_string()).unwrap_or_default();
                        sensors.push(json!({ "name": kind, "celsius": t / 1000.0 }));
                    }
                }
            }
        }
        if sensors.is_empty() {
            return unavailable("no temperature sensors are exposed on this system");
        }
        sensors.truncate(24);
        json!({ "status": "ok", "sensors": sensors })
    }

    pub fn services() -> Value {
        let Some(out) = run("systemctl", &["--failed", "--no-legend", "--plain", "--no-pager"], 4) else {
            return unavailable("systemctl is not available");
        };
        let failed: Vec<Value> = out
            .lines()
            .filter_map(|l| {
                let mut f = l.split_whitespace();
                let name = f.next()?;
                let description = f.skip(3).collect::<Vec<_>>().join(" ");
                Some(json!({ "name": name, "description": description }))
            })
            .take(40)
            .collect();
        json!({ "status": "ok", "failed": failed })
    }

    pub fn info() -> Value {
        let os = text("/etc/os-release").and_then(|r| r.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string())));
        let up = text("/proc/uptime").and_then(|u| u.split_whitespace().next()?.parse::<f64>().ok());
        let cpu = text("/proc/cpuinfo").and_then(|c| c.lines().find(|l| l.starts_with("model name")).and_then(|l| l.split(':').nth(1)).map(|s| s.trim().to_string()));
        json!({
            "status": "ok",
            "os": os,
            "kernel": text("/proc/sys/kernel/osrelease").map(|s| s.trim().to_string()),
            "host": text("/proc/sys/kernel/hostname").map(|s| s.trim().to_string()),
            "uptime_s": up.map(f64::round),
            "cpu": cpu,
            "threads": std::thread::available_parallelism().ok().map(|n| n.get()),
        })
    }
}

#[cfg(not(target_os = "linux"))]
mod os {
    use super::*;

    const WHY: &str = "this reading is only available on Linux so far";
    pub fn cpu() -> Value { unavailable(WHY) }
    pub fn memory() -> Value { unavailable(WHY) }
    pub fn gpu() -> Value { unavailable(WHY) }
    pub fn disk() -> Value { unavailable(WHY) }
    pub fn battery() -> Value { unavailable(WHY) }
    pub fn network() -> Value { unavailable(WHY) }
    pub fn processes(_grouped: bool) -> Value { unavailable(WHY) }
    pub fn temps() -> Value { unavailable(WHY) }
    pub fn services() -> Value { unavailable(WHY) }
    pub fn info() -> Value {
        json!({ "status": "ok", "os": std::env::consts::OS, "threads": std::thread::available_parallelism().ok().map(|n| n.get()) })
    }
}
