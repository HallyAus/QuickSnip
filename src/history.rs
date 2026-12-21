//! Optional local history. Capture never waits for the encoder or the disk.
use crate::{image::Image, tray};
use std::{
    env,
    fs::{self, File},
    io::{self, BufReader, BufWriter, Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, SyncSender},
        Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_APP};

pub const SAVED: u32 = WM_APP + 51;
const KEEP: usize = 10;
const MARKER: &str = "QuickSnip History";
static ENABLED: AtomicBool = AtomicBool::new(false);
static WORKER: Mutex<Option<Worker>> = Mutex::new(None);

pub fn enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn set_enabled(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}

fn folder_path() -> Result<PathBuf, &'static str> {
    env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .map(|base| base.join("QuickSnip").join("History"))
        .ok_or("Windows local application data is unavailable.")
}

pub fn folder() -> Result<PathBuf, &'static str> {
    let path = folder_path()?;
    fs::create_dir_all(&path).map_err(|_| "Cannot create the QuickSnip history folder.")?;
    Ok(path)
}

struct Worker {
    sender: SyncSender<Arc<Image>>,
    handle: JoinHandle<()>,
}

impl Worker {
    fn start(save: impl Fn(Arc<Image>) + Send + 'static) -> io::Result<Self> {
        // At most one queued capture in addition to the one being encoded.
        let (sender, receiver) = sync_channel(1);
        let handle = thread::Builder::new()
            .name("QuickSnip history".into())
            .spawn(move || {
                for image in receiver {
                    save(image);
                }
            })?;
        Ok(Self { sender, handle })
    }

    fn drain(self) {
        drop(self.sender);
        if self.handle.join().is_err() {
            tray::history_failure();
        }
    }
}

pub fn enqueue(image: Arc<Image>) {
    let mut worker = WORKER.lock().unwrap_or_else(|e| e.into_inner());
    if !enabled() {
        return;
    }
    if worker.is_none() {
        *worker = Worker::start(|image| {
            let result = folder().map_err(io::Error::other).and_then(|dir| {
                let micros = SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_micros() as u64;
                save(&dir, &image, micros)
            });
            if result.is_err() {
                tray::history_failure();
            } else {
                unsafe {
                    let controller = FindWindowW(crate::CLASS, std::ptr::null());
                    if !controller.is_null() {
                        PostMessageW(controller, SAVED, 0, 0);
                    }
                }
            }
        })
        .ok();
    }
    if worker
        .as_ref()
        .is_none_or(|w| w.sender.try_send(image).is_err())
    {
        tray::history_failure();
    }
}

pub fn shutdown() {
    set_enabled(false);
    let worker = WORKER.lock().unwrap_or_else(|e| e.into_inner()).take();
    if let Some(worker) = worker {
        worker.drain();
    }
}

