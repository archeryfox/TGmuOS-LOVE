//! Bounded software texture cache for TDLib photo files.
//!
//! Call [`PhotoCache::draw_tdlib_photo`] from the render loop with the TDLib
//! local path and its `is_downloading_completed` flag. Pending or unavailable
//! files are reported without attempting to decode them.

use crate::shared::system::renderer::{
    draw_texture_ex, vec2, DrawTextureParams, Image, Rect, Texture2D, WHITE,
};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TryRecvError, TrySendError};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::SystemTime;

/// Default maximum number of retained photo textures.
pub const DEFAULT_TEXTURE_CACHE_CAPACITY: usize = 24;
const DECODE_QUEUE_CAPACITY: usize = 4;
const DECODE_RESULT_CAPACITY: usize = 1;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Outcome from loading or drawing a TDLib photo.
pub enum PhotoStatus {
    /// The photo is available in the cache and was drawn (or loaded).
    Ready,
    /// TDLib has not finished downloading, or the file is queued for decoding.
    Pending,
    /// No path was supplied, or the path could not be read.
    Unavailable,
    /// The file is empty or changed while being read.
    Incomplete,
    /// The file contents could not be decoded as an image.
    InvalidImage,
    /// The target rectangle has non-finite or non-positive dimensions.
    InvalidTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct FileFingerprint {
    len: u64,
    modified: Option<SystemTime>,
}

impl FileFingerprint {
    fn read(path: &Path) -> std::io::Result<Self> {
        let metadata = fs::metadata(path)?;
        if !metadata.is_file() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "photo path is not a regular file",
            ));
        }
        Ok(Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    path: PathBuf,
    fingerprint: FileFingerprint,
    circular: bool,
}

impl CacheKey {
    fn matches(&self, path: &Path, fingerprint: &FileFingerprint, circular: bool) -> bool {
        self.path == path && self.fingerprint == *fingerprint && self.circular == circular
    }
}

#[derive(Debug)]
struct CachedPhoto {
    key: CacheKey,
    texture: Option<Texture2D>,
    status: PhotoStatus,
}

#[derive(Debug)]
struct DecodeRequest {
    key: CacheKey,
    epoch: u64,
}

#[derive(Debug)]
struct DecodeResult {
    key: CacheKey,
    epoch: u64,
    status: PhotoStatus,
    image: Option<Image>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EnqueueStatus {
    Queued,
    AlreadyPending,
    Full,
    Closed,
}

fn enqueue_decode(
    requests: &SyncSender<DecodeRequest>,
    in_flight: &mut HashMap<CacheKey, u64>,
    request: DecodeRequest,
) -> EnqueueStatus {
    if in_flight.contains_key(&request.key) {
        return EnqueueStatus::AlreadyPending;
    }

    let key = request.key.clone();
    let epoch = request.epoch;
    match requests.try_send(request) {
        Ok(()) => {
            in_flight.insert(key, epoch);
            EnqueueStatus::Queued
        }
        Err(TrySendError::Full(_)) => EnqueueStatus::Full,
        Err(TrySendError::Disconnected(_)) => EnqueueStatus::Closed,
    }
}

#[derive(Debug)]
struct DecodeWorker {
    requests: Option<SyncSender<DecodeRequest>>,
    results: Option<Receiver<DecodeResult>>,
    thread: Option<JoinHandle<()>>,
    stopping: Arc<AtomicBool>,
}

impl DecodeWorker {
    fn new() -> Option<Self> {
        let (request_tx, request_rx) = mpsc::sync_channel::<DecodeRequest>(DECODE_QUEUE_CAPACITY);
        let (result_tx, result_rx) = mpsc::sync_channel::<DecodeResult>(DECODE_RESULT_CAPACITY);
        let stopping = Arc::new(AtomicBool::new(false));
        let worker_stopping = Arc::clone(&stopping);
        let worker = thread::Builder::new()
            .name("photo-decode".to_owned())
            .spawn(move || {
                while let Ok(request) = request_rx.recv() {
                    if worker_stopping.load(Ordering::Acquire) {
                        break;
                    }
                    let result = decode_photo(request);
                    if result_tx.send(result).is_err() {
                        break;
                    }
                }
            })
            .ok()?;

        Some(Self {
            requests: Some(request_tx),
            results: Some(result_rx),
            thread: Some(worker),
            stopping,
        })
    }

