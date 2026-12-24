use crate::entities::message::StickerFormat;
use crate::shared::system::renderer::{
    draw_texture_ex, vec2, DrawTextureParams, Rect, Texture2D, WHITE,
};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::thread::{self, JoinHandle};
use std::time::Instant;

const MAX_TGS_BYTES: u64 = 1024 * 1024;
const MAX_FRAME_EDGE: u16 = 128;
const CACHE_CAPACITY: usize = 8;
const REQUEST_CAPACITY: usize = 4;
const WEBM_FPS: u32 = 12;
const TGS_FPS: u32 = 24;

fn max_duration_for(format: StickerFormat) -> u32 {
    match format {
        StickerFormat::Webm | StickerFormat::Gif | StickerFormat::Tgs => 2,
        _ => 300,
    }
}

fn max_frames_for(format: StickerFormat) -> usize {
    match format {
        StickerFormat::Webm | StickerFormat::Gif | StickerFormat::Tgs => 24,
        _ => 48,
    }
}
static TEMP_SEQUENCE: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimationStatus {
    Ready,
    Pending,
    Failed,
    Unavailable,
}

#[derive(Debug)]
struct DecodeRequest {
    file_id: i64,
    path: PathBuf,
    format: StickerFormat,
    circular: bool,
    epoch: u64,
    max_duration: u32,
    max_frames: usize,
}

#[derive(Debug)]
struct DecodedFrame {
    width: u16,
    height: u16,
    rgba: Vec<u8>,
}

