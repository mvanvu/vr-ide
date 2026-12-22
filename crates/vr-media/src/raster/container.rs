//! What the decoders take on trust inside a file: metadata they unpack or collect without a
//! limit, and sizes that stand deeper than the first header.

use super::check_size;
use crate::MediaError;

pub(super) const PNG_SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";

/// JPEG markers: start of a scan, end of the picture.
const SCAN: u8 = 0xda;
const END: u8 = 0xd9;
/// As many as the decoder allows a progressive JPEG; other files need one for each component.
const MAX_SCANS: usize = 100;

/// The PNG with only the chunks that make its first picture, and its orientation. The others
/// include a packed colour profile, which the decoder unpacks in full before anyone asks for it.
pub(super) fn png_picture(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let (signature, mut rest) = bytes.split_at(PNG_SIGNATURE.len().min(bytes.len()));
    out.extend_from_slice(signature);
    while let Some((&[a, b, c, d, name @ ..], _)) = rest.split_first_chunk::<8>() {
        let length = u32::from_be_bytes([a, b, c, d]) as usize;
        // Length, name and checksum stand around the content.
        let (chunk, after) = rest.split_at((length + 12).min(rest.len()));
        // A capital first letter marks a chunk no decoder may ignore. The first one must be the
        // header, and the decoder says so if it is not.
        let first = out.len() == PNG_SIGNATURE.len();
        if first || name[0].is_ascii_uppercase() || matches!(&name, b"tRNS" | b"eXIf") {
            out.extend_from_slice(chunk);
        }
        rest = after;
    }
    out
}

/// The JPEG with only the segments that make its picture, and its orientation. The decoder goes
/// through all parts of an extended XMP packet again after every further segment, so its time
/// grows with the square of their number.
pub(super) fn jpeg_picture(bytes: &[u8]) -> Result<Vec<u8>, MediaError> {
    let mut out = Vec::with_capacity(bytes.len());
    out.extend_from_slice(&bytes[..bytes.len().min(2)]);
    let mut at = 2;
    while let Some(&byte) = bytes.get(at) {
        at += 1;
        if byte != 0xff {
            continue;
        }
        // Zeros may fill the gap as well, but only a last 0xff makes the decoder take what follows
        // as a marker.
        while matches!(bytes.get(at), Some(0 | 0xff)) {
            at += 1;
        }
        if bytes[at - 1] != 0xff {
            continue;
        }
        let Some((&marker, body)) = bytes.get(at..).and_then(<[u8]>::split_first) else {
            break;
        };
        if marker == SCAN {
            append_scans(&bytes[at - 1..], &mut out);
            break;
        }
        if marker == END {
            break;
        }
        let Some(&[high, low]) = body.first_chunk() else {
            break;
        };
        let length = usize::from(u16::from_be_bytes([high, low])).max(2);
        let segment = &body[..length.min(body.len())];
        let needed = match marker {
            // Frame headers, tables and restart interval, then the Adobe colour model.
            0xc0..=0xcf | 0xdb..=0xdd | 0xee => true,
            // JFIF. From four bytes of content the decoder takes five, and would then look for
            // markers inside the next segment.
            0xe0 => segment.len() != 6,
            0xe1 => segment[2..].starts_with(b"Exif\0\0"),
            _ => false,
        };
        if needed {
            out.extend([0xff, marker]);
            out.extend_from_slice(segment);
        }
        at += 1 + segment.len();
    }
    // The decoder goes over the whole picture again for every scan, however short, and has a
    // limit only in progressive files. Each scan it starts takes a pair of its own from these
    // bytes, so the count covers them all, wherever it looks for markers.
    let pairs = out.windows(2).filter(|pair| *pair == [0xff, SCAN]);
    if pairs.count() > MAX_SCANS {
        return Err(MediaError::TooLarge);
    }
    Ok(out)
}

/// Appends the scans and the tables between them, up to the end marker. Comments and application
/// data are left out here as well.
fn append_scans(mut rest: &[u8], out: &mut Vec<u8>) {
    while !rest.is_empty() {
        let coded = rest.iter().position(|&b| b == 0xff);
        let (coded, marked) = rest.split_at(coded.unwrap_or(rest.len()));
        out.extend_from_slice(coded);
        let fill = marked.iter().take_while(|&&b| b == 0xff).count();
        let Some((&marker, body)) = marked[fill..].split_first() else {
            break;
        };
        let unneeded = matches!(marker, 0xe0..=0xef | 0xfe);
        // The others stand alone, and a zero makes the 0xff before it a byte of the coded data.
        let length = if unneeded || matches!(marker, 0xc4 | SCAN | 0xdb | 0xdd) {
            let length = body.first_chunk().map_or(0, |&n| u16::from_be_bytes(n));
            usize::from(length).min(body.len())
        } else {
            0
        };
        let (segment, after) = body.split_at(length);
        if !unneeded {
            out.extend([0xff, marker]);
            out.extend_from_slice(segment);
        }
        if marker == END {
            break;
        }
        rest = after;
    }
}

