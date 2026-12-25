// Looks for the place where a photo was made, before the photo goes to the server.
//
// It reads the EXIF and XMP data of JPEG, PNG and WebP files, and changes nothing. A program can write
// the place somewhere else, so "none" never means that a file has no place.

/** The most bytes that the check of one file reads. It passes over pixels, so photos stay far below this. */
export const MOST_READ = 8 * 2 ** 20;
/** The most bytes that it reads to know what a part is. */
const START = 48;
const FIELD = 12;
const EXIF_GPS = 0x8825;
/** The latitude and longitude of the photo, and those of what it shows. */
const POSITIONS = [2, 4, 20, 22];
const XMP_NAME = "XML:com.adobe.xmp\0";
/** The marks of XMP in a JPEG, after their "http:" and two slashes. A page has no complete address, so a
 * test can see that nothing comes from another server. */
const JPEG_XMP = ["ns.adobe.com/xap/1.0/\0", "ns.adobe.com/xmp/extension/\0"];
const BEFORE_MARK = 7;
/** The names of a place in XMP. In UTF-16 and UTF-32, the text has zeros between the letters. */
const XMP_PLACE = new RegExp(["GPSLatitude", "GPSLongitude", "GPSDest"].map((name) => [...name].join("\\0{0,3}")).join("|"), "i");

/** Each byte becomes one sign. Those above 127 can become another one, so no code below compares them. */
const textOf = (bytes) => new TextDecoder("latin1").decode(bytes);
const viewOf = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);

/** Counts the bytes that the check of one file reads, over all its parts. Too many throw a RangeError. */
export class Count {
  read = 0;

  add(bytes) {
    this.read += bytes;
    if (this.read > MOST_READ) throw new RangeError("too long");
  }
}

/** Says if EXIF has a position. Some cameras always write the list for it, also without a position. A wrong
 * number throws a RangeError. */
function exifHasPlace(bytes, count) {
  const start = textOf(bytes.subarray(0, 6)) === "Exif\0\0" ? 6 : 0;
  const view = viewOf(bytes.subarray(start));
  const order = view.getUint16(0);
  if (order !== 0x4949 && order !== 0x4d4d) throw new RangeError("no EXIF");
  const isSmall = order === 0x4949;
  const tag = (field) => view.getUint16(field, isSmall);
  const some = (list, isIt) => {
    const end = list + 2 + view.getUint16(list, isSmall) * FIELD;
    for (let field = list + 2; field < end; field += FIELD) {
      count.add(FIELD);
      if (isIt(field)) return true;
    }
    return false;
  };
  return some(view.getUint32(4, isSmall), (field) => tag(field) === EXIF_GPS
    && some(view.getUint32(field + 8, isSmall), (one) => POSITIONS.includes(tag(one))));
}

function xmpHasPlace(bytes, count) {
  count.add(bytes.length);
  return XMP_PLACE.test(textOf(bytes));
}

/** The parts of a JPEG before its pixels. */
function* jpegParts(bytes, count) {
  const view = viewOf(bytes);
  for (let at = 2; ;) {
    count.add(START);
    if (view.getUint8(at) !== 0xff) throw new RangeError("no marker");
    const marker = view.getUint8(at + 1);
    if (marker === 0xff) {
      at++;
      continue;
    }
    if (marker === 0xda) return;
    const size = view.getUint16(at + 2);
    const part = bytes.subarray(at + 4, at + 2 + size);
    if (marker === 0xe1) {
      const text = textOf(part.subarray(0, 40));
      if (text.startsWith("Exif\0")) yield exifHasPlace(part, count);
      else if (JPEG_XMP.some((name) => text.startsWith(name, BEFORE_MARK))) yield xmpHasPlace(part, count);
    }
    at += 2 + size;
  }
}

function* pngParts(bytes, count) {
  const view = viewOf(bytes);
  for (let at = 8; ;) {
    count.add(START);
    const size = view.getUint32(at);
    const name = textOf(bytes.subarray(at + 4, at + 8));
    const part = bytes.subarray(at + 8, at + 8 + size);
    if (name === "IEND") return;
    if (name === "eXIf") yield exifHasPlace(part, count);
    if (["iTXt", "tEXt", "zTXt"].includes(name)) {
      const start = textOf(part.subarray(0, 40));
      const isXmp = start.startsWith(XMP_NAME);
      const isPacked = name === "zTXt" || part[XMP_NAME.length] !== 0;
      // The page does not unpack a text, and does not read the old form with hexadecimal digits.
      if (start.startsWith("Raw profile type") || (isXmp && isPacked)) throw new RangeError("packed");
      if (isXmp) yield xmpHasPlace(part, count);
    }
    at += 12 + size;
  }
}

function* webpParts(bytes, count) {
  const view = viewOf(bytes);
  if (8 + view.getUint32(4, true) > bytes.length) throw new RangeError("cut");
  for (let at = 12; at < bytes.length;) {
    count.add(START);
    const name = textOf(bytes.subarray(at, at + 4));
    const size = view.getUint32(at + 4, true);
    const part = bytes.subarray(at + 8, at + 8 + size);
    if (part.length < size) throw new RangeError("cut");
    if (name === "EXIF") yield exifHasPlace(part, count);
    if (name === "XMP ") yield xmpHasPlace(part, count);
    at += 8 + size + (size % 2);
  }
}

function partsOf(bytes, count) {
  const start = textOf(bytes.subarray(0, 12));
  if (bytes[0] === 0xff && bytes[1] === 0xd8) return jpegParts(bytes, count);
  if (bytes[0] === 0x89 && start.startsWith("PNG\r\n\x1a\n", 1)) return pngParts(bytes, count);
  if (/^RIFF....WEBP$/s.test(start)) return webpParts(bytes, count);
  return null;
}

/**
 * Returns "found", "none" when all the parts that this page knows have no place, or "unknown" when it
 * cannot read all of them: another kind of file, a damaged one, or one with more than `MOST_READ` to read.
 */
export function placeIn(bytes, count = new Count()) {
  const parts = partsOf(bytes, count);
  if (!parts) return "unknown";
  try {
    for (const hasPlace of parts) if (hasPlace) return "found";
    return "none";
  } catch (error) {
    if (error instanceof RangeError) return "unknown";
    throw error;
  }
}

/** What the page says about each result. No text may read as "this file has no place". */
export const PLACE_TEXTS = {
  found: "This photo contains the place where it was made. Everybody who can read this record can find it out.",
  none: "The page found no place in the EXIF and XMP data of this file. The file can still have one somewhere else.",
  unknown: "This file may contain the place where it was made. The page cannot check this file completely.",
};
