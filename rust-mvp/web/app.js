import { setupProjects } from './projects.js';
import { setupSummary } from './summary.js';
import { setupServers } from './servers.js';
import { setupImages } from './chat-images.js';
import { drawChatPatches, setupChatServer } from './chat-server.js';
import { setupWorkbench } from './workbench.js';

const $ = id => document.getElementById(id);
const WEB_SESSION = 'web-session';
let token = '';
let loginMode = 'token';
let session = '';
let sessionServer;
let sessionDirectory;
let sessionModel;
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
let newChatRequest = 0;
let projectListRequest = 0;
let inventoryRequest = 0;
let sessionItems = [];
let sshInventory = [];
let sshTerminals;
let sshStatusRequest;
let sshStatusTimer;
const projectNames = new Map();
const narrowWorkspace = matchMedia('(max-width: 900px)');
const toolRail = matchMedia('(min-width: 1100px)');
let sidebarOpen = !narrowWorkspace.matches;
let toolsOpen = false;
let developmentOnly = false;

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
function layoutChat() {
  const launcher = !developmentOnly && !toolsOpen && toolRail.matches;
  $('workspace').classList.toggle('development-only', developmentOnly);
  $('workspace').classList.toggle('with-tools', developmentOnly || toolsOpen || launcher);
  $('workspace').classList.toggle('with-sidebar', !developmentOnly && sidebarOpen);
  $('chat-main').hidden = developmentOnly;
  $('chat-sidebar').hidden = developmentOnly || !sidebarOpen;
  $('chat-sidebar-toggle').setAttribute('aria-expanded', String(sidebarOpen));
  $('chat-tools-toggle').setAttribute('aria-expanded', String(toolsOpen));
  $('chat-tools-close').hidden = developmentOnly;
  $('tools-launcher').hidden = !launcher;
}
toolRail.addEventListener('change', layoutChat);

function showChatTools(tool, focus = true) {
  toolsOpen = true;
  layoutChat();
  workbench.show(undefined, undefined, tool);
  if (focus) $('workbench-heading').focus();
}
for (const button of document.querySelectorAll('[data-launch-tool]')) {
  button.onclick = () => showChatTools(button.dataset.launchTool);
}

$('chat-tools-toggle').onclick = () => {
  if (!toolsOpen) showChatTools();
  else {
    toolsOpen = false;
    workbench.hide();
    layoutChat();
  }
};
$('chat-tools-close').onclick = () => {
  $('chat-tools-toggle').click();
  $('chat-tools-toggle').focus();
};
$('chat-sidebar-toggle').onclick = () => {
  sidebarOpen = !sidebarOpen;
  layoutChat();
  if (sidebarOpen) $('new-chat').focus();
};
$('chat-sidebar-close').onclick = () => {
  $('chat-sidebar-toggle').click();
  $('chat-sidebar-toggle').focus();
};
narrowWorkspace.addEventListener('change', event => {
  sidebarOpen = !event.matches;
  layoutChat();
});
$('manage-chat-projects').onclick = () => $('show-projects').click();

const settingsTabs = [...document.querySelectorAll('[data-settings]')];
let settingsFrom;
function showSettingsTab(tab) {
  for (const button of settingsTabs) {
    const active = button.dataset.settings === tab;
    button.setAttribute('aria-pressed', String(active));
    const section = $(button.getAttribute('aria-controls'));
    section.hidden = !active;
    if (active) section.querySelector('h1').focus();
  }
}
for (const button of settingsTabs) button.onclick = () => showSettingsTab(button.dataset.settings);

function setSection(name) {
  for (const section of ['chat','projects','servers','workbench','settings']) {
    $('show-' + section).setAttribute('aria-pressed', String(section === name));
  }
  $('settings-view').hidden = name !== 'settings';
  document.body.classList.toggle('settings-active', name === 'settings');
}
$('show-settings').onclick = () => {
  settingsFrom = document.activeElement;
  workbench.hide();
  projects.hide();
  servers.hide();
  $('workspace').hidden = true;
  setSection('settings');
  showSettingsTab('models');
};
$('settings-back').onclick = () => {
  $('show-chat').click();
  (settingsFrom === $('prompt') || settingsFrom === $('composer-model') ? settingsFrom : $('show-settings')).focus();
};
$('settings-logout').onclick = () => $('logout').click();