/// The file from the entry on that `IcoDecoder` shows. The choice must be exactly its own: the
/// most colours, then the largest area, and the last entry before an equal one.
pub(super) fn shown_icon(bytes: &[u8]) -> Option<&[u8]> {
    let count = u16::from_le_bytes(*bytes.get(4..)?.first_chunk()?);
    let entries = bytes.get(6..)?.as_chunks::<16>().0;
    let score = |entry: &[u8; 16]| {
        let side = |n: u8| if n == 0 { 256 } else { u32::from(n) };
        let colours = u16::from_le_bytes([entry[6], entry[7]]);
        (colours, side(entry[0]) * side(entry[1]))
    };
    let (mut best, others) = entries.get(..usize::from(count))?.split_last()?;
    for entry in others {
        if score(entry) > score(best) {
            best = entry;
        }
    }
    let start = u32::from_le_bytes(*best.last_chunk()?);
    bytes.get(start as usize..)
}

/// One chunk of a WebP.
struct Chunk<'a> {
    name: [u8; 4],
    /// As written in the file, which may be more than it holds.
    size: usize,
    /// From the start of the content to the end of the file.
    data: &'a [u8],
}

impl Chunk<'_> {
    /// Name, size and content, with the padding byte after an odd size.
    fn padded(&self) -> usize {
        8 + self.size.next_multiple_of(2)
    }

    /// The size of the picture or canvas its first bytes claim.
    fn picture_size(&self) -> Option<(u64, u64)> {
        let four = |at: usize| {
            Some(u64::from(u32::from_le_bytes(
                *self.data.get(at..)?.first_chunk()?,
            )))
        };
        match &self.name {
            b"VP8X" => Some(((four(4)? & 0xff_ffff) + 1, (four(6)? >> 8) + 1)),
            b"VP8L" => {
                let sides = four(1)?;
                Some(((sides & 0x3fff) + 1, ((sides >> 14) & 0x3fff) + 1))
            }
            b"VP8 " => {
                let sides = four(6)?;
                Some((sides & 0x3fff, (sides >> 16) & 0x3fff))
            }
            _ => None,
        }
    }

    fn check(&self) -> Result<(), MediaError> {
        self.picture_size()
            .map_or(Ok(()), |(width, height)| check_size(width, height))
    }
}

fn chunk(bytes: &[u8], at: usize) -> Option<Chunk<'_>> {
    let (&[a, b, c, d, e, f, g, h], data) = bytes.get(at..)?.split_first_chunk::<8>()?;
    Some(Chunk {
        name: [a, b, c, d],
        size: u32::from_le_bytes([e, f, g, h]) as usize,
        data,
    })
}

/// The chunks that follow the RIFF header, each with its place.
fn webp_chunks(bytes: &[u8]) -> impl Iterator<Item = (usize, Chunk<'_>)> {
    let mut at = 12;
    std::iter::from_fn(move || {
        let next = chunk(bytes, at)?;
        let start = at;
        at += next.padded();
        Some((start, next))
    })
}

/// Refuses a WebP whose canvas, picture or any frame claims too much. The decoder compares the
/// size inside a picture with the canvas only after it has decoded it.
pub(super) fn check_webp(bytes: &[u8]) -> Result<(), MediaError> {
    let mut frame_at = None;
    for (start, chunk) in webp_chunks(bytes) {
        chunk.check()?;
        if chunk.name == *b"ANMF" {
            frame_at.get_or_insert(start);
        }
    }
    // Between frames the decoder leaves out the padding byte, so after an odd size it sees other
    // frames than the walk above.
    while let Some(at) = frame_at {
        let Some(frame) = chunk(bytes, at).filter(|c| c.name == *b"ANMF") else {
            break;
        };
        // The picture stands after 16 bytes of frame header.
        if let Some(first) = chunk(frame.data, 16) {
            first.check()?;
            let next = 16 + first.padded();
            // The chunk after alpha is decoded as lossy whatever its name, but only when its header
            // lies inside the frame.
            if first.name == *b"ALPH"
                && next + 8 <= frame.size
                && let Some(second) = chunk(frame.data, next)
            {
                let name = *b"VP8 ";
                Chunk { name, ..second }.check()?;
            }
        }
        frame_at = Some(at + 8 + frame.size);
    }
    Ok(())
}

/// The Exif block of a WebP, if the file holds all of it. The decoder reserves whatever size the
/// chunk claims.
pub(super) fn webp_exif(bytes: &[u8]) -> Option<&[u8]> {
    let (_, exif) = webp_chunks(bytes).find(|(_, chunk)| chunk.name == *b"EXIF")?;
    exif.data.get(..exif.size)
}
