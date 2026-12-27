use std::env;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::process::exit;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use qrcode::QrCode;

mod ui;

const QUIET: usize = 4;

fn esc(s: &str) -> String {
    let mut o = String::new();
    for c in s.chars() {
        match c {
            ',' => o.push_str("\\,"),
            ':' => o.push_str("\\:"),
            ';' => o.push_str("\\;"),
            '"' => o.push_str("\\\""),
            '\\' => o.push_str("\\\\"),
            _ => o.push(c),
        }
    }
    o
}

fn wifi_payload(ssid: &str, pass: Option<&str>, sec: &str) -> String {
    let mut s = format!("WIFI:T:{};S:{};", sec, esc(ssid));
    if let Some(p) = pass {
        s.push_str(&format!("P:{};", esc(p)));
    }
    s.push_str(";;");
    s
}

fn build_matrix(data: &str) -> Vec<bool> {
    let code = match QrCode::new(data.as_bytes()) {
        Ok(c) => c,
        Err(_) => {
            eprintln!("данные слишком длинные для QR (макс ~2900 байт для цифр/алфавита, ~1700 для UTF-8)");
            std::process::exit(3);
        }
    };
    let colors = code.to_colors();
    let size = code.width();
    let mut m = vec![false; size * size];
    for (i, c) in colors.iter().enumerate() {
        m[i] = matches!(c, qrcode::Color::Dark);
    }
    let _ = size;
    m
}

fn draw_png(m: &[bool], size: usize, path: &str) -> Result<(), String> {
    let scale = 8u32;
    let total = (size + QUIET * 2) as u32 * scale;
    let img = image::ImageBuffer::from_fn(total, total, |x, y| {
            let mx = (x / scale) as usize - QUIET;
            let my = (y / scale) as usize - QUIET;
            let dark = mx >= 0
                && my >= 0
                && mx < size
                && my < size
                && m[my * size + mx];
            if dark {
                image::Rgb([0u8, 0, 0])
            } else {
                image::Rgb([255u8, 255, 255])
            }
        });
    img.save(path).map_err(|e| e.to_string())
}

#[repr(C)]
struct fb_bitfield {
    offset: u32,
    length: u32,
    flags: u32,
}

#[repr(C)]
struct fb_var_screeninfo {
    xres: u32,
    yres: u32,
    xres_virtual: u32,
    yres_virtual: u32,
    xoffset: u32,
    yoffset: u32,
    bits_per_pixel: u32,
    grayscale: u32,
    red: fb_bitfield,
    green: fb_bitfield,
    blue: fb_bitfield,
    transp: fb_bitfield,
    nonstd: u32,
    activate: u32,
    height: u32,
    width: u32,
    velocity: [u32; 2],
    vmode: u32,
    red_size: u32,
    red_shift: u32,
    green_size: u32,
    green_shift: u32,
    blue_size: u32,
    blue_shift: u32,
    transp_size: u32,
    transp_shift: u32,
    pad: u32,
}

#[repr(C)]
struct fb_fix_screeninfo {
    id: [u8; 16],
    smem_start: u32,
    smem_len: u32,
    typ: u32,
    type_aux: u32,
    visual: u32,
    xpanstep: u32,
    ypanstep: u32,
    ywrapstep: u32,
    line_length: u32,
    mmio_start: u32,
    mmio_len: u32,
    accel: u32,
    capabilities: u32,
}

const FBIOGET_FSCREENINFO: libc::c_ulong = 0x4602;
const FBIOGET_VSCREENINFO: libc::c_ulong = 0x4600;

struct Fb {
    map: *mut u8,
    len: usize,
    stride: usize,
    bpp: u32,
    width: usize,
    height: usize,
    r_off: u32,
    r_len: u32,
    g_off: u32,
    g_len: u32,
    b_off: u32,
    b_len: u32,
}

