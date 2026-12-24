'use strict';
(() => {
  const $ = id => document.getElementById(id);
  const editor = $('flow-editor'), canvas = $('flow-canvas'), world = $('flow-world');
  const nodes = $('flow-nodes'), lines = $('flow-lines').querySelector('g');
  const shapes = {
    terminal: ['开始', 'M24 3 Q3 3 3 50 Q3 97 25 97 L75 97 Q97 97 97 50 Q97 3 76 3 Z'],
    process: ['步骤', 'M8 3 Q3 3 3 10 L3 90 Q3 97 10 97 L90 97 Q97 97 97 90 L97 10 Q97 3 90 3 Z'],
    decision: ['判断', 'M50 3 L97 50 L50 97 L3 50 Z'],
  };
  const sides = {top:[0,-1,'上'], right:[1,0,'右'], bottom:[0,1,'下'], left:[-1,0,'左']};
  const opposite = {top:'bottom', right:'left', bottom:'top', left:'right'};
  const storageKey = 'mindlite.flowchart.v1';
  const history = [], redo = [];
  const guides = $('flow-guides'), marquee = $('flow-marquee'), arrange = editor.querySelector('.flow-arrange');
  const svgNS = 'http://www.w3.org/2000/svg';
  let chart = {nodes:[], edges:[]}, selection = new Set(), tool = 'select', gesture, space = false, editing;
  let view = {x:0,y:0,z:1};
  let lastClick;
  const id = () => globalThis.crypto?.randomUUID?.() ?? Array.from(crypto.getRandomValues(new Uint32Array(4))).join('-');
  const find = key => chart.nodes.find(node => node.id === key);
  const selectedNodes = () => chart.nodes.filter(node => selection.has(node.id));
  const only = key => { selection = new Set(key ? [key] : []); };
  const box = n => ({l:n.x-n.w/2, r:n.x+n.w/2, t:n.y-n.h/2, b:n.y+n.h/2, cx:n.x, cy:n.y});
  const bounds = list => {
    const bs = list.map(box), l = Math.min(...bs.map(b => b.l)), r = Math.max(...bs.map(b => b.r));
    const t = Math.min(...bs.map(b => b.t)), b = Math.max(...bs.map(b => b.b));
    return {l, r, t, b, cx:(l+r)/2, cy:(t+b)/2};
  };
  const shift = (b, dx, dy) => ({l:b.l+dx, r:b.r+dx, t:b.t+dy, b:b.b+dy, cx:b.cx+dx, cy:b.cy+dy});
  // Axis descriptors: main-axis start/mid/end and cross-axis start/end.
  const axes = {x:{a:'l', m:'cx', b:'r', ca:'t', cb:'b'}, y:{a:'t', m:'cy', b:'b', ca:'l', cb:'r'}};
  const crosses = (o, k, q) => o[k.ca] < q[k.cb] && o[k.cb] > q[k.ca];

  // Nearest static neighbours of `q` along an axis that overlap it on the cross axis.
  function neighbours(q, others, k) {
    let before, after;
    for (const o of others) {
      if (!crosses(o, k, q)) continue;
      if (o[k.m] < q[k.m] && o[k.b] <= q[k.m] && (!before || o[k.b] > before[k.b])) before = o;
      if (o[k.m] > q[k.m] && o[k.a] >= q[k.m] && (!after || o[k.a] < after[k.a])) after = o;
    }
    return {before, after};
  }

  // Gaps between adjacent static nodes along an axis.
  function gapsOf(others, k) {
    const list = [];
    for (const a of others) {
      let next;
      for (const o of others) {
        if (o !== a && o[k.a] >= a[k.b] && crosses(o, k, a) && (!next || o[k.a] < next[k.a])) next = o;
      }
      if (next) list.push({from:a, to:next, gap:next[k.a]-a[k.b]});
    }
    return list;
  }

  function snapAxis(q, others, k, gaps, limit) {
    // Equal-spacing candidates get a slight preference over plain edge alignment.
    let best = {d:0, score:Infinity};
    const offer = (d, weight = 1) => {
      if (Math.abs(d) <= limit && Math.abs(d)*weight < best.score) best = {d, score:Math.abs(d)*weight};
    };
    for (const o of others) for (const s of [k.a, k.m, k.b]) for (const t of [k.a, k.m, k.b]) offer(o[t]-q[s]);
    const {before, after} = neighbours(q, others, k);
    for (const {gap} of gaps) {
      if (before) offer(before[k.b]+gap-q[k.a], .6);
      if (after) offer(after[k.a]-gap-q[k.b], .6);
    }
    if (before && after) offer((before[k.b]+after[k.a])/2-q[k.m], .4);
    return best.d;
  }

  function guideLines(q, others, staticGaps) {
    const result = {lines:[], gaps:[]}, eps = .5;
    for (const [axis, k] of Object.entries(axes)) {
      const hits = new Map();
      for (const o of others) for (const s of [k.a, k.m, k.b]) for (const t of [k.a, k.m, k.b]) {
        if (Math.abs(o[t]-q[s]) > eps) continue;
        const at = Math.round(q[s]*2)/2, span = hits.get(at) ?? [q[k.ca], q[k.cb]];
        hits.set(at, [Math.min(span[0], o[k.ca]), Math.max(span[1], o[k.cb])]);
      }
      for (const [at, [from, to]] of hits) result.lines.push({axis, at, from, to});
      const gaps = staticGaps[axis], {before, after} = neighbours(q, others, k);
      const g1 = before && q[k.a]-before[k.b], g2 = after && after[k.a]-q[k.b];
      const same = g => gaps.filter(p => Math.abs(p.gap-g) <= eps);
      const mark = (lo, hi, a, b, equal) => result.gaps.push({axis, k, lo, hi,
        cross:(Math.max(a[k.ca], b[k.ca])+Math.min(a[k.cb], b[k.cb]))/2, equal});
      for (const [g, lo, hi, other] of [[g1, before?.[k.b], q[k.a], before], [g2, q[k.b], after?.[k.a], after]]) {
        if (!other || g < 1) continue;
        const matches = same(g), equal = matches.length > 0 || (g1 > 0 && g2 > 0 && Math.abs(g1-g2) <= eps);
        mark(lo, hi, other, q, equal);
        for (const p of matches) mark(p.from[k.b], p.to[k.a], p.from, p.to, true);
      }
    }
    return result;
  }

  function drawGuides() {
    guides.replaceChildren();
    const data = gesture?.guides;
    if (!data) return;
    const el = (tag, attrs, parent = guides) => {
      const node = document.createElementNS(svgNS, tag);
      for (const [key, value] of Object.entries(attrs)) node.setAttribute(key, value);
      parent.append(node);
      return node;
    };
    for (const {axis, at, from, to} of data.lines) {
      const pad = 12/view.z;
      el('line', axis === 'x' ? {x1:at, x2:at, y1:from-pad, y2:to+pad} : {y1:at, y2:at, x1:from-pad, x2:to+pad});
    }
    const seen = new Set();
    for (const {axis, lo, hi, cross, equal} of data.gaps) {
      const tag = `${axis}${Math.round(lo)},${Math.round(hi)},${Math.round(cross)}`;
      if (seen.has(tag)) continue;
      seen.add(tag);
      const g = el('g', {class:'gap' + (equal ? ' equal' : '')}), tick = 4/view.z, mid = (lo+hi)/2;
      const text = String(Math.round(hi-lo)), fs = 11/view.z, w = (text.length*6.4+10)/view.z, h = 16/view.z;
      if (axis === 'x') {
        el('line', {x1:lo, x2:hi, y1:cross, y2:cross}, g);
        el('line', {x1:lo, x2:lo, y1:cross-tick, y2:cross+tick}, g);
        el('line', {x1:hi, x2:hi, y1:cross-tick, y2:cross+tick}, g);
        el('rect', {x:mid-w/2, y:cross+tick+2/view.z, width:w, height:h, rx:3/view.z}, g);
        el('text', {x:mid, y:cross+tick+2/view.z+h/2, 'font-size':fs}, g).textContent = text;
      } else {
        el('line', {y1:lo, y2:hi, x1:cross, x2:cross}, g);
        el('line', {y1:lo, y2:lo, x1:cross-tick, x2:cross+tick}, g);
        el('line', {y1:hi, y2:hi, x1:cross-tick, x2:cross+tick}, g);
        el('rect', {y:mid-h/2, x:cross+tick+2/view.z, width:w, height:h, rx:3/view.z}, g);
        el('text', {y:mid, x:cross+tick+2/view.z+w/2, 'font-size':fs}, g).textContent = text;
      }
    }
  }

  function align(how) {
    const list = selectedNodes();
    if (list.length < 2 || (how.startsWith('distribute') && list.length < 3)) return;
    const before = JSON.stringify(chart), all = bounds(list);
    if (how.startsWith('distribute')) {
      const k = how === 'distribute-h' ? axes.x : axes.y, pos = k === axes.x ? 'x' : 'y', size = k === axes.x ? 'w' : 'h';
      const sorted = list.sort((p, q) => p[pos]-q[pos]);
      const total = sorted.reduce((sum, n) => sum+n[size], 0);
      const gap = (all[k.b]-all[k.a]-total)/(sorted.length-1);
      if (gap < 0) {
        const first = sorted[0][pos], step = (sorted.at(-1)[pos]-first)/(sorted.length-1);
        sorted.forEach((n, i) => { n[pos] = first+step*i; });
      } else {
        let cursor = all[k.a];
        for (const n of sorted) { n[pos] = cursor+n[size]/2; cursor += n[size]+gap; }
      }
    } else {
      for (const n of list) {
        if (how === 'left') n.x = all.l+n.w/2;
        else if (how === 'right') n.x = all.r-n.w/2;
        else if (how === 'hcenter') n.x = all.cx;
        else if (how === 'top') n.y = all.t+n.h/2;
        else if (how === 'bottom') n.y = all.b-n.h/2;
        else if (how === 'vcenter') n.y = all.cy;
      }
    }
    commit(before);
    render();
  }
  try {
    const saved = JSON.parse(localStorage.getItem(storageKey));
    if (saved && Array.isArray(saved.nodes) && Array.isArray(saved.edges)) chart = saved;
  } catch {
    $('flow-status').textContent = '无法读取本地流程图';
  }

  function persist(snapshot = JSON.stringify(chart)) {
    try {
      localStorage.setItem(storageKey, snapshot);
      $('flow-status').textContent = '';
    } catch {
      $('flow-status').textContent = '本地保存失败，请保留当前窗口';
    }
  }

  function commit(before) {
    const snapshot = JSON.stringify(chart);
    if (before === snapshot) return;
    history.push(before);
    let size = history.reduce((total, entry) => total + entry.length, 0);
    while (history.length > 1 && (history.length > 80 || size > 16*1024*1024)) {
      size -= history.shift().length;
    }
    redo.length = 0;
    persist(snapshot);
  }

  function undo(from, to) {
    if (!from.length || gesture) return;
    to.push(JSON.stringify(chart));
    const snapshot = from.pop();
    chart = JSON.parse(snapshot);
    selection.clear();
    persist(snapshot);
    render();
  }

  function setTool(next) {
    tool = next;
    canvas.dataset.tool = tool;
    editor.querySelectorAll('[data-tool]').forEach(button => {
      button.classList.toggle('active', button.dataset.tool === tool);
      button.setAttribute('aria-pressed', String(button.dataset.tool === tool));
    });
  }

  function transform() {
    world.style.transform = `translate(${view.x}px,${view.y}px) scale(${view.z})`;
    $('flow-scale').textContent = Math.round(view.z * 100) + '%';
  }

  function point(e) {
    const rect = canvas.getBoundingClientRect();
    return {x:(e.clientX - rect.left - view.x) / view.z, y:(e.clientY - rect.top - view.y) / view.z};
  }

  function zoom(factor, x = canvas.clientWidth / 2, y = canvas.clientHeight / 2) {
    const next = Math.max(.2, Math.min(3, view.z * factor));
    const ratio = next / view.z;
    view = {x:x - (x - view.x)*ratio, y:y - (y - view.y)*ratio, z:next};
    transform();
  }

  function anchor(node, side) {
    const [dx,dy] = sides[side];
    return {x:node.x + node.w*.47*dx, y:node.y + node.h*.47*dy, dx, dy};
  }

  function nearestSide(node, p) {
    const x = (p.x-node.x)/node.w, y = (p.y-node.y)/node.h;
    return Math.abs(x) > Math.abs(y) ? (x < 0 ? 'left' : 'right') : (y < 0 ? 'top' : 'bottom');
  }

  function targetAt(p, source) {
    return chart.nodes.findLast(node => node.id !== source && (
      node.kind === 'decision'
        ? Math.abs(p.x-node.x)/(node.w/2) + Math.abs(p.y-node.y)/(node.h/2) <= 1
        : Math.abs(p.x-node.x) <= node.w/2 && Math.abs(p.y-node.y) <= node.h/2
    ));
  }

  function drawLine(a, b, key) {
    const path = document.createElementNS(lines.namespaceURI, 'path');
    const reach = Math.max(24, Math.min(100, Math.hypot(b.x-a.x,b.y-a.y)*.4));
    path.setAttribute('d', `M${a.x} ${a.y} C${a.x+a.dx*reach} ${a.y+a.dy*reach} ${b.x+b.dx*reach} ${b.y+b.dy*reach} ${b.x} ${b.y}`);
    path.setAttribute('marker-end', 'url(#flow-arrow)');
    if (key) path.dataset.edge = key;
    path.classList.toggle('selected', selection.has(key));
    if (!key) path.classList.add('preview');
    lines.append(path);
  }

  function renderLines() {
    lines.replaceChildren();
    const byId = new Map(chart.nodes.map(node => [node.id, node]));
    for (const edge of chart.edges) {
      const a = byId.get(edge.from), b = byId.get(edge.to);
      if (a && b) drawLine(anchor(a,edge.out), anchor(b,edge.in), edge.id);
    }
    if (gesture?.kind === 'connect' && gesture.moved) {
      const target = gesture.target, from = anchor(gesture.node, gesture.side);
      drawLine(from, target ? anchor(target, nearestSide(target,from)) : {...gesture.point, dx:0, dy:0});
    }
  }

  function render() {
    renderLines();
    nodes.replaceChildren();
    for (const node of [...chart.nodes, ...(gesture?.draft ? [gesture.draft] : [])]) {
      const el = document.createElement('div');
      el.className = 'flow-node ' + node.kind;
      el.dataset.flowNode = node.id;
      el.style.cssText = `left:${node.x}px;top:${node.y}px;width:${node.w}px;height:${node.h}px`;
      el.classList.toggle('selected', selection.has(node.id));
      el.classList.toggle('target', node === gesture?.target);
      el.classList.toggle('draft', node === gesture?.draft);
      el.innerHTML = `<svg viewBox="0 0 100 100" preserveAspectRatio="none" aria-hidden="true"><path d="${shapes[node.kind][1]}"/></svg><span></span>`;
      el.querySelector('span').textContent = node.text;
      for (const [side, [,,label]] of Object.entries(sides)) {
        const button = document.createElement('button');
        button.type = 'button';
        button.className = 'flow-port ' + side;
        button.dataset.side = side;
        button.title = button.ariaLabel = '向' + label + '连接';
        el.append(button);
      }
      nodes.append(el);
    }
    if (gesture?.kind === 'move') {
      const elements = new Map(Array.from(nodes.children, el => [el.dataset.flowNode, el]));
      for (const item of gesture.items) item.el = elements.get(item.node.id);
    }
    drawGuides();
    const m = gesture?.kind === 'marquee' && gesture.moved && gesture.rect;
    marquee.hidden = !m;
    if (m) {
      marquee.style.cssText = `left:${m.l*view.z+view.x}px;top:${m.t*view.z+view.y}px;width:${(m.r-m.l)*view.z}px;height:${(m.b-m.t)*view.z}px`;
    }
    const count = selectedNodes().length;
    nodes.classList.toggle('multi', count > 1);
    arrange.hidden = count < 2;
    arrange.querySelectorAll('[data-arrange^=distribute]').forEach(button => { button.disabled = count < 3; });
    $('flow-empty').hidden = chart.nodes.length > 0 || !!gesture?.draft;
    $('flow-undo').disabled = !history.length;
    $('flow-redo').disabled = !redo.length;
    transform();
  }

  function newNode(kind, p, size = {}) {
    return {id:id(), kind, text:shapes[kind][0], ...p,
      w:size.w ?? (kind === 'decision' ? 150 : 144),
      h:size.h ?? (kind === 'decision' ? 96 : 66)};
  }

  function edit(node) {
    if (!node) return;
    const el = Array.from(nodes.children).find(el => el.dataset.flowNode === node.id);
    const input = document.createElement('textarea');
    input.value = node.text;
    input.maxLength = 240;
    input.ariaLabel = '图形文字';
    el.querySelector('span').hidden = true;
    el.append(input);
    editing = input;
    let canceled = false;
    input.addEventListener('keydown', e => {
      if (e.isComposing || e.keyCode === 229) return;
      if (e.key === 'Escape' || (e.key === 'Enter' && !e.shiftKey)) {
        e.preventDefault();
        canceled = e.key === 'Escape';
        canvas.focus();
      }
    });
    input.addEventListener('blur', () => {
      if (!canceled) {
        const before = JSON.stringify(chart);
        node.text = input.value.trim();
        commit(before);
      }
      editing = null;
      input.remove();
      const label = el.querySelector('span');
      label.textContent = node.text;
      label.hidden = false;
      $('flow-undo').disabled = !history.length;
      $('flow-redo').disabled = !redo.length;
    }, {once:true});
    input.focus();
    input.select();
  }

  function connect(node, side, p, target) {
    const [dx,dy] = sides[side];
    if (!target) {
      const kind = Object.hasOwn(shapes,tool) ? tool : 'process';
      target = newNode(kind,p ?? {x:node.x,y:node.y});
      if (!p) {
        target.x += dx*((node.w+target.w)/2+76);
        target.y += dy*((node.h+target.h)/2+76);
        while (targetAt(target,node.id)) {
          target.x += dx*(target.w+76);
          target.y += dy*(target.h+76);
        }
      }
      chart.nodes.push(target);
    }
    const incoming = p ? nearestSide(target, anchor(node,side)) : opposite[side];
    if (!chart.edges.some(edge => edge.from === node.id && edge.out === side && edge.to === target.id && edge.in === incoming)) {
      chart.edges.push({id:id(), from:node.id, out:side, to:target.id, in:incoming});
    }
    only(target.id);
  }

  function cancel() {
    if (!gesture) return;
    if (gesture.before) chart = JSON.parse(gesture.before);
    gesture = null;
    render();
  }

  canvas.addEventListener('pointerdown', e => {
    if (gesture || e.target === editing || e.button > 1) return;
    const node = find(e.target.closest('[data-flow-node]')?.dataset.flowNode);
    const side = e.target.closest('[data-side]')?.dataset.side;
    const p = point(e);
    e.preventDefault();
    canvas.focus();
    if (e.button === 1 || space || tool === 'pan') {
      gesture = {kind:'pan', view:{...view}};
    } else if (side && node) {
      gesture = {kind:'connect', node, side};
    } else if (Object.hasOwn(shapes,tool)) {
      gesture = {kind:'draw', draft:newNode(tool,p)};
    } else if (node) {
      const additive = e.shiftKey || e.ctrlKey || e.metaKey;
      let collapse = false;
      if (additive) {
        if (selection.has(node.id)) {
          selection.delete(node.id);
          render();
          return;
        }
        selection.add(node.id);
      } else if (selection.has(node.id)) {
        collapse = true;
      } else {
        only(node.id);
      }
      const items = selectedNodes().map(n => ({node:n, x:n.x, y:n.y}));
      const others = chart.nodes.filter(n => !selection.has(n.id)).map(box);
      gesture = {kind:'move', node, items, additive, collapse, start:bounds(items.map(i => i.node)), others};
    } else if (e.target.dataset.edge) {
      const edge = e.target.dataset.edge;
      if (e.shiftKey || e.ctrlKey || e.metaKey) selection.has(edge) ? selection.delete(edge) : selection.add(edge);
      else only(edge);
      render();
      return;
    } else {
      const additive = e.shiftKey || e.ctrlKey || e.metaKey;
      if (!additive) selection.clear();
      gesture = {kind:'marquee', base:new Set(selection)};
    }
    if (gesture.kind === 'connect' || gesture.kind === 'draw') gesture.before = JSON.stringify(chart);
    Object.assign(gesture, {id:e.pointerId, p, sx:e.clientX, sy:e.clientY});
    canvas.setPointerCapture(e.pointerId);
    render();
  });

  function move(e) {
    if (gesture?.id !== e.pointerId) return;
    const g = gesture, p = point(e);
    g.moved ||= Math.hypot(e.clientX-g.sx, e.clientY-g.sy) > 4;
    if (!g.moved) return;
    if (g.kind === 'pan') {
      view.x = g.view.x + e.clientX-g.sx;
      view.y = g.view.y + e.clientY-g.sy;
      transform();
      return;
    }
    if (g.kind === 'move') {
      g.before ??= JSON.stringify(chart);
      let dx = p.x-g.p.x, dy = p.y-g.p.y;
      g.guides = null;
      if (!e.altKey && g.others.length) {
        g.gaps ??= {x:gapsOf(g.others, axes.x), y:gapsOf(g.others, axes.y)};
        const limit = 6/view.z, moved = shift(g.start, dx, dy);
        dx += snapAxis(moved, g.others, axes.x, g.gaps.x, limit);
        dy += snapAxis(moved, g.others, axes.y, g.gaps.y, limit);
        g.guides = guideLines(shift(g.start, dx, dy), g.others, g.gaps);
      }
      for (const item of g.items) {
        item.node.x = item.x+dx;
        item.node.y = item.y+dy;
        item.el.style.left = item.node.x+'px';
        item.el.style.top = item.node.y+'px';
      }
      renderLines();
      drawGuides();
      return;
    } else if (g.kind === 'marquee') {
      g.rect = {l:Math.min(g.p.x, p.x), r:Math.max(g.p.x, p.x), t:Math.min(g.p.y, p.y), b:Math.max(g.p.y, p.y)};
      selection = new Set(g.base);
      for (const n of chart.nodes) {
        const b = box(n);
        if (b.l < g.rect.r && b.r > g.rect.l && b.t < g.rect.b && b.b > g.rect.t) selection.add(n.id);
      }
    } else if (g.kind === 'connect') {
      g.point = p;
      g.target = targetAt(p,g.node.id);
    } else {
      const dx = p.x-g.p.x, dy = p.y-g.p.y;
      g.draft.w = Math.max(72,Math.abs(dx));
      g.draft.h = Math.max(44,Math.abs(dy));
      g.draft.x = g.p.x + Math.sign(dx || 1)*g.draft.w/2;
      g.draft.y = g.p.y + Math.sign(dy || 1)*g.draft.h/2;
    }
    render();
  }

  canvas.addEventListener('pointermove', move);
  canvas.addEventListener('pointerup', e => {
    if (gesture?.id !== e.pointerId) return;
    move(e);
    const g = gesture;
    gesture = null;
    if (g.kind === 'connect') {
      const rect = canvas.getBoundingClientRect();
      if (e.clientX >= rect.left && e.clientX < rect.right && e.clientY >= rect.top && e.clientY < rect.bottom
          && (!g.moved || targetAt(g.point) !== g.node)) {
        connect(g.node,g.side,g.moved ? g.point : null,g.target);
      }
    } else if (g.kind === 'draw') {
      chart.nodes.push(g.draft);
      only(g.draft.id);
    }
    const click = g.kind === 'move' && !g.moved && !g.additive;
    if (click && g.collapse) only(g.node.id);
    const double = click && lastClick?.id === g.node.id && performance.now()-lastClick.time < 420;
    lastClick = click && !double ? {id:g.node.id,time:performance.now()} : null;
    if (g.before) commit(g.before);
    if (g.kind === 'draw') setTool('select');
    render();
    if (g.kind === 'draw') edit(g.draft);
    else if (double) edit(g.node);
  });
  canvas.addEventListener('pointercancel', cancel);
  canvas.addEventListener('lostpointercapture', cancel);
  canvas.addEventListener('auxclick', e => e.preventDefault());
  canvas.addEventListener('click', e => {
    const port = e.target.closest('[data-side]');
    if (e.detail || !port) return;
    const before = JSON.stringify(chart);
    connect(find(port.parentElement.dataset.flowNode),port.dataset.side);
    commit(before);
    render();
    canvas.focus();
  });

  canvas.addEventListener('wheel', e => {
    e.preventDefault();
    if (gesture || editing) return;
    if (e.ctrlKey || e.metaKey) {
      const rect = canvas.getBoundingClientRect();
      zoom(Math.exp(-e.deltaY*.002),e.clientX-rect.left,e.clientY-rect.top);
    } else {
      view.x -= e.deltaX;
      view.y -= e.deltaY;
      transform();
    }
  }, {passive:false});

  document.addEventListener('keydown', e => {
    if (editor.hidden || e.isComposing || e.keyCode === 229 || editing) return;
    const key = e.key.toLowerCase(), ctrl = e.ctrlKey || e.metaKey;
    if (gesture) {
      if (key === 'escape') cancel();
      else return;
    } else if (ctrl && (key === 'z' || key === 'y')) {
      if (key === 'y' || e.shiftKey) undo(redo,history);
      else undo(history,redo);
    } else if (ctrl && ['+','=','-','0'].includes(key)) {
      if (key === '0') zoom(1/view.z);
      else zoom(key === '-' ? 1/1.15 : 1.15);
    } else if (ctrl && key === 's') {
      persist();
    } else if (ctrl && key === 'a') {
      selection = new Set(chart.nodes.map(node => node.id));
      render();
    } else if (e.altKey && !ctrl && ({a:'left',d:'right',h:'hcenter',w:'top',s:'bottom',v:'vcenter'})[key]) {
      const how = ({a:'left',d:'right',h:'hcenter',w:'top',s:'bottom',v:'vcenter'})[key];
      align(e.shiftKey && (key === 'h' || key === 'v') ? 'distribute-' + key : how);
    } else if (!ctrl && !e.altKey && key.startsWith('arrow') && selectedNodes().length) {
      const step = e.shiftKey ? 10 : 1, before = JSON.stringify(chart);
      const [dx, dy] = {arrowleft:[-step,0], arrowright:[step,0], arrowup:[0,-step], arrowdown:[0,step]}[key];
      for (const node of selectedNodes()) { node.x += dx; node.y += dy; }
      commit(before);
      render();
    } else if (!ctrl && (key === 'delete' || key === 'backspace') && selection.size) {
      const before = JSON.stringify(chart);
      chart.nodes = chart.nodes.filter(node => !selection.has(node.id));
      chart.edges = chart.edges.filter(edge => !selection.has(edge.id) && !selection.has(edge.from) && !selection.has(edge.to));
      selection.clear();
      commit(before);
      render();
    } else if (!ctrl && key === 'f2') {
      const list = selectedNodes();
      if (list.length === 1) edit(list[0]);
    } else if (!ctrl && key === 'escape') {
      selection.clear();
      setTool('select');
      render();
    } else if (e.code === 'Space' && e.target === canvas) {
      space = true;
      canvas.classList.add('space-pan');
    } else {
      const shortcuts = {v:'select',h:'pan',o:'terminal',r:'process',d:'decision'};
      if (ctrl || e.altKey || !Object.hasOwn(shortcuts,key)) return;
      setTool(shortcuts[key]);
    }
    e.preventDefault();
  });

  function releaseSpace() {
    space = false;
    canvas.classList.remove('space-pan');
  }
  document.addEventListener('keyup', e => { if (e.code === 'Space') releaseSpace(); });
  window.addEventListener('blur', () => { releaseSpace(); cancel(); });
  editor.querySelectorAll('[data-tool]').forEach(button => {
    button.addEventListener('click', () => {setTool(button.dataset.tool);canvas.focus();});
  });
  arrange.querySelectorAll('[data-arrange]').forEach(button => {
    button.addEventListener('click', () => {align(button.dataset.arrange);canvas.focus();});
  });
  $('flow-undo').onclick = () => undo(history,redo);
  $('flow-redo').onclick = () => undo(redo,history);
  $('flow-minus').onclick = () => zoom(1/1.15);
  $('flow-plus').onclick = () => zoom(1.15);
  $('flow-scale').onclick = () => {view = {x:0,y:0,z:1};transform();};

  function mode(flow) {
    document.activeElement?.blur();
    releaseSpace();
    cancel();
    document.body.classList.toggle('flow-mode',flow);
    editor.hidden = !flow;
    for (const [button, active] of [[$('mind-mode'),!flow],[$('flow-mode'),flow]]) {
      button.classList.toggle('active',active);
      button.setAttribute('aria-pressed',String(active));
    }
    if (flow) {
      render();
      canvas.focus();
    } else {
      $('canvas').focus();
    }
  }

  $('flow-mode').onclick = () => mode(true);
  $('mind-mode').onclick = () => mode(false);
  setTool('select');
})();
