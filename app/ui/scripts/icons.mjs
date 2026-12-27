// SPDX-License-Identifier: Apache-2.0

// Draws the icon of the program from its SVG sources in app/icons. Run with `npm run icons` after changing one; the
// results are kept in the repository, so building the program does not need this step. The tray icons are drawn by the
// program itself, from the state of the pad.

import { readFileSync, writeFileSync } from "node:fs";
import { Resvg } from "@resvg/resvg-js";

const folder = new URL("../../icons/", import.meta.url);

const render = (name, size) =>
  new Resvg(readFileSync(new URL(name, folder), "utf8"), { fitTo: { mode: "width", value: size } }).render();

const save = (name, data) => {
  writeFileSync(new URL(name, folder), data);
  console.log(`${name}: ${data.length} bytes`);
};

/** 32-bit bitmap as it is stored inside icons: bottom row first, then a 1-bit mask. */
function bitmap(image) {
  const { width, height, pixels } = image;
  const header = Buffer.alloc(40);
  header.writeUInt32LE(40, 0);
  header.writeInt32LE(width, 4);
  header.writeInt32LE(height * 2, 8); // colour and mask together
  header.writeUInt16LE(1, 12);
  header.writeUInt16LE(32, 14);

  const colours = Buffer.alloc(width * height * 4);
  const maskStride = Math.ceil(width / 32) * 4;
  const mask = Buffer.alloc(maskStride * height);
  for (let y = 0; y < height; y++) {
    const row = height - 1 - y;
    for (let x = 0; x < width; x++) {
      const from = (y * width + x) * 4;
      const to = (row * width + x) * 4;
      const alpha = pixels[from + 3];
      // The renderer multiplies colours by alpha, icons want them plain.
      const plain = (value) => (alpha === 0 ? 0 : Math.min(255, Math.round((value * 255) / alpha)));
      colours[to] = plain(pixels[from + 2]);
      colours[to + 1] = plain(pixels[from + 1]);
      colours[to + 2] = plain(pixels[from]);
      colours[to + 3] = alpha;
      if (alpha === 0) mask[row * maskStride + (x >> 3)] |= 0x80 >> (x & 7);
    }
  }
  return Buffer.concat([header, colours, mask]);
}

/** An .ico. Large icons are stored as PNG, the others as bitmaps. */
function container(entries) {
  const header = Buffer.alloc(6 + 16 * entries.length);
  header.writeUInt16LE(1, 2);
  header.writeUInt16LE(entries.length, 4);
  let offset = header.length;
  const images = entries.map(({ source, size }, index) => {
    const image = render(source, size);
    const data = size >= 256 ? image.asPng() : bitmap(image);
    const at = 6 + 16 * index;
    header.writeUInt8(size % 256, at);
    header.writeUInt8(size % 256, at + 1);
    header.writeUInt16LE(1, at + 4);
    header.writeUInt16LE(32, at + 6);
    header.writeUInt32LE(data.length, at + 8);
    header.writeUInt32LE(offset, at + 12);
    offset += data.length;
    return data;
  });
  return Buffer.concat([header, ...images]);
}

const appIcon = [16, 20, 24]
  .map((size) => ({ source: "icon-small.svg", size }))
  .concat([32, 40, 48, 64, 128, 256].map((size) => ({ source: "icon.svg", size })));
save("icon.ico", container(appIcon));
save("icon.png", render("icon.svg", 256).asPng());
