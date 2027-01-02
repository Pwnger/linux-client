//! QR codes: an invitation is drawn on the screen; it, a mailbox link and bridges are read from pictures and the camera.

use gtk::prelude::*;
use gtk::{gdk, glib};
use msgr_core::client::{Client, Result};
use msgr_core::media::{open_photo, prepare_photo};
use msgr_net::tor::parse_bridges;
use tokio::sync::mpsc;

const MODULE: usize = 5;
const QUIET: usize = 4;

/// Black on white under any theme: otherwise cameras do not read the code.
pub fn draw(text: &str) -> Option<gdk::Texture> {
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::L).ok()?;
    let modules = code.width();
    let dark = code.to_colors();
    let side = (modules + 2 * QUIET) * MODULE;
    let mut grey = Vec::with_capacity(side * side);
    for y in 0..side {
        for x in 0..side {
            let at = |v: usize| (v / MODULE).checked_sub(QUIET).filter(|v| *v < modules);
            let point = at(x).zip(at(y)).and_then(|(x, y)| dark.get(y * modules + x));
            grey.push(if point == Some(&qrcode::Color::Dark) { 0 } else { 255 });
        }
    }
    texture(&Frame { width: side, height: side, grey, links: Vec::new() })
}

/// A grayscale frame and what was read from the code in it.
pub struct Frame {
    pub width: usize,
    pub height: usize,
    pub grey: Vec<u8>,
    /// All of ours in it: an invitation may lie beside a mailbox.
    pub links: Vec<String>,
}

pub fn texture(f: &Frame) -> Option<gdk::Texture> {
    let (w, h) = (i32::try_from(f.width).ok()?, i32::try_from(f.height).ok()?);
    let bytes = glib::Bytes::from(&f.grey);
    Some(gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::G8, &bytes, f.width).upcast())
}

/// The code in a picture. A small or tilted code is read in about 40 % of frames at the first try, and
/// with the second and third tries in 80 % (measured on 80 distorted frames). `all`: another frame does not come, and one code that
/// was easy to read may not be the one that is wanted.
fn find(width: usize, height: usize, grey: &[u8], all: bool) -> Vec<String> {
    let at = |x: usize, y: usize| {
        let (x, y) = (x.min(width.saturating_sub(1)), y.min(height.saturating_sub(1)));
        grey.get(y * width + x).map_or(255, |v| u32::from(*v))
    };
    let mean = |xs: &[usize], ys: &[usize]| {
        let sum: u32 = ys.iter().flat_map(|y| xs.iter().map(|x| at(*x, *y))).sum();
        (sum as usize / (xs.len() * ys.len())) as u8
    };
    let doubled = |v: usize| [v / 2, v.div_ceil(2)];
    let around = |v: usize| [v.saturating_sub(1), v, v + 1];
    let mut found = look(width, height, |x, y| at(x, y) as u8);
    if all || found.is_empty() {
        found.extend(look(2 * width, 2 * height, |x, y| mean(&doubled(x), &doubled(y))));
    }
    if all || found.is_empty() {
        found.extend(look(width, height, |x, y| mean(&around(x), &around(y))));
    }
    found.sort_unstable();
    found.dedup();
    found
}

/// Other people's codes in the frame do not interfere.
fn ours(text: &str) -> bool {
    text.starts_with("msgr:")
        || text.starts_with("msgrbox:")
        || text.starts_with("msgrsee:")
        || Client::is_channel(text)
        || parse_bridges(text).is_ok()
}

fn look(width: usize, height: usize, point: impl FnMut(usize, usize) -> u8) -> Vec<String> {
    let mut image = rqrr::PreparedImage::prepare_from_greyscale(width, height, point);
    let codes = image.detect_grids().into_iter().filter_map(|g| g.decode().ok());
    codes.map(|(_, text)| text).filter(|t| ours(t)).collect()
}

/// A file goes through the same safe decoding as a photo.
pub fn from_picture(raw: &[u8]) -> Result<Vec<String>> {
    let p = open_photo(&prepare_photo(raw)?.0)?;
    let grey: Vec<u8> = p
        .rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|[r, g, b, _]| ((u16::from(*r) + 2 * u16::from(*g) + u16::from(*b)) / 4) as u8)
        .collect();
    Ok(find(p.width as usize, p.height as usize, &grey, true))
}

/// shortcut: through V4L only, other systems read a code from a picture or the clipboard until they get their own.
pub const CAMERA: bool = cfg!(target_os = "linux");

/// Frames from the first suitable camera while the receiver lives. No camera: the channel is closed at once.
pub fn camera() -> mpsc::Receiver<Frame> {
    let (send, frames) = mpsc::channel(1);
    std::thread::spawn(move || {
        let _ = capture(&send);
    });
    frames
}

#[cfg(not(target_os = "linux"))]
fn capture(_: &mpsc::Sender<Frame>) -> std::io::Result<()> {
    Err(std::io::ErrorKind::Unsupported.into())
}

