// Tests of the check for the place in a photo. They need no browser and no program.

import assert from "node:assert/strict";
import { test } from "node:test";

import { Count, MOST_READ, PLACE_TEXTS, placeIn } from "../../src/web/pages/place.js";

const bytes = (...parts) => new Uint8Array(Buffer.concat(parts.map((part) => (
  typeof part === "string" ? Buffer.from(part, "latin1") : Buffer.from(part)))));

/** One list with the place, whose fields have the given tags. `next` is the address of the list after the first. */
function exif(tags, isSmall = true, next = 0) {
  const out = Buffer.alloc(8 + 2 + 12 + 4 + 2 + tags.length * 12);
  const [two, four] = isSmall ? ["writeUInt16LE", "writeUInt32LE"] : ["writeUInt16BE", "writeUInt32BE"];
  out.write(isSmall ? "II" : "MM");
  out[two](42, 2);
  out[four](8, 4);
  out[two](1, 8);
  out[two](0x8825, 10);
  out[four](26, 18);
  out[four](next, 22);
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
const END = [0xff, 0xd9];
const jpeg = (...segments) => bytes([0xff, 0xd8], ...segments, segment(0xda, "a"), "pixels GPSLatitude", [0xff, 0, 0xff, 0xd0], END);
const chunk = (name, ...body) => bytes(size(bytes(...body).length), name, ...body, [0, 0, 0, 0]);
const png = (...chunks) => bytes([0x89], "PNG\r\n\x1a\n", chunk("IHDR", Buffer.alloc(13)), ...chunks, chunk("IEND"));
const part = (name, ...body) => {
  const content = bytes(...body);
  return bytes(name, size(content.length, "writeUInt32LE"), content, content.length % 2 ? [0] : []);
};
const webp = (...parts) => {
  const content = bytes("WEBP", ...parts);
  return bytes("RIFF", size(content.length, "writeUInt32LE"), content);
};
/** The answer for a file, and the bytes that the check read for it. */
const check = (file) => {
  const count = new Count();
  return [placeIn(file, count), count.read];
};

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
    "webp with XMP in UTF-32": webp(part("XMP ", Buffer.from([...XMP].join("\0\0\0")))),
  })) assert.equal(placeIn(file), "found", name);
});

test("a photo without a place has none in the parts that the page knows", () => {
  for (const [name, file] of Object.entries({
    jpeg: jpeg(segment(0xe0, "JFIF")),
    "a jpeg with more scans": jpeg(segment(0xda, "a"), "pixels", segment(0xc4, "table")),
    // Some cameras write only the version of the list.
    "an empty list": jpeg(segment(0xe1, "Exif\0\0", exif([0]))),
    "other XMP": jpeg(segment(0xe1, APP, "<x:xmpmeta/>")),
    png: png(chunk("tEXt", "Comment\0GPSLatitude")),
    webp: webp(part("VP8 ", "abc")),
  })) assert.equal(placeIn(file), "none", name);
});

/** EXIF without a place in its first list, and with the list of `exif(tags)` as its second one. */
function second(tags) {
  const out = Buffer.concat([exif([0], true, 40), exif(tags).subarray(8)]);
  // The fields of the second list have addresses from the start of the EXIF.
  out.writeUInt32LE(58, 50);
  return out;
}

test("a place in the second list or in the key of a text is found", () => {
  for (const [name, file] of Object.entries({
    jpeg: jpeg(segment(0xe1, "Exif\0\0", second([2]))),
    png: png(chunk("eXIf", second([4]))),
    webp: webp(part("EXIF", second([2]))),
    tEXt: png(chunk("tEXt", "exif:GPSLatitude\0" + "52,30N")),
    zTXt: png(chunk("zTXt", "exif:GPSLongitude\0\0packed")),
    iTXt: png(chunk("iTXt", "GPSDestLatitude\0\0\0\0\0" + "52,30N")),
    "a plain XMP text": png(chunk("tEXt", TEXT, XMP)),
  })) assert.equal(placeIn(file), "found", name);
  assert.equal(placeIn(jpeg(segment(0xe1, "Exif\0\0", second([0])))), "none");
});