$('show-chat').onclick = () => {
  const wasDevelopment = developmentOnly;
  if (!workbench.setChat(session, sessionDirectory, sessionServer)) return;
  developmentOnly = false;
  projects.hide();
  servers.hide();
  $('workspace').hidden = false;
  setSection('chat');
  layoutChat();
  if (toolsOpen && ($('workbench').hidden || wasDevelopment)) showChatTools(undefined, false);
  else if (!toolsOpen) workbench.hide();
  void loadChatProjects().catch(error => note(error.message));
  void loadSshInventory();
};
$('show-projects').onclick = () => {
  workbench.hide();
  servers.hide();
  $('workspace').hidden = true;
  setSection('projects');
  void projects.show().catch(error => note(error.message));
};
function showServers(id) {
  workbench.hide();
  projects.hide();
  $('workspace').hidden = true;
  setSection('servers');
  void servers.show(id);
}
$('show-servers').onclick = () => showServers();
function showWorkbench(chat, objective, tool) {
  if (!workbench.setChat(undefined)) return;
  projects.hide();
  servers.hide();
  developmentOnly = true;
  $('workspace').hidden = false;
  layoutChat();
  setSection('workbench');
  workbench.show(chat, objective, tool);
  $('workbench-heading').focus();
}
$('show-workbench').onclick = () => showWorkbench();
$('chat-improvements').onclick = () => {
  if (session && !sessionServer) {
    const objective = $('prompt').value.trim().slice(0, 1200);
    showWorkbench(session, objective, 'improvements');
  }
};
$('chat-terminal-open').onclick = () => {
  const selected = session;
  const view = generation;
  if (selected && sessionServer) {
    if (sessionDirectory) {
      showChatTools('terminal');
      return;
    }
    void workbench.ssh(selected, () => showChatTools('terminal'), () => view === generation && !$('chat-main').hidden && !$('workspace').hidden)
      .catch(error => note(error.message));
  }
};
function openChatSshFolder() {
  const selected = session;
  const view = generation;
  if (selected && sessionServer) {
    void workbench.remoteWorkspace(selected, sessionDirectory, sessionServer, () => showChatTools('files'), () => view === generation && !$('chat-main').hidden && !$('workspace').hidden)
      .catch(error => note(error.message));
  }
}
$('chat-workspace-open').onclick = openChatSshFolder;
$('workbench-bound-ssh-open').onclick = openChatSshFolder;
function syncButtons() {
  const linking = ['starting', 'waiting'].includes(activeSettings?.link.state);
  const text = $('prompt').value.trim();
  const sshRequest = !images.count() && (chatServer.isPatchRequest(text) || chatServer.isCloneRequest(text));
  $('send').disabled = isSlashCommand(text) ? false
    : loading || sending || !!currentRun || (!sshRequest && (linking || !effectiveModel()));
  $('cancel').hidden = !currentRun;
  $('chat-improvements').hidden = !session || !!sessionDirectory || !!sessionServer || activeSettings?.demo !== false;
  images.lock(sending);
}

function providerLabel(view = activeSettings) {
  return view?.demo ? 'Demo local' : view?.api_mode ? 'OpenAI API' : 'Codex (OpenAI)';
}

function effectiveModel() {
  if (activeSettings?.demo) return 'demo';
  if (!activeSettings || (session && sessionModel === undefined)) return undefined;
  const id = sessionModel ?? activeSettings.selected;
  return activeSettings.models.some(model => model.id === id) ? id : undefined;
}

function modelLabel(model) {
  return `${providerLabel()} · ${model.name} · ${model.accepts_images ? 'Imágenes' : 'Texto'}`;
}

function renderComposerModel() {
  if (!activeSettings) return;
  const label = providerLabel();
  const id = effectiveModel();
  const model = activeSettings.models.find(item => item.id === id);
  $('provider-label').textContent = id && !activeSettings.demo ? `${label} · ${id}` : label;
  $('composer-model').hidden = false;
  $('composer-model').textContent = activeSettings.demo ? `${label} · Modelo simulado`
    : model ? modelLabel(model) : sessionModel ? `${label} · Modelo guardado no disponible` : `${label} · Elegir modelo`;
  $('settings-chat-model').hidden = !session || activeSettings.demo;
}

