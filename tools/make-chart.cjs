// From the repository root, use Node and sharp to recreate the comparison.
const fs = require('node:fs');
const sharp = require('sharp');

function input(app, trial) {
    const file = 'benchmarks/v03/pair-' + app + '-' + trial + '.json';
    return JSON.parse(fs.readFileSync(file))[0].dim_ms;
}

function median(values) {
    values.sort((a, b) => a - b);
    const middle = Math.floor(values.length / 2);
    return (values[middle] + values[Math.floor((values.length - 1) / 2)]) / 2;
}

const trials = Array.from({ length: 6 }, (_, i) => [input('rust', i + 1), input('windows', i + 1)])
    .filter(pair => pair.every(Number.isFinite));
if (trials.length < 2) throw new Error('Insufficient comparable launches');
const [rust, win] = [0, 1].map(i => median(trials.map(pair => pair[i])));
const icon = fs.readFileSync('assets/QuickSnip.svg', 'utf8')
    .split('viewBox="0 0 128 128">')[1].split('</svg>')[0];
const white = '#f2f7fc', mint = '#62f2c3', sky = '#91baf9', muted = '#acbfd5';
let svg = '<svg xmlns="http://www.w3.org/2000/svg" width="1600" height="900" viewBox="0 0 1600 900">'
    + '<rect width="1600" height="900" fill="#0b1624"/>'
    + '<g transform="translate(92 68) scale(.56)">' + icon + '</g>';

function label(x, y, content, size, weight = 400, color = white, align = 'start') {
    svg += '<text x="' + x + '" y="' + y + '" font-family="Segoe UI, Arial, sans-serif" font-size="'
        + size + '" font-weight="' + weight + '" fill="' + color + '" text-anchor="' + align
        + '">' + content + '</text>';
}

label(189, 119, 'QuickSnip', 45, 700);
label(1508, 116, 'RUST   /   WINDOWS 11', 28, 600, muted, 'end');
label(90, 256, 'How quickly can I start a snip?', 84, 700);
label(94, 323, 'Median time from launch to the first dimmed screen pixel', 39, 400, muted);
for (const [i, name, n, color] of [[0, 'QuickSnip 0.3.0', rust, mint], [1, 'Microsoft Snipping Tool', win, sky]]) {
    const y = 436 + i * 158;
    label(94, y, name, 40, 600);
    label(1506, y, Math.round(n).toLocaleString('en-US') + ' ms', 57, 700, color, 'end');
    for (const [width, fill] of [[1412, '#1b3147'], [1412 * n / Math.max(rust, win), color]]) {
        svg += '<rect x="94" y="' + (y + 28) + '" width="' + width
            + '" height="38" rx="9" fill="' + fill + '"/>';
    }
}
svg += '<path d="M94 729H1506" stroke-width="2" stroke="#27405a"/>';
label(94, 793, trials.length + ' paired launches on one PC. Both apps started closed.', 32, 600);
label(94, 842, 'Different Windows launch paths. Keyboard and clipboard time excluded.', 28, 400, muted);
label(1506, 791, 'github.com/HallyAus/QuickSnip', 30, 600, mint, 'end');
svg += '</svg>';
sharp(Buffer.from(svg)).png().toFile('assets/comparison.png')
    .then(() => console.log('Median milliseconds', { rust, win }));