    fn enqueue(
        &self,
        in_flight: &mut HashMap<CacheKey, u64>,
        request: DecodeRequest,
    ) -> EnqueueStatus {
        let Some(requests) = self.requests.as_ref() else {
            return EnqueueStatus::Closed;
        };
        enqueue_decode(requests, in_flight, request)
    }

    fn try_result(&self) -> Result<Option<DecodeResult>, ()> {
        let Some(results) = self.results.as_ref() else {
            return Err(());
        };
        match results.try_recv() {
            Ok(result) => Ok(Some(result)),
            Err(TryRecvError::Empty) => Ok(None),
            Err(TryRecvError::Disconnected) => Err(()),
        }
    }
}

impl Drop for DecodeWorker {
    fn drop(&mut self) {
        self.stopping.store(true, Ordering::Release);
        self.requests.take();
        self.results.take();
        if let Some(worker) = self.thread.take() {
            let _ = worker.join();
        }
    }
}

fn decode_photo(request: DecodeRequest) -> DecodeResult {
    let status_result = || {
        let before = match FileFingerprint::read(&request.key.path) {
            Ok(fingerprint) if fingerprint.len > 0 => fingerprint,
            Ok(_) => return (PhotoStatus::Incomplete, None),
            Err(_) => return (PhotoStatus::Unavailable, None),
        };
        if before != request.key.fingerprint {
            return (PhotoStatus::Incomplete, None);
        }

        let bytes = match fs::read(&request.key.path) {
            Ok(bytes) if !bytes.is_empty() => bytes,
            Ok(_) => return (PhotoStatus::Incomplete, None),
            Err(_) => return (PhotoStatus::Unavailable, None),
        };
        let after = match FileFingerprint::read(&request.key.path) {
            Ok(fingerprint) => fingerprint,
            Err(_) => return (PhotoStatus::Unavailable, None),
        };
        if before != after || bytes.len() as u64 != before.len {
            return (PhotoStatus::Incomplete, None);
        }

        match image::load_from_memory(&bytes) {
            Ok(decoded)
                if decoded.width() > 0
                    && decoded.height() > 0
                    && decoded.width() <= u16::MAX as u32
                    && decoded.height() <= u16::MAX as u32 =>
            {
                let rgba = decoded.to_rgba8();
                let image = Image::from_rgba8(
                    decoded.width() as u16,
                    decoded.height() as u16,
                    rgba.into_raw(),
                )
                .expect("decoded RGBA dimensions should match its bytes");
                let image = if request.key.circular {
                    circular_crop(&image)
                } else {
                    image
                };
                (PhotoStatus::Ready, Some(image))
            }
            _ => (PhotoStatus::InvalidImage, None),
        }
    };

    let (status, image) = status_result();
    DecodeResult {
        key: request.key,
        epoch: request.epoch,
        status,
        image,
    }
}

/// A least-recently-used cache of decoded photo textures.
///
/// The capacity is a texture-count limit; a zero capacity is raised to one.
/// The cache should be created once and reused across frames.
#[derive(Debug)]
pub struct PhotoCache {
    capacity: usize,
    entries: Vec<CachedPhoto>,
    worker: Option<DecodeWorker>,
    in_flight: HashMap<CacheKey, u64>,
    epoch: u64,
}

impl Default for PhotoCache {
    fn default() -> Self {
        Self::new(DEFAULT_TEXTURE_CACHE_CAPACITY)
    }
}

impl PhotoCache {
    /// Creates a cache retaining at most `capacity` photo textures.
    pub fn new(capacity: usize) -> Self {
        Self {
            capacity: capacity.max(1),
            entries: Vec::new(),
            worker: DecodeWorker::new(),
            in_flight: HashMap::new(),
            epoch: 0,
        }
    }