test("a file with parts that the page does not read is unknown, but a place in the others wins", () => {
  const none = segment(0xe1, "Exif\0\0", exif([0]));
  const place = segment(0xe1, "Exif\0\0", exif([2]));
  const half = XMP.indexOf("titude");
  const damaged = exif([0], true, 5000);
  const withLoop = exif([0], true, 8);
  const cases = {
    "more XMP": [segment(0xe1, APP, "<x:xmpmeta/>"), segment(0xe1, MORE, "0".repeat(40), "text")],
    "XMP in two segments": [segment(0xe1, APP, XMP.slice(0, half)), segment(0xe1, APP, XMP.slice(half))],
    "more pictures": [segment(0xe2, "MPF\0", "II")],
    "a wrong second list": [segment(0xe1, "Exif\0\0", damaged)],
    "a list that comes again": [segment(0xe1, "Exif\0\0", withLoop)],
  };
  for (const [name, parts] of Object.entries(cases)) {
    assert.equal(placeIn(jpeg(none, ...parts)), "unknown", name);
    assert.equal(placeIn(jpeg(place, ...parts)), "found", name);
    if (name !== "a list that comes again") assert.equal(placeIn(jpeg(...parts, place)), "found", `${name} first`);
  }
  for (const marker of [0x01, 0xd0, 0xd7, 0xd8, 0xd9]) {
    assert.equal(placeIn(jpeg([0xff, marker], none)), "unknown", `marker ${marker}`);
    assert.equal(placeIn(jpeg(place, [0xff, marker])), "found", `marker ${marker}`);
  }
  assert.equal(placeIn(jpeg([0xff, 0xe0, 0, 0], none)), "unknown");
  const old = chunk("tEXt", "Raw profile type exif\0");
  assert.equal(placeIn(png(old)), "unknown");
  assert.equal(placeIn(png(old, chunk("eXIf", exif([2])))), "found");
  assert.equal(placeIn(png(chunk("tEXt", "k".repeat(90)))), "unknown");
});

test("data after the end of a picture is unknown, but a place before it wins", () => {
  const more = jpeg(segment(0xe1, "Exif\0\0", exif([2])));
  for (const end of [more, bytes("a"), bytes([0])]) {
    assert.equal(placeIn(bytes(jpeg(), end)), "unknown");
    assert.equal(placeIn(bytes(png(), end)), "unknown");
    assert.equal(placeIn(bytes(webp(part("VP8 ", "abcd")), end)), "unknown");
    assert.equal(placeIn(bytes("GIF89a", end)), "unknown");
    assert.equal(placeIn(bytes(more, end)), "found");
    assert.equal(placeIn(bytes(png(chunk("eXIf", exif([2]))), end)), "found");
    assert.equal(placeIn(bytes(webp(part("EXIF", exif([2]))), end)), "found");
  }
});

test("the page never says none for a file that it cannot read", () => {
  const good = jpeg(segment(0xe1, "Exif\0\0", exif([0])));
  const packed = png(chunk("iTXt", TEXT, [1, 0, 0, 0], "packed"));
  const old = png(chunk("zTXt", "Raw profile type exif\0"));
  const packedText = png(chunk("zTXt", TEXT, [0], "packed"));
  const wrong = exif([2]);
  wrong.writeUInt32LE(0xffffffff, 4);
  for (const file of [bytes(""), bytes("%PDF-1.7"), bytes("\0\0\0\x18ftypheic"), bytes("<svg/>"), packed, old, packedText,
    jpeg(segment(0xe1, "Exif\0\0", wrong)), jpeg(segment(0xe1, "Exif\0\0", "text")), png().slice(0, -12)]) {
    assert.equal(placeIn(file), "unknown");
  }
  for (let end = 0; end < good.length; end++) assert.equal(placeIn(good.slice(0, end)), "unknown", `cut at ${end}`);
  const whole = webp(part("VP8 ", "abcd"), part("EXIF", exif([0])));
  assert.equal(placeIn(whole), "none");
  for (let end = 0; end < whole.length; end++) assert.equal(placeIn(whole.slice(0, end)), "unknown", `WebP cut at ${end}`);
  assert.match(PLACE_TEXTS.none, /can still have one/);
  assert.match(PLACE_TEXTS.unknown, /^This file may contain the place where it was made\./);
});