async function settings() {
  const owner = token;
  const version = ++settingsVersion;
  const view = await api('/settings');
  if (token !== owner || !owner || version !== settingsVersion) return;
  activeSettings = view;
  $('settings-provider').textContent = providerLabel(view);
  $('provider-scope').textContent = view.demo
    ? 'Esta demostración usa un modelo simulado. No conecta cuentas ni envía mensajes a un proveedor.'
    : view.api_mode
      ? 'Este motor usa OpenAI API, configurada en el servidor. No se pueden agregar cuentas ni cambiar a Codex desde este panel.'
      : 'Este motor solo ofrece Codex. Vincular o cambiar una cuenta modifica la conexión del motor, no el modelo de esta conversación.';
  $('codex').hidden = view.demo;
  $('codex-badge').textContent = view.demo ? 'Demo' : view.connected ? 'Disponible' : view.api_mode ? 'No disponible' : 'Sin vincular';
  renderComposerModel();
  $('model-form').hidden = !view.models.length;
  const options = [
    new Option('Selecciona un modelo', '', !view.selected, !view.selected),
    ...view.models.map(model => new Option(modelLabel(model), model.id, false, model.id === view.selected))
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
  $('codex-backup').hidden = activeSettings.api_mode || accounts.length === 0;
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
    ? (activeSettings.link_account ? 'Autoriza la reserva ' + activeSettings.link_account + ' en OpenAI.' : 'Autoriza tu cuenta principal en OpenAI.')
    : link.state === 'starting' ? 'Solicitando código…'
    : link.state === 'failed' ? link.message
    : diagnostic ?? (activeSettings.connected
      ? (activeSettings.models.length ? 'Catálogo de modelos disponible.' : 'OpenCode no encontró modelos compatibles.')
      : activeSettings.api_mode ? 'OpenCode no informa una conexión activa con OpenAI API.'
        : 'Vincula una cuenta para cargar los modelos.');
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
  sessionItems = items;
  renderChatLists();
  if (refresh) {
    const item = items.find(item => item.id === session);
    if (item && item.server_id !== sessionServer) {
      sessionServer = item.server_id;
      updateComposerScope(item);
      void chatServer.select(session, sessionServer);
    }
    if (item && !loading && !sending && !currentRun && activity !== activityKey(item.last_run, item.last_state)) await loadThread(view);
  } else if (!session && items.length) await open((restore && items.find(item => item.id === savedSession())) || items[0]);
  else if (!session) {
    $('session-title').textContent = 'Nuevo chat';
    $('thread').hidden = false;
    $('chat-welcome').hidden = false;
    updateComposerScope();
    syncButtons();
  }
}

function makeChatRow(item) {
  const li = document.createElement('li');
  li.className = 'chat-entry';
  const button = document.createElement('button');
  button.type = 'button';
  button.textContent = item.title;
  button.append(document.createElement('small'));
  button.dataset.session = item.id;
  button.dataset.project = item.project_id ?? '';
  button.dataset.directory = item.directory ?? '';
  if (item.id === session) button.setAttribute('aria-current','true');
  button.addEventListener('click', () => {
    if (narrowWorkspace.matches) {
      sidebarOpen = false;
      layoutChat();
      $('session-title').focus();
    }
    void open(item).catch(error => note(error.message));
  });
  li.append(button);
  return li;
}

function sshCheck(item) {
  const tested = Date.parse(item.tested_at);
  const label = item.last_test === 'ok' ? 'Última prueba correcta'
    : item.last_test === 'demo' ? 'Última prueba simulada'
    : item.last_test ? 'Última prueba fallida' : 'Sin prueba de conexión';
  return Number.isFinite(tested) ? `${label}: ${new Date(tested).toLocaleString(document.documentElement.lang)}` : label;
}

function updateSshStatus() {
  for (const row of $('ssh-workspaces').children) {
    const state = sshTerminals?.get(row.dataset.serverId);
    const label = state === 'active' ? 'Conexión SSH activa'
      : state === 'pending' ? 'Conexión SSH pendiente de confirmación'
      : sshTerminals ? 'Sin conexión SSH activa' : 'Estado de conexión SSH no disponible';
    const dot = row.querySelector('.ssh-live-dot');
    if (dot.title === label) continue;
    dot.classList.toggle('active', state === 'active');
    dot.title = label;
    dot.setAttribute('aria-label', label);
    row.querySelector('.ssh-live-status').textContent = label;
  }
}

function stopSshStatus() {
  clearTimeout(sshStatusTimer);
  sshStatusRequest?.abort();
  sshStatusRequest = undefined;
  sshTerminals = undefined;
}

async function refreshSshStatus() {
  const request = new AbortController();
  sshStatusRequest = request;
  const deadline = setTimeout(() => request.abort(), 2500);
  try {
    const states = await api('/terminals/ssh-status', undefined, 'GET', request.signal);
    if (sshStatusRequest === request) sshTerminals = new Map(Object.entries(states));
  } catch {
    if (sshStatusRequest === request) sshTerminals = undefined;
  } finally {
    clearTimeout(deadline);
    if (sshStatusRequest === request) {
      updateSshStatus();
      sshStatusTimer = setTimeout(refreshSshStatus, 1000);
    }
  }
}

document.addEventListener('visibilitychange', () => {
  stopSshStatus();
  updateSshStatus();
  if (!document.hidden && token && $('login').hidden) void refreshSshStatus();
});

const chatListKey = items => items.map(({id, title, project_id, directory}) => [id, title, project_id, directory]);
const chatRows = () => $('chat-sidebar').querySelectorAll('.chat-entry');

function groupChats(items) {
  const folders = new Map();
  const rows = [];
  for (const item of items) {
    if (!item.directory) {
      rows.push(makeChatRow(item));
      continue;
    }
    let list = folders.get(item.directory);
    if (!list) {
      const folder = document.createElement('li');
      folder.className = 'chat-folder';
      const label = document.createElement('span');
      label.textContent = item.directory;
      list = document.createElement('ul');
      list.setAttribute('aria-label', item.directory);
      folder.append(label, list);
      rows.push(folder);
      folders.set(item.directory, list);
    }
    list.append(makeChatRow(item));
  }
  return rows;
}

function renderChatLists() {
  const local = $('sessions');
  const localItems = sessionItems.filter(item => !item.server_id);
  const localKey = JSON.stringify(chatListKey(localItems));
  if (local.dataset.list !== localKey) {
    local.replaceChildren(...groupChats(localItems));
    local.dataset.list = localKey;
  }

  const groups = new Map(sshInventory.map(item => [item.id, {item, chats:[], check:sshCheck(item)}]));
  for (const chat of sessionItems) {
    if (!chat.server_id) continue;
    if (!groups.has(chat.server_id)) {
      groups.set(chat.server_id, {
        item:{id:chat.server_id, name:'Servidor SSH no disponible'},
        chats:[], check:'No se pudo consultar el servidor',
      });
    }
    groups.get(chat.server_id).chats.push(chat);
  }
  const remote = $('ssh-workspaces');
  const remoteKey = JSON.stringify([...groups.values()].map(({item, chats, check}) =>
    [item.id, item.name, item.host, item.port, check, chatListKey(chats)]));
  if (remote.dataset.list !== remoteKey) {
    const expanded = new Set([...remote.querySelectorAll('details[open]')].map(details => details.parentElement.dataset.serverId));
    remote.replaceChildren(...[...groups.values()].map(({item, chats, check}) => {
      const row = document.createElement('li');
      row.className = 'ssh-workspace';
      row.dataset.serverId = item.id;
      const details = document.createElement('details');
      details.open = expanded.has(item.id);
      const toggle = document.createElement('summary');
      const name = document.createElement('span');
      name.textContent = item.name;
      toggle.append(name);
      const dot = document.createElement('span');
      dot.className = 'ssh-live-dot';
      dot.setAttribute('role', 'img');
      toggle.append(dot);
      const card = document.createElement('div');
      card.className = 'ssh-inspection';
      const address = document.createElement('strong');
      const host = item.host?.includes(':') ? `[${item.host}]` : item.host;
      address.textContent = host ? `${host}:${item.port}` : item.name;
      const count = document.createElement('p');
      count.textContent = chats.length === 1 ? '1 conversación' : `${chats.length} conversaciones`;
      const state = document.createElement('p');
      state.className = 'ssh-live-status';
      const lastCheck = document.createElement('p');
      lastCheck.textContent = check;
      card.append(address, count, state, lastCheck);
      // Saved SSH servers do not store a workspace root. A path opened in the editor is not one.
      if (host) {
        const actions = document.createElement('div');
        actions.className = 'actions';
        for (const [label, action] of [
          ['Nuevo chat SSH', () => void newChat(item)],
          ['Abrir servidor', () => showServers(item.id)],
        ]) {
          const button = document.createElement('button');
          button.type = 'button';
          button.className = 'secondary';
          button.textContent = label;
          button.onclick = action;
          actions.append(button);
        }
        card.append(actions);
      }
      details.append(toggle, card);
      const children = document.createElement('ul');
      children.className = 'ssh-conversations';
      children.setAttribute('aria-label', `Conversaciones SSH: ${item.name}`);
      children.append(...groupChats(chats));
      row.append(details, children);
      return row;
    }));
    remote.dataset.list = remoteKey;
  }
  updateSshStatus();
  updateChatProjectLabels();
}

async function loadSshInventory() {
  const owner = token;
  const request = ++inventoryRequest;
  const status = $('ssh-inventory-status');
  try {
    const items = await api('/servers');
    if (!owner || token !== owner || request !== inventoryRequest) return;
    sshInventory = items.map(({id, name, host, port, tested_at, last_test}) =>
      ({id, name, host, port, tested_at, last_test}));
    renderChatLists();
    const current = sessionItems.find(item => item.id === session);
    if (current) updateComposerScope(current);
    status.hidden = items.length > 0;
    status.textContent = items.length ? '' : 'No hay servidores SSH guardados.';
  } catch {
    if (owner && token === owner && request === inventoryRequest) {
      status.textContent = 'No se pudieron cargar los servidores SSH.';
      status.hidden = false;
    }
  }
}

function projectLabel(id) {
  return `${projectNames.get(id) ?? 'Proyecto'} · ${id.slice(0, 8)}`;
}

function updateChatProjectLabels() {
  for (const row of chatRows()) {
    const button = row.firstElementChild;
    const id = button.dataset.project;
    button.querySelector('small').textContent = id ? projectLabel(id) : 'Sin proyecto';
  }
  filterChats();
}

async function loadChatProjects() {
  const owner = token;
  const request = ++projectListRequest;
  const items = await api('/projects');
  if (!owner || owner !== token || request !== projectListRequest) return;
  projectNames.clear();
  for (const {id, title} of items) projectNames.set(id, title);
  const filter = $('chat-project-filter');
  const previous = filter.value;
  filter.replaceChildren(new Option('Todos los proyectos', 'all'), new Option('Sin proyecto', 'none'),
    ...items.map(({id}) => new Option(projectLabel(id), id)));
  filter.value = projectNames.has(previous) || previous === 'none' ? previous : 'all';
  updateChatProjectLabels();
  const current = sessionItems.find(item => item.id === session);
  if (current) updateComposerScope(current);
}

function filterChats() {
  const query = $('search-chat').value.trim().toLocaleLowerCase();
  const project = $('chat-project-filter').value;
  let visible = 0;
  for (const row of chatRows()) {
    const id = row.firstElementChild.dataset.project;
    const directory = row.firstElementChild.dataset.directory;
    row.hidden = (project !== 'all' && id !== (project === 'none' ? '' : project))
      || !`${row.textContent} ${directory}`.toLocaleLowerCase().includes(query);
    if (!row.hidden) visible++;
  }
  for (const folder of $('chat-sidebar').querySelectorAll('.chat-folder')) {
    folder.hidden = !folder.querySelector('.chat-entry:not([hidden])');
  }
  $('chat-search-empty').hidden = visible > 0;
}
$('search-chat').oninput = filterChats;
$('chat-project-filter').onchange = filterChats;

export function openProviderConnection(source = document.activeElement) {
  $('show-settings').click();
  settingsFrom = source;
  $('codex').open = true;
}

const modelDialog = $('chat-model-dialog');
let savingChatModel = false;
function openChatModels() {
  if (modelDialog.open) return;
  const options = activeSettings?.models ?? [];
  const selected = effectiveModel();
  const available = !!session && sessionModel !== undefined && !!options.length;
  $('chat-model-form').hidden = !available;
  $('chat-model-scope').textContent = session
    ? `${providerLabel()} · ${$('session-title').textContent}. El cambio se aplica a los mensajes nuevos de esta conversación.`
    : providerLabel();
  $('chat-model-status').textContent = activeSettings?.demo
    ? 'La demostración usa un modelo simulado y no permite cambiarlo.'
    : !session ? 'Crea una conversación con /new antes de asignarle un modelo.'
      : sessionModel === undefined ? 'No se pudo consultar el modelo de esta conversación. Vuelve a abrirla e inténtalo de nuevo.'
        : !options.length ? 'No hay modelos disponibles. Revisa la conexión del proveedor.'
          : sessionModel && !selected ? 'El modelo guardado ya no está disponible. Selecciona otro.' : '';
  const placeholder = new Option('Selecciona un modelo', '', !selected, !selected);
  placeholder.disabled = true;
  $('chat-model').replaceChildren(placeholder, ...options.map(model =>
    new Option(modelLabel(model) + (!sessionModel && model.id === selected ? ' · Predeterminado' : ''), model.id, false, model.id === selected)));
  modelDialog.showModal();
  (available ? $('chat-model') : $('chat-model-close')).focus();
}
$('composer-model').onclick = openChatModels;
$('settings-chat-model').onclick = () => {
  $('settings-back').click();
  $('prompt').focus();
  openChatModels();
};
$('chat-model-close').onclick = () => modelDialog.close();
$('chat-model-connect').onclick = () => {
  modelDialog.close();
  openProviderConnection();
};
modelDialog.oncancel = event => { if (savingChatModel) event.preventDefault(); };
$('chat-model-form').onsubmit = async event => {
  event.preventDefault();
  const id = session;
  const view = generation;
  if (!id || savingChatModel || !modelDialog.open) return;
  const controls = [$('chat-model'), $('chat-model-save'), $('chat-model-connect'), $('chat-model-close')];
  savingChatModel = true;
  for (const control of controls) control.disabled = true;
  $('chat-model-status').textContent = 'Guardando modelo…';
  try {
    const result = await api(`/sessions/${id}/model`, {model:$('chat-model').value});
    if (view !== generation) return;
    sessionModel = result.selected;
    renderComposerModel();
    syncButtons();
    modelDialog.close();
    note('Modelo guardado para esta conversación.');
  } catch (error) {
    if (view === generation) $('chat-model-status').textContent = error.message;
  } finally {
    savingChatModel = false;
    for (const control of controls) control.disabled = false;
  }
};

const promptInput = $('prompt');
const slashMenu = $('slash-menu');
const slashOptions = $('slash-options');
const commonSlashCommands = [
  ['connect', 'Ver el proveedor y administrar la conexión', () => openProviderConnection(promptInput)],
  ['models', 'Elegir el modelo de esta conversación', openChatModels],
  ['new', 'Crear una conversación', () => $('new-chat').click()],
  ['sessions', 'Buscar conversaciones', () => {
    if (!sidebarOpen) $('chat-sidebar-toggle').click();
    $('search-chat').focus();
  }],
];
function slashCommands() {
  return !images.count() && chatServer.isPatchRequest('/parches')
    ? [...commonSlashCommands, ['parches', 'Revisar actualizaciones de seguridad del servidor', () => void chatServer.review('/parches')]]
    : commonSlashCommands;
}
function isSlashCommand(text) {
  return /^\/(?:[a-z0-9_-]+(?:[ \t].*)?)?$/i.test(text);
}
function closeSlashMenu() { slashMenu.hidden = true; }
function activateSlashCommand(action) {
  closeSlashMenu();
  promptInput.value = '';
  promptInput.focus();
  note('');
  syncButtons();
  action();
}
function renderSlashMenu() {
  const query = /^\/([a-z0-9_-]*)$/i.exec(promptInput.value.trim());
  if (!query) return closeSlashMenu();
  const matches = slashCommands().filter(([name]) => name.startsWith(query[1].toLowerCase()));
  slashOptions.replaceChildren(...matches.map(([name, description, action]) => {
    const row = document.createElement('li');
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'secondary';
    button.textContent = '/' + name;
    const label = document.createElement('span');
    label.textContent = description;
    button.append(label);
    button.onclick = () => activateSlashCommand(action);
    row.append(button);
    return row;
  }));
  $('slash-empty').hidden = matches.length > 0;
  slashMenu.hidden = false;
}
promptInput.addEventListener('focus', renderSlashMenu);
promptInput.addEventListener('input', () => {
  renderSlashMenu();
  syncButtons();
});
$('compose').addEventListener('focusout', event => {
  if (!$('compose').contains(event.relatedTarget)) closeSlashMenu();
});
$('compose').addEventListener('keydown', event => {
  if (slashMenu.hidden || event.isComposing || event.altKey || event.ctrlKey || event.metaKey || event.shiftKey) return;
  const options = [...slashOptions.querySelectorAll('button')];
  const index = options.indexOf(event.target);
  if (event.target !== promptInput && index === -1) return;
  if (event.key === 'Escape') {
    event.preventDefault();
    promptInput.focus();
    closeSlashMenu();
  } else if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
    event.preventDefault();
    const target = event.key === 'ArrowDown' ? options[(index + 1) % options.length]
      : options[index <= 0 ? options.length - 1 : index - 1];
    target?.focus();
  } else if (event.key === 'Enter' && event.target === promptInput) {
    event.preventDefault();
    options[0]?.click();
  }
});

