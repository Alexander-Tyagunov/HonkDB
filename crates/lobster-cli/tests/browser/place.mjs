// Tests of the check for the place in a photo. They need no browser and no program.

import assert from "node:assert/strict";
import { test } from "node:test";

import { PLACE_TEXTS, placeIn } from "../../src/web/pages/place.js";

const bytes = (...parts) => new Uint8Array(Buffer.concat(parts.map((part) => (
  typeof part === "string" ? Buffer.from(part, "latin1") : Buffer.from(part)))));

/** One list with the place, whose fields have the given tags. */
function exif(tags, isSmall = true) {
  const out = Buffer.alloc(8 + 2 + 12 + 4 + 2 + tags.length * 12);
  const [two, four] = isSmall ? ["writeUInt16LE", "writeUInt32LE"] : ["writeUInt16BE", "writeUInt32BE"];
  out.write(isSmall ? "II" : "MM");
  out[two](42, 2);
  out[four](8, 4);
  out[two](1, 8);
  out[two](0x8825, 10);
  out[four](26, 18);
  out[two](tags.length, 26);
  tags.forEach((tag, i) => out[two](tag, 28 + i * 12));
  return out;
}

const size = (number, method = "writeUInt32BE", length = 4) => {
  const out = Buffer.alloc(length);
  out[method](number);
  return out;
};
const segment = (marker, ...body) => {
  const content = bytes(...body);
  return bytes([0xff, marker], size(content.length + 2, "writeUInt16BE", 2), content);
};
const jpeg = (...segments) => bytes([0xff, 0xd8], ...segments, segment(0xda, "a"), "pixels GPSLatitude");
const chunk = (name, ...body) => bytes(size(bytes(...body).length), name, ...body, [0, 0, 0, 0]);
const png = (...chunks) => bytes([0x89], "PNG\r\n\x1a\n", chunk("IHDR", Buffer.alloc(13)), ...chunks, chunk("IEND"));
const part = (name, ...body) => {
  const content = bytes(...body);
  return bytes(name, size(content.length, "writeUInt32LE"), content, content.length % 2 ? [0] : []);
};
const webp = (...parts) => bytes("RIFF", [0, 0, 0, 0], "WEBP", ...parts);

const XMP = '<rdf:Description exif:GPSLatitude="52,30N"/>';
const WIDE = Buffer.from(XMP, "utf16le");
const APP = "http://ns.adobe.com/xap/1.0/\0";
const MORE = "http://ns.adobe.com/xmp/extension/\0";
const TEXT = "XML:com.adobe.xmp\0";

test("a photo with a place gives a warning", () => {
  for (const [name, file] of Object.entries({
    jpeg: jpeg(segment(0xe0, "JFIF"), segment(0xe1, "Exif\0\0", exif([1, 2]))),
    "the other order of bytes": jpeg(segment(0xe1, "Exif\0\0", exif([4], false))),
    "a filled marker": jpeg([0xff, 0xff], segment(0xe1, "Exif\0\0", exif([2]))),
    "jpeg with XMP": jpeg(segment(0xe1, APP, XMP)),
    "jpeg with wide XMP": jpeg(segment(0xe1, APP, WIDE)),
    "jpeg with more XMP": jpeg(segment(0xe1, MORE, "0".repeat(40), XMP)),
    png: png(chunk("eXIf", exif([2]))),
    "png after its pixels": png(chunk("IDAT", "a"), chunk("eXIf", exif([2]))),
    "png with XMP": png(chunk("iTXt", TEXT, [0, 0, 0, 0], XMP)),
    webp: webp(part("VP8 ", "abc"), part("EXIF", exif([2]))),
    "webp with a longer form of EXIF": webp(part("EXIF", "Exif\0\0", exif([2]))),
    "webp with XMP": webp(part("XMP ", XMP)),
  })) assert.equal(placeIn(file), "found", name);
});

test("a photo without a place has none in the parts that the page knows", () => {
  for (const [name, file] of Object.entries({
    jpeg: jpeg(segment(0xe0, "JFIF")),
    // Some cameras write only the version of the list.
    "an empty list": jpeg(segment(0xe1, "Exif\0\0", exif([0]))),
    "other XMP": jpeg(segment(0xe1, APP, "<x:xmpmeta/>")),
    png: png(chunk("tEXt", "Comment\0GPSLatitude")),
    webp: webp(part("VP8 ", "abc")),
  })) assert.equal(placeIn(file), "none", name);
});

test("the page never says none for a file that it cannot read", () => {
  const good = jpeg(segment(0xe1, "Exif\0\0", exif([0])));
  const packed = png(chunk("iTXt", TEXT, [1, 0, 0, 0], "packed"));
  const old = png(chunk("zTXt", "Raw profile type exif\0"));
  const wrong = exif([2]);
  wrong.writeUInt32LE(0xffffffff, 4);
  for (const file of [bytes(""), bytes("%PDF-1.7"), bytes("\0\0\0\x18ftypheic"), bytes("<svg/>"), packed, old,
    jpeg(segment(0xe1, "Exif\0\0", wrong)), jpeg(segment(0xe1, "Exif\0\0", "text")), png().slice(0, -12)]) {
    assert.equal(placeIn(file), "unknown");
  }
  for (let end = 0; end < good.length - 23; end++) assert.equal(placeIn(good.slice(0, end)), "unknown", `cut at ${end}`);
  assert.match(PLACE_TEXTS.none, /can still have one/);
  assert.match(PLACE_TEXTS.unknown, /cannot check/);
});

test("random changes never stop the page", () => {
  let state = 1;
  const next = (most) => (state = (state * 48271) % 2147483647) % most;
  const files = [jpeg(segment(0xe1, "Exif\0\0", exif([2]))), png(chunk("eXIf", exif([2]))), webp(part("EXIF", exif([2])))];
  for (const file of files) {
    for (let i = 0; i < 20_000; i++) {
      const copy = file.slice(0, file.length - next(4));
      for (let k = 0; k <= next(4); k++) copy[next(copy.length)] = next(256);
      assert.ok(["found", "none", "unknown"].includes(placeIn(copy)));
    }
  }
});