/// shortcut: YUYV only, almost all USB cameras give it; add MJPEG for the others.
#[cfg(target_os = "linux")]
fn capture(send: &mpsc::Sender<Frame>) -> std::io::Result<()> {
    use v4l::buffer::Type;
    use v4l::io::mmap::Stream;
    use v4l::io::traits::CaptureStream;
    use v4l::video::Capture;
    use v4l::{Device, Format, FourCC};

    let yuyv = FourCC::new(b"YUYV");
    let read =
        |raw: &[u8], f: &Format| luma(raw, f.width as usize, f.height as usize, f.stride as usize);
    let mut nodes = v4l::context::enum_devices();
    nodes.sort_by_key(v4l::context::Node::index);
    // One that takes the format may still give no frames.
    let found = nodes.iter().take_while(|_| !send.is_closed()).find_map(|node| {
        let device = Device::with_path(node.path()).ok()?;
        let format = device.set_format(&Format::new(1280, 720, yuyv)).ok()?;
        if format.fourcc != yuyv {
            return None;
        }
        let mut stream = Stream::with_buffers(&device, Type::VideoCapture, 4).ok()?;
        stream.set_timeout(std::time::Duration::from_secs(5));
        let first = read(stream.next().ok()?.0, &format);
        Some((stream, format, first))
    });
    let (mut stream, format, mut grey) = found.ok_or(std::io::ErrorKind::NotFound)?;
    let (width, height) = (format.width as usize, format.height as usize);
    loop {
        let links = find(width, height, &grey, false);
        if send.blocking_send(Frame { width, height, grey, links }).is_err() {
            return Ok(());
        }
        grey = read(stream.next()?.0, &format);
    }
}

/// Brightness from YUYV: every second byte of a row. There may be padding at the end of rows.
#[cfg(any(target_os = "linux", test))]
fn luma(raw: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let rows = raw.chunks(stride.max(2 * width).max(1)).take(height);
    let mut grey: Vec<u8> =
        rows.flat_map(|row| row.iter().step_by(2).take(width).copied()).collect();
    // A truncated frame is padded, otherwise its size would not match the declared one.
    grey.resize(width * height, 255);
    grey
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camera_frames_and_pictures_are_read() {
        let link = format!("msgr:1:{}", "aB3_".repeat(180));
        let code = qrcode::QrCode::with_error_correction_level(&link, qrcode::EcLevel::L).unwrap();
        let picture = code.render::<image::Luma<u8>>().module_dimensions(5, 5).build();
        let (w, h) = (picture.width() as usize, picture.height() as usize);
        // A camera frame: brightness interleaved with color and padding at the end of every row.
        let mut raw = Vec::new();
        for row in picture.as_raw().chunks(w) {
            raw.extend(row.iter().flat_map(|y| [*y, 128]));
            raw.extend([77; 32]);
        }
        let grey = luma(&raw, w, h, 2 * w + 32);
        assert_eq!(&grey, picture.as_raw());
        assert_eq!(find(w, h, &grey, false), [link.as_str()]);
        assert_eq!(luma(&raw[..100], w, h, 2 * w + 32).len(), w * h);
        assert!(luma(&[], 0, 0, 0).is_empty());

        let mut png = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut png, image::ImageFormat::Png).unwrap();
        assert_eq!(from_picture(png.get_ref()).unwrap(), [link.as_str()]);
        // Beside a mailbox an invitation is found too, whichever of them comes first.
        let code = |text: &str| {
            let code = qrcode::QrCode::new(text).unwrap().render::<image::Luma<u8>>().build();
            image::imageops::resize(&code, 400, 400, image::imageops::FilterType::Nearest)
        };
        let mut both = image::GrayImage::from_pixel(840, 400, image::Luma([255]));
        image::imageops::replace(&mut both, &code("msgrbox:1:AAAA"), 0, 0);
        image::imageops::replace(&mut both, &code(&link), 440, 0);
        let found = find(840, 400, both.as_raw(), false);
        let mut want = [link.as_str(), "msgrbox:1:AAAA"];
        want.sort_unstable();
        assert_eq!(found, want);
        // Also one that only the later tries can read, beside one that is easy to read.
        let fuzzy =
            image::imageops::resize(&code(&link), 240, 240, image::imageops::FilterType::Triangle);
        image::imageops::replace(
            &mut both,
            &image::GrayImage::from_pixel(440, 400, image::Luma([255])),
            400,
            0,
        );
        image::imageops::replace(&mut both, &fuzzy, 440, 20);
        let found = |all| find(840, 400, both.as_raw(), all).len();
        assert_eq!((found(false), found(true)), (1, 2));
        assert!(from_picture(b"not a picture").is_err());
    }

    #[test]
    fn only_our_codes_are_noticed() {
        let read = |text: &str| {
            let picture = qrcode::QrCode::new(text).unwrap().render::<image::Luma<u8>>().build();
            find(picture.width() as usize, picture.height() as usize, picture.as_raw(), false)
        };
        assert!(read("https://example.org").is_empty());
        assert_eq!(read("msgrbox:1:AAAA").len(), 1);
        // This is how bridges.torproject.org hands out bridges.
        assert_eq!(read("['192.0.2.3:443 0123456789ABCDEF0123456789ABCDEF01234567']").len(), 1);
    }
}
