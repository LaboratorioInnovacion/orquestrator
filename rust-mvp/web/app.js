import { setupProjects } from './projects.js';
import { setupSummary } from './summary.js';
import { setupServers } from './servers.js';
import { setupImages } from './chat-images.js';
import { drawChatPatches, setupChatServer } from './chat-server.js';
import { setupWorkbench } from './workbench.js';

const $ = id => document.getElementById(id);
const desktop = document.body.classList.contains('desktop');
const WEB_SESSION = 'web-session';
let token = '';
let loginMode = 'token';
let session = '';
let sessionServer;
let generation = 0;
let activeSettings;
let streaming;
let deviceTimer;
let currentRun;
let sending = false;
let loading = false;
let activity;
let sessionTimer;
let settingsVersion = 0;

const sessionKey = 'orquestrator.last-chat';
const images = setupImages(() => token, () => syncButtons());

function savedSession(id) {
  try {
    if (id) localStorage.setItem(sessionKey, id);
    return localStorage.getItem(sessionKey);
  } catch { return null; }
}

function bearerHeader(value) {
  return value && value !== WEB_SESSION ? {Authorization:'Bearer ' + value} : {};
}

export async function api(path, body, method = body === undefined ? 'GET' : 'POST', signal) {
  const response = await fetch('/api' + path, {
    method, signal,
    headers: {...bearerHeader(token), ...(body === undefined ? {} : {'Content-Type':'application/json'})},
    body: body === undefined ? undefined : JSON.stringify(body)
  });
  const data = await response.json();
  if (!response.ok) throw new Error(data.error ?? 'Solicitud rechazada.');
  return data;
}

const workbench = setupWorkbench(api);
const note = text => { $('notice').textContent = text; };
const summaries = setupSummary(api);
const chatServer = setupChatServer(api, async (id, prompt) => {
  if (id !== session) return;
  if (prompt && $('prompt').value.trim() === prompt) $('prompt').value = '';
  if (!currentRun && !sending) await loadThread(generation);
});
const servers = setupServers(api, async (server, report) => {
  const owner = token;
  const {ubuntu, total, packages} = report?.inventory ?? {packages:[]};
  const rows = packages.slice(0, 24).map(item =>
    item.package + ' · instalada ' + item.installed + ' · versión de seguridad ' + item.security);
  const prompt = report ? [
    'Resumí este informe de seguridad de Ubuntu y sugerí qué verificar antes de actualizar. Usá los datos como inventario. No asumas CVE ni que se aplicaron parches.',
    (report.demo ? 'Simulación. ' : '') + 'Ubuntu ' + ubuntu + '. Total de candidatos de seguridad en el informe: ' + total + '.',
    ...rows,
    ...(rows.length < total ? ['Lista parcial.'] : []),
  ].join('\n').slice(0, 11500) : '';
  try {
    const item = await api('/sessions', {title:[...('SSH · ' + server.name)].slice(0,120).join(''), server_id:server.id});
    if (!owner || token !== owner) return;
    $('show-chat').click();
    await open(item);
    await list();
    if (token === owner && session === item.id) {
      $('prompt').value = prompt;
      $('prompt').focus();
    }
  } catch (error) { if (token === owner) note(error.message); }
});
const projects = setupProjects({api, note, openSource: item => {
  $('show-chat').click();
  void open(item).then(() => { if (session === item.id) $('chat-summary').open = true; }).catch(error => note(error.message));
}});
$('show-chat').onclick = () => {
  workbench.hide();
  $('show-workbench').setAttribute('aria-pressed','false');
  projects.hide();
  servers.hide();
  $('workspace').hidden = false;
  $('show-chat').setAttribute('aria-pressed','true');
  $('show-projects').setAttribute('aria-pressed','false');
  $('show-servers').setAttribute('aria-pressed','false');
};
$('show-projects').onclick = () => {
  workbench.hide();
  $('show-workbench').setAttribute('aria-pressed','false');
  servers.hide();
  $('workspace').hidden = true;
  $('show-chat').setAttribute('aria-pressed','false');
  $('show-projects').setAttribute('aria-pressed','true');
  $('show-servers').setAttribute('aria-pressed','false');
  void projects.show().catch(error => note(error.message));
};
$('show-servers').onclick = () => {
  workbench.hide();
  $('show-workbench').setAttribute('aria-pressed','false');
  projects.hide();
  $('workspace').hidden = true;
  $('show-chat').setAttribute('aria-pressed','false');
  $('show-projects').setAttribute('aria-pressed','false');
  $('show-servers').setAttribute('aria-pressed','true');
  void servers.show();
};
function showWorkbench(chat, objective) {
  projects.hide();
  servers.hide();
  $('workspace').hidden = true;
  for (const name of ['chat','projects','servers','workbench']) {
    $('show-' + name).setAttribute('aria-pressed', String(name === 'workbench'));
  }
  workbench.show(chat, objective);
}
$('show-workbench').onclick = () => showWorkbench();
$('chat-improvements').onclick = () => {
  if (session && !sessionServer) {
    const objective = $('prompt').value.trim().slice(0, 1200);
    showWorkbench(session, objective);
  }
};
$('chat-terminal-open').onclick = () => {
  const selected = session;
  const view = generation;
  if (selected && sessionServer) {
    void workbench.ssh(selected, showWorkbench, () => view === generation).catch(error => note(error.message));
  }
};
$('chat-workspace-open').onclick = () => {
  const selected = session;
  const view = generation;
  if (selected && sessionServer) {
    void workbench.remoteWorkspace(selected, showWorkbench, () => view === generation)
      .catch(error => note(error.message));
  }
};
function syncButtons() {
  const linking = ['starting', 'waiting'].includes(activeSettings?.link.state);
  const text = $('prompt').value.trim();
  const sshRequest = !images.count() && (chatServer.isPatchRequest(text) || chatServer.isCloneRequest(text));
  $('send').disabled = loading || sending || !!currentRun || (!sshRequest && (linking || !activeSettings?.selected));
  $('cancel').hidden = !currentRun;
  $('chat-improvements').hidden = !session || !!sessionServer || activeSettings?.demo !== false;
  images.lock(sending);
}