#[derive(Debug)]
struct DecodeResult {
    file_id: i64,
    path: PathBuf,
    epoch: u64,
    result: Result<(Vec<DecodedFrame>, f64), String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryStatus {
    Loading,
    Ready,
    Failed,
}

#[derive(Debug)]
struct AnimationEntry {
    path: PathBuf,
    status: EntryStatus,
    frames: Vec<Texture2D>,
    frame_seconds: f64,
    started_at: Instant,
    play_position: f64,
    playing: bool,
    circular: bool,
    last_used: u64,
}

#[derive(Debug)]
pub struct AnimationCache {
    requests: Option<SyncSender<DecodeRequest>>,
    results: Option<Receiver<DecodeResult>>,
    _worker: Option<JoinHandle<()>>,
    entries: HashMap<i64, AnimationEntry>,
    in_flight: HashMap<i64, (PathBuf, u64)>,
    playback_intents: HashMap<i64, bool>,
    epoch: u64,
    clock: u64,
}

impl Default for AnimationCache {
    fn default() -> Self {
        Self::new()
    }
}

impl AnimationCache {
    pub fn new() -> Self {
        let (request_tx, request_rx) = mpsc::sync_channel::<DecodeRequest>(REQUEST_CAPACITY);
        let (result_tx, result_rx) = mpsc::sync_channel::<DecodeResult>(REQUEST_CAPACITY);
        let worker = thread::Builder::new()
            .name("sticker-animation-decode".to_owned())
            .spawn(move || {
                while let Ok(request) = request_rx.recv() {
                    let result = decode_animation(&request);
                    if result_tx
                        .send(DecodeResult {
                            file_id: request.file_id,
                            path: request.path,
                            epoch: request.epoch,
                            result,
                        })
                        .is_err()
                    {
                        break;
                    }
                }
            })
            .ok();

        Self {
            requests: worker.as_ref().map(|_| request_tx),
            results: worker.as_ref().map(|_| result_rx),
            _worker: worker,
            entries: HashMap::new(),
            in_flight: HashMap::new(),
            playback_intents: HashMap::new(),
            epoch: 0,
            clock: 0,
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.in_flight.clear();
        self.playback_intents.clear();
        self.epoch = self.epoch.wrapping_add(1);
    }

    pub fn draw(
        &mut self,
        file_id: i64,
        path: Option<&Path>,
        format: StickerFormat,
        target: Rect,
        autoplay: bool,
        circular: bool,
    ) -> AnimationStatus {
        self.collect_results();
        let Some(path) = path.filter(|path| !path.as_os_str().is_empty()) else {
            return AnimationStatus::Unavailable;
        };
        if !matches!(
            format,
            StickerFormat::Tgs | StickerFormat::Webm | StickerFormat::Gif
        ) {
            return AnimationStatus::Unavailable;
        }
        if target.w <= 0.0 || target.h <= 0.0 {
            return AnimationStatus::Unavailable;
        }

        self.clock = self.clock.wrapping_add(1);
        if self
            .entries
            .get(&file_id)
            .is_some_and(|entry| entry.path != path || entry.circular != circular)
        {
            self.entries.remove(&file_id);
            self.in_flight.remove(&file_id);
        }

        if !self.entries.contains_key(&file_id) {
            let request = DecodeRequest {
                file_id,
                path: path.to_path_buf(),
                format,
                circular,
                epoch: self.epoch,
                max_duration: max_duration_for(format),
                max_frames: max_frames_for(format),
            };
            let Some(requests) = self.requests.as_ref() else {
                return AnimationStatus::Failed;
            };
            match requests.try_send(request) {
                Ok(()) => {
                    self.in_flight
                        .insert(file_id, (path.to_path_buf(), self.epoch));
                    self.entries.insert(
                        file_id,
                        AnimationEntry {
                            path: path.to_path_buf(),
                            status: EntryStatus::Loading,
                            frames: Vec::new(),
                            frame_seconds: 1.0 / fps_for(format) as f64,
                            started_at: Instant::now(),
                            play_position: 0.0,
                            playing: self
                                .playback_intents
                                .remove(&file_id)
                                .unwrap_or(autoplay),
                            circular,
                            last_used: self.clock,
                        },
                    );
                    self.trim_entries();
                }
                Err(TrySendError::Full(_)) => return AnimationStatus::Pending,
                Err(TrySendError::Disconnected(_)) => return AnimationStatus::Failed,
            }
        }

        let Some(entry) = self.entries.get_mut(&file_id) else {
            return AnimationStatus::Pending;
        };
        entry.last_used = self.clock;
        match entry.status {
            EntryStatus::Loading => AnimationStatus::Pending,
            EntryStatus::Failed => AnimationStatus::Failed,
            EntryStatus::Ready => {
                let index = animation_frame_index(
                    animation_position(entry),
                    entry.frame_seconds,
                    entry.frames.len(),
                    entry.playing,
                );
                draw_fitted_texture(&entry.frames[index], target);
                AnimationStatus::Ready
            }
        }
    }

    pub fn set_playing(&mut self, file_id: i64, playing: bool) {
        if let Some(entry) = self.entries.get_mut(&file_id) {
            set_entry_playing(entry, playing);
        } else {
            self.playback_intents.insert(file_id, playing);
        }
    }

    fn collect_results(&mut self) {
        loop {
            let result = match self.results.as_ref().map(Receiver::try_recv) {
                Some(Ok(result)) => result,
                Some(Err(TryRecvError::Empty)) | None => break,
                Some(Err(TryRecvError::Disconnected)) => {
                    self.results = None;
                    break;
                }
            };
            if self
                .in_flight
                .get(&result.file_id)
                .map_or(true, |(path, epoch)| {
                    path != &result.path || *epoch != result.epoch
                })
            {
                continue;
            }
            self.in_flight.remove(&result.file_id);
            if result.epoch != self.epoch {
                continue;
            }
            let Some(entry) = self.entries.get_mut(&result.file_id) else {
                continue;
            };
            if entry.path != result.path {
                continue;
            }
            match result.result {
                Ok((frames, frame_seconds)) if !frames.is_empty() => {
                    entry.frames = frames
                        .into_iter()
                        .map(|frame| Texture2D::from_rgba8(frame.width, frame.height, &frame.rgba))
                        .collect();
                    entry.frame_seconds = frame_seconds;
                    entry.started_at = Instant::now();
                    entry.play_position = 0.0;
                    entry.status = EntryStatus::Ready;
                }
                Ok(_) => entry.status = EntryStatus::Failed,
                Err(error) => {
                    crate::shared::system::debug::log(format!(
                        "sticker animation decode failed id={}: {}",
                        result.file_id, error
                    ));
                    entry.status = EntryStatus::Failed;
                }
            }
        }
        self.trim_entries();
    }

    fn trim_entries(&mut self) {
        while self.entries.len() > CACHE_CAPACITY {
            let Some((&file_id, _)) = self.entries.iter().min_by_key(|(_, entry)| entry.last_used)
            else {
                break;
            };
            self.entries.remove(&file_id);
            self.in_flight.remove(&file_id);
        }
    }
}

fn set_entry_playing(entry: &mut AnimationEntry, playing: bool) -> bool {
    if entry.playing == playing {
        return entry.playing;
    }
    if entry.playing {
        entry.play_position += entry.started_at.elapsed().as_secs_f64();
    }
    entry.started_at = Instant::now();
    entry.playing = playing;
    entry.playing
}

fn fps_for(format: StickerFormat) -> u32 {
    match format {
        StickerFormat::Webm => WEBM_FPS,
        StickerFormat::Tgs | StickerFormat::Gif => TGS_FPS,
        _ => TGS_FPS,
    }
}

fn animation_frame_index(
    elapsed_seconds: f64,
    frame_seconds: f64,
    frame_count: usize,
    autoplay: bool,
) -> usize {
    if frame_count <= 1 || !autoplay || !frame_seconds.is_finite() || frame_seconds <= 0.0 {
        return 0;
    }
    let duration = frame_seconds * frame_count as f64;
    let position = elapsed_seconds.max(0.0) % duration;
    ((position / frame_seconds).floor() as usize).min(frame_count - 1)
}

fn animation_position(entry: &AnimationEntry) -> f64 {
    if entry.playing {
        entry.play_position + entry.started_at.elapsed().as_secs_f64()
    } else {
        entry.play_position
    }
}

fn draw_fitted_texture(texture: &Texture2D, target: Rect) {
    let scale = (target.w / texture.width()).min(target.h / texture.height());
    if !scale.is_finite() || scale <= 0.0 {
        return;
    }
    let width = texture.width() * scale;
    let height = texture.height() * scale;
    draw_texture_ex(
        texture,
        target.x + (target.w - width) / 2.0,
        target.y + (target.h - height) / 2.0,
        WHITE,
        DrawTextureParams {
            dest_size: Some(vec2(width, height)),
        },
    );
}

fn decode_animation(request: &DecodeRequest) -> Result<(Vec<DecodedFrame>, f64), String> {
    let metadata = fs::metadata(&request.path).map_err(|error| error.to_string())?;
    if request.format == StickerFormat::Tgs && metadata.len() > MAX_TGS_BYTES {
        return Err("TGS exceeds the 1 MiB decode limit".to_owned());
    }

    let sequence = TEMP_SEQUENCE.fetch_add(1, Ordering::Relaxed);
    let output_dir = std::env::temp_dir().join(format!(
        "tgmuos-sticker-{}-{}-{}",
        std::process::id(),
        request.file_id,
        sequence
    ));
    fs::create_dir_all(&output_dir).map_err(|error| error.to_string())?;
    let result = decode_animation_to_frames(request, &output_dir);
    let _ = fs::remove_dir_all(&output_dir);
    result
}

fn decode_animation_to_frames(
    request: &DecodeRequest,
    output_dir: &Path,
) -> Result<(Vec<DecodedFrame>, f64), String> {
    let input = if request.format == StickerFormat::Tgs {
        convert_tgs_to_gif(&request.path, output_dir)?
    } else {
        request.path.clone()
    };

    let fps = fps_for(request.format);
    let pattern = output_dir.join("frame_%03d.png");
    let filter = format!(
        "fps={fps},scale={MAX_FRAME_EDGE}:{MAX_FRAME_EDGE}:force_original_aspect_ratio=decrease:flags=lanczos"
    );
    let output = Command::new("ffmpeg")
        .env_remove("LD_LIBRARY_PATH")
        .args(["-y", "-v", "error", "-threads", "1", "-i"])
        .arg(&input)
        .args(["-an", "-t"])
        .arg(request.max_duration.to_string())
        .args(["-vf", &filter, "-frames:v"])
        .arg(request.max_frames.to_string())
        .args(["-start_number", "1", "-pix_fmt", "rgba"])
        .arg(&pattern)
        .output()
        .map_err(|error| format!("ffmpeg unavailable: {error}"))?;
    ensure_success(output, "ffmpeg frame extraction failed")?;

    let mut frames = Vec::new();
    for frame_index in 1..=request.max_frames {
        let frame_path = output_dir.join(format!("frame_{frame_index:03}.png"));
        let bytes = match fs::read(frame_path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => break,
            Err(error) => return Err(error.to_string()),
        };
        let image = image::load_from_memory_with_format(&bytes, image::ImageFormat::Png)
            .map_err(|error| format!("PNG frame decode failed: {error}"))?
            .into_rgba8();
        let image = if request.circular {
            circular_mask(image)
        } else {
            image
        };
        let width = u16::try_from(image.width()).map_err(|error| error.to_string())?;
        let height = u16::try_from(image.height()).map_err(|error| error.to_string())?;
        frames.push(DecodedFrame {
            width,
            height,
            rgba: image.into_raw(),
        });
    }
    if frames.is_empty() {
        return Err("ffmpeg produced no animation frames".to_owned());
    }
    Ok((frames, 1.0 / fps as f64))
}

fn circular_mask(mut image: image::RgbaImage) -> image::RgbaImage {
    let width = image.width();
    let height = image.height();
    let side = width.min(height);
    if side == 0 {
        return image;
    }
    let left = (width - side) / 2;
    let top = (height - side) / 2;
    let radius = f64::from(side) / 2.0;
    let center = radius - 0.5;
    let mut output = image::RgbaImage::new(side, side);
    for y in 0..side {
        for x in 0..side {
            let dx = f64::from(x) - center;
            let dy = f64::from(y) - center;
            if dx * dx + dy * dy <= radius * radius {
                output.put_pixel(x, y, *image.get_pixel(left + x, top + y));
            }
        }
    }
    image = output;
    image
}

fn convert_tgs_to_gif(path: &Path, output_dir: &Path) -> Result<PathBuf, String> {
    let output_path = output_dir.join("animation.gif");
    let candidates = std::env::var_os("LOTTIE_CONVERTER")
        .map(PathBuf::from)
        .into_iter()
        .chain(
            ["lottie_convert.py", "lottie_convert"]
                .into_iter()
                .map(PathBuf::from),
        );
    let mut last_error = None;
    for converter in candidates {
        match Command::new(&converter)
            .env_remove("LD_LIBRARY_PATH")
            .arg(path)
            .arg(&output_path)
            .output()
        {
            Ok(output) if output.status.success() && output_path.is_file() => {
                return Ok(output_path);
            }
            Ok(output) => {
                last_error = Some(command_error(&output, "Lottie conversion failed"));
            }
            Err(error) => last_error = Some(error.to_string()),
        }
    }
    Err(last_error.unwrap_or_else(|| "Lottie converter unavailable".to_owned()))
}

fn ensure_success(output: Output, fallback: &str) -> Result<(), String> {
    if output.status.success() {
        Ok(())
    } else {
        Err(command_error(&output, fallback))
    }
}

fn command_error(output: &Output, fallback: &str) -> String {
    let stderr = String::from_utf8_lossy(&output.stderr);
    let message = stderr.trim();
    if message.is_empty() {
        fallback.to_owned()
    } else {
        message.chars().take(240).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::{animation_frame_index, fps_for};
    use crate::entities::message::StickerFormat;

    #[test]
    fn animated_sticker_formats_use_bounded_rates() {
        assert_eq!(fps_for(StickerFormat::Webm), 12);
        assert_eq!(fps_for(StickerFormat::Tgs), 24);
    }

    #[test]
    fn animation_frame_index_loops_and_respects_disabled_autoplay() {
        assert_eq!(animation_frame_index(0.0, 0.1, 3, true), 0);
        assert_eq!(animation_frame_index(0.25, 0.1, 3, true), 2);
        assert_eq!(animation_frame_index(0.35, 0.1, 3, true), 0);
        assert_eq!(animation_frame_index(0.25, 0.1, 3, false), 0);
        assert_eq!(animation_frame_index(1.0, 0.1, 0, true), 0);
    }
}