    /// Releases all cached textures and decode-failure entries.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.epoch = self.epoch.wrapping_add(1);
    }

    /// Loads a completed TDLib local photo path into the cache.
    ///
    /// Pass the file's `local.is_downloading_completed` value as
    /// `is_downloading_completed`; incomplete downloads return [`PhotoStatus::Pending`].
    /// File reading and image decoding happen asynchronously. A later call returns
    /// [`PhotoStatus::Ready`] after the decoded image has been cached on this thread.
    /// Missing, changing, or undecodable files return a status instead of panicking.
    /// Call from the render loop because ready images are copied into the texture cache.
    pub fn load_tdlib_photo(
        &mut self,
        local_path: Option<&Path>,
        is_downloading_completed: bool,
    ) -> PhotoStatus {
        self.load_tdlib_image(local_path, is_downloading_completed, false)
    }

    fn load_tdlib_image(
        &mut self,
        local_path: Option<&Path>,
        is_downloading_completed: bool,
        circular: bool,
    ) -> PhotoStatus {
        self.collect_decoded_images();
        if !is_downloading_completed {
            return PhotoStatus::Pending;
        }
        let Some(path) = local_path.filter(|path| !path.as_os_str().is_empty()) else {
            return PhotoStatus::Unavailable;
        };

        let fingerprint = match FileFingerprint::read(path) {
            Ok(fingerprint) if fingerprint.len > 0 => fingerprint,
            Ok(_) => return PhotoStatus::Incomplete,
            Err(_) => return PhotoStatus::Unavailable,
        };
        let key = CacheKey {
            path: path.to_path_buf(),
            fingerprint,
            circular,
        };

        self.entries
            .retain(|entry| entry.key.path != path || entry.key.fingerprint == key.fingerprint);
        if let Some(index) = self
            .entries
            .iter()
            .position(|entry| entry.key.matches(path, &key.fingerprint, circular))
        {
            promote(&mut self.entries, index);
            return self
                .entries
                .last()
                .map(|entry| entry.status)
                .unwrap_or(PhotoStatus::Unavailable);
        }

        let Some(worker) = self.worker.as_ref() else {
            return PhotoStatus::Unavailable;
        };
        match worker.enqueue(
            &mut self.in_flight,
            DecodeRequest {
                key,
                epoch: self.epoch,
            },
        ) {
            EnqueueStatus::Closed => PhotoStatus::Unavailable,
            EnqueueStatus::Queued | EnqueueStatus::AlreadyPending | EnqueueStatus::Full => {
                PhotoStatus::Pending
            }
        }
    }

    /// Loads and draws a completed TDLib photo, aspect-fitted inside `target`.
    ///
    /// The image is centered in the rectangle without stretching. The return
    /// value distinguishes pending, unavailable, and invalid photo data.
    pub fn draw_tdlib_photo(
        &mut self,
        local_path: Option<&Path>,
        is_downloading_completed: bool,
        target: Rect,
    ) -> PhotoStatus {
        self.draw_tdlib_image(local_path, is_downloading_completed, target, false)
    }

    /// Loads and draws a centered, circularly masked TDLib avatar.
    pub fn draw_tdlib_avatar(&mut self, local_path: Option<&Path>, target: Rect) -> PhotoStatus {
        self.draw_tdlib_image(local_path, true, target, true)
    }