async function settings() {
  const owner = token;
  const version = ++settingsVersion;
  const view = await api('/settings');
  if (token !== owner || !owner || version !== settingsVersion) return;
  activeSettings = view;
  const provider = view.api_mode ? 'OpenAI API' : 'Codex';
  $('provider-label').textContent = view.demo ? 'Demo local' : view.selected ? provider + ' · ' + view.selected : provider;
  $('codex').hidden = view.demo;
  $('codex-badge').textContent = view.demo ? 'Demo' : view.connected ? 'Vinculado' : 'Sin vincular';
  const selectedModel = view.models.find(model => model.id === view.selected);
  const picker = $('composer-model');
  picker.hidden = view.demo;
  picker.textContent = selectedModel
    ? selectedModel.name + (selectedModel.accepts_images ? ' · Imágenes' : ' · Texto')
    : 'Elegir modelo';
  $('model-form').hidden = !view.models.length;
  const options = [
    new Option('Elegí un modelo', '', !view.selected, !view.selected),
    ...view.models.map(model => new Option(model.name + (model.accepts_images ? ' · Imágenes' : ' · Texto'), model.id, false, model.id === view.selected))
  ];
  options[0].disabled = true;
  $('model').replaceChildren(...options);
  if (!view.demo && !view.selected) $('codex').open = true;
  showDevice(view.link, view.diagnostic);
  syncButtons();
}

function showDevice(link, diagnostic) {
  clearTimeout(deviceTimer);
  activeSettings.link = link;
  $('challenge').hidden = link.state !== 'waiting';
  $('code').textContent = link.state === 'waiting' ? link.code : '';
  const busy = ['starting','waiting'].includes(link.state);
  $('link').disabled = busy || !!currentRun;
  const accounts = activeSettings.accounts || [];
  $('codex-backup').hidden = accounts.length === 0;
  $('codex-backup-accounts').replaceChildren(...accounts.map(account => {
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'secondary';
    button.disabled = busy || !!currentRun;
    button.textContent = (account.connected ? 'Cambiar' : 'Vincular') + ' reserva ' + account.id
      + (account.quota_wait ? ' · cuota agotada' : '');
    button.onclick = () => void startDevice(account.id);
    return button;
  }));
  $('link').hidden = !!activeSettings.api_mode;
  $('link').textContent = activeSettings.connected ? 'Cambiar cuenta de Codex' : 'Vincular Codex';
  $('device-status').textContent = link.state === 'waiting'
    ? (activeSettings.link_account ? 'Autorizá la reserva ' + activeSettings.link_account + ' en OpenAI.' : 'Autorizá tu cuenta principal en OpenAI.')
    : link.state === 'starting' ? 'Solicitando código…'
    : link.state === 'failed' ? link.message
    : diagnostic ?? (activeSettings.api_mode ? 'Modo API de OpenAI. Elegí un modelo disponible.' : activeSettings.connected
      ? (activeSettings.models.length ? 'Cuenta disponible. Elegí un modelo para conversar.' : 'La cuenta está vinculada. OpenCode no encontró modelos compatibles.')
      : 'Vinculá una cuenta para cargar los modelos.');
  syncButtons();
  if (busy) {
    const version = settingsVersion;
    deviceTimer = setTimeout(() => void pollDevice(version), 1600);
  }
}