const newChatDialog = $('new-chat-dialog');
const createChatButton = $('create-chat');
const cancelNewChat = $('cancel-new-chat');
const projectPicker = $('chat-project');
const newChatStatus = $('new-chat-status');
const folderPicker = $('new-chat-folder');
const locationPicker = $('new-chat-location');

function updateFolderPicker() {
  const remote = !!locationPicker.value;
  folderPicker.placeholder = remote ? '/srv/proyecto' : 'Ruta absoluta';
  $('new-chat-folder-help').textContent = remote
    ? 'Indica la ruta absoluta en el servidor seleccionado. No se conecta al servidor al crear el chat.'
    : 'Indica la ruta absoluta en el equipo donde se ejecuta Orquestrator.';
}
locationPicker.onchange = () => {
  folderPicker.value = '';
  updateFolderPicker();
};

$('new-chat').onclick = () => void newChat();
async function newChat(server) {
  if (newChatDialog.open) return;
  const owner = token;
  const request = ++newChatRequest;
  const current = () => token === owner && newChatDialog.open && request === newChatRequest;
  $('create').reset();
  const locations = new Map(sshInventory.map(item => [item.id, item]));
  if (server) locations.set(server.id, server);
  locationPicker.replaceChildren(new Option('Equipo del motor', ''), ...[...locations.values()].map(item =>
    new Option(`SSH · ${item.name} · ${item.host}:${item.port} · ${item.id.slice(0, 8)}`, item.id)));
  locationPicker.value = server?.id ?? '';
  updateFolderPicker();
  projectPicker.replaceChildren(new Option('Sin proyecto', ''));
  createChatButton.disabled = true;
  cancelNewChat.disabled = false;
  newChatStatus.textContent = 'Cargando proyectos…';
  newChatDialog.showModal();
  try {
    const options = await api('/projects');
    if (!current()) return;
    projectPicker.append(...options.map(item => new Option(`${item.title} · ${item.id.slice(0, 8)}`, item.id)));
    const selectedProject = $('chat-project-filter').value;
    if (options.some(item => item.id === selectedProject)) projectPicker.value = selectedProject;
    newChatStatus.textContent = options.length ? '' : 'No hay proyectos registrados.';
  } catch (error) {
    if (current()) newChatStatus.textContent = `No se pudieron cargar los proyectos: ${error.message}`;
  } finally {
    if (current()) createChatButton.disabled = false;
  }
}

