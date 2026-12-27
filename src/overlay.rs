use crate::config::OverlayConfig;
use base64::Engine;
use parking_lot::Mutex;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

const RING_SIZE: usize = 2048; // power of two (~2s buffer at 1000Hz)
const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

#[derive(Debug, Clone)]
pub struct OverlaySource {
    pub width_mm: f32,
    pub height_mm: f32,
    pub mapped: bool,
}

struct ServerHandle {
    port: u16,
    stop: Arc<AtomicBool>,
    accept_thread: Option<thread::JoinHandle<()>>,
    broadcast_thread: Option<thread::JoinHandle<()>>,
}

/// Lock-free 1000Hz-safe hub for the built-in OBS Tablet Overlay.
/// Adds ~1 ns when idle (no OBS connected) and ~5 ns when streaming.
pub struct OverlayHub {
    ring: Box<[AtomicU64; RING_SIZE]>,
    head: AtomicUsize,
    client_count: AtomicUsize,
    server: Mutex<Option<ServerHandle>>,
    config: Mutex<OverlayConfig>,
    source: Mutex<OverlaySource>,
    clients: Mutex<Vec<TcpStream>>,
}

impl OverlayHub {
    pub fn new(initial_cfg: OverlayConfig) -> Arc<Self> {
        let mut v = Vec::with_capacity(RING_SIZE);
        for _ in 0..RING_SIZE {
            v.push(AtomicU64::new(0));
        }
        let ring: Box<[AtomicU64; RING_SIZE]> = v
            .into_boxed_slice()
            .try_into()
            .unwrap_or_else(|_| unreachable!());
        Arc::new(Self {
            ring,
            head: AtomicUsize::new(0),
            client_count: AtomicUsize::new(0),
            server: Mutex::new(None),
            config: Mutex::new(initial_cfg),
            source: Mutex::new(OverlaySource {
                width_mm: 152.0,
                height_mm: 95.0,
                mapped: false,
            }),
            clients: Mutex::new(Vec::new()),
        })
    }

    #[inline(always)]
    pub fn has_clients(&self) -> bool {
        self.client_count.load(Ordering::Relaxed) > 0
    }

    /// Hot-path push from the 1000Hz HID thread (single atomic store, zero locks, zero allocs).
    #[inline(always)]
    pub fn push_sample(&self, nx: f32, ny: f32, pressure: f32) {
        let px = pack_u16(nx) as u64;
        let py = pack_u16(ny) as u64;
        let pp = pack_u16(pressure) as u64;
        let packed = px | (py << 16) | (pp << 32);
        let h = self.head.load(Ordering::Relaxed);
        self.ring[h & (RING_SIZE - 1)].store(packed, Ordering::Relaxed);
        self.head.store(h.wrapping_add(1), Ordering::Release);
    }

    pub fn update_config(self: &Arc<Self>, cfg: OverlayConfig, src: OverlaySource) {
        let want_run = cfg.installed && cfg.enabled;
        let want_port = cfg.port.clamp(1024, 65535);
        *self.config.lock() = cfg;
        *self.source.lock() = src;

        let mut server = self.server.lock();
        if want_run {
            let need_restart = match server.as_ref() {
                Some(h) => h.port != want_port,
                None => true,
            };
            if need_restart {
                self.stop_server_locked(&mut server);
                *server = self.start_server_locked(want_port);
            }
        } else if server.is_some() {
            self.stop_server_locked(&mut server);
        }
    }

    fn stop_server_locked(&self, server: &mut Option<ServerHandle>) {
        let Some(mut handle) = server.take() else {
            return;
        };
        handle.stop.store(true, Ordering::Release);
        if handle.port > 0 {
            let _ = TcpStream::connect(("127.0.0.1", handle.port));
        }
        {
            let mut cl = self.clients.lock();
            cl.clear();
            self.client_count.store(0, Ordering::Release);
        }
        if let Some(t) = handle.accept_thread.take() {
            let _ = t.join();
        }
        if let Some(t) = handle.broadcast_thread.take() {
            let _ = t.join();
        }
    }

    fn start_server_locked(self: &Arc<Self>, port: u16) -> Option<ServerHandle> {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", port)) else {
            return None;
        };
        let _ = listener.set_nonblocking(false);
        let stop = Arc::new(AtomicBool::new(false));

        let hub_acc = Arc::clone(self);
        let stop_acc = Arc::clone(&stop);
        let accept_thread = thread::Builder::new()
            .name("overlay-http".into())
            .spawn(move || {
                for stream in listener.incoming().flatten() {
                    if stop_acc.load(Ordering::Acquire) {
                        break;
                    }
                    let hub_req = Arc::clone(&hub_acc);
                    thread::spawn(move || handle_connection(hub_req, stream));
                }
            })
            .ok();

