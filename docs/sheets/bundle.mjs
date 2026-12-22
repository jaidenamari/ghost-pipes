// node bundle.mjs sheet.html out.html  -> the sheet as one file, style and letters inside, for attaching
import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';

const kit = dirname(fileURLToPath(import.meta.url));
const [file, out] = process.argv.slice(2);
if (!file || !out) { console.error('usage: node bundle.mjs sheet.html out.html'); process.exit(2); }

const stop = (mark) => { console.error(`bundle: expected ${mark}`); process.exit(1); };
// The sheet may sit in another project and reach the kit by a longer path: any link that ends in sheet.css is the one.
const link = /<link rel="stylesheet" href="[^"]*sheet\.css">/, fonts = "@import url('kit/fonts.css');", cozette = "url('kit/CozetteVector.woff2')";
const html = readFileSync(file, 'utf8');
let css = readFileSync(join(kit, 'sheet.css'), 'utf8');
if (!link.test(html)) stop('a <link rel="stylesheet" href="…sheet.css">');
for (const mark of [fonts, cozette]) if (!css.includes(mark)) stop(mark);

// Function replacers, so a "$" in the inlined text is never read as a pattern.
css = css.replace(fonts, () => readFileSync(join(kit, 'kit/fonts.css'), 'utf8'))
  .replace(cozette, () => `url(data:font/woff2;base64,${readFileSync(join(kit, 'kit/CozetteVector.woff2')).toString('base64')})`);
writeFileSync(out, html.replace(link, () => `<style>\n${css}</style>`));