pub(crate) fn encode(file: &File, history_name: Option<&str>, image: &Image) -> io::Result<()> {
    let (width, height) = (image.width, image.height);
    if width == 0
        || height == 0
        || width.checked_mul(height) != Some(image.pixels.len())
        || width > u32::MAX as usize
        || height > u32::MAX as usize
    {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut encoder = png::Encoder::new(BufWriter::new(file), width as u32, height as u32);
    encoder.set_color(png::ColorType::Rgb);
    encoder.set_compression(png::Compression::Fast);
    if let Some(name) = history_name {
        encoder.add_text_chunk(MARKER.into(), name.into())?;
    }
    let mut writer = encoder.write_header()?;
    let mut stream = writer.stream_writer()?;
    // Only one extra scanline even for a tall scrolling capture.
    let mut row = vec![0; width * 3];
    for pixels in image.pixels.chunks_exact(width) {
        for (rgb, pixel) in row.as_chunks_mut::<3>().0.iter_mut().zip(pixels) {
            let [b, g, r, _] = pixel.to_le_bytes();
            rgb.copy_from_slice(&[r, g, b]);
        }
        stream.write_all(&row)?;
    }
    stream.finish()?;
    writer.finish()?;
    Ok(())
}

fn filename(id: u64) -> String {
    format!("QuickSnip-{id:020}.png")
}

fn parse_id(name: &str) -> Option<u64> {
    let id = name
        .strip_prefix("QuickSnip-")?
        .strip_suffix(".png")?
        .parse()
        .ok()?;
    (name == filename(id)).then_some(id)
}

fn has_marker(info: &png::Info<'_>, name: &str) -> bool {
    info.uncompressed_latin1_text
        .iter()
        .any(|chunk| chunk.keyword == MARKER && chunk.text == name)
}

// The name must match exactly, and the PNG must identify itself by that name.
// Our encoder puts the text chunk directly after IHDR. Read just the header.
fn history_id(entry: &fs::DirEntry) -> Option<u64> {
    checked_history_id(&entry.path())
}

fn checked_history_id(path: &Path) -> Option<u64> {
    let name = path.file_name()?.to_str()?;
    let id = parse_id(name)?;
    if !path.symlink_metadata().ok()?.is_file() {
        return None;
    }
    let mut header = Vec::with_capacity(128);
    File::open(path)
        .ok()?
        .take(128)
        .read_to_end(&mut header)
        .ok()?;
    // Even read_info accounts for the full width of one RGB scanline.
    let reader = png::Decoder::new_with_limits(Cursor::new(header), png::Limits { bytes: 1 << 20 })
        .read_info()
        .ok()?;
    has_marker(reader.info(), name).then_some(id)
}

/// Reading the gallery must not create a history directory or enable recording.
pub fn recent_paths() -> Vec<PathBuf> {
    folder_path().map(|dir| recent_in(&dir)).unwrap_or_default()
}

fn recent_in(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut ids = std::collections::BTreeSet::new();
    for entry in entries.flatten() {
        if let Some(id) = history_id(&entry) {
            ids.insert(id);
            if ids.len() > KEEP {
                ids.pop_first();
            }
        }
    }
    ids.into_iter()
        .rev()
        .map(|id| dir.join(filename(id)))
        .collect()
}

/// Recheck the marker on the opened file. A gallery entry can be replaced or
/// removed between listing the directory and selecting a thumbnail.
pub fn load(path: &Path) -> Result<Image, &'static str> {
    const INVALID: &str = "This image is no longer available in QuickSnip history.";
    const LIMIT: &str = "This saved image is too large to open in QuickSnip.";
    const MAX_BYTES: u64 = 256 * 1024 * 1024;
    let name = path.file_name().and_then(|s| s.to_str()).ok_or(INVALID)?;
    parse_id(name).ok_or(INVALID)?;
    let meta = path.symlink_metadata().map_err(|_| INVALID)?;
    if !meta.is_file() {
        return Err(INVALID);
    }
    if meta.len() > MAX_BYTES {
        return Err(LIMIT);
    }
    let file = File::open(path).map_err(|_| INVALID)?;
    let mut decoder = png::Decoder::new_with_limits(
        BufReader::new(file.take(MAX_BYTES)),
        png::Limits { bytes: 1 << 20 },
    );
    decoder.set_ignore_iccp_chunk(true);
    let mut reader = decoder.read_info().map_err(|_| INVALID)?;
    let info = reader.info();
    if !has_marker(info, name)
        || info.color_type != png::ColorType::Rgb
        || info.bit_depth != png::BitDepth::Eight
        || info.interlaced
        || info.animation_control.is_some()
        || info.frame_control.is_some()
    {
        return Err(INVALID);
    }
    let (width, height) = (info.width as usize, info.height as usize);
    let count = width
        .checked_mul(height)
        .filter(|n| (1..=64_000_000).contains(n))
        .ok_or(LIMIT)?;
    let mut pixels = Vec::new();
    pixels.try_reserve_exact(count).map_err(|_| LIMIT)?;
    // Decode directly into opaque top-down pixels, one RGB scanline at a time.
    for _ in 0..height {
        let row = reader.next_row().map_err(|_| INVALID)?.ok_or(INVALID)?;
        if row.data().len() != width * 3 {
            return Err(INVALID);
        }
        pixels.extend(
            row.data()
                .as_chunks::<3>()
                .0
                .iter()
                .map(|&[r, g, b]| u32::from_le_bytes([b, g, r, 255])),
        );
    }
    reader.finish().map_err(|_| INVALID)?;
    Ok(Image {
        width,
        height,
        pixels,
    })
}