    fn draw_tdlib_image(
        &mut self,
        local_path: Option<&Path>,
        is_downloading_completed: bool,
        target: Rect,
        circular: bool,
    ) -> PhotoStatus {
        if !valid_target(target) {
            return PhotoStatus::InvalidTarget;
        }
        let status = if circular {
            self.load_tdlib_image(local_path, is_downloading_completed, true)
        } else {
            self.load_tdlib_photo(local_path, is_downloading_completed)
        };
        if status != PhotoStatus::Ready {
            return status;
        }

        let Some(texture) = self.entries.last().and_then(|entry| entry.texture.as_ref()) else {
            return PhotoStatus::InvalidImage;
        };
        let scale = (target.w / texture.width()).min(target.h / texture.height());
        if !scale.is_finite() || scale <= 0.0 {
            return PhotoStatus::InvalidTarget;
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
        PhotoStatus::Ready
    }

    fn collect_decoded_images(&mut self) {
        let Some(worker) = self.worker.as_ref() else {
            return;
        };
        loop {
            let result = match worker.try_result() {
                Ok(Some(result)) => result,
                Ok(None) => break,
                Err(()) => {
                    self.in_flight.clear();
                    break;
                }
            };
            if self.in_flight.get(&result.key) == Some(&result.epoch) {
                self.in_flight.remove(&result.key);
            }
            if result.epoch != self.epoch {
                continue;
            }

            match result.status {
                PhotoStatus::Ready => {
                    let Some(image) = result.image.as_ref() else {
                        continue;
                    };
                    let texture = Texture2D::from_image(image);
                    self.entries.push(CachedPhoto {
                        key: result.key,
                        texture: Some(texture),
                        status: PhotoStatus::Ready,
                    });
                    trim_to_capacity(&mut self.entries, self.capacity);
                }
                PhotoStatus::InvalidImage => {
                    self.entries.push(CachedPhoto {
                        key: result.key,
                        texture: None,
                        status: PhotoStatus::InvalidImage,
                    });
                    trim_to_capacity(&mut self.entries, self.capacity);
                }
                PhotoStatus::Pending
                | PhotoStatus::Unavailable
                | PhotoStatus::Incomplete
                | PhotoStatus::InvalidTarget => {}
            }
        }
    }
}

fn circular_crop(image: &Image) -> Image {
    let width = usize::from(image.width);
    let height = usize::from(image.height);
    let side = width.min(height);
    if side == 0 || image.bytes.len() != width * height * 4 {
        return image.clone();
    }

    let left = (width - side) / 2;
    let top = (height - side) / 2;
    let mut bytes = vec![0; side * side * 4];
    let radius = side as f32 / 2.0;
    let radius_squared = radius * radius;
    for y in 0..side {
        for x in 0..side {
            let source = ((top + y) * width + left + x) * 4;
            let target = (y * side + x) * 4;
            bytes[target..target + 4].copy_from_slice(&image.bytes[source..source + 4]);
            let dx = x as f32 + 0.5 - radius;
            let dy = y as f32 + 0.5 - radius;
            let distance_squared = dx * dx + dy * dy;
            if distance_squared > radius_squared {
                bytes[target + 3] = 0;
            } else if distance_squared > (radius - 1.0).max(0.0).powi(2) {
                let distance = distance_squared.sqrt();
                bytes[target + 3] = (255.0 * (radius - distance)).clamp(0.0, 255.0) as u8;
            }
        }
    }
    Image {
        width: side as u16,
        height: side as u16,
        bytes,
    }
}

fn valid_target(target: Rect) -> bool {
    target.x.is_finite()
        && target.y.is_finite()
        && target.w.is_finite()
        && target.h.is_finite()
        && target.w > 0.0
        && target.h > 0.0
}

fn promote<T>(entries: &mut Vec<T>, index: usize) {
    if index + 1 < entries.len() {
        let entry = entries.remove(index);
        entries.push(entry);
    }
}

fn trim_to_capacity<T>(entries: &mut Vec<T>, capacity: usize) {
    while entries.len() > capacity {
        entries.remove(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn jpeg_photos_decode_successfully() {
        let pixels = [255, 0, 0, 0, 255, 0, 0, 0, 255, 255, 255, 255];
        let mut bytes = Vec::new();
        image::codecs::jpeg::JpegEncoder::new(&mut bytes)
            .encode(&pixels, 2, 2, image::ColorType::Rgb8)
            .expect("test jpeg should encode");

        let decoded = image::load_from_memory(&bytes)
            .expect("image crate should decode JPEG")
            .to_rgba8();
        assert_eq!((decoded.width(), decoded.height()), (2, 2));
    }

    #[test]
    fn circular_avatar_is_center_cropped_and_masked() {
        let image = Image::solid(4, 4, WHITE);

        let avatar = circular_crop(&image);

        assert_eq!((avatar.width, avatar.height), (4, 4));
        assert_eq!(avatar.bytes[3], 0);
        assert_eq!(avatar.bytes[23], 255);
    }

    #[test]
    fn cache_keys_separate_paths_and_file_versions() {
        let first = CacheKey {
            path: PathBuf::from("/tdlib/a/photo.jpg"),
            fingerprint: FileFingerprint {
                len: 10,
                modified: None,
            },
            circular: false,
        };
        assert!(first.matches(
            Path::new("/tdlib/a/photo.jpg"),
            &FileFingerprint {
                len: 10,
                modified: None,
            },
            false
        ));
        assert!(!first.matches(
            Path::new("/tdlib/b/photo.jpg"),
            &FileFingerprint {
                len: 10,
                modified: None,
            },
            false
        ));
        assert!(!first.matches(
            Path::new("/tdlib/a/photo.jpg"),
            &FileFingerprint {
                len: 11,
                modified: None,
            },
            false
        ));
    }

    #[test]
    fn lru_promotes_recent_entries_and_discards_oldest_over_limit() {
        let mut entries = vec!["oldest", "middle", "newest"];
        promote(&mut entries, 0);
        assert_eq!(entries, ["middle", "newest", "oldest"]);

        trim_to_capacity(&mut entries, 2);
        assert_eq!(entries, ["newest", "oldest"]);
    }

    #[test]
    fn zero_capacity_still_has_a_single_texture_slot() {
        let cache = PhotoCache::new(0);
        assert_eq!(cache.capacity, 1);
        assert!(cache.entries.is_empty());
    }

    #[test]
    fn decode_queue_deduplicates_and_applies_backpressure() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let first = CacheKey {
            path: PathBuf::from("/photo/first.jpg"),
            fingerprint: FileFingerprint {
                len: 10,
                modified: None,
            },
            circular: false,
        };
        let second = CacheKey {
            path: PathBuf::from("/photo/second.jpg"),
            fingerprint: FileFingerprint {
                len: 20,
                modified: None,
            },
            circular: false,
        };
        let mut in_flight = HashMap::new();

        assert_eq!(
            enqueue_decode(
                &sender,
                &mut in_flight,
                DecodeRequest {
                    key: first.clone(),
                    epoch: 0,
                }
            ),
            EnqueueStatus::Queued
        );
        assert_eq!(
            enqueue_decode(
                &sender,
                &mut in_flight,
                DecodeRequest {
                    key: first.clone(),
                    epoch: 0,
                }
            ),
            EnqueueStatus::AlreadyPending
        );
        assert_eq!(
            enqueue_decode(
                &sender,
                &mut in_flight,
                DecodeRequest {
                    key: second.clone(),
                    epoch: 0,
                }
            ),
            EnqueueStatus::Full
        );
        assert_eq!(in_flight.len(), 1);
        assert_eq!(receiver.recv().unwrap().key, first);
        assert_eq!(
            enqueue_decode(
                &sender,
                &mut in_flight,
                DecodeRequest {
                    key: second.clone(),
                    epoch: 0,
                }
            ),
            EnqueueStatus::Queued
        );
        assert_eq!(receiver.recv().unwrap().key, second);
    }

    #[test]
    fn pending_and_missing_paths_return_without_graphics() {
        let mut cache = PhotoCache::new(2);
        assert_eq!(
            cache.load_tdlib_photo(Some(Path::new("/not-downloaded.jpg")), false),
            PhotoStatus::Pending
        );
        assert_eq!(cache.load_tdlib_photo(None, true), PhotoStatus::Unavailable);
        assert!(cache.entries.is_empty());
    }
}