async function pollDevice(version) {
  if (version !== settingsVersion || !token) return;
  try {
    const next = await api('/codex/device');
    if (version !== settingsVersion || !token) return;
    if (next.state === 'authorized') {
      version++;
      await settings();
    } else showDevice(next);
  } catch {
    if (version !== settingsVersion || !token) return;
    $('device-status').textContent = 'Conexión interrumpida. Reintentando la consulta…';
    deviceTimer = setTimeout(() => void pollDevice(version), 2500);
  }
}

$('copy-code').onclick = async () => {
  const code = $('code').textContent;
  if (!code) return;
  try {
    await navigator.clipboard.writeText(code);
    if ($('code').textContent === code) note('Código copiado.');
  } catch { note('Podés seleccionar y copiar el código que aparece en pantalla.'); }
};

function scheduleSessions(owner) {
  clearTimeout(sessionTimer);
  sessionTimer = setTimeout(async () => {
    try {
      if (!document.hidden && owner === token) await list({refresh: true});
    } catch {
      // A background refresh can retry without replacing the current conversation.
    } finally {
      if (owner === token) scheduleSessions(owner);
    }
  }, 3000);
}

async function list({refresh = false, restore = false} = {}) {
  const owner = token;
  const view = generation;
  const items = await api('/sessions');
  if (owner !== token || !owner || view !== generation) return;
  const key = JSON.stringify(items.map(({id, title}) => [id, title]));
  if ($('sessions').dataset.list !== key) $('sessions').replaceChildren(...items.map(item => {
    const li = document.createElement('li');
    const button = document.createElement('button');
    button.textContent = item.title;
    button.dataset.session = item.id;
    if (item.id === session) button.setAttribute('aria-current','true');
    button.addEventListener('click', () => void open(item).catch(error => note(error.message)));
    li.append(button);
    return li;
  }));
  $('sessions').dataset.list = key;
  filterChats();
  if (refresh) {
    const item = items.find(item => item.id === session);
    if (item && item.server_id !== sessionServer) {
      sessionServer = item.server_id;
      void chatServer.select(session, sessionServer);
    }
    if (item && !loading && !sending && !currentRun && activity !== activityKey(item.last_run, item.last_state)) await loadThread(view);
  } else if (!session && items.length) await open((restore && items.find(item => item.id === savedSession())) || items[0]);
  else if (!session && desktop) {
    document.body.classList.add('desktop-home');
    $('session-title').textContent = 'orquestrator';
    $('thread').hidden = false;
    syncButtons();
  }
}

function filterChats() {
  const query = $('search-chat').value.trim().toLocaleLowerCase();
  let visible = 0;
  for (const row of $('sessions').children) {
    row.hidden = !row.textContent.toLocaleLowerCase().includes(query);
    if (!row.hidden) visible++;
  }
  $('chat-search-empty').hidden = !query || visible > 0;
}
$('search-chat').oninput = filterChats;
$('composer-model').onclick = () => {
  $('codex').open = true;
  ($('model-form').hidden ? $('link') : $('model')).focus();
};
$('new-chat').onclick = async () => {
  const owner = token;
  $('new-chat').disabled = true;
  try {
    const item = await api('/sessions', {title:'Nueva conversación'});
    if (!owner || token !== owner) return;
    await open(item);
    await list();
    if (session === item.id) $('prompt').focus();
  } catch (error) { if (token === owner) note(error.message); }
  finally { $('new-chat').disabled = false; }
};