        let hub_bc = Arc::clone(self);
        let stop_bc = Arc::clone(&stop);
        let broadcast_thread = thread::Builder::new()
            .name("overlay-ws".into())
            .spawn(move || broadcast_loop(hub_bc, stop_bc))
            .ok();

        Some(ServerHandle {
            port,
            stop,
            accept_thread,
            broadcast_thread,
        })
    }

    fn config_json(&self) -> String {
        let cfg = self.config.lock().clone();
        let src = self.source.lock().clone();
        let bg = format!("{}{:02x}", normalize_hex6(&cfg.bg_color, "#4d4d4d"), cfg.bg_opacity);
        let border = format!(
            "{}{:02x}",
            normalize_hex6(&cfg.border_color, "#ffffff"),
            cfg.border_opacity
        );
        let style = if cfg.trail_smooth { "smooth" } else { "raw" };
        let corners = if cfg.corners_rounded { "rounded" } else { "sharp" };
        format!(
            "{{\"cursor\":\"{}\",\"trail\":\"{}\",\"background\":\"{}\",\"border\":\"{}\",\"borderWidth\":{:.2},\"trailLength\":{},\"trailStyle\":\"{}\",\"trailWidth\":{:.2},\"corners\":\"{}\",\"width\":{:.3},\"height\":{:.3},\"mapped\":{},\"showPressure\":{}}}",
            normalize_hex6(&cfg.cursor_color, "#ffffff"),
            normalize_hex6(&cfg.trail_color, "#ffffff"),
            bg,
            border,
            cfg.border_width.clamp(0.0, 8.0),
            cfg.trail_length_ms.min(2000),
            style,
            cfg.trail_width.clamp(1.0, 12.0),
            corners,
            src.width_mm.max(1.0),
            src.height_mm.max(1.0),
            src.mapped,
            cfg.show_pressure
        )
    }
}

#[inline(always)]
fn pack_u16(v: f32) -> u16 {
    if v.is_nan() || v <= 0.0 {
        0
    } else if v >= 1.0 {
        u16::MAX
    } else {
        (v * 65535.0 + 0.5) as u16
    }
}

fn normalize_hex6(s: &str, fallback: &str) -> String {
    let t = s.trim();
    if t.len() == 7 && t.starts_with('#') && t[1..].bytes().all(|b| b.is_ascii_hexdigit()) {
        t.to_string()
    } else {
        fallback.to_string()
    }
}

fn handle_connection(hub: Arc<OverlayHub>, mut stream: TcpStream) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut req_buf = [0u8; 2048];
    let Ok(n) = stream.read(&mut req_buf) else {
        return;
    };
    if n == 0 {
        return;
    }
    let req = String::from_utf8_lossy(&req_buf[..n]);
    let first_line = req.lines().next().unwrap_or("");
    let path = first_line.split_whitespace().nth(1).unwrap_or("/");
    let clean_path = path.split('?').next().unwrap_or("/");

    // WebSocket upgrade on /live
    if clean_path == "/live" {
        let mut ws_key: Option<String> = None;
        for line in req.lines() {
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("Sec-WebSocket-Key") {
                    ws_key = Some(v.trim().to_string());
                    break;
                }
            }
        }
        if let Some(key) = ws_key {
            let accept = ws_accept_key(&key);
            let resp = format!(
                "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
                accept
            );
            if stream.write_all(resp.as_bytes()).is_ok() {
                let _ = stream.set_nodelay(true);
                let _ = stream.set_write_timeout(Some(Duration::from_millis(50)));
                let mut cl = hub.clients.lock();
                cl.push(stream);
                hub.client_count.store(cl.len(), Ordering::Release);
            }
        }
        return;
    }

    let (status, content_type, body): (&str, &str, Vec<u8>) = match clean_path {
        "/" => ("200 OK", "text/html; charset=utf-8", OBS_OVERLAY_HTML.as_bytes().to_vec()),
        "/config" => ("200 OK", "application/json", hub.config_json().into_bytes()),
        _ => ("404 Not Found", "text/plain", b"Not Found".to_vec()),
    };
    let header = format!(
        "HTTP/1.1 {}\r\nContent-Type: {}\r\nCache-Control: no-store\r\nAccess-Control-Allow-Origin: *\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        status,
        content_type,
        body.len()
    );
    let _ = stream.write_all(header.as_bytes());
    let _ = stream.write_all(&body);
}

