const $ = s => document.querySelector(s);
const el = (tag, props = {}, ...kids) => { const n = Object.assign(document.createElement(tag), props); n.append(...kids); return n; };

const params = new URLSearchParams(location.search);
const token = params.get('t') || localStorage.getItem('sp-token') || '';
if (params.get('t')) localStorage.setItem('sp-token', token);
let boardId = localStorage.getItem('sp-board');
let state = null;

const TEXT = {
  en: {
    stop: 'Stop all', upload: 'Upload', monitor: 'Hear it', mic: 'My mic', boards: 'Boards',
    connected: 'Connected', offline: 'Offline, retrying', noLink: 'No link', noReply: 'PC is not answering',
    emptyTitle: 'This board is empty', emptyHint: 'Upload an mp3 or mp4 with Upload, or drop files into the window on your PC.',
    scanTitle: 'Scan the QR code', scanHint: 'In Virtual Stream Deck on your PC, click Connect phone and scan the code.',
    uploading: n => `Uploading ${n}`, uploaded: n => `${n} is on the board`,
    kinds: { open: 'Open', keys: 'Keys', media: 'Media', text: 'Text', board: 'Board' },
  },
  cs: {
    stop: 'Stop vše', upload: 'Nahrát', monitor: 'Slyšet u sebe', mic: 'Můj mikrofon', boards: 'Desky',
    connected: 'Připojeno', offline: 'Odpojeno, zkouším znovu', noLink: 'Chybí odkaz', noReply: 'Počítač neodpovídá',
    emptyTitle: 'Tahle deska je prázdná', emptyHint: 'Nahraj mp3 nebo mp4 tlačítkem Nahrát, nebo přetáhni soubory do okna na počítači.',
    scanTitle: 'Naskenuj QR kód', scanHint: 'Ve Virtual Stream Decku na počítači klikni na Připojit mobil a naskenuj kód.',
    uploading: n => `Nahrávám ${n}`, uploaded: n => `${n} je na desce`,
    kinds: { open: 'Otevřít', keys: 'Klávesy', media: 'Média', text: 'Text', board: 'Deska' },
  },
};
let lang = localStorage.getItem('sp-lang') || 'en';
const t = k => (TEXT[lang] || TEXT.en)[k];

function applyLook(s) {
  if (s.lang && s.lang !== lang) { lang = s.lang; localStorage.setItem('sp-lang', lang); }
  document.documentElement.lang = lang;
  document.querySelectorAll('[data-t]').forEach(n => { n.textContent = t(n.dataset.t); });
  $('#tabs').setAttribute('aria-label', t('boards'));
  const hex = /^#[0-9a-f]{6}$/i.test(s.accent || '') ? s.accent : null;
  if (!hex) return;
  const [r, g, b] = [1, 3, 5].map(i => parseInt(hex.slice(i, i + 2), 16));
  const light = 0.2126 * r + 0.7152 * g + 0.0722 * b > 140;
  const root = document.documentElement.style;
  root.setProperty('--color-accent', hex);
  root.setProperty('--color-focus', hex);
  root.setProperty('--color-accent-soft', `color-mix(in oklab, ${hex} 32%, var(--color-paper))`);
  root.setProperty('--color-accent-ink', light ? `color-mix(in oklab, ${hex} 16%, black)` : 'var(--color-ink)');
  root.setProperty('--glow', `0 0 14px color-mix(in oklab, ${hex} 55%, transparent)`);
}
function toast(msg, error = false) {
  const t = el('div', { className: 'toast' + (error ? ' toast--error' : ''), textContent: msg });
  $('#toasts').append(t);
  setTimeout(() => t.remove(), error ? 6000 : 2500);
}

async function post(path, body, extra = '') {
  const r = await fetch(`${path}?t=${encodeURIComponent(token)}${extra}`, {
    method: 'POST',
    headers: body instanceof Blob ? {} : { 'Content-Type': 'application/json' },
    body: body instanceof Blob ? body : JSON.stringify(body || {}),
  });
  const data = await r.json().catch(() => ({}));
  if (!r.ok) throw new Error(data.error || t('noReply'));
  return data;
}
const send = (path, body) => post(path, body).catch(e => toast(e.message, true));

function setConn(on, text) {
  $('#conn').textContent = text || (on ? t('connected') : t('offline'));
  $('#conn').classList.toggle('is-off', !on);
}

function board() { return state.boards.find(b => b.id === boardId) || state.boards[0]; }

function render() {
  const b = board();
  boardId = b.id;
  $('#tabs').replaceChildren(...state.boards.map(x => el('button', {
    className: 'tab', type: 'button', role: 'tab', textContent: x.name, ariaSelected: String(x.id === b.id),
    onclick: () => { boardId = x.id; localStorage.setItem('sp-board', x.id); render(); },
  })));
  $('#monitorOn').checked = state.monitorOn;
  $('#micOn').checked = state.micOn;
  if (!b.sounds.length) {
    $('#pads').replaceChildren(el('div', { className: 'empty' },
      el('h2', { textContent: t('emptyTitle') }),
      el('p', { className: 'hint', textContent: t('emptyHint') })));
    return;
  }
  const playing = new Set(state.playing);
  $('#pads').replaceChildren(...b.sounds.map(s => {
    const kind = s.action?.kind || 'sound';
    const pad = el('button', {
      className: 'pad' + (playing.has(s.id) ? ' is-playing' : ''), type: 'button',
      onclick: () => {
        navigator.vibrate?.(12);
        pad.classList.add('is-hit'); setTimeout(() => pad.classList.remove('is-hit'), 120);
        // A board pad is a folder: it switches this phone's board, the PC stays where it is.
        if (kind === 'board' && state.boards.some(x => x.id === s.action.board)) {
          boardId = s.action.board; localStorage.setItem('sp-board', boardId); render();
        } else send('/api/play', { id: s.id });
      },
    },
    ...(s.image ? [el('img', { className: 'pad-img', alt: '', loading: 'lazy', src: `/api/image?id=${s.id}&v=${s.image}&t=${encodeURIComponent(token)}` })] : []),
    el('span', { className: 'pad-name', textContent: s.name }),
    el('span', { className: 'pad-foot' }, el('span', { className: 'pad-key', textContent: s.hotkey || (kind === 'sound' ? '' : t('kinds')[kind]) }), el('span', { className: 'pad-index' })));
    return pad;
  }));
}

if (!token) {
  applyLook({});
  setConn(false, t('noLink'));
  $('#pads').replaceChildren(el('div', { className: 'empty' },
    el('h2', { textContent: t('scanTitle') }),
    el('p', { className: 'hint', textContent: t('scanHint') })));
} else {
  const es = new EventSource(`/api/events?t=${encodeURIComponent(token)}`);
  es.onmessage = e => { state = JSON.parse(e.data); applyLook(state); setConn(true); render(); };
  es.onerror = () => setConn(false); // EventSource reconnects by itself
}

$('#stopAll').onclick = () => { navigator.vibrate?.(20); send('/api/stop'); };
$('#monitorOn').onchange = () => send('/api/toggle', { key: 'monitorOn' });
$('#micOn').onchange = () => send('/api/toggle', { key: 'micOn' });
$('#upload').onchange = async e => {
  const files = [...e.target.files];
  e.target.value = '';
  for (const f of files) {
    toast(t('uploading')(f.name));
    try {
      await post('/api/upload', f, `&board=${encodeURIComponent(boardId || '')}&name=${encodeURIComponent(f.name)}`);
      toast(t('uploaded')(f.name));
    } catch (err) { toast(`${f.name}: ${err.message}`, true); }
  }
};
