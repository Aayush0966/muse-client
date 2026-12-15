// Made-up numbers for the playground. Everything here is labelled
// "simulated" where it is shown, and the loader refuses `sim:` anywhere else.
import type { Host } from "../core/types";

let t = 0;
const wave = (base: number, spread: number, phase = 0) => Math.max(0, Math.min(100, base + Math.sin((t + phase) / 3) * spread + Math.random() * 4));

export function simulate(name: string, _kinds: string[], _host: Host): unknown {
  t++;
  if (name === "system") {
    const used = 9_400_000_000 + Math.round(Math.sin(t / 5) * 600_000_000);
    return {
      cpu: { status: "ok", percent: wave(35, 25), cores: Array.from({ length: 8 }, (_, i) => wave(30, 30, i * 2)), load: [1.2, 0.9, 0.7], model: "Simulated CPU", threads: 8 },
      memory: { status: "ok", total: 16_000_000_000, used, available: 16_000_000_000 - used, swap_total: 4_000_000_000, swap_used: 200_000_000 },
      gpu: { status: "unavailable", reason: "simulated: no GPU" },
      disk: { status: "ok", mounts: [{ mount: "/", fs: "ext4", total: 512e9, used: 301e9 }, { mount: "/home", fs: "ext4", total: 1e12, used: 640e9 }] },
      battery: { status: "ok", percent: 72, state: "Discharging", watts: 11.4, minutes: 214 },
      network: { status: "ok", interfaces: [{ name: "wlan0", rx_per_s: Math.round(wave(30, 20) * 40_000), tx_per_s: Math.round(wave(10, 8, 2) * 20_000) }] },
      processes: { status: "ok", list: [{ pid: 1201, name: "firefox", cpu: wave(22, 10), rss: 1_900_000_000 }, { pid: 880, name: "code", cpu: wave(9, 6, 1), rss: 1_100_000_000 }, { pid: 411, name: "Xorg", cpu: wave(4, 3, 2), rss: 240_000_000 }] },
      apps: { status: "ok", list: [{ name: "firefox", count: 14, cpu: wave(30, 12), rss: 3_400_000_000 }, { name: "code", count: 9, cpu: wave(12, 6), rss: 1_900_000_000 }] },
      temps: { status: "ok", sensors: [{ name: "CPU package", celsius: wave(52, 12) }, { name: "NVMe", celsius: 41 }] },
      services: { status: "ok", failed: [] },
      info: { status: "ok", os: "Simulated Linux", kernel: "6.x", host: "playground", uptime_s: 93_784, cpu: "Simulated CPU", threads: 8 },
    };
  }
  if (name === "sales") return [["Jan", 12], ["Feb", 18], ["Mar", 9], ["Apr", 24], ["May", 21]];
  return null;
}
