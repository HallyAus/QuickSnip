// Optional artwork tool. Supply sharp via Node to regenerate the checked in icon.
// The normal Rust build requires neither Node nor sharp.
const sharp = require('sharp');
const { readFileSync, writeFileSync } = require('node:fs');
const path = require('node:path');

async function makeIcon() {
    const base = path.join(__dirname, '../assets/QuickSnip');
    const source = readFileSync(base + '.svg');
    const sizes = [16, 20, 24, 28, 32, 40, 48, 64, 96, 128, 256];
    const header = Buffer.alloc(6 + 16 * sizes.length);
    header.writeUInt16LE(1, 2); // ICO
    header.writeUInt16LE(sizes.length, 4);
    const frames = [header];
    let offset = header.length;
    for (const [i, size] of sizes.entries()) {
        const frame = await sharp(source, { density: 288 })
            .resize(size, size).png().toBuffer();
        const start = 6 + i * 16;
        header[start] = header[start + 1] = size % 256;
        header.writeUInt16LE(1, start + 4);
        header.writeUInt16LE(32, start + 6);
        header.writeUInt32LE(frame.length, start + 8);
        header.writeUInt32LE(offset, start + 12);
        frames.push(frame);
        offset += frame.length;
    }
    writeFileSync(base + '.ico', Buffer.concat(frames));
}
makeIcon().catch(error => {
    console.error(error);
    process.exitCode = 1;
});