impl Fb {
    fn open() -> Option<Fb> {
        let f = fs::OpenOptions::new().read(true).write(true).open("/dev/fb0").ok()?;
        let fd = f.as_raw_fd();
        let read = |p: &str| fs::read_to_string(format!("/sys/class/graphics/fb0{}", p)).ok();
        let parse2 = |s: String| -> Option<(usize, usize)> {
            let sep = if s.contains(',') { ',' } else { 'x' };
            let mut it = s.trim().split(sep);
            let w = it.next()?.trim().parse().ok()?;
            let h = it.next()?.trim().parse().ok()?;
            Some((w, h))
        };
        let (width, height) = parse2(read("/virtual_size")?)?;
        let bpp: u32 = read("/bits_per_pixel")?.trim().parse().ok()?;
        let stride: usize = read("/stride")
            .and_then(|s| s.trim().parse().ok())
            .filter(|s| *s > 0)
            .unwrap_or(width * (bpp / 8) as usize);
        let len = stride * height;
        let map = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ | libc::PROT_WRITE, libc::MAP_SHARED, fd, 0) } as *mut u8;
        if map == libc::MAP_FAILED as *mut u8 {
            return None;
        }
        let fix: fb_fix_screeninfo = unsafe { std::mem::zeroed() };
        let _ = fix;
        Some(Fb {
            map,
            len,
            stride,
            bpp,
            width,
            height,
            r_off: 16,
            r_len: 8,
            g_off: 8,
            g_len: 8,
            b_off: 0,
            b_len: 8,
        })
    }

    #[inline]
    fn pack(&self, r: u8, g: u8, b: u8) -> u32 {
        let r = ((r as u32) >> (8 - self.r_len)) << self.r_off;
        let g = ((g as u32) >> (8 - self.g_len)) << self.g_off;
        let b = ((b as u32) >> (8 - self.b_len)) << self.b_off;
        r | g | b
    }

    fn set_rgb(&mut self, x: usize, y: usize, r: u8, g: u8, b: u8) {
        if x >= self.width || y >= self.height {
            return;
        }
        let off = y * self.stride + x * (self.bpp / 8) as usize;
        if off + (self.bpp / 8) as usize > self.len {
            return;
        }
        unsafe {
            let p = self.map.add(off);
            if self.bpp == 16 {
                std::ptr::write_unaligned(p as *mut u16, self.pack(r, g, b) as u16);
            } else if self.bpp == 32 {
                std::ptr::write_unaligned(p as *mut u32, self.pack(r, g, b) | 0xFF000000);
            }
        }
    }

    fn get_rgb(&self, x: usize, y: usize) -> (u8, u8, u8) {
        let off = y * self.stride + x * (self.bpp / 8) as usize;
        let v = unsafe { std::ptr::read_unaligned(self.map.add(off) as *const u32) };
        let unpack = |off: u32, len: u32| -> u8 {
            let mask = if len >= 32 { u32::MAX } else { (1u32 << len) - 1 };
            let channel = (v >> off) & mask;
            if len >= 8 {
                channel as u8
            } else {
                (channel << (8 - len)) as u8
            }
        };
        (
            unpack(self.r_off, self.r_len),
            unpack(self.g_off, self.g_len),
            unpack(self.b_off, self.b_len),
        )
    }

    fn blend_rgb(&mut self, x: usize, y: usize, r: u8, g: u8, b: u8, a: u8) {
        if a == 0 {
            return;
        }
        if a == 255 {
            self.set_rgb(x, y, r, g, b);
            return;
        }
        let (dr, dg, db) = self.get_rgb(x, y);
        let a = a as u16;
        let mix = |src: u8, dst: u8| -> u8 {
            ((src as u16 * a + dst as u16 * (255 - a) + 127) / 255) as u8
        };
        self.set_rgb(x, y, mix(r, dr), mix(g, dg), mix(b, db));
    }
}

impl Drop for Fb {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.map as *mut libc::c_void, self.len);
        }
    }
}

fn fill_rect(fb: &mut Fb, x0: usize, y0: usize, x1: usize, y1: usize, r: u8, g: u8, b: u8) {
    let x0 = x0.min(fb.width);
    let y0 = y0.min(fb.height);
    let x1 = x1.min(fb.width);
    let y1 = y1.min(fb.height);
    for y in y0..y1 {
        for x in x0..x1 {
            fb.set_rgb(x, y, r, g, b);
        }
    }
}

fn draw_qr_block(fb: &mut Fb, m: &[bool], size: usize, ox: usize, oy: usize, scale: usize) {
    let qr_px = size + QUIET * 2;
    for my in 0..qr_px {
        for mx in 0..qr_px {
            let dark = mx >= QUIET
                && my >= QUIET
                && mx - QUIET < size
                && my - QUIET < size
                && m[(my - QUIET) * size + (mx - QUIET)];
            let c = if dark { 0 } else { 0xFFFFFF };
            for sy in 0..scale {
                for sx in 0..scale {
                    let x = ox + mx * scale + sx;
                    let y = oy + my * scale + sy;
                    if x < fb.width && y < fb.height {
                        fb.set_rgb(x, y, (c >> 16) as u8, (c >> 8) as u8, c as u8);
                    }
                }
            }
        }
    }
}



