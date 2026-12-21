//! Optional local history. Capture never waits for the encoder or the disk.
use crate::{image::Image, tray};
use std::{
    env,
    fs::{self, File},
    io::{self, BufWriter, Cursor, Read, Write},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{sync_channel, SyncSender},
        Mutex,
    },
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};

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

pub fn folder() -> Result<PathBuf, &'static str> {
    let base = env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .ok_or("Windows local application data is unavailable.")?;
    let path = base.join("QuickSnip").join("History");
    fs::create_dir_all(&path).map_err(|_| "Cannot create the QuickSnip history folder.")?;
    Ok(path)
}

struct Worker {
    sender: SyncSender<Image>,
    handle: JoinHandle<()>,
}

impl Worker {
    fn start(save: impl Fn(Image) + Send + 'static) -> io::Result<Self> {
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

pub fn enqueue(image: Image) {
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

fn encode(file: File, name: &str, image: &Image) -> io::Result<()> {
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
    encoder.add_text_chunk(MARKER.into(), name.into())?;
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

// The name must match exactly, and the PNG must identify itself by that name.
// Our encoder puts the text chunk directly after IHDR. Read just the header.
fn history_id(entry: &fs::DirEntry) -> Option<u64> {
    let name = entry.file_name().into_string().ok()?;
    let id = name
        .strip_prefix("QuickSnip-")?
        .strip_suffix(".png")?
        .parse()
        .ok()?;
    if name != filename(id) || !entry.file_type().ok()?.is_file() {
        return None;
    }
    let mut header = Vec::with_capacity(128);
    File::open(entry.path())
        .ok()?
        .take(128)
        .read_to_end(&mut header)
        .ok()?;
    // Even read_info accounts for the full width of one RGB scanline.
    let reader = png::Decoder::new_with_limits(Cursor::new(header), png::Limits { bytes: 1 << 20 })
        .read_info()
        .ok()?;
    reader
        .info()
        .uncompressed_latin1_text
        .iter()
        .any(|chunk| chunk.keyword == MARKER && chunk.text == name)
        .then_some(id)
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
                if let Err(error) = encode(file, &name, image) {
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
    // Never discard a working capture until its replacement has finished.
    for id in previous.iter().rev().skip(KEEP - 1) {
        fs::remove_file(dir.join(filename(*id)))?;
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
    fn draining_worker_finishes_rgb_png_in_screen_order() {
        let dir = test_folder();
        let dest = dir.clone();
        let worker = Worker::start(move |image| save(&dest, &image, 42).unwrap()).unwrap();
        worker.sender.try_send(sample()).unwrap();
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