cancelNewChat.onclick = () => newChatDialog.close();
newChatDialog.oncancel = event => {
  if (cancelNewChat.disabled) event.preventDefault();
};

$('create').onsubmit = async event => {
  event.preventDefault();
  if (createChatButton.disabled) return;
  const owner = token;
  const request = newChatRequest;
  createChatButton.disabled = cancelNewChat.disabled = true;
  newChatStatus.textContent = '';
  try {
    const item = await api('/sessions', {
      title: $('title').value.trim() || 'Nueva conversación',
      directory: folderPicker.value,
      ...(projectPicker.value ? {project_id: projectPicker.value} : {}),
      ...(locationPicker.value ? {server_id: locationPicker.value} : {}),
    });
    if (!owner || token !== owner || request !== newChatRequest) return;
    newChatDialog.close();
    if ($('chat-project-filter').value !== 'all') {
      const id = item.project_id ?? 'none';
      $('chat-project-filter').value = id === 'none' || projectNames.has(id) ? id : 'all';
    }
    $('search-chat').value = '';
    if (narrowWorkspace.matches) {
      sidebarOpen = false;
      layoutChat();
    }
    await open(item);
    await list();
    if (session === item.id) $('prompt').focus();
  } catch (error) {
    if (token !== owner || request !== newChatRequest) return;
    if (newChatDialog.open) newChatStatus.textContent = error.message;
    else note(error.message);
  } finally {
    if (request === newChatRequest) createChatButton.disabled = cancelNewChat.disabled = false;
  }
};