fn broadcast_loop(hub: Arc<OverlayHub>, stop: Arc<AtomicBool>) {
    let mut tail = hub.head.load(Ordering::Acquire);
    let mut payload = String::with_capacity(4096);
    let mut frame = Vec::with_capacity(4120);

    while !stop.load(Ordering::Acquire) {
        if !hub.has_clients() {
            thread::sleep(Duration::from_millis(200));
            tail = hub.head.load(Ordering::Acquire);
            continue;
        }

        thread::sleep(Duration::from_millis(4));

        let head = hub.head.load(Ordering::Acquire);
        if head == tail {
            continue;
        }
        let diff = head.wrapping_sub(tail);
        if diff > RING_SIZE {
            tail = head.wrapping_sub(RING_SIZE);
        }

        payload.clear();
        while tail != head {
            let s = hub.ring[tail & (RING_SIZE - 1)].load(Ordering::Relaxed);
            if !payload.is_empty() {
                payload.push(';');
            }
            use std::fmt::Write as _;
            let _ = write!(
                payload,
                "{},{},{}",
                (s & 0xFFFF) as u16,
                ((s >> 16) & 0xFFFF) as u16,
                ((s >> 32) & 0xFFFF) as u16
            );
            tail = tail.wrapping_add(1);
        }
        if payload.is_empty() {
            continue;
        }

        build_ws_text_frame(payload.as_bytes(), &mut frame);
        let mut cl = hub.clients.lock();
        cl.retain_mut(|s| s.write_all(&frame).is_ok());
        hub.client_count.store(cl.len(), Ordering::Release);
    }
}

fn build_ws_text_frame(data: &[u8], out: &mut Vec<u8>) {
    out.clear();
    out.push(0x81); // FIN + text frame
    let len = data.len();
    if len < 126 {
        out.push(len as u8);
    } else if len <= u16::MAX as usize {
        out.push(126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    out.extend_from_slice(data);
}

fn ws_accept_key(key: &str) -> String {
    let mut input = Vec::with_capacity(key.len() + WS_GUID.len());
    input.extend_from_slice(key.as_bytes());
    input.extend_from_slice(WS_GUID.as_bytes());
    let digest = sha1(&input);
    base64::engine::general_purpose::STANDARD.encode(digest)
}

/// Minimal RFC 3174 SHA-1 used only for the WebSocket Sec-WebSocket-Accept handshake.
fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h0: u32 = 0x67452301;
    let mut h1: u32 = 0xEFCDAB89;
    let mut h2: u32 = 0x98BADCFE;
    let mut h3: u32 = 0x10325476;
    let mut h4: u32 = 0xC3D2E1F0;

    let bit_len = (data.len() as u64) * 8;
    let mut msg = data.to_vec();
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in msg.chunks_exact(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                chunk[i * 4],
                chunk[i * 4 + 1],
                chunk[i * 4 + 2],
                chunk[i * 4 + 3],
            ]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h0, h1, h2, h3, h4);
        for (i, &wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A827999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9EBA1u32),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1BBCDCu32),
                _ => (b ^ c ^ d, 0xCA62C1D6u32),
            };
            let temp = a
                .rotate_left(5)
                .wrapping_add(f)
                .wrapping_add(e)
                .wrapping_add(k)
                .wrapping_add(wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = temp;
        }
        h0 = h0.wrapping_add(a);
        h1 = h1.wrapping_add(b);
        h2 = h2.wrapping_add(c);
        h3 = h3.wrapping_add(d);
        h4 = h4.wrapping_add(e);
    }

    let mut out = [0u8; 20];
    out[0..4].copy_from_slice(&h0.to_be_bytes());
    out[4..8].copy_from_slice(&h1.to_be_bytes());
    out[8..12].copy_from_slice(&h2.to_be_bytes());
    out[12..16].copy_from_slice(&h3.to_be_bytes());
    out[16..20].copy_from_slice(&h4.to_be_bytes());
    out
}

/// Transparent OBS Browser Source canvas page (configured directly inside the tablet driver app).
const OBS_OVERLAY_HTML: &str = r#"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<title>Tablet Overlay</title>
<style>
html, body { margin: 0; width: 100%; height: 100%; background: transparent; overflow: hidden; }
canvas { display: block; width: 100%; height: 100%; }
</style>
</head>
<body>
<canvas id="c"></canvas>
<script>
const c = document.getElementById('c');
const ctx = c.getContext('2d');
let cfg = { cursor:'#ffffff', trail:'#ffffff', background:'#000000cc', border:'#ffffffff', borderWidth:1.5, trailLength:200, trailStyle:'raw', trailWidth:2, corners:'sharp', width:55, height:31, showPressure:false };
let pts = [];
let last = null;
let retry = 500;

function resize() {
  const dpr = window.devicePixelRatio || 1;
  c.width = Math.max(1, Math.round(innerWidth * dpr));
  c.height = Math.max(1, Math.round(innerHeight * dpr));
}
addEventListener('resize', resize);
resize();