/// Ждём нажатия любой кнопки с любого input-устройства (muOS-Keys, джойстик и т.п.),
/// но не дольше `timeout`, затем выходим, чтобы меню перерисовало экран.
fn wait_for_key(timeout: Duration) {
    let mut fds: Vec<(std::fs::File, std::os::unix::io::RawFd)> = Vec::new();
    if let Ok(rd) = std::fs::read_dir("/dev/input") {
        for e in rd.flatten() {
            let path = e.path();
            let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
            if name.starts_with("event") {
                if let Ok(f) = std::fs::File::open(path) {
                    let fd = f.as_raw_fd();
                    fds.push((f, fd));
                }
            }
        }
    }
    if fds.is_empty() {
        std::thread::sleep(timeout);
        return;
    }
    let mut buf = [0u8; 128];
    // struct input_event (64-bit): tv_sec/tv_usec 16 bytes, type @16, code @18, value @20, size 24
    const EV_SIZE: usize = 24;
    let started = std::time::Instant::now();
    loop {
        let remaining = timeout.checked_sub(started.elapsed());
        let remaining = match remaining {
            Some(r) if r > Duration::ZERO => r,
            _ => return,
        };
        let ms = remaining.as_millis().clamp(1, 1000) as i32;
        let mut pfds: Vec<libc::pollfd> = fds
            .iter()
            .map(|(_, fd)| libc::pollfd {
                fd: *fd,
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        let n = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as _, ms) };
        if n > 0 {
            for (i, (_, fd)) in fds.iter().enumerate() {
                if pfds[i].revents & libc::POLLIN == 0 {
                    continue;
                }
                let r = unsafe { libc::read(*fd, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) } as usize;
                if r == 0 {
                    continue;
                }
                let mut k = 0usize;
                while k + EV_SIZE <= r {
                    let type_ = u16::from_le_bytes([buf[k + 16], buf[k + 17]]);
                    let value = i32::from_le_bytes([buf[k + 20], buf[k + 21], buf[k + 22], buf[k + 23]]);
                    if type_ == 1 && value != 0 {
                        return; // EV_KEY press
                    }
                    k += EV_SIZE;
                }
            }
        }
        if started.elapsed() >= timeout {
            return;
        }
    }
}

fn get_wlan_ip() -> String {
    let first = |args: &[&str]| -> Option<String> {
        let out = std::process::Command::new("ip").args(args).output().ok()?;
        if !out.status.success() {
            return None;
        }
        let s = String::from_utf8_lossy(&out.stdout);
        for line in s.lines() {
            if let Some(pos) = line.find("inet ") {
                let rest = &line[pos + 5..];
                if let Some(ip) = rest.split('/').next() {
                    if !ip.is_empty() && ip != "127.0.0.1" {
                        return Some(ip.to_string());
                    }
                }
            }
        }
        None
    };
    if let Some(ip) = first(&["-4", "-o", "addr", "show", "wlan0"]) {
        return ip;
    }
    first(&["-4", "-o", "addr", "show"]).unwrap_or_else(|| "0.0.0.0".to_string())
}

fn random_token() -> String {
    let mut buf = [0u8; 16];
    let mut f = match fs::File::open("/dev/urandom") {
        Ok(f) => f,
        Err(_) => {
            eprintln!("/dev/urandom");
            exit(1);
        }
    };
    if f.read_exact(&mut buf).is_err() {
        eprintln!("/dev/urandom read");
        exit(1);
    }
    let mut s = String::with_capacity(32);
    for b in buf {
        s.push_str(&format!("{:02x}", b));
    }
    s
}

fn find_subsequence(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() {
        return Some(0);
    }
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn respond(stream: &mut TcpStream, code: u16, body: &str) {
    let reason = match code {
        200 => "OK",
        400 => "Bad Request",
        401 => "Unauthorized",
        500 => "Internal Server Error",
        _ => "OK",
    };
    let resp = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        code,
        reason,
        body.len(),
        body
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.flush();
}

fn append_authorized_key(pubkey: &str) -> Result<(), String> {
    let dir = "/root/.ssh";
    let path = "/root/.ssh/authorized_keys";
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let _ = fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700));
    let mut content = fs::read_to_string(path).unwrap_or_default();
    if !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str(pubkey);
    if !content.ends_with('\n') {
        content.push('\n');
    }
    fs::write(path, content).map_err(|e| e.to_string())?;
    let _ = fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    Ok(())
}