function showChatContext(context, status) {
  const panel = $('chat-context');
  const label = $('chat-context-label');
  const content = $('chat-context-content');
  const summary = context?.summary;
  panel.hidden = !session;
  label.textContent = status ?? (context
    ? `Proyecto: ${context.project_title} · ${summary ? `Resumen cargado: ${summary.title}` : 'Sin resumen guardado'}`
    : 'Sin contexto de proyecto');
  label.title = context ? `ID del proyecto: ${context.project_id}${summary ? ` · ID del resumen: ${summary.id}` : ''}` : '';
  content.textContent = summary?.content ?? '';
  content.hidden = !summary;
}

function updateComposerScope(item) {
  const remote = item?.server_id;
  const server = sshInventory.find(server => server.id === remote);
  const device = $('composer-device-details');
  if (device.dataset.serverId !== (remote ?? '')) device.open = false;
  device.dataset.serverId = remote ?? '';
  $('composer-device').textContent = remote ? (server?.name ?? 'Servidor SSH no disponible') : 'Equipo del motor';
  const host = server?.host.includes(':') ? `[${server.host}]` : server?.host;
  $('composer-device-info').textContent = remote
    ? `SSH${server ? ` · ${host}:${server.port}` : ''} · ID: ${remote}`
    : 'Equipo donde se ejecuta Orquestrator. Puede ser distinto del dispositivo que muestra el panel.';
  const path = item?.directory ?? '';
  const folder = $('composer-folder-details');
  if ($('composer-folder-path').textContent !== path) folder.open = false;
  const separator = /^(?:[A-Za-z]:|\\\\)/.test(path) ? /[\\/]/ : '/';
  $('composer-folder').textContent = path.split(separator).filter(Boolean).at(-1) ?? path;
  $('composer-folder-path').textContent = path;
  folder.hidden = !path;
  $('composer-folder-unbound').hidden = !!path;
  $('welcome-heading').textContent = remote ? '¿En qué quieres trabajar por SSH?' : '¿En qué quieres trabajar?';
}

