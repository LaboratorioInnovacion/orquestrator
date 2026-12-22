import { setupProjects } from './projects.js';

const $ = id => document.getElementById(id);
const desktop = document.body.classList.contains('desktop');
let token = '';
let session = '';
let generation = 0;
let activeSettings;
let streaming;
let deviceTimer;
let currentRun;
let sending = false;

export async function api(path, body, method = body === undefined ? 'GET' : 'POST') {
  const response = await fetch('/api' + path, {
    method,
    headers: {Authorization: 'Bearer ' + token, ...(body === undefined ? {} : {'Content-Type':'application/json'})},
    body: body === undefined ? undefined : JSON.stringify(body)
  });
  const data = await response.json();
  if (!response.ok) throw new Error(data.error ?? 'Solicitud rechazada.');
  return data;
}

const note = text => { $('notice').textContent = text; };
const projects = setupProjects({api, note});
$('show-chat').onclick = () => {
  projects.hide();
  $('workspace').hidden = false;
  $('show-chat').setAttribute('aria-pressed','true');
  $('show-projects').setAttribute('aria-pressed','false');
};
$('show-projects').onclick = () => {
  $('workspace').hidden = true;
  $('show-chat').setAttribute('aria-pressed','false');
  $('show-projects').setAttribute('aria-pressed','true');
  void projects.show().catch(error => note(error.message));
};
function syncButtons() {
  $('send').disabled = sending || !!currentRun || !activeSettings?.selected;
  $('cancel').hidden = !currentRun;
}

async function settings() {
  const owner = token;
  const view = await api('/settings');
  if (token !== owner || !owner) return;
  activeSettings = view;
  $('provider-label').textContent = view.demo ? 'Demo local' : view.selected ? 'Codex · ' + view.selected : 'Codex';
  $('codex').hidden = view.demo;
  $('model-form').hidden = !view.models.length;
  const options = [
    new Option('Elegí un modelo', '', !view.selected, !view.selected),
    ...view.models.map(model => new Option(model.name + ' · ' + model.id, model.id, false, model.id === view.selected))
  ];
  options[0].disabled = true;
  $('model').replaceChildren(...options);
  if (!view.demo && !view.selected) $('codex').open = true;
  showDevice(view.link, view.diagnostic);
  syncButtons();
}

function showDevice(link, diagnostic) {
  clearTimeout(deviceTimer);
  $('challenge').hidden = link.state !== 'waiting';
  $('code').textContent = link.state === 'waiting' ? link.code : '';
  const busy = ['starting','waiting'].includes(link.state);
  $('link').disabled = busy || !!currentRun;
  $('device-status').textContent = link.state === 'waiting' ? 'Esperando autorización de OpenAI.'
    : link.state === 'starting' ? 'Solicitando código…'
    : link.state === 'failed' ? link.message
    : diagnostic ?? (activeSettings?.connected ? 'Cuenta disponible en OpenCode.' : 'Vinculá una cuenta para cargar los modelos.');
  if (busy) deviceTimer = setTimeout(async () => {
    const owner = token;
    try {
      const next = await api('/codex/device');
      if (owner !== token || !owner) return;
      if (next.state === 'authorized') await settings();
      else showDevice(next);
    } catch (error) { if (owner === token) note(error.message); }
  }, 1600);
}

async function list() {
  const owner = token;
  const items = await api('/sessions');
  if (owner !== token || !owner) return;
  $('sessions').replaceChildren(...items.map(item => {
    const li = document.createElement('li');
    const button = document.createElement('button');
    button.textContent = item.title;
    button.dataset.session = item.id;
    if (item.id === session) button.setAttribute('aria-current','true');
    button.addEventListener('click', () => void open(item).catch(error => note(error.message)));
    li.append(button);
    return li;
  }));
  if (!session && items.length) await open(items[0]);
  else if (!session && desktop) {
    document.body.classList.add('desktop-home');
    $('session-title').textContent = 'orquestrator';
    $('thread').hidden = false;
    syncButtons();
  }
}

function message(role, text) {
  const frame = document.createElement('article');
  frame.className = role === 'Vos' ? 'message user' : 'message';
  const author = document.createElement('strong');
  author.textContent = role;
  const content = document.createElement('p');
  content.textContent = text;
  frame.append(author,content);
  $('messages').append(frame);
  return {frame,content};
}

function draw(turn) {
  message('Vos', turn.prompt);
  const reply = message('Asistente', turn.answer || (turn.state === 'running' ? 'Preparando una respuesta…' : ''));
  if (turn.state !== 'completed' && turn.state !== 'running') {
    const status = document.createElement('small');
    status.textContent = turn.error ?? turn.state;
    reply.frame.append(status);
  }
  return reply.content;
}

async function open(item) {
  streaming?.abort();
  const view = ++generation;
  session = item.id;
  document.body.classList.remove('desktop-home');
  currentRun = undefined;
  sending = false;
  $('prompt').value = '';
  $('session-title').textContent = item.title;
  for (const button of $('sessions').querySelectorAll('button')) {
    if (button.dataset.session === session) button.setAttribute('aria-current','true');
    else button.removeAttribute('aria-current');
  }
  const turns = await api('/sessions/' + session + '/runs');
  if (view !== generation) return;
  $('thread').hidden = false;
  $('messages').replaceChildren();
  const last = turns.at(-1);
  for (const turn of turns) {
    if (turn === last && turn.state === 'running') {
      const content = draw({...turn,answer:''});
      watch(turn.id, content, view);
    } else draw(turn);
  }
  syncButtons();
}