fn save(dir: &Path, image: &Image, now: u64) -> io::Result<()> {
    let mut previous = Vec::new();
    for entry in fs::read_dir(dir)? {
        if let Some(id) = history_id(&entry?) {
            previous.push(id);
        }
    }
    previous.sort_unstable();
    let mut id = now.max(
        previous
            .last()
            .copied()
            .unwrap_or_default()
            .saturating_add(1),
    );
    loop {
        let name = filename(id);
        let path = dir.join(&name);
        match File::create_new(&path) {
            Ok(file) => {
                if let Err(error) = encode(&file, Some(&name), image) {
                    drop(file);
                    let _ = fs::remove_file(path);
                    return Err(error);
                }
                break;
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                id = id.checked_add(1).ok_or(e)?;
            }
            Err(e) => return Err(e),
        }
    }
    // A user might have exported a regular PNG over an older history entry
    // while we encoded the replacement. Always recheck before pruning.
    for id in previous.iter().rev().skip(KEEP - 1) {
        let path = dir.join(filename(*id));
        if checked_history_id(&path) == Some(*id) {
            fs::remove_file(path)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_folder() -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path =
            env::temp_dir().join(format!("quicksnip-history-{}-{nonce}", std::process::id()));
        fs::create_dir(&path).unwrap();
        path
    }

    fn sample() -> Image {
        Image {
            width: 2,
            height: 2,
            pixels: vec![0x00123456, 0xffff0000, 0x8000ff00, 0x000000ff],
        }
    }

    #[test]
    fn gallery_skips_unrelated_files_and_never_creates_directories() {
        let dir = test_folder();
        let missing = dir.join("missing");
        assert!(recent_in(&missing).is_empty());
        assert!(!missing.exists());
        for id in 1..=12 {
            let name = filename(id);
            let file = File::create_new(dir.join(&name)).unwrap();
            encode(&file, Some(&name), &sample()).unwrap();
        }
        fs::copy(dir.join(filename(1)), dir.join(filename(13))).unwrap();
        fs::write(dir.join(filename(14)), b"unrelated").unwrap();
        let gallery = recent_in(&dir);
        assert_eq!(gallery.len(), KEEP);
        assert_eq!(gallery[0], dir.join(filename(12)));
        assert_eq!(gallery[KEEP - 1], dir.join(filename(3)));
        assert!(load(&dir.join(filename(13))).is_err());
        for id in 1..=14 {
            fs::remove_file(dir.join(filename(id))).unwrap();
        }
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn huge_history_dimensions_are_rejected_before_reading_image_data() {
        let dir = test_folder();
        let name = filename(12);
        let path = dir.join(&name);
        let mut encoder = png::Encoder::new(File::create_new(&path).unwrap(), 10000, 7000);
        encoder.set_color(png::ColorType::Rgb);
        encoder.add_text_chunk(MARKER.into(), name).unwrap();
        let mut writer = encoder.write_header().unwrap();
        writer.write_chunk(png::chunk::IDAT, &[]).unwrap();
        drop(writer);
        assert!(load(&path).unwrap_err().contains("too large"));
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn load_rechecks_the_marker_and_restores_opaque_screen_order() {
        let dir = test_folder();
        save(&dir, &sample(), 1).unwrap();
        let selected = recent_in(&dir).pop().unwrap();
        let image = load(&selected).unwrap();
        assert_eq!((image.width, image.height), (2, 2));
        assert_eq!(
            image.pixels,
            [0xff123456, 0xffff0000, 0xff00ff00, 0xff0000ff]
        );
        let mut data = fs::read(&selected).unwrap();
        data.truncate(data.len() - 12); // Missing IEND
        fs::write(&selected, data).unwrap();
        assert!(load(&selected).is_err());
        encode(&File::create(&selected).unwrap(), None, &sample()).unwrap();
        assert!(load(&selected).is_err());
        assert!(checked_history_id(&selected).is_none());
        fs::remove_file(selected).unwrap();
        assert!(load(&dir.join(filename(1))).is_err());
        fs::remove_dir(dir).unwrap();
    }

    #[test]
    fn draining_worker_finishes_rgb_png_in_screen_order() {
        let dir = test_folder();
        let dest = dir.clone();
        let worker = Worker::start(move |image| save(&dest, &image, 42).unwrap()).unwrap();
        worker.sender.try_send(Arc::new(sample())).unwrap();
        worker.drain();
        let data = fs::read(dir.join(filename(42))).unwrap();
        let mut reader = png::Decoder::new(Cursor::new(data)).read_info().unwrap();
        let mut bytes = [0; 12];
        let info = reader.next_frame(&mut bytes).unwrap();
        assert_eq!(
            (info.width, info.height, info.color_type),
            (2, 2, png::ColorType::Rgb)
        );
        assert_eq!(bytes, [0x12, 0x34, 0x56, 255, 0, 0, 0, 255, 0, 0, 0, 255]);
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn wide_capture_marker_is_visible_without_reading_pixels() {
        let dir = test_folder();
        let image = Image {
            width: 5120,
            height: 8,
            pixels: (0..5120 * 8).collect(),
        };
        save(&dir, &image, 1).unwrap();
        let entry = fs::read_dir(&dir).unwrap().next().unwrap().unwrap();
        assert_eq!(history_id(&entry), Some(1));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn only_ten_latest_survive_even_with_repeated_timestamps() {
        let dir = test_folder();
        for _ in 0..13 {
            save(&dir, &sample(), 1).unwrap();
        }
        assert_eq!(fs::read_dir(&dir).unwrap().count(), KEEP);
        for id in 4..=13 {
            assert!(dir.join(filename(id)).is_file());
        }
        let mut invalid = sample();
        invalid.pixels.clear();
        assert!(save(&dir, &invalid, 14).is_err());
        assert!(dir.join(filename(4)).is_file());
        assert!(!dir.join(filename(14)).exists());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn collisions_renamed_copies_and_unrelated_files_are_preserved() {
        let dir = test_folder();
        let collision = dir.join(filename(7));
        fs::write(&collision, b"unrelated").unwrap();
        save(&dir, &sample(), 7).unwrap();
        let original = fs::read(dir.join(filename(8))).unwrap();
        let copies = [filename(1), "QuickSnip-2.png".into(), "other.png".into()];
        for copy in &copies {
            fs::write(dir.join(copy), &original).unwrap();
        }
        for id in 9..=20 {
            save(&dir, &sample(), id).unwrap();
        }
        assert_eq!(fs::read(collision).unwrap(), b"unrelated");
        for copy in copies {
            assert_eq!(fs::read(dir.join(copy)).unwrap(), original);
        }
        assert!(!dir.join(filename(8)).exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
