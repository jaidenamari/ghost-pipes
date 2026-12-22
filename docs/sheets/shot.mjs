// node shot.mjs sheet.html sheet.png [scale]  -> a picture of a sheet at its own size.
// Prints a list of what does not fit (text wider than its place, a thing outside the plate, or a thing past the edge of its band or rail): it should be [].
// Needs playwright-core and a Chromium. PLAYWRIGHT_CORE (module path) and CHROMIUM (executable path) say where, when they are not installed beside this file.
import { createRequire } from 'node:module';
import { resolve } from 'node:path';
const require = createRequire(import.meta.url);
const { chromium } = require(process.env.PLAYWRIGHT_CORE || 'playwright-core');
const [file, out, scale = 1] = process.argv.slice(2);
const browser = await chromium.launch(process.env.CHROMIUM ? { executablePath: process.env.CHROMIUM } : {});
const page = await browser.newPage({ viewport: { width: 1440, height: 940 }, deviceScaleFactor: +scale });
page.on('pageerror', (e) => console.log('ERR', String(e))); page.on('requestfailed', (r) => console.log('ERR', r.url()));
await page.goto('file://' + resolve(file)); await page.evaluate(() => document.fonts.ready); await page.waitForTimeout(300);
console.log(JSON.stringify(await page.evaluate(() => {
  const plate = document.querySelector('.plate').getBoundingClientRect(), say = (e, why) => `${why}: ${e.textContent.trim().replace(/\s+/g, ' ').slice(0, 40)}`;
  return [...document.querySelectorAll('.plate *:not(svg):not(svg *)')].flatMap((e) => {
    const r = e.getBoundingClientRect(), leaf = !e.children.length || [...e.children].every((c) => getComputedStyle(c).display === 'inline');
    if (leaf && e.scrollWidth > e.clientWidth + 1) return [say(e, 'too wide')];
    if (r.left < plate.left - 1 || r.top < plate.top - 1 || r.right > plate.right + 1 || r.bottom > plate.bottom + 1) return [say(e, 'outside the plate')];
    const cell = e.closest('.stage, .rail');   // a flex item can run past its band without any leaf being too wide
    if (cell && cell !== e && r.width && !e.matches('.moon')) {
      const c = cell.getBoundingClientRect(), s = getComputedStyle(cell);
      if (r.left < c.left + parseFloat(s.paddingLeft) - 3 || r.right > c.right - parseFloat(s.paddingRight) + 3) return [say(e, 'outside its band')];
    }
    return [];
  });
})));
await page.locator('.plate').screenshot({ path: out });
await browser.close();