const activityKey = (run, state) => run ? `${run}:${state}` : '';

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
  images.showSent(message('Vos', turn.prompt).frame, turn.id, turn.image_count);
  if (turn.patches) {
    drawChatPatches($('messages'), turn.patches);
    return null;
  }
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
  sessionServer = item.server_id;
  void chatServer.select(session, sessionServer);
  summaries.attach(session);
  savedSession(session);
  document.body.classList.remove('desktop-home');
  currentRun = undefined;
  sending = false;
  $('prompt').value = '';
  images.clearDraft();
  images.clearHistory();
  $('messages').replaceChildren();
  $('session-title').textContent = item.title;
  for (const button of $('sessions').querySelectorAll('button')) {
    if (button.dataset.session === session) button.setAttribute('aria-current','true');
    else button.removeAttribute('aria-current');
  }
  activity = undefined;
  await loadThread(view);
}

async function loadThread(view) {
  loading = true;
  syncButtons();
  try {
    const turns = await api('/sessions/' + session + '/runs');
    if (view !== generation) return;
    $('thread').hidden = false;
    images.clearHistory();
    $('messages').replaceChildren();
    const last = turns.at(-1);
    activity = activityKey(last?.id, last?.state);
    for (const turn of turns) {
      if (turn === last && turn.state === 'running') {
        const content = draw(turn);
        watch(turn.id, content, view);
      } else draw(turn);
    }
  } finally {
    if (view === generation) { loading = false; syncButtons(); }
  }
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
  const initial = content.textContent === 'Preparando una respuesta…' ? '' : content.textContent;
  const monitor = async () => {
    let attempts = 0;
    while (!controller.signal.aborted && view === generation) {
      try {
        const response = await fetch(`/api/runs/${id}/events?after=${cursor}`, {
          headers: bearerHeader(owner), signal: controller.signal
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
                if (output.length >= initial.length) content.textContent = output;
              } else {
                activity = activityKey(id, event.kind);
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
        if (controller.signal.aborted) return;
        if (attempts >= 4) throw error;
      }
      if (++attempts >= 5) throw new Error('Se perdió el flujo de la respuesta. Volvé a abrir la conversación para consultar su estado.');
      await new Promise(resolve => setTimeout(resolve, 650));
    }
  };
  void monitor().catch(error => {
    if (view === generation && !controller.signal.aborted) {
      activity = undefined;
      note(error.message);
    }
  })
    .finally(() => {
      if (view === generation && currentRun === id) {
        currentRun = undefined;
        syncButtons();
        if (activeSettings?.backup && !['starting','waiting'].includes(activeSettings.link.state)) {
          void settings().catch(() => {});
        }
      }
    });
}

async function enterPanel() {
  await settings();
  await list({restore: true});
  scheduleSessions(token);
  $('login').hidden = true;
  $('show-chat').click();
  $('workspace-nav').hidden = false;
  $('logout').hidden = false;
  note('');
}

async function webAuth(action, body) {
  const response = await fetch('/web-auth/' + action, {
    method: body === undefined ? 'GET' : 'POST',
    headers: body === undefined ? {} : {'Content-Type':'application/json'},
    body: body === undefined ? undefined : JSON.stringify(body),
  });
  const result = await response.json();
  if (!response.ok) throw new Error(result.error ?? 'No se pudo iniciar sesión.');
  return result;
}

function showLogin(mode) {
  loginMode = mode;
  const setup = mode === 'setup';
  $('login-form').hidden = mode !== 'token';
  $('web-login-form').hidden = mode === 'token';
  $('web-login-setup').hidden = !setup;
  $('web-setup-code').required = setup;
  $('web-password').autocomplete = setup ? 'new-password' : 'current-password';
  $('web-login-submit').textContent = setup ? 'Crear cuenta' : 'Entrar';
  $('login-description').textContent = setup ? 'Elegí tu usuario y una contraseña de al menos 12 caracteres.'
    : mode === 'password' ? 'Ingresá con tu usuario y contraseña.'
    : 'Usá el token que aparece en la ventana del daemon.';
}

$('login-form').onsubmit = async event => {
  event.preventDefault();
  token = $('token').value.trim();
  try {
    await enterPanel();
    event.target.reset();
  } catch (error) {
    token = '';
    note(error.message);
  }
};

$('web-login-form').onsubmit = async event => {
  event.preventDefault();
  const button = $('web-login-submit');
  button.disabled = true;
  try {
    const setup = loginMode === 'setup';
    await webAuth(setup ? 'setup' : 'login', {
      username: $('web-username').value,
      password: $('web-password').value,
      ...(setup ? {code:$('web-setup-code').value.trim()} : {}),
    });
    showLogin('password');
    event.target.reset();
    token = WEB_SESSION;
    await enterPanel();
  } catch (error) {
    token = '';
    note(error.message);
  } finally {
    button.disabled = false;
  }
};

$('logout').onclick = async () => {
  if (!workbench.canLeave()) return;
  if (token === WEB_SESSION) {
    try { await webAuth('logout', {}); }
    catch (error) { note(error.message); return; }
  }
  token = '';
  projects.reset();
  servers.reset();
  $('workspace-nav').hidden = true;
  session = '';
  sessionServer = undefined;
  chatServer.reset();
  workbench.reset();
  summaries.attach('');
  generation++;
  settingsVersion++;
  loading = false;
  clearTimeout(sessionTimer);
  clearTimeout(deviceTimer);
  streaming?.abort();
  $('workspace').hidden = true;
  $('thread').hidden = true;
  $('login').hidden = false;
  $('logout').hidden = true;
  $('provider-label').textContent = '';
  $('search-chat').value = '';
  filterChats();
  $('session-title').textContent = 'Elegí una conversación';
  images.clearDraft();
  images.clearHistory();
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
async function startDevice(account) {
  const owner = token;
  const version = ++settingsVersion;
  $('link').disabled = true;
  for (const button of $('codex-backup-accounts').querySelectorAll('button')) button.disabled = true;
  try {
    const path = account === 0 ? '/codex/device' : '/codex/accounts/' + account + '/device';
    const link = await api(path, {});
    if (owner === token && version === settingsVersion) {
      activeSettings.link_account = account;
      showDevice(link);
    }
  } catch (error) {
    if (owner === token && version === settingsVersion) {
      note(error.message);
      await settings().catch(() => showDevice(activeSettings.link));
    }
  }
}

$('link').onclick = () => void startDevice(0);
$('model-form').onsubmit = async event => {
  event.preventDefault();
  try {
    await api('/model', {model:$('model').value});
    await settings();
    note('Modelo guardado.');
  } catch (error) { note(error.message); }
};
$('prompt').addEventListener('input', syncButtons);
$('compose').onsubmit = async event => {
  event.preventDefault();
  const prompt = $('prompt').value.trim();
  const imageCount = images.count();
  if (!imageCount && chatServer.isCloneRequest(prompt)) {
    void chatServer.reviewClone(prompt);
    return;
  }
  if (!imageCount && chatServer.isPatchRequest(prompt)) {
    void chatServer.review(prompt);
    return;
  }
  if ((!session && !desktop) || $('send').disabled) return;
  if (!prompt && !imageCount) return;
  if (imageCount && !activeSettings?.demo &&
      !activeSettings?.models.some(model => model.id === activeSettings.selected && model.accepts_images)) {
    note('Elegí un modelo que acepte imágenes desde el panel de Codex.');
    return;
  }
  const view = generation;
  sending = true;
  syncButtons();
  try {
    if (!session && desktop) {
      const created = await api('/sessions', {title:[...prompt].slice(0,48).join('') || 'Consulta con imágenes'});
      if (view !== generation) return;
      session = created.id;
      summaries.attach(session);
      savedSession(session);
      document.body.classList.remove('desktop-home');
      $('session-title').textContent = created.title;
      await list();
      if (view !== generation) return;
    }
    const attachments = await images.payload();
    if (view !== generation) return;
    const response = await api('/sessions/'+session+'/runs', {prompt, images:attachments});
    if (view !== generation) return;
    event.target.reset();
    note('');
    images.clearDraft();
    images.showSent(message('Vos', prompt).frame, response.run, imageCount);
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
} else {
  const setupCode = new URLSearchParams(location.hash.slice(1)).get('setup');
  if (setupCode) history.replaceState(null, '', location.pathname + location.search);
  void webAuth('status').then(async view => {
    showLogin(view.mode);
    if (view.mode === 'setup' && setupCode) $('web-setup-code').value = setupCode;
    if (view.authenticated) {
      token = WEB_SESSION;
      await enterPanel();
    }
  }).catch(error => {
    token = '';
    note(error.message);
  });
}