const activityKey = (run, state) => run ? `${run}:${state}` : '';
function followMessages(update, force = false) {
  const log = $('messages');
  const atEnd = log.scrollHeight - log.scrollTop - log.clientHeight < 48;
  update();
  if (force || atEnd) log.scrollTop = log.scrollHeight;
}

function message(role, text) {
  const frame = document.createElement('article');
  frame.className = role === 'Tú' ? 'message user' : 'message';
  const author = document.createElement('strong');
  author.textContent = role;
  const content = document.createElement('p');
  content.textContent = text;
  frame.append(author,content);
  $('messages').append(frame);
  return {frame,content};
}

function draw(turn) {
  images.showSent(message('Tú', turn.prompt).frame, turn.id, turn.image_count);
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
  if (!developmentOnly && !workbench.setChat(item.id, item.directory, item.server_id)) return;
  streaming?.abort();
  const view = ++generation;
  session = item.id;
  sessionServer = item.server_id;
  sessionDirectory = item.directory;
  sessionModel = activeSettings?.demo ? null : undefined;
  modelDialog.close();
  closeSlashMenu();
  if (toolsOpen && !developmentOnly) showChatTools(undefined, false);
  void chatServer.select(session, sessionServer);
  summaries.attach(session, item.project_id);
  savedSession(session);
  updateComposerScope(item);
  currentRun = undefined;
  sending = false;
  $('prompt').value = '';
  images.clearDraft();
  images.clearHistory();
  $('messages').replaceChildren();
  $('chat-welcome').hidden = true;
  $('thread').hidden = true;
  $('session-title').textContent = item.title;
  for (const row of chatRows()) {
    const button = row.firstElementChild;
    if (button.dataset.session === session) button.setAttribute('aria-current','true');
    else button.removeAttribute('aria-current');
  }
  activity = undefined;
  $('chat-context').open = false;
  loading = true;
  syncButtons();
  const selection = activeSettings?.demo ? Promise.resolve(null) : api('/sessions/' + item.id + '/model')
    .then(result => result.selected)
    .catch(error => { if (view === generation) note(error.message); });
  if (item.project_id) {
    showChatContext(null, 'Cargando contexto de proyecto…');
    try {
      const context = await api('/sessions/' + item.id + '/context');
      if (view !== generation) return;
      showChatContext(context);
    } catch {
      if (view !== generation) return;
      showChatContext(null, 'No se pudo consultar el contexto de proyecto.');
    }
  } else showChatContext(null);
  const selected = await selection;
  if (view !== generation) return;
  sessionModel = selected;
  renderComposerModel();
  await loadThread(view);
}

