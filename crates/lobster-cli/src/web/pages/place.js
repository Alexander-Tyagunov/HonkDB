// Looks for the place where a photo was made, before the photo goes to the server.
//
// It reads the EXIF and XMP data of JPEG, PNG and WebP files, and changes nothing. A program can write
// the place somewhere else, so "none" never means that a file has no place.

/** The most parts of one file. */
const MOST_PARTS = 100_000;
const EXIF_GPS = 0x8825;
/** The latitude and longitude of the photo, and those of what it shows. */
const POSITIONS = [2, 4, 20, 22];
const XMP_NAME = "XML:com.adobe.xmp\0";
/** The marks of XMP in a JPEG, after their "http:" and two slashes. A page has no complete address, so a
 * test can see that nothing comes from another server. */
const JPEG_XMP = ["ns.adobe.com/xap/1.0/\0", "ns.adobe.com/xmp/extension/\0"];
const BEFORE_MARK = 7;

/** Each byte becomes one sign. Those above 127 can become another one, so no code below compares them. */
const textOf = (bytes) => new TextDecoder("latin1").decode(bytes);
const viewOf = (bytes) => new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);

/** Says if EXIF has a position. Some cameras always write the list for it, also without a position. A wrong
 * number throws a RangeError. */
function exifHasPlace(bytes) {
  const start = textOf(bytes.subarray(0, 6)) === "Exif\0\0" ? 6 : 0;
  const view = viewOf(bytes.subarray(start));
  const order = view.getUint16(0);
  if (order !== 0x4949 && order !== 0x4d4d) throw new RangeError("no EXIF");
  const isSmall = order === 0x4949;
  const fields = (list) => Array.from({ length: view.getUint16(list, isSmall) }, (_, i) => list + 2 + i * 12);
  const tag = (field) => view.getUint16(field, isSmall);
  return fields(view.getUint32(4, isSmall)).filter((field) => tag(field) === EXIF_GPS)
    .some((field) => fields(view.getUint32(field + 8, isSmall)).some((one) => POSITIONS.includes(tag(one))));
}

/** The text can be UTF-16, and then it has zeros between the letters. */
const xmpHasPlace = (bytes) => /GPS(Latitude|Longitude|Dest)/i.test(textOf(bytes).replaceAll("\0", ""));

/** The parts of a JPEG before its pixels. */
function* jpegParts(bytes) {
  const view = viewOf(bytes);
  for (let at = 2, i = 0; i < MOST_PARTS; i++) {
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
      if (text.startsWith("Exif\0")) yield exifHasPlace(part);
      else if (JPEG_XMP.some((name) => text.startsWith(name, BEFORE_MARK))) yield xmpHasPlace(part);
    }
    at += 2 + size;
  }
  throw new RangeError("too many parts");
}

function* pngParts(bytes) {
  const view = viewOf(bytes);
  for (let at = 8, i = 0; i < MOST_PARTS; i++) {
    const size = view.getUint32(at);
    const name = textOf(bytes.subarray(at + 4, at + 8));
    const part = bytes.subarray(at + 8, at + 8 + size);
    if (name === "IEND") return;
    if (name === "eXIf") yield exifHasPlace(part);
    if (["iTXt", "tEXt", "zTXt"].includes(name)) {
      const start = textOf(part.subarray(0, 40));
      const isXmp = start.startsWith(XMP_NAME);
      // The page does not unpack a text, and does not read the old form with hexadecimal digits.
      if (start.startsWith("Raw profile type") || (isXmp && part[XMP_NAME.length] !== 0)) throw new RangeError("packed");
      if (isXmp) yield xmpHasPlace(part);
    }
    at += 12 + size;
  }
  throw new RangeError("too many parts");
}

function* webpParts(bytes) {
  const view = viewOf(bytes);
  for (let at = 12, i = 0; at < bytes.length; i++) {
    if (i === MOST_PARTS) throw new RangeError("too many parts");
    const name = textOf(bytes.subarray(at, at + 4));
    const size = view.getUint32(at + 4, true);
    const part = bytes.subarray(at + 8, at + 8 + size);
    if (name === "EXIF") yield exifHasPlace(part);
    if (name === "XMP ") yield xmpHasPlace(part);
    at += 8 + size + (size % 2);
  }
}

function partsOf(bytes) {
  const start = textOf(bytes.subarray(0, 12));
  if (bytes[0] === 0xff && bytes[1] === 0xd8) return jpegParts(bytes);
  if (bytes[0] === 0x89 && start.startsWith("PNG\r\n\x1a\n", 1)) return pngParts(bytes);
  if (/^RIFF....WEBP$/s.test(start)) return webpParts(bytes);
  return null;
}

/**
 * Returns "found", "none" when all the parts that this page knows have no place, or "unknown" when it
 * cannot read them: another kind of file, or a damaged one.
 */
export function placeIn(bytes) {
  const parts = partsOf(bytes);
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
  unknown: "The page cannot check this file for the place where it was made. It can contain one.",
};