function watch(id, content, view) {
  streaming?.abort();
  const controller = new AbortController();
  streaming = controller;
  currentRun = id;
  syncButtons();
  const owner = token;
  let cursor = 0;
  let output = '';
  const monitor = async () => {
    let attempts = 0;
    while (!controller.signal.aborted && view === generation) {
      try {
        const response = await fetch(`/api/runs/${id}/events?after=${cursor}`, {
          headers: {Authorization:'Bearer ' + owner}, signal: controller.signal
        });
        if (!response.ok) throw new Error('No se pudo abrir el flujo de la ejecución.');
        const reader = response.body.pipeThrough(new TextDecoderStream()).getReader();
        try {
          let buffer = '';
          for (;;) {
            const {value,done} = await reader.read();
            if (done) break;
            buffer += value;
            let end;
            while ((end = buffer.indexOf('\n\n')) !== -1) {
              const data = buffer.slice(0,end).split('\n').find(line => line.startsWith('data:'));
              buffer = buffer.slice(end+2);
              if (!data) continue;
              const event = JSON.parse(data.slice(5));
              cursor = event.seq;
              if (event.kind === 'running') continue;
              if (event.kind === 'delta') {
                output += event.text;
                content.textContent = output;
              } else {
                if (event.kind === 'completed') content.textContent = event.text;
                else {
                  if (!output) content.textContent = '';
                  const status = document.createElement('small');
                  status.textContent = event.text;
                  content.after(status);
                }
                return;
              }
            }
          }
        } finally { await reader.cancel().catch(() => {}); }
      } catch (error) {
        if (!controller.signal.aborted && ++attempts >= 3) throw error;
      }
      if (++attempts >= 5) throw new Error('Se perdió el flujo de la respuesta. Volvé a abrir la conversación para consultar su estado.');
      await new Promise(resolve => setTimeout(resolve, 650));
    }
  };
  void monitor().catch(error => { if (view === generation && !controller.signal.aborted) note(error.message); })
    .finally(() => {
      if (view === generation && currentRun === id) {
        currentRun = undefined;
        syncButtons();
      }
    });
}

$('login-form').onsubmit = async event => {
  event.preventDefault();
  token = $('token').value.trim();
  try {
    await settings();
    await list();
    $('login').hidden = true;
    $('show-chat').click();
    $('workspace-nav').hidden = false;
    $('logout').hidden = false;
    event.target.reset();
    note('');
  } catch (error) {
    token = '';
    note(error.message);
  }
};

$('logout').onclick = () => {
  token = '';
  projects.reset();
  $('workspace-nav').hidden = true;
  session = '';
  generation++;
  clearTimeout(deviceTimer);
  streaming?.abort();
  $('workspace').hidden = true;
  $('thread').hidden = true;
  $('login').hidden = false;
  $('logout').hidden = true;
  $('provider-label').textContent = '';
  $('session-title').textContent = 'Elegí una conversación';
  $('messages').replaceChildren();
  note('');
};

$('create').onsubmit = async event => {
  event.preventDefault();
  try {
    const item = await api('/sessions', {title:$('title').value});
    event.target.reset();
    await open(item);
    await list();
    $('prompt').focus();
  } catch (error) { note(error.message); }
};

$('refresh').onclick = () => void settings().catch(error => note(error.message));
$('link').onclick = async () => {
  $('link').disabled = true;
  try { showDevice(await api('/codex/device', {})); }
  catch (error) { note(error.message); $('link').disabled = false; }
};
$('model-form').onsubmit = async event => {
  event.preventDefault();
  try {
    await api('/model', {model:$('model').value});
    await settings();
    note('Modelo guardado.');
  } catch (error) { note(error.message); }
};
$('compose').onsubmit = async event => {
  event.preventDefault();
  if ((!session && !desktop) || !activeSettings?.selected || sending || currentRun) return;
  const prompt = $('prompt').value.trim();
  if (!prompt) return;
  const view = generation;
  sending = true;
  syncButtons();
  try {
    if (!session && desktop) {
      const created = await api('/sessions', {title:[...prompt].slice(0,48).join('')});
      if (view !== generation) return;
      session = created.id;
      document.body.classList.remove('desktop-home');
      $('session-title').textContent = created.title;
      await list();
      if (view !== generation) return;
    }
    const response = await api('/sessions/'+session+'/runs', {prompt});
    if (view !== generation) return;
    event.target.reset();
    note('');
    message('Vos', prompt);
    watch(response.run, message('Asistente','Preparando una respuesta…').content, view);
  } catch (error) { if (view === generation) note(error.message); }
  finally { if (view === generation) { sending = false; syncButtons(); } }
};
$('cancel').onclick = async () => {
  if (!currentRun) return;
  $('cancel').disabled = true;
  try { await api('/runs/'+currentRun+'/cancel', {}); }
  catch (error) { note(error.message); }
  finally { $('cancel').disabled = false; }
};

if (document.body.classList.contains('desktop') && typeof window.orquestratorDesktopToken === 'string') {
  $('token').value = window.orquestratorDesktopToken;
  delete window.orquestratorDesktopToken;
  $('login-form').requestSubmit();
}