fn run_server(
    listener: TcpListener,
    token: String,
    paired: Arc<AtomicBool>,
    status: Arc<Mutex<String>>,
) {
    loop {
        let Ok((mut stream, _)) = listener.accept() else { continue; };
        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(10)));
        let mut buf = Vec::new();
        let mut chunk = [0u8; 1024];
        let mut header_end: Option<usize> = None;
        let mut content_length = 0usize;
        let mut complete = false;
        loop {
            let n = match stream.read(&mut chunk) {
                Ok(n) => n,
                Err(_) => break,
            };
            if n == 0 {
                break;
            }
            buf.extend_from_slice(&chunk[..n]);
            if header_end.is_none() {
                if let Some(pos) = find_subsequence(&buf, b"\r\n\r\n") {
                    header_end = Some(pos + 4);
                    let headers = String::from_utf8_lossy(&buf[..pos]);
                    for line in headers.lines() {
                        if let Some((k, v)) = line.split_once(':') {
                            if k.trim().eq_ignore_ascii_case("content-length") {
                                content_length = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                }
            }
            if let Some(h) = header_end {
                if buf.len() >= h + content_length {
                    complete = true;
                    break;
                }
            }
            if buf.len() > 1024 * 1024 {
                complete = true;
                break;
            }
        }
        if !complete {
            continue;
        }
        let header_end = header_end.unwrap_or(0);
        let head = String::from_utf8_lossy(&buf[..header_end.min(buf.len())]).to_string();
        let body = String::from_utf8_lossy(&buf[header_end.min(buf.len())..]).to_string();
        let mut lines = head.lines();
        let request_line = lines.next().unwrap_or("");
        let mut parts = request_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let token_ok = query
            .split('&')
            .filter_map(|kv| kv.split_once('='))
            .any(|(k, v)| k == "token" && v == token);
        let key = body.trim();
        let key_ok = method == "POST"
            && path == "/pair"
            && !key.is_empty()
            && !key.contains('\n')
            && !key.contains('\r')
            && ["ssh-rsa", "ssh-ed25519", "ecdsa-sha2-nistp256", "sk-ssh-ed25519@openssh.com"]
                .iter()
                .any(|p| key.starts_with(p));
        if token_ok && key_ok {
            if let Err(e) = append_authorized_key(key) {
                let _ = respond(&mut stream, 500, &format!("{{\"ok\":false,\"error\":\"{}\"}}", e));
                continue;
            }
            paired.store(true, Ordering::SeqCst);
            *status.lock().unwrap() = "Готово: ключ добавлен".to_string();
            let _ = respond(&mut stream, 200, "{\"ok\":true}");
            break;
        } else {
            let _ = respond(&mut stream, 401, "{\"ok\":false,\"error\":\"pairing rejected\"}");
        }
    }
}

fn pair_mode() {
    let ip = get_wlan_ip();
    let listener = match TcpListener::bind("0.0.0.0:0") {
        Ok(l) => l,
        Err(e) => {
            eprintln!("bind: {e}");
            exit(1);
        }
    };
    let port = listener.local_addr().map(|a| a.port()).unwrap_or(0);
    let token = random_token();
    let payload = format!("http://{ip}:{port}/pair?token={token}");
    let m = build_matrix(&payload);
    let size = (m.len() as f64).sqrt() as usize;
    let paired = Arc::new(AtomicBool::new(false));
    let status = Arc::new(Mutex::new("Отсканируйте код телефоном".to_string()));
    let server_status = Arc::clone(&status);
    let server_paired = Arc::clone(&paired);
    thread::spawn(move || run_server(listener, token, server_paired, server_status));
    loop {
        let st = status.lock().unwrap().clone();
        if ui::draw_ui(&m, size, "ПАРИНГ", &st).is_err() {
            eprintln!("draw failed");
            exit(1);
        }
        if paired.load(Ordering::SeqCst) {
            let st = status.lock().unwrap().clone();
            let _ = ui::draw_ui(&m, size, "ПАРИНГ", &st);
            wait_for_key(Duration::from_secs(10));
            return;
        }
        thread::sleep(Duration::from_millis(200));
    }
}

fn usage() -> ! {
    eprintln!(
        "qrshare - показать QR на экране Anbernic\n\
         usage:\n  \
         qrshare wifi <ssid> [pass] [--open]\n  \
         qrshare vpn <file>           # QR содержимого конфига (sing-box/wg/текст)\n  \
         qrshare text <string>\n  \
         qrshare pair                  # QR для паринга телефона (IP/порт/токен)\n  \
         qrshare png <data-or-file> <out.png>\n  \
         qrshare bt                  # инфо по Bluetooth (QR не несёт pairing)\n"
    );
    exit(2);
}

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.is_empty() {
        usage();
    }
    let cmd = args[0].as_str();
    let payload = match cmd {
        "wifi" => {
            let open = args.iter().any(|a| a == "--open");
            let explicit_ssid = args.get(1).filter(|s| !s.starts_with("--"));
            let explicit_pass = args.get(2).filter(|p| !p.starts_with("--"));
            let (ssid, pass) = match explicit_ssid {
                Some(s) => (s.clone(), explicit_pass.cloned()),
                None => {
                    let conf = "/etc/wpa_supplicant.conf";
                    match fs::read_to_string(conf) {
                        Ok(c) => {
                            let ssid = c
                                .lines()
                                .find_map(|l| {
                                    let l = l.trim();
                                    l.strip_prefix("ssid=")
                                        .or_else(|| l.strip_prefix("ssid=\""))
                                        .map(|s| s.trim_end_matches('"').to_string())
                                        .filter(|s| !s.is_empty())
                                })
                                .unwrap_or_default();
                            let pass = c
                                .lines()
                                .find_map(|l| {
                                    let l = l.trim();
                                    l.strip_prefix("psk=")
                                        .map(|s| s.trim().trim_matches('"').to_string())
                                        .filter(|s| !s.is_empty())
                                });
                            if ssid.is_empty() {
                                eprintln!("no ssid in {} and none given", conf);
                                exit(2);
                            }
                            (ssid, pass)
                        }
                        Err(_) => {
                            eprintln!("ssid required (no {})", conf);
                            exit(2);
                        }
                    }
                }
            };
            let sec = if open { "OPEN" } else { "WPA" };
            wifi_payload(&ssid, pass.as_deref(), sec)
        }
        "vpn" => {
            let f = args.get(1).cloned().unwrap_or_else(|| { eprintln!("file required"); exit(2) });
            match fs::read_to_string(&f) {
                Ok(s) => s,
                Err(e) => { eprintln!("read {}: {}", f, e); exit(1) }
            }
        }
        "text" => args.get(1).cloned().unwrap_or_else(|| { eprintln!("text required"); exit(2) }),
        "pair" => {
            pair_mode();
            return;
        }
        "png" => {
            let data = args.get(1).cloned().unwrap_or_default();
            let out = args.get(2).cloned().unwrap_or_else(|| { eprintln!("out required"); exit(2) });
            let data = if data.starts_with('/') { fs::read_to_string(&data).unwrap_or(data) } else { data };
            let m = build_matrix(&data);
            let size = (m.len() as f64).sqrt() as usize;
            if let Err(e) = draw_png(&m, size, &out) {
                eprintln!("png error: {}", e);
                exit(1);
            }
            println!("wrote {}", out);
            return;
        }
        "bt" => {
            println!("Bluetooth pairing не передаётся QR-кодом (нет стандартного формата).");
            println!("Оптимально: bluetoothctl pair <MAC> / OBEX-передача файла, либо Wi-Fi Direct.");
            println!("Устройство MAC: {}", fs::read_to_string("/sys/class/bluetooth/hci0 address").unwrap_or_else(|_| "n/a".into()).trim());
            return;
        }
        _ => usage(),
    };

    let m = build_matrix(&payload);
    let size = (m.len() as f64).sqrt() as usize;
    let label = match cmd {
        "wifi" => "Wi-Fi",
        "vpn" => "VPN",
        "text" => "Текст",
        _ => "QR",
    };
    let on_screen = ui::draw_ui(&m, size, &label, "Отсканируйте код телефоном").is_ok();
    if on_screen {
        println!("QR на экране ({}x{}, scale ok)", size, size);
        wait_for_key(Duration::from_secs(10));
    } else {
        eprintln!("fb error: cannot open /dev/fb0 (fallback: сохраню PNG qr.png)");
        if let Err(e2) = draw_png(&m, size, "qr.png") {
            eprintln!("png error: {}", e2);
            exit(1);
        }
        println!("saved qr.png");
    }
}