/** EXIF whose first list has `lists` fields, and each one names the same second list of `fields` fields. */
function lists(lists, fields) {
  const second = 10 + lists * 12;
  const out = Buffer.alloc(second + 2 + fields * 12);
  out.write("II");
  out.writeUInt32LE(8, 4);
  out.writeUInt16LE(lists, 8);
  for (let i = 0; i < lists; i++) {
    out.writeUInt16LE(0x8825, 10 + i * 12);
    out.writeUInt32LE(second, 18 + i * 12);
  }
  out.writeUInt16LE(fields, second);
  return out;
}

test("the check of one file reads a fixed number of bytes at most", () => {
  const long = " ".repeat(65_000);
  const times = (count, one) => Buffer.concat(Array(count).fill(one));
  const text = chunk("iTXt", TEXT, [0, 0, 0, 0], long);
  for (const [name, file] of Object.entries({
    png: png(chunk("eXIf", lists(20_000, 20_000))),
    jpeg: jpeg(segment(0xe1, "Exif\0\0", lists(2_700, 2_700))),
    webp: webp(part("EXIF", lists(20_000, 20_000))),
    "many parts with EXIF": jpeg(times(200, segment(0xe1, "Exif\0\0", lists(80, 80)))),
    "png with many texts": png(times(130, text)),
    "jpeg with many texts": jpeg(times(130, segment(0xe1, APP, long))),
    "webp with many texts": webp(times(130, part("XMP ", long))),
    "one long text": webp(part("XMP ", Buffer.alloc(MOST_READ + 1))),
    "texts and EXIF together": png(times(100, text), chunk("eXIf", lists(400, 400))),
    "many small chunks": png(times(180_000, chunk("abcd"))),
    "many small segments": jpeg(times(180_000, segment(0xe0))),
    "many small parts": webp(times(180_000, part("abcd"))),
    "a long filler": bytes([0xff, 0xd8], Buffer.alloc(200_000, 0xff)),
  })) {
    const [place, read] = check(file);
    assert.equal(place, "unknown", name);
    // The count stops at the first step above the limit, before it reads.
    assert.ok(read > MOST_READ && read <= MOST_READ + 65_536, `${name}: ${read}`);
  }
});

test("a place after the limit is unknown, and one before it is found", () => {
  const long = chunk("iTXt", TEXT, [0, 0, 0, 0], Buffer.alloc(MOST_READ, 32));
  const place = chunk("eXIf", exif([2]));
  assert.equal(placeIn(png(long, place)), "unknown");
  assert.equal(placeIn(png(place, long)), "found");
});

test("a large photo needs few steps", () => {
  const pixels = Buffer.alloc(20 * 2 ** 20, 0x55);
  const photo = (tags) => [
    bytes(jpeg(segment(0xe0, "JFIF"), segment(0xe1, "Exif\0\0", exif(tags)), segment(0xe1, APP, " ".repeat(20_000))).slice(0, -2),
      pixels, END),
    png(chunk("eXIf", exif(tags)), ...Array(320).fill(chunk("IDAT", pixels.subarray(0, 65_536)))),
    webp(part("VP8 ", pixels), part("EXIF", exif(tags))),
  ];
  for (const [tags, expected] of [[[0, 1, 2, 3, 4], "found"], [[0, 29], "none"]]) {
    for (const file of photo(tags)) {
      const [place, read] = check(file);
      assert.equal(place, expected);
      // Only the pixels of a JPEG have no length.
      assert.ok(read < MOST_READ / (file[0] === 0xff ? 1.5 : 100), `${read}`);
    }
  }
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