function pull() {
  fetch('/config').then(r => r.json()).then(d => { cfg = d; }).catch(() => {});
}
pull();
setInterval(pull, 1000);

function connect() {
  const ws = new WebSocket((location.protocol === 'https:' ? 'wss://' : 'ws://') + location.host + '/live');
  ws.onopen = () => { retry = 500; };
  ws.onmessage = e => {
    const now = performance.now();
    const parts = e.data.split(';');
    for (let i = 0; i < parts.length; i++) {
      const a = parts[i].split(',');
      if (a.length < 3) continue;
      const p = [+a[0] / 65535, +a[1] / 65535, +a[2] / 65535, now];
      pts.push(p);
      last = p;
    }
    if (pts.length > 2048) pts.splice(0, pts.length - 2048);
  };
  ws.onclose = () => { setTimeout(connect, retry); retry = Math.min(4000, retry * 1.5); };
}
connect();

function rrect(x, y, w, h, r) {
  ctx.beginPath();
  if (r <= 0.5) { ctx.rect(x, y, w, h); return; }
  r = Math.min(r, w * 0.5, h * 0.5);
  ctx.moveTo(x + r, y);
  ctx.arcTo(x + w, y, x + w, y + h, r);
  ctx.arcTo(x + w, y + h, x, y + h, r);
  ctx.arcTo(x, y + h, x, y, r);
  ctx.arcTo(x, y, x + w, y, r);
  ctx.closePath();
}

function draw() {
  const dpr = window.devicePixelRatio || 1;
  const W = c.width, H = c.height;
  ctx.clearRect(0, 0, W, H);

  const bw = (cfg.borderWidth || 0) * dpr;
  const pad = bw * 0.5 + 1;
  const rad = cfg.corners === 'rounded' ? Math.min(W, H) * 0.06 : 0;

  rrect(pad, pad, W - pad * 2, H - pad * 2, rad);
  ctx.fillStyle = cfg.background;
  ctx.fill();
  if (bw > 0.05) {
    ctx.lineWidth = bw;
    ctx.strokeStyle = cfg.border;
    ctx.stroke();
  }

  const now = performance.now();
  const maxAge = cfg.trailLength || 0;
  if (maxAge > 0 && pts.length > 1) {
    while (pts.length > 0 && now - pts[0][3] > maxAge) pts.shift();
    ctx.lineCap = 'round';
    ctx.lineJoin = 'round';
    for (let i = 1; i < pts.length; i++) {
      const a = pts[i - 1], b = pts[i];
      const age = (now - b[3]) / maxAge;
      const alpha = Math.max(0, 1 - age);
      if (alpha <= 0.01) continue;
      ctx.globalAlpha = alpha;
      ctx.strokeStyle = cfg.trail;
      const pressBoost = cfg.showPressure ? (1 + b[2] * 1.6) : 1;
      ctx.lineWidth = Math.max(1, (cfg.trailWidth || 2) * dpr * pressBoost);
      ctx.beginPath();
      const x0 = pad + a[0] * (W - pad * 2), y0 = pad + a[1] * (H - pad * 2);
      const x1 = pad + b[0] * (W - pad * 2), y1 = pad + b[1] * (H - pad * 2);
      if (cfg.trailStyle === 'smooth' && i + 1 < pts.length) {
        const n = pts[i + 1];
        const x2 = pad + n[0] * (W - pad * 2), y2 = pad + n[1] * (H - pad * 2);
        ctx.moveTo(x0, y0);
        ctx.quadraticCurveTo(x1, y1, (x1 + x2) * 0.5, (y1 + y2) * 0.5);
      } else {
        ctx.moveTo(x0, y0);
        ctx.lineTo(x1, y1);
      }
      ctx.stroke();
    }
    ctx.globalAlpha = 1;
  }

  if (last && now - last[3] < 1500) {
    const cx = pad + last[0] * (W - pad * 2);
    const cy = pad + last[1] * (H - pad * 2);
    const r = Math.max(3, 4.2 * dpr);
    ctx.fillStyle = cfg.cursor;
    ctx.beginPath();
    ctx.arc(cx, cy, r, 0, Math.PI * 2);
    ctx.fill();
    if (cfg.showPressure && last[2] > 0.02) {
      ctx.strokeStyle = cfg.cursor;
      ctx.lineWidth = 1.5 * dpr;
      ctx.beginPath();
      ctx.arc(cx, cy, r + last[2] * 10 * dpr, 0, Math.PI * 2);
      ctx.stroke();
    }
  }
  requestAnimationFrame(draw);
}
requestAnimationFrame(draw);
</script>
</body>
</html>
"#;