async function loadThread(view) {
  loading = true;
  syncButtons();
  try {
    const turns = await api('/sessions/' + session + '/runs');
    if (view !== generation) return;
    $('thread').hidden = false;
    $('chat-welcome').hidden = turns.length > 0;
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
    if ($('messages').clientHeight) $('messages').scrollTop = $('messages').scrollHeight;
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
                if (output.length >= initial.length) followMessages(() => { content.textContent = output; });
              } else {
                activity = activityKey(id, event.kind);
                if (event.kind === 'completed') followMessages(() => { content.textContent = event.text; });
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
  if (!document.hidden) void refreshSshStatus();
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
  stopSshStatus();
  newChatRequest++;
  projectListRequest++;
  inventoryRequest++;
  newChatDialog.close();
  $('create').reset();
  locationPicker.replaceChildren();
  projectPicker.replaceChildren();
  projects.reset();
  servers.reset();
  $('workspace-nav').hidden = true;
  setSection('chat');
  session = '';
  sessionServer = undefined;
  sessionDirectory = undefined;
  sessionModel = undefined;
  modelDialog.close();
  closeSlashMenu();
  sessionItems = [];
  sshInventory = [];
  updateComposerScope();
  $('composer-device-details').open = false;
  chatServer.reset();
  workbench.reset();
  developmentOnly = toolsOpen = false;
  sidebarOpen = !narrowWorkspace.matches;
  layoutChat();
  summaries.attach('');
  $('chat-context').open = false;
  showChatContext(null);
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
  projectNames.clear();
  $('chat-project-filter').replaceChildren(new Option('Todos los proyectos', 'all'), new Option('Sin proyecto', 'none'));
  $('sessions').replaceChildren();
  delete $('sessions').dataset.list;
  $('ssh-workspaces').replaceChildren();
  delete $('ssh-workspaces').dataset.list;
  $('ssh-inventory-status').hidden = true;
  filterChats();
  $('session-title').textContent = 'Selecciona una conversación';
  $('chat-welcome').hidden = false;
  images.clearDraft();
  images.clearHistory();
  $('messages').replaceChildren();
  note('');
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
    note('Modelo predeterminado del motor actualizado.');
  } catch (error) { note(error.message); }
};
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
  if (isSlashCommand(prompt)) {
    const command = slashCommands().find(([name]) => '/' + name === prompt.toLowerCase());
    if (command) activateSlashCommand(command[2]);
    else note('Comando desconocido o incompleto. Escribe / para ver los comandos disponibles.');
    return;
  }
  if ($('send').disabled) return;
  if (!prompt && !imageCount) return;
  if (imageCount && !activeSettings?.demo &&
      !activeSettings?.models.some(model => model.id === effectiveModel() && model.accepts_images)) {
    note('Selecciona un modelo que acepte imágenes con /models.');
    return;
  }
  const view = generation;
  sending = true;
  syncButtons();
  try {
    if (!session) {
      const created = await api('/sessions', {title:[...prompt].slice(0,48).join('') || 'Consulta con imágenes'});
      if (view !== generation) return;
      session = created.id;
      sessionModel = null;
      renderComposerModel();
      workbench.setChat(session);
      summaries.attach(session);
      savedSession(session);
      updateComposerScope(created);
      $('session-title').textContent = created.title;
      await list();
      if (view !== generation) return;
    }
    const attachments = await images.payload();
    if (view !== generation) return;
    const response = await api('/sessions/'+session+'/runs', {prompt, images:attachments});
    if (view !== generation) return;
    $('chat-welcome').hidden = true;
    showChatContext(response.project_context);
    event.target.reset();
    note('');
    images.clearDraft();
    followMessages(() => {
      images.showSent(message('Tú', prompt).frame, response.run, imageCount);
      watch(response.run, message('Asistente','Preparando una respuesta…').content, view);
    }, true);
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
