// Writes what the JavaScript of version 1.1.2 makes of random documents, for tests/parity.rs.
// node parity.js <folder with the old ui scripts> <output.json> <scratch folder>
const fs = require('fs'), path = require('path'), {execFileSync} = require('child_process');
const [ui, output, scratch] = process.argv.slice(2);
const read = name => fs.readFileSync(path.join(ui, name), 'utf8').replace(/<\/script/g, '<\\/script');
function run() {
  const M = MindLiteModel, L = MindLiteLayout, F = MindLiteFormats;
  let s = 12345;
  const rnd = n => { s = Math.imul(s ^ s >>> 15, 2246822519) + 0x9e3779b9 | 0; return ((s ^ s >>> 13) >>> 0) % n; };
  const words = ['想法', 'plan', '把复杂的事情拆成简单的几步，再逐一完成它们', 'a & b < "c"', "it's", '第一行\n第二行', '', 'x\ty', '😀 emoji', 'The quick brown fox jumps over the lazy dog again'];
  let seq = 0;
  const make = depth => {
    const n = {id: 'k' + ++seq, text: words[rnd(words.length)], children: []};
    if (depth === 1 && !rnd(4)) n.side = rnd(2) ? 'left' : 'right';
    for (const k of ['bold', 'italic', 'underline', 'done', 'collapsed']) if (!rnd(k === 'collapsed' ? 9 : 5)) n[k] = true;
    if (depth < 5) for (let i = rnd(depth ? 4 : 9); i > 0; i--) n.children.push(make(depth + 1));
    return n;
  };
  const docs = [], pick = a => a[rnd(a.length)];
  for (let i = 0; i < 400; i++) {
    seq = i * 1000;
    const raw = {version: 1, root: make(0), layout: pick(['auto', 'right', 'left', 'down', 'both']), line: pick(['rounded', 'curve']), colorMode: pick(['single', 'branch', 'random']), color: pick(['#6F90CF', '#e45b4a', '#30333B'])};
    if (rnd(2)) raw.title = '标题 & ' + i;
    const doc = M.normalize(raw), g = L.layoutTree(doc.root, doc.layout), previews = [];
    for (let j = 0; j < 6 && g.nodes.length > 2; j++) {
      const drag = pick(g.nodes.slice(1)), ids = new Set();
      M.walk(M.find(doc.root, drag.id), n => ids.add(n.id));
      const free = g.nodes.filter(n => !ids.has(n.id)), target = pick(free), placement = target.parentId ? pick(['child', 'before', 'after']) : 'child', anchor = pick([-1, 0, 1]);
      const moving = g.nodes.filter(n => ids.has(n.id)).map(n => ({...n, x: n.x + rnd(200) - 100, y: n.y + rnd(200) - 100}));
      const r = L.insertionPreview(moving, g.nodes, ids, target.id, doc.layout, placement, anchor);
      previews.push({ids: [...ids], target: target.id, placement, anchor, moving, incoming: r.incoming, displaced: [...r.displaced.values()]});
    }
    docs.push({doc, nodes: g.nodes, mm: F.toMM(doc), svg: F.svg(doc).text, previews});
  }
  const node = (inner, attrs = '') => `<map version="1.0.1"><node ID="r" TEXT="root"${attrs}>${inner}</node></map>`;
  const files = [
    node(''), node('<node ID="a" TEXT="l" POSITION="left"/><node ID="b" TEXT="r" POSITION="right"/>'), node('<node ID="a" TEXT="l" POSITION="left"/>'),
    node('<node ID="a"><richcontent TYPE="NODE"><html><head/><body><p>one</p><p>two <b>bold</b></p></body></html></richcontent></node>'),
    node('<node ID="a"><richcontent TYPE="NODE"><html><body>plain</body></html></richcontent></node>'), node('<node ID="a"><richcontent TYPE="NOTE">note</richcontent></node>'),
    node('<node ID="a" TEXT="x"><icon BUILTIN="button_ok"/></node>'), node('<node ID="a" TEXT="x"><icon BUILTIN="idea"/></node>'), node('<node ID="a" TEXT="x"><font NAME="SansSerif" SIZE="12" BOLD="true"/></node>'),
    node('<node ID="a" TEXT="x" LINK="http://a"/>'), node('', ' CREATED="1" FOLDED="true"'), node('<node ID="a" TEXT="1&#10;2&amp;&#x4e2d;"/>'),
    '<map ML_LAYOUT="down" ML_LINE="curve" ML_COLOR_MODE="random" ML_COLOR="#123456" ML_TITLE=" t "><node ID="r" TEXT=""><node ID="a" TEXT="b" POSITION="left" ML_SIDE="left"/></node></map>',
    '<map ML_LAYOUT="odd" ML_COLOR="red"><node ID="r" TEXT="x"/></map>', '<map/>', '<nap/>', '<map><node></map>', '<!DOCTYPE a><map/>', '<map xmlns:q="u"><node ID="r" TEXT="x" q:z="1"/></map>', '\uFEFF<?xml version="1.0"?>\n<map><!-- c --><node ID="r" TEXT="x"/></map>',
  ].map(xml => { try { const doc = F.parse(xml, 'mm'); return {xml, doc: M.clone(doc), copy: doc.requiresCopy}; } catch (e) { return {xml, error: e.message}; } });
  return {docs, files};
}
const stub = `CanvasRenderingContext2D.prototype.measureText=function(t){const f=+/([\\d.]+)px/.exec(this.font)[1],b=/\\b(700|bold)\\b/.test(this.font)?.25:0;let w=0;for(const c of t)w+=(c.codePointAt(0)>255?f:f*.5)+b;return {width:w}};`;
const page = path.join(scratch, 'parity.html');
fs.writeFileSync(page, `<!doctype html><meta charset="utf-8"><body><script>${stub}</script>${['icons.js', 'scenes.js', 'model.js', 'layout.js', 'formats.js'].map(f => `<script>${read(f)}</script>`).join('')}<script>let r;try{r=JSON.stringify((${run})())}catch(e){r='FAIL '+e.stack}const b=new TextEncoder().encode(r);let t='';for(let i=0;i<b.length;i+=8192)t+=String.fromCharCode(...b.subarray(i,i+8192));document.body.textContent='@@'+btoa(t)+'@@';</script>`);
const dom = execFileSync('D:\\Program\\CentBrowser\\chrome.exe', ['--headless=new', '--disable-gpu', '--no-first-run', '--user-data-dir=' + path.join(scratch, 'parity-profile'), '--dump-dom', 'file:///' + page.replace(/\\/g, '/')], {maxBuffer: 1 << 28, stdio: ['ignore', 'pipe', 'ignore'], timeout: 60000}).toString();
const text = Buffer.from(/@@([^@]*)@@/.exec(dom)[1], 'base64').toString();
if (text.startsWith('FAIL')) throw Error(text);
fs.writeFileSync(output, text);
const r = JSON.parse(text);
console.log(`${r.docs.length} documents, ${r.files.length} files, ${text.length >> 20} MB`);